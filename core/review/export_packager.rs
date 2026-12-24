//! Phase 13 — Sanitized workspace export packager.
//! Strips internal caches, backup vaults, restricted paths, and secret patterns before packaging.

use crate::path_guard::PathGuard;
use crate::redactor::redact_text;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

const EXCLUDED_SEGMENTS: &[&str] = &[
    "local_paths/chat_memory",
    "local_paths/batch_plans",
    "local_paths/rom_cache",
    "local_paths/backups",
    "local_paths/cleanup_logs",
    "local_paths/custom_phases",
    "local_paths/journal",
    "local_paths/logs",
    "local_paths/models",
    "local_paths/mounts",
    "local_paths/quarantine",
    "local_paths/terminals",
    "local_paths/transfers",
    "local_paths/restricted_paths.json",
    "restricted_paths.override.json",
    ".env",
    ".git",
    ".aistudio",
    "node_modules",
    "target",
    "dist",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportedFile {
    pub relative_path: String,
    pub sha256: String,
    pub bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportPackageManifest {
    pub workspace_id: String,
    pub included_files: Vec<ExportedFile>,
    pub excluded_count: usize,
    pub redacted_entries: usize,
}

fn should_exclude_internal(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/").to_lowercase();
    EXCLUDED_SEGMENTS.iter().any(|seg| {
        norm == *seg || norm.starts_with(&format!("{seg}/")) || norm.contains(&format!("/{seg}"))
    })
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

/// Validates and packages workspace source files into a sanitized manifest.
/// Automatically drops internal caches, backups, restricted paths, and scrubs secrets.
pub fn build_sanitized_export(
    workspace_id: &str,
    guard: &PathGuard,
    workspace_root: &Path,
    files: &[(&str, &str)],
) -> ExportPackageManifest {
    let mut included_files = Vec::new();
    let mut excluded_count = 0usize;
    let mut redacted_entries = 0usize;

    for (rel_path, content) in files {
        let p = Path::new(rel_path);
        if p.is_absolute() || should_exclude_internal(rel_path) {
            excluded_count += 1;
            continue;
        }
        if !guard.check_path(rel_path).allowed {
            excluded_count += 1;
            continue;
        }

        let res = redact_text(content, guard.restricted_paths(), workspace_root);
        if res.redaction_count > 0 {
            redacted_entries += res.redaction_count;
        }

        included_files.push(ExportedFile {
            relative_path: rel_path.replace('\\', "/"),
            sha256: sha256_hex(&res.redacted),
            bytes: res.redacted.len(),
        });
    }

    ExportPackageManifest {
        workspace_id: workspace_id.to_string(),
        included_files,
        excluded_count,
        redacted_entries,
    }
}
