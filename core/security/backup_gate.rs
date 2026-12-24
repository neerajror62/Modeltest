use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

use crate::path_guard::PathGuard;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupSnapshot {
    pub snapshot_id: String,
    pub target_path: String,
    pub backup_file: String,
    pub created_at: String,
    pub size_bytes: usize,
    pub sha256: String,
}

/// Backup-first confirmation gate writing timestamped SHA-256 verified snapshots
/// into `local_paths/backups/` prior to any file mutation.
pub struct BackupGate {
    backups_dir: PathBuf,
}

impl BackupGate {
    pub fn new(backups_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&backups_dir);
        Self { backups_dir }
    }

    pub fn mutate_with_gate(
        &self,
        guard: &PathGuard,
        target_rel: &str,
        new_content: &str,
        user_confirmed: bool,
    ) -> Result<BackupSnapshot, String> {
        if !user_confirmed {
            return Err("Backup-first confirmation required before file mutation.".into());
        }

        let check = guard.check_path(target_rel);
        if !check.allowed {
            return Err(format!("PathGuard denied mutation: {}", check.reason));
        }

        let target_path = Path::new(&check.canonical_path);
        let original = if target_path.exists() {
            fs::read(target_path).map_err(|e| e.to_string())?
        } else {
            Vec::new()
        };

        let mut hasher = Sha256::new();
        hasher.update(&original);
        let sha_hex = hex::encode(hasher.finalize());

        let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let snapshot_id = format!("bak-{stamp}-{}", &sha_hex[..6]);
        let backup_name = format!("{snapshot_id}.bak");
        let backup_full = self.backups_dir.join(&backup_name);
        fs::create_dir_all(&self.backups_dir).map_err(|e| e.to_string())?;
        fs::write(&backup_full, &original).map_err(|e| e.to_string())?;

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = target_path.with_extension("tmp");
        fs::write(&tmp, new_content.as_bytes()).map_err(|e| e.to_string())?;
        fs::rename(&tmp, target_path).map_err(|e| e.to_string())?;

        Ok(BackupSnapshot {
            snapshot_id,
            target_path: target_rel.to_string(),
            backup_file: backup_full.to_string_lossy().into_owned(),
            created_at: chrono::Utc::now().to_rfc3339(),
            size_bytes: original.len(),
            sha256: sha_hex,
        })
    }
}
