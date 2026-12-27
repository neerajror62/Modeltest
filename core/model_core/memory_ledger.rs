//! Bounded, workspace-scoped conversation snapshots. Compiler leases never use this directory.
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MEMORY_DIR: &str = "local_paths/chat_memory";
const MAX_TURNS: usize = 8;
const MAX_FACTS: usize = 8;
const MAX_TEXT: usize = 2048;
const MAX_SNAPSHOT: u64 = 256 * 1024;
static SNAPSHOT_WRITE: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchOutcome {
    Applied,
    Cancelled,
    RolledBack,
}

#[derive(Serialize, Deserialize)]
struct BatchOutcomeEntry {
    outcome: BatchOutcome,
    paths: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct MemoryLedger {
    turns: VecDeque<(String, String)>,
    facts: VecDeque<(String, String)>,
    #[serde(default)]
    batch_outcomes: VecDeque<BatchOutcomeEntry>,
}

fn truncate(mut text: String, limit: usize) -> String {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

fn snapshot_path(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
    suffix: &str,
) -> Result<PathBuf, String> {
    if workspace.is_empty()
        || workspace.len() > 64
        || !workspace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err("Invalid workspace identifier.".into());
    }
    let root = root
        .canonicalize()
        .map_err(|_| "Chat storage unavailable.")?;
    let path = format!("{MEMORY_DIR}/session-{workspace}.{suffix}");
    let check = guard.check_path(&path);
    let expected = root.join(path);
    if !check.allowed
        || normalize_key(&check.canonical_path) != normalize_key(&expected.to_string_lossy())
    {
        return Err("Chat storage unavailable.".into());
    }
    // Also reject a dangling link, which canonicalization cannot resolve.
    if fs::symlink_metadata(&expected).is_ok_and(|m| !m.is_file()) {
        return Err("Chat storage unavailable.".into());
    }
    Ok(expected)
}

impl MemoryLedger {
    pub fn load(guard: &PathGuard, root: &Path, workspace: &str) -> Result<Self, String> {
        let path = snapshot_path(guard, root, workspace, "json")?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err("Chat storage unavailable.".into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_SNAPSHOT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Chat storage unavailable.")?;
        if bytes.len() as u64 > MAX_SNAPSHOT {
            return Err("Chat snapshot exceeds its size limit.".into());
        }
        let mut ledger: Self =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid chat snapshot.")?;
        ledger.prune();
        ledger.prune_batch_outcomes(usize::MAX);
        for (prompt, reply) in &mut ledger.turns {
            *prompt = truncate(
                redact_text(prompt, guard.restricted_paths(), root).redacted,
                MAX_TEXT,
            );
            *reply = truncate(
                redact_text(reply, guard.restricted_paths(), root).redacted,
                MAX_TEXT,
            );
        }
        for (key, value) in &mut ledger.facts {
            *key = truncate(
                redact_text(key, guard.restricted_paths(), root).redacted,
                64,
            );
            *value = truncate(
                redact_text(value, guard.restricted_paths(), root).redacted,
                256,
            );
        }
        for entry in &mut ledger.batch_outcomes {
            entry.paths.retain(|path| {
                crate::edit_plan::is_project_relative(path)
                    && redact_text(path, guard.restricted_paths(), root).redacted == *path
            });
            entry.paths.truncate(crate::edit_plan::DEFAULT_MAX_FILES);
        }
        Ok(ledger)
    }

    fn prune(&mut self) {
        while self.turns.len() > MAX_TURNS {
            self.turns.pop_front();
        }
        while self.facts.len() > MAX_FACTS {
            self.facts.pop_front();
        }
    }

    /// The previous user message, used to resolve follow-ups.
    pub fn last_prompt(&self) -> Option<&str> {
        self.turns.back().map(|(prompt, _)| prompt.as_str())
    }

    pub fn record_turn(&mut self, guard: &PathGuard, root: &Path, prompt: &str, reply: &str) {
        let clean = |text| {
            truncate(
                redact_text(text, guard.restricted_paths(), root).redacted,
                MAX_TEXT,
            )
        };
        self.turns.push_back((clean(prompt), clean(reply)));
        self.prune();
    }

    pub fn remember_fact(&mut self, guard: &PathGuard, root: &Path, key: &str, value: &str) {
        let key = truncate(
            redact_text(key, guard.restricted_paths(), root).redacted,
            64,
        );
        let value = truncate(
            redact_text(value, guard.restricted_paths(), root).redacted,
            256,
        );
        self.facts.retain(|(existing, _)| existing != &key);
        self.facts.push_back((key, value));
        self.prune();
    }

    /// Persisted outcomes never enter the model prompt.
    pub fn context_json(&self) -> String {
        #[derive(Serialize)]
        struct PromptMemory<'a> {
            turns: &'a VecDeque<(String, String)>,
            facts: &'a VecDeque<(String, String)>,
        }
        serde_json::to_string(&PromptMemory {
            turns: &self.turns,
            facts: &self.facts,
        })
        .unwrap_or_default()
    }

    pub fn latest_batch_outcome(&self) -> Option<(BatchOutcome, &[String])> {
        self.batch_outcomes
            .back()
            .map(|e| (e.outcome, e.paths.as_slice()))
    }

    pub fn record_batch_outcome<'a>(
        &mut self,
        outcome: BatchOutcome,
        paths: impl Iterator<Item = &'a str>,
        available_bytes: usize,
    ) {
        let paths = paths
            .filter(|path| crate::edit_plan::is_project_relative(path))
            .take(crate::edit_plan::DEFAULT_MAX_FILES)
            .map(str::to_owned)
            .collect();
        self.batch_outcomes
            .push_back(BatchOutcomeEntry { outcome, paths });
        self.prune_batch_outcomes(available_bytes);
    }

    pub fn prune_batch_outcomes(&mut self, available_bytes: usize) {
        let limit = (available_bytes / (1024 * 1024)).min(4);
        while self.batch_outcomes.len() > limit {
            self.batch_outcomes.pop_front();
        }
    }

    pub fn save(&self, guard: &PathGuard, root: &Path, workspace: &str) -> Result<(), String> {
        let _lock = SNAPSHOT_WRITE
            .lock()
            .map_err(|_| "Chat storage unavailable.")?;
        let target = snapshot_path(guard, root, workspace, "json")?;
        let staging = snapshot_path(guard, root, workspace, "tmp")?;
        let dir = target.parent().ok_or("Chat storage unavailable.")?;
        fs::create_dir(dir)
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(e)
                }
            })
            .map_err(|_| "Chat storage unavailable.")?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&staging)
            .map_err(|_| "Chat snapshot is busy.")?;
        let result = (|| -> Result<(), String> {
            let bytes =
                serde_json::to_vec(self).map_err(|_| "Chat snapshot could not be encoded.")?;
            if bytes.len() as u64 > MAX_SNAPSHOT {
                return Err("Chat snapshot exceeds its size limit.".into());
            }
            file.write_all(&bytes)
                .and_then(|()| file.sync_all())
                .map_err(|_| "Chat snapshot write failed.")?;
            drop(file);
            fs::rename(&staging, &target).map_err(|_| "Chat snapshot could not be replaced.".into())
        })();
        if result.is_err() {
            let _ = fs::remove_file(staging);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_prune_and_isolate_workspaces() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("local_paths")).unwrap();
        let guard = PathGuard::new(root.path().into(), None);
        let mut memory = MemoryLedger::default();
        for index in 0..12 {
            memory.record_turn(&guard, root.path(), &format!("turn {index}"), "reply");
        }
        memory.save(&guard, root.path(), "alpha").unwrap();
        let mut loaded = MemoryLedger::load(&guard, root.path(), "alpha").unwrap();
        assert_eq!(loaded.turns.len(), MAX_TURNS);
        assert_eq!(loaded.turns[0].0, "turn 4");
        assert!(MemoryLedger::load(&guard, root.path(), "beta")
            .unwrap()
            .turns
            .is_empty());
        assert!(MemoryLedger::load(&guard, root.path(), "../alpha").is_err());
        loaded.remember_fact(&guard, root.path(), "language", "rust");
        loaded.save(&guard, root.path(), "alpha").unwrap();
        assert_eq!(
            MemoryLedger::load(&guard, root.path(), "alpha")
                .unwrap()
                .facts[0]
                .1,
            "rust"
        );
    }
}
