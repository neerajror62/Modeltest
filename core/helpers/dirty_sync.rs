use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Tracks content hashes inside `dirty_files.txt` to detect external file edits.
pub struct DirtySync {
    hashes: HashMap<String, String>,
}

impl Default for DirtySync {
    fn default() -> Self {
        Self::new()
    }
}

impl DirtySync {
    pub fn new() -> Self {
        Self {
            hashes: HashMap::new(),
        }
    }

    fn digest(content: &str) -> String {
        let mut h = Sha256::new();
        h.update(content.as_bytes());
        hex::encode(h.finalize())[..16].to_string()
    }

    pub fn record(&mut self, rel_path: &str, content: &str) {
        self.hashes.insert(rel_path.into(), Self::digest(content));
    }

    pub fn is_stale(&self, rel_path: &str, current_content: &str) -> bool {
        match self.hashes.get(rel_path) {
            Some(known) => known != &Self::digest(current_content),
            None => false,
        }
    }

    pub fn flush(&self, dirty_file: &Path) -> Result<(), String> {
        let mut lines = vec!["# Dirty files (path | sha256)".to_string()];
        for (p, h) in &self.hashes {
            lines.push(format!("{p} | {h}"));
        }
        let tmp = dirty_file.with_extension("txt.tmp");
        fs::write(&tmp, lines.join("\n") + "\n").map_err(|e| e.to_string())?;
        fs::rename(&tmp, dirty_file).map_err(|e| e.to_string())?;
        Ok(())
    }
}
