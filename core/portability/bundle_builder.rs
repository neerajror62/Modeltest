//! Phase 18 — Portable offline bundle builder.
//! Packs ONLY user-selected workspace/rulebook slices while stripping secrets,
//! active mounts, internal folders, and entries matching canonical `restricted_paths`.

use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

const STRIPPED_SEGMENTS: &[&str] = &[
    "local_paths/mounts",
    "local_paths/backups",
    "local_paths/quarantine",
    "local_paths/cleanup_logs",
    "local_paths/custom_phases",
    "local_paths/transfers",
    "local_paths/journal",
    "local_paths/logs",
    "local_paths/models",
    "local_paths/chat_memory",
    "local_paths/batch_plans",
    "local_paths/restricted_paths.json",
    "restricted_paths.override.json",
    ".env",
    ".git",
    "node_modules",
    "target",
    "dist",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleEntry {
    pub relative_path: String,
    pub content: String,
    pub is_symlink: bool,
    pub size_bytes: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineBundle {
    pub schema_version: String,
    pub bundle_id: String,
    pub created_at: String,
    pub entries: Vec<BundleEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildBundleResult {
    pub bundle_id: String,
    pub included_count: usize,
    pub excluded_count: usize,
    pub redacted_count: usize,
    pub output_path: Option<String>,
    /// Short plain-language UI notice (no hashes or internal telemetry).
    pub user_notice: String,
}

/// Hard-deny check ensuring `local_paths/transfers/` is never mounted by compilers
/// or injected into model prompts.
pub fn is_transfers_path(raw_path: &str) -> bool {
    let key = normalize_key(raw_path);
    key == "local_paths/transfers"
        || key.starts_with("local_paths/transfers/")
        || key.contains("/local_paths/transfers/")
}

fn should_strip_path(rel_path: &str) -> bool {
    let key = normalize_key(rel_path);
    STRIPPED_SEGMENTS
        .iter()
        .any(|seg| key == *seg || key.starts_with(&format!("{seg}/")) || key.contains(&format!("/{seg}")))
}

fn sha256_hex(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

fn sanitize_bundle_id(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .collect();
    if clean.is_empty() {
        "offline_bundle".to_string()
    } else {
        clean
    }
}

/// Builds a sanitized `OfflineBundle` from user-selected `(relative_path, content)` slices.
pub fn build_offline_bundle(
    guard: &PathGuard,
    workspace_root: &Path,
    bundle_id: &str,
    selected_entries: &[(&str, &str)],
) -> (OfflineBundle, BuildBundleResult) {
    let safe_id = sanitize_bundle_id(bundle_id);
    let mut entries = Vec::new();
    let mut excluded_count = 0usize;
    let mut redacted_count = 0usize;

    for (raw_rel, raw_content) in selected_entries {
        let rel = raw_rel.trim().replace('\\', "/");
        if rel.is_empty() || Path::new(&rel).is_absolute() || should_strip_path(&rel) {
            excluded_count += 1;
            continue;
        }

        if !guard.check_path(&rel).allowed {
            excluded_count += 1;
            continue;
        }

        let redacted = redact_text(raw_content, guard.restricted_paths(), workspace_root);
        redacted_count += redacted.redaction_count;
        let digest = sha256_hex(&redacted.redacted);
        let size_bytes = redacted.redacted.len();

        entries.push(BundleEntry {
            relative_path: rel,
            content: redacted.redacted,
            is_symlink: false,
            size_bytes,
            sha256: digest,
        });
    }

    let included_count = entries.len();
    let bundle = OfflineBundle {
        schema_version: "1.0.0".to_string(),
        bundle_id: safe_id.clone(),
        created_at: Utc::now().to_rfc3339(),
        entries,
    };

    let result = BuildBundleResult {
        bundle_id: safe_id,
        included_count,
        excluded_count,
        redacted_count,
        output_path: None,
        user_notice: format!(
            "Export bundle prepared with {included_count} file(s); {excluded_count} restricted or internal item(s) excluded."
        ),
    };

    (bundle, result)
}

/// Persists an `OfflineBundle` atomically inside `transfers_dir` under `PathGuard`.
pub fn write_bundle_to_transfers(
    guard: &PathGuard,
    transfers_dir: &Path,
    bundle: &OfflineBundle,
    mut summary: BuildBundleResult,
) -> Result<BuildBundleResult, String> {
    let dir_check = guard.check_path(&transfers_dir.to_string_lossy());
    if !dir_check.allowed {
        return Err("Transfer folder is blocked by PathGuard.".to_string());
    }

    let dir_canon = Path::new(&dir_check.canonical_path);
    fs::create_dir_all(dir_canon).map_err(|e| format!("Failed creating transfer dir: {e}"))?;

    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let file_name = format!("{stamp}_{}.bundle.json", sanitize_bundle_id(&bundle.bundle_id));
    let out_path = dir_canon.join(&file_name);
    let tmp_path = dir_canon.join(format!(".{file_name}.tmp"));

    let bytes = serde_json::to_vec_pretty(bundle)
        .map_err(|e| format!("Failed serializing offline bundle: {e}"))?;
    {
        let mut f = File::create(&tmp_path).map_err(|e| format!("Failed creating temp bundle: {e}"))?;
        f.write_all(&bytes).map_err(|e| format!("Failed writing temp bundle: {e}"))?;
        f.sync_all().map_err(|e| format!("Failed syncing temp bundle: {e}"))?;
    }
    fs::rename(&tmp_path, &out_path).map_err(|e| format!("Failed finalizing bundle: {e}"))?;

    summary.output_path = Some(format!("local_paths/transfers/{file_name}"));
    Ok(summary)
}
