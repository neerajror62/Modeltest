//! Phase 14 — Safe offline import gate.
//! Stages incoming rulebook/model updates, verifies integrity, atomically promotes
//! on pass, or moves to quarantine while keeping the previous known-good version on fail.

use crate::artifact_verifier::{verify_artifact, ArtifactManifest, VerifyFailureReason};
use crate::path_guard::PathGuard;
use crate::quarantine_vault::quarantine_artifact;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportOutcome {
    Promoted,
    Quarantined,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafeImportResult {
    pub artifact_id: String,
    pub outcome: ImportOutcome,
    pub kept_previous_version: bool,
    pub backup_created: bool,
    /// Short plain-language notice suitable for the UI (no raw hashes or internal logs).
    pub user_notice: String,
}

fn reason_tag(reason: &Option<VerifyFailureReason>) -> &'static str {
    match reason {
        Some(VerifyFailureReason::PathBlocked) => "PATH_BLOCKED",
        Some(VerifyFailureReason::QuarantinedSource) => "QUARANTINED_SOURCE",
        Some(VerifyFailureReason::MissingManifestEntry) => "MISSING_MANIFEST_ENTRY",
        Some(VerifyFailureReason::FileMissing) => "FILE_MISSING",
        Some(VerifyFailureReason::NotAFile) => "NOT_A_FILE",
        Some(VerifyFailureReason::EmptyFile) => "EMPTY_FILE",
        Some(VerifyFailureReason::SizeMismatch) => "SIZE_MISMATCH",
        Some(VerifyFailureReason::DigestMismatch) => "DIGEST_MISMATCH",
        Some(VerifyFailureReason::IoError) => "IO_ERROR",
        None => "UNKNOWN_FAILURE",
    }
}

fn backup_existing(target: &Path, backup_dir: &Path, artifact_id: &str) -> Result<bool, String> {
    if !target.exists() {
        return Ok(false);
    }
    fs::create_dir_all(backup_dir).map_err(|e| format!("Failed creating backup dir: {e}"))?;
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let safe_id: String = artifact_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let bak_name = format!("{stamp}_{}_prev.bak", if safe_id.is_empty() { "item" } else { &safe_id });
    let bak_path = backup_dir.join(bak_name);
    fs::copy(target, &bak_path).map_err(|e| format!("Failed backing up previous artifact: {e}"))?;
    Ok(true)
}

fn copy_to_staging(source: &Path, staging_dir: &Path, artifact_id: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(staging_dir).map_err(|e| format!("Failed creating staging dir: {e}"))?;
    let safe_id: String = artifact_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let staged = staging_dir.join(format!(
        "{}_{}.staged",
        Utc::now().timestamp_millis(),
        if safe_id.is_empty() { "artifact" } else { &safe_id }
    ));
    fs::copy(source, &staged).map_err(|e| format!("Failed staging incoming artifact: {e}"))?;
    let f = fs::File::open(&staged).map_err(|e| format!("Failed opening staged file: {e}"))?;
    f.sync_all().map_err(|e| format!("Failed syncing staged file: {e}"))?;
    Ok(staged)
}

/// Runs the full offline safe-import gate:
/// 1. Validates paths with `PathGuard`.
/// 2. Copies the incoming artifact into `staging_dir`.
/// 3. Streams integrity checks against `manifest`.
/// 4. On pass: backs up previous target and atomically promotes staged file.
/// 5. On fail: quarantines staged file and keeps the previous known-good version intact.
pub fn run_safe_import(
    guard: &PathGuard,
    workspace_root: &Path,
    manifest: &ArtifactManifest,
    artifact_id: &str,
    incoming_path: &Path,
    target_path: &Path,
    staging_dir: &Path,
    backup_dir: &Path,
    quarantine_root: &Path,
) -> SafeImportResult {
    let target_check = guard.check_path(&target_path.to_string_lossy());
    let staging_check = guard.check_path(&staging_dir.to_string_lossy());
    if !target_check.allowed || !staging_check.allowed {
        return SafeImportResult {
            artifact_id: artifact_id.to_string(),
            outcome: ImportOutcome::Rejected,
            kept_previous_version: target_path.exists(),
            backup_created: false,
            user_notice: "Import rejected because the destination path is not allowed.".to_string(),
        };
    }

    let incoming_check = guard.check_path(&incoming_path.to_string_lossy());
    if !incoming_check.allowed {
        return SafeImportResult {
            artifact_id: artifact_id.to_string(),
            outcome: ImportOutcome::Rejected,
            kept_previous_version: Path::new(&target_check.canonical_path).exists(),
            backup_created: false,
            user_notice: "Import rejected because the source path is not allowed.".to_string(),
        };
    }

    let incoming_canon = Path::new(&incoming_check.canonical_path);
    let staged_path = match copy_to_staging(
        incoming_canon,
        Path::new(&staging_check.canonical_path),
        artifact_id,
    ) {
        Ok(p) => p,
        Err(_) => {
            return SafeImportResult {
                artifact_id: artifact_id.to_string(),
                outcome: ImportOutcome::Rejected,
                kept_previous_version: Path::new(&target_check.canonical_path).exists(),
                backup_created: false,
                user_notice: "Import rejected because the file could not be staged.".to_string(),
            };
        }
    };

    let verification = verify_artifact(guard, manifest, artifact_id, &staged_path);
    let target_canon = Path::new(&target_check.canonical_path);
    let had_previous = target_canon.exists();

    if !verification.valid {
        let _ = quarantine_artifact(
            guard,
            workspace_root,
            quarantine_root,
            artifact_id,
            &staged_path,
            reason_tag(&verification.failure_reason),
        );
        return SafeImportResult {
            artifact_id: artifact_id.to_string(),
            outcome: ImportOutcome::Quarantined,
            kept_previous_version: had_previous,
            backup_created: false,
            user_notice: if had_previous {
                "Import was rejected and quarantined. Previous version was kept.".to_string()
            } else {
                "Import was rejected and moved to quarantine.".to_string()
            },
        };
    }

    let backup_created = match backup_existing(target_canon, backup_dir, artifact_id) {
        Ok(created) => created,
        Err(_) => {
            let _ = fs::remove_file(&staged_path);
            return SafeImportResult {
                artifact_id: artifact_id.to_string(),
                outcome: ImportOutcome::Rejected,
                kept_previous_version: had_previous,
                backup_created: false,
                user_notice: "Import stopped because a backup copy could not be created.".to_string(),
            };
        }
    };

    if let Some(parent) = target_canon.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let promote_res = fs::rename(&staged_path, target_canon).or_else(|_| {
        let tmp = target_canon.with_extension("import.tmp");
        fs::copy(&staged_path, &tmp)?;
        let f = fs::File::open(&tmp)?;
        f.sync_all()?;
        fs::rename(&tmp, target_canon)?;
        let _ = fs::remove_file(&staged_path);
        Ok::<(), std::io::Error>(())
    });

    if promote_res.is_err() {
        let _ = quarantine_artifact(
            guard,
            workspace_root,
            quarantine_root,
            artifact_id,
            &staged_path,
            "ATOMIC_PROMOTE_FAILED",
        );
        return SafeImportResult {
            artifact_id: artifact_id.to_string(),
            outcome: ImportOutcome::Quarantined,
            kept_previous_version: had_previous,
            backup_created,
            user_notice: "Import failed to apply and was quarantined. Previous version was kept.".to_string(),
        };
    }

    SafeImportResult {
        artifact_id: artifact_id.to_string(),
        outcome: ImportOutcome::Promoted,
        kept_previous_version: false,
        backup_created,
        user_notice: "Import verified and applied.".to_string(),
    }
}
