use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryReport {
    pub incomplete_staging_removed: Vec<String>,
    pub temp_files_removed: Vec<String>,
    pub safe_to_resume: bool,
}

/// Startup recovery cleaning incomplete `staging/` directories and orphaned `.tmp` files.
pub fn recover_on_startup(local_paths_root: &Path) -> RecoveryReport {
    let mut staging_removed = Vec::new();
    let mut tmp_removed = Vec::new();

    let staging_dir = local_paths_root.join("rom_cache/staging");
    if let Ok(entries) = fs::read_dir(&staging_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".gitkeep" {
                continue;
            }
            let p = entry.path();
            let res = if p.is_dir() {
                fs::remove_dir_all(&p)
            } else {
                fs::remove_file(&p)
            };
            if res.is_ok() {
                staging_removed.push(name);
            }
        }
    }

    if let Ok(entries) = fs::read_dir(local_paths_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("tmp") {
                if fs::remove_file(&p).is_ok() {
                    tmp_removed.push(p.to_string_lossy().into_owned());
                }
            }
        }
    }

    RecoveryReport {
        incomplete_staging_removed: staging_removed,
        temp_files_removed: tmp_removed,
        safe_to_resume: true,
    }
}
