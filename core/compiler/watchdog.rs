use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error_normalizer::{normalize_diagnostics, NormalizedError};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum WatchdogState {
    RUNNING,
    STALLED,
    CRASHED,
    TIMED_OUT,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchdogReport {
    pub state: WatchdogState,
    pub exit_code: Option<i32>,
    pub duration_ms: u128,
    pub cleaned_artifacts: Vec<String>,
    pub diagnostics: Vec<NormalizedError>,
}

/// Runs a compiler command with timeout tracking, clean termination, and temp cleanup.
pub fn run_with_watchdog(
    program: &str,
    args: &[&str],
    cwd: &Path,
    lang: &str,
    timeout: Duration,
    temp_artifacts: &[&str],
) -> WatchdogReport {
    let start = Instant::now();
    let mut child = match Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => {
            let cleaned = cleanup_artifacts(cwd, temp_artifacts);
            return WatchdogReport {
                state: WatchdogState::CRASHED,
                exit_code: None,
                duration_ms: start.elapsed().as_millis(),
                cleaned_artifacts: cleaned,
                diagnostics: vec![NormalizedError {
                    file: program.into(),
                    row: 0,
                    code: "SPAWN_ERR".into(),
                    severity: "error".into(),
                    lang: lang.into(),
                    message: err.to_string(),
                }],
            };
        }
    };

    let mut state = WatchdogState::RUNNING;
    let mut exit_code = None;

    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                if !status.success() {
                    state = WatchdogState::CRASHED;
                }
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    state = WatchdogState::TIMED_OUT;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                state = WatchdogState::CRASHED;
                let _ = child.kill();
                break;
            }
        }
    }

    let cleaned = if state != WatchdogState::RUNNING {
        cleanup_artifacts(cwd, temp_artifacts)
    } else {
        Vec::new()
    };

    let stderr_text = child
        .stderr
        .take()
        .map(|mut s| {
            let mut buf = String::new();
            let _ = std::io::Read::read_to_string(&mut s, &mut buf);
            buf
        })
        .unwrap_or_default();

    WatchdogReport {
        state,
        exit_code,
        duration_ms: start.elapsed().as_millis(),
        cleaned_artifacts: cleaned,
        diagnostics: normalize_diagnostics(&stderr_text, lang),
    }
}

fn cleanup_artifacts(cwd: &Path, artifacts: &[&str]) -> Vec<String> {
    let mut removed = Vec::new();
    for art in artifacts {
        let p = cwd.join(art);
        if p.exists() {
            let res = if p.is_dir() {
                fs::remove_dir_all(&p)
            } else {
                fs::remove_file(&p)
            };
            if res.is_ok() {
                removed.push((*art).to_string());
            }
        }
    }
    removed
}

/// The hidden runner supplies bounded output and checks cancellation while the watchdog
/// enforces a Phase 22 time budget without launching a second process.
pub(crate) fn run_hidden_build(
    guard: &crate::path_guard::PathGuard,
    root: &Path,
    mut request: crate::cmd_session::CmdSessionRequest,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> crate::cmd_session::CmdSessionResult {
    request.timeout_ms = request.timeout_ms.clamp(250, 15_000);
    crate::cmd_session::run_cmd_session(guard, root, &request, cancel)
}
