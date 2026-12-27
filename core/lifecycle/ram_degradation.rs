use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum DegradationLevel {
    NOMINAL,
    TRIM_LOGS,
    SHRINK_CONTEXT,
    COOPERATIVE_PAUSE,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamStatus {
    pub used_mb: u32,
    pub max_ram_mb: u32,
    pub utilization_pct: u32,
    pub level: DegradationLevel,
    pub effective_context_tokens: usize,
    pub requires_cooperative_pause: bool,
}

/// Hard Max RAM (MB) degradation ladder:
/// trim verbose logs -> shrink context window -> cooperative pause/stop.
pub fn evaluate_ram_ladder(used_mb: u32, max_ram_mb: u32, base_tokens: usize) -> RamStatus {
    let cap = max_ram_mb.max(256);
    let pct = ((used_mb as u64 * 100) / cap as u64).min(200) as u32;

    if pct >= 95 {
        RamStatus {
            used_mb,
            max_ram_mb: cap,
            utilization_pct: pct,
            level: DegradationLevel::COOPERATIVE_PAUSE,
            effective_context_tokens: (base_tokens / 4).max(512),
            requires_cooperative_pause: true,
        }
    } else if pct >= 85 {
        RamStatus {
            used_mb,
            max_ram_mb: cap,
            utilization_pct: pct,
            level: DegradationLevel::SHRINK_CONTEXT,
            effective_context_tokens: (base_tokens / 2).max(1024),
            requires_cooperative_pause: false,
        }
    } else if pct >= 70 {
        RamStatus {
            used_mb,
            max_ram_mb: cap,
            utilization_pct: pct,
            level: DegradationLevel::TRIM_LOGS,
            effective_context_tokens: ((base_tokens * 4) / 5).max(2048),
            requires_cooperative_pause: false,
        }
    } else {
        RamStatus {
            used_mb,
            max_ram_mb: cap,
            utilization_pct: pct,
            level: DegradationLevel::NOMINAL,
            effective_context_tokens: base_tokens,
            requires_cooperative_pause: false,
        }
    }
}
