use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

const SEVEN_DAYS_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncDecision {
    pub status: String,
    pub next_language: Option<String>,
    pub staging_target: Option<String>,
}

/// 7-day scheduler selecting ONE stale language at a time for `staging/` atomic swap.
pub fn select_next_sync_language(
    entries: &[(&str, &str)],
    now: DateTime<Utc>,
    cooperatively_paused: bool,
) -> SyncDecision {
    if cooperatively_paused {
        return SyncDecision {
            status: "COOPERATIVELY_PAUSED".into(),
            next_language: None,
            staging_target: None,
        };
    }

    for (lang, last_synced_rfc3339) in entries {
        let is_due = DateTime::parse_from_rfc3339(last_synced_rfc3339)
            .map(|dt| (now - dt.with_timezone(&Utc)).num_seconds() >= SEVEN_DAYS_SECS)
            .unwrap_or(true);
        if is_due {
            return SyncDecision {
                status: "DUE_SINGLE_LANGUAGE".into(),
                next_language: Some((*lang).to_string()),
                staging_target: Some(format!("local_paths/rom_cache/staging/{lang}")),
            };
        }
    }

    SyncDecision {
        status: "UP_TO_DATE".into(),
        next_language: None,
        staging_target: None,
    }
}
