//! Phase 27 — Deterministic intent router mapping natural-language chat prompts
//! and slash commands to bounded, PathGuard-verified workspace actions.

use crate::edit_plan::{is_project_relative, managed_workspace};
use crate::path_guard::{normalize_key, PathGuard};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserIntent {
    AnswerOnly,
    ReadFile(String),
    SearchCode(String),
    CreateFile { path: String, goal: String },
    CreateFromLearnedRepo { query: String },
    MirrorLearnedRepo { query: String },
    EditSingleFile { path: String, instruction: String },
    EditBatch { goal: String },
    CheckSummary,
    CompileDiagnostics,
    LearnWorkflow,
    ImproveProject,
    IdeaBrainstorm,
    DeepExplain,
    SelfAudit,
    TechAdvice,
    ResearchTopic {
        query: String,
        prefer_github: bool,
    },
    Correction {
        wrong_intent: String,
        expected_intent: String,
        instruction: String,
    },
}

/// Short-term rolling context entry (last 3–5 turns) for resolving follow-ups
/// like `"isko fix karo"`, `"aur add karo"`, or `"same pattern yahan lagao"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortTermTurn {
    pub prompt: String,
    pub intent_kind: String,
    pub target_file: Option<String>,
    pub topic: Option<String>,
}

const MAX_SHORT_TERM_TURNS: usize = 5;

pub fn push_short_term_turn(history: &mut Vec<ShortTermTurn>, turn: ShortTermTurn) {
    history.push(turn);
    if history.len() > MAX_SHORT_TERM_TURNS {
        let drop_count = history.len() - MAX_SHORT_TERM_TURNS;
        history.drain(0..drop_count);
    }
}

/// Resolves concise Hinglish/English follow-up references using recent turn history.
pub fn resolve_follow_up_prompt(prompt: &str, history: &[ShortTermTurn]) -> String {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    let Some(last) = history.last() else {
        return trimmed.to_owned();
    };
    let is_fix_followup = [
        "isko fix karo",
        "isse fix karo",
        "isey fix karo",
        "fix it",
        "fix this",
        "isko theek karo",
        "isko sudharo",
    ]
    .iter()
    .any(|p| lower.contains(p));
    if is_fix_followup {
        if let Some(target) = &last.target_file {
            return format!("fix {target}");
        }
    }
    let is_more_followup = [
        "aur add karo",
        "or add karo",
        "more ideas",
        "aur ideas",
        "aur batao",
        "add more",
    ]
    .iter()
    .any(|p| lower.contains(p));
    if is_more_followup && (last.intent_kind == "idea_brainstorm" || last.intent_kind == "improve_project") {
        return "suggest new features".to_owned();
    }
    let is_same_pattern = [
        "same pattern yahan lagao",
        "same pattern here",
        "yahi pattern lagao",
        "apply same pattern",
    ]
    .iter()
    .any(|p| lower.contains(p));
    if is_same_pattern {
        if let Some(topic) = &last.topic {
            return format!("copy same workflow from {topic}");
        }
    }
    trimmed.to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentReject {
    EmptyPrompt,
    PathBlocked(String),
    MissingTarget(String),
}

impl IntentReject {
    pub fn user_message(&self) -> String {
        match self {
            Self::EmptyPrompt => "Enter a message before sending.".to_owned(),
            Self::PathBlocked(msg) | Self::MissingTarget(msg) => msg.clone(),
        }
    }
}

pub struct IntentContext<'a> {
    pub guard: &'a PathGuard,
    pub workspace_root: Option<&'a Path>,
    pub workspace_id: &'a str,
    pub active_file: Option<&'a str>,
    pub workspace_files: &'a [String],
}

const KNOWN_EXTENSIONS: &[&str] = &[
    ".rs", ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs", ".kt", ".kts", ".java",
    ".cpp", ".cc", ".cxx", ".c", ".h", ".hpp", ".json", ".toml", ".md", ".txt", ".css", ".xml",
    ".yaml", ".yml",
];

const BLOCKED_COMPONENTS: &[&str] = &[
    ".env",
    ".git",
    "restricted_paths.json",
    "restricted_paths.override.json",
    "workspaces_registry.json",
    "plugins_registry.json",
];

const BLOCKED_AREAS: &[&str] = &[
    "local_paths/backups",
    "local_paths/batch_plans",
    "local_paths/chat_memory",
    "local_paths/journal",
    "local_paths/logs",
    "local_paths/models",
    "local_paths/mounts",
    "local_paths/plugins",
    "local_paths/quarantine",
    "local_paths/release_gates",
    "local_paths/rom_cache",
    "local_paths/terminals",
];

fn clean_token(raw: &str) -> &str {
    raw.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>' | '?' | '!'
        )
    })
    .trim_end_matches('.')
}

fn is_domain_or_url_token(raw: &str) -> bool {
    let token = clean_token(raw);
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

fn has_strict_extension_token(lower_prompt: &str, ext: &str) -> bool {
    lower_prompt.split_whitespace().any(|raw| {
        let tok = clean_token(raw);
        if tok.is_empty() || is_domain_or_url_token(tok) {
            return false;
        }
        tok.len() > ext.len() && tok.to_ascii_lowercase().ends_with(ext)
    })
}

fn looks_like_path(token: &str) -> bool {
    if token.is_empty() || token.len() > 240 || token.contains("://") || is_domain_or_url_token(token) {
        return false;
    }
    let lower = token.to_ascii_lowercase();
    if token.contains('/')
        || token.contains('\\')
        || token.starts_with("..")
        || token.starts_with('.')
            && (lower == ".env" || lower.starts_with(".env.") || lower.starts_with(".git"))
    {
        return true;
    }
    KNOWN_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

fn strip_workspace_prefix<'a>(raw: &'a str, workspace_id: &str) -> &'a str {
    let normalized = raw.trim();
    let expected = format!("local_paths/workspaces/{workspace_id}/");
    if let Some(rest) = normalized.strip_prefix(&expected) {
        rest
    } else {
        normalized
    }
}

fn has_blocked_marker(raw: &str) -> bool {
    let unix = raw.trim().replace('\\', "/");
    let lower = unix.to_ascii_lowercase();
    if lower.is_empty()
        || lower.contains('\0')
        || lower.starts_with('/')
        || lower.split('/').any(|part| part == ".." || part == ".")
        || (unix.len() >= 2 && unix.as_bytes()[1] == b':')
    {
        return true;
    }
    if unix.split('/').any(|part| {
        let p = part.to_ascii_lowercase();
        BLOCKED_COMPONENTS.contains(&p.as_str()) || p.starts_with(".env.")
    }) {
        return true;
    }
    BLOCKED_AREAS
        .iter()
        .any(|area| lower == *area || lower.starts_with(&format!("{area}/")) || lower.contains(&format!("/{area}")))
}

/// Validates and canonicalizes a candidate target path against `PathGuard` and `restricted_paths`.
pub fn validate_target_path(
    ctx: &IntentContext<'_>,
    raw_target: &str,
    allow_read_metadata: bool,
) -> Result<String, IntentReject> {
    let trimmed = clean_token(raw_target).replace('\\', "/");
    if trimmed.is_empty() {
        return Err(IntentReject::MissingTarget(
            "Specify a file inside the active workspace.".to_owned(),
        ));
    }

    if has_blocked_marker(&trimmed) {
        return Err(IntentReject::PathBlocked(
            "That path is restricted and cannot be accessed.".to_owned(),
        ));
    }

    // Check raw path directly against PathGuard first (catches absolute or custom restricted rules).
    if !ctx.guard.check_path(&trimmed).allowed {
        return Err(IntentReject::PathBlocked(
            "That path is blocked by workspace security policy.".to_owned(),
        ));
    }

    let relative = strip_workspace_prefix(&trimmed, ctx.workspace_id).to_owned();
    if has_blocked_marker(&relative) {
        return Err(IntentReject::PathBlocked(
            "That path is restricted and cannot be accessed.".to_owned(),
        ));
    }

    if !allow_read_metadata && !is_project_relative(&relative) {
        return Err(IntentReject::PathBlocked(
            "That path is restricted or outside the editable workspace.".to_owned(),
        ));
    }

    let scoped = if ctx.workspace_id.trim().is_empty() {
        relative.clone()
    } else {
        format!("local_paths/workspaces/{}/{}", ctx.workspace_id.trim(), relative)
    };
    if !ctx.guard.check_path(&scoped).allowed {
        return Err(IntentReject::PathBlocked(
            "That path is blocked by workspace security policy.".to_owned(),
        ));
    }

    // Check workspace restricted_paths.override.json if workspace root is available on disk.
    if let Some(root) = ctx.workspace_root {
        if let Ok(managed) = managed_workspace(ctx.guard, root, ctx.workspace_id) {
            let override_file = managed.join("restricted_paths.override.json");
            if let Ok(raw_override) = std::fs::read_to_string(&override_file) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_override) {
                    if let Some(items) = val["additional_restricted_paths"].as_array() {
                        let cand_key = normalize_key(&relative);
                        let scoped_key = normalize_key(&scoped);
                        for item in items.iter().filter_map(|v| v.as_str()) {
                            let rule_key = normalize_key(item.trim());
                            if !rule_key.is_empty()
                                && (cand_key == rule_key
                                    || cand_key.starts_with(&format!("{rule_key}/"))
                                    || scoped_key == rule_key
                                    || scoped_key.starts_with(&format!("{rule_key}/")))
                            {
                                return Err(IntentReject::PathBlocked(
                                    "That file is blocked by workspace override rules.".to_owned(),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(relative)
}

fn match_workspace_file(token: &str, workspace_files: &[String]) -> Option<String> {
    let key = normalize_key(token);
    if let Some(exact) = workspace_files
        .iter()
        .find(|f| normalize_key(f) == key)
    {
        return Some(exact.clone());
    }
    let matches: Vec<&String> = workspace_files
        .iter()
        .filter(|f| {
            f.rsplit(['/', '\\'])
                .next()
                .is_some_and(|base| normalize_key(base) == key)
        })
        .collect();
    if matches.len() == 1 {
        Some(matches[0].clone())
    } else {
        None
    }
}

fn extract_path_candidates(prompt: &str, ctx: &IntentContext<'_>) -> Vec<String> {
    let mut found = Vec::new();
    for raw in prompt.split_whitespace() {
        let tok = clean_token(raw);
        if tok.is_empty() {
            continue;
        }
        if let Some(ws_match) = match_workspace_file(tok, ctx.workspace_files) {
            if !found.contains(&ws_match) {
                found.push(ws_match);
            }
            continue;
        }
        if looks_like_path(tok) {
            let owned = tok.to_owned();
            if !found.contains(&owned) {
                found.push(owned);
            }
        }
    }
    found
}

fn active_relative_file(ctx: &IntentContext<'_>) -> Result<Option<String>, IntentReject> {
    let Some(raw) = ctx.active_file.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    validate_target_path(ctx, raw, false).map(Some)
}

fn contains_word_phrase(lower: &str, phrase: &str) -> bool {
    if phrase.contains(' ') {
        return lower.contains(phrase);
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|word| word == phrase)
}

/// Question-First Guard: prevents how-to, advice, or question prompts from triggering
/// `CreateFile` or workspace mutations even if they mention `create`, `make`, `new`, or `banao`.
pub fn is_question_or_howto_prompt(trimmed: &str, lower: &str) -> bool {
    let trimmed = trimmed.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return false;
    }
    if trimmed.ends_with('?') || trimmed.ends_with('？') {
        return true;
    }

    let starts_with_question = [
        "how ",
        "how's ",
        "what ",
        "what's ",
        "whats ",
        "why ",
        "when ",
        "where ",
        "which ",
        "who ",
        "can i ",
        "can we ",
        "could i ",
        "could we ",
        "should i ",
        "would you ",
        "kaise ",
        "kya ",
        "kyu ",
        "kyon ",
        "guide ",
        "steps ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix));

    if starts_with_question {
        return true;
    }

    let question_words = [
        "how", "what", "why", "kaise", "kya", "kyu", "kyon", "batao", "batayein", "bataiye",
        "guide", "steps", "tarika", "tareeka",
    ];
    let question_phrases = [
        "how can i",
        "how i can",
        "how i cane",
        "how do i",
        "how does",
        "how to",
        "step by step",
        "steps to",
        "steps for",
    ];
    let hindi_markers = ["कैसे", "क्या", "क्यों", "बताओ", "बताइए", "गाइड", "तरीका"];

    question_phrases.iter().any(|p| lower.contains(p))
        || question_words.iter().any(|w| contains_word_phrase(lower, w))
        || hindi_markers.iter().any(|h| trimmed.contains(h))
}

/// Matches language/stack/architecture recommendation and comparison prompts
/// so they never fall back to generic clarification text.
pub fn is_tech_advice_request(trimmed: &str, lower: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    let phrases = [
        "konsi language",
        "kaunsi language",
        "kaun si language",
        "kon si language",
        "which language",
        "best language",
        "what language",
        "which stack",
        "best stack",
        "tech stack",
        "architecture choice",
        "which framework",
        "best framework",
        "recommend",
        "compare ",
        "comparison",
        "trade-off",
        "tradeoff",
        "कौनसी भाषा",
        "कौन सी भाषा",
        "बेहतर भाषा",
    ];
    if phrases.iter().any(|p| lower.contains(p) || trimmed.contains(p)) {
        return true;
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| matches!(*w, "vs" | "versus" | "stack" | "compare"))
}

fn is_self_audit_request(trimmed: &str, lower: &str) -> bool {
    if is_quoted_or_word_literal_search(trimmed, lower) {
        return false;
    }
    [
        "how do you improve yourself",
        "how can you improve yourself",
        "how do you self learn",
        "how do you self-learn",
        "how does self learning work",
        "how does self-learning work",
        "how do you learn",
        "self learning status",
        "self-learning status",
        "self improvement status",
        "self-improvement status",
        "self learning",
        "self-learning",
        "self improvement loop",
        "self-improvement loop",
        "apne aap ko kaise sudharte",
        "khud ko kaise improve",
        "khud kaise seekhte",
        "self learning batao",
    ]
    .iter()
    .any(|p| contains_word_phrase(lower, p))
        || [
            "सेल्फ़ लर्निंग",
            "सेल्फ लर्निंग",
            "खुद को कैसे सुधारते",
            "स्वयं को कैसे सुधार",
        ]
        .iter()
        .any(|p| trimmed.contains(p))
}

fn is_workflow_learn_request(
    trimmed: &str,
    lower: &str,
    validated_paths: &[String],
) -> bool {
    if is_create_request_with_paths(trimmed, lower, validated_paths)
        || (is_single_edit_request(lower) && !is_question_or_howto_prompt(trimmed, lower))
        || is_search_request(lower)
    {
        return false;
    }
    let trimmed_clean = lower.trim_end_matches(|c: char| matches!(c, '?' | '!' | '.')).trim();
    if validated_paths.is_empty()
        && matches!(
            trimmed_clean,
            "what is this" | "what's this" | "whats this" | "yeh kya hai" | "ye kya hai"
        )
        || matches!(
            trimmed.trim_end_matches(|c: char| matches!(c, '।' | '?' | '!' | '.')).trim(),
            "यह क्या है"
        )
    {
        return true;
    }
    let explicit_phrase = [
        "learn this project workflow",
        "learn project workflow",
        "learn the project workflow",
        "learn this workflow",
        "learn the workflow",
        "learn workflow",
        "understand workflow",
        "understand this workflow",
        "understand the workflow",
        "understand project workflow",
        "understand this project workflow",
        "understand this project",
        "understand the project",
        "understand project",
        "project structure",
        "workspace structure",
        "folder structure",
        "repo structure",
        "how is this project built",
        "how this project is built",
        "how is the project built",
        "how does this project build",
        "how is this workspace built",
        "what does this project do",
        "what does the project do",
        "what does this codebase do",
        "what does this repo do",
        "what does this workspace do",
        "what does this app do",
        "what is this project",
        "what is this folder",
        "what is this workspace",
        "what is this repo",
        "what is this codebase",
        "what is this app",
        "what kind of project is this",
        "what type of project is this",
        "do you know anything about this project",
        "do you know anything about the project",
        "do you know about this project",
        "what do you know about this project",
        "what do you know about the project",
        "tell me about this project",
        "tell me about this folder",
        "purpose of this project",
        "project purpose",
        "project domain",
        "about this project",
        "explain this project",
        "explain the project",
        "explain project",
        "project workflow",
        "workflow overview",
        "workflow samjho",
        "project ka workflow",
        "folder ka workflow",
        "project samjho",
        "folder samjho",
        "video editor samjho",
        "is project mein kya karte",
        "is project me kya karte",
        "iss project mein kya karte",
        "iss project me kya karte",
        "project mein kya karte",
        "project me kya karte",
        "is project ke baare mein kya pata",
        "iss project ke baare mein kya pata",
        "is project ke baare me kya pata",
        "is project ke baare mein",
        "iss project ke baare mein",
        "is project ka kaam",
        "project ka kaam",
        "kya karte hain",
        "kya karta hai",
    ]
    .iter()
    .any(|p| contains_word_phrase(lower, p))
        || [
            "वर्कफ़्लो समझो",
            "वर्कफ्लो समझो",
            "प्रोजेक्ट का वर्कफ़्लो",
            "प्रोजेक्ट का वर्कफ्लो",
            "प्रोजेक्ट स्ट्रक्चर",
            "इस प्रोजेक्ट में क्या करते हैं",
            "इस प्रोजेक्ट के बारे में क्या पता है",
            "इस प्रोजेक्ट के बारे में",
            "यह प्रोजेक्ट क्या करता है",
            "प्रोजेक्ट समझो",
            "प्रोजेक्ट का काम क्या है",
        ]
        .iter()
        .any(|p| trimmed.contains(p));

    if explicit_phrase {
        return true;
    }

    if validated_paths.is_empty()
        && contains_word_phrase(lower, "samjho")
        && [
            "project",
            "folder",
            "workspace",
            "repo",
            "codebase",
            "editor",
            "video",
            "engine",
            "app",
        ]
        .iter()
        .any(|n| contains_word_phrase(lower, n))
    {
        return true;
    }

    contains_word_phrase(lower, "workflow")
        && ["learn", "understand", "explain", "show", "describe", "how"]
            .iter()
            .any(|v| contains_word_phrase(lower, v))
}

fn is_quoted_or_word_literal_search(trimmed: &str, lower: &str) -> bool {
    if ["/search ", "/find ", "/grep "]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        return true;
    }

    for verb in [
        "search for ",
        "search ",
        "find all references to ",
        "find references to ",
        "find ",
        "grep ",
        "locate ",
    ] {
        if let Some(pos) = lower.find(verb) {
            let tail = trimmed[pos + verb.len()..].trim_start();
            let tail_lower = lower[pos + verb.len()..].trim_start();
            if tail.starts_with('"')
                || tail.starts_with('\'')
                || tail.starts_with('`')
                || tail_lower.starts_with("word ")
                || tail_lower.starts_with("literal ")
                || tail_lower.starts_with("text ")
                || tail_lower.starts_with("string ")
            {
                return true;
            }
        }
    }
    false
}

/// Detects explicit commands to mirror a learned GitHub repo's real folder tree,
/// filenames, and cached source code into the active workspace.
pub fn is_mirror_learned_repo_request(trimmed: &str, lower: &str) -> bool {
    if trimmed.is_empty() || lower.starts_with('/') {
        return false;
    }
    if is_question_or_howto_prompt(trimmed, lower) {
        return false;
    }
    if [
        "copy same workflow",
        "create same here",
        "mirror repo",
        "mirror learned repo",
        "mirror github",
        "same folder files and codes",
        "same folder files and code",
        "same folder files",
        "same files and codes",
        "same files and code",
        "same folder and files",
        "copy same repo",
        "create same repo",
        "clone same",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    let has_action_verb = ["copy", "create", "mirror", "clone", "recreate"]
        .iter()
        .any(|v| contains_word_phrase(lower, v));
    let has_same = contains_word_phrase(lower, "same") || contains_word_phrase(lower, "exact");
    let has_target = [
        "workflow",
        "repo",
        "repository",
        "folder",
        "folders",
        "file",
        "files",
        "code",
        "codes",
    ]
    .iter()
    .any(|t| contains_word_phrase(lower, t));
    has_action_verb && has_same && has_target
}

pub fn is_repo_scaffold_create_request(trimmed: &str, lower: &str) -> bool {
    if is_mirror_learned_repo_request(trimmed, lower) {
        return true;
    }
    if trimmed.is_empty() || lower.starts_with('/') {
        return false;
    }
    if is_question_or_howto_prompt(trimmed, lower) {
        return false;
    }
    if [
        "create same ",
        "create files from ",
        "create file from ",
        "copy files from ",
        "copy same ",
        "scaffold from ",
        "scaffold ",
        "jaisi file",
        "jaisi files",
        "ki file banao",
        "ki files banao",
        "ka file banao",
        "ke files banao",
        "same file banao",
        "same files banao",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    let has_create_verb = ["create", "make", "generate", "scaffold", "banao"]
        .iter()
        .any(|v| contains_word_phrase(lower, v));
    let has_file_word = ["file", "files", "code", "project"]
        .iter()
        .any(|w| contains_word_phrase(lower, w));
    let has_here_or_same = contains_word_phrase(lower, "same")
        || contains_word_phrase(lower, "here")
        || contains_word_phrase(lower, "yahan")
        || contains_word_phrase(lower, "yaha");
    has_create_verb && has_file_word && has_here_or_same
}

pub fn is_named_workflow_query(trimmed: &str, lower: &str) -> bool {
    if trimmed.is_empty() || lower.starts_with('/') {
        return false;
    }
    if is_strict_create_request(trimmed, lower, &[]) || is_repo_scaffold_create_request(trimmed, lower) {
        return false;
    }
    if lower.contains("tell me about yourself")
        || lower.contains("tell me about this project")
        || lower.contains("tell me about this folder")
        // "the project's workflow" is the general overview, not a named one
        || ["project ka workflow", "project ke workflow", "project ki workflow"]
            .iter()
            .any(|p| lower.contains(p))
    {
        return false;
    }
    if crate::web_workflow_trainer::is_code_logic_query(trimmed, lower) {
        return true;
    }
    let has_phrase = [
        "tell me about ",
        "ke baare mein",
        "ke baare me",
        "ke bare mein",
        "ke bare me",
        "ka workflow",
        "ke workflow",
        "ki workflow",
        "workflow samjhao",
        "workflow batao",
        "workflow batayein",
        "ko samjhao",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || ["के बारे में बताओ", "का वर्कफ़्लो", "का वर्कफ्लो", "को समझाओ"]
            .iter()
            .any(|p| trimmed.contains(p));
    if has_phrase {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("explain ") {
        let target = rest.trim();
        if target.len() >= 3 && !matches!(target, "this" | "it" | "this file" | "this project") {
            return true;
        }
    }
    false
}

fn is_deep_explain_request(trimmed: &str, lower: &str) -> bool {
    if is_create_request(lower)
        || is_repo_scaffold_create_request(trimmed, lower)
        || is_quoted_or_word_literal_search(trimmed, lower)
    {
        return false;
    }
    is_named_workflow_query(trimmed, lower)
        || [
            "deep explain",
            "deep dive",
            "architecture",
            "repo graph",
            "knowledge graph",
            "symbol index",
            "codebase breakdown",
            "dependency graph",
            "project breakdown",
            "detailed architecture",
            "detail mein samjhao",
            "project ko detail mein",
        ]
        .iter()
        .any(|p| contains_word_phrase(lower, p))
        || [
            "विस्तार से समझाओ",
            "आर्किटेक्चर",
            "प्रोजेक्ट को विस्तार से",
        ]
        .iter()
        .any(|p| trimmed.contains(p))
}

fn is_idea_brainstorm_request(trimmed: &str, lower: &str) -> bool {
    if is_create_request(lower) || is_quoted_or_word_literal_search(trimmed, lower) {
        return false;
    }
    [
        "what can i add",
        "what else can i add",
        "what should i add",
        "what could i add",
        "what can we add",
        "what to add",
        "what features can",
        "what feature can",
        "next features",
        "new features",
        "feature ideas",
        "new ideas",
        "suggest features",
        "suggest ideas",
        "brainstorm",
        "brainstorm ideas",
        "project ideas",
        "ideas do",
        "idea do",
        "kya add kar",
        "or kya add kar",
        "aur kya add kar",
        "isme or kya add",
        "isme aur kya add",
        "kya naya add",
        "kya naye improvements",
        "naye improvements",
        "kya jodein",
        "kya jodo",
    ]
    .iter()
    .any(|p| contains_word_phrase(lower, p))
        || ["नए फीचर", "नए सुधार", "आइडिया दो", "क्या जोड़ें", "क्या ऐड कर"]
            .iter()
            .any(|p| trimmed.contains(p))
        || ((contains_word_phrase(lower, "idea") || contains_word_phrase(lower, "ideas"))
            && ["add", "next", "feature", "features", "project", "give", "suggest", "new", "do"]
                .iter()
                .any(|w| contains_word_phrase(lower, w)))
}

fn is_improve_project_request(trimmed: &str, lower: &str) -> bool {
    if is_create_request(lower) || is_quoted_or_word_literal_search(trimmed, lower) {
        return false;
    }
    [
        "how can i improve",
        "how do i improve",
        "how to improve",
        "how can we improve",
        "improve this project",
        "improve the project",
        "improve project",
        "improve this codebase",
        "improve codebase",
        "improve this repo",
        "improve this workspace",
        "suggest improvements",
        "what can be improved",
        "what should i improve",
        "what needs improvement",
        "recommendations for this project",
        "improvement ideas",
        "kya sudhar",
        "kaise sudharein",
        "kaise behtar",
        "code improve kaise",
        "improve kaise karein",
        "improve kaise kare",
        "improve karne",
        "project ko improve",
        "project sudharo",
        "sudhar karein",
    ]
    .iter()
    .any(|p| contains_word_phrase(lower, p))
        || ["प्रोजेक्ट सुधार", "कोड सुधार", "कैसे सुधार", "क्या सुधार"]
            .iter()
            .any(|p| trimmed.contains(p))
        || ((contains_word_phrase(lower, "improve") || contains_word_phrase(lower, "improvements"))
            && ["project", "codebase", "repo", "workspace", "folder", "app", "architecture"]
                .iter()
                .any(|n| contains_word_phrase(lower, n)))
}

fn is_compile_diagnostics_request(
    trimmed: &str,
    lower: &str,
    validated_paths: &[String],
) -> bool {
    if is_create_request(lower)
        || (is_single_edit_request(lower) && !validated_paths.is_empty())
        || is_quoted_or_word_literal_search(trimmed, lower)
    {
        return false;
    }
    let explicit_phrase = [
        "compile project",
        "compile this project",
        "compile the project",
        "compile workspace",
        "compile check",
        "does it compile",
        "does this compile",
        "build errors",
        "compile errors",
        "compiler errors",
        "syntax errors",
        "check for errors",
        "scan for errors",
        "find error",
        "find errors",
        "find bug",
        "find bugs",
        "find issue",
        "find issues",
        "find broken",
        "show errors",
        "list errors",
        "unresolved",
        "unresolved references",
        "unresolved symbols",
        "unresolved imports",
        "broken imports",
        "missing imports",
        "errors batao",
        "error batao",
        "bugs batao",
        "errors dhoondo",
        "error dhoondo",
        "bugs nikalo",
        "bug nikalo",
        "bugs dhoondo",
        "issues nikalo",
        "issues dhoondo",
        "errors check karo",
        "bugs check karo",
        "bug check karo",
        "compile karo",
        "diagnostics",
        "problems",
    ]
    .iter()
    .any(|p| contains_word_phrase(lower, p))
        || [
            "कंपाइल करो",
            "एरर बताओ",
            "एरर्स बताओ",
            "त्रुटियाँ ढूंढो",
            "एरर ढूंढो",
            "बग निकालो",
        ]
        .iter()
        .any(|p| trimmed.contains(p));

    if explicit_phrase {
        return true;
    }

    if is_search_request(lower) {
        return false;
    }

    contains_word_phrase(lower, "compile")
        || ((contains_word_phrase(lower, "errors")
            || contains_word_phrase(lower, "bugs")
            || contains_word_phrase(lower, "issues"))
            && (validated_paths.is_empty()
                || ["check", "scan", "audit", "show", "batao", "find", "nikalo", "dhoondo"]
                    .iter()
                    .any(|v| contains_word_phrase(lower, v))))
}

fn is_check_summary_request(trimmed: &str, lower: &str, validated_paths: &[String]) -> bool {
    let explicit_phrase = [
        "verify build",
        "check build",
        "run build check",
        "run check",
        "build check",
        "typecheck",
        "type-check",
        "cargo check",
        "build status",
        "check project",
        "check this project",
        "check the project",
        "check my project",
        "check folder",
        "check this folder",
        "check the folder",
        "check my folder",
        "check workspace",
        "check this workspace",
        "check the workspace",
        "check repo",
        "check this repo",
        "check codebase",
        "check code",
        "check files",
        "check the files",
        "chack project",
        "chack this project",
        "chack the project",
        "chack my project",
        "chack folder",
        "chack this folder",
        "chack workspace",
        "cek project",
        "cek this project",
        "cek the project",
        "cek my project",
        "cek folder",
        "cek this folder",
        "cek workspace",
        "audit project",
        "audit this project",
        "audit the project",
        "audit my project",
        "audit folder",
        "audit this folder",
        "audit workspace",
        "audit repo",
        "audit codebase",
        "audit code",
        "inspect project",
        "inspect this project",
        "inspect the project",
        "inspect my project",
        "inspect folder",
        "inspect this folder",
        "inspect the folder",
        "inspect workspace",
        "inspect this workspace",
        "inspect the workspace",
        "inspect repo",
        "inspect repository",
        "inspect codebase",
        "inspect files",
        "scan project",
        "scan this project",
        "scan the project",
        "scan my project",
        "scan folder",
        "scan this folder",
        "scan workspace",
        "scan this workspace",
        "scan repo",
        "scan codebase",
        "scan code",
        "scan files",
        "verify project",
        "verify this project",
        "verify the project",
        "verify folder",
        "verify this folder",
        "verify workspace",
        "review project",
        "review this project",
        "review folder",
        "review this folder",
        "project check",
        "folder check",
        "workspace check",
        "project audit",
        "code audit",
        "codebase audit",
        "project inspect",
        "project scan",
        "project review",
        "project dekho",
        "folder dekho",
        "workspace dekho",
        "project ko dekho",
        "folder ko dekho",
        "project chack",
        "project cek",
        "project check karo",
        "project chack karo",
        "project cek karo",
        "folder check karo",
        "project audit karo",
        "project scan karo",
        "check karo",
        "chack karo",
        "cek karo",
        "audit karo",
        "scan karo",
        "inspect karo",
        "verify karo",
    ]
    .iter()
    .any(|p| contains_word_phrase(lower, p))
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
        .any(|p| trimmed.contains(p));

    if explicit_phrase {
        return true;
    }

    if !validated_paths.is_empty() {
        return ["check", "chack", "cek", "audit", "scan", "verify"]
            .iter()
            .any(|v| contains_word_phrase(lower, v))
            && !is_create_request(lower)
            && !is_single_edit_request(lower)
            && !is_read_request(lower)
            && !is_search_request(lower);
    }

    if lower == "inspect" {
        return true;
    }

    let has_audit_verb = ["check", "chack", "cek", "audit", "scan", "verify"]
        .iter()
        .any(|v| contains_word_phrase(lower, v));
    if !has_audit_verb {
        return false;
    }

    !is_create_request(lower) && !is_search_request(lower)
}

fn is_strict_create_request(trimmed: &str, lower: &str, validated_paths: &[String]) -> bool {
    if is_question_or_howto_prompt(trimmed, lower) {
        return false;
    }
    if [
        "create file",
        "create a file",
        "create new file",
        "create a new file",
        "create txt file",
        "create text file",
        "new file",
        "new txt",
        "new text file",
        "add file",
        "add a file",
        "add new file",
        "add a new file",
        "make file",
        "make a file",
        "make new file",
        "make a new file",
        "make a txt",
        "make txt",
        "scaffold file",
        "generate file",
        "touch file",
        "file banao",
        "naya file",
        "nayi file",
        "nai file",
    ]
    .iter()
    .any(|p| lower.starts_with(p) || lower.contains(p))
    {
        return true;
    }

    let has_create_verb = ["create", "make", "generate", "scaffold", "touch"]
        .iter()
        .any(|v| contains_word_phrase(lower, v));
    if !has_create_verb {
        return false;
    }

    if !validated_paths.is_empty() {
        return true;
    }

    let has_explicit_file_noun = ["file", "files", "txt", "notes.txt"]
        .iter()
        .any(|n| contains_word_phrase(lower, n))
        || KNOWN_EXTENSIONS.iter().any(|ext| lower.contains(ext));

    has_explicit_file_noun
}

fn is_create_request_with_paths(trimmed: &str, lower: &str, validated_paths: &[String]) -> bool {
    is_strict_create_request(trimmed, lower, validated_paths)
}

fn is_create_request(lower: &str) -> bool {
    is_strict_create_request(lower, lower, &[])
}

fn infer_default_filename(lower: &str) -> &'static str {
    if contains_word_phrase(lower, "txt")
        || lower.contains("text file")
        || has_strict_extension_token(lower, ".txt")
    {
        return "notes.txt";
    }
    if contains_word_phrase(lower, "markdown") || has_strict_extension_token(lower, ".md") {
        return "notes.md";
    }
    if contains_word_phrase(lower, "rust") || has_strict_extension_token(lower, ".rs") {
        return "module.rs";
    }
    if has_strict_extension_token(lower, ".tsx") {
        return "Component.tsx";
    }
    if contains_word_phrase(lower, "typescript") || has_strict_extension_token(lower, ".ts") {
        return "module.ts";
    }
    if contains_word_phrase(lower, "javascript") || has_strict_extension_token(lower, ".js") {
        return "module.js";
    }
    if contains_word_phrase(lower, "kotlin") || has_strict_extension_token(lower, ".kt") {
        return "Module.kt";
    }
    if contains_word_phrase(lower, "java") || has_strict_extension_token(lower, ".java") {
        return "Module.java";
    }
    if contains_word_phrase(lower, "cpp")
        || lower.contains("c++")
        || has_strict_extension_token(lower, ".cpp")
    {
        return "module.cpp";
    }
    if has_strict_extension_token(lower, ".c") {
        return "module.c";
    }
    if contains_word_phrase(lower, "json") || has_strict_extension_token(lower, ".json") {
        return "config.json";
    }
    if contains_word_phrase(lower, "toml") || has_strict_extension_token(lower, ".toml") {
        return "config.toml";
    }
    if contains_word_phrase(lower, "yaml")
        || has_strict_extension_token(lower, ".yaml")
        || has_strict_extension_token(lower, ".yml")
    {
        return "config.yaml";
    }
    if contains_word_phrase(lower, "xml") || has_strict_extension_token(lower, ".xml") {
        return "config.xml";
    }
    if contains_word_phrase(lower, "css") || has_strict_extension_token(lower, ".css") {
        return "styles.css";
    }
    "notes.txt"
}

fn extract_explicit_folder(trimmed: &str) -> Option<String> {
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let skip_articles = ["the", "a", "an", "this", "my", "that", "active", "current"];
    let generic_nouns = [
        "folder",
        "dir",
        "directory",
        "workspace",
        "project",
        "root",
        "repo",
        "repository",
        "here",
        "it",
        "new",
    ];

    for idx in 0..tokens.len() {
        let prep = clean_token(tokens[idx]).to_ascii_lowercase();
        if !matches!(prep.as_str(), "inside" | "in" | "into" | "under") {
            continue;
        }
        let mut cursor = idx + 1;
        while cursor < tokens.len() {
            let candidate = clean_token(tokens[cursor]);
            let lower = candidate.to_ascii_lowercase();
            if skip_articles.contains(&lower.as_str()) {
                cursor += 1;
                continue;
            }
            if candidate.is_empty()
                || generic_nouns.contains(&lower.as_str())
                || looks_like_path(candidate)
                    && KNOWN_EXTENSIONS
                        .iter()
                        .any(|ext| lower.ends_with(ext))
            {
                break;
            }
            let normalized = candidate.trim_matches('/').replace('\\', "/");
            if !normalized.is_empty() {
                return Some(normalized);
            }
            break;
        }
    }
    None
}

fn pick_available_default_name(ctx: &IntentContext<'_>, base_path: &str) -> String {
    let exists = |cand: &str| {
        let key = normalize_key(cand);
        ctx.workspace_files
            .iter()
            .any(|existing| normalize_key(existing) == key)
    };
    if !exists(base_path) {
        return base_path.to_owned();
    }
    let (dir_prefix, file_name) = match base_path.rsplit_once('/') {
        Some((dir, name)) => (Some(dir), name),
        None => (None, base_path),
    };
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) => (s, Some(e)),
        None => (file_name, None),
    };
    for n in 2..=99 {
        let numbered = match ext {
            Some(e) => format!("{stem}_{n}.{e}"),
            None => format!("{stem}_{n}"),
        };
        let cand = match dir_prefix {
            Some(dir) => format!("{dir}/{numbered}"),
            None => numbered,
        };
        if !exists(&cand) {
            return cand;
        }
    }
    base_path.to_owned()
}

fn infer_default_create_target(
    trimmed: &str,
    ctx: &IntentContext<'_>,
) -> Result<String, IntentReject> {
    let lower = trimmed.to_ascii_lowercase();
    let default_name = infer_default_filename(&lower);
    let candidate = if let Some(folder) = extract_explicit_folder(trimmed) {
        format!("{folder}/{default_name}")
    } else {
        default_name.to_owned()
    };
    let validated = validate_target_path(ctx, &candidate, false)?;
    Ok(pick_available_default_name(ctx, &validated))
}

fn is_batch_request(lower: &str, validated_paths: &[String]) -> bool {
    if [
        "across files",
        "multiple files",
        "all files",
        "batch edit",
        "every file",
        "across the workspace",
        "multi-file",
    ]
    .iter()
    .any(|p| lower.contains(p))
    {
        return true;
    }
    let has_edit_verb = [
        "edit", "update", "modify", "change", "refactor", "fix", "add", "rename", "rewrite",
    ]
    .iter()
    .any(|v| contains_word_phrase(lower, v));
    has_edit_verb && validated_paths.len() >= 2
}

fn is_single_edit_request(lower: &str) -> bool {
    [
        "edit",
        "update",
        "modify",
        "change",
        "refactor",
        "fix",
        "implement",
        "rewrite",
        "patch",
        "append",
        "insert",
        "remove",
        "delete",
        "rename",
        "replace",
        "split",
        "add ",
    ]
    .iter()
    .any(|v| contains_word_phrase(lower, v.trim()))
}

/// Detects user correction / disambiguation prompts (English, Hinglish, Hindi).
/// Never edits files; feeds the Self-Improvement lesson recorder only when enabled.
pub fn detect_correction_intent(
    trimmed: &str,
    lower: &str,
) -> Option<(String, String)> {
    let cleaned = lower
        .trim_end_matches(|c: char| matches!(c, '?' | '!' | '.'))
        .trim();
    if [
        "nahi, file mat banao",
        "nahi file mat banao",
        "file mat banao",
        "no, don't create a file",
        "don't create a file",
        "dont create a file",
        "do not create a file",
        "sirf samjhao",
        "just explain",
        "only explain",
    ]
    .iter()
    .any(|p| cleaned.contains(p))
        || ["फ़ाइल मत बनाओ", "सिर्फ समझाओ", "केवल समझाओ"]
            .iter()
            .any(|p| trimmed.contains(p))
    {
        return Some(("CreateFile".to_owned(), "AnswerOnly".to_owned()));
    }
    if [
        "galat repo uthaya",
        "galat repo",
        "wrong repo",
        "wrong repository",
    ]
    .iter()
    .any(|p| cleaned.contains(p))
        || ["गलत रेपो"].iter().any(|p| trimmed.contains(p))
    {
        return Some(("ResearchRepo".to_owned(), "ResearchTopic".to_owned()));
    }
    if [
        "complete code chahiye",
        "poora code chahiye",
        "full code chahiye",
        "incomplete mirror",
        "need complete code",
    ]
    .iter()
    .any(|p| cleaned.contains(p))
        || ["पूरा कोड चाहिए"].iter().any(|p| trimmed.contains(p))
    {
        return Some(("PartialMirror".to_owned(), "MirrorLearnedRepo".to_owned()));
    }
    if matches!(
        cleaned,
        "nahi yeh nahi" | "nahi ye nahi" | "galat" | "galat hai" | "wrong" | "not that"
    ) || matches!(
        trimmed.trim_end_matches(|c: char| matches!(c, '।' | '?' | '!' | '.')).trim(),
        "नहीं यह नहीं" | "गलत" | "गलत है"
    ) {
        return Some(("PreviousIntent".to_owned(), "AnswerOnly".to_owned()));
    }
    None
}

/// Detects natural-language Research & Train queries (GitHub / Bing / topic notes).
pub fn detect_research_topic_request(trimmed: &str, lower: &str) -> Option<(String, bool)> {
    let cleaned = lower
        .trim_end_matches(|c: char| matches!(c, '?' | '!' | '.'))
        .trim();
    let is_github = cleaned.contains("github pe ")
        || cleaned.contains("github par ")
        || cleaned.contains("on github")
        || cleaned.contains("search github for ");
    let is_bing = cleaned.contains("bing pe ")
        || cleaned.contains("bing par ")
        || cleaned.contains("bing search");
    let is_research = cleaned.starts_with("research about ")
        || cleaned.starts_with("research on ")
        || (cleaned.contains("search karke notes banao") || cleaned.contains("notes banao") && (is_bing || is_github));
    if !is_github && !is_bing && !is_research {
        return None;
    }
    let query = trimmed
        .replace("github pe ", "")
        .replace("GitHub pe ", "")
        .replace("github par ", "")
        .replace("GitHub par ", "")
        .replace("bing pe ", "")
        .replace("Bing pe ", "")
        .replace("bing par ", "")
        .replace("Bing par ", "")
        .replace("search karke notes banao", "")
        .replace("search karo", "")
        .replace("research about ", "")
        .replace("research on ", "")
        .replace("on github", "")
        .replace("on GitHub", "")
        .trim()
        .to_owned();
    // "bing pe search karke notes banao" names no topic: keep the whole request.
    let query = if query.is_empty() { trimmed.to_owned() } else { query };
    Some((query, is_github))
}

fn is_search_request(lower: &str) -> bool {
    [
        "search ",
        "find ",
        "grep ",
        "where is ",
        "look for ",
        "locate ",
        "references to ",
        "occurrences of ",
    ]
    .iter()
    .any(|p| lower.starts_with(p) || lower.contains(p))
}

fn is_read_request(lower: &str) -> bool {
    [
        "read ",
        "open ",
        "show ",
        "view ",
        "inspect ",
        "print ",
        "what is in ",
        "contents of ",
    ]
    .iter()
    .any(|p| lower.starts_with(p) || lower.contains(p))
}

fn extract_search_query(trimmed: &str) -> String {
    let lower = trimmed.to_ascii_lowercase();
    for prefix in [
        "/search ",
        "/find ",
        "/grep ",
        "search for ",
        "search ",
        "find all references to ",
        "find references to ",
        "find ",
        "grep ",
        "where is ",
        "look for ",
        "locate ",
        "occurrences of ",
    ] {
        if lower.starts_with(prefix) && trimmed.len() > prefix.len() {
            let mut rest = trimmed[prefix.len()..].trim();
            let rest_lower = rest.to_ascii_lowercase();
            for qual in ["word ", "literal ", "text ", "string "] {
                if rest_lower.starts_with(qual) && rest.len() > qual.len() {
                    rest = rest[qual.len()..].trim();
                    break;
                }
            }
            return rest
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '?'))
                .to_owned();
        }
    }
    trimmed.to_owned()
}

/// Short Hinglish requests put the verb last: "main.rs padho".
fn hinglish_request(trimmed: &str, ctx: &IntentContext<'_>) -> Option<UserIntent> {
    let lower = trimmed.to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let has = |w: &str| words.contains(&w);
    // Leave long or negated sentences ("mat kholo") to the general rules.
    if words.len() > 8 || has("mat") || has("nahi") || has("na") {
        return None;
    }
    if lower.contains("naya feature add") || lower.contains("new feature add kar") {
        return Some(UserIntent::IdeaBrainstorm);
    }
    if let Some((symbol, _)) = trimmed.split_once(" kahan use ") {
        if symbol.split_whitespace().count() == 1 {
            return Some(UserIntent::SearchCode(symbol.trim().to_owned()));
        }
    }
    let file = trimmed
        .split_whitespace()
        .filter(|w| w.contains('.'))
        .find_map(|w| match_workspace_file(w, ctx.workspace_files))?;
    let path = validate_target_path(ctx, &file, false).ok()?;
    if has("padho") || has("dikhao") || has("kholo") {
        Some(UserIntent::ReadFile(path))
    } else if has("samjhao") {
        Some(UserIntent::DeepExplain)
    } else if lower.contains("theek karo") || lower.contains("thik karo") || lower.contains("fix karo")
    {
        Some(UserIntent::EditSingleFile {
            path,
            instruction: trimmed.to_owned(),
        })
    } else {
        None
    }
}

/// Parses natural language prompts and slash commands into a bounded `UserIntent`.
pub fn parse_user_intent(prompt: &str, ctx: &IntentContext<'_>) -> Result<UserIntent, IntentReject> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err(IntentReject::EmptyPrompt);
    }
    if let Some(intent) = hinglish_request(trimmed, ctx) {
        return Ok(intent);
    }

    // 1. Explicit slash commands
    let lower_cmd = trimmed.to_ascii_lowercase();
    if lower_cmd == "/help" || lower_cmd.starts_with("/help ") {
        return Ok(UserIntent::AnswerOnly);
    }

    if matches!(
        lower_cmd.as_str(),
        "/self-audit" | "/self_learning" | "/self-learning" | "/learning"
    ) || ["/self-audit ", "/self_learning ", "/self-learning ", "/learning "]
        .iter()
        .any(|p| lower_cmd.starts_with(p))
    {
        return Ok(UserIntent::SelfAudit);
    }

    if matches!(
        lower_cmd.as_str(),
        "/improve" | "/advise"
    ) || ["/improve ", "/advise "]
        .iter()
        .any(|p| lower_cmd.starts_with(p))
    {
        return Ok(UserIntent::ImproveProject);
    }

    if matches!(
        lower_cmd.as_str(),
        "/ideas" | "/brainstorm"
    ) || ["/ideas ", "/brainstorm "]
        .iter()
        .any(|p| lower_cmd.starts_with(p))
    {
        return Ok(UserIntent::IdeaBrainstorm);
    }

    if matches!(
        lower_cmd.as_str(),
        "/deep" | "/architecture" | "/graph" | "/symbols"
    ) || ["/deep ", "/architecture ", "/graph ", "/symbols "]
        .iter()
        .any(|p| lower_cmd.starts_with(p))
    {
        return Ok(UserIntent::DeepExplain);
    }

    if matches!(
        lower_cmd.as_str(),
        "/workflow" | "/learn" | "/structure"
    ) || ["/workflow ", "/learn ", "/structure "]
        .iter()
        .any(|p| lower_cmd.starts_with(p))
    {
        return Ok(UserIntent::LearnWorkflow);
    }

    if matches!(
        lower_cmd.as_str(),
        "/compile" | "/diagnostics" | "/errors" | "/problems"
    ) || ["/compile ", "/diagnostics ", "/errors ", "/problems "]
        .iter()
        .any(|p| lower_cmd.starts_with(p))
    {
        return Ok(UserIntent::CompileDiagnostics);
    }

    if matches!(
        lower_cmd.as_str(),
        "/check" | "/chack" | "/cek" | "/verify" | "/build" | "/audit" | "/scan" | "/inspect"
    ) || [
        "/check ", "/chack ", "/cek ", "/verify ", "/build ", "/audit ", "/scan ",
    ]
    .iter()
    .any(|p| lower_cmd.starts_with(p))
    {
        return Ok(UserIntent::CheckSummary);
    }

    if let Some(rest) = trimmed.strip_prefix("/batch") {
        let rest = rest.trim();
        if let Some((first_line, _)) = rest.split_once('\n') {
            for raw in first_line.split_whitespace() {
                validate_target_path(ctx, raw, false)?;
            }
        }
        return Ok(UserIntent::EditBatch {
            goal: trimmed.to_owned(),
        });
    }

    if let Some(rest) = trimmed
        .strip_prefix("/read")
        .or_else(|| trimmed.strip_prefix("/open"))
    {
        let target = rest.trim();
        let rel = if target.is_empty() {
            active_relative_file(ctx)?.ok_or_else(|| {
                IntentReject::MissingTarget("Open or name a workspace file to read.".to_owned())
            })?
        } else {
            // `/read main.rs` resolves to the one workspace file with that name.
            let resolved = match_workspace_file(target, ctx.workspace_files);
            validate_target_path(ctx, resolved.as_deref().unwrap_or(target), false)?
        };
        return Ok(UserIntent::ReadFile(rel));
    }

    if let Some(rest) = trimmed
        .strip_prefix("/search")
        .or_else(|| trimmed.strip_prefix("/find"))
        .or_else(|| trimmed.strip_prefix("/grep"))
    {
        let query = rest.trim().to_owned();
        if query.is_empty() {
            return Err(IntentReject::MissingTarget(
                "Enter a search term after /search.".to_owned(),
            ));
        }
        return Ok(UserIntent::SearchCode(query));
    }

    if let Some(rest) = trimmed.strip_prefix("/create") {
        let rest = rest.trim();
        if rest.is_empty() {
            let rel = pick_available_default_name(ctx, &validate_target_path(ctx, "notes.txt", false)?);
            return Ok(UserIntent::CreateFile {
                goal: format!("Create {rel}"),
                path: rel,
            });
        }
        let mut parts = rest.splitn(2, char::is_whitespace);
        let raw_path = parts.next().unwrap_or("");
        let goal = parts.next().unwrap_or("").trim();
        let rel = validate_target_path(ctx, raw_path, false)?;
        let goal = if goal.is_empty() {
            format!("Create {rel}")
        } else {
            goal.to_owned()
        };
        return Ok(UserIntent::CreateFile { path: rel, goal });
    }

    if let Some(rest) = trimmed.strip_prefix("/edit") {
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(IntentReject::MissingTarget(
                "Describe the edit or specify a target file after /edit.".to_owned(),
            ));
        }
        let mut parts = rest.splitn(2, char::is_whitespace);
        let first = parts.next().unwrap_or("");
        let tail = parts.next().unwrap_or("").trim();
        if looks_like_path(clean_token(first))
            || match_workspace_file(clean_token(first), ctx.workspace_files).is_some()
        {
            let target = match_workspace_file(clean_token(first), ctx.workspace_files)
                .unwrap_or_else(|| clean_token(first).to_owned());
            let rel = validate_target_path(ctx, &target, false)?;
            let instruction = if tail.is_empty() {
                rest.to_owned()
            } else {
                tail.to_owned()
            };
            return Ok(UserIntent::EditSingleFile {
                path: rel,
                instruction,
            });
        }
        let rel = active_relative_file(ctx)?.ok_or_else(|| {
            IntentReject::MissingTarget("Select an open file or name a file to edit.".to_owned())
        })?;
        return Ok(UserIntent::EditSingleFile {
            path: rel,
            instruction: rest.to_owned(),
        });
    }

    // 2. Natural-language path validation & classification
    let candidates = extract_path_candidates(trimmed, ctx);
    let mut validated_paths = Vec::with_capacity(candidates.len());
    for candidate in &candidates {
        let rel = validate_target_path(ctx, candidate, false)?;
        if !validated_paths.contains(&rel) {
            validated_paths.push(rel);
        }
    }

    let lower = trimmed.to_ascii_lowercase();
    let cleaned_basic = lower
        .trim_end_matches(|c: char| matches!(c, '?' | '!' | '.'))
        .trim();

    if validated_paths.is_empty()
        && ([
            "hi",
            "hello",
            "hey",
            "namaste",
            "namaskar",
            "kya haal",
            "kya haal hai",
            "kaise ho",
            "kaise hain",
            "how are you",
            "how's it going",
            "who are you",
            "what are you",
            "what can you do",
            "tum kaun ho",
            "aap kaun ho",
            "tum kya kar sakte ho",
            "aap kya kar sakte ho",
            "kya kar sakte ho",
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
            "thanks",
            "thank you",
            "thx",
            "ty",
            "shukriya",
            "dhanyavaad",
            "dhanyawad",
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
        ]
        .contains(&cleaned_basic)
            || [
                "नमस्ते",
                "नमस्कार",
                "क्या हाल",
                "क्या हाल है",
                "कैसे हो",
                "कैसे हैं",
                "आप कौन हैं",
                "तुम कौन हो",
                "आप क्या कर सकते हैं",
                "तुम क्या कर सकते हो",
                "ठीक है",
                "हाँ",
                "जी",
                "समझ गया",
                "शुक्रिया",
                "धन्यवाद",
            ]
            .contains(
                &trimmed
                    .trim_end_matches(|c: char| matches!(c, '।' | '?' | '!' | '.'))
                    .trim(),
            ))
    {
        return Ok(UserIntent::AnswerOnly);
    }

    if is_self_audit_request(trimmed, &lower) {
        return Ok(UserIntent::SelfAudit);
    }

    if let Some((wrong_intent, expected_intent)) = detect_correction_intent(trimmed, &lower) {
        return Ok(UserIntent::Correction {
            wrong_intent,
            expected_intent,
            instruction: trimmed.to_owned(),
        });
    }

    if let Some((query, prefer_github)) = detect_research_topic_request(trimmed, &lower) {
        return Ok(UserIntent::ResearchTopic {
            query,
            prefer_github,
        });
    }

    if is_tech_advice_request(trimmed, &lower) {
        return Ok(UserIntent::TechAdvice);
    }

    // Explicit imperative file actions run BEFORE learned-workflow / deep-explain lookup,
    // while Question-First Guard strictly blocks how-to/advice questions from mutating files.
    if !is_question_or_howto_prompt(trimmed, &lower) {
        if is_mirror_learned_repo_request(trimmed, &lower) {
            return Ok(UserIntent::MirrorLearnedRepo {
                query: trimmed.to_owned(),
            });
        }
        if is_repo_scaffold_create_request(trimmed, &lower) && validated_paths.is_empty() {
            return Ok(UserIntent::CreateFromLearnedRepo {
                query: trimmed.to_owned(),
            });
        }
        if is_create_request_with_paths(trimmed, &lower, &validated_paths) {
            if let Some(rel) = validated_paths.first() {
                return Ok(UserIntent::CreateFile {
                    path: rel.clone(),
                    goal: trimmed.to_owned(),
                });
            }
            let rel = infer_default_create_target(trimmed, ctx)?;
            return Ok(UserIntent::CreateFile {
                path: rel,
                goal: trimmed.to_owned(),
            });
        }
        if !validated_paths.is_empty() && is_single_edit_request(&lower) {
            let is_delete_or_edit = !is_check_summary_request(trimmed, &lower, &validated_paths)
                && !is_compile_diagnostics_request(trimmed, &lower, &validated_paths);
            if is_delete_or_edit {
                return Ok(UserIntent::EditSingleFile {
                    path: validated_paths[0].clone(),
                    instruction: trimmed.to_owned(),
                });
            }
        }
    }

    if is_deep_explain_request(trimmed, &lower) {
        return Ok(UserIntent::DeepExplain);
    }

    if is_improve_project_request(trimmed, &lower) {
        return Ok(UserIntent::ImproveProject);
    }

    if is_idea_brainstorm_request(trimmed, &lower) {
        return Ok(UserIntent::IdeaBrainstorm);
    }

    if is_workflow_learn_request(trimmed, &lower, &validated_paths) {
        return Ok(UserIntent::LearnWorkflow);
    }

    if is_compile_diagnostics_request(trimmed, &lower, &validated_paths) {
        return Ok(UserIntent::CompileDiagnostics);
    }

    if is_check_summary_request(trimmed, &lower, &validated_paths) {
        return Ok(UserIntent::CheckSummary);
    }

    // Question-First Guard: conceptual / how-to / advice questions MUST answer cleanly
    // without triggering CreateFile or file mutations, even if they contain create/make/new/banao.
    if is_question_or_howto_prompt(trimmed, &lower) {
        if is_search_request(&lower) && validated_paths.is_empty() && lower.starts_with("where is ") {
            let query = extract_search_query(trimmed);
            if !query.is_empty() {
                return Ok(UserIntent::SearchCode(query));
            }
        }
        return Ok(UserIntent::AnswerOnly);
    }

    if is_batch_request(&lower, &validated_paths) {
        return Ok(UserIntent::EditBatch {
            goal: trimmed.to_owned(),
        });
    }

    if is_single_edit_request(&lower) {
        if let Some(rel) = validated_paths.first().cloned().or(active_relative_file(ctx)?) {
            return Ok(UserIntent::EditSingleFile {
                path: rel,
                instruction: trimmed.to_owned(),
            });
        }
    }

    if is_search_request(&lower) && validated_paths.is_empty() {
        let query = extract_search_query(trimmed);
        if !query.is_empty() {
            return Ok(UserIntent::SearchCode(query));
        }
    }

    if is_read_request(&lower) {
        if let Some(rel) = validated_paths.first().cloned().or(active_relative_file(ctx)?) {
            return Ok(UserIntent::ReadFile(rel));
        }
    }

    Ok(UserIntent::AnswerOnly)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx<'a>(guard: &'a PathGuard, files: &'a [String]) -> IntentContext<'a> {
        IntentContext {
            guard,
            workspace_root: None,
            workspace_id: "default_ws",
            active_file: Some("local_paths/workspaces/default_ws/src/lib.rs"),
            workspace_files: files,
        }
    }

    #[test]
    fn parses_natural_language_and_slash_shortcuts() {
        let temp = tempfile::tempdir().unwrap();
        let guard = PathGuard::new(temp.path().to_path_buf(), None);
        let files = vec!["src/lib.rs".to_owned(), "src/main.rs".to_owned()];
        let ctx = test_ctx(&guard, &files);

        assert_eq!(
            parse_user_intent("Hello there", &ctx).unwrap(),
            UserIntent::AnswerOnly
        );
        assert_eq!(
            parse_user_intent("/read main.rs", &ctx).unwrap(),
            UserIntent::ReadFile("src/main.rs".to_owned())
        );
        assert_eq!(
            parse_user_intent("search WorkspaceIo", &ctx).unwrap(),
            UserIntent::SearchCode("WorkspaceIo".to_owned())
        );
        assert_eq!(
            parse_user_intent("create file src/utils.rs with a helper function", &ctx).unwrap(),
            UserIntent::CreateFile {
                path: "src/utils.rs".to_owned(),
                goal: "create file src/utils.rs with a helper function".to_owned(),
            }
        );
        assert_eq!(
            parse_user_intent("edit main.rs to add a doc comment", &ctx).unwrap(),
            UserIntent::EditSingleFile {
                path: "src/main.rs".to_owned(),
                instruction: "edit main.rs to add a doc comment".to_owned(),
            }
        );
        assert_eq!(
            parse_user_intent("refactor across files in the workspace", &ctx).unwrap(),
            UserIntent::EditBatch {
                goal: "refactor across files in the workspace".to_owned(),
            }
        );
        assert_eq!(
            parse_user_intent("verify build please", &ctx).unwrap(),
            UserIntent::CheckSummary
        );
    }

    #[test]
    fn defaults_unspecified_create_file_prompts_to_notes_txt() {
        let temp = tempfile::tempdir().unwrap();
        let guard = PathGuard::new(temp.path().to_path_buf(), None);
        let files = vec!["project_graph.json".to_owned()];
        let ctx = test_ctx(&guard, &files);

        assert_eq!(
            parse_user_intent("create new txt file inside folder", &ctx).unwrap(),
            UserIntent::CreateFile {
                path: "notes.txt".to_owned(),
                goal: "create new txt file inside folder".to_owned(),
            }
        );
        assert_eq!(
            parse_user_intent("make a txt file", &ctx).unwrap(),
            UserIntent::CreateFile {
                path: "notes.txt".to_owned(),
                goal: "make a txt file".to_owned(),
            }
        );
        assert_eq!(
            parse_user_intent("create a new rust file inside docs", &ctx).unwrap(),
            UserIntent::CreateFile {
                path: "docs/module.rs".to_owned(),
                goal: "create a new rust file inside docs".to_owned(),
            }
        );

        let existing = vec!["notes.txt".to_owned()];
        let ctx_existing = test_ctx(&guard, &existing);
        assert_eq!(
            parse_user_intent("create new txt file inside folder", &ctx_existing).unwrap(),
            UserIntent::CreateFile {
                path: "notes_2.txt".to_owned(),
                goal: "create new txt file inside folder".to_owned(),
            }
        );
    }

    #[test]
    fn rejects_traversal_env_and_restricted_paths() {
        let temp = tempfile::tempdir().unwrap();
        let mut guard = PathGuard::new(temp.path().to_path_buf(), None);
        guard.add_restricted("local_paths/workspaces/default_ws/secrets").unwrap();
        let files = vec!["src/lib.rs".to_owned()];
        let ctx = test_ctx(&guard, &files);

        assert!(matches!(
            parse_user_intent("read ../../etc/passwd", &ctx),
            Err(IntentReject::PathBlocked(_))
        ));
        assert!(matches!(
            parse_user_intent("edit .env.local", &ctx),
            Err(IntentReject::PathBlocked(_))
        ));
        assert!(matches!(
            parse_user_intent("/read secrets/token.rs", &ctx),
            Err(IntentReject::PathBlocked(_))
        ));
        assert!(matches!(
            parse_user_intent("create new txt file inside secrets", &ctx),
            Err(IntentReject::PathBlocked(_))
        ));
        assert!(matches!(
            parse_user_intent("/batch ../secret.rs\nchange", &ctx),
            Err(IntentReject::PathBlocked(_))
        ));
    }

    #[test]
    fn matches_project_check_typos_audit_and_hinglish_without_breaking_other_intents() {
        let temp = tempfile::tempdir().unwrap();
        let guard = PathGuard::new(temp.path().to_path_buf(), None);
        let files = vec!["src/lib.rs".to_owned(), "src/main.rs".to_owned()];
        let ctx = test_ctx(&guard, &files);

        for phrase in [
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
            assert_eq!(
                parse_user_intent(phrase, &ctx).unwrap(),
                UserIntent::CheckSummary,
                "failed to route '{phrase}' to CheckSummary"
            );
        }

        for phrase in [
            "learn this project workflow",
            "understand workflow",
            "project structure",
            "how is this project built",
            "workflow samjho",
            "project ka workflow",
            "is project mein kya karte hain",
            "what does this project do",
            "video editor samjho",
            "explain this project",
        ] {
            assert_eq!(
                parse_user_intent(phrase, &ctx).unwrap(),
                UserIntent::LearnWorkflow,
                "failed to route '{phrase}' to LearnWorkflow"
            );
        }

        for phrase in [
            "compile",
            "build errors",
            "unresolved",
            "errors batao",
            "does it compile",
        ] {
            assert_eq!(
                parse_user_intent(phrase, &ctx).unwrap(),
                UserIntent::CompileDiagnostics,
                "failed to route '{phrase}' to CompileDiagnostics"
            );
        }

        assert!(matches!(
            parse_user_intent("create check.txt", &ctx).unwrap(),
            UserIntent::CreateFile { .. }
        ));
        assert!(matches!(
            parse_user_intent("edit main.rs to check nulls", &ctx).unwrap(),
            UserIntent::EditSingleFile { .. }
        ));
        assert!(matches!(
            parse_user_intent("search verify", &ctx).unwrap(),
            UserIntent::SearchCode(_)
        ));
        assert_eq!(
            parse_user_intent("inspect main.rs", &ctx).unwrap(),
            UserIntent::ReadFile("src/main.rs".to_owned())
        );
        assert_eq!(
            parse_user_intent("check main.rs", &ctx).unwrap(),
            UserIntent::CheckSummary
        );
        assert_eq!(
            parse_user_intent("read check.txt", &ctx).unwrap(),
            UserIntent::ReadFile("check.txt".to_owned())
        );

        for chat_prompt in [
            "/help",
            "hi",
            "kya haal",
            "who are you",
            "tum kya kar sakte ho",
            "ok",
            "theek hai",
            "samajh gaya",
            "How do I fix a borrow checker error in Rust?",
        ] {
            assert_eq!(
                parse_user_intent(chat_prompt, &ctx).unwrap(),
                UserIntent::AnswerOnly,
                "failed to keep '{chat_prompt}' in AnswerOnly"
            );
        }

        for know_prompt in [
            "do you know anything about this project",
            "what is this",
            "what is this folder",
        ] {
            assert_eq!(
                parse_user_intent(know_prompt, &ctx).unwrap(),
                UserIntent::LearnWorkflow,
                "failed to route '{know_prompt}' to LearnWorkflow"
            );
        }

        // Phase 30: Disambiguate unquoted "find errors" / "bugs nikalo" vs quoted literal search
        for diag_prompt in [
            "find errors",
            "find bug",
            "find bugs",
            "find issues",
            "errors dhoondo",
            "bugs nikalo",
        ] {
            assert_eq!(
                parse_user_intent(diag_prompt, &ctx).unwrap(),
                UserIntent::CompileDiagnostics,
                "failed to route '{diag_prompt}' to CompileDiagnostics"
            );
        }
        assert_eq!(
            parse_user_intent("find \"error\"", &ctx).unwrap(),
            UserIntent::SearchCode("error".to_owned())
        );
        assert_eq!(
            parse_user_intent("search word error", &ctx).unwrap(),
            UserIntent::SearchCode("error".to_owned())
        );

        // Phase 30: Improvement Advisor, Idea Brainstorm & DeepExplain
        for improve_prompt in [
            "How can I improve this project?",
            "Is project mein kya sudhar karein?",
            "suggest improvements for this codebase",
        ] {
            assert_eq!(
                parse_user_intent(improve_prompt, &ctx).unwrap(),
                UserIntent::ImproveProject,
                "failed to route '{improve_prompt}' to ImproveProject"
            );
        }
        for idea_prompt in [
            "What can I add?",
            "Next features?",
            "Kya add kar sakta hoon?",
            "Ideas do",
        ] {
            assert_eq!(
                parse_user_intent(idea_prompt, &ctx).unwrap(),
                UserIntent::IdeaBrainstorm,
                "failed to route '{idea_prompt}' to IdeaBrainstorm"
            );
        }
        for deep_prompt in ["deep explain", "architecture", "repo graph", "symbol index"] {
            assert_eq!(
                parse_user_intent(deep_prompt, &ctx).unwrap(),
                UserIntent::DeepExplain,
                "failed to route '{deep_prompt}' to DeepExplain"
            );
        }

        // Question-First Guard & Strict CreateFile trigger
        for question_with_create_words in [
            "how can i create a video editor?",
            "how i can create a new timeline",
            "how i cane make a plugin",
            "what can i create here",
            "steps to create a new file",
            "guide me to make a new module",
            "create a video editor",
            "make a new timeline",
            "naya video editor kaise banaye",
            "kya create kar sakta hoon",
        ] {
            assert!(
                !matches!(
                    parse_user_intent(question_with_create_words, &ctx).unwrap(),
                    UserIntent::CreateFile { .. }
                ),
                "false-positive CreateFile on '{question_with_create_words}'"
            );
        }

        for self_audit_prompt in [
            "how do you improve yourself",
            "self learning status",
            "self-learning status",
        ] {
            assert_eq!(
                parse_user_intent(self_audit_prompt, &ctx).unwrap(),
                UserIntent::SelfAudit,
                "failed to route '{self_audit_prompt}' to SelfAudit"
            );
        }

        // Multilingual correction, research, idea-first, and split-file checks
        assert!(matches!(
            parse_user_intent("nahi, file mat banao", &ctx).unwrap(),
            UserIntent::Correction { .. }
        ));
        assert!(matches!(
            parse_user_intent("sirf samjhao", &ctx).unwrap(),
            UserIntent::Correction { .. }
        ));
        assert!(matches!(
            parse_user_intent("galat repo uthaya", &ctx).unwrap(),
            UserIntent::Correction { .. }
        ));
        assert!(matches!(
            parse_user_intent("github pe local llm search karo", &ctx).unwrap(),
            UserIntent::ResearchTopic { prefer_github: true, .. }
        ));
        assert!(matches!(
            parse_user_intent("bing pe search karke notes banao", &ctx).unwrap(),
            UserIntent::ResearchTopic { prefer_github: false, .. }
        ));
        assert_eq!(
            parse_user_intent("isme or kya add kar sakta hu?", &ctx).unwrap(),
            UserIntent::IdeaBrainstorm
        );
        assert_eq!(
            parse_user_intent("bugs check karo", &ctx).unwrap(),
            UserIntent::CompileDiagnostics
        );

        let mut hist = Vec::new();
        push_short_term_turn(
            &mut hist,
            ShortTermTurn {
                prompt: "audit MainActivity.kt".to_owned(),
                intent_kind: "check_summary".to_owned(),
                target_file: Some("MainActivity.kt".to_owned()),
                topic: None,
            },
        );
        assert_eq!(resolve_follow_up_prompt("isko fix karo", &hist), "fix MainActivity.kt");
    }
}
