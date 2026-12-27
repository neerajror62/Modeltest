//! Closed-loop Automatic Self-Learning & Self-Search Engine attached to the core model.
//! - Maintains bounded multi-turn `SessionContext` (`active_file`, `last_edited_files`,
//!   `last_error_code`, `last_topic`) for accurate Hinglish/English follow-ups.
//! - Mines safe, secret-free line/snippet repair rules from verified passing diffs.
//! - Runs internal codebase self-search for real bugs/hardening opportunities and pairs
//!   with gated external GitHub research (`auto_learn_detailed`).
//! - Never silently edits source code: all improvements stay staged as reviewable proposals
//!   with backup-first verification gates.

use crate::auto_learn::{auto_learn_detailed, AutoLearnReport};
use crate::path_guard::PathGuard;
use crate::redactor::contains_sensitive_data;
use crate::self_improvement::{
    MemoryMatchClassification, ProposalStatus, ProposedImprovement, SelfImprovementsStore,
};
use crate::verified_log::{dataset_stats, DatasetStats};
use crate::web_workflow_trainer::{load_training_internet_enabled, WebFetcher};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

pub const SESSION_CONTEXT_PATH: &str = "local_paths/rom_cache/session_context.json";
pub const MINED_RULES_PATH: &str = "local_paths/rom_cache/mined_rules.json";
const MAX_MINED_RULES: usize = 64;
const MAX_SNIPPET_LEN: usize = 200;
const MAX_RECENT_FILES: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionContext {
    pub last_prompt: Option<String>,
    pub last_intent: Option<String>,
    pub active_file: Option<String>,
    #[serde(default)]
    pub last_edited_files: Vec<String>,
    pub last_error_code: Option<String>,
    pub last_topic: Option<String>,
    pub turn_count: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinedRepairRule {
    pub id: String,
    pub language: String,
    pub pattern: String,
    pub replacement: String,
    pub source_prompt: String,
    pub verified_hits: u32,
    pub confidence: u8,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfSearchFinding {
    pub id: String,
    pub category: String,
    pub title: String,
    pub target_path: String,
    pub line: usize,
    pub rationale: String,
    pub old_snippet: Option<String>,
    pub new_snippet: Option<String>,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoLearningStatus {
    pub weights_frozen: bool,
    pub self_improvement_enabled: bool,
    pub training_internet_enabled: bool,
    pub mined_rules_count: usize,
    pub session_turn_count: u64,
    pub active_file: Option<String>,
    pub last_error_code: Option<String>,
    pub dataset: DatasetStats,
    pub recent_rules: Vec<MinedRepairRule>,
    pub latest_thinking_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfSearchUpgradeReport {
    pub internal_findings: Vec<SelfSearchFinding>,
    pub staged_proposals: usize,
    pub external_learn: AutoLearnReport,
    pub status: AutoLearningStatus,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn short_hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for p in parts {
        hasher.update((p.len() as u64).to_le_bytes());
        hasher.update(p.as_bytes());
    }
    hex::encode(hasher.finalize())[..12].to_owned()
}

fn write_json_atomic<T: Serialize>(guard: &PathGuard, root: &Path, rel: &str, value: &T) -> Result<(), String> {
    let target = guard.validate(&root.join(rel))?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    let _ = f.sync_all();
    drop(f);
    fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_session_context(guard: &PathGuard, root: &Path) -> SessionContext {
    let Ok(target) = guard.validate(&root.join(SESSION_CONTEXT_PATH)) else {
        return SessionContext::default();
    };
    fs::read_to_string(target)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn record_session_turn(
    guard: &PathGuard,
    root: &Path,
    prompt: &str,
    intent_kind: &str,
    active_file: Option<&str>,
    edited_files: &[String],
    error_code: Option<&str>,
) -> SessionContext {
    let mut ctx = load_session_context(guard, root);
    let safe_prompt = if contains_sensitive_data(prompt, guard.restricted_paths(), root, true) {
        "[redacted turn]".to_owned()
    } else {
        prompt.chars().take(240).collect()
    };
    ctx.last_prompt = Some(safe_prompt);
    ctx.last_intent = Some(intent_kind.to_owned());
    if let Some(f) = active_file.filter(|f| !f.trim().is_empty()) {
        ctx.active_file = Some(f.trim().to_owned());
    }
    if !edited_files.is_empty() {
        for f in edited_files {
            ctx.last_edited_files.retain(|x| x != f);
            ctx.last_edited_files.insert(0, f.clone());
        }
        ctx.last_edited_files.truncate(MAX_RECENT_FILES);
    }
    if let Some(err) = error_code.filter(|e| !e.trim().is_empty()) {
        ctx.last_error_code = Some(err.trim().to_owned());
    }
    ctx.turn_count = ctx.turn_count.saturating_add(1);
    ctx.updated_at_ms = now_ms();
    let _ = write_json_atomic(guard, root, SESSION_CONTEXT_PATH, &ctx);
    ctx
}

pub fn load_mined_rules(guard: &PathGuard, root: &Path) -> Vec<MinedRepairRule> {
    let Ok(target) = guard.validate(&root.join(MINED_RULES_PATH)) else {
        return Vec::new();
    };
    fs::read_to_string(target)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Mines a minimal, deterministic, secret-free line repair rule from a verified before/after diff.
pub fn mine_repair_rule_from_verified_diff(
    guard: &PathGuard,
    root: &Path,
    language: &str,
    before_code: &str,
    after_code: &str,
    source_prompt: &str,
) -> Result<Option<MinedRepairRule>, String> {
    if before_code == after_code {
        return Ok(None);
    }
    if [before_code, after_code, source_prompt]
        .iter()
        .any(|s| contains_sensitive_data(s, guard.restricted_paths(), root, true))
    {
        return Ok(None);
    }

    let before_lines: Vec<&str> = before_code.lines().collect();
    let after_lines: Vec<&str> = after_code.lines().collect();
    if before_lines.len() != after_lines.len() {
        return Ok(None);
    }
    let diffs: Vec<(&str, &str)> = before_lines
        .iter()
        .zip(after_lines.iter())
        .filter(|(a, b)| a.trim() != b.trim())
        .map(|(a, b)| (a.trim(), b.trim()))
        .collect();
    if diffs.len() != 1 {
        return Ok(None);
    }
    let (pattern, replacement) = diffs[0];
    if pattern.len() < 3
        || replacement.len() < 1
        || pattern.len() > MAX_SNIPPET_LEN
        || replacement.len() > MAX_SNIPPET_LEN
    {
        return Ok(None);
    }

    let id = format!("rule-{}", short_hash(&[language, pattern, replacement]));
    let mut rules = load_mined_rules(guard, root);
    let saved = if let Some(existing) = rules.iter_mut().find(|r| r.id == id) {
        existing.verified_hits = existing.verified_hits.saturating_add(1);
        existing.confidence = (60u32 + existing.verified_hits.saturating_mul(10)).min(98) as u8;
        existing.clone()
    } else {
        let rule = MinedRepairRule {
            id,
            language: language.to_owned(),
            pattern: pattern.to_owned(),
            replacement: replacement.to_owned(),
            source_prompt: source_prompt.chars().take(160).collect(),
            verified_hits: 1,
            confidence: 70,
            created_at_ms: now_ms(),
        };
        rules.push(rule.clone());
        if rules.len() > MAX_MINED_RULES {
            rules.sort_by(|a, b| b.verified_hits.cmp(&a.verified_hits));
            rules.truncate(MAX_MINED_RULES);
        }
        rule
    };
    write_json_atomic(guard, root, MINED_RULES_PATH, &rules)?;
    Ok(Some(saved))
}

/// Scans workspace/core files for real, actionable hardening & correctness issues.
pub fn self_search_codebase_gaps(files: &[(String, String)]) -> Vec<SelfSearchFinding> {
    let mut findings = Vec::new();
    for (rel, content) in files {
        let lower = rel.to_ascii_lowercase();
        if !(lower.ends_with(".rs") || lower.ends_with(".ts") || lower.ends_with(".tsx")) {
            continue;
        }
        if lower.contains("target/") || lower.contains("node_modules/") || lower.contains(".git/") {
            continue;
        }
        let in_tests_only = lower.contains("/tests/") || lower.starts_with("tests/");
        let mut inside_cfg_test = false;
        let mut lock_unwraps = 0usize;
        let mut first_lock_line = 0usize;
        let mut first_lock_text = String::new();
        let mut regex_in_fn = 0usize;
        let mut first_regex_line = 0usize;

        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("#[cfg(test)]") {
                inside_cfg_test = true;
            }
            if inside_cfg_test || in_tests_only {
                continue;
            }
            if lower.ends_with(".rs") && trimmed.contains(".lock().unwrap()") {
                if lock_unwraps == 0 {
                    first_lock_line = idx + 1;
                    first_lock_text = trimmed.to_owned();
                }
                lock_unwraps += 1;
            }
            if lower.ends_with(".rs")
                && trimmed.contains("Regex::new(")
                && !content.contains("OnceLock")
            {
                if regex_in_fn == 0 {
                    first_regex_line = idx + 1;
                }
                regex_in_fn += 1;
            }
            if trimmed.contains("todo!()") || trimmed.contains("unimplemented!()") {
                findings.push(SelfSearchFinding {
                    id: format!("stub-{}", short_hash(&[rel, &(idx + 1).to_string()])),
                    category: "stub".to_owned(),
                    title: format!("Unfinished stub in {rel}:{}", idx + 1),
                    target_path: rel.clone(),
                    line: idx + 1,
                    rationale: "Placeholder macro can panic at runtime.".to_owned(),
                    old_snippet: None,
                    new_snippet: None,
                    score: 88,
                });
            }
        }

        if lock_unwraps > 0 {
            let replacement =
                first_lock_text.replace(".lock().unwrap()", ".lock().unwrap_or_else(|e| e.into_inner())");
            findings.push(SelfSearchFinding {
                id: format!("mutex-{}", short_hash(&[rel, &first_lock_line.to_string()])),
                category: "reliability".to_owned(),
                title: format!("Poison-unsafe mutex lock in {rel} ({lock_unwraps}x)"),
                target_path: rel.clone(),
                line: first_lock_line,
                rationale: "Direct `.lock().unwrap()` crashes IPC commands if a mutex is poisoned."
                    .to_owned(),
                old_snippet: Some(first_lock_text),
                new_snippet: Some(replacement),
                score: 86,
            });
        }

        if regex_in_fn > 0 {
            findings.push(SelfSearchFinding {
                id: format!("regex-{}", short_hash(&[rel, &first_regex_line.to_string()])),
                category: "performance".to_owned(),
                title: format!("Uncached Regex::new() in {rel} ({regex_in_fn}x)"),
                target_path: rel.clone(),
                line: first_regex_line,
                rationale: "Compiling regexes repeatedly increases CPU and memory churn; cache with OnceLock."
                    .to_owned(),
                old_snippet: None,
                new_snippet: None,
                score: 76,
            });
        }

        let line_count = content.lines().count();
        if line_count > 1200 {
            findings.push(SelfSearchFinding {
                id: format!("godfile-{}", short_hash(&[rel])),
                category: "architecture".to_owned(),
                title: format!("Oversized module {rel} ({line_count} lines)"),
                target_path: rel.clone(),
                line: 1,
                rationale: "Splitting large modules into focused submodules improves safety, reviewability, and AI edit accuracy.".to_owned(),
                old_snippet: None,
                new_snippet: None,
                score: 68,
            });
        }
    }
    findings.sort_by(|a, b| b.score.cmp(&a.score));
    findings.truncate(24);
    findings
}

/// Returns the combined cross-platform status of automatic self-learning, memory, and dataset health.
pub fn get_auto_learning_status(guard: &PathGuard, root: &Path) -> AutoLearningStatus {
    let store = SelfImprovementsStore::load_or_default(guard, root);
    let session = load_session_context(guard, root);
    let mut rules = load_mined_rules(guard, root);
    rules.sort_by(|a, b| b.verified_hits.cmp(&a.verified_hits));
    let latest_thinking_id = crate::thinking_engine::load_latest_thinking(guard, root).map(|t| t.id);
    AutoLearningStatus {
        weights_frozen: store.weights_frozen,
        self_improvement_enabled: store.self_improvement_enabled,
        training_internet_enabled: load_training_internet_enabled(guard, root),
        mined_rules_count: rules.len(),
        session_turn_count: session.turn_count,
        active_file: session.active_file,
        last_error_code: session.last_error_code,
        dataset: dataset_stats(root),
        recent_rules: rules.into_iter().take(12).collect(),
        latest_thinking_id,
    }
}

/// Full self-search upgrade cycle:
/// 1. Scans internal codebase for real hardening/reliability/performance gaps.
/// 2. Optionally runs gated external GitHub keyword research (only if internet toggle is ON).
/// 3. Stages deduplicated, diff-backed proposals into `SelfImprovementsStore` (never auto-edits files).
pub fn run_self_search_upgrade(
    guard: &PathGuard,
    root: &Path,
    files: &[(String, String)],
    extra_keywords: &[String],
    fetcher: &dyn WebFetcher,
) -> Result<SelfSearchUpgradeReport, String> {
    let findings = self_search_codebase_gaps(files);
    let external_learn = auto_learn_detailed(guard, root, extra_keywords, fetcher)?;

    let mut store = SelfImprovementsStore::load_or_default(guard, root);
    let mut staged = 0usize;
    let now = now_ms();
    if store.self_improvement_enabled {
        for f in &findings {
            let exists = store.proposals.iter().any(|p| p.id == f.id);
            if exists {
                continue;
            }
            let (suggested_patch, draft_diff) = match (&f.old_snippet, &f.new_snippet) {
                (Some(old_s), Some(new_s)) => (
                    format!("replace_once:\n<<<\n{old_s}\n===\n{new_s}\n>>>"),
                    Some(format!("--- a/{}\n+++ b/{}\n@@ -{},1 +{},1 @@\n-{old_s}\n+{new_s}", f.target_path, f.target_path, f.line, f.line)),
                ),
                _ => (f.rationale.clone(), None),
            };
            store.proposals.push(ProposedImprovement {
                id: f.id.clone(),
                kind: format!("self_search_{}", f.category),
                title: f.title.clone(),
                target_path: f.target_path.clone(),
                line: Some(f.line),
                rationale: f.rationale.clone(),
                suggested_patch,
                draft_diff,
                memory_classification: Some(MemoryMatchClassification::UnseenGap),
                score: f.score,
                status: ProposalStatus::Pending,
                source: "self_search_engine".to_owned(),
                created_at_ms: now,
            });
            staged += 1;
        }
        if staged > 0 {
            store.last_run_summary = Some(format!(
                "Self-search staged {staged} proposal(s) · External learned: {}",
                external_learn.learned.len()
            ));
            store.save(guard, root)?;
        }
    }

    let status = get_auto_learning_status(guard, root);
    Ok(SelfSearchUpgradeReport {
        internal_findings: findings,
        staged_proposals: staged,
        external_learn,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_workflow_trainer::FetchOutcome;

    struct OfflineFetcher;
    impl WebFetcher for OfflineFetcher {
        fn fetch(&self, _url: &str, _max_bytes: usize, _timeout_secs: u64) -> FetchOutcome {
            FetchOutcome::Offline("offline".into())
        }
    }

    #[test]
    fn mines_secret_free_single_line_verified_rules() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let guard = PathGuard::new(root.clone(), None);
        let r = mine_repair_rule_from_verified_diff(
            &guard,
            &root,
            "rust",
            "let x = m.lock().unwrap();",
            "let x = m.lock().unwrap_or_else(|e| e.into_inner());",
            "fix mutex unwrap",
        )
        .unwrap()
        .unwrap();
        assert_eq!(r.verified_hits, 1);
        let r2 = mine_repair_rule_from_verified_diff(
            &guard,
            &root,
            "rust",
            "let x = m.lock().unwrap();",
            "let x = m.lock().unwrap_or_else(|e| e.into_inner());",
            "fix mutex unwrap",
        )
        .unwrap()
        .unwrap();
        assert_eq!(r2.verified_hits, 2);
        assert!(r2.confidence > r.confidence);

        let blocked = mine_repair_rule_from_verified_diff(
            &guard,
            &root,
            "rust",
            "let k = \"old\";",
            "let k = \"sk-1234567890abcdefghijklmnop\";",
            "bad secret",
        )
        .unwrap();
        assert!(blocked.is_none());
    }

    #[test]
    fn self_search_finds_mutex_and_stages_diff_backed_proposal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let guard = PathGuard::new(root.clone(), None);
        crate::self_improvement::set_self_improvement_enabled(&guard, &root, true).unwrap();
        let files = vec![(
            "src/app.rs".to_owned(),
            "fn demo() { let _g = state.lock().unwrap(); }\n".to_owned(),
        )];
        let report = run_self_search_upgrade(&guard, &root, &files, &[], &OfflineFetcher).unwrap();
        assert_eq!(report.internal_findings.len(), 1);
        assert_eq!(report.staged_proposals, 1);
        let store = SelfImprovementsStore::load_or_default(&guard, &root);
        assert!(store.proposals[0].suggested_patch.starts_with("replace_once:"));
        assert!(store.proposals[0].draft_diff.as_deref().unwrap().contains("unwrap_or_else"));
    }
}
