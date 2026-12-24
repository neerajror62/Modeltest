use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchGuardCheck {
    pub can_switch: bool,
    pub reason: String,
}

/// Phase 11: Safe workspace switch guard preventing context bleed or mid-build corruption.
pub fn validate_workspace_switch(
    has_active_compiler_lease: bool,
    has_unflushed_dirty_files: bool,
    engine_is_mid_write: bool,
) -> SwitchGuardCheck {
    if has_active_compiler_lease {
        return SwitchGuardCheck {
            can_switch: false,
            reason: "Cannot switch workspace while a compiler partition lease is active.".into(),
        };
    }
    if engine_is_mid_write {
        return SwitchGuardCheck {
            can_switch: false,
            reason: "Wait for active atomic file write to complete before switching.".into(),
        };
    }
    if has_unflushed_dirty_files {
        return SwitchGuardCheck {
            can_switch: false,
            reason: "Flush or snapshot dirty workspace files before switching.".into(),
        };
    }
    SwitchGuardCheck {
        can_switch: true,
        reason: "Workspace boundary clean; safe to swap isolated context.".into(),
    }
}
