//! Phase 17 — Confirmed safe wiper and memory buffer zeroizer.
//! Refuses to run unless engine state is `Shutdown` or `Paused`, active leases are cleared,
//! and explicit user confirmation is provided.

use crate::path_guard::{normalize_key, PathGuard};
use crate::reset_planner::{is_cleanup_logs_path, ResetPlan};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::atomic::{compiler_fence, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CleanupEngineState {
    Running,
    Paused,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WipeOutcome {
    pub executed: bool,
    pub wiped: Vec<String>,
    pub skipped: Vec<String>,
    pub preserved: Vec<String>,
    pub buffers_zeroed: usize,
    /// Short plain-language UI notice (no telemetry, hashes, or lease IDs).
    pub user_notice: String,
}

fn is_protected_path(rel_path: &str) -> bool {
    let key = normalize_key(rel_path);
    key == "sources"
        || key.starts_with("sources/")
        || key == "local_paths/restricted_paths.json"
        || key == "local_paths/backups"
        || key.starts_with("local_paths/backups/")
        || is_cleanup_logs_path(rel_path)
}

/// Zeroes sensitive in-memory temp buffers prior to releasing them.
pub fn zero_temp_buffers(buffers: &mut [Vec<u8>]) -> usize {
    let mut cleared = 0usize;
    for buf in buffers.iter_mut() {
        for byte in buf.iter_mut() {
            *byte = 0;
        }
        compiler_fence(Ordering::SeqCst);
        cleared += buf.len();
        buf.clear();
    }
    cleared
}

fn remove_dir_contents_safe(target: &Path, keep_gitkeep: bool) -> Result<(), String> {
    if !target.exists() {
        return Ok(());
    }
    if target.is_file() {
        return fs::remove_file(target).map_err(|e| format!("Failed removing file: {e}"));
    }

    for entry in fs::read_dir(target).map_err(|e| format!("Failed reading folder: {e}"))? {
        let entry = entry.map_err(|e| format!("Failed reading entry: {e}"))?;
        let path = entry.path();
        let name = entry.file_name();
        if keep_gitkeep && name == ".gitkeep" {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(&path).map_err(|e| format!("Failed removing subfolder: {e}"))?;
        } else {
            fs::remove_file(&path).map_err(|e| format!("Failed removing file: {e}"))?;
        }
    }
    Ok(())
}

/// Executes a confirmed `ResetPlan` strictly when the engine is `Shutdown` or `Paused`
/// and zero active mount leases remain.
pub fn execute_safe_wipe(
    guard: &PathGuard,
    plan: &ResetPlan,
    engine_state: CleanupEngineState,
    active_lease_count: usize,
    user_confirmed: bool,
    temp_buffers: &mut [Vec<u8>],
) -> WipeOutcome {
    let preserved = plan.protected_paths.clone();

    if !user_confirmed {
        return WipeOutcome {
            executed: false,
            wiped: Vec::new(),
            skipped: plan.skipped_paths.clone(),
            preserved,
            buffers_zeroed: 0,
            user_notice: "Cleanup cancelled. Explicit confirmation is required.".to_string(),
        };
    }

    if engine_state == CleanupEngineState::Running {
        return WipeOutcome {
            executed: false,
            wiped: Vec::new(),
            skipped: plan.skipped_paths.clone(),
            preserved,
            buffers_zeroed: 0,
            user_notice: "Pause or shut down the engine before running cleanup.".to_string(),
        };
    }

    if active_lease_count > 0 {
        return WipeOutcome {
            executed: false,
            wiped: Vec::new(),
            skipped: plan.skipped_paths.clone(),
            preserved,
            buffers_zeroed: 0,
            user_notice: "Cleanup cannot run while active tasks are still using workspace files.".to_string(),
        };
    }

    let buffers_zeroed = zero_temp_buffers(temp_buffers);
    let mut wiped = Vec::new();
    let mut skipped = plan.skipped_paths.clone();

    for entry in &plan.planned_removals {
        if is_protected_path(&entry.relative_path) {
            skipped.push(entry.relative_path.clone());
            continue;
        }

        let check = guard.check_path(&entry.relative_path);
        if !check.allowed {
            skipped.push(entry.relative_path.clone());
            continue;
        }

        let canon = Path::new(&check.canonical_path);
        if !canon.exists() {
            skipped.push(entry.relative_path.clone());
            continue;
        }

        match remove_dir_contents_safe(canon, true) {
            Ok(()) => wiped.push(entry.relative_path.clone()),
            Err(_) => skipped.push(entry.relative_path.clone()),
        }
    }

    let user_notice = if wiped.is_empty() {
        "Cleanup finished. Nothing needed to be removed.".to_string()
    } else {
        format!(
            "Cleanup completed ({} folder(s) reset). Protected registries and restricted paths were preserved.",
            wiped.len()
        )
    };

    WipeOutcome {
        executed: true,
        wiped,
        skipped,
        preserved,
        buffers_zeroed,
        user_notice,
    }
}
