//! Phase 16 — Scope lock enforcing canonical `PathGuard`, `restricted_paths`,
//! hard isolation of `local_paths/custom_phases/`, and `Max RAM (MB)` caps.

use crate::custom_phase_spec_parser::CustomPhaseSpec;
use crate::path_guard::{normalize_key, PathGuard};
use crate::quarantine_vault::is_quarantined_path;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScopeViolation {
    RamCapExceeded,
    RestrictedOrEscapedPath,
    IsolatedFolderAccess,
    OutsideDeclaredScope,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopeCheckResult {
    pub allowed: bool,
    pub violation: Option<ScopeViolation>,
    pub user_notice: String,
}

pub fn is_custom_phases_path(raw_path: &str) -> bool {
    let key = normalize_key(raw_path);
    key == "local_paths/custom_phases"
        || key.starts_with("local_paths/custom_phases/")
        || key.contains("/local_paths/custom_phases/")
}

pub struct ScopeLock<'a> {
    guard: &'a PathGuard,
    declared_keys: Vec<String>,
    max_ram_mb: u32,
}

impl<'a> ScopeLock<'a> {
    /// Validates every declared path in `spec` against `PathGuard`, `restricted_paths`,
    /// quarantine/custom_phases isolation rules, and the `Max RAM (MB)` cap.
    pub fn try_new(
        guard: &'a PathGuard,
        spec: &CustomPhaseSpec,
        estimated_ram_mb: u32,
        max_ram_mb: u32,
    ) -> Result<Self, ScopeCheckResult> {
        if max_ram_mb == 0 || estimated_ram_mb > max_ram_mb {
            return Err(ScopeCheckResult {
                allowed: false,
                violation: Some(ScopeViolation::RamCapExceeded),
                user_notice: "Phase stopped because it exceeds the configured Max RAM limit.".to_string(),
            });
        }

        let mut declared_keys = Vec::with_capacity(spec.allowed_paths.len());
        for raw in &spec.allowed_paths {
            if is_quarantined_path(raw) || is_custom_phases_path(raw) {
                return Err(ScopeCheckResult {
                    allowed: false,
                    violation: Some(ScopeViolation::IsolatedFolderAccess),
                    user_notice: "Phase blocked because an isolated system folder cannot be mounted.".to_string(),
                });
            }

            let check = guard.check_path(raw);
            if !check.allowed {
                return Err(ScopeCheckResult {
                    allowed: false,
                    violation: Some(ScopeViolation::RestrictedOrEscapedPath),
                    user_notice: "Phase blocked because a declared path is restricted or outside the workspace.".to_string(),
                });
            }

            declared_keys.push(normalize_key(&check.canonical_path));
        }

        Ok(Self {
            guard,
            declared_keys,
            max_ram_mb,
        })
    }

    pub fn max_ram_mb(&self) -> u32 {
        self.max_ram_mb
    }

    /// Confirms a runtime target path is allowed by `PathGuard` AND stays strictly
    /// within the user's explicitly declared `allowed_paths`.
    pub fn check_target(&self, target_path: &str, current_ram_mb: u32) -> ScopeCheckResult {
        if current_ram_mb > self.max_ram_mb {
            return ScopeCheckResult {
                allowed: false,
                violation: Some(ScopeViolation::RamCapExceeded),
                user_notice: "Action stopped because it exceeds the configured Max RAM limit.".to_string(),
            };
        }

        if is_quarantined_path(target_path) || is_custom_phases_path(target_path) {
            return ScopeCheckResult {
                allowed: false,
                violation: Some(ScopeViolation::IsolatedFolderAccess),
                user_notice: "Action blocked because an isolated system folder cannot be accessed.".to_string(),
            };
        }

        let check = self.guard.check_path(target_path);
        if !check.allowed {
            return ScopeCheckResult {
                allowed: false,
                violation: Some(ScopeViolation::RestrictedOrEscapedPath),
                user_notice: "Action blocked because the path is restricted or outside the workspace.".to_string(),
            };
        }

        let target_key = normalize_key(&check.canonical_path);
        let in_scope = self
            .declared_keys
            .iter()
            .any(|allowed_key| target_key == *allowed_key || target_key.starts_with(&format!("{allowed_key}/")));

        if !in_scope {
            return ScopeCheckResult {
                allowed: false,
                violation: Some(ScopeViolation::OutsideDeclaredScope),
                user_notice: "Action blocked because the file is outside this phase's allowed paths.".to_string(),
            };
        }

        ScopeCheckResult {
            allowed: true,
            violation: None,
            user_notice: "Target path is within phase scope.".to_string(),
        }
    }
}
