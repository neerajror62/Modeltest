//! Structured 5-stage Thinking & Self-Critique pipeline attached to the core model:
//! 1. Understand (locale, intent, multi-turn context, negation/safety detection)
//! 2. Gather Evidence (workspace files, memory matches, mined rules, dataset health)
//! 3. Plan & Hypothesize (concrete steps, target files, risk level, rollback plan)
//! 4. Self-Critique (check rejected intents, safety traps, ambiguity, confidence)
//! 5. Learn & Reflect (actionable lesson candidate for bounded memory)

use crate::auto_learning_engine::{load_mined_rules, load_session_context};
use crate::hindi_locale::{detect_locale, ReplyLocale};
use crate::intent_router::{IntentReject, UserIntent};
use crate::path_guard::PathGuard;
use crate::redactor::redact_text;
use crate::self_improvement::LearnedPatternsStore;
use crate::verified_log::dataset_stats;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

pub const LATEST_THINKING_PATH: &str = "local_paths/rom_cache/latest_thinking.json";
const MAX_HIGHLIGHTS: usize = 6;
const MAX_TEXT: usize = 280;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningStage {
    pub stage: u8,
    pub key: String,
    pub title: String,
    pub summary: String,
    pub highlights: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThinkingReport {
    pub id: String,
    pub prompt_summary: String,
    pub locale: String,
    pub resolved_prompt: String,
    pub intent_kind: String,
    pub confidence: u8,
    pub risk_level: RiskLevel,
    pub negated_or_guarded: bool,
    pub blocked_reason: Option<String>,
    pub critique_notes: Vec<String>,
    pub refined_plan: Vec<String>,
    pub reflection_lesson: Option<String>,
    pub stages: Vec<ReasoningStage>,
    pub created_at_ms: u64,
}

pub struct ThinkingInput<'a> {
    pub raw_prompt: &'a str,
    pub resolved_prompt: &'a str,
    pub active_file: Option<&'a str>,
    pub workspace_files: &'a [String],
    pub intent: Result<&'a UserIntent, &'a IntentReject>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn trim_safe(raw: &str, max_chars: usize) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

fn intent_label(intent: Result<&UserIntent, &IntentReject>) -> String {
    match intent {
        Ok(i) => format!("{i:?}")
            .split(['(', ' ', '{', ')'])
            .next()
            .unwrap_or("Unknown")
            .to_owned(),
        Err(e) => match e {
            IntentReject::EmptyPrompt => "EmptyPrompt",
            IntentReject::PathBlocked(_) => "PathBlocked",
            IntentReject::MissingTarget(_) => "MissingTarget",
        }
        .to_owned(),
    }
}

fn detect_negation(prompt_lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        " mat ",
        " don't ",
        " do not ",
        " never ",
        " nahi ",
        " nhi ",
        " without modifying",
        " without touching",
        " sirf dikhao",
        " only explain",
    ];
    let padded = format!(" {prompt_lower} ");
    MARKERS.iter().any(|m| padded.contains(m))
}

fn is_destructive(prompt_lower: &str) -> bool {
    const WORDS: &[&str] = &["delete", "remove", "drop", "wipe", "rm -rf", "format", "reset"];
    WORDS.iter().any(|w| prompt_lower.contains(w))
}

/// Runs the full 5-stage thinking & self-critique pass for a prompt before execution.
pub fn run_thinking_pass(
    guard: &PathGuard,
    root: &Path,
    input: &ThinkingInput<'_>,
) -> ThinkingReport {
    let prompt_clean = redact_text(input.raw_prompt, guard.restricted_paths(), root).redacted;
    let prompt_summary = trim_safe(&prompt_clean, 160);
    let resolved_clean = redact_text(input.resolved_prompt, guard.restricted_paths(), root).redacted;
    let lower = resolved_clean.to_ascii_lowercase();
    let locale = match detect_locale(input.raw_prompt) {
        ReplyLocale::HindiDevanagari => "hi",
        ReplyLocale::Hinglish => "hinglish",
        ReplyLocale::English => "en",
    }
    .to_owned();
    let intent_kind = intent_label(input.intent);

    // Stage 1: Understand
    let session = load_session_context(guard, root);
    let negated = detect_negation(&lower);
    let destructive = is_destructive(&lower);
    let mut s1_highlights = vec![format!("locale={locale}"), format!("intent={intent_kind}")];
    if let Some(f) = input.active_file {
        s1_highlights.push(format!("active_file={f}"));
    }
    if resolved_clean != prompt_clean {
        s1_highlights.push(format!(
            "resolved_followup={}",
            trim_safe(&resolved_clean, 80)
        ));
    }
    if let Some(ref last_err) = session.last_error_code {
        s1_highlights.push(format!("recent_error={last_err}"));
    }
    if negated {
        s1_highlights.push("negation_or_read_only_guard=true".to_owned());
    }

    // Stage 2: Gather Evidence
    let learned = LearnedPatternsStore::load_or_default(guard, root);
    let mined = load_mined_rules(guard, root);
    let stats = dataset_stats(root);
    let mut s2_highlights = vec![
        format!("workspace_files={}", input.workspace_files.len()),
        format!("active_typo_rules={}", learned.typo_corrections.iter().filter(|t| !t.quarantined).count()),
        format!("rejected_intent_guards={}", learned.rejected_intents.iter().filter(|r| !r.quarantined).count()),
        format!("mined_repair_rules={}", mined.len()),
        format!("verified_samples={}", stats.verified_total),
    ];
    if !session.last_edited_files.is_empty() {
        s2_highlights.push(format!(
            "last_edited={}",
            session.last_edited_files.iter().take(2).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    s2_highlights.truncate(MAX_HIGHLIGHTS);

    // Stage 3: Plan & Hypothesize
    let (risk_level, mut refined_plan) = match input.intent {
        Ok(UserIntent::EditBatch { .. }) => (
            RiskLevel::High,
            vec![
                "Validate all targets with PathGuard and capture backup snapshots.".to_owned(),
                "Generate diff-only preview and require explicit approval before write.".to_owned(),
                "Run language-grouped verify pipeline and log verified outcome.".to_owned(),
            ],
        ),
        Ok(UserIntent::EditSingleFile { path, .. }) => (
            RiskLevel::Medium,
            vec![
                format!("Read and inspect {path} + related symbols before proposing edits."),
                "Check mined AST repair rules for known verified fixes.".to_owned(),
                "Stage backup-first diff for user review and verify.".to_owned(),
            ],
        ),
        Ok(UserIntent::CreateFile { path, .. }) => (
            RiskLevel::Medium,
            vec![
                format!("Verify {path} stays inside managed workspace boundary."),
                "Generate minimal clean file matching repo conventions.".to_owned(),
            ],
        ),
        Ok(UserIntent::ImproveProject | UserIntent::IdeaBrainstorm) => (
            RiskLevel::Low,
            vec![
                "Run internal self-search over codebase health, security, and eval gaps.".to_owned(),
                "Rank proposals by evidence, safety, and cross-platform impact.".to_owned(),
            ],
        ),
        Ok(UserIntent::CompileDiagnostics | UserIntent::CheckSummary) => (
            RiskLevel::Low,
            vec![
                "Run allowlisted checks in isolated staging copy.".to_owned(),
                "Summarize deduplicated error spans with exact locations.".to_owned(),
            ],
        ),
        _ => (
            RiskLevel::Low,
            vec![
                "Gather grounded workspace evidence with PathGuard read-only checks.".to_owned(),
                "Reply concisely in user's preferred locale with actionable steps.".to_owned(),
            ],
        ),
    };

    // Stage 4: Self-Critique
    let mut confidence: i32 = match input.intent {
        Ok(_) => 82,
        Err(_) => 35,
    };
    let mut critique_notes = Vec::new();
    let mut blocked_reason: Option<String> = None;

    if let Err(reject) = input.intent {
        critique_notes.push(format!("Intent parser rejected request: {}", reject.user_message()));
        blocked_reason = Some(reject.user_message());
    }
    if negated && matches!(risk_level, RiskLevel::Medium | RiskLevel::High) {
        confidence -= 25;
        critique_notes.push(
            "Negation or read-only wording detected alongside a write intent; downgrade to preview/explanation first."
                .to_owned(),
        );
        refined_plan.insert(
            0,
            "Hold writes: confirm intent or provide read-only analysis because prompt contains negation."
                .to_owned(),
        );
    }
    if destructive {
        confidence -= 15;
        critique_notes.push(
            "Destructive action keyword detected; require explicit confirmation and backup snapshot."
                .to_owned(),
        );
    }
    for guard_rec in learned.rejected_intents.iter().filter(|r| !r.quarantined) {
        let pat = guard_rec.prompt_pattern.to_ascii_lowercase();
        if !pat.is_empty()
            && lower.contains(&pat)
            && guard_rec.wrong_intent.eq_ignore_ascii_case(&intent_kind)
        {
            confidence -= 20;
            critique_notes.push(format!(
                "Past correction warns '{}' should map to '{}' instead of '{}'.",
                guard_rec.prompt_pattern, guard_rec.preferred_intent, guard_rec.wrong_intent
            ));
        }
    }
    if critique_notes.is_empty() {
        critique_notes.push("No safety, negation, or past-rejection conflicts detected.".to_owned());
        confidence += 8;
    }
    let confidence = confidence.clamp(5, 99) as u8;

    // Stage 5: Learn & Reflect
    let reflection_lesson = if let Some(note) = critique_notes.first().filter(|n| {
        n.contains("Past correction") || n.contains("Negation") || n.contains("rejected")
    }) {
        Some(trim_safe(note, MAX_TEXT))
    } else if !mined.is_empty() && matches!(risk_level, RiskLevel::Medium | RiskLevel::High) {
        Some(format!(
            "{} verified AST repair rule(s) available to accelerate repair loop.",
            mined.len()
        ))
    } else {
        None
    };

    let stages = vec![
        ReasoningStage {
            stage: 1,
            key: "understand".to_owned(),
            title: "Understand".to_owned(),
            summary: trim_safe(
                &format!("Detected {locale} request routed to {intent_kind}."),
                MAX_TEXT,
            ),
            highlights: s1_highlights,
        },
        ReasoningStage {
            stage: 2,
            key: "gather_evidence".to_owned(),
            title: "Gather Evidence".to_owned(),
            summary: format!(
                "Consulted {} files, {} learned rules, {} mined repairs, and {} verified samples.",
                input.workspace_files.len(),
                learned.typo_corrections.len() + learned.rejected_intents.len(),
                mined.len(),
                stats.verified_total
            ),
            highlights: s2_highlights,
        },
        ReasoningStage {
            stage: 3,
            key: "plan".to_owned(),
            title: "Plan & Hypothesize".to_owned(),
            summary: format!(
                "Prepared {}-step {risk_level:?}-risk plan before acting.",
                refined_plan.len()
            ),
            highlights: refined_plan.iter().take(MAX_HIGHLIGHTS).cloned().collect(),
        },
        ReasoningStage {
            stage: 4,
            key: "self_critique".to_owned(),
            title: "Self-Critique & Verify".to_owned(),
            summary: format!(
                "Confidence {confidence}/100 ({} critique note(s)).",
                critique_notes.len()
            ),
            highlights: critique_notes.iter().take(MAX_HIGHLIGHTS).cloned().collect(),
        },
        ReasoningStage {
            stage: 5,
            key: "learn_reflect".to_owned(),
            title: "Learn & Reflect".to_owned(),
            summary: reflection_lesson
                .clone()
                .unwrap_or_else(|| "Outcome will update session memory and learning loop.".to_owned()),
            highlights: reflection_lesson.iter().cloned().collect(),
        },
    ];

    let created_at_ms = now_ms();
    let report = ThinkingReport {
        id: format!("think-{created_at_ms}"),
        prompt_summary,
        locale,
        resolved_prompt: trim_safe(&resolved_clean, 180),
        intent_kind,
        confidence,
        risk_level,
        negated_or_guarded: negated,
        blocked_reason,
        critique_notes,
        refined_plan,
        reflection_lesson,
        stages,
        created_at_ms,
    };

    let _ = save_latest_thinking(guard, root, &report);
    report
}

pub fn save_latest_thinking(
    guard: &PathGuard,
    root: &Path,
    report: &ThinkingReport,
) -> Result<(), String> {
    let target = guard.validate(&root.join(LATEST_THINKING_PATH))?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(report).map_err(|e| e.to_string())?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    let _ = file.sync_all();
    drop(file);
    fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_latest_thinking(guard: &PathGuard, root: &Path) -> Option<ThinkingReport> {
    let target = guard.validate(&root.join(LATEST_THINKING_PATH)).ok()?;
    let raw = fs::read_to_string(target).ok()?;
    serde_json::from_str(&raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_pass_produces_five_stages_and_catches_negation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let guard = PathGuard::new(root.clone(), None);
        let intent = UserIntent::EditSingleFile {
            path: "src/main.rs".into(),
            instruction: "main.rs mat delete karo".into(),
        };
        let files = vec!["src/main.rs".to_owned()];
        let report = run_thinking_pass(
            &guard,
            &root,
            &ThinkingInput {
                raw_prompt: "main.rs mat delete karo",
                resolved_prompt: "main.rs mat delete karo",
                active_file: Some("src/main.rs"),
                workspace_files: &files,
                intent: Ok(&intent),
            },
        );
        assert_eq!(report.stages.len(), 5);
        assert_eq!(report.locale, "hinglish");
        assert!(report.negated_or_guarded);
        assert!(report.critique_notes.iter().any(|n| n.contains("Negation")));
        assert!(load_latest_thinking(&guard, &root).is_some());
    }
}
