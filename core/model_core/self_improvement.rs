//! Bounded, PathGuard-enforced self-learning & self-improvement loop.
//! Quantized base model weights stay strictly frozen/read-only.
//! Improvements are recorded as capped local typo rules, rejected-intent guards,
//! compile/diff/baseline feedback, and quarantine-gated rulebook hints.

use crate::artifact_verifier::{verify_artifact, ArtifactManifest, ManifestArtifactEntry};
use crate::hindi_locale::ReplyLocale;
use crate::path_guard::{normalize_key, PathGuard};
use crate::quarantine_vault::{is_quarantined_path, quarantine_artifact};
use crate::redactor::redact_text;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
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
}
