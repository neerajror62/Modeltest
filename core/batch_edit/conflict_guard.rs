//! Detects editor drafts, path changes and changes to the reviewed file content.
use crate::edit_plan::{
    checked_target, read_text, EditPlan, PlanRejectReason, PlanTarget, MAX_FILE_BYTES,
};
use crate::path_guard::{normalize_key, PathGuard};
use std::path::Path;

pub(crate) fn check_target(
    guard: &PathGuard,
    root: &Path,
    workspace: &Path,
    target: &PlanTarget,
    dirty: &[String],
) -> Result<(), PlanRejectReason> {
    let key = normalize_key(&target.spec.relative_path);
    if dirty.iter().any(|p| normalize_key(p) == key) {
        return Err(PlanRejectReason::Conflict);
    }
    let checked = checked_target(guard, root, workspace, &target.spec.relative_path)?;
    if checked != target.canonical || read_text(&checked, MAX_FILE_BYTES)? != target.before {
        return Err(PlanRejectReason::Conflict);
    }
    Ok(())
}

pub fn check_plan(
    guard: &PathGuard,
    root: &Path,
    plan: &EditPlan,
    dirty: &[String],
) -> Result<(), PlanRejectReason> {
    for target in &plan.targets {
        check_target(guard, root, &plan.workspace_root, target, dirty)?;
    }
    Ok(())
}
