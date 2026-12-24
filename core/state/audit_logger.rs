use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::redactor::redact_text;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub timestamp: String,
    pub event: String,
    pub detail: String,
    pub redaction_count: usize,
}

/// Structured audit logger strictly routing every entry through `redactor`.
pub fn format_redacted_entry(
    event: &str,
    raw_detail: &str,
    restricted_paths: &[String],
    workspace_root: &Path,
) -> AuditEntry {
    let res = redact_text(raw_detail, restricted_paths, workspace_root);
    AuditEntry {
        timestamp: chrono::Utc::now().to_rfc3339(),
        event: event.into(),
        detail: res.redacted,
        redaction_count: res.redaction_count,
    }
}
