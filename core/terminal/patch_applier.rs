use serde::{Deserialize, Serialize};
use std::fs;

use crate::backup_gate::BackupGate;
use crate::path_guard::PathGuard;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchRangeResult {
    pub applied: bool,
    pub file: String,
    pub delta_lines: isize,
    pub backup_snapshot_id: Option<String>,
    pub fresh_recompile_required: bool,
}

/// Applies strictly bounded `file:start_row:end_row` patches with BackupGate and 3-5 retry cap.
pub fn apply_patch_range(
    guard: &PathGuard,
    backup_gate: &BackupGate,
    file: &str,
    start_row: usize,
    end_row: usize,
    replacement: &str,
    retry_attempt: u8,
    max_retries: u8,
    user_confirmed: bool,
) -> Result<PatchRangeResult, String> {
    let cap = max_retries.clamp(3, 5);
    if retry_attempt > cap {
        return Err(format!("Retry cap reached ({cap}); halting patch loop."));
    }
    if start_row == 0 || end_row < start_row {
        return Err(format!("Invalid line range {start_row}:{end_row}."));
    }

    let check = guard.check_path(file);
    if !check.allowed {
        return Err(format!("PathGuard denied patch: {}", check.reason));
    }

    let original = fs::read_to_string(&check.canonical_path).map_err(|e| e.to_string())?;
    let lines: Vec<&str> = original.lines().collect();
    if end_row > lines.len() {
        return Err("end_row exceeds file length.".into());
    }

    let replacement_lines: Vec<&str> = replacement.lines().collect();
    let mut updated = Vec::new();
    updated.extend_from_slice(&lines[..start_row - 1]);
    updated.extend_from_slice(&replacement_lines);
    updated.extend_from_slice(&lines[end_row..]);

    let old_count = (end_row - start_row + 1) as isize;
    let new_count = replacement_lines.len() as isize;
    let snap = backup_gate.mutate_with_gate(guard, file, &updated.join("\n"), user_confirmed)?;

    Ok(PatchRangeResult {
        applied: true,
        file: file.into(),
        delta_lines: new_count - old_count,
        backup_snapshot_id: Some(snap.snapshot_id),
        fresh_recompile_required: true,
    })
}

/// Replaces a reviewed whole file after the batch has staged all backups.
pub(crate) fn apply_reviewed_file(
    guard: &PathGuard,
    path: &std::path::Path,
    reviewed: &[u8],
    replacement: &[u8],
) -> std::io::Result<()> {
    crate::backup_gate::replace_existing(guard, path, reviewed, replacement)
}
