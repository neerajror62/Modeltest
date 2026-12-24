//! Validated, workspace-local batch edits. Unvalidated proposals never reach the writer.
use crate::batch_planner_hook::TargetEditSpec;
use crate::path_guard::{normalize_key, resolve_canonical, PathGuard};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const PLAN_DIR: &str = "local_paths/batch_plans";
pub const DEFAULT_MAX_FILES: usize = 10;
pub(crate) const MAX_FILE_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanRejectReason {
    EngineUnavailable,
    RamLimit,
    InvalidSize,
    InvalidTarget,
    RestrictedTarget,
    DuplicateTarget,
    DependencyCycle,
    MissingDependent,
    InvalidSymbolChange,
    Conflict,
    InvalidDraft,
    StorageUnavailable,
}

pub struct EditPlan {
    pub(crate) workspace: String,
    pub(crate) workspace_root: PathBuf,
    pub(crate) targets: Vec<PlanTarget>,
    pub(crate) memory_bytes: usize,
    pub(crate) language: String,
}

pub(crate) struct PlanTarget {
    pub(crate) spec: TargetEditSpec,
    pub(crate) canonical: PathBuf,
    pub(crate) before: String,
}

impl EditPlan {
    pub fn workspace(&self) -> &str {
        &self.workspace
    }
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.targets.iter().map(|t| t.spec.relative_path.as_str())
    }
}

pub(crate) fn validate_targets(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
    targets: Vec<TargetEditSpec>,
    max_files: usize,
    budget: usize,
    language: String,
    mut allowed_to_continue: impl FnMut() -> bool,
) -> Result<EditPlan, PlanRejectReason> {
    if targets.len() < 2 || targets.len() > max_files.min(DEFAULT_MAX_FILES) {
        return Err(PlanRejectReason::InvalidSize);
    }
    let workspace_root = managed_workspace(guard, root, workspace)?;
    let mut seen = BTreeSet::new();
    let mut memory_bytes = 0usize;
    let mut checked = Vec::with_capacity(targets.len());
    for spec in targets {
        if !allowed_to_continue() {
            return Err(PlanRejectReason::EngineUnavailable);
        }
        let canonical = checked_target(guard, root, &workspace_root, &spec.relative_path)?;
        if !seen.insert(normalize_key(&canonical.to_string_lossy())) {
            return Err(PlanRejectReason::DuplicateTarget);
        }
        if spec.replacement.len() > MAX_FILE_BYTES || spec.replacement.contains('\0') {
            return Err(PlanRejectReason::InvalidSize);
        }
        let before = read_text(&canonical, MAX_FILE_BYTES)?;
        if before == spec.replacement {
            return Err(PlanRejectReason::InvalidDraft);
        }
        memory_bytes = memory_bytes
            .checked_add(before.len())
            .and_then(|n| n.checked_add(spec.replacement.len()))
            .ok_or(PlanRejectReason::RamLimit)?;
        if memory_bytes.saturating_mul(3) > budget {
            return Err(PlanRejectReason::RamLimit);
        }
        checked.push(PlanTarget {
            spec,
            canonical,
            before,
        });
    }
    Ok(EditPlan {
        workspace: workspace.into(),
        workspace_root,
        targets: checked,
        memory_bytes,
        language,
    })
}

fn invalid_component(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("").trim_end_matches(' ');
    matches!(p, "" | "." | "..")
        || p.ends_with(['.', ' '])
        || p.starts_with(' ')
        || p.chars()
            .any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
        || matches!(
            lower.as_str(),
            ".git"
                | ".env"
                | "local_paths"
                | "node_modules"
                | "target"
                | "backups"
                | "restricted_paths.json"
                | "restricted_paths.override.json"
                | "dirty_files.txt"
                | "project_graph.json"
                | "animations.index.json"
        )
        || lower.starts_with(".env.")
        || matches!(stem, "con" | "prn" | "aux" | "nul")
        || ((stem.starts_with("com") || stem.starts_with("lpt"))
            && stem[3..]
                .chars()
                .all(|c| c.is_ascii_digit() || "¹²³".contains(c))
            && stem.len() > 3)
}

pub fn is_project_relative(path: &str) -> bool {
    !path.is_empty() && path.len() <= 240 && path.split('/').all(|p| !invalid_component(p))
}

pub fn managed_workspace(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
) -> Result<PathBuf, PlanRejectReason> {
    if workspace.is_empty()
        || workspace.len() > 64
        || !workspace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err(PlanRejectReason::InvalidTarget);
    }
    let root = root
        .canonicalize()
        .map_err(|_| PlanRejectReason::InvalidTarget)?;
    let candidate = root.join("local_paths/workspaces").join(workspace);
    let check = guard.check_path(&candidate.to_string_lossy());
    if !check.allowed
        || normalize_key(&check.canonical_path) != normalize_key(&candidate.to_string_lossy())
        || !candidate.is_dir()
    {
        return Err(PlanRejectReason::RestrictedTarget);
    }
    Ok(candidate)
}

#[derive(Deserialize)]
struct OverrideRules {
    additional_restricted_paths: Vec<String>,
}

pub fn checked_target(
    guard: &PathGuard,
    root: &Path,
    workspace: &Path,
    relative: &str,
) -> Result<PathBuf, PlanRejectReason> {
    if !is_project_relative(relative) {
        return Err(PlanRejectReason::InvalidTarget);
    }
    let requested = workspace.join(relative);
    let current = requested
        .canonicalize()
        .map_err(|_| PlanRejectReason::InvalidTarget)?;
    let check = guard.check_path(&requested.to_string_lossy());
    if !check.allowed
        || !current.starts_with(workspace)
        || normalize_key(&current.to_string_lossy()) != normalize_key(&requested.to_string_lossy())
        || normalize_key(&check.canonical_path) != normalize_key(&current.to_string_lossy())
    {
        return Err(PlanRejectReason::RestrictedTarget);
    }
    let override_path = workspace.join("restricted_paths.override.json");
    match fs::symlink_metadata(&override_path) {
        Ok(meta) => {
            let rule_check = guard.check_path(&override_path.to_string_lossy());
            if !meta.is_file()
                || !rule_check.allowed
                || normalize_key(&rule_check.canonical_path)
                    != normalize_key(&override_path.to_string_lossy())
            {
                return Err(PlanRejectReason::RestrictedTarget);
            }
            let raw = read_text(&override_path, 32 * 1024)?;
            let rules: OverrideRules =
                serde_json::from_str(&raw).map_err(|_| PlanRejectReason::RestrictedTarget)?;
            let key = normalize_key(&current.to_string_lossy());
            for rule in rules.additional_restricted_paths {
                if rule.trim().is_empty() {
                    continue;
                }
                for base in [root, workspace] {
                    let blocked = normalize_key(&resolve_canonical(&rule, base).to_string_lossy());
                    if key == blocked || key.starts_with(&format!("{blocked}/")) {
                        return Err(PlanRejectReason::RestrictedTarget);
                    }
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(PlanRejectReason::RestrictedTarget),
    }
    Ok(current)
}

pub(crate) fn read_text(path: &Path, limit: usize) -> Result<String, PlanRejectReason> {
    if !fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= limit as u64) {
        return Err(PlanRejectReason::InvalidSize);
    }
    let file = File::open(path).map_err(|_| PlanRejectReason::InvalidTarget)?;
    let mut text = String::new();
    file.take(limit as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| PlanRejectReason::InvalidTarget)?;
    if text.len() > limit || text.contains('\0') {
        return Err(PlanRejectReason::InvalidSize);
    }
    Ok(text)
}
