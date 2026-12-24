//! Phase 14 — Isolated quarantine vault for failed or corrupt offline artifacts.
//! Quarantined files live under `local_paths/quarantine/<timestamp>_<id>/`
//! and must never be indexed, mounted, or read by the model or compiler.

use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineRecord {
    pub artifact_id: String,
    pub reason_tag: String,
    pub quarantined_at: String,
    pub original_filename: String,
    pub vault_dir: String,
}

/// Returns true if a path resides inside `local_paths/quarantine/`.
/// Used by indexers, model loaders, and compiler workers as a hard deny gate.
pub fn is_quarantined_path(raw_path: &str) -> bool {
    let key = normalize_key(raw_path);
    key == "local_paths/quarantine"
        || key.starts_with("local_paths/quarantine/")
        || key.contains("/local_paths/quarantine/")
}

fn sanitize_id(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .collect();
    if cleaned.is_empty() {
        "unknown_artifact".to_string()
    } else {
        cleaned
    }
}

fn move_file_safe(src: &Path, dst: &Path) -> Result<(), String> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    fs::copy(src, dst).map_err(|e| format!("Quarantine copy failed: {e}"))?;
    let f = fs::File::open(dst).map_err(|e| format!("Quarantine sync open failed: {e}"))?;
    f.sync_all().map_err(|e| format!("Quarantine sync failed: {e}"))?;
    fs::remove_file(src).map_err(|e| format!("Failed removing original after quarantine: {e}"))
}

/// Moves a rejected or corrupt artifact into `local_paths/quarantine/<timestamp>_<id>/`
/// with a redacted `reason.json` record while enforcing canonical `PathGuard` checks.
pub fn quarantine_artifact(
    guard: &PathGuard,
    workspace_root: &Path,
    quarantine_root: &Path,
    artifact_id: &str,
    source_path: &Path,
    reason_tag: &str,
) -> Result<QuarantineRecord, String> {
    let src_check = guard.check_path(&source_path.to_string_lossy());
    if !src_check.allowed {
        return Err("Source path is not permitted by PathGuard.".to_string());
    }

    fs::create_dir_all(quarantine_root)
        .map_err(|e| format!("Failed creating quarantine vault root: {e}"))?;

    let q_check = guard.check_path(&quarantine_root.to_string_lossy());
    if !q_check.allowed {
        return Err("Quarantine vault path is not permitted by PathGuard.".to_string());
    }

    let canon_q_root = quarantine_root
        .canonicalize()
        .map_err(|e| format!("Failed resolving quarantine vault: {e}"))?;

    let safe_id = sanitize_id(artifact_id);
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let entry_dir_name = format!("{stamp}_{safe_id}");
    let entry_dir: PathBuf = canon_q_root.join(&entry_dir_name);

    if !entry_dir.starts_with(&canon_q_root) {
        return Err("Quarantine destination escapes vault boundary.".to_string());
    }

    fs::create_dir_all(&entry_dir)
        .map_err(|e| format!("Failed creating quarantine entry folder: {e}"))?;

    let src_canon = Path::new(&src_check.canonical_path);
    let orig_name = src_canon
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("artifact.bin")
        .to_string();
    let safe_name: String = orig_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_' || *c == '-')
        .collect();
    let dst_file = entry_dir.join(if safe_name.is_empty() {
        "artifact.bin".to_string()
    } else {
        safe_name.clone()
    });

    if !dst_file.starts_with(&entry_dir) {
        return Err("Quarantine target filename invalid.".to_string());
    }

    if src_canon.exists() && src_canon.is_file() {
        move_file_safe(src_canon, &dst_file)?;
    }

    let redacted_reason = redact_text(reason_tag, guard.restricted_paths(), workspace_root).redacted;
    let record = QuarantineRecord {
        artifact_id: safe_id,
        reason_tag: redacted_reason,
        quarantined_at: Utc::now().to_rfc3339(),
        original_filename: safe_name,
        vault_dir: format!("local_paths/quarantine/{entry_dir_name}"),
    };

    let meta_path = entry_dir.join("reason.json");
    let json = serde_json::to_vec_pretty(&record)
        .map_err(|e| format!("Failed serializing quarantine record: {e}"))?;
    let mut meta_file = fs::File::create(&meta_path)
        .map_err(|e| format!("Failed creating quarantine metadata file: {e}"))?;
    meta_file
        .write_all(&json)
        .map_err(|e| format!("Failed writing quarantine metadata file: {e}"))?;
    meta_file
        .sync_all()
        .map_err(|e| format!("Failed syncing quarantine metadata file: {e}"))?;

    Ok(record)
}
