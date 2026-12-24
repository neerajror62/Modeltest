//! Phase 21 — Background Windows CMD/shell session runner enforcing `PathGuard`,
//! `command_allowlist`, cwd lock, hard timeout, explicit stop/cancel, and output redaction.
//! Never spawns an interactive shell interpreter (`cmd /C`, `sh -c`) on untrusted input.

use crate::command_allowlist::is_command_allowed;
use crate::output_filter::{filter_terminal_output, DEFAULT_MAX_OUTPUT_BYTES};
use crate::path_guard::{normalize_key, PathGuard};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CmdSessionRequest {
    pub binary: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmdStopReason {
    Completed,
    Cancelled,
    TimedOut,
    BlockedByGuard,
    DisallowedCommand,
    SpawnFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CmdSessionResult {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stop_reason: CmdStopReason,
    /// Short plain-language UI notice (no internal logs or hashes).
    pub user_notice: String,
}

/// Hard-deny check ensuring `local_paths/terminals/` is never mounted by compilers
/// or used as a direct workspace root.
pub fn is_terminals_meta_path(raw_path: &str) -> bool {
    let key = normalize_key(raw_path);
    key == "local_paths/terminals"
        || key.starts_with("local_paths/terminals/")
        || key.contains("/local_paths/terminals/")
}

fn blocked_result(reason: CmdStopReason, notice: &str) -> CmdSessionResult {
    CmdSessionResult {
        ok: false,
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        stop_reason: reason,
        user_notice: notice.to_string(),
    }
}

/// Executes an allowlisted background binary directly (without shell expansion)
/// inside a `PathGuard`-verified directory, polling `cancel_flag` and `timeout_ms`.
pub fn run_cmd_session(
    guard: &PathGuard,
    workspace_root: &Path,
    request: &CmdSessionRequest,
    cancel_flag: Arc<AtomicBool>,
) -> CmdSessionResult {
    let binary = request.binary.trim();
    if binary.is_empty() {
        return blocked_result(CmdStopReason::DisallowedCommand, "Enter a command to run.");
    }

    let arg_refs: Vec<&str> = request.args.iter().map(|s| s.as_str()).collect();
    if is_command_allowed(binary, &arg_refs).is_err() {
        return blocked_result(
            CmdStopReason::DisallowedCommand,
            "Command blocked: only approved build tools are permitted.",
        );
    }

    if arg_refs
        .iter()
        .any(|a| a.contains('\r') || a.contains('\n') || a.contains('\0'))
    {
        return blocked_result(
            CmdStopReason::DisallowedCommand,
            "Command blocked: invalid characters in arguments.",
        );
    }

    let cwd_check = guard.check_path(&request.cwd);
    let in_private_storage = |path: &str| {
        let key = normalize_key(path);
        [crate::memory_ledger::MEMORY_DIR, crate::edit_plan::PLAN_DIR].into_iter().any(|dir| {
            key == dir || key.ends_with(&format!("/{dir}")) ||
                format!("/{key}/").contains(&format!("/{dir}/"))
        })
    };
    if !cwd_check.allowed || is_terminals_meta_path(&request.cwd)
        || in_private_storage(&request.cwd) || in_private_storage(&cwd_check.canonical_path) {
        return blocked_result(
            CmdStopReason::BlockedByGuard,
            "Command blocked: working directory is outside the allowed workspace.",
        );
    }

    if cancel_flag.load(Ordering::SeqCst) {
        return blocked_result(CmdStopReason::Cancelled, "Command cancelled before launch.");
    }

    let timeout = Duration::from_millis(request.timeout_ms.clamp(250, 60_000));
    let mut cmd = Command::new(binary);
    cmd.args(&request.args)
        .current_dir(&cwd_check.canonical_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            return blocked_result(
                CmdStopReason::SpawnFailed,
                "Could not start the requested tool on this machine.",
            );
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let stdout_handle = thread::spawn(move || capture_bounded(stdout_pipe));
    let stderr_handle = thread::spawn(move || capture_bounded(stderr_pipe));

    let started = Instant::now();
    let mut stop_reason = CmdStopReason::Completed;
    let mut exit_code: Option<i32> = None;

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            stop_reason = CmdStopReason::Cancelled;
            break;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            stop_reason = CmdStopReason::TimedOut;
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                stop_reason = CmdStopReason::SpawnFailed;
                break;
            }
        }
    }

    // A child process can outlive its launcher and keep an inherited pipe open.
    // Return within the same budget even when those readers have not reached EOF.
    while (!stdout_handle.is_finished() || !stderr_handle.is_finished())
        && !cancel_flag.load(Ordering::SeqCst) && started.elapsed() < timeout
    {
        thread::sleep(Duration::from_millis(10));
    }
    let complete = stdout_handle.is_finished() && stderr_handle.is_finished();
    if !complete && stop_reason == CmdStopReason::Completed {
        stop_reason = if cancel_flag.load(Ordering::SeqCst) {
            CmdStopReason::Cancelled
        } else {
            CmdStopReason::TimedOut
        };
    }
    let raw_out = if stdout_handle.is_finished() { stdout_handle.join().unwrap_or_default() } else { String::new() };
    let raw_err = if stderr_handle.is_finished() { stderr_handle.join().unwrap_or_default() } else { String::new() };

    let clean_out = filter_terminal_output(
        &raw_out,
        guard.restricted_paths(),
        workspace_root,
        DEFAULT_MAX_OUTPUT_BYTES,
    );
    let clean_err = filter_terminal_output(
        &raw_err,
        guard.restricted_paths(),
        workspace_root,
        DEFAULT_MAX_OUTPUT_BYTES,
    );

    let (ok, notice) = match stop_reason {
        CmdStopReason::Completed => (
            exit_code == Some(0),
            if exit_code == Some(0) {
                "Command finished."
            } else {
                "Command exited with an error."
            },
        ),
        CmdStopReason::Cancelled => (false, "Command stopped."),
        CmdStopReason::TimedOut => (false, "Command stopped after reaching time limit."),
        _ => (false, "Command did not complete."),
    };

    CmdSessionResult {
        ok,
        exit_code,
        stdout: clean_out.text,
        stderr: clean_err.text,
        stop_reason,
        user_notice: notice.to_string(),
    }
}

fn capture_bounded(pipe: Option<impl Read>) -> String {
    let Some(mut pipe) = pipe else { return String::new() };
    let mut head = Vec::new();
    let mut buf = [0; 8192];
    while let Ok(count) = pipe.read(&mut buf) {
        if count == 0 { break; }
        let room = (DEFAULT_MAX_OUTPUT_BYTES * 2).saturating_sub(head.len());
        head.extend_from_slice(&buf[..count.min(room)]);
    }
    String::from_utf8_lossy(&head).into_owned()
}
