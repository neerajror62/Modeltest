use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskJournal {
    pub task_id: String,
    pub phase: String,
    pub active_platform: String,
    pub active_lang: String,
    pub mounted_partition: Option<String>,
    pub backup_snapshot_id: Option<String>,
    pub retry_count: u8,
    pub pending_user_verification: bool,
    pub updated_at: String,
}

/// Atomic write-ahead temp-file-rename persistence for task state JSON.
pub fn write_journal_atomic(path: &Path, journal: &TaskJournal) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(journal).map_err(|e| e.to_string())?;
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}
