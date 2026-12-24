//! Phase 28 — Chat bridge with Hindi/Hinglish/English locale routing, folder workflow
//! overview, plan-first preview & execution, all-language awareness, and strict
//! UI telemetry sanitization.

use crate::action_executor::{execute_intent, ActionExecutionContext};
use crate::batch_planner_hook::PlanBudget;
use crate::edit_plan::DEFAULT_MAX_FILES;
use crate::engine_runner::{collect_workspace_file_summary, prepare_turn_context_with_file};
use crate::folder_workflow_scanner::{scan_workspace_workflow, FolderWorkflowSummary};
use crate::hindi_locale::{
    detect_locale, format_conversational_reply, localize_action_reply,
    normalize_for_intent_routing, ConversationalKind, ReplyLocale,
};
use crate::intent_router::{parse_user_intent, IntentContext, UserIntent};
use crate::lang_rulebook::{describe_file_role, language_for_file};
use crate::language_detector::{compact_rules_summary, detect_language_spec, FileRole};
use crate::path_guard::PathGuard;
use crate::plan_first_planner::{
    build_execution_plan, format_plan_preview, is_plan_only_request, strip_plan_prefix,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatEngineMode {
    Off,
    Running,
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatTurnRequest {
    pub prompt: String,
    pub active_workspace_id: String,
    pub active_file_path: Option<String>,
    pub engine_mode: ChatEngineMode,
    pub used_ram_mb: u32,
    pub max_ram_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnResponse {
    pub ok: bool,
    pub reply: String,
    pub affected_files: Vec<String>,
    pub has_diff: bool,
}

/// Strips internal workspace/language/RAM tags, plugin headers, and browser-mode notices
/// from assistant output so UI chat receives clean plain-language responses only.
pub fn sanitize_assistant_reply(raw: &str) -> String {
    let mut cleaned_lines = Vec::new();
    for raw_line in raw.replace("\r\n", "\n").lines() {
        let mut line = raw_line.trim_start();
        while line.starts_with('[') {
            if let Some(end) = line.find(']') {
                let tag = &line[1..end];
                let lower_tag = tag.to_ascii_lowercase();
                if lower_tag.contains("mb ram") || (lower_tag.contains("ram") && tag.contains('·'))
                {
                    line = line[end + 1..].trim_start();
                    continue;
                }
            }
            break;
        }
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("active plugins:")
            || lower.contains("local browser workbench mode")
            || lower.starts_with("received prompt:")
        {
            continue;
        }
        cleaned_lines.push(line.trim_end().to_owned());
    }

    let result = cleaned_lines.join("\n").trim().to_owned();
    if result.is_empty() {
        "Done.".to_owned()
    } else {
        result
    }
}

fn find_mentioned_file_role(
    lower: &str,
) -> Option<(&'static str, crate::lang_rulebook::FileWorkflowInfo)> {
    const PROBES: &[(&str, &str)] = &[
        ("cargo.toml", "Cargo.toml"),
        ("cargo.lock", "Cargo.lock"),
        ("package.json", "package.json"),
        ("tsconfig.json", "tsconfig.json"),
        ("cmakelists.txt", "CMakeLists.txt"),
        ("gradle.properties", "gradle.properties"),
        ("build.gradle", "build.gradle.kts"),
        (".rs", "module.rs"),
        (".kt", "Module.kt"),
        (".java", "Module.java"),
        (".tsx", "App.tsx"),
        (".ts", "module.ts"),
        (".jsx", "App.jsx"),
        (".js", "module.js"),
        (".py", "script.py"),
        (".go", "main.go"),
        (".sql", "query.sql"),
        (".cpp", "module.cpp"),
        (".hpp", "header.hpp"),
        (".c", "module.c"),
        (".json", "config.json"),
        (".toml", "config.toml"),
        (".yaml", "config.yaml"),
        (".yml", "config.yml"),
        (".xml", "layout.xml"),
        (".html", "index.html"),
        (".css", "styles.css"),
        (".md", "notes.md"),
        (".txt", "notes.txt"),
    ];
    for (needle, sample) in PROBES {
        if lower.contains(needle) {
            return Some((*sample, describe_file_role(sample)));
        }
    }
    None
}

fn is_folder_overview_query(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    [
        "folder overview",
        "explain folder",
        "explain project",
        "explain workspace",
        "project overview",
        "workspace overview",
        "what is in this folder",
        "what is in the folder",
        "what's in this folder",
        "what files are",
        "list files",
        "iss folder",
        "is folder",
        "folder mein",
        "folder me",
        "project mein",
        "फ़ोल्डर",
        "प्रोजेक्ट में",
    ]
    .iter()
    .any(|p| lower.contains(p) || prompt.contains(p))
}

fn summarize_workspace_files_brief(workspace_files: &[String]) -> String {
    if workspace_files.is_empty() {
        return "No project files found yet.".to_owned();
    }
    let mut lang_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut manifests = Vec::new();
    let mut entrypoints = Vec::new();
    for file in workspace_files {
        let spec = detect_language_spec(file);
        *lang_counts.entry(spec.language).or_insert(0) += 1;
        if spec.role == FileRole::Manifest && manifests.len() < 4 {
            manifests.push(file.as_str());
        } else if spec.role == FileRole::Entrypoint && entrypoints.len() < 4 {
            entrypoints.push(file.as_str());
        }
    }
    let langs = lang_counts
        .into_iter()
        .take(5)
        .map(|(l, c)| format!("{l}:{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Files: {} | Languages: {langs}{}{}",
        workspace_files.len(),
        if manifests.is_empty() {
            String::new()
        } else {
            format!(" | Manifests: {}", manifests.join(", "))
        },
        if entrypoints.is_empty() {
            String::new()
        } else {
            format!(" | Entrypoints: {}", entrypoints.join(", "))
        }
    )
}

fn is_greeting_prompt(trimmed: &str, lower: &str) -> bool {
    let english_or_hinglish = [
        "hi",
        "hello",
        "hey",
        "good morning",
        "good afternoon",
        "good evening",
        "greetings",
        "namaste",
        "namaskar",
    ]
    .iter()
    .any(|g| {
        lower == *g
            || lower.starts_with(&format!("{g} "))
            || lower.starts_with(&format!("{g},"))
            || lower.starts_with(&format!("{g}!"))
    });
    english_or_hinglish
        || trimmed.starts_with("नमस्ते")
        || trimmed.starts_with("नमस्कार")
}

fn is_thanks_prompt(trimmed: &str, lower: &str) -> bool {
    let ascii = ["thanks", "thank you", "thx", "ty", "shukriya", "dhanyavaad", "dhanyawad"]
        .iter()
        .any(|t| {
            lower == *t
                || lower.starts_with(&format!("{t} "))
                || lower.starts_with(&format!("{t}!"))
        });
    ascii || trimmed.contains("शुक्रिया") || trimmed.contains("धन्यवाद")
}

fn is_wellbeing_prompt(trimmed: &str, lower: &str) -> bool {
    lower.contains("how are you")
        || lower.contains("how's it going")
        || lower.contains("kaise ho")
        || lower.contains("kaise hain")
        || trimmed.contains("कैसे हो")
        || trimmed.contains("कैसे हैं")
}

fn is_help_prompt(trimmed: &str, lower: &str) -> bool {
    lower.contains("help")
        || lower.contains("what can you do")
        || lower.contains("how does this work")
        || lower.contains("madad")
        || lower.contains("kya kar sakte")
        || trimmed.contains("मदद")
        || trimmed.contains("क्या कर सकते")
}

fn is_explain_prompt(trimmed: &str, lower: &str) -> bool {
    [
        "explain",
        "summary",
        "summarize",
        "what is",
        "describe",
        "overview",
        "review",
        "workflow",
        "samjhao",
        "batao",
    ]
    .iter()
    .any(|k| lower.contains(k))
        || trimmed.contains("समझाओ")
        || trimmed.contains("बताओ")
}

fn build_scoped_conversational_reply_with_workflow(
    prompt: &str,
    active_file: Option<&str>,
    _language: &str,
    workspace_files: &[String],
    workflow: Option<&FolderWorkflowSummary>,
) -> String {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    let locale = detect_locale(trimmed);
    let active_role = active_file.map(describe_file_role);
    let role_label = active_role.as_ref().map(|r| r.role_label);

    let raw = if is_greeting_prompt(trimmed, &lower) {
        format_conversational_reply(locale, ConversationalKind::Greeting, active_file, role_label, None)
    } else if is_thanks_prompt(trimmed, &lower) {
        format_conversational_reply(locale, ConversationalKind::Thanks, active_file, role_label, None)
    } else if is_wellbeing_prompt(trimmed, &lower) {
        format_conversational_reply(locale, ConversationalKind::Wellbeing, active_file, role_label, None)
    } else if is_help_prompt(trimmed, &lower) {
        format_conversational_reply(locale, ConversationalKind::Help, active_file, role_label, None)
    } else if is_folder_overview_query(trimmed) {
        let brief = workflow
            .map(FolderWorkflowSummary::compact_brief)
            .unwrap_or_else(|| summarize_workspace_files_brief(workspace_files));
        format_conversational_reply(
            locale,
            ConversationalKind::FolderOverview,
            active_file,
            role_label,
            Some(&brief),
        )
    } else if let Some((sample, role)) = find_mentioned_file_role(&lower) {
        let rules = compact_rules_summary(sample);
        let detail = format!("{} {rules}", role.workflow_hint);
        format_conversational_reply(
            locale,
            ConversationalKind::ActiveFileSummary,
            Some(sample),
            Some(role.role_label),
            Some(&detail),
        )
    } else if let (Some(path), Some(role)) = (active_file, active_role) {
        if is_explain_prompt(trimmed, &lower) {
            let rules = compact_rules_summary(path);
            let detail = format!("{} {rules}", role.workflow_hint);
            format_conversational_reply(
                locale,
                ConversationalKind::ActiveFileSummary,
                Some(path),
                Some(role.role_label),
                Some(&detail),
            )
        } else {
            format_conversational_reply(
                locale,
                ConversationalKind::General,
                Some(path),
                Some(role.role_label),
                None,
            )
        }
    } else {
        format_conversational_reply(locale, ConversationalKind::General, None, None, None)
    };

    sanitize_assistant_reply(&raw)
}

/// Produces a concise, natural conversational reply in Hindi, Hinglish, or English
/// with file-role, coding-rules, and folder overview awareness.
pub fn scoped_conversational_reply(
    prompt: &str,
    active_file: Option<&str>,
    language: &str,
    workspace_files: &[String],
) -> String {
    build_scoped_conversational_reply_with_workflow(
        prompt,
        active_file,
        language,
        workspace_files,
        None,
    )
}

/// Validates engine state and memory bounds, normalizes Hindi/Hinglish intents,
/// runs plan-first checks, executes workspace actions, and records bounded memory cleanly.
pub fn handle_chat_turn(
    guard: &PathGuard,
    workspace_root: &Path,
    req: &ChatTurnRequest,
) -> ChatTurnResponse {
    let prompt = req.prompt.trim();
    if prompt.is_empty() {
        return ChatTurnResponse {
            ok: false,
            reply: "Enter a message before sending.".to_string(),
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    let locale = detect_locale(prompt);

    match req.engine_mode {
        ChatEngineMode::Off => {
            let msg = match locale {
                ReplyLocale::HindiDevanagari => "पहले इंजन चालू करें (On दबाएँ)।",
                ReplyLocale::Hinglish => "Pehle engine On karein.",
                ReplyLocale::English => "Turn on the engine first.",
            };
            return ChatTurnResponse {
                ok: false,
                reply: msg.to_string(),
                affected_files: Vec::new(),
                has_diff: false,
            };
        }
        ChatEngineMode::Paused => {
            let msg = match locale {
                ReplyLocale::HindiDevanagari => "संदेश भेजने के लिए इंजन को Resume करें।",
                ReplyLocale::Hinglish => "Message bhejne ke liye engine ko Resume karein.",
                ReplyLocale::English => "Resume the engine to send a message.",
            };
            return ChatTurnResponse {
                ok: false,
                reply: msg.to_string(),
                affected_files: Vec::new(),
                has_diff: false,
            };
        }
        ChatEngineMode::Running => {}
    }

    if req.max_ram_mb == 0 || req.used_ram_mb >= req.max_ram_mb {
        let msg = match locale {
            ReplyLocale::HindiDevanagari => "मेमोरी सीमा पूरी हो गई है। Max RAM बढ़ाएँ और फिर प्रयास करें।",
            ReplyLocale::Hinglish => "Memory limit poori ho gayi hai. Max RAM badha kar dobara try karein.",
            ReplyLocale::English => "Memory limit reached. Raise Max RAM or close unused workspace tasks and try again.",
        };
        return ChatTurnResponse {
            ok: false,
            reply: msg.to_string(),
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    let safe_ws = req.active_workspace_id.trim();
    if safe_ws.is_empty() {
        return ChatTurnResponse {
            ok: false,
            reply: "Select an active workspace before sending a prompt.".to_string(),
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    let workspace_files = collect_workspace_file_summary(guard, workspace_root, safe_ws);
    let workflow = scan_workspace_workflow(guard, workspace_root, safe_ws).ok();

    let stripped = strip_plan_prefix(prompt);
    let normalized = normalize_for_intent_routing(stripped);
    let intent_ctx = IntentContext {
        guard,
        workspace_root: Some(workspace_root),
        workspace_id: safe_ws,
        active_file: req.active_file_path.as_deref(),
        workspace_files: &workspace_files,
    };

    let intent_res = parse_user_intent(&normalized, &intent_ctx);
    let plan = build_execution_plan(
        prompt,
        intent_res.as_ref(),
        req.active_file_path.as_deref(),
        workflow.as_ref(),
    );

    if plan.blocked_reason.is_some() {
        return ChatTurnResponse {
            ok: false,
            reply: sanitize_assistant_reply(&format_plan_preview(&plan, locale)),
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    if is_plan_only_request(prompt) || plan.plan_only {
        return ChatTurnResponse {
            ok: true,
            reply: sanitize_assistant_reply(&format_plan_preview(&plan, locale)),
            affected_files: plan.target_files,
            has_diff: false,
        };
    }

    let Ok(intent) = intent_res else {
        return ChatTurnResponse {
            ok: false,
            reply: "Could not understand this workspace request.".to_owned(),
            affected_files: Vec::new(),
            has_diff: false,
        };
    };

    let language = req
        .active_file_path
        .as_deref()
        .and_then(|path| {
            language_for_file(path).or_else(|| Some(detect_language_spec(path).language))
        })
        .or_else(|| workflow.as_ref().and_then(FolderWorkflowSummary::primary_language))
        .unwrap_or("plain-text");

    if matches!(intent, UserIntent::AnswerOnly) {
        let reply = build_scoped_conversational_reply_with_workflow(
            prompt,
            req.active_file_path.as_deref(),
            language,
            &workspace_files,
            workflow.as_ref(),
        );
        let recorded = prepare_turn_context_with_file(
            guard,
            workspace_root,
            safe_ws,
            language,
            req.active_file_path.as_deref(),
            prompt,
        )
        .and_then(|(mut memory, _)| {
            memory.remember_fact(guard, workspace_root, "language", language);
            memory.record_turn(guard, workspace_root, prompt, &reply);
            memory.save(guard, workspace_root, safe_ws)
        });
        if recorded.is_err() {
            return ChatTurnResponse {
                ok: false,
                reply: "Could not save this chat turn.".to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            };
        }
        return ChatTurnResponse {
            ok: true,
            reply,
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    let exec_ctx = ActionExecutionContext {
        guard,
        root: workspace_root,
        workspace: safe_ws,
        active_lang: language,
        active_file: req.active_file_path.as_deref(),
        dirty_files: &[],
        budget: PlanBudget {
            max_ram_mb: req.max_ram_mb,
            used_ram_mb: req.used_ram_mb,
            max_files: DEFAULT_MAX_FILES,
        },
        proposed_content: None,
    };

    let action = match execute_intent(&intent, &exec_ctx, &normalized) {
        Ok(res) => res,
        Err(msg) => {
            return ChatTurnResponse {
                ok: false,
                reply: sanitize_assistant_reply(&msg),
                affected_files: Vec::new(),
                has_diff: false,
            };
        }
    };

    let target_first = action.affected_files.first().map(String::as_str);
    let localized = localize_action_reply(
        locale,
        &action.reply,
        &plan.intent_kind,
        target_first,
        if action.has_diff { Some(1) } else { None },
    );
    let reply = sanitize_assistant_reply(&localized);

    let recorded = prepare_turn_context_with_file(
        guard,
        workspace_root,
        safe_ws,
        language,
        req.active_file_path.as_deref(),
        prompt,
    )
    .and_then(|(mut memory, _)| {
        memory.remember_fact(guard, workspace_root, "language", language);
        memory.record_turn(guard, workspace_root, prompt, &reply);
        memory.save(guard, workspace_root, safe_ws)
    });

    if recorded.is_err() {
        return ChatTurnResponse {
            ok: false,
            reply: "Could not save this chat turn.".to_owned(),
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    ChatTurnResponse {
        ok: true,
        reply,
        affected_files: action.affected_files,
        has_diff: action.has_diff,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        handle_chat_turn, sanitize_assistant_reply, scoped_conversational_reply, ChatEngineMode,
        ChatTurnRequest,
    };
    use crate::path_guard::PathGuard;
    use std::fs;

    #[test]
    fn strips_telemetry_tags_plugins_and_browser_mode_lines() {
        let raw = "[default_ws · rust · 320/1024 MB RAM]\nActive plugins: Rust Diagnostic Normalizer\nProcessed request in local browser workbench mode: \"hi\".\nReady to review your changes.";
        assert_eq!(sanitize_assistant_reply(raw), "Ready to review your changes.");
    }

    #[test]
    fn greeting_returns_clean_scoped_reply() {
        let files = vec!["src/main.rs".to_owned()];
        let reply = scoped_conversational_reply(
            "Hello!",
            Some("local_paths/workspaces/default_ws/project_graph.json"),
            "json",
            &files,
        );
        assert!(reply.contains("project_graph.json"));
        assert!(!reply.contains("Received prompt"));
    }

    #[test]
    fn routes_read_intent_and_enforces_engine_power() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/demo/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/src/main.rs"),
            "fn main() {}\n",
        )
        .unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        let paused = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "read main.rs".into(),
                active_workspace_id: "demo".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Paused,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(!paused.ok);

        let running = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "read main.rs".into(),
                active_workspace_id: "demo".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(running.ok);
        assert!(running.reply.contains("fn main()"));
        assert_eq!(running.affected_files, vec!["src/main.rs"]);
        assert!(!running.has_diff);
    }

    #[test]
    fn handles_hinglish_hindi_plan_first_and_folder_overview() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/demo/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
        fs::create_dir_all(root.join("local_paths/backups")).unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/Cargo.toml"),
            "[package]\nname=\"demo\"\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/src/main.rs"),
            "fn main() {}\n",
        )
        .unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        // 1. Plan-first does not mutate files on disk.
        let planned = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "plan first: naya txt file banao".into(),
                active_workspace_id: "demo".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(planned.ok);
        assert!(!planned.has_diff);
        assert_eq!(planned.affected_files, vec!["notes.txt"]);
        assert!(!root.join("local_paths/workspaces/demo/notes.txt").exists());

        // 2. Hinglish create executes and responds in Hinglish.
        let created = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "naya txt file banao".into(),
                active_workspace_id: "demo".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(created.ok);
        assert!(created.has_diff);
        assert_eq!(created.affected_files, vec!["notes.txt"]);
        assert!(created.reply.contains("create ho gayi"));
        assert!(root.join("local_paths/workspaces/demo/notes.txt").is_file());

        // 3. Folder overview summarizes scanned workspace workflow cleanly.
        let overview = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "iss folder mein kya hai".into(),
                active_workspace_id: "demo".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(overview.ok);
        assert!(overview.reply.contains("Cargo.toml"));
        assert!(overview.reply.contains("rust"));

        // 4. Hindi Devanagari greeting replies cleanly in Hindi.
        let hindi = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "नमस्ते".into(),
                active_workspace_id: "demo".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(hindi.ok);
        assert!(hindi.reply.contains("नमस्ते"));
    }
}
