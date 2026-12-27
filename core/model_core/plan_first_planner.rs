//! Phase 28 — Deterministic plan-first execution planner.
//! Produces a structured `ExecutionPlan` before any edit, create, batch, or verify runs,
//! supporting both plan-only previews and plan-then-execute workflows.

use crate::folder_workflow_scanner::FolderWorkflowSummary;
use crate::hindi_locale::{detect_locale, normalize_for_intent_routing, ReplyLocale};
use crate::intent_router::{IntentReject, UserIntent};
use crate::language_detector::detect_language_spec;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionPlan {
    pub goal: String,
    pub intent_kind: String,
    pub detected_languages: Vec<String>,
    pub target_files: Vec<String>,
    pub steps: Vec<String>,
    pub requires_backup: bool,
    pub plan_only: bool,
    pub blocked_reason: Option<String>,
}

/// Detects whether the user asked only to inspect/preview a plan before acting.
pub fn is_plan_only_request(prompt: &str) -> bool {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("/plan") {
        return true;
    }
    let normalized = normalize_for_intent_routing(trimmed).to_ascii_lowercase();
    [
        "plan first",
        "show plan",
        "preview plan",
        "dry run",
        "execution plan",
        "make a plan",
        "create a plan",
        "plan how to",
        "pehle plan",
        "plan dikhao",
        "plan batao",
        "yojana banao",
        "yojana dikhao",
        "पहले प्लान",
        "प्लान दिखाओ",
        "योजना बनाओ",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase) || normalized.contains(phrase))
}

/// Removes leading `/plan` or `"plan first:"` prefixes so inner actionable intents can be parsed.
pub fn strip_plan_prefix(prompt: &str) -> &str {
    let trimmed = prompt.trim();
    if let Some(rest) = trimmed.strip_prefix("/plan") {
        return rest.trim();
    }
    let lower = trimmed.to_ascii_lowercase();
    for prefix in [
        "plan first:",
        "plan first",
        "show plan for",
        "show plan:",
        "preview plan for",
        "dry run:",
        "pehle plan:",
        "pehle plan",
        "plan dikhao:",
        "plan batao:",
    ] {
        if lower.starts_with(prefix) && trimmed.len() >= prefix.len() {
            let rest = trimmed[prefix.len()..].trim();
            if !rest.is_empty() {
                return rest;
            }
        }
    }
    trimmed
}

fn push_unique_lang(langs: &mut Vec<String>, lang: &str) {
    if !lang.trim().is_empty() && !langs.iter().any(|existing| existing == lang) {
        langs.push(lang.to_owned());
    }
}

/// Builds a deterministic execution plan before any workspace mutation or verification step runs.
pub fn build_execution_plan(
    prompt: &str,
    intent: Result<&UserIntent, &IntentReject>,
    active_file: Option<&str>,
    workflow: Option<&FolderWorkflowSummary>,
) -> ExecutionPlan {
    let plan_only = is_plan_only_request(prompt);
    let goal = strip_plan_prefix(prompt).to_owned();
    let mut detected_languages = Vec::new();
    let mut target_files = Vec::new();

    if let Some(file) = active_file.map(str::trim).filter(|s| !s.is_empty()) {
        let spec = detect_language_spec(file);
        push_unique_lang(&mut detected_languages, spec.language);
    }

    match intent {
        Err(reject) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(3) {
                    push_unique_lang(&mut detected_languages, lang);
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "blocked".to_owned(),
                detected_languages,
                target_files,
                steps: vec!["Validate target path against workspace policy.".to_owned()],
                requires_backup: false,
                plan_only,
                blocked_reason: Some(reject.user_message()),
            }
        }
        Ok(UserIntent::CreateFile { path, goal: _ }) => {
            target_files.push(path.clone());
            let spec = detect_language_spec(path);
            push_unique_lang(&mut detected_languages, spec.language);
            ExecutionPlan {
                goal,
                intent_kind: "create_file".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    format!("Verify `{path}` is inside the active workspace and not restricted."),
                    format!(
                        "Generate starter {} content following {} rules.",
                        spec.language,
                        spec.partition.as_str()
                    ),
                    "Validate syntax brackets and write via BackupGate for diff review.".to_owned(),
                ],
                requires_backup: true,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::CreateFromLearnedRepo { query }) => ExecutionPlan {
            goal,
            intent_kind: "create_from_learned_repo".to_owned(),
            detected_languages,
            target_files,
            steps: vec![
                format!("Match `{query}` against locally indexed workflow snapshots."),
                "Validate up to 6 scaffold target paths under PathGuard and restricted_paths.".to_owned(),
                "Write starter files via BackupGate and stage diffs for review.".to_owned(),
            ],
            requires_backup: true,
            plan_only,
            blocked_reason: None,
        },
        Ok(UserIntent::MirrorLearnedRepo { query }) => ExecutionPlan {
            goal,
            intent_kind: "mirror_learned_repo".to_owned(),
            detected_languages,
            target_files,
            steps: vec![
                format!("Match `{query}` against locally indexed repository snapshots and file tree."),
                "Validate every real relative path under PathGuard and backup existing files before overwriting.".to_owned(),
                "Write all cached source files, open primary entrypoint, and report any missing paths.".to_owned(),
            ],
            requires_backup: true,
            plan_only,
            blocked_reason: None,
        },
        Ok(UserIntent::EditSingleFile { path, .. }) => {
            target_files.push(path.clone());
            let spec = detect_language_spec(path);
            push_unique_lang(&mut detected_languages, spec.language);
            ExecutionPlan {
                goal,
                intent_kind: "edit_single_file".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    format!("Check `{path}` for unsaved editor changes and read current content."),
                    format!("Apply scoped {} edit respecting syntax rules.", spec.language),
                    "Save rollback backup through BackupGate and stage diff.".to_owned(),
                ],
                requires_backup: true,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::EditBatch { .. }) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "edit_batch".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    "Select editable workspace files and check for unsaved conflicts.".to_owned(),
                    "Validate each proposed edit against syntax rules and memory budget.".to_owned(),
                    "Stage multi-file batch for user approval before applying.".to_owned(),
                ],
                requires_backup: true,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::ReadFile(path)) => {
            target_files.push(path.clone());
            let spec = detect_language_spec(path);
            push_unique_lang(&mut detected_languages, spec.language);
            ExecutionPlan {
                goal,
                intent_kind: "read_file".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    format!("Verify `{path}` read access through PathGuard."),
                    "Read bounded redacted excerpt and summarize file role.".to_owned(),
                ],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::SearchCode(query)) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "search_code".to_owned(),
                detected_languages,
                target_files,
                steps: vec![format!(
                    "Scan allowed workspace files for `{query}` and return redacted line matches."
                )],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::CheckSummary) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
                for entry in wf.entrypoints.iter().take(4) {
                    target_files.push(entry.clone());
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "check_summary".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    "Collect allowed workspace files, languages, and active file context.".to_owned(),
                    "Run concise health summary checks and report next steps.".to_owned(),
                ],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::CompileDiagnostics) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
                for entry in wf.entrypoints.iter().take(4) {
                    target_files.push(entry.clone());
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "compile_diagnostics".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    "Scan allowed workspace files for syntax/delimiter imbalances and manifest issues.".to_owned(),
                    "Group unresolved imports, missing modules, and TODO markers by file and line.".to_owned(),
                ],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::LearnWorkflow) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
                for manifest in wf.manifests.iter().take(4) {
                    target_files.push(manifest.clone());
                }
                for entry in wf.entrypoints.iter().take(4) {
                    if !target_files.contains(entry) {
                        target_files.push(entry.clone());
                    }
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "learn_workflow".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    "Inspect project manifests, key directories, and entrypoints under workspace rules.".to_owned(),
                    "Summarize detected stack, structure, and build/test flow in plain language.".to_owned(),
                ],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::ImproveProject | UserIntent::IdeaBrainstorm) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
                for manifest in wf.manifests.iter().take(4) {
                    target_files.push(manifest.clone());
                }
            }
            let kind = if matches!(intent, Ok(UserIntent::IdeaBrainstorm)) {
                "idea_brainstorm"
            } else {
                "improve_project"
            };
            ExecutionPlan {
                goal,
                intent_kind: kind.to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    "Build bounded RepoGraph and lightweight SymbolIndex under PathGuard.".to_owned(),
                    "Emit evidence-based code improvements and domain-aware ideas in two separated sections.".to_owned(),
                ],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::DeepExplain) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
                for manifest in wf.manifests.iter().take(4) {
                    target_files.push(manifest.clone());
                }
                for entry in wf.entrypoints.iter().take(4) {
                    if !target_files.contains(entry) {
                        target_files.push(entry.clone());
                    }
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "deep_explain".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    "Scan crates/packages, subsystems, entrypoints, and cross-module edges via RepoGraph.".to_owned(),
                    "Attach SymbolIndex declaration and health summary cleanly.".to_owned(),
                ],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
        Ok(UserIntent::SelfAudit) => ExecutionPlan {
            goal,
            intent_kind: "self_audit".to_owned(),
            detected_languages,
            target_files,
            steps: vec![
                "Inspect bounded local ROM learned-patterns store (with frozen quantized base weights).".to_owned(),
                "Summarize typo memory, compile/review feedback counts, and quarantine gate status in plain language.".to_owned(),
            ],
            requires_backup: false,
            plan_only,
            blocked_reason: None,
        },
        Ok(UserIntent::Correction { expected_intent, .. }) => ExecutionPlan {
            goal,
            intent_kind: "correction".to_owned(),
            detected_languages,
            target_files,
            steps: vec![
                "Stop the previous unwanted action without editing files.".to_owned(),
                format!("Switch to {expected_intent} and record the lesson only if Self-Improve is ON."),
            ],
            requires_backup: false,
            plan_only,
            blocked_reason: None,
        },
        Ok(UserIntent::ResearchTopic { query, prefer_github }) => ExecutionPlan {
            goal,
            intent_kind: "research_topic".to_owned(),
            detected_languages,
            target_files,
            steps: vec![
                format!(
                    "Route \"{query}\" to Research & Train ({}).",
                    if *prefer_github { "GitHub first" } else { "topic research" }
                ),
                "Respect the Internet for Training toggle before making any network request.".to_owned(),
            ],
            requires_backup: false,
            plan_only,
            blocked_reason: None,
        },
        Ok(UserIntent::AnswerOnly | UserIntent::TechAdvice) => {
            if let Some(wf) = workflow {
                for lang in wf.language_counts.keys().take(4) {
                    push_unique_lang(&mut detected_languages, lang);
                }
            }
            ExecutionPlan {
                goal,
                intent_kind: "answer_only".to_owned(),
                detected_languages,
                target_files,
                steps: vec![
                    "Inspect active file role and folder workflow summary as needed.".to_owned(),
                    "Respond concisely in the user's language.".to_owned(),
                ],
                requires_backup: false,
                plan_only,
                blocked_reason: None,
            }
        }
    }
}

/// Formats a user-facing plan preview localized to Hindi, Hinglish, or English.
pub fn format_plan_preview(plan: &ExecutionPlan, locale: ReplyLocale) -> String {
    if let Some(reason) = &plan.blocked_reason {
        return match locale {
            ReplyLocale::HindiDevanagari => format!("यह कार्रवाई सुरक्षित सीमा के कारण रोकी गई है: {reason}"),
            ReplyLocale::Hinglish => format!("Ye action security policy ke kaaran block hai: {reason}"),
            ReplyLocale::English => reason.clone(),
        };
    }

    let targets = if plan.target_files.is_empty() {
        "-".to_owned()
    } else {
        plan.target_files.join(", ")
    };
    let langs = if plan.detected_languages.is_empty() {
        "workspace".to_owned()
    } else {
        plan.detected_languages.join(", ")
    };
    let numbered_steps = plan
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}. {s}", i + 1))
        .collect::<Vec<_>>()
        .join("\n");

    match locale {
        ReplyLocale::HindiDevanagari => format!(
            "योजना ({}): लक्ष्य: {targets}\n{numbered_steps}\nबदलाव करने के लिए इसी निर्देश को बिना 'plan' के भेजें।",
            langs
        ),
        ReplyLocale::Hinglish => format!(
            "Plan ({}): Targets: {targets}\n{numbered_steps}\nApply karne ke liye bina 'plan' ke yahi command bhejen.",
            langs
        ),
        ReplyLocale::English => {
            let suffix = if plan.requires_backup {
                "Send the action without 'plan' to apply it with backup protection."
            } else {
                "Ready to run on request."
            };
            format!("Plan ({langs}) | Targets: {targets}\n{numbered_steps}\n{suffix}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intent_router::IntentReject;

    #[test]
    fn builds_plan_first_preview_and_actionable_plan() {
        let intent = UserIntent::CreateFile {
            path: "notes.txt".into(),
            goal: "create notes.txt".into(),
        };
        let preview = build_execution_plan("plan first: create notes.txt", Ok(&intent), None, None);
        assert!(preview.plan_only);
        assert!(preview.requires_backup);
        assert_eq!(preview.target_files, vec!["notes.txt"]);
        assert_eq!(preview.detected_languages, vec!["txt"]);
        let text = format_plan_preview(&preview, detect_locale("plan first: create notes.txt"));
        assert!(text.contains("notes.txt"));

        let blocked = build_execution_plan(
            "read ../../etc/passwd",
            Err(&IntentReject::PathBlocked("Blocked path.".into())),
            None,
            None,
        );
        assert!(blocked.blocked_reason.is_some());
        assert!(!blocked.requires_backup);
    }
}
