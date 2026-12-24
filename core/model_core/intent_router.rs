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
    EditSingleFile { path: String, instruction: String },
    EditBatch { goal: String },
    VerifyBuild,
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

fn looks_like_path(token: &str) -> bool {
    if token.is_empty() || token.len() > 240 || token.contains("://") {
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

fn is_verify_request(trimmed: &str, lower: &str, validated_paths: &[String]) -> bool {
    let explicit_phrase = [
        "verify build",
        "check build",
        "run build check",
        "run check",
        "build check",
        "typecheck",
        "type-check",
        "cargo check",
        "compile",
        "does it compile",
        "does this compile",
        "check for errors",
        "build status",
        "check project",
        "check this project",
        "check the project",
        "check my project",
        "check folder",
        "check this folder",
        "check the folder",
        "check workspace",
        "chack project",
        "chack this project",
        "cek project",
        "cek this project",
        "audit project",
        "audit this project",
        "audit folder",
        "audit workspace",
        "inspect project",
        "inspect this project",
        "inspect the project",
        "inspect folder",
        "inspect this folder",
        "inspect workspace",
        "scan project",
        "scan this project",
        "scan folder",
        "scan this folder",
        "scan workspace",
        "project check",
        "folder check",
        "project audit",
        "project inspect",
        "project scan",
        "project dekho",
        "folder dekho",
        "workspace dekho",
        "project chack",
        "project cek",
        "check karo",
        "chack karo",
        "cek karo",
    ]
    .iter()
    .any(|p| contains_word_phrase(lower, p))
        || ["प्रोजेक्ट देखो", "फ़ोल्डर देखो", "चेक करो", "जाँचो", "प्रोजेक्ट जाँच"]
            .iter()
            .any(|p| trimmed.contains(p));

    if explicit_phrase {
        return true;
    }

    if !validated_paths.is_empty() {
        return ["verify", "audit", "chack", "cek"]
            .iter()
            .any(|v| contains_word_phrase(lower, v))
            && !is_create_request(lower)
            && !is_single_edit_request(lower)
            && !lower.starts_with("search ")
            && !lower.starts_with("find ")
            && !lower.starts_with("grep ");
    }

    let has_audit_verb = ["check", "chack", "cek", "audit", "scan", "verify"]
        .iter()
        .any(|v| contains_word_phrase(lower, v));
    if !has_audit_verb {
        return false;
    }

    !is_create_request(lower)
        && !lower.starts_with("search ")
        && !lower.starts_with("find ")
        && !lower.starts_with("grep ")
}

fn is_create_request(lower: &str) -> bool {
    if [
        "create file",
        "create a file",
        "create new",
        "create a ",
        "create an ",
        "create ",
        "new file",
        "new txt",
        "new text file",
        "add file",
        "add a file",
        "add new file",
        "add a new file",
        "make file",
        "make a file",
        "make a new",
        "make a txt",
        "make txt",
        "make new ",
        "scaffold ",
        "generate file",
    ]
    .iter()
    .any(|p| lower.starts_with(p) || lower.contains(p))
    {
        return true;
    }

    let has_create_verb = ["create", "make", "generate", "scaffold", "touch"]
        .iter()
        .any(|v| contains_word_phrase(lower, v));
    let has_file_noun = [
        "file", "txt", "text", "markdown", "md", "rust", "json", "toml", "yaml", "yml", "xml",
        "css", "notes", "note",
    ]
    .iter()
    .any(|n| contains_word_phrase(lower, n));

    has_create_verb && has_file_noun
}

fn infer_default_filename(lower: &str) -> &'static str {
    if contains_word_phrase(lower, "txt") || lower.contains("text file") || lower.contains(".txt")
    {
        return "notes.txt";
    }
    if contains_word_phrase(lower, "markdown") || lower.contains(".md") {
        return "notes.md";
    }
    if contains_word_phrase(lower, "rust") || lower.contains(".rs") {
        return "module.rs";
    }
    if contains_word_phrase(lower, "typescript") || lower.contains(".ts") {
        return "module.ts";
    }
    if lower.contains(".tsx") {
        return "Component.tsx";
    }
    if contains_word_phrase(lower, "javascript") || lower.contains(".js") {
        return "module.js";
    }
    if contains_word_phrase(lower, "kotlin") || lower.contains(".kt") {
        return "Module.kt";
    }
    if contains_word_phrase(lower, "java") || lower.contains(".java") {
        return "Module.java";
    }
    if contains_word_phrase(lower, "cpp") || lower.contains("c++") || lower.contains(".cpp") {
        return "module.cpp";
    }
    if contains_word_phrase(lower, "json") || lower.contains(".json") {
        return "config.json";
    }
    if contains_word_phrase(lower, "toml") || lower.contains(".toml") {
        return "config.toml";
    }
    if contains_word_phrase(lower, "yaml") || lower.contains(".yaml") || lower.contains(".yml") {
        return "config.yaml";
    }
    if contains_word_phrase(lower, "xml") || lower.contains(".xml") {
        return "config.xml";
    }
    if contains_word_phrase(lower, "css") || lower.contains(".css") {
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
        "add ",
    ]
    .iter()
    .any(|v| contains_word_phrase(lower, v.trim()))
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
            let rest = trimmed[prefix.len()..].trim();
            return rest
                .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '?'))
                .to_owned();
        }
    }
    trimmed.to_owned()
}

/// Parses natural language prompts and slash commands into a bounded `UserIntent`.
pub fn parse_user_intent(prompt: &str, ctx: &IntentContext<'_>) -> Result<UserIntent, IntentReject> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err(IntentReject::EmptyPrompt);
    }

    // 1. Explicit slash commands
    if matches!(trimmed, "/check" | "/verify" | "/build" | "/audit" | "/scan") {
        return Ok(UserIntent::VerifyBuild);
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
            validate_target_path(ctx, target, false)?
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

    if is_verify_request(trimmed, &lower, &validated_paths) {
        return Ok(UserIntent::VerifyBuild);
    }

    if is_create_request(&lower) {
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
            UserIntent::VerifyBuild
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
                UserIntent::VerifyBuild,
                "failed to route '{phrase}' to VerifyBuild"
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
    }
}
