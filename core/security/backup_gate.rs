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

impl BackupGate {
    /// Stages a unique byte-for-byte backup for a validated existing file.
    /// The caller retains this snapshot until the batch is finalized.
    pub(crate) fn stage_existing(
        &self, guard: &PathGuard, target: &Path, expected: &[u8],
    ) -> std::io::Result<tempfile::NamedTempFile> {
        use std::io::Write;
        checked_existing(guard, target, expected)?;
        let check = guard.check_path(&self.backups_dir.to_string_lossy());
        if !check.allowed || Path::new(&check.canonical_path) != self.backups_dir {
            return Err(std::io::Error::other("Invalid backup directory"));
        }
        let mut backup = tempfile::Builder::new().prefix("batch-backup-").tempfile_in(&self.backups_dir)?;
        if !guard.check_path(&backup.path().to_string_lossy()).allowed {
            return Err(std::io::Error::other("Backup blocked"));
        }
        backup.write_all(expected)?;
        backup.as_file().sync_all()?;
        Ok(backup)
    }
}

fn checked_existing(guard: &PathGuard, target: &Path, expected: &[u8]) -> std::io::Result<fs::Metadata> {
    use std::io::Read;
    let check = guard.check_path(&target.to_string_lossy());
    if !check.allowed || Path::new(&check.canonical_path) != target {
        return Err(std::io::Error::other("Target is unavailable"));
    }
    let file = fs::File::open(target)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() != expected.len() as u64 {
        return Err(std::io::Error::other("Target changed"));
    }
    let mut actual = Vec::new();
    file.take(expected.len().saturating_add(1) as u64).read_to_end(&mut actual)?;
    if actual != expected { return Err(std::io::Error::other("Target changed")); }
    Ok(metadata)
}

/// Shared patch gate primitive: guarded compare followed by an atomic replacement.
pub(crate) fn replace_existing(
    guard: &PathGuard, target: &Path, expected: &[u8], replacement: &[u8],
) -> std::io::Result<()> {
    use std::io::Write;
    let metadata = checked_existing(guard, target, expected)?;
    let dir = target.parent().ok_or_else(|| std::io::Error::other("Target has no parent"))?;
    let mut tmp = tempfile::Builder::new().prefix(".winengine-patch-").tempfile_in(dir)?;
    if !guard.check_path(&tmp.path().to_string_lossy()).allowed {
        return Err(std::io::Error::other("Patch blocked"));
    }
    tmp.write_all(replacement)?;
    tmp.as_file().set_permissions(metadata.permissions())?;
    tmp.as_file().sync_all()?;
    checked_existing(guard, target, expected)?;
    tmp.persist(target).map_err(|e| e.error)?;
    Ok(())
}

impl BackupGate {
    /// Atomic compare-and-replace for an existing editor file, after preserving
    /// a private recovery copy. Checks the reviewed content again before writing.
    pub fn save_reviewed_existing(
        &self, guard: &PathGuard, target: &Path, expected: &[u8], replacement: &[u8],
    ) -> std::io::Result<()> {
        let backup = self.stage_existing(guard, target, expected)?;
        // Keep the recovery copy before replacing the target. A failed write may
        // leave an unused backup, but never a mutation without a backup.
        backup.keep().map_err(|e| e.error)?;
        replace_existing(guard, target, expected, replacement)
    }
}
