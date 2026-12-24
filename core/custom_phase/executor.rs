//! Phase 16 — Single-run executor for strict user-defined custom phases.
//! Runs ONLY the declared phase once under existing backup-first and redacted audit rules.
//! Never spawns extra phases, extra files, or implicit background steps.

use crate::audit_logger::{format_redacted_entry, AuditEntry};
use crate::backup_gate::BackupGate;
use crate::custom_phase_spec_parser::parse_phase_spec;
use crate::path_guard::PathGuard;
use crate::scope_lock::ScopeLock;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExplicitFileChange {
    pub target_path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhaseStatus {
    Completed,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomPhaseResult {
    /// User-authored phase title (safe to show in UI).
    pub title: String,
    pub status: PhaseStatus,
    /// Short plain-language notice for the UI (no internal telemetry or hashes).
    pub user_notice: String,
    pub applied_count: usize,
    /// Backend-only redacted audit record (never rendered raw in the UI).
    pub audit_record: AuditEntry,
}

/// Executes a single user-authored custom phase strictly within its declared scope.
/// Applies only `explicit_changes` via the existing `BackupGate` when `user_confirmed` is true.
pub fn execute_custom_phase(
    guard: &PathGuard,
    backup_gate: &BackupGate,
    workspace_root: &Path,
    raw_spec_json: &str,
    explicit_changes: &[ExplicitFileChange],
    user_confirmed: bool,
    estimated_ram_mb: u32,
    max_ram_mb: u32,
) -> CustomPhaseResult {
    let spec = match parse_phase_spec(raw_spec_json) {
        Ok(s) => s,
        Err(_) => {
            let audit_record = format_redacted_entry(
                "CUSTOM_PHASE_REJECTED",
                "Rejected invalid or unapproved custom phase spec.",
                guard.restricted_paths(),
                workspace_root,
            );
            return CustomPhaseResult {
                title: "Custom Phase".to_string(),
                status: PhaseStatus::Blocked,
                user_notice: "Phase spec was rejected. Provide title, allowed paths, and instructions only.".to_string(),
                applied_count: 0,
                audit_record,
            };
        }
    };

    let scope = match ScopeLock::try_new(guard, &spec, estimated_ram_mb, max_ram_mb) {
        Ok(s) => s,
        Err(violation) => {
            let audit_record = format_redacted_entry(
                "CUSTOM_PHASE_BLOCKED",
                &format!("Blocked custom phase '{}': {}", spec.title, violation.user_notice),
                guard.restricted_paths(),
                workspace_root,
            );
            return CustomPhaseResult {
                title: spec.title,
                status: PhaseStatus::Blocked,
                user_notice: violation.user_notice,
                applied_count: 0,
                audit_record,
            };
        }
    };

    // Pre-validate EVERY requested change before writing anything (all-or-nothing scope gate).
    for change in explicit_changes {
        let check = scope.check_target(&change.target_path, estimated_ram_mb);
        if !check.allowed {
            let audit_record = format_redacted_entry(
                "CUSTOM_PHASE_SCOPE_DENY",
                &format!("Denied out-of-scope write in '{}'.", spec.title),
                guard.restricted_paths(),
                workspace_root,
            );
            return CustomPhaseResult {
                title: spec.title,
                status: PhaseStatus::Blocked,
                user_notice: check.user_notice,
                applied_count: 0,
                audit_record,
            };
        }
    }

    let mut applied_count = 0usize;
    if !explicit_changes.is_empty() {
        if !user_confirmed {
            let audit_record = format_redacted_entry(
                "CUSTOM_PHASE_AWAITING_CONFIRM",
                &format!("Backup confirmation required for '{}'.", spec.title),
                guard.restricted_paths(),
                workspace_root,
            );
            return CustomPhaseResult {
                title: spec.title,
                status: PhaseStatus::Blocked,
                user_notice: "Confirmation required before applying changes to allowed files.".to_string(),
                applied_count: 0,
                audit_record,
            };
        }

        for change in explicit_changes {
            match backup_gate.mutate_with_gate(guard, &change.target_path, &change.content, true) {
                Ok(_) => applied_count += 1,
                Err(_) => {
                    let audit_record = format_redacted_entry(
                        "CUSTOM_PHASE_WRITE_ERROR",
                        &format!("Backup-gated write failed in '{}' after {} file(s).", spec.title, applied_count),
                        guard.restricted_paths(),
                        workspace_root,
                    );
                    return CustomPhaseResult {
                        title: spec.title,
                        status: PhaseStatus::Blocked,
                        user_notice: "Phase stopped while saving a file. Existing backups are preserved.".to_string(),
                        applied_count,
                        audit_record,
                    };
                }
            }
        }
    }

    let audit_record = format_redacted_entry(
        "CUSTOM_PHASE_COMPLETED",
        &format!("Completed custom phase '{}' ({} file(s) updated).", spec.title, applied_count),
        guard.restricted_paths(),
        workspace_root,
    );

    CustomPhaseResult {
        title: spec.title,
        status: PhaseStatus::Completed,
        user_notice: if applied_count == 0 {
            "Phase completed with no file changes.".to_string()
        } else {
            format!("Phase completed ({applied_count} file(s) updated).")
        },
        applied_count,
        audit_record,
    }
}
