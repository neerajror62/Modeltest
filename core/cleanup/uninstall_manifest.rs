//! Phase 17 — Compact redacted cleanup/uninstall summary writer.
//! Writes records strictly into `local_paths/cleanup_logs/` with restricted paths scrubbed.

use crate::path_guard::PathGuard;
use crate::redactor::redact_text;
use crate::safe_wiper::WipeOutcome;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UninstallSummary {
    pub created_at: String,
    pub executed: bool,
    pub wiped: Vec<String>,
    pub skipped: Vec<String>,
    pub preserved: Vec<String>,
    pub user_notice: String,
}

fn redact_list(items: &[String], restricted: &[String], root: &Path) -> Vec<String> {
    items
        .iter()
        .map(|s| redact_text(s, restricted, root).redacted)
        .collect()
}

/// Builds and persists a compact, redacted cleanup summary in `cleanup_logs_dir`.
pub fn write_cleanup_summary(
    guard: &PathGuard,
    workspace_root: &Path,
    cleanup_logs_dir: &Path,
    outcome: &WipeOutcome,
) -> Result<UninstallSummary, String> {
    let logs_check = guard.check_path(&cleanup_logs_dir.to_string_lossy());
    if !logs_check.allowed {
        return Err("Cleanup log directory is blocked by PathGuard.".to_string());
    }

    let restricted = guard.restricted_paths();
    let summary = UninstallSummary {
        created_at: Utc::now().to_rfc3339(),
        executed: outcome.executed,
        wiped: redact_list(&outcome.wiped, restricted, workspace_root),
        skipped: redact_list(&outcome.skipped, restricted, workspace_root),
        preserved: redact_list(&outcome.preserved, restricted, workspace_root),
        user_notice: redact_text(&outcome.user_notice, restricted, workspace_root).redacted,
    };

    let logs_canon = Path::new(&logs_check.canonical_path);
    fs::create_dir_all(logs_canon).map_err(|e| format!("Failed creating cleanup log dir: {e}"))?;

    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let out_path = logs_canon.join(format!("{stamp}_cleanup_summary.json"));
    let tmp_path = logs_canon.join(format!(".{stamp}_cleanup_summary.tmp"));

    let bytes = serde_json::to_vec_pretty(&summary)
        .map_err(|e| format!("Failed serializing cleanup summary: {e}"))?;
    {
        let mut f = File::create(&tmp_path).map_err(|e| format!("Failed creating temp summary: {e}"))?;
        f.write_all(&bytes).map_err(|e| format!("Failed writing temp summary: {e}"))?;
        f.sync_all().map_err(|e| format!("Failed syncing temp summary: {e}"))?;
    }
    fs::rename(&tmp_path, &out_path).map_err(|e| format!("Failed finalizing cleanup summary: {e}"))?;

    Ok(summary)
}
