//! Phase 13 — One-click atomic rollback to verified backup snapshots.
//! Enforces canonical PathGuard checks before restoring any file.

use crate::path_guard::PathGuard;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RollbackResult {
    pub restored_path: String,
    pub snapshot_file: String,
    pub bytes_written: usize,
    pub sha256: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| "Target file has no parent directory.".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed creating parent dir: {e}"))?;
    let tmp = parent.join(format!(
        ".{}.rollback.tmp",
        target.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| format!("Failed creating temp file: {e}"))?;
        f.write_all(bytes).map_err(|e| format!("Failed writing temp file: {e}"))?;
        f.sync_all().map_err(|e| format!("Failed syncing temp file: {e}"))?;
    }
    fs::rename(&tmp, target).map_err(|e| format!("Atomic rename failed: {e}"))
}

/// Restores `target_path` from a verified backup snapshot inside `backup_root`.
pub fn rollback_to_snapshot(
    guard: &PathGuard,
    backup_root: &Path,
    snapshot_path: &Path,
    target_path: &Path,
) -> Result<RollbackResult, String> {
    let check = guard.check_path(&target_path.to_string_lossy());
    if !check.allowed {
        return Err(check.reason);
    }

    let canon_backup_root = backup_root
        .canonicalize()
        .map_err(|_| "Backup root directory does not exist.".to_string())?;
    let canon_snapshot = snapshot_path
        .canonicalize()
        .map_err(|_| "Backup snapshot file not found.".to_string())?;

    if !canon_snapshot.starts_with(&canon_backup_root) {
        return Err("Snapshot path escapes the backup directory.".to_string());
    }

    let checked_target = Path::new(&check.canonical_path);
    let bytes = fs::read(&canon_snapshot)
        .map_err(|e| format!("Failed reading backup snapshot: {e}"))?;
    let digest = sha256_hex(&bytes);
    write_atomic(checked_target, &bytes)?;

    Ok(RollbackResult {
        restored_path: check.requested_path,
        snapshot_file: canon_snapshot
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("snapshot")
            .to_string(),
        bytes_written: bytes.len(),
        sha256: digest,
    })
}
