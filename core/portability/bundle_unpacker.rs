//! Phase 18 — Safe offline bundle unpacker.
//! Unpacks verified bundles through staging into permitted targets under `PathGuard`,
//! quarantining invalid or tampered bundles without touching active `sources/` registries.

use crate::bundle_builder::OfflineBundle;
use crate::bundle_inspector::{inspect_bundle, BundleRejectionReason};
use crate::path_guard::PathGuard;
use crate::quarantine_vault::quarantine_artifact;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnpackOutcome {
    Unpacked,
    Quarantined,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnpackResult {
    pub bundle_id: String,
    pub outcome: UnpackOutcome,
    pub unpacked_count: usize,
    pub touched_sources_registry: bool,
    /// Short plain-language UI notice (no hashes, checksums, or internal logs).
    pub user_notice: String,
}

fn reason_tag(reason: &Option<BundleRejectionReason>) -> &'static str {
    match reason {
        Some(BundleRejectionReason::EmptyBundle) => "EMPTY_BUNDLE",
        Some(BundleRejectionReason::PathTraversal) => "PATH_TRAVERSAL",
        Some(BundleRejectionReason::AbsoluteOrDrivePath) => "ABSOLUTE_OR_DRIVE_PATH",
        Some(BundleRejectionReason::SymlinkOrJunctionEscape) => "SYMLINK_ESCAPE",
        Some(BundleRejectionReason::DisallowedTargetLayout) => "DISALLOWED_LAYOUT",
        Some(BundleRejectionReason::DuplicateEntry) => "DUPLICATE_ENTRY",
        Some(BundleRejectionReason::TamperedContent) => "TAMPERED_CONTENT",
        None => "UNKNOWN_BUNDLE_ERROR",
    }
}

fn quarantine_if_file(
    guard: &PathGuard,
    workspace_root: &Path,
    quarantine_root: &Path,
    bundle_id: &str,
    bundle_file_path: Option<&Path>,
    tag: &str,
) {
    if let Some(src) = bundle_file_path {
        let _ = quarantine_artifact(guard, workspace_root, quarantine_root, bundle_id, src, tag);
    }
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating parent dir: {e}"))?;
    }
    let tmp = target.with_extension("unpack.tmp");
    {
        let mut f = File::create(&tmp).map_err(|e| format!("Failed creating temp file: {e}"))?;
        f.write_all(bytes).map_err(|e| format!("Failed writing temp file: {e}"))?;
        f.sync_all().map_err(|e| format!("Failed syncing temp file: {e}"))?;
    }
    fs::rename(&tmp, target).map_err(|e| format!("Failed renaming unpacked file: {e}"))
}

/// Inspects and unpacks an incoming offline bundle into `target_root` via `staging_dir`.
/// Invalid or tampered bundles are routed to quarantine without modifying `sources/`.
pub fn unpack_offline_bundle(
    guard: &PathGuard,
    workspace_root: &Path,
    bundle: &OfflineBundle,
    bundle_file_path: Option<&Path>,
    staging_dir: &Path,
    target_root: &Path,
    quarantine_root: &Path,
) -> UnpackResult {
    let inspection = inspect_bundle(bundle);
    if !inspection.valid {
        quarantine_if_file(
            guard,
            workspace_root,
            quarantine_root,
            &bundle.bundle_id,
            bundle_file_path,
            reason_tag(&inspection.reason),
        );
        return UnpackResult {
            bundle_id: bundle.bundle_id.clone(),
            outcome: UnpackOutcome::Quarantined,
            unpacked_count: 0,
            touched_sources_registry: false,
            user_notice: inspection.user_notice,
        };
    }

    let staging_check = guard.check_path(&staging_dir.to_string_lossy());
    if !staging_check.allowed {
        return UnpackResult {
            bundle_id: bundle.bundle_id.clone(),
            outcome: UnpackOutcome::Rejected,
            unpacked_count: 0,
            touched_sources_registry: false,
            user_notice: "Import rejected because the staging folder is not permitted.".to_string(),
        };
    }

    let session_dir = PathBuf::from(&staging_check.canonical_path).join(format!(
        "bundle_{}_{}",
        Utc::now().timestamp_millis(),
        bundle.bundle_id
    ));
    if fs::create_dir_all(&session_dir).is_err() {
        return UnpackResult {
            bundle_id: bundle.bundle_id.clone(),
            outcome: UnpackOutcome::Rejected,
            unpacked_count: 0,
            touched_sources_registry: false,
            user_notice: "Import rejected because staging could not be prepared.".to_string(),
        };
    }

    // Stage and validate every destination against PathGuard before promoting any file.
    let mut staged_pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(bundle.entries.len());
    for entry in &bundle.entries {
        let dest_abs = target_root.join(&entry.relative_path);
        let dest_check = guard.check_path(&dest_abs.to_string_lossy());
        if !dest_check.allowed {
            let _ = fs::remove_dir_all(&session_dir);
            quarantine_if_file(
                guard,
                workspace_root,
                quarantine_root,
                &bundle.bundle_id,
                bundle_file_path,
                "PATHGUARD_DENIED_TARGET",
            );
            return UnpackResult {
                bundle_id: bundle.bundle_id.clone(),
                outcome: UnpackOutcome::Quarantined,
                unpacked_count: 0,
                touched_sources_registry: false,
                user_notice: "Import rejected because a destination path is restricted.".to_string(),
            };
        }

        let staged_file = session_dir.join(&entry.relative_path);
        if write_atomic(&staged_file, entry.content.as_bytes()).is_err() {
            let _ = fs::remove_dir_all(&session_dir);
            return UnpackResult {
                bundle_id: bundle.bundle_id.clone(),
                outcome: UnpackOutcome::Rejected,
                unpacked_count: 0,
                touched_sources_registry: false,
                user_notice: "Import stopped while staging files. Existing data is unchanged.".to_string(),
            };
        }
        staged_pairs.push((staged_file, PathBuf::from(dest_check.canonical_path)));
    }

    let mut unpacked_count = 0usize;
    for (staged_file, final_dest) in &staged_pairs {
        if let Some(parent) = final_dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let promoted = fs::rename(staged_file, final_dest).or_else(|_| {
            fs::copy(staged_file, final_dest)?;
            fs::remove_file(staged_file)?;
            Ok::<(), std::io::Error>(())
        });
        if promoted.is_ok() {
            unpacked_count += 1;
        }
    }

    let _ = fs::remove_dir_all(&session_dir);

    UnpackResult {
        bundle_id: bundle.bundle_id.clone(),
        outcome: UnpackOutcome::Unpacked,
        unpacked_count,
        touched_sources_registry: false,
        user_notice: format!("Import completed ({unpacked_count} file(s) unpacked)."),
    }
}
