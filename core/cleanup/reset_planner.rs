//! Phase 17 — Dry-run reset planner for user-selected cleanup targets.
//! Protects `sources/` registries, `restricted_paths`, and `PathGuard`-blocked areas.

use crate::path_guard::{normalize_key, PathGuard};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CleanupTarget {
    RomCache,
    Mounts,
    Benchmarks,
    WorkspaceCache,
    LocalUninstall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedEntry {
    pub target: CleanupTarget,
    pub relative_path: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResetPlan {
    pub selected_targets: Vec<CleanupTarget>,
    pub planned_removals: Vec<PlannedEntry>,
    pub protected_paths: Vec<String>,
    pub skipped_paths: Vec<String>,
    pub dry_run: bool,
    pub user_notice: String,
}

/// Hard-deny check ensuring `local_paths/cleanup_logs/` is never mounted by compilers
/// or injected into model prompts.
pub fn is_cleanup_logs_path(raw_path: &str) -> bool {
    let key = normalize_key(raw_path);
    key == "local_paths/cleanup_logs"
        || key.starts_with("local_paths/cleanup_logs/")
        || key.contains("/local_paths/cleanup_logs/")
}

fn is_always_protected(rel_path: &str) -> bool {
    let key = normalize_key(rel_path);
    key == "sources"
        || key.starts_with("sources/")
        || key == "local_paths/restricted_paths.json"
        || key == "local_paths/backups"
        || key.starts_with("local_paths/backups/")
        || is_cleanup_logs_path(rel_path)
}

fn target_paths(target: CleanupTarget) -> &'static [&'static str] {
    match target {
        CleanupTarget::RomCache => &["local_paths/rom_cache"],
        CleanupTarget::Mounts => &["local_paths/mounts"],
        CleanupTarget::Benchmarks => &["local_paths/benchmarks"],
        CleanupTarget::WorkspaceCache => &["local_paths/workspaces"],
        CleanupTarget::LocalUninstall => &[
            "local_paths/rom_cache",
            "local_paths/mounts",
            "local_paths/benchmarks",
            "local_paths/journal",
            "local_paths/logs",
            "local_paths/models",
            "local_paths/quarantine",
            "local_paths/custom_phases",
        ],
    }
}

/// Builds a deterministic dry-run reset plan strictly for user-selected targets.
pub fn build_reset_plan(
    guard: &PathGuard,
    workspace_root: &Path,
    selected_targets: &[CleanupTarget],
) -> ResetPlan {
    let mut planned_removals = Vec::new();
    let mut skipped_paths = Vec::new();
    let mut seen = Vec::<String>::new();

    let protected_paths = vec![
        "sources/".to_string(),
        "local_paths/restricted_paths.json".to_string(),
        "local_paths/backups/".to_string(),
        "local_paths/cleanup_logs/".to_string(),
    ];

    for &target in selected_targets {
        for &rel in target_paths(target) {
            let key = normalize_key(rel);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);

            if is_always_protected(rel) {
                skipped_paths.push(rel.to_string());
                continue;
            }

            let check = guard.check_path(rel);
            if !check.allowed {
                skipped_paths.push(rel.to_string());
                continue;
            }

            let exists = workspace_root.join(rel).exists();
            planned_removals.push(PlannedEntry {
                target,
                relative_path: rel.to_string(),
                exists,
            });
        }
    }

    let user_notice = if planned_removals.is_empty() {
        "No removable paths matched the selected cleanup options.".to_string()
    } else {
        format!(
            "Dry-run ready: {} target folder(s) selected. Protected registries and restricted paths are preserved.",
            planned_removals.len()
        )
    };

    ResetPlan {
        selected_targets: selected_targets.to_vec(),
        planned_removals,
        protected_paths,
        skipped_paths,
        dry_run: true,
        user_notice,
    }
}
