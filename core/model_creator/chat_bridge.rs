//! Phase 28 — Chat bridge with Hindi/Hinglish/English locale routing, folder workflow
//! overview, plan-first preview & execution, all-language awareness, and strict
//! UI telemetry sanitization.

use crate::memory_ledger::MemoryLedger;
use crate::intent_router::{resolve_follow_up_prompt, ShortTermTurn};
use crate::action_executor::{execute_intent, ActionExecutionContext};
use crate::batch_planner_hook::PlanBudget;
use crate::edit_plan::DEFAULT_MAX_FILES;
use crate::engine_runner::{collect_workspace_file_summary, prepare_turn_context_with_file};
use crate::folder_workflow_scanner::{
    infer_project_purpose, scan_workspace_workflow, FolderWorkflowSummary, ProjectPurposeSummary,
};
use crate::hindi_locale::{
    detect_locale, format_conversational_reply_with_workspace, localize_action_reply,
    normalize_for_intent_routing, ConversationalKind, ReplyLocale,
};
use crate::improvement_advisor::{
    build_advisor_report, classify_advisor_mode, format_advisor_reply,
};
use crate::intent_router::{
    is_question_or_howto_prompt, is_tech_advice_request, parse_user_intent, IntentContext,
    UserIntent,
};
use crate::lang_rulebook::{describe_file_role, language_for_file};
use crate::language_detector::{compact_rules_summary, detect_language_spec, FileRole};
use crate::path_guard::PathGuard;
use crate::plan_first_planner::{
    build_execution_plan, format_plan_preview, is_plan_only_request, strip_plan_prefix,
};
use crate::repo_graph::{
    build_repo_graph, build_repo_graph_from_memory, format_code_contents_summary,
    format_repo_graph_summary, inspect_code_contents,
};
use crate::self_improvement::{
    format_concise_thinking_summary, format_self_learning_status_with_docs,
    load_self_improvement_enabled, record_correction_lesson, LearnedPatternsStore,
    SelfImprovementsStore,
};
use crate::symbol_index::{build_symbol_index, build_symbol_index_from_memory};
use crate::web_workflow_trainer::{
    format_code_logic_explanation, format_learned_workflow_detail, format_matching_workflows_note,
    is_code_logic_query, learn_repo_from_snippets, learn_topic_from_notes,
    learn_workflow_from_excerpt, learn_workflow_from_url, load_training_internet_enabled,
    remove_web_workflow, research_topic_online, set_training_internet_enabled,
    OfflineDefaultFetcher, RepoFileSnippet, WebWorkflowActionReply, WebWorkflowStatus,
    WebWorkflowStore,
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

fn clean_probe_token(raw: &str) -> &str {
    raw.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>' | '?' | '!'
        )
    })
    .trim_end_matches('.')
}

fn is_domain_or_url_token(raw: &str) -> bool {
    let token = clean_probe_token(raw);
    if token.is_empty() {
        return false;
    }
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
    {
        return true;
    }
    if lower.contains("://") || lower.starts_with('/') || lower.contains('\\') {
        return false;
    }
    let host = lower.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.starts_with('.') || !host.contains('.') {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let valid_labels = labels.iter().all(|l| {
        !l.is_empty()
            && l.len() <= 63
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    });
    if !valid_labels {
        return false;
    }
    let tld = labels[labels.len() - 1];
    matches!(
        tld,
        "com" | "org" | "net" | "io" | "dev" | "app" | "edu" | "gov" | "co" | "uk" | "de" | "fr"
            | "in" | "ai" | "me" | "info" | "biz" | "xyz" | "cloud" | "tech" | "site" | "online"
            | "store" | "gg" | "tv" | "so" | "sh" | "to" | "us" | "ca" | "au" | "jp" | "cn"
            | "ru" | "eu" | "nl" | "page" | "link" | "build" | "docs" | "run"
    )
}

fn find_domain_or_url_reference(text: &str) -> Option<(String, bool)> {
    for raw in text.split_whitespace() {
        let token = clean_probe_token(raw);
        if !is_domain_or_url_token(token) {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let without_scheme = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"))
            .unwrap_or(&lower);
        let host = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
        let is_github = host == "github.com" || host.ends_with(".github.com");
        return Some((token.to_owned(), is_github));
    }
    None
}

fn find_mentioned_file_role(
    lower: &str,
) -> Option<(&'static str, crate::lang_rulebook::FileWorkflowInfo)> {
    const EXACT_NAMES: &[(&str, &str)] = &[
        ("cargo.toml", "Cargo.toml"),
        ("cargo.lock", "Cargo.lock"),
        ("package.json", "package.json"),
        ("tsconfig.json", "tsconfig.json"),
        ("cmakelists.txt", "CMakeLists.txt"),
        ("gradle.properties", "gradle.properties"),
        ("build.gradle", "build.gradle.kts"),
        ("build.gradle.kts", "build.gradle.kts"),
        ("androidmanifest.xml", "AndroidManifest.xml"),
    ];
    const EXT_PROBES: &[(&str, &str)] = &[
        (".rs", "module.rs"),
        (".kt", "Module.kt"),
        (".kts", "build.gradle.kts"),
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
        (".h", "header.h"),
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
    for raw in lower.split_whitespace() {
        let tok = clean_probe_token(raw);
        if tok.is_empty() || is_domain_or_url_token(tok) {
            continue;
        }
        let base = tok.rsplit(['/', '\\']).next().unwrap_or(tok);
        for (name, sample) in EXACT_NAMES {
            if base == *name {
                return Some((*sample, describe_file_role(sample)));
            }
        }
        for (ext, sample) in EXT_PROBES {
            if tok.len() > ext.len() && tok.ends_with(ext) {
                return Some((*sample, describe_file_role(sample)));
            }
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
        "what is in this project",
        "what's in this project",
        "what files are",
        "list files",
        "iss folder",
        "is folder",
        "folder mein",
        "folder me",
        "project mein",
        "project me",
        "फ़ोल्डर",
        "प्रोजेक्ट में",
    ]
    .iter()
    .any(|p| lower.contains(p) || prompt.contains(p))
}

fn contains_ascii_word(lower: &str, target: &str) -> bool {
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|w| w == target)
}

fn is_project_check_or_overview_query(prompt: &str) -> bool {
    if is_folder_overview_query(prompt) {
        return true;
    }
    let lower = prompt.to_ascii_lowercase();
    let has_phrase = [
        "build check",
        "check build",
        "verify build",
        "run check",
        "check project",
        "check this project",
        "check the project",
        "check my project",
        "check folder",
        "check this folder",
        "check workspace",
        "chack project",
        "chack this project",
        "cek project",
        "cek this project",
        "audit project",
        "audit this project",
        "inspect project",
        "inspect this project",
        "inspect the project",
        "inspect folder",
        "inspect this folder",
        "inspect workspace",
        "scan project",
        "scan this project",
        "scan folder",
        "scan workspace",
        "review project",
        "review this project",
        "review folder",
        "project check",
        "folder check",
        "project audit",
        "project inspect",
        "project scan",
        "project review",
        "project dekho",
        "folder dekho",
        "workspace dekho",
        "project ko dekho",
        "folder ko dekho",
        "check karo",
        "chack karo",
        "cek karo",
        "audit karo",
        "scan karo",
        "inspect karo",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || [
            "प्रोजेक्ट देखो",
            "फ़ोल्डर देखो",
            "चेक करो",
            "जाँचो",
            "प्रोजेक्ट जाँच",
            "प्रोजेक्ट चेक",
            "प्रोजेक्ट ऑडिट",
        ]
        .iter()
        .any(|p| prompt.contains(p));

    if has_phrase {
        return true;
    }

    let trimmed = prompt.trim();
    let lower_cmd = trimmed.to_ascii_lowercase();
    if matches!(
        lower_cmd.as_str(),
        "/check" | "/chack" | "/cek" | "/verify" | "/build" | "/audit" | "/scan" | "/inspect"
    ) {
        return true;
    }

    ["check", "chack", "cek", "audit", "scan", "verify"]
        .iter()
        .any(|w| contains_ascii_word(&lower, w))
        || lower == "inspect"
}

fn is_project_knowledge_query(prompt: &str) -> bool {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    let cleaned_lower = lower
        .trim_end_matches(|c: char| matches!(c, '?' | '!' | '.'))
        .trim();
    let cleaned_raw = trimmed
        .trim_end_matches(|c: char| matches!(c, '।' | '?' | '!' | '.'))
        .trim();

    if matches!(
        cleaned_lower,
        "what is this" | "what's this" | "whats this" | "yeh kya hai" | "ye kya hai"
    ) || matches!(cleaned_raw, "यह क्या है")
    {
        return true;
    }

    [
        "do you know anything about this project",
        "do you know anything about the project",
        "do you know about this project",
        "what do you know about this project",
        "what do you know about the project",
        "tell me about this project",
        "tell me about this folder",
        "what is this project",
        "what is this folder",
        "what is this workspace",
        "what is this codebase",
        "what is this repo",
        "what is this app",
        "is project ke baare mein kya pata",
        "iss project ke baare mein kya pata",
        "is project ke baare me kya pata",
        "is project ke baare mein",
        "iss project ke baare mein",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || [
            "इस प्रोजेक्ट के बारे में क्या पता है",
            "इस प्रोजेक्ट के बारे में",
            "यह क्या है",
        ]
        .iter()
        .any(|p| trimmed.contains(p))
}

fn is_workflow_learn_query(prompt: &str) -> bool {
    if is_project_knowledge_query(prompt) {
        return true;
    }
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    if [
        "/workflow",
        "/learn",
        "/structure",
        "learn this project workflow",
        "learn project workflow",
        "learn workflow",
        "understand workflow",
        "understand this workflow",
        "understand this project",
        "understand project",
        "project structure",
        "workspace structure",
        "folder structure",
        "how is this project built",
        "how this project is built",
        "what does this project do",
        "what does the project do",
        "what does this codebase do",
        "what does this app do",
        "what is this project",
        "what kind of project is this",
        "purpose of this project",
        "project purpose",
        "explain this project",
        "explain the project",
        "explain project",
        "workflow samjho",
        "project ka workflow",
        "project workflow",
        "project samjho",
        "video editor samjho",
        "is project mein kya karte",
        "is project me kya karte",
        "iss project mein kya karte",
        "iss project me kya karte",
        "project mein kya karte",
        "project me kya karte",
        "kya karte hain",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || [
            "वर्कफ़्लो समझो",
            "वर्कफ्लो समझो",
            "प्रोजेक्ट का वर्कफ़्लो",
            "प्रोजेक्ट स्ट्रक्चर",
            "इस प्रोजेक्ट में क्या करते हैं",
            "यह प्रोजेक्ट क्या करता है",
            "प्रोजेक्ट समझो",
        ]
        .iter()
        .any(|p| trimmed.contains(p))
    {
        return true;
    }

    contains_ascii_word(&lower, "workflow")
        && ["learn", "understand", "explain", "show", "describe", "how"]
            .iter()
            .any(|v| contains_ascii_word(&lower, v))
}

fn format_purpose_lead_line(locale: ReplyLocale, purpose: &ProjectPurposeSummary) -> String {
    let name_label = if purpose.manifest_names.is_empty() {
        String::new()
    } else {
        format!(
            " ({})",
            purpose
                .manifest_names
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let notes_suffix = purpose
        .readme_excerpt
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| match locale {
            ReplyLocale::HindiDevanagari => format!(" विवरण: {s}"),
            ReplyLocale::Hinglish => format!(" Notes: {s}"),
            ReplyLocale::English => String::new(),
        })
        .unwrap_or_default();

    match locale {
        ReplyLocale::English => purpose.summary_line.clone(),
        ReplyLocale::Hinglish => {
            let base = match purpose.primary_domain.as_str() {
                "video-editor" => format!(
                    "Yeh project{name_label} ek video editing aur media processing engine hai (decoding, timeline tracks, GPU/frame rendering, audio/subtitles, aur export ke liye)."
                ),
                "ai-workbench" => format!(
                    "Yeh project{name_label} ek local-first AI coding workbench hai jisme Rust core (inference, security, diagnostics) aur Tauri + React UI hai."
                ),
                "compiler-tooling" => format!(
                    "Yeh project{name_label} ek compiler/static-analysis codebase hai jo syntax aur diagnostics check karta hai."
                ),
                "ui-app" => format!(
                    "Yeh project{name_label} ek interactive desktop/web UI application hai."
                ),
                "mobile-android" => format!(
                    "Yeh project{name_label} ek Android/JVM application hai jisme Gradle build aur platform modules hain."
                ),
                "game-engine" => format!(
                    "Yeh project{name_label} ek 3D/game simulation engine hai."
                ),
                "cli-tool" => format!(
                    "Yeh project{name_label} ek command-line developer tool hai."
                ),
                "backend-service" => format!(
                    "Yeh project{name_label} ek backend service hai."
                ),
                "workspace-config" => format!(
                    "Yeh workspace{name_label} project configuration aur workspace rules store karta hai."
                ),
                _ => format!(
                    "Yeh project{name_label} ek software codebase hai."
                ),
            };
            format!("{base}{notes_suffix}")
        }
        ReplyLocale::HindiDevanagari => {
            let base = match purpose.primary_domain.as_str() {
                "video-editor" => format!(
                    "यह प्रोजेक्ट{name_label} एक वीडियो एडिटिंग और मीडिया प्रोसेसिंग इंजन है (डिकोडिंग, टाइमलाइन एडिटिंग, GPU/फ़्रेम रेंडरिंग, ऑडियो/सबटाइटल और एक्सपोर्ट के लिए)।"
                ),
                "ai-workbench" => format!(
                    "यह प्रोजेक्ट{name_label} एक लोकल-फ़र्स्ट AI कोडिंग वर्कबेंच है जिसमें Rust कोर और Tauri + React UI जुड़ा है।"
                ),
                "compiler-tooling" => format!(
                    "यह प्रोजेक्ट{name_label} एक कंपाइलर/स्टैटिक-एनालिसिस कोडबेस है।"
                ),
                "ui-app" => format!("यह प्रोजेक्ट{name_label} एक इंटरैक्टिव UI एप्लिकेशन है।"),
                "mobile-android" => format!("यह प्रोजेक्ट{name_label} एक Android/JVM एप्लिकेशन है।"),
                "game-engine" => format!("यह प्रोजेक्ट{name_label} एक 3D/गेम इंजन है।"),
                "cli-tool" => format!("यह प्रोजेक्ट{name_label} एक कमांड-लाइन टूल है।"),
                "backend-service" => format!("यह प्रोजेक्ट{name_label} एक बैकएंड सर्विस है।"),
                "workspace-config" => format!("यह कार्यक्षेत्र{name_label} प्रोजेक्ट कॉन्फ़िगरेशन सहेजता है।"),
                _ => format!("यह प्रोजेक्ट{name_label} एक सॉफ़्टवेयर कोडबेस है।"),
            };
            format!("{base}{notes_suffix}")
        }
    }
}

fn format_workflow_learn_reply(
    locale: ReplyLocale,
    workspace_files: &[String],
    workflow: Option<&FolderWorkflowSummary>,
) -> String {
    let total_files = workflow
        .map(|w| w.total_files_scanned)
        .filter(|&n| n > 0)
        .unwrap_or(workspace_files.len());
    if total_files == 0 {
        return match locale {
            ReplyLocale::HindiDevanagari => "अभी कोई प्रोजेक्ट फ़ोल्डर या फ़ाइलें लोड नहीं हैं। बाईं ओर से फ़ोल्डर खोलें या नई फ़ाइल बनाएँ।".to_owned(),
            ReplyLocale::Hinglish => "Abhi koi project folder ya files load nahi hain. Left side se Open Folder karke folder kholein ya nayi file banayein.".to_owned(),
            ReplyLocale::English => "No project folder or files are loaded yet. Open a folder from the Explorer or create a file so I can inspect the project.".to_owned(),
        };
    }

    let mut lang_counts: BTreeMap<String, usize> = workflow
        .map(|w| w.language_counts.clone())
        .unwrap_or_default();
    let mut manifests: Vec<String> = workflow
        .map(|w| w.manifests.clone())
        .unwrap_or_default();
    let mut entrypoints: Vec<String> = workflow
        .map(|w| w.entrypoints.clone())
        .unwrap_or_default();

    if lang_counts.is_empty() {
        for file in workspace_files {
            let spec = detect_language_spec(file);
            *lang_counts.entry(spec.language.to_owned()).or_insert(0) += 1;
            if spec.role == FileRole::Manifest && !manifests.contains(file) && manifests.len() < 6 {
                manifests.push(file.clone());
            } else if spec.role == FileRole::Entrypoint
                && !entrypoints.contains(file)
                && entrypoints.len() < 6
            {
                entrypoints.push(file.clone());
            }
        }
    }

    let mut lang_pairs: Vec<(String, usize)> = lang_counts.into_iter().collect();
    lang_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let langs_text = if lang_pairs.is_empty() {
        "plain-text".to_owned()
    } else {
        lang_pairs
            .iter()
            .take(5)
            .map(|(l, c)| format!("{l} ({c})"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut dirs = Vec::new();
    for file in workspace_files {
        let norm = file.replace('\\', "/");
        if let Some((top, _)) = norm.split_once('/') {
            if !top.is_empty() && !dirs.contains(&top.to_owned()) && dirs.len() < 8 {
                dirs.push(top.to_owned());
            }
        }
    }
    let dirs_text = if dirs.is_empty() {
        "workspace root".to_owned()
    } else {
        dirs.join(", ")
    };
    let manifests_text = if manifests.is_empty() {
        "none detected".to_owned()
    } else {
        manifests.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
    };
    let entry_text = if entrypoints.is_empty() {
        "none detected".to_owned()
    } else {
        entrypoints.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
    };

    let has_cargo = manifests
        .iter()
        .chain(workspace_files.iter())
        .any(|p| p.to_ascii_lowercase().ends_with("cargo.toml"));
    let has_pkg = manifests
        .iter()
        .chain(workspace_files.iter())
        .any(|p| p.to_ascii_lowercase().ends_with("package.json"));
    let has_gradle = manifests
        .iter()
        .chain(workspace_files.iter())
        .any(|p| p.to_ascii_lowercase().contains("build.gradle"));
    let has_cmake = manifests
        .iter()
        .chain(workspace_files.iter())
        .any(|p| p.to_ascii_lowercase().ends_with("cmakelists.txt"));

    let mut flow = Vec::new();
    if has_cargo {
        flow.push("Rust Cargo build/tests");
    }
    if has_pkg {
        flow.push("Node/TypeScript scripts (`package.json`)");
    }
    if has_gradle {
        flow.push("Gradle Android/JVM build");
    }
    if has_cmake {
        flow.push("CMake C/C++ build");
    }
    if flow.is_empty() {
        flow.push("File inspection, syntax verification, and staged diff review");
    }
    let flow_text = flow.join("; ");

    let purpose = workflow
        .map(|w| w.purpose.clone())
        .unwrap_or_else(|| infer_project_purpose(workspace_files, &[], &entrypoints));
    let purpose_lead = format_purpose_lead_line(locale, &purpose);
    let subsystems_text = if purpose.subsystems.is_empty() {
        "modular workspace files".to_owned()
    } else {
        purpose.subsystems.join("; ")
    };

    match locale {
        ReplyLocale::HindiDevanagari => format!(
            "{purpose_lead}\n- मुख्य हिस्से: {subsystems_text}\n- डेटा प्रवाह: {}\n- मुख्य फ़ोल्डर: {dirs_text}\n- भाषाएँ ({total_files} फ़ाइलें): {langs_text}\n- मैनिफ़ेस्ट: {manifests_text}\n- एंट्रीपॉइंट: {entry_text}\n- बिल्ड/टेस्ट प्रवाह: {flow_text}\nअगला कदम: किसी मॉड्यूल को पढ़ने, बदलने या कंपाइल स्कैन चलाने को कहें।",
            purpose.data_flow
        ),
        ReplyLocale::Hinglish => format!(
            "{purpose_lead}\n- Subsystems: {subsystems_text}\n- Data flow: {}\n- Key folders: {dirs_text}\n- Languages ({total_files} files): {langs_text}\n- Manifests: {manifests_text}\n- Entrypoints: {entry_text}\n- Build & test flow: {flow_text}\nNext: kisi subsystem/file ko read karne, edit karne, ya compile scan chalane ko bolein.",
            purpose.data_flow
        ),
        ReplyLocale::English => format!(
            "{purpose_lead}\n- Subsystems: {subsystems_text}\n- Data flow: {}\n- Key folders ({total_files} file{}): {dirs_text}\n- Languages: {langs_text}\n- Manifests: {manifests_text}\n- Entrypoints: {entry_text}\n- Build & test flow: {flow_text}\nNext: ask to inspect any subsystem, search a symbol, or run a compile scan.",
            purpose.data_flow,
            if total_files == 1 { "" } else { "s" }
        ),
    }
}

fn clean_active_file_label(active_file: Option<&str>) -> Option<String> {
    let raw = active_file.map(str::trim).filter(|s| !s.is_empty())?;
    let unix = raw.replace('\\', "/");
    if let Some(rest) = unix.strip_prefix("local_paths/workspaces/") {
        if let Some((_, rel)) = rest.split_once('/') {
            if !rel.is_empty() {
                return Some(rel.to_owned());
            }
        }
    }
    Some(unix)
}

fn format_project_summary_reply(
    locale: ReplyLocale,
    active_file: Option<&str>,
    workspace_files: &[String],
    workflow: Option<&FolderWorkflowSummary>,
) -> String {
    let total_files = workflow
        .map(|w| w.total_files_scanned)
        .filter(|&n| n > 0)
        .unwrap_or(workspace_files.len());

    if total_files == 0 {
        return match locale {
            ReplyLocale::HindiDevanagari => "इस कार्यक्षेत्र में कोई प्रोजेक्ट फ़ाइल नहीं मिली। शुरू करने के लिए फ़ोल्डर खोलें या नई फ़ाइल बनाएँ।".to_owned(),
            ReplyLocale::Hinglish => "Is workspace mein abhi koi project file nahi mili. Shuru karne ke liye Open Folder se folder kholein ya nayi file banayein.".to_owned(),
            ReplyLocale::English => "No project files were found in this workspace yet. Open a project folder or create a new file to get started.".to_owned(),
        };
    }

    let mut lang_counts: BTreeMap<String, usize> = workflow
        .map(|w| w.language_counts.clone())
        .unwrap_or_default();
    let mut manifests: Vec<String> = workflow
        .map(|w| w.manifests.clone())
        .unwrap_or_default();
    let mut entrypoints: Vec<String> = workflow
        .map(|w| w.entrypoints.clone())
        .unwrap_or_default();

    if lang_counts.is_empty() {
        for file in workspace_files {
            let spec = detect_language_spec(file);
            *lang_counts.entry(spec.language.to_owned()).or_insert(0) += 1;
            if spec.role == FileRole::Manifest && manifests.len() < 4 {
                manifests.push(file.clone());
            } else if spec.role == FileRole::Entrypoint && entrypoints.len() < 4 {
                entrypoints.push(file.clone());
            }
        }
    }

    let mut lang_pairs: Vec<(String, usize)> = lang_counts.into_iter().collect();
    lang_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let main_langs = if lang_pairs.is_empty() {
        "plain-text".to_owned()
    } else {
        lang_pairs
            .iter()
            .take(4)
            .map(|(l, c)| format!("{l} ({c})"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let manifests_note = if manifests.is_empty() {
        String::new()
    } else {
        format!(" Manifests: {}.", manifests.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
    };
    let entrypoints_note = if entrypoints.is_empty() {
        String::new()
    } else {
        format!(" Entrypoints: {}.", entrypoints.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
    };
    let active_label = clean_active_file_label(active_file);

    let purpose = workflow
        .map(|w| w.purpose.clone())
        .unwrap_or_else(|| infer_project_purpose(workspace_files, &[], &entrypoints));
    let purpose_lead = format_purpose_lead_line(locale, &purpose);
    let subsystems_note = if purpose.subsystems.is_empty() {
        String::new()
    } else {
        format!(
            "\nSubsystems: {}.",
            purpose.subsystems.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        )
    };

    match locale {
        ReplyLocale::HindiDevanagari => {
            let active_str = active_label
                .as_deref()
                .map(|p| format!(" खुली फ़ाइल: {p}।"))
                .unwrap_or_default();
            format!(
                "{purpose_lead}{subsystems_note}\nप्रोजेक्ट जाँच ({total_files} फ़ाइलें): मुख्य भाषाएँ: {main_langs}।{manifests_note}{entrypoints_note}{active_str}\nअगला कदम: किसी फ़ाइल को पढ़ने, बदलने, कोड खोजने, या कंपाइल स्कैन चलाने के लिए कहें।"
            )
        }
        ReplyLocale::Hinglish => {
            let active_str = active_label
                .as_deref()
                .map(|p| format!(" Active file: {p}."))
                .unwrap_or_default();
            format!(
                "{purpose_lead}{subsystems_note}\nProject check ({total_files} files): Main languages: {main_langs}.{manifests_note}{entrypoints_note}{active_str}\nNext: kisi file ko read ya edit karne, symbol search karne, ya compile scan chalane ko bolein."
            )
        }
        ReplyLocale::English => {
            let active_str = active_label
                .as_deref()
                .map(|p| format!(" Open file: {p}."))
                .unwrap_or_default();
            format!(
                "{purpose_lead}{subsystems_note}\nProject check ({total_files} file{}): Main languages: {main_langs}.{manifests_note}{entrypoints_note}{active_str}\nNext: ask me to read or edit any file, search for symbols, or run a compile scan.",
                if total_files == 1 { "" } else { "s" }
            )
        }
    }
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
        "kya haal",
        "kya haal hai",
    ]
    .iter()
    .any(|g| {
        lower == *g
            || lower.starts_with(&format!("{g} "))
            || lower.starts_with(&format!("{g},"))
            || lower.starts_with(&format!("{g}!"))
            || lower.starts_with(&format!("{g}?"))
    });
    english_or_hinglish
        || trimmed.starts_with("नमस्ते")
        || trimmed.starts_with("नमस्कार")
        || trimmed.starts_with("क्या हाल")
}

fn is_thanks_prompt(trimmed: &str, lower: &str) -> bool {
    let cleaned = lower
        .trim_end_matches(|c: char| matches!(c, '!' | '?' | '.'))
        .trim();
    let ascii = [
        "thanks",
        "thank you",
        "thx",
        "ty",
        "shukriya",
        "dhanyavaad",
        "dhanyawad",
    ]
    .iter()
    .any(|t| {
        cleaned == *t
            || cleaned.starts_with(&format!("{t} "))
            || cleaned.starts_with(&format!("{t},"))
    });
    ascii || trimmed.contains("शुक्रिया") || trimmed.contains("धन्यवाद")
}

fn is_acknowledgment_prompt(trimmed: &str, lower: &str) -> bool {
    let cleaned = lower
        .trim_end_matches(|c: char| matches!(c, '!' | '?' | '.'))
        .trim();
    let cleaned_raw = trimmed
        .trim_end_matches(|c: char| matches!(c, '।' | '!' | '?' | '.'))
        .trim();

    [
        "ok",
        "okay",
        "okey",
        "k",
        "got it",
        "understood",
        "makes sense",
        "sure",
        "alright",
        "cool",
        "nice",
        "great",
        "sounds good",
        "haan",
        "han",
        "ji",
        "theek hai",
        "thik hai",
        "theek",
        "thik",
        "samajh gaya",
        "samjha",
        "accha",
        "achha",
        "acha",
        "chalo",
        "badhiya",
        "badiya",
    ]
    .contains(&cleaned)
        || [
            "ठीक है",
            "ठीक",
            "हाँ",
            "जी",
            "समझ गया",
            "अच्छा",
            "बढ़िया",
        ]
        .contains(&cleaned_raw)
}

fn is_identity_prompt(trimmed: &str, lower: &str) -> bool {
    [
        "who are you",
        "what are you",
        "what can you do",
        "tell me about yourself",
        "how can you help",
        "tum kaun ho",
        "aap kaun ho",
        "tum kon ho",
        "aap kon ho",
        "tum kya kar sakte",
        "aap kya kar sakte",
        "kya kar sakte ho",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || [
            "आप कौन हैं",
            "तुम कौन हो",
            "आप क्या कर सकते हैं",
            "तुम क्या कर सकते हो",
        ]
        .iter()
        .any(|p| trimmed.contains(p))
}

fn is_wellbeing_prompt(trimmed: &str, lower: &str) -> bool {
    lower.contains("how are you")
        || lower.contains("how's it going")
        || lower.contains("kaise ho")
        || lower.contains("kaise hain")
        || trimmed.contains("कैसे हो")
        || trimmed.contains("कैसे हैं")
}

fn is_explicit_help_command(lower: &str) -> bool {
    let trimmed = lower.trim();
    trimmed == "/help" || trimmed.starts_with("/help ")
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

fn answer_general_coding_question(
    lower: &str,
    locale: ReplyLocale,
) -> Option<String> {
    if contains_ascii_word(lower, "borrow")
        || contains_ascii_word(lower, "lifetime")
        || (contains_ascii_word(lower, "rust")
            && (contains_ascii_word(lower, "ownership")
                || contains_ascii_word(lower, "mut")
                || contains_ascii_word(lower, "reference")))
    {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => "Rust में एक समय पर या तो कई अपरिवर्तनीय रेफ़रेंस (&T) या फिर केवल एक परिवर्तनीय रेफ़रेंस (&mut T) हो सकता है। बॉरो एरर ठीक करने के लिए म्यूटेबल स्कोप छोटा रखें या अलग फ़ंक्शन में बाँटें।".to_owned(),
            ReplyLocale::Hinglish => "Rust mein ek waqt par ya toh multiple shared references (&T) ho sakte hain ya sirf ek mutable reference (&mut T). Borrow error fix karne ke liye mutable borrow ka scope chhota rakhein ya logic chhote helper function mein split karein.".to_owned(),
            ReplyLocale::English => "In Rust, a value can have multiple shared references (&T) or one exclusive mutable reference (&mut T) at a time. To fix borrow checker errors, shorten the mutable borrow's scope, clone small values when needed, or extract independent fields/helpers.".to_owned(),
        });
    }

    if contains_ascii_word(lower, "async")
        || contains_ascii_word(lower, "await")
        || contains_ascii_word(lower, "tokio")
    {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => "`async` फ़ंक्शन तुरंत चलने के बजाय Future लौटाते हैं—`.await` करने पर ही निष्पादन आगे बढ़ता है। थ्रेड ब्लॉक होने से बचाने के लिए `async` के अंदर नॉन-ब्लॉकिंग I/O रखें।".to_owned(),
            ReplyLocale::Hinglish => "`async` functions Future return karte hain aur `.await` karne par hi execute hote hain. Blocking calls ko async task ke andar directly chalane se runtime stall ho sakta hai, isliye heavy sync kaam offload rakhein.".to_owned(),
            ReplyLocale::English => "`async` functions return a lazy Future/Promise that runs when awaited. Keep blocking I/O or heavy CPU loops off the async executor thread so UI/IPC tasks stay responsive.".to_owned(),
        });
    }

    if contains_ascii_word(lower, "react")
        || contains_ascii_word(lower, "useeffect")
        || contains_ascii_word(lower, "usestate")
        || contains_ascii_word(lower, "typescript")
        || contains_ascii_word(lower, "tsx")
    {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => "React में स्टेट अपडेट एसिंक्रोनस और बैच होते हैं, इसलिए अगले रेंडर में नया मान दिखता है। अपडेट के लिए फ़ंक्शनल सेटर (`setX(prev => ...)`) और `useEffect` में सही डिपेंडेंसी ऐरे इस्तेमाल करें।".to_owned(),
            ReplyLocale::Hinglish => "React mein state updates batched hote hain aur next render mein reflect hote hain—previous state par depend ho toh `setX(prev => ...)` use karein, aur TypeScript props/events strictly type rakhein.".to_owned(),
            ReplyLocale::English => "React state updates are batched and visible on the next render, so use functional updaters (`setState(prev => ...)`) when deriving from prior state and keep `useEffect` cleanup/dependencies accurate.".to_owned(),
        });
    }

    if contains_ascii_word(lower, "tauri") || contains_ascii_word(lower, "ipc") {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => "Tauri में फ्रंटएंड सीधे `invoke('command_name', args)` से Rust कमांड चलाता है—बिना किसी लोकलहोस्ट पोर्ट या HTTP सर्वर के।".to_owned(),
            ReplyLocale::Hinglish => "Tauri mein UI direct `invoke('command_name', args)` se Rust backend ko call karta hai, bina kisi localhost port ya HTTP server ke.".to_owned(),
            ReplyLocale::English => "In Tauri, the React UI communicates directly with Rust commands over native `invoke` IPC—no localhost HTTP/WebSocket ports required.".to_owned(),
        });
    }

    if contains_ascii_word(lower, "git")
        || contains_ascii_word(lower, "commit")
        || contains_ascii_word(lower, "merge")
        || contains_ascii_word(lower, "rebase")
    {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => "Git में सुरक्षित कार्यप्रवाह के लिए छोटे फ़ोकस्ड कमिट रखें, कमिट से पहले डिफ़ जाँचें, और साझा ब्रांच पर `rebase` के बजाय `merge` प्राथमिकता दें।".to_owned(),
            ReplyLocale::Hinglish => "Git mein small focused commits rakhein, apply se pehle diff review karein, aur shared branches par force-push rewrite se bachein.".to_owned(),
            ReplyLocale::English => "In Git, keep commits focused, review staged diffs before committing, and avoid rewriting history on shared branches.".to_owned(),
        });
    }

    if contains_ascii_word(lower, "json")
        || contains_ascii_word(lower, "toml")
        || contains_ascii_word(lower, "cargo")
        || contains_ascii_word(lower, "gradle")
        || contains_ascii_word(lower, "cmake")
        || contains_ascii_word(lower, "rust")
    {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => "यह बिल्ड या कॉन्फ़िगरेशन विषय से जुड़ा है—यदि आप प्रोजेक्ट जाँचना चाहते हैं तो Compile बटन दबाएँ या किसी विशिष्ट फ़ाइल का नाम लिखें।".to_owned(),
            ReplyLocale::Hinglish => "Yeh coding/build configuration topic hai—agar aap specific syntax ya project file check karana chahte hain toh file ka naam ya code snippet batayein.".to_owned(),
            ReplyLocale::English => "For language, manifest, or build config questions (Cargo, package.json, Gradle, CMake, or JSON/TOML), share the exact snippet or file name and I can inspect or explain it directly.".to_owned(),
        });
    }

    None
}

fn build_scoped_conversational_reply_with_context(
    prompt: &str,
    workspace_name: Option<&str>,
    active_file: Option<&str>,
    language: &str,
    workspace_files: &[String],
    workflow: Option<&FolderWorkflowSummary>,
) -> String {
    build_scoped_conversational_reply_with_fs(
        prompt,
        workspace_name,
        active_file,
        language,
        workspace_files,
        workflow,
        None,
    )
}

fn build_scoped_conversational_reply_with_fs(
    prompt: &str,
    workspace_name: Option<&str>,
    active_file: Option<&str>,
    _language: &str,
    workspace_files: &[String],
    workflow: Option<&FolderWorkflowSummary>,
    fs_ctx: Option<(&PathGuard, &Path, &str)>,
) -> String {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    let locale = detect_locale(trimmed);
    let active_role = active_file.map(describe_file_role);
    let role_label = active_role.as_ref().map(|r| r.role_label);

    let raw = if is_explicit_help_command(&lower) {
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::Help,
            workspace_name,
            active_file,
            role_label,
            None,
        )
    } else if is_greeting_prompt(trimmed, &lower) {
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::Greeting,
            workspace_name,
            active_file,
            role_label,
            None,
        )
    } else if is_identity_prompt(trimmed, &lower) {
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::Identity,
            workspace_name,
            active_file,
            role_label,
            None,
        )
    } else if is_project_knowledge_query(trimmed) {
        let has_files =
            !workspace_files.is_empty() || workflow.is_some_and(|w| w.total_files_scanned > 0);
        if has_files {
            format_workflow_learn_reply(locale, workspace_files, workflow)
        } else {
            format_conversational_reply_with_workspace(
                locale,
                ConversationalKind::ProjectKnowledge,
                workspace_name,
                active_file,
                role_label,
                None,
            )
        }
    } else if is_thanks_prompt(trimmed, &lower) {
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::Thanks,
            workspace_name,
            active_file,
            role_label,
            None,
        )
    } else if is_acknowledgment_prompt(trimmed, &lower) {
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::Acknowledgment,
            workspace_name,
            active_file,
            role_label,
            None,
        )
    } else if is_wellbeing_prompt(trimmed, &lower) {
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::Wellbeing,
            workspace_name,
            active_file,
            role_label,
            None,
        )
    } else if [
        "how can i improve",
        "improve this project",
        "what can i add",
        "next features",
        "kya sudhar",
        "kya add kar",
        "ideas do",
        "deep explain",
        "architecture",
        "repo graph",
        "symbol index",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        let ws_label = workspace_name.unwrap_or("workspace");
        let (graph, index) = if let Some((guard, root, ws_id)) = fs_ctx {
            match (
                build_repo_graph(guard, root, ws_id),
                build_symbol_index(guard, root, ws_id),
            ) {
                (Ok(g), Ok(i)) => (g, i),
                _ => {
                    let mut mem = BTreeMap::new();
                    for f in workspace_files {
                        mem.insert(f.clone(), String::new());
                    }
                    (
                        build_repo_graph_from_memory(ws_label, &mem),
                        build_symbol_index_from_memory(&mem),
                    )
                }
            }
        } else {
            let mut mem = BTreeMap::new();
            for f in workspace_files {
                mem.insert(f.clone(), String::new());
            }
            (
                build_repo_graph_from_memory(ws_label, &mem),
                build_symbol_index_from_memory(&mem),
            )
        };
        if lower.contains("deep explain")
            || lower.contains("architecture")
            || lower.contains("repo graph")
            || lower.contains("symbol index")
        {
            let mut out = format_repo_graph_summary(&graph, Some(&index), locale);
            if let Some((guard, root, ws_id)) = fs_ctx {
                if let Ok(code_report) =
                    inspect_code_contents(guard, root, ws_id, active_file, trimmed, 6)
                {
                    let code_summary = format_code_contents_summary(&code_report, locale);
                    if !code_summary.is_empty() {
                        out.push_str("\n\n");
                        out.push_str(&code_summary);
                    }
                }
            }
            out
        } else {
            let mode = classify_advisor_mode(trimmed);
            let report = build_advisor_report(&graph, &index);
            format_advisor_reply(&report, locale, mode)
        }
    } else if is_workflow_learn_query(trimmed) {
        let mut out = format_workflow_learn_reply(locale, workspace_files, workflow);
        if let Some((guard, root, ws_id)) = fs_ctx {
            if let Ok(code_report) =
                inspect_code_contents(guard, root, ws_id, active_file, trimmed, 6)
            {
                let code_summary = format_code_contents_summary(&code_report, locale);
                if !code_summary.is_empty() {
                    out.push_str("\n\n");
                    out.push_str(&code_summary);
                }
            }
        }
        out
    } else if is_project_check_or_overview_query(trimmed) {
        let mut out = format_project_summary_reply(locale, active_file, workspace_files, workflow);
        if let Some((guard, root, ws_id)) = fs_ctx {
            if let Ok(code_report) =
                inspect_code_contents(guard, root, ws_id, active_file, trimmed, 6)
            {
                let code_summary = format_code_contents_summary(&code_report, locale);
                if !code_summary.is_empty() {
                    out.push_str("\n\n");
                    out.push_str(&code_summary);
                }
            }
        }
        out
    } else if is_tech_advice_request(trimmed, &lower) {
        build_tech_advice_reply(trimmed, workspace_name, workspace_files, None)
    } else if let Some(answer) = answer_general_coding_question(&lower, locale) {
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::CodingGuidance,
            workspace_name,
            active_file,
            role_label,
            Some(&answer),
        )
    } else if let Some(answer) = answer_howto_question(trimmed, &lower, locale) {
        answer
    } else if let Some((domain_ref, is_github)) = find_domain_or_url_reference(trimmed) {
        let kind_label = if is_github {
            "GitHub repository/website"
        } else {
            "website/domain"
        };
        match locale {
            ReplyLocale::HindiDevanagari => format!(
                "`{domain_ref}` एक {kind_label} संदर्भ है (कोई लोकल सोर्स फ़ाइल नहीं)। इसे इंडेक्स करने के लिए Settings → Training खोलें।"
            ),
            ReplyLocale::Hinglish => format!(
                "`{domain_ref}` ek {kind_label} reference hai (local source file nahi). Ise index karne ke liye Settings → Training kholein."
            ),
            ReplyLocale::English => format!(
                "`{domain_ref}` is a {kind_label} reference, not a local workspace file. To index documentation or a GitHub repo from it, open Settings → Training."
            ),
        }
    } else if let Some((sample, role)) = find_mentioned_file_role(&lower) {
        let rules = compact_rules_summary(sample);
        let mut detail = format!("{} {rules}", role.workflow_hint);
        if let Some((guard, root, ws_id)) = fs_ctx {
            if let Ok(code_report) =
                inspect_code_contents(guard, root, ws_id, Some(sample), trimmed, 4)
            {
                let code_summary = format_code_contents_summary(&code_report, locale);
                if !code_summary.is_empty() {
                    detail.push_str("\n\n");
                    detail.push_str(&code_summary);
                }
            }
        }
        format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::ActiveFileSummary,
            workspace_name,
            Some(sample),
            Some(role.role_label),
            Some(&detail),
        )
    } else if let (Some(path), Some(role)) = (active_file, active_role) {
        if is_explain_prompt(trimmed, &lower) || is_code_logic_query(trimmed, &lower) {
            let rules = compact_rules_summary(path);
            let mut detail = format!("{} {rules}", role.workflow_hint);
            if let Some((guard, root, ws_id)) = fs_ctx {
                if let Ok(code_report) =
                    inspect_code_contents(guard, root, ws_id, Some(path), trimmed, 4)
                {
                    let code_summary = format_code_contents_summary(&code_report, locale);
                    if !code_summary.is_empty() {
                        detail.push_str("\n\n");
                        detail.push_str(&code_summary);
                    }
                }
            }
            format_conversational_reply_with_workspace(
                locale,
                ConversationalKind::ActiveFileSummary,
                workspace_name,
                Some(path),
                Some(role.role_label),
                Some(&detail),
            )
        } else {
            format_conversational_reply_with_workspace(
                locale,
                ConversationalKind::General,
                workspace_name,
                Some(path),
                Some(role.role_label),
                None,
            )
        }
    } else {
        let mut base = format_conversational_reply_with_workspace(
            locale,
            ConversationalKind::General,
            workspace_name,
            None,
            None,
            None,
        );
        if let Some((guard, root, ws_id)) = fs_ctx {
            if is_code_logic_query(trimmed, &lower)
                || lower.contains("inside")
                || lower.contains("how ")
                || lower.contains("xml")
                || lower.contains("kotlin")
                || lower.contains("rust")
                || lower.contains("function")
                || lower.contains("class")
                || lower.contains("symbol")
            {
                if let Ok(code_report) =
                    inspect_code_contents(guard, root, ws_id, active_file, trimmed, 6)
                {
                    let code_summary = format_code_contents_summary(&code_report, locale);
                    if !code_summary.is_empty() {
                        base.push_str("\n\n");
                        base.push_str(&code_summary);
                    }
                }
            }
        }
        base
    };

    sanitize_assistant_reply(&raw)
}

fn answer_howto_question(trimmed: &str, lower: &str, locale: ReplyLocale) -> Option<String> {
    if !is_question_or_howto_prompt(trimmed, lower) {
        return None;
    }

    if lower.contains("video editor")
        || lower.contains("video editing")
        || lower.contains("timeline editor")
        || (lower.contains("video")
            && (lower.contains("edit") || lower.contains("editor") || lower.contains("app")))
        || trimmed.contains("वीडियो एडिटर")
    {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => [
                "एक व्यावहारिक वीडियो एडिटर बनाने के मुख्य चरण:",
                "1. आर्किटेक्चर: मीडिया डिकोड/एनकोड कोर, टाइमलाइन डेटा मॉडल, और हल्की UI लेयर को अलग रखें।",
                "2. कोडेक्स व कंटेनर: FFmpeg/libx264/H.264/H.265, AAC ऑडियो, और MP4/MKV कंटेनरों के लिए डिकोडर-एनकोडर पाइपलाइन जोड़ें।",
                "3. रेंडरिंग पाइपलाइन: प्रीव्यू के लिए कम-रेज़ोल्यूशन प्रॉक्सी फ़्रेम और GPU/Canvas रेंडरिंग इस्तेमाल करें।",
                "4. UI और टाइमलाइन: मल्टी-ट्रैक टाइमलाइन, स्प्लिट/ट्रिम, कीफ़्रेम, और अनडू/रीडू कमांड स्टैक बनाएँ।",
                "5. बिल्ड और टेस्ट: पहले क्लिप इम्पोर्ट -> कट -> MP4 एक्सपोर्ट MVP बनाएँ, फिर A/V सिंक और मेमोरी जाँचें।",
            ]
            .join("\n"),
            ReplyLocale::Hinglish => [
                "Ek practical video editor banane ke core steps:",
                "1. Architecture: Media decode/encode core, timeline state model, aur UI layer ko alag rakhein.",
                "2. Codecs & Containers: FFmpeg ke through H.264/H.265 video, AAC audio, aur MP4/MKV containers handle karein.",
                "3. Rendering Pipeline: Smooth scrubbing ke liye proxy frames aur GPU/Canvas preview pipeline use karein.",
                "4. UI & Timeline: Multi-track timeline, split/trim, drag-drop clips, aur undo/redo command stack banayein.",
                "5. Build & Test: Pehle import -> trim -> export MVP banayein, phir A/V sync aur memory usage test karein.",
            ]
            .join("\n"),
            ReplyLocale::English => [
                "To build a video editor, split the work into five clear layers:",
                "1. Architecture: Separate the media engine, non-destructive timeline state, and UI layer.",
                "2. Codecs & Containers: Use FFmpeg (or platform media APIs) to handle H.264/H.265 + AAC inside MP4/MKV containers.",
                "3. Rendering Pipeline: Decode preview frames off the UI thread, cache proxies, and composite on GPU/Canvas.",
                "4. UI & Timeline: Build a multi-track timeline with playhead scrubbing, split/trim edits, and an undo/redo stack.",
                "5. Build & Test: Ship an MVP (import -> cut -> export MP4) first, then test A/V sync and large-file memory bounds.",
            ]
            .join("\n"),
        });
    }

    if lower.contains("plugin") || lower.contains("extension") || trimmed.contains("प्लगइन") {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => "प्लगइन सिस्टम बनाने के लिए: (1) वर्जन्ड मैनिफेस्ट स्कीमा परिभाषित करें, (2) क्षमता सैंडबॉक्स से पहुँच सीमित रखें, (3) लोड/अनलोग व त्रुटि आइसोलेशन हुक जोड़ें, और (4) सैंपल प्लगइन के साथ कॉन्ट्रैक्ट टेस्ट लिखें।".to_owned(),
            ReplyLocale::Hinglish => "Plugin system banane ke liye: (1) versioned manifest schema define karein, (2) capability sandbox se access limit rakhein, (3) load/unload aur error isolation hooks lagayein, aur (4) sample plugin ke saath contract tests likhein.".to_owned(),
            ReplyLocale::English => "To design a safe plugin system: (1) define a versioned manifest schema with explicit capabilities, (2) load plugins behind a permission sandbox with timeouts, (3) expose a small host API with load/unload hooks, and (4) test with a sample plugin and contract tests.".to_owned(),
        });
    }

    if lower.contains("create")
        || lower.contains("build")
        || lower.contains("make")
        || lower.contains("design")
        || lower.contains("develop")
        || lower.contains("banaye")
        || lower.contains("banaun")
        || lower.contains("banau")
        || lower.contains("banao")
        || trimmed.contains("बनाएं")
        || trimmed.contains("बनाएँ")
    {
        return Some(match locale {
            ReplyLocale::HindiDevanagari => [
                "इसे चरणबद्ध तरीके से बनाने का व्यावहारिक रास्ता:",
                "1. दायरा तय करें: मुख्य MVP प्रवाह और ज़रूरी इनपुट/आउटपुट लिखें।",
                "2. आर्किटेक्चर बाँटें: डेटा/स्टेट मॉडल, कोर लॉजिक, और UI लेयर अलग रखें।",
                "3. छोटा स्लाइस बनाएँ: पहले एक एंड-टू-एंड वर्किंग फ़्लो पूरा करें, फिर अतिरिक्त फ़ीचर जोड़ें।",
                "4. जाँच और सुरक्षा: बाउंड्री चेक, एरर हैंडलिंग, और ऑटोमेटेड टेस्ट जोड़ें।",
            ]
            .join("\n"),
            ReplyLocale::Hinglish => [
                "Ise step-by-step banane ka practical approach:",
                "1. Scope lock karein: core MVP flow aur zaroori inputs/outputs define karein.",
                "2. Architecture split karein: state/data model, core logic, aur UI layer alag rakhein.",
                "3. Vertical slice banayein: pehle ek end-to-end working path ship karein, phir polish karein.",
                "4. Test & safety: error handling, validation, aur automated tests add karein.",
            ]
            .join("\n"),
            ReplyLocale::English => [
                "A practical way to build this step by step:",
                "1. Define the MVP: list the single core user flow and its exact inputs and outputs.",
                "2. Separate layers: keep the data/state model, core domain logic, and UI layer in distinct modules.",
                "3. Ship a vertical slice: get one end-to-end path working first before adding extra features.",
                "4. Build & verify: add validation, clean error handling, and focused tests early.",
            ]
            .join("\n"),
        });
    }

    None
}

/// Concise, practical recommendation/comparison answer tied to the active workspace when loaded.
pub fn build_tech_advice_reply(
    prompt: &str,
    workspace_name: Option<&str>,
    workspace_files: &[String],
    learned_docs_note: Option<&str>,
) -> String {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    let locale = detect_locale(trimmed);

    let ws_context = workspace_name.filter(|w| !w.trim().is_empty()).map(|ws| {
        let has_rust = workspace_files.iter().any(|p| p.ends_with(".rs") || p.ends_with("Cargo.toml"));
        let has_kotlin = workspace_files.iter().any(|p| p.ends_with(".kt") || p.ends_with(".kts") || p.ends_with(".xml"));
        let has_ts = workspace_files.iter().any(|p| p.ends_with(".ts") || p.ends_with(".tsx"));
        let mut detected = Vec::new();
        if has_rust {
            detected.push("Rust");
        }
        if has_kotlin {
            detected.push("Kotlin/Android XML");
        }
        if has_ts {
            detected.push("TypeScript/React");
        }
        if detected.is_empty() {
            format!("Workspace `{ws}` is open.")
        } else {
            format!("Workspace `{ws}` currently uses {}.", detected.join(" + "))
        }
    });

    let is_android_video = (lower.contains("video") || lower.contains("editor") || lower.contains("वीडियो"))
        && (lower.contains("android")
            || lower.contains("mobile")
            || lower.contains("kotlin")
            || lower.contains("ndk")
            || lower.contains("flutter")
            || lower.contains("mediacodec")
            || lower.contains("ऐप")
            || lower.contains("मोबाइल"));

    let mut reply = if is_android_video {
        match locale {
            ReplyLocale::HindiDevanagari => [
                "Android वीडियो एडिटर के लिए व्यावहारिक स्टैक:",
                "- कोर इंजन: कोडेक्स, कंटेनर और रेंडरिंग के लिए **Rust** (सुरक्षित मेमोरी और तेज़ प्रोसेसिंग)।",
                "- UI लेयर: **Kotlin + XML** नेटिव टाइमलाइन और स्मूथ टच अनुभव के लिए।",
                "- ब्रिज: **JNI** के ज़रिए Rust कोर को जोड़ें और हार्डवेयर डिकोड/एनकोड के लिए `MediaCodec` फ़ॉलबैक रखें।",
                "- तुलना: **C++/NDK** भी तेज़ है (FFmpeg के साथ परिपक्व इकोसिस्टम), पर मेमोरी बग का जोखिम अधिक है; **Flutter** तेज़ UI प्रोटोटाइप देता है, पर भारी वीडियो/टाइमलाइन के लिए फिर भी नेटिव ब्रिज चाहिए।",
            ]
            .join("\n"),
            ReplyLocale::Hinglish => [
                "Android video editor ke liye recommended practical stack:",
                "- Core engine: codecs, containers aur rendering ke liye **Rust** (memory-safe aur fast).",
                "- UI layer: native timeline, gestures aur smooth playback ke liye **Kotlin + XML**.",
                "- Bridge: **JNI** bridge se Rust core connect karein, aur hardware decode/encode ke liye `MediaCodec` fallback rakhein.",
                "- Trade-offs: **C++/NDK** mein FFmpeg bindings mature hain par memory-safety bugs ka risk zyada hota hai; **Flutter** se UI jaldi banta hai par heavy timeline/video processing ke liye phir bhi native bridge lagta hai.",
            ]
            .join("\n"),
            ReplyLocale::English => [
                "Recommended stack for an Android video editor:",
                "- Core engine: **Rust** for codecs, containers, and rendering (memory-safe with predictable native speed).",
                "- UI layer: **Kotlin + XML** for responsive native timeline controls and gestures.",
                "- Bridge: **JNI** connecting Kotlin to Rust, with a `MediaCodec` hardware decode/encode fallback.",
                "- Trade-offs: **C++/NDK** has mature FFmpeg bindings but higher memory-bug risk; **Flutter** speeds up UI prototyping but still needs a native bridge for heavy video/timeline work.",
            ]
            .join("\n"),
        }
    } else if lower.contains("video") || lower.contains("editor") {
        match locale {
            ReplyLocale::HindiDevanagari => "वीडियो एडिटर के लिए: मीडिया कोर (कोडेक्स/कंटेनर/रेंडरिंग) **Rust** या **C++** में रखें, और प्लेटफ़ॉर्म के अनुसार नेटिव UI (Android पर **Kotlin + XML** + JNI/`MediaCodec`) जोड़ें।".to_owned(),
            ReplyLocale::Hinglish => "Video editor ke liye: codecs, containers aur rendering core **Rust** (ya C++) mein rakhein, aur UI native layer mein banayein (Android par **Kotlin + XML** + JNI/`MediaCodec` fallback). **Flutter** sirf simple editors ke liye fast hai, heavy timelines ke liye native core best hai.".to_owned(),
            ReplyLocale::English => "For a video editor: keep codecs, containers, and rendering in **Rust** (or C++ for mature FFmpeg bindings), and pair it with a native UI layer (**Kotlin + XML** on Android with JNI and `MediaCodec` fallback). **Flutter** works for lightweight apps, but heavy timeline scrubbing benefits from a native core.".to_owned(),
        }
    } else {
        match locale {
            ReplyLocale::HindiDevanagari => "स्टैक चुनाव के लिए नियम: (1) भारी प्रोसेसिंग/कोडेक्स/डेटा इंजन के लिए **Rust** (या परिपक्व C++ लाइब्रेरी हों तो C++), (2) Android UI के लिए **Kotlin + XML**, (3) डेस्कटॉप/वेब UI के लिए **TypeScript + React**। अपने लक्ष्य प्लेटफ़ॉर्म और मुख्य बाधा (स्पीड, बैटरी, या डेवलपमेंट गति) बताएँ।".to_owned(),
            ReplyLocale::Hinglish => "Tech stack choose karne ka clear rule: (1) heavy compute/codecs/engine ke liye **Rust** (ya C++ agar existing native SDK ho), (2) Android UI ke liye **Kotlin + XML**, (3) web/desktop UI ke liye **TypeScript + React**. Target platform aur priority (speed vs dev time) batayein toh main exact compare de dunga.".to_owned(),
            ReplyLocale::English => "Practical stack choice rule: (1) use **Rust** (or C++ when reusing mature native media SDKs) for performance-critical engines and codecs, (2) **Kotlin + XML** for responsive native Android UI, and (3) **TypeScript + React** for web/desktop UI. Share your target platform and main constraint if you want a head-to-head comparison.".to_owned(),
        }
    };

    if let Some(ctx_line) = ws_context {
        reply.push_str("\n\n");
        reply.push_str(&ctx_line);
    }
    if let Some(docs) = learned_docs_note {
        let d = docs.trim();
        if !d.is_empty() {
            reply.push_str("\n\n");
            reply.push_str(d);
        }
    }
    sanitize_assistant_reply(&reply)
}

/// Reads the persisted training-only internet toggle (defaults to `false`).
pub fn get_training_internet_enabled(guard: &PathGuard, workspace_root: &Path) -> bool {
    load_training_internet_enabled(guard, workspace_root)
}

/// Updates the persisted training-only internet toggle under `PathGuard`.
pub fn set_training_internet_setting(
    guard: &PathGuard,
    workspace_root: &Path,
    enabled: bool,
) -> Result<bool, String> {
    set_training_internet_enabled(guard, workspace_root, enabled)
}

/// Explicit IPC bridge for `Learn Workflow` — enforces the hard offline gate before any fetch.
/// Pasted excerpts always index locally even when `training_internet_enabled` is `false`.
pub fn learn_web_workflow_via_bridge(
    guard: &PathGuard,
    workspace_root: &Path,
    url: &str,
    excerpt: Option<&str>,
) -> WebWorkflowActionReply {
    if let Some(text) = excerpt.filter(|t| !t.trim().is_empty()) {
        return learn_workflow_from_excerpt(guard, workspace_root, url, text);
    }
    match learn_workflow_from_url(guard, workspace_root, url, &OfflineDefaultFetcher) {
        Ok(reply) => reply,
        Err(_) => WebWorkflowActionReply {
            status: WebWorkflowStatus::Offline,
            message: "Turn on Internet for Training to fetch web links, or paste text below to index locally.".to_owned(),
            entry: None,
            entries: WebWorkflowStore::load_or_default(guard, workspace_root).entries,
            training_internet_enabled: load_training_internet_enabled(guard, workspace_root),
        },
    }
}

/// Explicit IPC bridge for `Re-index` — enforces the same hard offline gate.
pub fn reindex_web_workflow_via_bridge(
    guard: &PathGuard,
    workspace_root: &Path,
    url: &str,
) -> WebWorkflowActionReply {
    learn_web_workflow_via_bridge(guard, workspace_root, url, None)
}

/// Explicit IPC bridge for removing a learned web workflow link.
pub fn remove_web_workflow_via_bridge(
    guard: &PathGuard,
    workspace_root: &Path,
    url: &str,
) -> WebWorkflowActionReply {
    remove_web_workflow(guard, workspace_root, url)
}

/// Explicit IPC bridge for topic-based Research & Train.
/// Always enforces `training_internet_enabled` before any outbound search call.
/// Pasted notes index locally even when internet for training is OFF.
pub fn research_web_topic_via_bridge(
    guard: &PathGuard,
    workspace_root: &Path,
    query: &str,
    notes: Option<&str>,
) -> WebWorkflowActionReply {
    if let Some(text) = notes.filter(|t| !t.trim().is_empty()) {
        return learn_topic_from_notes(guard, workspace_root, query, text);
    }
    match research_topic_online(guard, workspace_root, query, &OfflineDefaultFetcher) {
        Ok(reply) => reply,
        Err(_) => WebWorkflowActionReply {
            status: WebWorkflowStatus::Offline,
            message: "Turn on Internet for Training to research topics online, or paste notes below to index locally.".to_owned(),
            entry: None,
            entries: WebWorkflowStore::load_or_default(guard, workspace_root).entries,
            training_internet_enabled: load_training_internet_enabled(guard, workspace_root),
        },
    }
}

/// Explicit IPC bridge for multi-file local snippet ingestion (builds `RepoWorkflowSummary`).
pub fn learn_repo_snippets_via_bridge(
    guard: &PathGuard,
    workspace_root: &Path,
    url: &str,
    snippets: &[RepoFileSnippet],
) -> WebWorkflowActionReply {
    learn_repo_from_snippets(guard, workspace_root, url, snippets)
}

/// Produces a concise, natural conversational reply in Hindi, Hinglish, or English
/// with explicit workspace name, file-role, coding-rules, and project awareness.
pub fn scoped_conversational_reply_with_workspace(
    prompt: &str,
    workspace_name: Option<&str>,
    active_file: Option<&str>,
    language: &str,
    workspace_files: &[String],
) -> String {
    build_scoped_conversational_reply_with_context(
        prompt,
        workspace_name,
        active_file,
        language,
        workspace_files,
        None,
    )
}

/// Produces a concise, natural conversational reply in Hindi, Hinglish, or English
/// with file-role, coding-rules, and folder overview awareness.
pub fn scoped_conversational_reply(
    prompt: &str,
    active_file: Option<&str>,
    language: &str,
    workspace_files: &[String],
) -> String {
    build_scoped_conversational_reply_with_context(
        prompt,
        None,
        active_file,
        language,
        workspace_files,
        None,
    )
}

/// Validates engine state and memory bounds, normalizes Hindi/Hinglish intents,
/// runs plan-first checks, executes workspace actions, and records bounded memory cleanly.
/// Turns "isko fix karo" into a concrete request using the file named last turn.
pub fn resolve_with_last_turn(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
    prompt: &str,
    workspace_files: &[String],
) -> String {
    let session = crate::auto_learning_engine::load_session_context(guard, root);
    let last_from_ledger = MemoryLedger::load(guard, root, workspace)
        .ok()
        .and_then(|m| m.last_prompt().map(str::to_owned));
    let last = last_from_ledger.or(session.last_prompt);
    let Some(last) = last else {
        return prompt.to_owned();
    };
    let target_file = last
        .split_whitespace()
        .find_map(|word| {
            let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '_');
            workspace_files
                .iter()
                .find(|f| *f == word || f.rsplit('/').next() == Some(word))
                .cloned()
        })
        .or_else(|| {
            session
                .last_edited_files
                .first()
                .filter(|f| workspace_files.contains(f))
                .cloned()
        })
        .or_else(|| {
            session
                .active_file
                .filter(|f| workspace_files.contains(f))
        });
    let history = [ShortTermTurn {
        prompt: last,
        intent_kind: session.last_intent.unwrap_or_default(),
        target_file,
        topic: session.last_topic,
    }];
    resolve_follow_up_prompt(prompt, &history)
}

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

    let learned_store = LearnedPatternsStore::load_or_default(guard, workspace_root);
    let typo_corrected = learned_store.apply_typo_corrections(prompt);
    let resolved = resolve_with_last_turn(
        guard,
        workspace_root,
        safe_ws,
        &typo_corrected,
        &workspace_files,
    );
    let stripped = strip_plan_prefix(&resolved);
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

    if matches!(intent, UserIntent::SelfAudit) {
        let mut store = LearnedPatternsStore::load_or_default(guard, workspace_root);
        store.ingest_baseline_store_if_present(guard, workspace_root);
        let web_store = WebWorkflowStore::load_or_default(guard, workspace_root);
        let si_store = SelfImprovementsStore::load_or_default(guard, workspace_root);
        let si_enabled = si_store.self_improvement_enabled;
        let mut reply = format_self_learning_status_with_docs(
            &store,
            locale,
            web_store.entries.len(),
        );
        reply.push_str(&format!(
            "\n- Self-Improve toggle: {}.",
            if si_enabled { "ON (proposals require user Apply/Dismiss)" } else { "OFF (no background passes or auto-proposals)" }
        ));
        if si_enabled {
            if let Some(thinking_summary) = format_concise_thinking_summary(&si_store) {
                reply.push_str("\n\n");
                reply.push_str(&thinking_summary);
            }
        }
        return ChatTurnResponse {
            ok: true,
            reply: sanitize_assistant_reply(&reply),
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    if let UserIntent::Correction {
        wrong_intent,
        expected_intent,
        ..
    } = &intent
    {
        let si_enabled = load_self_improvement_enabled(guard, workspace_root);
        let recorded = if si_enabled {
            record_correction_lesson(guard, workspace_root, prompt, wrong_intent, expected_intent)
                .ok()
                .flatten()
        } else {
            None
        };
        let mut reply = if let Some(prop) = recorded {
            format!(
                "Understood — no files were changed. Recorded a correction lesson and queued a proposal for your review: \"{}\".",
                prop.title
            )
        } else if si_enabled {
            "Understood — no files were changed. Recorded your correction locally for future intent review.".to_owned()
        } else {
            "Understood — no files were changed. Tell me what you'd like explained or done instead (Self-Improve is OFF, so nothing was recorded).".to_owned()
        };
        if si_enabled {
            let si_store = SelfImprovementsStore::load_or_default(guard, workspace_root);
            if let Some(thinking_summary) = format_concise_thinking_summary(&si_store) {
                reply.push_str("\n\n");
                reply.push_str(&thinking_summary);
            }
        }
        return ChatTurnResponse {
            ok: true,
            reply: sanitize_assistant_reply(&reply),
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    if matches!(intent, UserIntent::TechAdvice) {
        let web_store = WebWorkflowStore::load_or_default(guard, workspace_root);
        let matched = web_store.match_for_prompt(prompt, 2);
        let doc_note = format_matching_workflows_note(&matched);
        let reply = build_tech_advice_reply(
            prompt,
            Some(safe_ws),
            &workspace_files,
            doc_note.as_deref(),
        );
        return ChatTurnResponse {
            ok: true,
            reply,
            affected_files: Vec::new(),
            has_diff: false,
        };
    }

    if matches!(intent, UserIntent::AnswerOnly) {
        let web_store = WebWorkflowStore::load_or_default(guard, workspace_root);
        let matched = web_store.match_for_prompt(prompt, 2);
        let p_trimmed = prompt.trim();
        let p_lower = p_trimmed.to_ascii_lowercase();
        let mut reply = if let Some(first) = matched.first() {
            if is_code_logic_query(p_trimmed, &p_lower) {
                sanitize_assistant_reply(&format_code_logic_explanation(first, locale))
            } else {
                sanitize_assistant_reply(&format_learned_workflow_detail(first, locale))
            }
        } else {
            build_scoped_conversational_reply_with_fs(
                prompt,
                Some(safe_ws),
                req.active_file_path.as_deref(),
                language,
                &workspace_files,
                workflow.as_ref(),
                Some((guard, workspace_root, safe_ws)),
            )
        };
        if matched.len() > 1 {
            if let Some(doc_note) = format_matching_workflows_note(&matched[1..]) {
                reply.push_str("\n\n");
                reply.push_str(&doc_note);
                reply = sanitize_assistant_reply(&reply);
            }
        }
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

    let action = match execute_intent(&intent, &exec_ctx, prompt) {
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

    let _ = crate::auto_learning_engine::record_session_turn(
        guard,
        workspace_root,
        prompt,
        &plan.intent_kind,
        req.active_file_path.as_deref(),
        &action.affected_files,
        None,
    );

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
    fn follow_up_reuses_the_file_named_last_turn() {
        use super::resolve_with_last_turn;
        use crate::memory_ledger::MemoryLedger;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
        let guard = PathGuard::new(root.clone(), None);
        let files = vec!["src/main.rs".to_owned()];
        let mut memory = MemoryLedger::load(&guard, &root, "default_ws").unwrap();
        memory.record_turn(&guard, &root, "explain main.rs", "ok");
        memory.save(&guard, &root, "default_ws").unwrap();
        assert_eq!(
            resolve_with_last_turn(&guard, &root, "default_ws", "isko fix karo", &files),
            "fix src/main.rs"
        );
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

    #[test]
    fn project_check_typos_and_hinglish_never_return_static_help_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/demo/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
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

        for prompt in [
            "check",
            "chack",
            "cek",
            "audit",
            "inspect project",
            "scan",
            "verify",
            "build check",
            "project dekho",
            "check this project",
        ] {
            let reply = handle_chat_turn(
                &guard,
                root,
                &ChatTurnRequest {
                    prompt: prompt.into(),
                    active_workspace_id: "demo".into(),
                    active_file_path: Some("src/main.rs".into()),
                    engine_mode: ChatEngineMode::Running,
                    used_ram_mb: 128,
                    max_ram_mb: 512,
                },
            );
            assert!(reply.ok, "prompt '{prompt}' failed");
            assert!(
                !reply.reply.contains("Ask me to inspect or edit a file"),
                "prompt '{prompt}' returned static help fallback: {}",
                reply.reply
            );
            assert!(
                reply.reply.contains("2 file") || reply.reply.contains("2 files"),
                "prompt '{prompt}' missing file count: {}",
                reply.reply
            );
            assert!(
                reply.reply.contains("rust"),
                "prompt '{prompt}' missing main language: {}",
                reply.reply
            );
            assert!(
                reply.reply.contains("src/main.rs"),
                "prompt '{prompt}' missing active open file: {}",
                reply.reply
            );
        }

        let fallback = scoped_conversational_reply(
            "check this project",
            Some("local_paths/workspaces/demo/src/main.rs"),
            "rust",
            &["Cargo.toml".into(), "src/main.rs".into()],
        );
        assert!(!fallback.contains("Ask me to inspect or edit a file"));
        assert!(fallback.contains("2 files"));
        assert!(fallback.contains("src/main.rs"));
    }

    #[test]
    fn learns_workflow_and_reports_compile_diagnostics_cleanly() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/demo/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/demo/app_ui_windows/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/Cargo.toml"),
            "[package]\nname=\"demo\"\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/package.json"),
            r#"{"name":"demo","scripts":{"build":"vite build"}}"#,
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/src/main.rs"),
            "mod missing_mod;\nfn main() {\n  // TODO: wire handler\n}\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/app_ui_windows/src/App.tsx"),
            "export function App() { return (<div>ok</div>; }\n",
        )
        .unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        for prompt in [
            "learn this project workflow",
            "understand workflow",
            "project structure",
            "how is this project built",
            "workflow samjho",
            "project ka workflow",
        ] {
            let reply = handle_chat_turn(
                &guard,
                root,
                &ChatTurnRequest {
                    prompt: prompt.into(),
                    active_workspace_id: "demo".into(),
                    active_file_path: None,
                    engine_mode: ChatEngineMode::Running,
                    used_ram_mb: 128,
                    max_ram_mb: 512,
                },
            );
            assert!(reply.ok, "workflow prompt '{prompt}' failed");
            assert!(!reply.reply.contains("Ask me to inspect or edit a file"));
            assert!(reply.reply.contains("Cargo.toml"));
            assert!(reply.reply.contains("package.json"));
        }

        for prompt in ["compile", "build errors", "unresolved", "errors batao"] {
            let reply = handle_chat_turn(
                &guard,
                root,
                &ChatTurnRequest {
                    prompt: prompt.into(),
                    active_workspace_id: "demo".into(),
                    active_file_path: None,
                    engine_mode: ChatEngineMode::Running,
                    used_ram_mb: 128,
                    max_ram_mb: 512,
                },
            );
            assert!(reply.ok, "compile prompt '{prompt}' failed");
            assert!(reply.reply.contains("Errors:") && reply.reply.contains("Unresolved:"));
            assert!(reply.reply.contains("App.tsx"));
            assert!(reply.reply.contains("missing_mod"));
        }
    }

    #[test]
    fn explains_video_editor_purpose_first_across_hinglish_english_and_hindi() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/vid/crates/codecs")).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/vid/crates/timeline")).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/vid/crates/render")).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/vid/android/jni")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();

        fs::write(
            root.join("local_paths/workspaces/vid/Cargo.toml"),
            "[workspace]\nmembers=[\"crates/codecs\",\"crates/timeline\",\"crates/render\"]\n[dependencies]\nwgpu=\"0.20\"\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/vid/README.md"),
            "# NovaCut Studio\nHardware-accelerated multi-track video editing engine.\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/vid/crates/codecs/demux_mp4.rs"),
            "pub fn demux() {}\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/vid/crates/timeline/track_audio.rs"),
            "pub fn mix() {}\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/vid/crates/render/gpu_compositor.rs"),
            "pub fn draw() {}\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/vid/android/jni/mediacodec_bridge.kt"),
            "class MediaCodecBridge {}\n",
        )
        .unwrap();

        let guard = PathGuard::new(root.to_path_buf(), None);

        let hinglish = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "is project mein kya karte hain".into(),
                active_workspace_id: "vid".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(hinglish.ok);
        assert!(hinglish.reply.to_ascii_lowercase().contains("video editing"));
        assert!(hinglish.reply.contains("Subsystems:"));
        assert!(hinglish.reply.contains("MediaCodec"));

        let english = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "what does this project do".into(),
                active_workspace_id: "vid".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(english.ok);
        assert!(english.reply.starts_with("This project"));
        assert!(english.reply.to_ascii_lowercase().contains("video editing"));
        assert!(english.reply.contains("Data flow:"));

        let hindi = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "इस प्रोजेक्ट में क्या करते हैं".into(),
                active_workspace_id: "vid".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(hindi.ok);
        assert!(hindi.reply.contains("वीडियो एडिटिंग"));
    }

    #[test]
    fn basic_chat_layers_and_project_knowledge_never_return_static_help_except_on_slash_help() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/empty_ws")).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/novacut/crates/codecs")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
        fs::write(
            root.join("local_paths/workspaces/novacut/Cargo.toml"),
            "[package]\nname=\"novacut\"\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/novacut/crates/codecs/timeline.rs"),
            "pub fn cut() {}\n",
        )
        .unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        // Loaded workspace basic chat prompts never trigger static help fallback
        for prompt in [
            "hi",
            "hello",
            "namaste",
            "kya haal",
            "who are you",
            "what can you do",
            "tum kya kar sakte ho",
            "ok",
            "thanks",
            "haan",
            "theek hai",
            "samajh gaya",
            "how does async work in rust?",
            "tell me something unclear xyzabc",
        ] {
            let res = handle_chat_turn(
                &guard,
                root,
                &ChatTurnRequest {
                    prompt: prompt.into(),
                    active_workspace_id: "novacut".into(),
                    active_file_path: None,
                    engine_mode: ChatEngineMode::Running,
                    used_ram_mb: 128,
                    max_ram_mb: 512,
                },
            );
            assert!(res.ok, "prompt '{prompt}' failed");
            assert!(
                !res.reply.contains("Ask me to inspect or edit a file"),
                "prompt '{prompt}' leaked static help fallback: {}",
                res.reply
            );
        }

        // Greeting includes active workspace name
        let greet = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "hi".into(),
                active_workspace_id: "novacut".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(greet.reply.contains("novacut"));

        // Loaded project-knowledge prompts summarize domain purpose
        for prompt in [
            "do you know anything about this project",
            "is project ke baare mein kya pata hai",
            "what is this",
        ] {
            let res = handle_chat_turn(
                &guard,
                root,
                &ChatTurnRequest {
                    prompt: prompt.into(),
                    active_workspace_id: "novacut".into(),
                    active_file_path: None,
                    engine_mode: ChatEngineMode::Running,
                    used_ram_mb: 128,
                    max_ram_mb: 512,
                },
            );
            assert!(res.ok);
            assert!(res.reply.to_ascii_lowercase().contains("video editing"));
        }

        // Empty workspace gives clear notice that no folder/files are loaded
        let empty_know = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "do you know anything about this project".into(),
                active_workspace_id: "empty_ws".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(empty_know.ok);
        assert!(empty_know.reply.contains("No project folder"));

        // Explicit /help IS allowed to show the example guidance
        let help = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "/help".into(),
                active_workspace_id: "novacut".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(help.ok);
        assert!(help.reply.contains("Ask me to inspect or edit a file"));
    }

    #[test]
    fn phase30_advisor_deep_explain_and_search_disambiguation_work_end_to_end() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/novacut/crates/codecs/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/novacut/crates/timeline/src"))
            .unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/novacut/crates/render/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces/empty_ws")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();

        fs::write(
            root.join("local_paths/workspaces/novacut/Cargo.toml"),
            "[workspace]\nmembers = [\"crates/codecs\", \"crates/timeline\", \"crates/render\"]\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/novacut/crates/codecs/Cargo.toml"),
            "[package]\nname = \"novacut-codecs\"\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/novacut/crates/codecs/src/lib.rs"),
            "pub fn decode_frame() {\n    // TODO: support AV1 hardware decode\n}\npub fn mux_mp4() {}\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/novacut/crates/timeline/src/stub.rs"),
            "pub fn sync_error_state() { /* error literal */ }\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/novacut/crates/render/src/wgpu_pass.rs"),
            "mod missing_shader_pass;\npub fn render_frame() {\n    unimplemented!()\n}\n",
        )
        .unwrap();

        let guard = PathGuard::new(root.to_path_buf(), None);

        // 1. Open-ended improve & brainstorm prompts produce two clearly separated sections with evidence + domain ideas
        for prompt in [
            "How can I improve this project?",
            "What can I add?",
            "Next features?",
            "Is project mein kya sudhar karein?",
            "Kya add kar sakta hoon?",
            "Ideas do",
        ] {
            let res = handle_chat_turn(
                &guard,
                root,
                &ChatTurnRequest {
                    prompt: prompt.into(),
                    active_workspace_id: "novacut".into(),
                    active_file_path: None,
                    engine_mode: ChatEngineMode::Running,
                    used_ram_mb: 128,
                    max_ram_mb: 512,
                },
            );
            assert!(res.ok, "prompt '{prompt}' failed: {}", res.reply);
            assert!(
                res.reply.contains("Real Code Health"),
                "missing section 1 for '{prompt}': {}",
                res.reply
            );
            assert!(
                res.reply.contains("Ideas"),
                "missing section 2 for '{prompt}': {}",
                res.reply
            );
            assert!(
                res.reply.contains("crates/codecs/src/lib.rs:2")
                    || res.reply.contains("crates/render/src/wgpu_pass.rs:3"),
                "missing concrete file:line evidence for '{prompt}': {}",
                res.reply
            );
            assert!(
                !res.reply.contains("Ask me to inspect or edit a file")
                    && !res.reply.contains("Workspace novacut is active"),
                "prompt '{prompt}' fell back to generic help: {}",
                res.reply
            );
        }

        // 2. Deep explain / architecture summarizes RepoGraph + SymbolIndex
        let deep = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "deep explain".into(),
                active_workspace_id: "novacut".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(deep.ok);
        assert!(deep.reply.contains("novacut-codecs"));
        assert!(deep.reply.contains("video-editor"));

        // 3. Unquoted "find errors" / "bugs nikalo" -> CompileDiagnostics, quoted 'find "error"' -> literal SearchCode
        for diag_prompt in ["find errors", "errors dhoondo", "bugs nikalo", "find issues"] {
            let res = handle_chat_turn(
                &guard,
                root,
                &ChatTurnRequest {
                    prompt: diag_prompt.into(),
                    active_workspace_id: "novacut".into(),
                    active_file_path: None,
                    engine_mode: ChatEngineMode::Running,
                    used_ram_mb: 128,
                    max_ram_mb: 512,
                },
            );
            assert!(res.ok);
            assert!(
                res.reply.contains("Unresolved:") || res.reply.contains("Compile scan"),
                "'{diag_prompt}' did not run diagnostics: {}",
                res.reply
            );
            assert!(res.reply.contains("missing_shader_pass"));
        }

        let literal = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "find \"error\"".into(),
                active_workspace_id: "novacut".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(literal.ok);
        assert!(literal.reply.contains("Found") && literal.reply.contains("error"));

        // 4. Empty workspace never returns "Workspace empty_ws is active..."
        let empty_improve = handle_chat_turn(
            &guard,
            root,
            &ChatTurnRequest {
                prompt: "How can I improve this project?".into(),
                active_workspace_id: "empty_ws".into(),
                active_file_path: None,
                engine_mode: ChatEngineMode::Running,
                used_ram_mb: 128,
                max_ram_mb: 512,
            },
        );
        assert!(empty_improve.ok);
        assert!(empty_improve.reply.contains("0 files"));
        assert!(!empty_improve.reply.contains("Workspace empty_ws is active"));
    }
}
