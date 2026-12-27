//! Bounded, PathGuard-enforced self-learning & self-improvement loop.
//! Quantized base model weights stay strictly frozen/read-only.
//! Improvements are recorded as capped local typo rules, rejected-intent guards,
//! compile/diff/baseline feedback, and quarantine-gated rulebook hints.

use crate::artifact_verifier::{verify_artifact, ArtifactManifest, ManifestArtifactEntry};
use crate::hindi_locale::ReplyLocale;
use crate::path_guard::{normalize_key, PathGuard};
use crate::quarantine_vault::{is_quarantined_path, quarantine_artifact};
use crate::redactor::redact_text;
use crate::web_workflow_trainer::{CompactWorkflowGraph, WebWorkflowEntry, WebWorkflowStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const LEARNED_PATTERNS_PATH: &str = "local_paths/rom_cache/learned_patterns.json";
pub const LEARNED_PATTERNS_PROVENANCE_PATH: &str =
    "local_paths/rom_cache/learned_patterns.manifest.json";
pub const BASELINE_STORE_PATH: &str = "local_paths/rom_cache/baseline_store.json";
pub const QUARANTINE_ROOT_REL: &str = "local_paths/quarantine";

const MAX_STORE_BYTES: u64 = 64 * 1024;
const MAX_TYPO_ENTRIES: usize = 64;
const MAX_REJECTED_INTENTS: usize = 48;
const MAX_RULEBOOK_HINTS: usize = 48;
const MAX_TEXT_FIELD: usize = 200;
const QUARANTINE_FAILURE_THRESHOLD: u32 = 3;

static STORE_IO_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffFeedbackDecision {
    Accepted,
    Rejected,
    RolledBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypoCorrection {
    pub typo: String,
    pub canonical: String,
    pub confirmed_count: u32,
    pub failure_count: u32,
    #[serde(default)]
    pub quarantined: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedIntentRecord {
    pub prompt_pattern: String,
    pub wrong_intent: String,
    pub preferred_intent: String,
    pub reject_count: u32,
    #[serde(default)]
    pub quarantined: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulebookHint {
    pub id: String,
    pub scope: String,
    pub hint: String,
    pub source: String,
    pub score: i32,
    pub successes: u32,
    pub failures: u32,
    #[serde(default)]
    pub quarantined: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackStats {
    pub compile_scans: u32,
    pub compile_clean_runs: u32,
    pub compile_issues_seen: u32,
    pub diffs_accepted: u32,
    pub diffs_rejected: u32,
    pub diff_rollbacks: u32,
    pub baseline_regressions: u32,
    pub quarantined_patterns: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedPatternsStore {
    pub schema_version: u32,
    pub weights_frozen: bool,
    #[serde(default)]
    pub typo_corrections: Vec<TypoCorrection>,
    #[serde(default)]
    pub rejected_intents: Vec<RejectedIntentRecord>,
    #[serde(default)]
    pub ranked_hints: Vec<RulebookHint>,
    #[serde(default)]
    pub stats: FeedbackStats,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfLearningSummary {
    pub weights_frozen: bool,
    pub active_typo_rules: usize,
    pub active_rejected_guards: usize,
    pub active_hints: usize,
    pub quarantined_items: usize,
    pub compile_scans: u32,
    pub diffs_accepted: u32,
    pub diffs_rejected: u32,
    pub diff_rollbacks: u32,
    pub baseline_regressions: u32,
}

impl Default for LearnedPatternsStore {
    fn default() -> Self {
        let mut store = Self {
            schema_version: 1,
            weights_frozen: true,
            typo_corrections: Vec::new(),
            rejected_intents: Vec::new(),
            ranked_hints: Vec::new(),
            stats: FeedbackStats::default(),
        };
        store.seed_default_typos();
        store
    }
}

fn clean_field(raw: &str, max_len: usize) -> String {
    let trimmed: String = raw
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut end = max_len.min(trimmed.len());
    while !trimmed.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    trimmed[..end].to_owned()
}

fn checked_rom_file(guard: &PathGuard, root: &Path, rel: &str) -> Result<PathBuf, String> {
    if is_quarantined_path(rel) {
        return Err("Quarantined path is blocked.".to_owned());
    }
    let canon_root = root
        .canonicalize()
        .map_err(|_| "ROM cache root is unavailable.".to_owned())?;
    let expected = canon_root.join(rel);
    let check = guard.check_path(rel);
    if !check.allowed
        || normalize_key(&check.canonical_path) != normalize_key(&expected.to_string_lossy())
    {
        return Err("ROM cache path is blocked by workspace security policy.".to_owned());
    }
    if fs::symlink_metadata(&expected).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Symbolic links are not permitted in ROM cache.".to_owned());
    }
    Ok(expected)
}

fn compute_sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn load_provenance_manifest(
    guard: &PathGuard,
    root: &Path,
) -> Option<ArtifactManifest> {
    let path = checked_rom_file(guard, root, LEARNED_PATTERNS_PROVENANCE_PATH).ok()?;
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_STORE_BYTES {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<ArtifactManifest>(&raw).ok()
}

fn write_atomic_bytes(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = target
        .parent()
        .ok_or_else(|| "ROM cache directory missing.".to_owned())?;
    fs::create_dir_all(dir).map_err(|_| "Could not create ROM cache directory.".to_owned())?;
    let stem = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("learned_patterns");
    let staging = dir.join(format!("{stem}.tmp"));
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&staging)
        .map_err(|_| "Could not stage learned patterns file.".to_owned())?;
    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = fs::remove_file(&staging);
        return Err(format!("Could not write learned patterns file: {err}"));
    }
    drop(file);
    fs::rename(&staging, target).map_err(|_| {
        let _ = fs::remove_file(&staging);
        "Could not persist learned patterns file.".to_owned()
    })
}

impl LearnedPatternsStore {
    fn seed_default_typos(&mut self) {
        const DEFAULTS: &[(&str, &str)] = &[
            ("chack", "check"),
            ("cek", "check"),
            ("cane", "can"),
            ("cretae", "create"),
            ("improv", "improve"),
            ("architecure", "architecture"),
        ];
        for (typo, canonical) in DEFAULTS {
            if !self
                .typo_corrections
                .iter()
                .any(|entry| entry.typo.eq_ignore_ascii_case(typo))
            {
                self.typo_corrections.push(TypoCorrection {
                    typo: (*typo).to_owned(),
                    canonical: (*canonical).to_owned(),
                    confirmed_count: 1,
                    failure_count: 0,
                    quarantined: false,
                });
            }
        }
    }

    pub fn enforce_bounds_and_redact(&mut self, guard: &PathGuard, root: &Path) {
        self.schema_version = 1;
        // Quantized base weights must remain strictly frozen.
        self.weights_frozen = true;

        for entry in &mut self.typo_corrections {
            entry.typo = clean_field(&entry.typo.to_ascii_lowercase(), 48);
            entry.canonical = clean_field(&entry.canonical.to_ascii_lowercase(), 48);
            if entry.failure_count >= QUARANTINE_FAILURE_THRESHOLD
                || entry.typo.is_empty()
                || entry.canonical.is_empty()
            {
                entry.quarantined = true;
            }
        }
        self.typo_corrections
            .retain(|e| !e.typo.is_empty() && !e.canonical.is_empty());
        if self.typo_corrections.len() > MAX_TYPO_ENTRIES {
            self.typo_corrections
                .drain(..self.typo_corrections.len() - MAX_TYPO_ENTRIES);
        }

        for rec in &mut self.rejected_intents {
            let safe_pat = redact_text(&rec.prompt_pattern, guard.restricted_paths(), root).redacted;
            rec.prompt_pattern = clean_field(&safe_pat.to_ascii_lowercase(), MAX_TEXT_FIELD);
            rec.wrong_intent = clean_field(&rec.wrong_intent, 64);
            rec.preferred_intent = clean_field(&rec.preferred_intent, 64);
        }
        self.rejected_intents
            .retain(|r| !r.prompt_pattern.is_empty() && !r.wrong_intent.is_empty());
        if self.rejected_intents.len() > MAX_REJECTED_INTENTS {
            self.rejected_intents
                .drain(..self.rejected_intents.len() - MAX_REJECTED_INTENTS);
        }

        for hint in &mut self.ranked_hints {
            hint.id = clean_field(&hint.id, 64);
            hint.scope = clean_field(&hint.scope.to_ascii_lowercase(), 48);
            let safe_hint = redact_text(&hint.hint, guard.restricted_paths(), root).redacted;
            hint.hint = clean_field(&safe_hint, MAX_TEXT_FIELD);
            hint.source = clean_field(&hint.source, 32);
            if hint.failures >= QUARANTINE_FAILURE_THRESHOLD || hint.score <= -5 {
                hint.quarantined = true;
            }
        }
        self.ranked_hints
            .retain(|h| !h.id.is_empty() && !h.hint.is_empty());
        self.ranked_hints.sort_by(|a, b| {
            a.quarantined
                .cmp(&b.quarantined)
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| b.successes.cmp(&a.successes))
        });
        if self.ranked_hints.len() > MAX_RULEBOOK_HINTS {
            self.ranked_hints.truncate(MAX_RULEBOOK_HINTS);
        }
    }

    /// Loads `local_paths/rom_cache/learned_patterns.json` after verifying bounds & provenance.
    /// Corrupted or unverified stores are quarantined cleanly and reset to bounded defaults.
    pub fn load_or_default(guard: &PathGuard, root: &Path) -> Self {
        let Ok(_lock) = STORE_IO_LOCK.lock() else {
            return Self::default();
        };
        let Ok(target) = checked_rom_file(guard, root, LEARNED_PATTERNS_PATH) else {
            return Self::default();
        };
        if !target.exists() {
            return Self::default();
        }

        // Provenance gate against sidecar manifest if registered.
        if let Some(manifest) = load_provenance_manifest(guard, root) {
            let verification = verify_artifact(guard, &manifest, "learned_patterns", &target);
            if !verification.valid {
                let q_root = root.join(QUARANTINE_ROOT_REL);
                let _ = quarantine_artifact(
                    guard,
                    root,
                    &q_root,
                    "learned_patterns",
                    &target,
                    "learned_patterns_provenance_mismatch",
                );
                let mut clean = Self::default();
                clean.stats.quarantined_patterns += 1;
                return clean;
            }
        }

        let Ok(file) = File::open(&target) else {
            return Self::default();
        };
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_STORE_BYTES)
        {
            let q_root = root.join(QUARANTINE_ROOT_REL);
            let _ = quarantine_artifact(
                guard,
                root,
                &q_root,
                "learned_patterns",
                &target,
                "learned_patterns_size_exceeded",
            );
            let mut clean = Self::default();
            clean.stats.quarantined_patterns += 1;
            return clean;
        }

        let mut bytes = Vec::new();
        if file
            .take(MAX_STORE_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_STORE_BYTES
        {
            return Self::default();
        }

        let Ok(mut store) = serde_json::from_slice::<Self>(&bytes) else {
            let q_root = root.join(QUARANTINE_ROOT_REL);
            let _ = quarantine_artifact(
                guard,
                root,
                &q_root,
                "learned_patterns",
                &target,
                "learned_patterns_corrupt_json",
            );
            let mut clean = Self::default();
            clean.stats.quarantined_patterns += 1;
            return clean;
        };

        if !store.weights_frozen {
            let q_root = root.join(QUARANTINE_ROOT_REL);
            let _ = quarantine_artifact(
                guard,
                root,
                &q_root,
                "learned_patterns",
                &target,
                "learned_patterns_frozen_weights_violation",
            );
            let mut clean = Self::default();
            clean.stats.quarantined_patterns += 1;
            return clean;
        }

        store.seed_default_typos();
        store.enforce_bounds_and_redact(guard, root);
        store
    }

    pub fn save(&mut self, guard: &PathGuard, root: &Path) -> Result<(), String> {
        let _lock = STORE_IO_LOCK
            .lock()
            .map_err(|_| "Learned patterns lock unavailable.".to_owned())?;
        self.seed_default_typos();
        self.enforce_bounds_and_redact(guard, root);

        let target = checked_rom_file(guard, root, LEARNED_PATTERNS_PATH)?;
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|_| "Could not encode learned patterns.".to_owned())?;
        if bytes.len() as u64 > MAX_STORE_BYTES {
            return Err("Learned patterns exceed ROM cache size limit.".to_owned());
        }
        write_atomic_bytes(&target, &bytes)?;

        let digest = compute_sha256_bytes(&bytes);
        let mut artifacts = HashMap::new();
        artifacts.insert(
            "learned_patterns".to_owned(),
            ManifestArtifactEntry {
                id: "learned_patterns".to_owned(),
                expected_sha256: digest,
                expected_size_bytes: Some(bytes.len() as u64),
                kind: "rom_cache_rules".to_owned(),
            },
        );
        let manifest = ArtifactManifest {
            schema_version: "1".to_owned(),
            artifacts,
        };
        if let Ok(manifest_path) = checked_rom_file(guard, root, LEARNED_PATTERNS_PROVENANCE_PATH) {
            if let Ok(manifest_bytes) = serde_json::to_vec_pretty(&manifest) {
                let _ = write_atomic_bytes(&manifest_path, &manifest_bytes);
            }
        }
        Ok(())
    }

    /// Applies non-quarantined word-level typo corrections cleanly without disturbing paths or slash commands.
    pub fn apply_typo_corrections(&self, prompt: &str) -> String {
        let trimmed = prompt.trim();
        if trimmed.is_empty() || trimmed.starts_with('/') {
            return trimmed.to_owned();
        }
        let active_typos: Vec<&TypoCorrection> = self
            .typo_corrections
            .iter()
            .filter(|t| !t.quarantined)
            .collect();
        if active_typos.is_empty() {
            return trimmed.to_owned();
        }

        trimmed
            .split_whitespace()
            .map(|token| {
                // Skip anything that looks like a path, URL, or quoted literal.
                if token.contains('/')
                    || token.contains('\\')
                    || token.contains('.')
                    || token.starts_with('"')
                    || token.starts_with('\'')
                    || token.starts_with('`')
                {
                    return token.to_owned();
                }
                let prefix_len = token
                    .bytes()
                    .take_while(|b| !b.is_ascii_alphanumeric())
                    .count();
                let suffix_start = token
                    .char_indices()
                    .rev()
                    .take_while(|(_, c)| !c.is_ascii_alphanumeric())
                    .last()
                    .map(|(idx, _)| idx)
                    .unwrap_or(token.len());
                if suffix_start <= prefix_len {
                    return token.to_owned();
                }
                let core = &token[prefix_len..suffix_start];
                let core_lower = core.to_ascii_lowercase();
                if let Some(entry) = active_typos.iter().find(|t| t.typo == core_lower) {
                    format!(
                        "{}{}{}",
                        &token[..prefix_len],
                        entry.canonical,
                        &token[suffix_start..]
                    )
                } else {
                    token.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn record_typo_correction(&mut self, typo: &str, canonical: &str, confirmed: bool) {
        let t = clean_field(&typo.to_ascii_lowercase(), 48);
        let c = clean_field(&canonical.to_ascii_lowercase(), 48);
        if t.is_empty() || c.is_empty() || t == c {
            return;
        }
        if let Some(existing) = self.typo_corrections.iter_mut().find(|e| e.typo == t) {
            if confirmed {
                existing.canonical = c;
                existing.confirmed_count = existing.confirmed_count.saturating_add(1);
                if existing.failure_count > 0 {
                    existing.failure_count -= 1;
                }
            } else {
                existing.failure_count = existing.failure_count.saturating_add(1);
                if existing.failure_count >= QUARANTINE_FAILURE_THRESHOLD && !existing.quarantined
                {
                    existing.quarantined = true;
                    self.stats.quarantined_patterns =
                        self.stats.quarantined_patterns.saturating_add(1);
                }
            }
            return;
        }
        self.typo_corrections.push(TypoCorrection {
            typo: t,
            canonical: c,
            confirmed_count: u32::from(confirmed),
            failure_count: u32::from(!confirmed),
            quarantined: false,
        });
    }

    pub fn record_rejected_intent(
        &mut self,
        prompt_pattern: &str,
        wrong_intent: &str,
        preferred_intent: &str,
    ) {
        let pat = clean_field(&prompt_pattern.to_ascii_lowercase(), MAX_TEXT_FIELD);
        let wrong = clean_field(wrong_intent, 64);
        let preferred = clean_field(preferred_intent, 64);
        if pat.is_empty() || wrong.is_empty() || preferred.is_empty() {
            return;
        }
        if let Some(existing) = self
            .rejected_intents
            .iter_mut()
            .find(|r| r.prompt_pattern == pat && r.wrong_intent == wrong)
        {
            existing.preferred_intent = preferred;
            existing.reject_count = existing.reject_count.saturating_add(1);
            return;
        }
        self.rejected_intents.push(RejectedIntentRecord {
            prompt_pattern: pat,
            wrong_intent: wrong,
            preferred_intent: preferred,
            reject_count: 1,
            quarantined: false,
        });
    }

    pub fn upsert_hint(
        &mut self,
        id: &str,
        scope: &str,
        hint: &str,
        source: &str,
        succeeded: bool,
    ) {
        let id_clean = clean_field(id, 64);
        let scope_clean = clean_field(&scope.to_ascii_lowercase(), 48);
        let hint_clean = clean_field(hint, MAX_TEXT_FIELD);
        let source_clean = clean_field(source, 32);
        if id_clean.is_empty() || hint_clean.is_empty() {
            return;
        }

        if let Some(existing) = self.ranked_hints.iter_mut().find(|h| h.id == id_clean) {
            existing.hint = hint_clean;
            existing.source = source_clean;
            if succeeded {
                existing.successes = existing.successes.saturating_add(1);
                existing.score = existing.score.saturating_add(2).min(100);
            } else {
                existing.failures = existing.failures.saturating_add(1);
                existing.score = existing.score.saturating_sub(3).max(-20);
                if (existing.failures >= QUARANTINE_FAILURE_THRESHOLD || existing.score <= -5)
                    && !existing.quarantined
                {
                    existing.quarantined = true;
                    self.stats.quarantined_patterns =
                        self.stats.quarantined_patterns.saturating_add(1);
                }
            }
            return;
        }

        let initial_score = if succeeded { 2 } else { -1 };
        self.ranked_hints.push(RulebookHint {
            id: id_clean,
            scope: if scope_clean.is_empty() {
                "workspace".to_owned()
            } else {
                scope_clean
            },
            hint: hint_clean,
            source: source_clean,
            score: initial_score,
            successes: u32::from(succeeded),
            failures: u32::from(!succeeded),
            quarantined: false,
        });
    }

    pub fn record_compile_feedback(
        &mut self,
        scanned_files: usize,
        error_count: usize,
        unresolved_count: usize,
        top_area: Option<&str>,
    ) {
        self.stats.compile_scans = self.stats.compile_scans.saturating_add(1);
        let total = error_count + unresolved_count;
        let scope = top_area.unwrap_or("workspace");
        if total == 0 {
            self.stats.compile_clean_runs = self.stats.compile_clean_runs.saturating_add(1);
            if scanned_files > 0 {
                self.upsert_hint(
                    &format!("compile:{scope}"),
                    scope,
                    &format!(
                        "Verify changes across {scope} with Compile diagnostics ({scanned_files} files clean)."
                    ),
                    "compile_scan",
                    true,
                );
            }
        } else {
            self.stats.compile_issues_seen =
                self.stats.compile_issues_seen.saturating_add(total as u32);
            self.upsert_hint(
                &format!("compile:{scope}"),
                scope,
                &format!(
                    "Check {scope} imports, syntax delimiters, and unresolved module declarations before editing."
                ),
                "compile_scan",
                false,
            );
        }
    }

    pub fn record_diff_decision(&mut self, decision: DiffFeedbackDecision, scope: &str) {
        let area = if scope.trim().is_empty() {
            "workspace"
        } else {
            scope.trim()
        };
        let id = format!("diff:{area}");
        match decision {
            DiffFeedbackDecision::Accepted => {
                self.stats.diffs_accepted = self.stats.diffs_accepted.saturating_add(1);
                self.upsert_hint(
                    &id,
                    area,
                    &format!(
                        "Small scoped edits in {area} verified with Diff Review passed review cleanly."
                    ),
                    "diff_accept",
                    true,
                );
            }
            DiffFeedbackDecision::Rejected => {
                self.stats.diffs_rejected = self.stats.diffs_rejected.saturating_add(1);
                self.upsert_hint(
                    &id,
                    area,
                    &format!(
                        "Prefer plan-first confirmation before staging multi-line edits in {area}."
                    ),
                    "diff_reject",
                    false,
                );
            }
            DiffFeedbackDecision::RolledBack => {
                self.stats.diff_rollbacks = self.stats.diff_rollbacks.saturating_add(1);
                self.upsert_hint(
                    &id,
                    area,
                    &format!(
                        "Run Compile diagnostics immediately after edits in {area} because prior changes were rolled back."
                    ),
                    "diff_rollback",
                    false,
                );
            }
        }
    }

    pub fn record_baseline_regression(&mut self, metric_name: &str, detail_note: &str) {
        self.stats.baseline_regressions = self.stats.baseline_regressions.saturating_add(1);
        let id = format!("baseline:{}", clean_field(metric_name, 40));
        let hint = format!(
            "Watch {metric_name}: {}",
            clean_field(detail_note, 140)
        );
        self.upsert_hint(&id, "baseline", &hint, "baseline_regression", false);
    }

    pub fn ingest_baseline_store_if_present(&mut self, guard: &PathGuard, root: &Path) {
        let Ok(path) = checked_rom_file(guard, root, BASELINE_STORE_PATH) else {
            return;
        };
        let Ok(meta) = fs::metadata(&path) else {
            return;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_STORE_BYTES {
            return;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            return;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
        };
        if let Some(items) = val["regressions"].as_array() {
            for item in items.iter().take(6) {
                if item["regressed"].as_bool() == Some(true) {
                    let metric = item["metric"].as_str().unwrap_or("runtime");
                    let note = item["note"]
                        .as_str()
                        .unwrap_or("baseline regression detected in local check");
                    self.record_baseline_regression(metric, note);
                }
            }
        }
    }

    pub fn ranked_active_hints(&self, scope_filter: Option<&str>, limit: usize) -> Vec<&RulebookHint> {
        let filter = scope_filter.map(|s| s.trim().to_ascii_lowercase());
        let mut hints: Vec<&RulebookHint> = self
            .ranked_hints
            .iter()
            .filter(|h| !h.quarantined)
            .filter(|h| {
                filter
                    .as_deref()
                    .is_none_or(|f| h.scope == f || h.scope == "workspace" || h.scope == "baseline")
            })
            .collect();
        hints.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.successes.cmp(&a.successes))
                .then_with(|| a.id.cmp(&b.id))
        });
        hints.truncate(limit);
        hints
    }

    pub fn summary(&self) -> SelfLearningSummary {
        let active_typo_rules = self
            .typo_corrections
            .iter()
            .filter(|t| !t.quarantined)
            .count();
        let active_rejected_guards = self
            .rejected_intents
            .iter()
            .filter(|r| !r.quarantined)
            .count();
        let active_hints = self.ranked_hints.iter().filter(|h| !h.quarantined).count();
        let quarantined_items = self.stats.quarantined_patterns as usize
            + self
                .typo_corrections
                .iter()
                .filter(|t| t.quarantined)
                .count()
            + self
                .ranked_hints
                .iter()
                .filter(|h| h.quarantined)
                .count();
        SelfLearningSummary {
            weights_frozen: self.weights_frozen,
            active_typo_rules,
            active_rejected_guards,
            active_hints,
            quarantined_items,
            compile_scans: self.stats.compile_scans,
            diffs_accepted: self.stats.diffs_accepted,
            diffs_rejected: self.stats.diffs_rejected,
            diff_rollbacks: self.stats.diff_rollbacks,
            baseline_regressions: self.stats.baseline_regressions,
        }
    }
}

/// Formats a plain-language self-audit answer explaining the frozen-weights + ROM-hint + review-feedback loop.
pub fn format_self_learning_status(store: &LearnedPatternsStore, locale: ReplyLocale) -> String {
    let s = store.summary();
    let top_hints = store.ranked_active_hints(None, 2);
    let hint_note = if top_hints.is_empty() {
        None
    } else {
        Some(
            top_hints
                .into_iter()
                .map(|h| h.hint.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        )
    };

    match locale {
        ReplyLocale::HindiDevanagari => {
            let mut out = format!(
                "सेल्फ़-लर्निंग और सुधार लूप (बेस मॉडल वेट्स पूरी तरह फ़्रीज़/रीड-ओनली हैं — बाइनरी वेट्स में कोई बदलाव नहीं होता):\n\
                 - इरादा और टाइपो स्मृति: `chack -> check`, `cane -> can` जैसे सुधारे गए पैटर्न और अस्वीकृत इरादे लोकल ROM कैश (`learned_patterns.json`) में सीमित आकार में सहेजे जाते हैं (सक्रिय नियम: {}, अस्वीकृति गार्ड: {})।\n\
                 - परिणाम व समीक्षा फ़ीडबैक: Compile स्कैन ({} स्कैन), Diff Review निर्णय ({} स्वीकृत, {} रद्द/अस्वीकृत, {} रोलबैक) और बेसलाइन रिग्रेशन ({}) रैंक्ड नियम-संकेत अपडेट करते हैं (सक्रिय संकेत: {})।\n\
                 - सत्यापन और क्वारंटीन गेट: हर सीखा हुआ पैटर्न सीमा व अखंडता जाँच से गुजरता है; बार-बार विफल होने वाले नियम लूप करने के बजाय अपने-आप डिमोट या क्वारंटीन ({}) कर दिए जाते हैं।",
                s.active_typo_rules,
                s.active_rejected_guards,
                s.compile_scans,
                s.diffs_accepted,
                s.diffs_rejected,
                s.diff_rollbacks,
                s.baseline_regressions,
                s.active_hints,
                s.quarantined_items,
            );
            if let Some(note) = hint_note {
                out.push_str(&format!("\n- शीर्ष सक्रिय संकेत: {note}"));
            }
            out
        }
        ReplyLocale::Hinglish => {
            let mut out = format!(
                "Self-learning aur improvement loop (quantized base weights strictly frozen/read-only hain — binary model files kabhi mutate nahi hoti):\n\
                 - Intent aur typo memory: confirmed fixes jaise `chack -> check`, `cane -> can`, aur rejected false-positive intents bounded local ROM cache (`learned_patterns.json`) mein save hote hain (active typo rules: {}, rejected-intent guards: {}).\n\
                 - Outcome aur review feedback: Compile scan results ({} runs), Diff Review decisions ({} accepted, {} rejected, {} rolled back), aur baseline regressions ({}) local routing/rulebook hints ko rank karte hain (active hints: {}).\n\
                 - Provenance aur quarantine gate: har learned note integrity/bounds check pass karta hai; baar-baar fail hone wale patterns loop karne ke bajay demote ya quarantine ({}) ho jaate hain.",
                s.active_typo_rules,
                s.active_rejected_guards,
                s.compile_scans,
                s.diffs_accepted,
                s.diffs_rejected,
                s.diff_rollbacks,
                s.baseline_regressions,
                s.active_hints,
                s.quarantined_items,
            );
            if let Some(note) = hint_note {
                out.push_str(&format!("\n- Top ranked hint: {note}"));
            }
            out
        }
        ReplyLocale::English => {
            let mut out = format!(
                "Self-Learning & Improvement Loop (quantized base model weights stay strictly frozen and read-only — binary weights are never modified):\n\
                 - Intent & Typo Memory: Confirmed corrections (such as `chack -> check`, `cane -> can`) and rejected false-positive intents are stored in bounded local ROM cache (`learned_patterns.json`; {} active typo rule{}, {} rejected-intent guard{}).\n\
                 - Outcome & Review Feedback: Compile diagnostics ({} scan{}), Diff Review accept/reject/rollback decisions ({} accepted, {} rejected, {} rolled back), and baseline regressions ({}) update ranked local routing and rulebook hints ({} active hint{}).\n\
                 - Provenance & Quarantine Gate: Stored hints and patterns pass local integrity and size checks, and patterns with repeated failures are automatically demoted or quarantined ({}) instead of looping.",
                s.active_typo_rules,
                if s.active_typo_rules == 1 { "" } else { "s" },
                s.active_rejected_guards,
                if s.active_rejected_guards == 1 { "" } else { "s" },
                s.compile_scans,
                if s.compile_scans == 1 { "" } else { "s" },
                s.diffs_accepted,
                s.diffs_rejected,
                s.diff_rollbacks,
                s.baseline_regressions,
                s.active_hints,
                if s.active_hints == 1 { "" } else { "s" },
                s.quarantined_items,
            );
            if let Some(note) = hint_note {
                out.push_str(&format!("\n- Top active hint: {note}"));
            }
            out
        }
    }
}

/// Formats a plain-language self-audit summary including count of user-indexed web workflow docs.
pub fn format_self_learning_status_with_docs(
    store: &LearnedPatternsStore,
    locale: ReplyLocale,
    learned_web_docs: usize,
) -> String {
    let mut base = format_self_learning_status(store, locale);
    if learned_web_docs > 0 {
        let extra = match locale {
            ReplyLocale::HindiDevanagari => format!(
                "\n- वेब वर्कफ़्लो डॉक्स: Settings → Training से उपयोगकर्ता द्वारा जोड़े गए {learned_web_docs} संदर्भ लिंक इंडेक्स किए गए हैं।"
            ),
            ReplyLocale::Hinglish => format!(
                "\n- Web workflow docs: Settings → Training se explicitly add kiye gaye {learned_web_docs} reference link indexed hain."
            ),
            ReplyLocale::English => format!(
                "\n- Web workflow docs: {learned_web_docs} explicitly indexed reference link{} from Settings → Training.",
                if learned_web_docs == 1 { "" } else { "s" }
            ),
        };
        base.push_str(&extra);
    }
    base
}

/// Records a confirmed routing lesson when a tech-choice prompt should route to TechAdvice instead of fallback.
pub fn record_tech_advice_routing_hint(
    guard: &PathGuard,
    root: &Path,
    prompt_pattern: &str,
) {
    let mut store = LearnedPatternsStore::load_or_default(guard, root);
    store.record_rejected_intent(prompt_pattern, "general_fallback", "tech_advice");
    let _ = store.save(guard, root);
}

pub fn record_compile_scan_feedback(
    guard: &PathGuard,
    root: &Path,
    scanned_files: usize,
    error_count: usize,
    unresolved_count: usize,
    top_area: Option<&str>,
) {
    let mut store = LearnedPatternsStore::load_or_default(guard, root);
    store.record_compile_feedback(scanned_files, error_count, unresolved_count, top_area);
    store.ingest_baseline_store_if_present(guard, root);
    let _ = store.save(guard, root);
}

pub fn record_diff_review_feedback(
    guard: &PathGuard,
    root: &Path,
    decision: DiffFeedbackDecision,
    scope: &str,
) {
    let mut store = LearnedPatternsStore::load_or_default(guard, root);
    store.record_diff_decision(decision, scope);
    let _ = store.save(guard, root);
}

/// Path for the opt-in self-improvement toggle & ranked proposals store.
pub const SELF_IMPROVEMENTS_PATH: &str = "local_paths/rom_cache/self_improvements.json";
const MAX_PROPOSALS: usize = 32;
const MAX_CORRECTION_LESSONS: usize = 48;
const MAX_AUDIT_FILE_LINES: usize = 500;
const MAX_AUDIT_SCAN_FILES: usize = 160;
const MAX_AUDIT_FILE_BYTES: usize = 192 * 1024;
const CORRECTION_PROMOTION_THRESHOLD: u32 = 2;

fn current_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn clean_bounded_text(raw: &str, max_len: usize) -> String {
    let redacted = redact_text(raw.trim(), &[], Path::new(".")).redacted;
    clean_field(&redacted, max_len)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Pending,
    Applied,
    Dismissed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryMatchClassification {
    MatchedExisting,
    CrossDomainTransfer,
    UnseenGap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InternalMemoryMatch {
    pub classification: MemoryMatchClassification,
    pub source_store: String,
    pub entry_id: String,
    pub title: String,
    pub overlap_score: u8,
    #[serde(default)]
    pub matched_tokens: Vec<String>,
    pub comparison_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThinkingTraceStep {
    pub step: u8,
    pub key: String,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub highlights: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ThinkingTrace {
    pub completed_steps: u8,
    #[serde(default)]
    pub stopped_reason: Option<String>,
    #[serde(default)]
    pub steps: Vec<ThinkingTraceStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowMatchSummary {
    pub target_workflow: String,
    pub classification: MemoryMatchClassification,
    #[serde(default)]
    pub observed_modules: Vec<String>,
    #[serde(default)]
    pub observed_steps: Vec<String>,
    pub proposal_count: usize,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrectionLesson {
    pub prompt_pattern: String,
    pub wrong_intent: String,
    pub expected_intent: String,
    pub count: u32,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedImprovement {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub target_path: String,
    pub line: Option<usize>,
    pub rationale: String,
    pub suggested_patch: String,
    #[serde(default)]
    pub draft_diff: Option<String>,
    #[serde(default)]
    pub memory_classification: Option<MemoryMatchClassification>,
    pub score: i32,
    pub status: ProposalStatus,
    pub source: String,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelfImprovementRunStatus {
    #[default]
    Idle,
    Running,
    Paused,
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfImprovementsStore {
    pub schema_version: u32,
    /// Base model weights are strictly frozen and read-only.
    pub weights_frozen: bool,
    /// Master user-controlled toggle. Strictly defaults to `false` (OFF).
    #[serde(default)]
    pub self_improvement_enabled: bool,
    #[serde(default)]
    pub last_audit_at_ms: Option<u64>,
    #[serde(default)]
    pub run_status: SelfImprovementRunStatus,
    #[serde(default)]
    pub progress_percent: u8,
    #[serde(default)]
    pub stage_label: String,
    #[serde(default)]
    pub last_run_summary: Option<String>,
    #[serde(default)]
    pub target_workflow: Option<String>,
    #[serde(default)]
    pub workflow_match_summary: Option<WorkflowMatchSummary>,
    #[serde(default)]
    pub workflow_graph: Option<CompactWorkflowGraph>,
    #[serde(default)]
    pub workflow_graphs: Vec<CompactWorkflowGraph>,
    #[serde(default)]
    pub memory_matches: Vec<InternalMemoryMatch>,
    #[serde(default)]
    pub thinking_trace: Option<ThinkingTrace>,
    #[serde(default)]
    pub corrections: Vec<CorrectionLesson>,
    #[serde(default)]
    pub proposals: Vec<ProposedImprovement>,
}

impl Default for SelfImprovementsStore {
    fn default() -> Self {
        Self {
            schema_version: 1,
            weights_frozen: true,
            self_improvement_enabled: false,
            last_audit_at_ms: None,
            run_status: SelfImprovementRunStatus::Paused,
            progress_percent: 0,
            stage_label: String::new(),
            last_run_summary: None,
            target_workflow: None,
            workflow_match_summary: None,
            workflow_graph: None,
            workflow_graphs: Vec::new(),
            memory_matches: Vec::new(),
            thinking_trace: None,
            corrections: Vec::new(),
            proposals: Vec::new(),
        }
    }
}

impl SelfImprovementsStore {
    pub fn load_or_default(guard: &PathGuard, root: &Path) -> Self {
        let _lock = STORE_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(path) = checked_rom_file(guard, root, SELF_IMPROVEMENTS_PATH) else {
            return Self::default();
        };
        let Ok(meta) = fs::metadata(&path) else {
            return Self::default();
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_STORE_BYTES {
            return Self::default();
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let Ok(mut store) = serde_json::from_str::<Self>(&raw) else {
            return Self::default();
        };
        if !store.weights_frozen {
            store.weights_frozen = true;
            store.self_improvement_enabled = false;
        }
        store.corrections.truncate(MAX_CORRECTION_LESSONS);
        store.proposals.truncate(MAX_PROPOSALS);
        store
    }

    pub fn save(&self, guard: &PathGuard, root: &Path) -> Result<(), String> {
        let _lock = STORE_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !self.weights_frozen {
            return Err("Frozen base weights invariant cannot be disabled.".to_owned());
        }
        let path = checked_rom_file(guard, root, SELF_IMPROVEMENTS_PATH)?;
        let json = serde_json::to_vec_pretty(self)
            .map_err(|_| "Could not serialize self-improvements store.".to_owned())?;
        if json.len() as u64 > MAX_STORE_BYTES {
            return Err("Self-improvements store exceeds bounded cache limit.".to_owned());
        }
        write_atomic_bytes(&path, &json)
    }

    pub fn upsert_proposal(&mut self, incoming: ProposedImprovement) {
        if let Some(existing) = self.proposals.iter_mut().find(|p| p.id == incoming.id) {
            if existing.status == ProposalStatus::Dismissed
                || existing.status == ProposalStatus::Applied
            {
                return;
            }
            existing.score = existing.score.max(incoming.score);
            existing.rationale = incoming.rationale;
            existing.suggested_patch = incoming.suggested_patch;
            if incoming.draft_diff.is_some() {
                existing.draft_diff = incoming.draft_diff;
            }
            if incoming.memory_classification.is_some() {
                existing.memory_classification = incoming.memory_classification;
            }
            existing.line = incoming.line;
            return;
        }
        self.proposals.push(incoming);
        self.proposals
            .sort_by(|a, b| b.score.cmp(&a.score).then_with(|| b.created_at_ms.cmp(&a.created_at_ms)));
        if self.proposals.len() > MAX_PROPOSALS {
            self.proposals.truncate(MAX_PROPOSALS);
        }
    }

    pub fn record_correction(
        &mut self,
        prompt_pattern: &str,
        wrong_intent: &str,
        expected_intent: &str,
    ) -> Option<ProposedImprovement> {
        if !self.self_improvement_enabled {
            return None;
        }
        let pattern = clean_bounded_text(prompt_pattern, 120).to_ascii_lowercase();
        let wrong = clean_bounded_text(wrong_intent, 48);
        let expected = clean_bounded_text(expected_intent, 48);
        if pattern.is_empty() || wrong.is_empty() || expected.is_empty() {
            return None;
        }
        let now = current_epoch_ms();
        let mut count = 1u32;
        if let Some(existing) = self.corrections.iter_mut().find(|c| {
            c.prompt_pattern == pattern && c.wrong_intent == wrong && c.expected_intent == expected
        }) {
            existing.count = existing.count.saturating_add(1);
            existing.updated_at_ms = now;
            count = existing.count;
        } else {
            self.corrections.push(CorrectionLesson {
                prompt_pattern: pattern.clone(),
                wrong_intent: wrong.clone(),
                expected_intent: expected.clone(),
                count: 1,
                updated_at_ms: now,
            });
            self.corrections
                .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms)));
            if self.corrections.len() > MAX_CORRECTION_LESSONS {
                self.corrections.truncate(MAX_CORRECTION_LESSONS);
            }
        }

        if count >= CORRECTION_PROMOTION_THRESHOLD || expected == "AnswerOnly" {
            let id = format!(
                "rule:{}:{}:{}",
                normalize_key(&wrong).replace(' ', "_"),
                normalize_key(&expected).replace(' ', "_"),
                compute_sha256_bytes(pattern.as_bytes()).chars().take(8).collect::<String>()
            );
            let proposal = ProposedImprovement {
                id,
                kind: "intent_rule".to_owned(),
                title: format!("Route \"{pattern}\" to {expected} instead of {wrong}"),
                target_path: "local_paths/rom_cache/learned_patterns.json".to_owned(),
                line: None,
                rationale: format!(
                    "Recorded {count} user correction(s) steering \"{pattern}\" away from {wrong}."
                ),
                suggested_patch: format!(
                    "Add rejected-intent guard: pattern=\"{pattern}\", block={wrong}, prefer={expected}."
                ),
                draft_diff: Some(format!(
                    "--- a/local_paths/rom_cache/learned_patterns.json\n+++ b/local_paths/rom_cache/learned_patterns.json\n+  {{\"pattern\": \"{pattern}\", \"wrong_intent\": \"{wrong}\", \"preferred_intent\": \"{expected}\"}}"
                )),
                memory_classification: Some(MemoryMatchClassification::MatchedExisting),
                score: 85 + (count.min(5) as i32) * 3,
                status: ProposalStatus::Pending,
                source: "correction_loop".to_owned(),
                created_at_ms: now,
            };
            self.upsert_proposal(proposal.clone());
            return Some(proposal);
        }
        None
    }
}

pub fn load_self_improvement_enabled(guard: &PathGuard, root: &Path) -> bool {
    SelfImprovementsStore::load_or_default(guard, root).self_improvement_enabled
}

pub fn set_self_improvement_enabled(
    guard: &PathGuard,
    root: &Path,
    enabled: bool,
) -> Result<SelfImprovementsStore, String> {
    let mut store = SelfImprovementsStore::load_or_default(guard, root);
    store.self_improvement_enabled = enabled;
    if enabled {
        store.run_status = if store.last_audit_at_ms.is_some() {
            SelfImprovementRunStatus::Completed
        } else {
            SelfImprovementRunStatus::Idle
        };
    } else {
        store.run_status = SelfImprovementRunStatus::Paused;
        store.progress_percent = 0;
        store.stage_label.clear();
    }
    store.save(guard, root)?;
    Ok(store)
}

fn is_audit_eligible_code_path(rel: &str) -> bool {
    let unix = rel.replace('\\', "/");
    let lower = unix.to_ascii_lowercase();
    for skip in [".github/", "target/", "node_modules/", ".git/", "build/", "dist/", "res/drawable/", "res/layout/", "res/values"] {
        if lower.starts_with(skip) || lower.contains(&format!("/{skip}")) {
            return false;
        }
    }
    if lower.ends_with(".xml") {
        return false;
    }
    lower.ends_with(".rs") || lower.ends_with(".ts") || lower.ends_with(".tsx")
}

fn is_real_todo_comment_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.contains("todo!()") || trimmed.contains("unimplemented!()") {
        return true;
    }
    let comment_part = if let Some(idx) = trimmed.find("//") {
        &trimmed[idx + 2..]
    } else if let Some(idx) = trimmed.find("/*") {
        &trimmed[idx + 2..]
    } else {
        return false;
    };
    let upper = comment_part.to_ascii_uppercase();
    upper.contains("TODO") || upper.contains("FIXME") || upper.contains("XXX")
}

fn push_unique_bounded(target: &mut Vec<String>, item: String, max_len: usize) {
    let trimmed = item.trim();
    if trimmed.is_empty() || target.iter().any(|existing| existing == trimmed) {
        return;
    }
    if target.len() < max_len {
        target.push(trimmed.to_owned());
    }
}

pub const STACK_ARCHITECTURE_TAGS: &[&str] = &[
    "rust",
    "tauri",
    "ipc",
    "wgpu",
    "webview",
    "desktop",
];

fn contains_ascii_word_token(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return false;
    }
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0
            || !(h[abs - 1].is_ascii_alphanumeric() || h[abs - 1] == b'_');
        let after = abs + n.len();
        let after_ok = after >= h.len()
            || !(h[after].is_ascii_alphanumeric() || h[after] == b'_');
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn strip_negated_stack_phrases(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = lower;
    for tag in STACK_ARCHITECTURE_TAGS {
        for base in [
            format!("without touching {tag}"),
            format!("without using {tag}"),
            format!("without {tag}"),
            format!("non-{tag}"),
            format!("non {tag}"),
            format!("not using {tag}"),
            format!("instead of {tag}"),
            format!("no {tag}"),
        ] {
            for suffix in [" crates", " crate", " modules", " code", ""] {
                let phrase = format!("{base}{suffix}");
                if out.contains(&phrase) {
                    out = out.replace(&phrase, " ");
                }
            }
        }
    }
    out
}

pub fn extract_stack_architecture_tags(
    text: &str,
    file_paths: &[String],
    stack_languages: &[String],
) -> Vec<String> {
    let cleaned_text = strip_negated_stack_phrases(text);
    let paths_joined = file_paths
        .iter()
        .map(|p| p.replace('\\', "/").to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    let langs_joined = stack_languages
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let combined = format!("{cleaned_text}\n{paths_joined}\n{langs_joined}");

    let mut tags = Vec::new();
    if contains_ascii_word_token(&combined, "rust")
        || contains_ascii_word_token(&combined, "rustc")
        || contains_ascii_word_token(&combined, "cargo")
        || combined.contains("crate::")
        || paths_joined.contains(".rs")
        || paths_joined.contains("cargo.toml")
        || paths_joined.contains("cargo.lock")
    {
        tags.push("rust".to_owned());
    }
    if contains_ascii_word_token(&combined, "tauri")
        || combined.contains("__tauri__")
        || combined.contains("tauri::")
        || paths_joined.contains("src-tauri")
        || paths_joined.contains("tauri.conf.json")
    {
        tags.push("tauri".to_owned());
    }
    if contains_ascii_word_token(&combined, "ipc")
        || combined.contains("workspace_ipc")
        || combined.contains("invokedesktop")
        || combined.contains("tauri::command")
        || combined.contains("json-rpc")
        || combined.contains("jsonrpc")
        || combined.contains("postmessage")
    {
        tags.push("ipc".to_owned());
    }
    if contains_ascii_word_token(&combined, "wgpu")
        || contains_ascii_word_token(&combined, "wgsl")
        || contains_ascii_word_token(&combined, "webgpu")
        || paths_joined.contains(".wgsl")
    {
        tags.push("wgpu".to_owned());
    }
    if contains_ascii_word_token(&combined, "webview")
        || contains_ascii_word_token(&combined, "webview2")
        || contains_ascii_word_token(&combined, "wry")
        || contains_ascii_word_token(&combined, "wkwebview")
        || paths_joined.contains("webview")
    {
        tags.push("webview".to_owned());
    }
    if contains_ascii_word_token(&combined, "desktop")
        || contains_ascii_word_token(&combined, "winengine")
        || contains_ascii_word_token(&combined, "workbench")
        || contains_ascii_word_token(&combined, "tao")
        || contains_ascii_word_token(&combined, "egui")
        || contains_ascii_word_token(&combined, "iced")
        || contains_ascii_word_token(&combined, "slint")
        || paths_joined.contains("src-tauri")
        || paths_joined.contains("tauri.conf.json")
    {
        tags.push("desktop".to_owned());
    }
    tags
}

pub fn deduplicate_workflow_steps(
    raw_steps: &[String],
    exclude_purpose: Option<&str>,
    max_steps: usize,
) -> Vec<String> {
    const META_PREFIXES: &[&str] = &[
        "purpose:",
        "stack:",
        "entrypoints:",
        "entry point & modules:",
        "modules:",
        "key links:",
        "symbols:",
        "markers:",
        "source:",
        "topic:",
        "dependencies:",
    ];
    let purpose_norm = exclude_purpose
        .unwrap_or("")
        .trim()
        .trim_start_matches(|c: char| c.is_whitespace())
        .to_ascii_lowercase();
    let purpose_clean = purpose_norm
        .strip_prefix("purpose:")
        .unwrap_or(&purpose_norm)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for raw in raw_steps {
        let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            continue;
        }
        let lower = collapsed.to_ascii_lowercase();
        if META_PREFIXES.iter().any(|p| lower.starts_with(p)) {
            continue;
        }
        let stripped = if let Some(rest) = lower
            .strip_prefix("how it works:")
            .or_else(|| lower.strip_prefix("pipeline:"))
            .or_else(|| lower.strip_prefix("execution flow:"))
        {
            let offset = collapsed.len().saturating_sub(rest.len());
            collapsed[offset..].trim()
        } else {
            collapsed.as_str()
        };
        if stripped.is_empty() {
            continue;
        }

        for part in stripped.split("->") {
            let step = part.split_whitespace().collect::<Vec<_>>().join(" ");
            if step.is_empty() {
                continue;
            }
            let step_lower = step.to_ascii_lowercase();
            if META_PREFIXES.iter().any(|p| step_lower.starts_with(p)) {
                continue;
            }
            if !purpose_clean.is_empty() && step_lower == purpose_clean {
                continue;
            }
            if !seen.insert(step_lower.clone()) {
                continue;
            }
            if step_lower == "entry" || step_lower.starts_with("entry (") {
                if let Some(existing_pos) = out.iter().position(|existing: &String| {
                    let el = existing.to_ascii_lowercase();
                    el == "entry" || el.starts_with("entry (")
                }) {
                    if step.len() > out[existing_pos].len() {
                        out[existing_pos] = step;
                    }
                    continue;
                }
            }
            out.push(step);
            if out.len() >= max_steps {
                return out;
            }
        }
    }

    out
}

fn tokenize_workflow_terms(text: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "this", "that", "from", "into", "file", "files", "code",
        "src", "lib", "mod", "pub", "use", "impl", "const", "let", "function", "export", "import",
        "return", "string", "option", "result", "vec", "true", "false",
    ];
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .map(|s| s.trim_matches(|c| c == '_' || c == '-').to_ascii_lowercase())
        .filter(|tok| tok.len() >= 3 && !STOP.contains(&tok.as_str()))
        .collect()
}

pub fn extract_workspace_workflow_graphs(
    workspace_files: &[(String, String)],
) -> (Option<CompactWorkflowGraph>, Vec<CompactWorkflowGraph>, Vec<String>) {
    let mut entrypoints = Vec::new();
    let mut key_modules = Vec::new();
    let mut edges = Vec::new();
    let mut signals = Vec::new();
    let mut per_entry_edges: HashMap<String, Vec<String>> = HashMap::new();
    let mut per_entry_modules: HashMap<String, Vec<String>> = HashMap::new();
    let mut has_input = false;
    let mut has_router = false;
    let mut has_engine = false;
    let mut has_cache_or_ui = false;

    for (raw_path, content) in workspace_files.iter().take(MAX_AUDIT_SCAN_FILES) {
        let lower_manifest = raw_path.replace('\\', "/").to_ascii_lowercase();
        if lower_manifest.ends_with("cargo.toml")
            || lower_manifest.ends_with("tauri.conf.json")
            || lower_manifest.contains("src-tauri/")
        {
            for tag in extract_stack_architecture_tags(content, &[lower_manifest], &[]) {
                push_unique_bounded(&mut signals, tag, 32);
            }
        }
        if !is_audit_eligible_code_path(raw_path) || content.len() > MAX_AUDIT_FILE_BYTES {
            continue;
        }
        let path = raw_path.replace('\\', "/");
        let lower_path = path.to_ascii_lowercase();
        let file_name = lower_path.rsplit('/').next().unwrap_or(&lower_path);

        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() >= 2 {
            let mod_name = if matches!(parts[0], "crates" | "packages" | "modules" | "app" | "core") {
                format!("{}/{}", parts[0], parts[1])
            } else {
                parts[0].to_owned()
            };
            push_unique_bounded(&mut key_modules, mod_name.clone(), 10);
            push_unique_bounded(&mut signals, mod_name, 32);
        }

        let is_entry = matches!(
            file_name,
            "main.rs" | "lib.rs" | "app.tsx" | "main.tsx" | "index.ts" | "bridge.ts" | "main.kt" | "mainactivity.kt"
        ) || lower_path.contains("bridge");
        if is_entry {
            push_unique_bounded(&mut entrypoints, path.clone(), 6);
        }

        let lower_content = content.to_ascii_lowercase();
        if lower_path.contains("bridge")
            || lower_path.contains("input")
            || lower_path.contains("scan")
            || lower_content.contains("read_to_string")
            || lower_content.contains("prompt")
        {
            has_input = true;
        }
        if lower_path.contains("router")
            || lower_path.contains("intent")
            || lower_path.contains("parser")
            || lower_content.contains("parse_user_intent")
            || lower_content.contains("classify")
        {
            has_router = true;
        }
        if lower_path.contains("engine")
            || lower_path.contains("core")
            || lower_path.contains("improvement")
            || lower_path.contains("trainer")
            || lower_content.contains("workflow")
        {
            has_engine = true;
        }
        if lower_path.contains("cache")
            || lower_path.contains("panel")
            || lower_path.contains("component")
            || lower_path.contains("ui")
            || lower_content.contains("localstorage")
            || lower_content.contains("rom_cache")
        {
            has_cache_or_ui = true;
        }

        for line in content.lines().take(220) {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("use ") {
                if let Some(target) = rest.split([';', '{', '*']).next() {
                    let clean = target.trim();
                    if clean.contains("::") {
                        let edge = format!("{path} -> {clean}");
                        push_unique_bounded(&mut edges, edge.clone(), 12);
                        per_entry_edges.entry(path.clone()).or_default().push(edge);
                        if let Some(m) = clean.split("::").nth(1).or_else(|| clean.split("::").next()) {
                            per_entry_modules.entry(path.clone()).or_default().push(m.to_owned());
                            push_unique_bounded(&mut signals, m.to_owned(), 32);
                        }
                    }
                }
            } else if trimmed.starts_with("import ") {
                if let Some(from_idx) = trimmed.find("from ") {
                    let target = trimmed[from_idx + 5..]
                        .trim()
                        .trim_matches(['\'', '"', ';']);
                    if !target.is_empty() && target.len() <= 64 {
                        let edge = format!("{path} -> {target}");
                        push_unique_bounded(&mut edges, edge.clone(), 12);
                        per_entry_edges.entry(path.clone()).or_default().push(edge);
                        if let Some(seg) = target.rsplit('/').next() {
                            per_entry_modules.entry(path.clone()).or_default().push(seg.to_owned());
                            push_unique_bounded(&mut signals, seg.to_owned(), 32);
                        }
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("mod ") {
                let target = rest.trim_matches([';', '{', ' ']);
                if !target.is_empty() {
                    let edge = format!("{path} -> mod::{target}");
                    push_unique_bounded(&mut edges, edge.clone(), 12);
                    per_entry_edges.entry(path.clone()).or_default().push(edge);
                    per_entry_modules.entry(path.clone()).or_default().push(target.to_owned());
                    push_unique_bounded(&mut signals, target.to_owned(), 32);
                }
            }
        }
    }

    if entrypoints.is_empty() {
        if let Some((first_rel, _)) = workspace_files
            .iter()
            .find(|(rel, content)| is_audit_eligible_code_path(rel) && content.len() <= MAX_AUDIT_FILE_BYTES)
        {
            entrypoints.push(first_rel.replace('\\', "/"));
        }
    }

    let mut flow_steps = Vec::new();
    if has_input {
        flow_steps.push("input/ingest".to_owned());
    }
    if has_router {
        flow_steps.push("router/parser".to_owned());
    }
    if has_engine {
        flow_steps.push("core engine".to_owned());
    }
    if has_cache_or_ui {
        flow_steps.push("cache/UI".to_owned());
    }
    if flow_steps.is_empty() {
        flow_steps = vec![
            "input".to_owned(),
            "router/parser".to_owned(),
            "core engine".to_owned(),
            "cache/UI".to_owned(),
        ];
    }

    let primary = (!entrypoints.is_empty() || !key_modules.is_empty() || !edges.is_empty())
        .then(|| CompactWorkflowGraph {
            entrypoint: entrypoints.first().cloned().unwrap_or_default(),
            key_modules: key_modules.clone(),
            edges: edges.clone(),
            flow_steps: flow_steps.clone(),
        });

    let mut graphs = Vec::new();
    for ep in entrypoints.iter().take(4) {
        let mut ep_mods = per_entry_modules.remove(ep).unwrap_or_default();
        if ep_mods.is_empty() {
            ep_mods = key_modules.iter().take(5).cloned().collect();
        } else {
            ep_mods.truncate(6);
        }
        let mut ep_edges = per_entry_edges.remove(ep).unwrap_or_default();
        if ep_edges.is_empty() {
            ep_edges = edges.iter().take(6).cloned().collect();
        } else {
            ep_edges.truncate(6);
        }
        graphs.push(CompactWorkflowGraph {
            entrypoint: ep.clone(),
            key_modules: ep_mods,
            edges: ep_edges,
            flow_steps: flow_steps.clone(),
        });
    }
    if graphs.is_empty() {
        if let Some(ref g) = primary {
            graphs.push(g.clone());
        }
    }

    (primary, graphs, signals)
}

fn extract_target_workflow_label(entry: Option<&WebWorkflowEntry>) -> String {
    let Some(entry) = entry else {
        return "Workspace only (no learned workflows yet)".to_owned();
    };
    let raw_url = entry.url.trim();
    if let Some(idx) = raw_url.to_ascii_lowercase().find("github.com/") {
        let after = &raw_url[idx + "github.com/".len()..];
        let mut parts = after.split('/').filter(|s| !s.is_empty());
        if let (Some(owner), Some(repo)) = (parts.next(), parts.next()) {
            let clean_repo = repo
                .split(['?', '#'])
                .next()
                .unwrap_or(repo)
                .trim_end_matches(".git");
            if !owner.is_empty() && !clean_repo.is_empty() {
                return format!("{owner}/{clean_repo}");
            }
        }
    }
    if let Some(ref topic) = entry.topic_query {
        if !topic.trim().is_empty() {
            return topic.trim().to_owned();
        }
    }
    if !entry.title.trim().is_empty() {
        return clean_field(entry.title.trim(), 80);
    }
    entry.host.clone()
}

fn select_latest_web_workflow_entry(entries: &[WebWorkflowEntry]) -> Option<&WebWorkflowEntry> {
    entries.iter().max_by_key(|e| e.updated_at_epoch_ms)
}

fn collect_observed_from_entry(entry: Option<&WebWorkflowEntry>) -> (Vec<String>, Vec<String>) {
    let Some(entry) = entry else {
        return (Vec::new(), Vec::new());
    };
    let mut modules = Vec::new();
    let mut raw_steps = Vec::new();
    let mut exclude_purpose: Option<&str> = None;
    if let Some(ref rw) = entry.repo_workflow {
        if !rw.purpose.trim().is_empty() {
            exclude_purpose = Some(rw.purpose.as_str());
        }
        for m in rw.workflow_graph.as_ref().map(|wg| wg.key_modules.as_slice()).unwrap_or(&[]) {
            push_unique_bounded(&mut modules, m.clone(), 6);
        }
        for m in rw.workspace_modules.iter().chain(rw.entrypoints.iter()) {
            push_unique_bounded(&mut modules, m.clone(), 6);
        }
        raw_steps.extend(rw.execution_flow.iter().cloned());
        if let Some(ref wg) = rw.workflow_graph {
            raw_steps.extend(wg.flow_steps.iter().cloned());
        }
        raw_steps.extend(rw.pipeline_stages.iter().cloned());
    }
    for term in &entry.api_terms {
        push_unique_bounded(&mut modules, term.clone(), 6);
    }
    raw_steps.extend(entry.workflow_steps.iter().cloned());
    let steps = deduplicate_workflow_steps(&raw_steps, exclude_purpose, 6);
    (modules, steps)
}

pub fn match_internal_workflow_memory(
    guard: &PathGuard,
    root: &Path,
    graph: Option<&CompactWorkflowGraph>,
    signal_tokens: &[String],
    store: &SelfImprovementsStore,
) -> Vec<InternalMemoryMatch> {
    let mut workspace_text = signal_tokens.join(" ");
    let mut ws_paths = Vec::new();
    if let Some(g) = graph {
        workspace_text.push(' ');
        workspace_text.push_str(&g.entrypoint);
        workspace_text.push(' ');
        workspace_text.push_str(&g.key_modules.join(" "));
        workspace_text.push(' ');
        workspace_text.push_str(&g.edges.join(" "));
        workspace_text.push(' ');
        workspace_text.push_str(&g.flow_steps.join(" "));
        if !g.entrypoint.is_empty() {
            ws_paths.push(g.entrypoint.clone());
        }
        ws_paths.extend(g.key_modules.iter().cloned());
    }
    if root.join("core/Cargo.toml").is_file() || root.join("Cargo.toml").is_file() {
        ws_paths.push("Cargo.toml".to_owned());
    }
    if root.join("app_ui_windows/src-tauri/tauri.conf.json").is_file()
        || root.join("src-tauri/tauri.conf.json").is_file()
    {
        ws_paths.push("src-tauri/tauri.conf.json".to_owned());
    }
    if root.join("app_ui_windows/src-tauri/src/workspace_ipc.rs").is_file() {
        ws_paths.push("src-tauri/src/workspace_ipc.rs".to_owned());
    }
    let ws_terms = tokenize_workflow_terms(&workspace_text);
    let ws_stack_tags = extract_stack_architecture_tags(&workspace_text, &ws_paths, &[]);
    let mut matches = Vec::new();
    let web_store = WebWorkflowStore::load_or_default(guard, root);
    let mut ordered_entries: Vec<&WebWorkflowEntry> = web_store.entries.iter().collect();
    ordered_entries.sort_by(|a, b| b.updated_at_epoch_ms.cmp(&a.updated_at_epoch_ms));
    let latest_entry_id = ordered_entries.first().map(|e| e.id.clone());

    for (idx, entry) in ordered_entries.into_iter().take(24).enumerate() {
        let mut entry_text = format!(
            "{} {} {} {} {} {} {}",
            entry.title,
            entry.summary,
            entry.url,
            entry.topic_query.as_deref().unwrap_or(""),
            entry.headings.join(" "),
            entry.workflow_steps.join(" "),
            entry.api_terms.join(" ")
        );
        let mut entry_paths = Vec::new();
        let mut entry_langs = Vec::new();
        if let Some(ref rw) = entry.repo_workflow {
            entry_text.push(' ');
            entry_text.push_str(&rw.purpose);
            entry_text.push(' ');
            entry_text.push_str(&rw.workspace_modules.join(" "));
            entry_text.push(' ');
            entry_text.push_str(&rw.entrypoints.join(" "));
            entry_text.push(' ');
            entry_text.push_str(&rw.dependency_edges.join(" "));
            entry_text.push(' ');
            entry_text.push_str(&rw.public_symbols.join(" "));
            entry_text.push(' ');
            entry_text.push_str(&rw.pipeline_stages.join(" "));
            entry_text.push(' ');
            entry_text.push_str(&rw.execution_flow.join(" "));
            entry_text.push(' ');
            entry_text.push_str(&rw.markers.join(" "));
            entry_paths.extend(rw.file_tree.iter().cloned());
            entry_paths.extend(rw.entrypoints.iter().cloned());
            entry_paths.extend(rw.workspace_modules.iter().cloned());
            entry_langs.extend(rw.stack_languages.iter().cloned());
        }
        let entry_terms = tokenize_workflow_terms(&entry_text);
        let shared: Vec<String> = ws_terms
            .intersection(&entry_terms)
            .take(6)
            .cloned()
            .collect();
        let denom = ws_terms.len().min(entry_terms.len()).max(1);
        let pct = ((shared.len() * 100) / denom).min(100) as u8;
        let flow_overlap = entry
            .repo_workflow
            .as_ref()
            .and_then(|rw| rw.workflow_graph.as_ref())
            .map_or(false, |eg| {
                graph.map_or(false, |wg| {
                    eg.flow_steps
                        .iter()
                        .any(|s| wg.flow_steps.iter().any(|w| w.eq_ignore_ascii_case(s)))
                })
            });
        let entry_stack_tags = extract_stack_architecture_tags(&entry_text, &entry_paths, &entry_langs);
        let stack_overlap: Vec<String> = entry_stack_tags
            .into_iter()
            .filter(|t| ws_stack_tags.iter().any(|w| w == t))
            .collect();

        let target_label = extract_target_workflow_label(Some(entry));
        // Stack names ("rust", "tauri") show a similar architecture, not shared code.
        const STACK_WORDS: [&str; 10] = [
            "rust", "cargo", "tauri", "ipc", "wgpu", "webview", "desktop", "src", "toml", "dependencies",
        ];
        let symbol_shared = shared
            .iter()
            .filter(|t| !STACK_WORDS.contains(&t.as_str()))
            .count();
        if symbol_shared >= 3 || (pct >= 35 && symbol_shared > 0) {
            matches.push(InternalMemoryMatch {
                classification: MemoryMatchClassification::MatchedExisting,
                source_store: "web_workflows".to_owned(),
                entry_id: entry.id.clone(),
                title: target_label.clone(),
                overlap_score: pct.max(40),
                matched_tokens: shared.clone(),
                comparison_note: format!(
                    "Related workflow '{target_label}' matches local cache/workspace ({}); compare module boundaries and refine.",
                    shared.join(", ")
                ),
            });
        } else if !shared.is_empty() || flow_overlap || !stack_overlap.is_empty() {
            let mut combined = shared.clone();
            for st in &stack_overlap {
                if !combined.iter().any(|existing| existing == st) && combined.len() < 6 {
                    combined.push(st.clone());
                }
            }
            let transfer_score = if !shared.is_empty() {
                pct.max(20)
            } else if !stack_overlap.is_empty() {
                (18 + (stack_overlap.len() as u8) * 4).min(34)
            } else {
                20
            };
            let note = if shared.is_empty() && !stack_overlap.is_empty() {
                format!(
                    "Stack/architecture alignment with '{target_label}' across {} (0 direct symbol overlap); transferable engine, IPC, or rendering safeguards apply.",
                    stack_overlap.join(", ")
                )
            } else {
                format!(
                    "Cross-domain pattern from '{target_label}' ({}) shares flow structure applicable to routing/indexing or error handling.",
                    entry.host
                )
            };
            matches.push(InternalMemoryMatch {
                classification: MemoryMatchClassification::CrossDomainTransfer,
                source_store: "web_workflows".to_owned(),
                entry_id: entry.id.clone(),
                title: target_label.clone(),
                overlap_score: transfer_score,
                matched_tokens: combined,
                comparison_note: note,
            });
        } else if idx == 0 {
            let (obs_mods, obs_steps) = collect_observed_from_entry(Some(entry));
            let mods_str = if obs_mods.is_empty() {
                "external structure".to_owned()
            } else {
                obs_mods.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
            };
            let steps_str = if obs_steps.is_empty() {
                "unmatched stack".to_owned()
            } else {
                obs_steps.iter().take(3).cloned().collect::<Vec<_>>().join(" -> ")
            };
            matches.push(InternalMemoryMatch {
                classification: MemoryMatchClassification::UnseenGap,
                source_store: "web_workflows".to_owned(),
                entry_id: entry.id.clone(),
                title: target_label.clone(),
                overlap_score: 0,
                matched_tokens: Vec::new(),
                comparison_note: format!(
                    "Latest indexed workflow '{target_label}' has 0 symbol or ecosystem stack overlap with current workspace modules ({mods_str}; {steps_str})."
                ),
            });
        }
    }

    for prop in store.proposals.iter().take(12) {
        let prop_terms = tokenize_workflow_terms(&format!("{} {} {}", prop.title, prop.target_path, prop.kind));
        let shared: Vec<String> = ws_terms.intersection(&prop_terms).take(5).cloned().collect();
        if !shared.is_empty() {
            let pct = ((shared.len() * 100) / ws_terms.len().min(prop_terms.len()).max(1)).min(100) as u8;
            matches.push(InternalMemoryMatch {
                classification: MemoryMatchClassification::MatchedExisting,
                source_store: "self_improvements".to_owned(),
                entry_id: prop.id.clone(),
                title: prop.title.clone(),
                overlap_score: pct.max(30),
                matched_tokens: shared,
                comparison_note: format!(
                    "Prior local self-improvement record '{}' in self_improvements.json aligns with this workflow area.",
                    prop.title
                ),
            });
        }
    }

    let latest_match = latest_entry_id
        .as_ref()
        .and_then(|id| matches.iter().find(|m| &m.entry_id == id).cloned());
    matches.sort_by(|a, b| b.overlap_score.cmp(&a.overlap_score));
    matches.truncate(6);
    if let Some(lm) = latest_match {
        if !matches.iter().any(|m| m.entry_id == lm.entry_id) {
            matches.insert(0, lm);
            matches.truncate(6);
        }
    }

    if matches.is_empty() {
        let missing_focus = graph
            .and_then(|g| g.key_modules.first().cloned().or_else(|| (!g.entrypoint.is_empty()).then(|| g.entrypoint.clone())))
            .unwrap_or_else(|| "core workflow architecture".to_owned());
        matches.push(InternalMemoryMatch {
            classification: MemoryMatchClassification::UnseenGap,
            source_store: "web_workflows".to_owned(),
            entry_id: format!("gap:{}", normalize_key(&missing_focus).replace('/', "_")),
            title: format!("Index reference workflow for {missing_focus}"),
            overlap_score: 0,
            matched_tokens: signal_tokens.iter().take(4).cloned().collect(),
            comparison_note: format!(
                "No learned workflows in local cache for '{missing_focus}'. Index a matching reference workflow via Settings -> Training next."
            ),
        });
    }

    matches
}

fn build_workflow_match_summary(
    latest_entry: Option<&WebWorkflowEntry>,
    graph: Option<&CompactWorkflowGraph>,
    memory_matches: &[InternalMemoryMatch],
    generated_proposals: &[ProposedImprovement],
) -> WorkflowMatchSummary {
    let target_workflow = extract_target_workflow_label(latest_entry);
    let latest_match = latest_entry.and_then(|e| memory_matches.iter().find(|m| m.entry_id == e.id));
    let classification = latest_match
        .map(|m| m.classification)
        .or_else(|| memory_matches.first().map(|m| m.classification))
        .unwrap_or(MemoryMatchClassification::UnseenGap);
    let (entry_mods, entry_steps) = collect_observed_from_entry(latest_entry);
    let observed_modules = if !entry_mods.is_empty() {
        entry_mods
    } else {
        graph.map(|g| g.key_modules.iter().take(6).cloned().collect()).unwrap_or_default()
    };
    let observed_steps = if !entry_steps.is_empty() {
        entry_steps
    } else {
        graph.map(|g| g.flow_steps.iter().take(5).cloned().collect()).unwrap_or_default()
    };

    let proposal_count = generated_proposals.len();
    let mod_text = if observed_modules.is_empty() {
        "workspace modules".to_owned()
    } else {
        observed_modules.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
    };
    let step_text = if observed_steps.is_empty() {
        "workflow stages".to_owned()
    } else {
        observed_steps.iter().take(3).cloned().collect::<Vec<_>>().join(" -> ")
    };

    let reason = if proposal_count == 0 {
        if latest_entry.is_none() {
            format!("0 gated code proposals generated: checked workspace ({mod_text}; {step_text}) and found no oversized modules or TODO stubs, with no indexed learned workflows yet.")
        } else {
            match classification {
                MemoryMatchClassification::UnseenGap => format!(
                    "0 gated code patches generated: newly indexed '{target_workflow}' ({mod_text}; {step_text}) has 0 direct symbol/stack overlap with current workspace files, so it was logged as unseen_gap without synthetic file edits."
                ),
                MemoryMatchClassification::CrossDomainTransfer => {
                    let tokens = latest_match
                        .filter(|m| !m.matched_tokens.is_empty())
                        .map(|m| m.matched_tokens.join(", "))
                        .unwrap_or_else(|| "flow overlap".to_owned());
                    format!(
                        "0 gated code patches generated: '{target_workflow}' ({mod_text}; {step_text}) matched structural stages ({tokens}), while current workspace files had no direct file-level issues requiring edits."
                    )
                }
                MemoryMatchClassification::MatchedExisting => {
                    let tokens = latest_match
                        .filter(|m| !m.matched_tokens.is_empty())
                        .map(|m| m.matched_tokens.join(", "))
                        .unwrap_or_else(|| mod_text.clone());
                    format!(
                        "0 new code patches generated: '{target_workflow}' matches existing workspace memory ({tokens}) and workspace files already satisfy audit checks."
                    )
                }
            }
        }
    } else {
        let noun = if proposal_count == 1 { "gated proposal" } else { "gated proposals" };
        let cls_tag = match classification {
            MemoryMatchClassification::MatchedExisting => "matched_existing",
            MemoryMatchClassification::CrossDomainTransfer => "cross_domain_transfer",
            MemoryMatchClassification::UnseenGap => "unseen_gap",
        };
        if latest_entry.is_some() {
            format!("{proposal_count} {noun} generated after checking target workflow '{target_workflow}' ({cls_tag}; observed {mod_text} across {step_text}).")
        } else {
            format!("{proposal_count} {noun} generated from workspace workflow audit ({mod_text}; {step_text}).")
        }
    };

    WorkflowMatchSummary {
        target_workflow,
        classification,
        observed_modules,
        observed_steps,
        proposal_count,
        reason,
    }
}

fn build_thinking_trace(
    graph: Option<&CompactWorkflowGraph>,
    memory_matches: &[InternalMemoryMatch],
    candidate_proposals: &[ProposedImprovement],
    match_summary: &WorkflowMatchSummary,
) -> ThinkingTrace {
    let ep = graph
        .map(|g| g.entrypoint.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace");
    let modules_str = graph
        .filter(|g| !g.key_modules.is_empty())
        .map(|g| g.key_modules.iter().take(4).cloned().collect::<Vec<_>>().join(", "))
        .unwrap_or_else(|| "top-level modules".to_owned());
    let flow_str = graph
        .filter(|g| !g.flow_steps.is_empty())
        .map(|g| g.flow_steps.join(" -> "))
        .unwrap_or_else(|| "input -> router/parser -> core engine -> cache/UI".to_owned());
    let edge_count = graph.map(|g| g.edges.len()).unwrap_or(0);

    let mut step1_highlights = vec![format!("Target workflow: {}", match_summary.target_workflow)];
    if !match_summary.observed_modules.is_empty() {
        step1_highlights.push(format!("Observed repo modules: {}", match_summary.observed_modules.join(", ")));
    }
    if !match_summary.observed_steps.is_empty() {
        step1_highlights.push(format!("Observed repo steps: {}", match_summary.observed_steps.join(" -> ")));
    }
    step1_highlights.push(format!("Workspace entrypoint: {ep}"));
    if let Some(g) = graph {
        if !g.edges.is_empty() {
            step1_highlights.push(format!("Edges: {}", g.edges.iter().take(3).cloned().collect::<Vec<_>>().join("; ")));
        }
    }

    let step1 = ThinkingTraceStep {
        step: 1,
        key: "understand_workflow".to_owned(),
        title: "Understand Workflow".to_owned(),
        summary: format!(
            "Target workflow '{}' ({}); mapped workspace '{}' ({edge_count} dependency edges) following {flow_str}.",
            match_summary.target_workflow,
            match_summary.observed_modules.first().map(String::as_str).unwrap_or(&modules_str),
            ep
        ),
        highlights: step1_highlights,
    };

    let matched_count = memory_matches
        .iter()
        .filter(|m| m.classification == MemoryMatchClassification::MatchedExisting)
        .count();
    let transfer_count = memory_matches
        .iter()
        .filter(|m| m.classification == MemoryMatchClassification::CrossDomainTransfer)
        .count();
    let gap_count = memory_matches
        .iter()
        .filter(|m| m.classification == MemoryMatchClassification::UnseenGap)
        .count();
    let cls_tag = match match_summary.classification {
        MemoryMatchClassification::MatchedExisting => "matched_existing",
        MemoryMatchClassification::CrossDomainTransfer => "cross_domain_transfer",
        MemoryMatchClassification::UnseenGap => "unseen_gap",
    };

    let step2 = ThinkingTraceStep {
        step: 2,
        key: "check_internal_memory".to_owned(),
        title: "Check Internal Memory".to_owned(),
        summary: format!(
            "Evaluated '{}' as {cls_tag}: {matched_count} matched_existing, {transfer_count} cross_domain_transfer, {gap_count} unseen_gap.",
            match_summary.target_workflow
        ),
        highlights: memory_matches
            .iter()
            .take(4)
            .map(|m| {
                let tag = match m.classification {
                    MemoryMatchClassification::MatchedExisting => "matched_existing",
                    MemoryMatchClassification::CrossDomainTransfer => "cross_domain_transfer",
                    MemoryMatchClassification::UnseenGap => "unseen_gap",
                };
                format!("[{tag}] {}: {}", m.title, m.comparison_note)
            })
            .collect(),
    };

    let transfer_reason = memory_matches
        .iter()
        .find(|m| m.classification != MemoryMatchClassification::UnseenGap)
        .map(|m| {
            format!(
                "Applying insights from '{}' improves routing clarity, indexing coverage, error handling, and cache recall while keeping frozen base weights untouched.",
                m.title
            )
        })
        .unwrap_or_else(|| {
            format!(
                "Compared '{}' safely against workspace boundaries without forcing mismatched code edits; frozen base weights remain untouched.",
                match_summary.target_workflow
            )
        });

    let step3 = ThinkingTraceStep {
        step: 3,
        key: "reason_self_transfer".to_owned(),
        title: "Reason About Self-Transfer".to_owned(),
        summary: transfer_reason,
        highlights: vec![
            "Routing & indexing: align entrypoint/module edges with intent & correction guards.".to_owned(),
            "Error handling & memory: keep PathGuard + backup-first writes with frozen base weights.".to_owned(),
        ],
    };

    let pending_titles: Vec<String> = candidate_proposals
        .iter()
        .filter(|p| p.status == ProposalStatus::Pending)
        .take(3)
        .map(|p| format!("{} ({})", p.title, p.target_path))
        .collect();
    let step4 = ThinkingTraceStep {
        step: 4,
        key: "synthesize_gated_action".to_owned(),
        title: "Synthesize Gated Action".to_owned(),
        summary: match_summary.reason.clone(),
        highlights: if pending_titles.is_empty() {
            vec![format!("0 gated edits emitted ({cls_tag}); match summary recorded.")]
        } else {
            pending_titles
        },
    };

    ThinkingTrace {
        completed_steps: 4,
        stopped_reason: None,
        steps: vec![step1, step2, step3, step4],
    }
}

pub fn format_concise_thinking_summary(store: &SelfImprovementsStore) -> Option<String> {
    if !store.self_improvement_enabled {
        return None;
    }
    let trace = store.thinking_trace.as_ref()?;
    if trace.steps.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    if let Some(ref ms) = store.workflow_match_summary {
        let cls = match ms.classification {
            MemoryMatchClassification::MatchedExisting => "matched_existing",
            MemoryMatchClassification::CrossDomainTransfer => "cross_domain_transfer",
            MemoryMatchClassification::UnseenGap => "unseen_gap",
        };
        lines.push(format!("Target workflow: {} ({cls}) — {}", ms.target_workflow, ms.reason));
    }
    lines.push("Thinking Summary (workflow -> internal memory -> self-transfer -> gated action):".to_owned());
    for step in trace.steps.iter().take(4) {
        lines.push(format!("{}. {}: {}", step.step, step.title, step.summary));
    }
    Some(lines.join("\n"))
}

/// Step 1 + Step 3: Bounded workflow- & memory-aware audit producing ranked Proposed Improvements.
/// Strictly returns without mutating proposals or traces when `self_improvement_enabled` is `false`.
pub fn run_self_improvement_audit(
    guard: &PathGuard,
    root: &Path,
    workspace_files: &[(String, String)],
) -> Result<SelfImprovementsStore, String> {
    let mut store = SelfImprovementsStore::load_or_default(guard, root);
    if !store.self_improvement_enabled {
        return Ok(store);
    }
    let before_pending = store
        .proposals
        .iter()
        .filter(|p| p.status == ProposalStatus::Pending)
        .count();
    store.run_status = SelfImprovementRunStatus::Running;
    store.progress_percent = 25;
    store.stage_label = "Understand Workflow: mapping entrypoints, modules & flow steps...".to_owned();
    let now = current_epoch_ms();

    let (workflow_graph, workflow_graphs, workflow_signals) =
        extract_workspace_workflow_graphs(workspace_files);
    store.workflow_graph = workflow_graph.clone();
    store.workflow_graphs = workflow_graphs;

    store.progress_percent = 50;
    store.stage_label = "Check Internal Memory: matching ROM workflows & patterns...".to_owned();
    let memory_matches = match_internal_workflow_memory(
        guard,
        root,
        workflow_graph.as_ref(),
        &workflow_signals,
        &store,
    );
    store.memory_matches = memory_matches.clone();
    let lead_class = memory_matches.first().map(|m| m.classification);

    store.progress_percent = 75;
    store.stage_label = "Reason About Self-Transfer: evaluating routing, indexing & safety...".to_owned();

    let mut scanned = 0usize;
    let mut intent_router_hits = Vec::new();
    let mut staged_proposals: Vec<ProposedImprovement> = Vec::new();

    for (rel, content) in workspace_files {
        if scanned >= MAX_AUDIT_SCAN_FILES {
            break;
        }
        if !is_audit_eligible_code_path(rel) || content.len() > MAX_AUDIT_FILE_BYTES {
            continue;
        }
        scanned += 1;
        let lines: Vec<&str> = content.lines().collect();
        let line_count = lines.len();

        // Oversized engine module check (> 500 lines)
        if line_count > MAX_AUDIT_FILE_LINES {
            let id = format!(
                "size:{}",
                compute_sha256_bytes(rel.as_bytes()).chars().take(10).collect::<String>()
            );
            staged_proposals.push(ProposedImprovement {
                id,
                kind: "split_module".to_owned(),
                title: format!("Split oversized file {rel} ({line_count} lines)"),
                target_path: rel.clone(),
                line: Some(1),
                rationale: format!(
                    "{rel} exceeds the {MAX_AUDIT_FILE_LINES}-line maintainability target; splitting cohesive helpers reduces review & compile load."
                ),
                suggested_patch: format!(
                    "Extract standalone helpers from {rel} into a sibling submodule and re-export public symbols."
                ),
                draft_diff: Some(format!(
                    "--- a/{rel}\n+++ b/{rel}\n@@ -1,3 +1,5 @@\n+// Split helpers into a dedicated sibling submodule\n // Keep orchestration lean ({line_count} lines)"
                )),
                memory_classification: lead_class,
                score: 70 + ((line_count.saturating_sub(MAX_AUDIT_FILE_LINES) / 100).min(20) as i32),
                status: ProposalStatus::Pending,
                source: "code_audit".to_owned(),
                created_at_ms: now,
            });
        }

        // Duplicate intent-routing pattern signal
        if rel.to_ascii_lowercase().contains("intent_router")
            || rel.to_ascii_lowercase().contains("projectcheckintent")
        {
            intent_router_hits.push(rel.clone());
        }

        // Real comment-only TODO / FIXME / unimplemented!() check
        let mut todo_line: Option<usize> = None;
        let mut unwrap_count = 0usize;
        for (idx, line) in lines.iter().enumerate() {
            if todo_line.is_none() && is_real_todo_comment_line(line) {
                todo_line = Some(idx + 1);
            }
            if rel.ends_with(".rs")
                && !line.trim_start().starts_with("//")
                && line.contains(".unwrap()")
                && !line.contains("#[cfg(test)]")
            {
                unwrap_count += 1;
            }
        }
        if let Some(ln) = todo_line {
            let id = format!(
                "todo:{}:{ln}",
                compute_sha256_bytes(rel.as_bytes()).chars().take(8).collect::<String>()
            );
            staged_proposals.push(ProposedImprovement {
                id,
                kind: "resolve_todo".to_owned(),
                title: format!("Resolve TODO/FIXME stub in {rel}:{ln}"),
                target_path: rel.clone(),
                line: Some(ln),
                rationale: format!(
                    "Found an unfinished comment marker or stub macro at line {ln} of {rel}."
                ),
                suggested_patch: format!(
                    "Replace the placeholder at {rel}:{ln} with explicit bounded logic or error handling."
                ),
                draft_diff: Some(format!(
                    "--- a/{rel}\n+++ b/{rel}\n@@ -{ln},1 +{ln},2 @@\n-// TODO: stub\n+// Bounded implementation with explicit Result error handling"
                )),
                memory_classification: lead_class,
                score: 64,
                status: ProposalStatus::Pending,
                source: "code_audit".to_owned(),
                created_at_ms: now,
            });
        }
        if rel.ends_with(".rs") && unwrap_count >= 5 {
            let id = format!(
                "unwrap:{}",
                compute_sha256_bytes(rel.as_bytes()).chars().take(10).collect::<String>()
            );
            staged_proposals.push(ProposedImprovement {
                id,
                kind: "error_handling".to_owned(),
                title: format!("Harden {unwrap_count} .unwrap() call(s) in {rel}"),
                target_path: rel.clone(),
                line: None,
                rationale: format!(
                    "Multiple bare .unwrap() calls in {rel} can panic on unexpected workspace input."
                ),
                suggested_patch: "Replace bare .unwrap() calls on external inputs with `?` or safe fallbacks.".to_owned(),
                draft_diff: Some(format!(
                    "--- a/{rel}\n+++ b/{rel}\n-let val = op().unwrap();\n+let val = op().map_err(|_| \"Operation failed\")?;"
                )),
                memory_classification: lead_class,
                score: 68,
                status: ProposalStatus::Pending,
                source: "code_audit".to_owned(),
                created_at_ms: now,
            });
        }
    }

    if intent_router_hits.len() >= 2 {
        let target = intent_router_hits[0].clone();
        staged_proposals.push(ProposedImprovement {
            id: "routing:parity_audit".to_owned(),
            kind: "routing_rule".to_owned(),
            title: "Keep Rust and preview intent rules in sync".to_owned(),
            target_path: target.clone(),
            line: None,
            rationale: format!(
                "Detected {} intent-routing modules ({}); periodic parity checks avoid mismatched Hinglish/English routing.",
                intent_router_hits.len(),
                intent_router_hits.join(", ")
            ),
            suggested_patch: "Share regression test prompts across Rust intent_router tests and preview routing.".to_owned(),
            draft_diff: Some(format!(
                "--- a/{target}\n+++ b/{target}\n+// Sync shared Hinglish/English routing cases across core and preview"
            )),
            memory_classification: Some(MemoryMatchClassification::CrossDomainTransfer),
            score: 60,
            status: ProposalStatus::Pending,
            source: "code_audit".to_owned(),
            created_at_ms: now,
        });
    }

    let web_store = WebWorkflowStore::load_or_default(guard, root);
    let latest_entry = select_latest_web_workflow_entry(&web_store.entries);
    if let Some(le) = latest_entry {
        let latest_match = memory_matches.iter().find(|m| m.entry_id == le.id);
        if latest_match.map(|m| m.classification) == Some(MemoryMatchClassification::CrossDomainTransfer)
            && staged_proposals.is_empty()
        {
            let label = extract_target_workflow_label(Some(le));
            let (_, obs_steps) = collect_observed_from_entry(Some(le));
            let steps_str = if obs_steps.is_empty() {
                "workflow stages".to_owned()
            } else {
                obs_steps.iter().take(3).cloned().collect::<Vec<_>>().join(" -> ")
            };
            staged_proposals.push(ProposedImprovement {
                id: format!(
                    "transfer:{}",
                    compute_sha256_bytes(le.id.as_bytes()).chars().take(8).collect::<String>()
                ),
                kind: "cross_domain_transfer".to_owned(),
                title: format!("Adopt pattern from {label}"),
                target_path: workflow_graph
                    .as_ref()
                    .map(|g| g.entrypoint.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| LEARNED_PATTERNS_PATH.to_owned()),
                line: None,
                rationale: format!(
                    "'{label}' shares transferable stages ({steps_str}); review before applying any workspace changes."
                ),
                suggested_patch: format!("Align module boundaries using observed stages from '{label}'."),
                draft_diff: Some(format!(
                    "--- a/local_paths/rom_cache/learned_patterns.json\n+++ b/local_paths/rom_cache/learned_patterns.json\n+  // Transfer note ({label}): {steps_str}"
                )),
                memory_classification: Some(MemoryMatchClassification::CrossDomainTransfer),
                score: 56,
                status: ProposalStatus::Pending,
                source: "code_audit".to_owned(),
                created_at_ms: now,
            });
        }
    }

    let match_summary = build_workflow_match_summary(
        latest_entry,
        workflow_graph.as_ref(),
        &memory_matches,
        &staged_proposals,
    );
    store.target_workflow = Some(match_summary.target_workflow.clone());
    store.workflow_match_summary = Some(match_summary.clone());

    // Complete Steps 1-3 -> Synthesize Step 4 before exposing proposals
    for prop in staged_proposals {
        store.upsert_proposal(prop);
    }
    store.thinking_trace = Some(build_thinking_trace(
        workflow_graph.as_ref(),
        &memory_matches,
        &store.proposals,
        &match_summary,
    ));

    let after_pending = store
        .proposals
        .iter()
        .filter(|p| p.status == ProposalStatus::Pending)
        .count();
    let reviewed_count = store
        .proposals
        .iter()
        .filter(|p| p.status != ProposalStatus::Pending)
        .count();
    let new_proposals = after_pending.saturating_sub(before_pending);
    let summary = if reviewed_count > 0 {
        format!(
            "{new_proposals} new proposal{} · Reviewed: {reviewed_count}",
            if new_proposals == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "{new_proposals} new proposal{}",
            if new_proposals == 1 { "" } else { "s" }
        )
    };

    store.last_audit_at_ms = Some(now);
    store.run_status = SelfImprovementRunStatus::Completed;
    store.progress_percent = 100;
    store.stage_label = "Synthesize Gated Action: proposals ready (gated behind Apply / Dismiss)".to_owned();
    store.last_run_summary = Some(summary);
    store.save(guard, root)?;
    Ok(store)
}

/// Step 2: Records an anonymized correction lesson when `self_improvement_enabled == true`.
/// Strictly a no-op when disabled.
pub fn record_correction_lesson(
    guard: &PathGuard,
    root: &Path,
    prompt_pattern: &str,
    wrong_intent: &str,
    expected_intent: &str,
) -> Result<Option<ProposedImprovement>, String> {
    let mut store = SelfImprovementsStore::load_or_default(guard, root);
    if !store.self_improvement_enabled {
        return Ok(None);
    }
    let before_pending = store
        .proposals
        .iter()
        .filter(|p| p.status == ProposalStatus::Pending)
        .count();
    let maybe_prop = store.record_correction(prompt_pattern, wrong_intent, expected_intent);
    let corr_signals = vec![
        clean_bounded_text(prompt_pattern, 48),
        clean_bounded_text(wrong_intent, 32),
        clean_bounded_text(expected_intent, 32),
    ];
    let memory_matches = match_internal_workflow_memory(
        guard,
        root,
        store.workflow_graph.as_ref(),
        &corr_signals,
        &store,
    );
    let web_store = WebWorkflowStore::load_or_default(guard, root);
    let latest_entry = select_latest_web_workflow_entry(&web_store.entries);
    let generated_slice: Vec<ProposedImprovement> = maybe_prop.iter().cloned().collect();
    let match_summary = build_workflow_match_summary(
        latest_entry,
        store.workflow_graph.as_ref(),
        &memory_matches,
        &generated_slice,
    );
    store.target_workflow = Some(match_summary.target_workflow.clone());
    store.workflow_match_summary = Some(match_summary.clone());
    store.memory_matches = memory_matches.clone();
    store.thinking_trace = Some(build_thinking_trace(
        store.workflow_graph.as_ref(),
        &memory_matches,
        &store.proposals,
        &match_summary,
    ));

    let after_pending = store
        .proposals
        .iter()
        .filter(|p| p.status == ProposalStatus::Pending)
        .count();
    let reviewed_count = store
        .proposals
        .iter()
        .filter(|p| p.status != ProposalStatus::Pending)
        .count();
    let new_proposals = after_pending.saturating_sub(before_pending);
    store.last_audit_at_ms = Some(current_epoch_ms());
    store.run_status = SelfImprovementRunStatus::Completed;
    store.progress_percent = 100;
    store.stage_label = "Synthesize Gated Action: proposals ready (gated behind Apply / Dismiss)".to_owned();
    store.last_run_summary = Some(if reviewed_count > 0 {
        format!(
            "{new_proposals} new proposal{} · Reviewed: {reviewed_count}",
            if new_proposals == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "{new_proposals} new proposal{}",
            if new_proposals == 1 { "" } else { "s" }
        )
    });
    store.save(guard, root)?;
    Ok(maybe_prop)
}

/// Step 4 (Apply): Requires explicit user approval. Never silently edits workspace source files.
/// For intent-rule proposals, records a guarded rule in `learned_patterns.json`.
/// For source-file proposals, creates a backup-first snapshot check and marks the proposal applied.
fn parse_replace_once_patch(patch: &str) -> Option<(&str, &str)> {
    let body = patch.strip_prefix("replace_once:\n<<<\n")?;
    let body = body.strip_suffix("\n>>>")?;
    let (old_s, new_s) = body.split_once("\n===\n")?;
    if old_s.is_empty() || old_s == new_s {
        return None;
    }
    Some((old_s, new_s))
}

pub fn apply_improvement_proposal(
    guard: &PathGuard,
    root: &Path,
    proposal_id: &str,
) -> Result<SelfImprovementsStore, String> {
    let mut store = SelfImprovementsStore::load_or_default(guard, root);
    let Some(idx) = store.proposals.iter().position(|p| p.id == proposal_id) else {
        return Err("Proposal not found.".to_owned());
    };
    let prop = store.proposals[idx].clone();
    if prop.status != ProposalStatus::Pending {
        return Ok(store);
    }

    let mut action_note = "Reviewed".to_owned();
    if prop.kind == "intent_rule" {
        let mut learned = LearnedPatternsStore::load_or_default(guard, root);
        let pattern = prop.title.clone();
        let (wrong, preferred) = prop
            .rationale
            .split_once("->")
            .map(|(w, p)| (w.trim(), p.trim()))
            .filter(|(w, p)| !w.is_empty() && !p.is_empty())
            .unwrap_or(("previous_intent", "user_approved_rule"));
        learned.record_rejected_intent(&pattern, wrong, preferred);
        learned.save(guard, root)?;
        action_note = "Applied intent rule".to_owned();
    } else if !prop.target_path.is_empty() && prop.target_path != LEARNED_PATTERNS_PATH {
        let check = guard.check_path(&prop.target_path);
        if !check.allowed {
            return Err("Proposal target is blocked by workspace security policy.".to_owned());
        }
        let src_path = PathBuf::from(&check.canonical_path);
        if src_path.is_file() {
            let backup_dir = root.join("local_paths/backups/self_improve");
            fs::create_dir_all(&backup_dir).map_err(|e| e.to_string())?;
            let backup_name = format!(
                "{}_{}.bak",
                compute_sha256_bytes(prop.id.as_bytes()).chars().take(8).collect::<String>(),
                current_epoch_ms()
            );
            fs::copy(&src_path, backup_dir.join(backup_name)).map_err(|e| e.to_string())?;

            if let Some((old_s, new_s)) = parse_replace_once_patch(&prop.suggested_patch) {
                let current = fs::read_to_string(&src_path).map_err(|e| e.to_string())?;
                let matches = current.matches(old_s).count();
                if matches != 1 {
                    return Err(format!(
                        "Could not safely apply patch: expected 1 match, found {matches}."
                    ));
                }
                let updated = current.replacen(old_s, new_s, 1);
                write_atomic_bytes(&src_path, updated.as_bytes())?;
                action_note = format!("Applied patch to {} (backup saved)", prop.target_path);
            } else {
                action_note = format!(
                    "Advisory approved for {} (no auto-patch attached; backup saved)",
                    prop.target_path
                );
            }
        }
    }

    store.proposals[idx].status = ProposalStatus::Applied;
    let reviewed_count = store
        .proposals
        .iter()
        .filter(|p| p.status != ProposalStatus::Pending)
        .count();
    store.last_run_summary = Some(format!("{action_note} · Reviewed: {reviewed_count}"));
    store.save(guard, root)?;
    Ok(store)
}

/// Step 4 (Dismiss): Marks a proposal dismissed so it is not re-suggested on subsequent scans.
pub fn dismiss_improvement_proposal(
    guard: &PathGuard,
    root: &Path,
    proposal_id: &str,
) -> Result<SelfImprovementsStore, String> {
    let mut store = SelfImprovementsStore::load_or_default(guard, root);
    let Some(prop) = store.proposals.iter_mut().find(|p| p.id == proposal_id) else {
        return Err("Proposal not found.".to_owned());
    };
    prop.status = ProposalStatus::Dismissed;
    let reviewed_count = store
        .proposals
        .iter()
        .filter(|p| p.status != ProposalStatus::Pending)
        .count();
    store.last_run_summary = Some(format!("0 new proposals · Reviewed: {reviewed_count}"));
    store.save(guard, root)?;
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_bounded_patterns_and_quarantines_repeated_failures() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/rom_cache")).unwrap();
        fs::create_dir_all(root.join("local_paths/quarantine")).unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        let mut store = LearnedPatternsStore::load_or_default(&guard, root);
        assert!(store.weights_frozen);
        assert_eq!(
            store.apply_typo_corrections("how i cane chack project"),
            "how i can check project"
        );

        store.record_rejected_intent("how can i create a video editor?", "CreateFile", "AnswerOnly");
        store.record_compile_feedback(12, 0, 0, Some("crates/codecs"));
        store.record_diff_decision(DiffFeedbackDecision::Accepted, "crates/codecs");
        store.record_diff_decision(DiffFeedbackDecision::RolledBack, "crates/render");
        store.record_baseline_regression("latency_ms", "regression above budget");

        // Repeated failures quarantine a noisy hint instead of looping
        for _ in 0..QUARANTINE_FAILURE_THRESHOLD {
            store.upsert_hint("noisy:rule", "workspace", "bad hint", "test", false);
        }
        assert!(store
            .ranked_hints
            .iter()
            .find(|h| h.id == "noisy:rule")
            .is_some_and(|h| h.quarantined));

        store.save(&guard, root).unwrap();

        let reloaded = LearnedPatternsStore::load_or_default(&guard, root);
        assert!(reloaded.weights_frozen);
        assert_eq!(reloaded.stats.compile_scans, 1);
        assert_eq!(reloaded.stats.diffs_accepted, 1);
        assert_eq!(reloaded.stats.diff_rollbacks, 1);
        assert_eq!(reloaded.stats.baseline_regressions, 1);
        assert!(reloaded.ranked_active_hints(None, 8).iter().all(|h| h.id != "noisy:rule"));

        let status = format_self_learning_status(&reloaded, ReplyLocale::English);
        assert!(status.contains("frozen and read-only"));
        assert!(status.contains("learned_patterns.json"));
        assert!(!status.to_ascii_lowercase().contains("sha256"));
    }

    #[test]
    fn quarantines_tampered_or_unfrozen_store() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/rom_cache")).unwrap();
        fs::create_dir_all(root.join("local_paths/quarantine")).unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        let mut store = LearnedPatternsStore::default();
        store.save(&guard, root).unwrap();

        // Corrupt/tamper store without updating manifest -> verification fails and file is quarantined
        fs::write(
            root.join(LEARNED_PATTERNS_PATH),
            r#"{"schema_version":1,"weights_frozen":false}"#,
        )
        .unwrap();

        let recovered = LearnedPatternsStore::load_or_default(&guard, root);
        assert!(recovered.weights_frozen);
        assert_eq!(recovered.stats.quarantined_patterns, 1);
        assert!(!root.join(LEARNED_PATTERNS_PATH).exists());
        assert_eq!(fs::read_dir(root.join("local_paths/quarantine")).unwrap().count(), 1);
    }

    #[test]
    fn self_improvement_toggle_defaults_off_and_gates_audit_and_corrections() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/rom_cache")).unwrap();
        fs::create_dir_all(root.join("local_paths/backups")).unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        assert!(!load_self_improvement_enabled(&guard, root));
        let big = (0..520).map(|i| format!("let x_{i} = {i};\n")).collect::<String>();
        let files = vec![
            ("src/big.rs".to_owned(), big),
            (".github/workflows/ci.yml".to_owned(), "// TODO: ignore ci\n".to_owned()),
            ("res/drawable/icon.xml".to_owned(), "<!-- TODO -->\n".to_owned()),
        ];

        // When OFF: zero proposals, zero corrections captured
        let off_store = run_self_improvement_audit(&guard, root, &files).unwrap();
        assert!(!off_store.self_improvement_enabled);
        assert!(off_store.proposals.is_empty());
        assert!(
            record_correction_lesson(&guard, root, "nahi file mat banao", "CreateFile", "AnswerOnly")
                .unwrap()
                .is_none()
        );

        // When ON: bounded audit flags oversized code file (skips .github and XML)
        set_self_improvement_enabled(&guard, root, true).unwrap();
        let on_store = run_self_improvement_audit(&guard, root, &files).unwrap();
        assert!(on_store.proposals.iter().any(|p| p.target_path == "src/big.rs"));
        assert!(on_store.proposals.iter().all(|p| !p.target_path.contains(".github")));
        assert!(on_store.proposals.iter().all(|p| !p.target_path.ends_with(".xml")));

        // Correction produces a pending proposal; user can dismiss it
        let corr_prop = record_correction_lesson(
            &guard,
            root,
            "nahi file mat banao",
            "CreateFile",
            "AnswerOnly",
        )
        .unwrap()
        .expect("correction proposal expected");
        let after_dismiss = dismiss_improvement_proposal(&guard, root, &corr_prop.id).unwrap();
        assert_eq!(
            after_dismiss
                .proposals
                .iter()
                .find(|p| p.id == corr_prop.id)
                .unwrap()
                .status,
            ProposalStatus::Dismissed
        );
    }

    #[test]
    fn workflow_extraction_memory_matching_and_four_step_thinking_trace_work() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/rom_cache")).unwrap();
        fs::create_dir_all(root.join("local_paths/backups")).unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        // Seed web_workflows.json with a related workflow entry
        crate::web_workflow_trainer::learn_topic_from_notes(
            &guard,
            root,
            "Intent Router Parser Cache Pipeline",
            "Modular router parser engine pipeline mapping input prompts to cache rules and error handlers.",
        );

        let files = vec![
            (
                "src/main.rs".to_owned(),
                "use crate::router::parse_user_intent;\nfn main() {\n // TODO: wire router\n}\n".to_owned(),
            ),
            (
                "src/router/intent_router.rs".to_owned(),
                "pub fn parse_user_intent() {}\n".to_owned(),
            ),
        ];

        set_self_improvement_enabled(&guard, root, true).unwrap();
        let store = run_self_improvement_audit(&guard, root, &files).unwrap();
        let graph = store.workflow_graph.as_ref().expect("workflow graph expected");
        assert_eq!(graph.entrypoint, "src/main.rs");
        assert!(!graph.edges.is_empty());
        assert!(!graph.flow_steps.is_empty());
        assert!(!store.memory_matches.is_empty());
        assert_eq!(
            store.target_workflow.as_deref(),
            Some("Intent Router Parser Cache Pipeline")
        );
        let summary = store
            .workflow_match_summary
            .as_ref()
            .expect("workflow match summary expected");
        assert!(!summary.reason.is_empty());
        let trace = store.thinking_trace.as_ref().expect("thinking trace expected");
        assert_eq!(trace.completed_steps, 4);
        assert_eq!(trace.steps.len(), 4);
        assert_eq!(trace.steps[0].key, "understand_workflow");
        assert_eq!(trace.steps[1].key, "check_internal_memory");
        assert_eq!(trace.steps[2].key, "reason_self_transfer");
        assert_eq!(trace.steps[3].key, "synthesize_gated_action");
        assert!(store.proposals.iter().any(|p| p.draft_diff.is_some()));

        // Newly indexed external Microsoft repo with 0 code overlap still updates Target workflow & summary cleanly
        crate::web_workflow_trainer::learn_topic_from_notes(
            &guard,
            root,
            "microsoft/semantic-kernel",
            "Planner kernel memory plugins orchestrate CSharp skills without touching Rust crates.",
        );
        let clean_files = vec![(
            "src/lib.rs".to_owned(),
            "pub fn hello_workspace() -> bool { true }\n".to_owned(),
        )];
        let second = run_self_improvement_audit(&guard, root, &clean_files).unwrap();
        assert_eq!(second.target_workflow.as_deref(), Some("microsoft/semantic-kernel"));
        let second_summary = second.workflow_match_summary.as_ref().unwrap();
        assert_eq!(second_summary.classification, MemoryMatchClassification::UnseenGap);
        assert_eq!(second_summary.proposal_count, 0);
        assert!(second_summary.reason.contains("0 gated code patches"));

        // Stack/architecture-level alignment (rust/tauri/ipc/wgpu/webview/desktop) classifies as CrossDomainTransfer even with 0 symbol overlap
        crate::web_workflow_trainer::learn_topic_from_notes(
            &guard,
            root,
            "tauri-apps/wry-wgpu-shell",
            "Cross-platform Rust desktop WebView shell using Tauri IPC and WGPU compositor.",
        );
        let tauri_ws_files = vec![
            (
                "app_ui_windows/src-tauri/src/ipc_host.rs".to_owned(),
                "pub fn boot_workbench() {}\n".to_owned(),
            ),
            (
                "app_ui_windows/src-tauri/Cargo.toml".to_owned(),
                "[dependencies]\ntauri = \"2\"\nwgpu = \"0.20\"\n".to_owned(),
            ),
        ];
        let third = run_self_improvement_audit(&guard, root, &tauri_ws_files).unwrap();
        assert_eq!(third.target_workflow.as_deref(), Some("tauri-apps/wry-wgpu-shell"));
        let third_summary = third.workflow_match_summary.as_ref().unwrap();
        assert_eq!(
            third_summary.classification,
            MemoryMatchClassification::CrossDomainTransfer
        );

        let deduped = deduplicate_workflow_steps(
            &[
                "Purpose: entry -> decode/parse -> output/export/UI".to_owned(),
                "How it works: entry -> decode/parse -> output/export/UI".to_owned(),
                "decode/parse".to_owned(),
                "output/export/UI".to_owned(),
            ],
            Some("entry -> decode/parse -> output/export/UI"),
            6,
        );
        assert_eq!(deduped, vec!["entry", "decode/parse", "output/export/UI"]);
    }
}
