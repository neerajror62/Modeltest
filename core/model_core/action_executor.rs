//! Phase 27 — Backend action executor routing `UserIntent` through existing
//! workspace security gates (`BackupGate`, `GrammarGuard`, `ChunkGate`, `edit_plan`,
//! `batch_planner_hook`, and `compiler_driver`) with zero raw telemetry leaks.

use crate::backup_gate::BackupGate;
use crate::batch_applier::PendingBatch;
use crate::batch_planner_hook::{
    coordinate_batch, EditIntent, MultiFileProposal, PlanBudget, TargetEditSpec,
};
use crate::chunk_gate::{ChunkGate, MAX_CHUNK_TOKENS};
use crate::compiler_driver::{BatchCheckStatus, CompilerDriver};
use crate::diff_builder::{build_diff, FileDiff};
use crate::edit_plan::{
    checked_target, is_project_relative, managed_workspace, read_text, MAX_FILE_BYTES,
};
use crate::engine_runner::{
    collect_workspace_file_summary, prepare_turn_context_with_file, RunnerControlSignal,
};
use crate::folder_workflow_scanner::{
    infer_project_purpose, scan_workspace_workflow, ProjectPurposeSummary,
};
use crate::grammar_guard::GrammarPolicy;
use crate::hindi_locale::{detect_locale, ReplyLocale};
use crate::improvement_advisor::{
    build_advisor_report, format_advisor_reply_with_workflows, AdvisorMode,
};
use crate::intent_router::{validate_target_path, IntentContext, UserIntent};
use crate::lang_rulebook::{describe_file_role, language_for_file, LanguageRulebook};
use crate::language_detector::detect_language_spec;
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use crate::repo_graph::{
    build_repo_graph, format_code_contents_summary, format_repo_graph_summary,
    inspect_code_contents,
};
use crate::self_improvement::{
    format_self_learning_status_with_docs, record_compile_scan_feedback, LearnedPatternsStore,
};
use crate::symbol_index::build_symbol_index;
use crate::web_workflow_trainer::{
    format_code_logic_explanation, format_learned_workflow_detail, format_matching_workflows_note,
    is_code_logic_query, WebWorkflowStore, MAX_REPO_FILE_BYTES,
};
const MAX_SCAFFOLD_FILES: usize = 6;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path};
use std::sync::{atomic::AtomicBool, Arc};

const MAX_SCAN_FILES: usize = 512;
const MAX_SCAN_DEPTH: usize = 16;
const MAX_SCAN_BYTES: usize = 2 * 1024 * 1024;
const MAX_READ_PREVIEW_LINES: usize = 60;
const MAX_SEARCH_HITS: usize = 15;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub reply: String,
    pub affected_files: Vec<String>,
    pub has_diff: bool,
}

pub struct ExecutedAction {
    pub result: ActionResult,
    pub diffs: Vec<FileDiff>,
    pub modified_contents: Vec<(String, String, String)>,
    pub pending_batch: Option<PendingBatch>,
}

pub struct ActionExecutionContext<'a> {
    pub guard: &'a PathGuard,
    pub root: &'a Path,
    pub workspace: &'a str,
    pub active_lang: &'a str,
    pub active_file: Option<&'a str>,
    pub dirty_files: &'a [String],
    pub budget: PlanBudget,
    pub proposed_content: Option<&'a str>,
}

fn is_dirty(target_rel: &str, workspace: &str, dirty_files: &[String]) -> bool {
    let target_key = normalize_key(target_rel);
    let prefixed_key = normalize_key(&format!("local_paths/workspaces/{workspace}/{target_rel}"));
    dirty_files.iter().any(|entry| {
        let key = normalize_key(entry);
        key == target_key || key == prefixed_key
    })
}

fn fence_language(rel_path: &str, fallback_lang: &str) -> &'static str {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("rs") => "rust",
        Some("ts" | "tsx" | "mts" | "cts") => "typescript",
        Some("js" | "jsx" | "mjs" | "cjs") => "javascript",
        Some("kt" | "kts") => "kotlin",
        Some("java") => "java",
        Some("cpp" | "cc" | "cxx" | "c" | "h" | "hpp") => "cpp",
        Some("json") => "json",
        Some("toml") => "toml",
        Some("yaml" | "yml") => "yaml",
        Some("md") => "markdown",
        Some("css") => "css",
        Some("xml") => "xml",
        Some("txt") => "txt",
        _ => match fallback_lang.to_ascii_lowercase().as_str() {
            "rust" => "rust",
            "kotlin" => "kotlin",
            "java" => "java",
            "cpp" | "c" => "cpp",
            "typescript" => "typescript",
            "javascript" => "javascript",
            _ => "txt",
        },
    }
}

fn validate_with_grammar_and_chunk_gate(
    guard: &PathGuard,
    rel_path: &str,
    active_lang: &str,
    content: &str,
) -> Result<(), String> {
    if content.len() > MAX_FILE_BYTES || content.contains('\0') {
        return Err("Generated content exceeds the allowed file limit.".to_owned());
    }
    let fence = fence_language(rel_path, active_lang);
    let policy = LanguageRulebook::load(guard, active_lang)
        .map(|book| GrammarPolicy::from_rulebook(&book))
        .unwrap_or_default();

    let mut pieces: Vec<String> = Vec::new();
    pieces.push(format!("```{fence}"));
    for line in content.lines() {
        pieces.push(format!("{line}\n"));
    }
    pieces.push("```".to_owned());

    let mut gate = ChunkGate::with_policy(MAX_CHUNK_TOKENS, policy);
    let mut idx = 0usize;
    while idx < pieces.len() {
        let end = (idx + MAX_CHUNK_TOKENS).min(pieces.len());
        let is_final = end == pieces.len();
        for token_id in idx..end {
            gate.push(token_id as u32)
                .map_err(|_| "Proposed edit exceeded syntax verification chunk limits.".to_owned())?;
        }
        gate.verify(is_final, |id| pieces.get(id as usize).map(String::as_str))
            .map_err(|_| {
                "Proposed edit failed syntax or bracket verification and was not written.".to_owned()
            })?;
        idx = end;
    }

    if !gate.has_complete_output() {
        return Err("Proposed edit left an unclosed block or string literal.".to_owned());
    }
    Ok(())
}

fn is_generic_create_goal(lower: &str) -> bool {
    lower.starts_with("create ")
        || lower.starts_with("make ")
        || lower.starts_with("new ")
        || lower.starts_with("add ")
        || lower.starts_with("generate ")
        || lower.starts_with("scaffold ")
}

fn synthesize_new_file_content(rel_path: &str, goal: &str, active_lang: &str) -> String {
    let raw_summary = goal
        .lines()
        .next()
        .unwrap_or("New workspace file")
        .trim()
        .replace("*/", "* /");
    let lower = raw_summary.to_ascii_lowercase();
    let generic = is_generic_create_goal(&lower);
    let summary = if generic { "New workspace file" } else { raw_summary.as_str() };

    match fence_language(rel_path, active_lang) {
        "rust" => format!("// {summary}\n\npub fn placeholder() -> bool {{\n    true\n}}\n"),
        "typescript" | "javascript" => {
            format!("// {summary}\n\nexport function run(): boolean {{\n  return true;\n}}\n")
        }
        "kotlin" => format!("// {summary}\n\nfun placeholder(): Boolean = true\n"),
        "java" => format!(
            "// {summary}\n\npublic final class GeneratedModule {{\n    public static boolean ready() {{ return true; }}\n}}\n"
        ),
        "cpp" => format!("// {summary}\n\ninline bool ready() {{ return true; }}\n"),
        "json" => "{\n  \"initialized\": true\n}\n".to_owned(),
        "toml" => format!("# {summary}\n"),
        "yaml" => format!("# {summary}\n"),
        "markdown" => {
            if generic {
                "# Notes\n".to_owned()
            } else {
                format!("# {summary}\n")
            }
        }
        "css" => format!("/* {summary} */\n\n:root {{}}\n"),
        "xml" => "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<root />\n".to_owned(),
        _ => {
            if generic {
                "Notes\n".to_owned()
            } else {
                format!("{summary}\n")
            }
        }
    }
}

fn apply_single_file_instruction(
    rel_path: &str,
    before: &str,
    instruction: &str,
    active_lang: &str,
) -> String {
    let note = instruction
        .lines()
        .next()
        .unwrap_or("Updated via chat")
        .trim()
        .replace("*/", "* /");
    let lang = fence_language(rel_path, active_lang);
    if lang == "json" {
        if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(before) {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("updatedNote".into(), serde_json::Value::String(note));
                if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                    return format!("{pretty}\n");
                }
            }
        }
        return before.to_owned();
    }

    let comment = match lang {
        "css" => format!("/* {note} */"),
        "xml" => format!("<!-- {note} -->"),
        "txt" => format!("# {note}"),
        _ => format!("// {note}"),
    };
    let trimmed = before.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        format!("{comment}\n")
    } else {
        format!("{trimmed}\n{comment}\n")
    }
}

fn ensure_creatable_target(
    guard: &PathGuard,
    root: &Path,
    workspace_root: &Path,
    rel_path: &str,
) -> Result<(), String> {
    if !is_project_relative(rel_path) {
        return Err("That file path is invalid or restricted.".to_owned());
    }
    let candidate = workspace_root.join(rel_path);
    if fs::symlink_metadata(&candidate).is_ok() {
        return Err("That file already exists. Ask to edit it instead of overwriting.".to_owned());
    }

    // Verify existing ancestor chain stays cleanly within managed workspace.
    let rel = Path::new(rel_path);
    let mut cursor = workspace_root.to_path_buf();
    for comp in rel.components() {
        let Component::Normal(seg) = comp else {
            return Err("That file path is invalid.".to_owned());
        };
        cursor.push(seg);
        if let Ok(meta) = fs::symlink_metadata(&cursor) {
            if meta.file_type().is_symlink() {
                return Err("Symlinks are not permitted in workspace targets.".to_owned());
            }
            if let Ok(canon) = cursor.canonicalize() {
                if !canon.starts_with(workspace_root) {
                    return Err("Target path escapes the active workspace.".to_owned());
                }
            }
        }
    }

    let root_canon = root
        .canonicalize()
        .map_err(|_| "Workspace storage is unavailable.".to_owned())?;
    let rel_to_root = candidate
        .strip_prefix(workspace_root)
        .map_err(|_| "Target path escapes the active workspace.".to_owned())?;
    let check = guard.check_path(&workspace_root.join(rel_to_root).to_string_lossy());
    if !check.allowed {
        return Err("Target path is blocked by workspace security policy.".to_owned());
    }
    let _ = root_canon;
    Ok(())
}

fn execute_read_file(ctx: &ActionExecutionContext<'_>, rel_path: &str) -> Result<ExecutedAction, String> {
    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    let full = checked_target(ctx.guard, ctx.root, &ws_root, rel_path)
        .map_err(|_| "This file is restricted or does not exist in the workspace.".to_owned())?;
    let raw = read_text(&full, MAX_FILE_BYTES)
        .map_err(|_| "Could not read this file cleanly as UTF-8 text.".to_owned())?;
    let redacted = redact_text(&raw, ctx.guard.restricted_paths(), ctx.root).redacted;
    let lines: Vec<&str> = redacted.lines().collect();
    let preview = lines
        .iter()
        .take(MAX_READ_PREVIEW_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let suffix = if lines.len() > MAX_READ_PREVIEW_LINES {
        format!("\n... ({} more lines)", lines.len() - MAX_READ_PREVIEW_LINES)
    } else {
        String::new()
    };
    let role = describe_file_role(rel_path);
    let reply = if lines.is_empty() {
        format!("{rel_path} ({}) is empty.", role.role_label)
    } else {
        format!(
            "{rel_path} — {} ({} lines):\n\n{preview}{suffix}",
            role.role_label,
            lines.len()
        )
    };
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: vec![rel_path.to_owned()],
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_search_code(ctx: &ActionExecutionContext<'_>, query: &str) -> Result<ExecutedAction, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: "Enter a symbol or text to search for.".to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    let query_lower = trimmed.to_ascii_lowercase();
    let mut stack = vec![(ws_root.clone(), 0usize)];
    let mut scanned_files = 0usize;
    let mut scanned_bytes = 0usize;
    let mut hits: Vec<String> = Vec::new();
    let mut matched_files: Vec<String> = Vec::new();

    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH || scanned_files >= MAX_SCAN_FILES || hits.len() >= MAX_SEARCH_HITS {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.flatten().collect();
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            if scanned_files >= MAX_SCAN_FILES || hits.len() >= MAX_SEARCH_HITS {
                break;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let Some(rel) = path
                .strip_prefix(&ws_root)
                .ok()
                .and_then(Path::to_str)
                .map(|s| s.replace('\\', "/"))
            else {
                continue;
            };
            if !is_project_relative(&rel) {
                continue;
            }
            if kind.is_dir() {
                if path.canonicalize().ok().as_ref() == Some(&path)
                    && ctx.guard.check_path(&path.to_string_lossy()).allowed
                {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let Ok(checked) = checked_target(ctx.guard, ctx.root, &ws_root, &rel) else {
                continue;
            };
            scanned_files += 1;
            let Ok(content) = read_text(&checked, 128 * 1024) else {
                continue;
            };
            scanned_bytes += content.len();
            if scanned_bytes > MAX_SCAN_BYTES {
                break;
            }
            let clean = redact_text(&content, ctx.guard.restricted_paths(), ctx.root).redacted;
            for (idx, line) in clean.lines().enumerate() {
                if line.to_ascii_lowercase().contains(&query_lower) {
                    let snippet: String = line.trim().chars().take(120).collect();
                    hits.push(format!("{rel}:{}: {snippet}", idx + 1));
                    if !matched_files.contains(&rel) && matched_files.len() < 10 {
                        matched_files.push(rel.clone());
                    }
                    if hits.len() >= MAX_SEARCH_HITS {
                        break;
                    }
                }
            }
        }
    }

    let reply = if hits.is_empty() {
        format!("No matches found for \"{trimmed}\" in workspace files.")
    } else {
        format!(
            "Found {} match{} for \"{trimmed}\":\n{}",
            hits.len(),
            if hits.len() == 1 { "" } else { "es" },
            hits.join("\n")
        )
    };

    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: matched_files,
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_create_file(
    ctx: &ActionExecutionContext<'_>,
    rel_path: &str,
    goal: &str,
) -> Result<ExecutedAction, String> {
    if is_dirty(rel_path, ctx.workspace, ctx.dirty_files) {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: format!("{rel_path} has unsaved editor changes. Save or discard them first."),
                affected_files: vec![rel_path.to_owned()],
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    ensure_creatable_target(ctx.guard, ctx.root, &ws_root, rel_path)?;

    let content = ctx
        .proposed_content
        .map(str::to_owned)
        .unwrap_or_else(|| synthesize_new_file_content(rel_path, goal, ctx.active_lang));
    validate_with_grammar_and_chunk_gate(ctx.guard, rel_path, ctx.active_lang, &content)?;

    let backups_check = ctx.guard.check_path("local_paths/backups");
    if !backups_check.allowed {
        return Err("Backup storage is unavailable.".to_owned());
    }
    let gate = BackupGate::new(ctx.root.join("local_paths/backups"));
    let full_workspace_rel = format!("local_paths/workspaces/{}/{rel_path}", ctx.workspace);
    gate.mutate_with_gate(ctx.guard, &full_workspace_rel, &content, true)?;

    let diff = build_diff(&full_workspace_rel, None, "", &content);
    let role = describe_file_role(rel_path);
    let reply = format!(
        "Created {rel_path} ({}, +{} line{}).",
        role.role_label,
        diff.additions,
        if diff.additions == 1 { "" } else { "s" }
    );
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: vec![rel_path.to_owned()],
            has_diff: true,
        },
        diffs: vec![diff],
        modified_contents: vec![(full_workspace_rel, String::new(), content)],
        pending_batch: None,
    })
}

fn sanitize_scaffold_rel_path(raw: &str) -> Option<String> {
    let norm = raw.trim().replace('\\', "/");
    let stripped = norm.trim_start_matches('/');
    if stripped.is_empty() || stripped.contains('\0') {
        return None;
    }
    let path = Path::new(stripped);
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(os) => {
                let seg = os.to_str()?;
                let lower = seg.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    ".env" | ".git" | "restricted_paths.json" | "local_paths" | "node_modules" | "target"
                ) {
                    return None;
                }
                parts.push(seg.to_owned());
            }
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn extract_mirror_repo_hint(prompt: &str) -> String {
    let trimmed = prompt.trim();
    for raw_tok in trimmed.split_whitespace() {
        let clean = raw_tok.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '"' | '\'' | '(' | ')' | '`'));
        if clean.contains('/') && !clean.contains("..") && !clean.starts_with('/') && !clean.ends_with('/') {
            let parts: Vec<&str> = clean.split('/').collect();
            if parts.len() == 2 && !parts[0].is_empty() && !parts[1].is_empty() {
                let first_lower = parts[0].to_ascii_lowercase();
                if !matches!(first_lower.as_str(), "folder" | "file" | "code" | "http:" | "https:") {
                    return clean.to_owned();
                }
            }
        }
    }
    let tokens: Vec<&str> = trimmed
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '"' | '\'' | '(' | ')' | '`')))
        .collect();
    for i in 0..tokens.len() {
        let low = tokens[i].to_ascii_lowercase();
        if (low == "name" || low == "named" || low == "from" || low == "mirror") && i + 1 < tokens.len() {
            let next = tokens[i + 1];
            let next_low = next.to_ascii_lowercase();
            if next.len() >= 2
                && !matches!(
                    next_low.as_str(),
                    "repo" | "repository" | "github" | "the" | "same" | "here" | "and" | "folder" | "files"
                )
            {
                return next.to_owned();
            }
        }
    }
    trimmed.to_owned()
}

fn pick_primary_mirror_entrypoint(created: &[String], entrypoints: &[String]) -> Option<usize> {
    if created.is_empty() {
        return None;
    }
    for ep in entrypoints {
        let ep_norm = ep.replace('\\', "/");
        if let Some(pos) = created.iter().position(|c| c.eq_ignore_ascii_case(&ep_norm)) {
            return Some(pos);
        }
    }
    const PREFERRED: &[&str] = &[
        "mainactivity.kt",
        "mainactivity.java",
        "main.kt",
        "main.rs",
        "lib.rs",
        "app.tsx",
        "main.tsx",
        "main.ts",
        "index.tsx",
        "index.ts",
        "index.js",
        "main.py",
        "main.go",
        "main.cpp",
        "main.c",
        "androidmanifest.xml",
        "readme.md",
    ];
    for pref in PREFERRED {
        if let Some(pos) = created.iter().position(|c| {
            let fname = c.rsplit('/').next().unwrap_or(c.as_str());
            fname.eq_ignore_ascii_case(pref)
        }) {
            return Some(pos);
        }
    }
    created.iter().position(|c| {
        let lower = c.to_ascii_lowercase();
        [".kt", ".java", ".rs", ".tsx", ".ts", ".js", ".py", ".go", ".cpp", ".c", ".xml"]
            .iter()
            .any(|ext| lower.ends_with(ext))
    }).or(Some(0))
}

fn format_missing_paths_note(missing: &[String]) -> String {
    if missing.is_empty() {
        return String::new();
    }
    let shown: Vec<&str> = missing.iter().take(12).map(|s| s.as_str()).collect();
    let extra = missing.len().saturating_sub(shown.len());
    if extra > 0 {
        format!(
            " Not fetched / missing ({}): {}, +{extra} more.",
            missing.len(),
            shown.join(", ")
        )
    } else {
        format!(
            " Not fetched / missing ({}): {}.",
            missing.len(),
            shown.join(", ")
        )
    }
}

fn execute_mirror_learned_repo(
    ctx: &ActionExecutionContext<'_>,
    query: &str,
) -> Result<ExecutedAction, String> {
    let web_store = WebWorkflowStore::load_or_default(ctx.guard, ctx.root);
    let hint = extract_mirror_repo_hint(query);
    let matched = web_store.match_for_prompt(&hint, 1);
    let matched = if matched.is_empty() && hint != query {
        web_store.match_for_prompt(query, 1)
    } else {
        matched
    };
    let Some(entry) = matched.first().copied() else {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: "No matching learned repository was found in local Training data. Index it first via Settings -> Training (Learn Workflow).".to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    };

    let Some(ref rw) = entry.repo_workflow else {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: format!(
                    "\"{}\" has no cached repository file snapshots yet. Re-index it via Settings -> Training (Learn Workflow) to mirror its real folders and code.",
                    entry.title
                ),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    };

    if rw.file_snapshots.is_empty() {
        let missing_note = format_missing_paths_note(&rw.file_tree);
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: format!(
                    "\"{}\" has no cached source file contents to mirror (generic boilerplate was not substituted). Re-index it via Settings -> Training.{missing_note}",
                    entry.title
                ),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    let backups_check = ctx.guard.check_path("local_paths/backups");
    if !backups_check.allowed {
        return Err("Backup storage is unavailable.".to_owned());
    }
    let gate = BackupGate::new(ctx.root.join("local_paths/backups"));

    let mut created = Vec::new();
    let mut updated = Vec::new();
    let mut skipped = 0usize;
    let mut affected = Vec::new();
    let mut diffs = Vec::new();
    let mut modified_contents = Vec::new();
    let mut written_paths_lower: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut total_lines = 0usize;

    for snap in &rw.file_snapshots {
        let Some(safe_rel) = sanitize_scaffold_rel_path(&snap.path) else {
            skipped += 1;
            continue;
        };
        let raw_body = if !snap.content.trim().is_empty() {
            snap.content.as_str()
        } else if !snap.code_excerpt.trim().is_empty() {
            snap.code_excerpt.as_str()
        } else {
            skipped += 1;
            continue;
        };
        let mut content = raw_body.to_owned();
        if content.len() > MAX_REPO_FILE_BYTES {
            let mut end = MAX_REPO_FILE_BYTES;
            while end > 0 && !content.is_char_boundary(end) {
                end -= 1;
            }
            content.truncate(end);
        }
        if !content.ends_with('\n') {
            content.push('\n');
        }

        if is_dirty(&safe_rel, ctx.workspace, ctx.dirty_files) {
            skipped += 1;
            continue;
        }
        let full_workspace_rel = format!("local_paths/workspaces/{}/{safe_rel}", ctx.workspace);
        if !ctx.guard.check_path(&full_workspace_rel).allowed {
            skipped += 1;
            continue;
        }
        let abs_target = ws_root.join(&safe_rel);
        let existed = abs_target.exists();
        let before = if existed {
            std::fs::read_to_string(&abs_target).unwrap_or_default()
        } else {
            String::new()
        };
        if existed && before == content {
            written_paths_lower.insert(safe_rel.to_ascii_lowercase());
            skipped += 1;
            continue;
        }
        if gate
            .mutate_with_gate(ctx.guard, &full_workspace_rel, &content, true)
            .is_err()
        {
            skipped += 1;
            continue;
        }
        let diff = build_diff(&full_workspace_rel, None, &before, &content);
        total_lines += diff.additions;
        diffs.push(diff);
        modified_contents.push((full_workspace_rel, before, content));
        written_paths_lower.insert(safe_rel.to_ascii_lowercase());
        if existed {
            updated.push(safe_rel.clone());
        } else {
            created.push(safe_rel.clone());
        }
        affected.push(safe_rel);
    }

    let missing_paths: Vec<String> = rw
        .file_tree
        .iter()
        .filter(|p| {
            let norm = p.replace('\\', "/").trim_start_matches('/').to_ascii_lowercase();
            !written_paths_lower.contains(&norm)
        })
        .cloned()
        .collect();
    let missing_note = format_missing_paths_note(&missing_paths);

    if affected.is_empty() {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: format!(
                    "Mirrored {} check: 0 new changes ({skipped} skipped/unchanged).{missing_note}",
                    entry.title
                ),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    if let Some(ep_idx) = pick_primary_mirror_entrypoint(&affected, &rw.entrypoints) {
        if ep_idx > 0 {
            let primary = affected.remove(ep_idx);
            affected.insert(0, primary);
        }
    }

    let preview_list: Vec<&str> = affected.iter().take(10).map(|s| s.as_str()).collect();
    let extra_created = affected.len().saturating_sub(preview_list.len());
    let file_summary = if extra_created > 0 {
        format!("{}, +{extra_created} more", preview_list.join(", "))
    } else {
        preview_list.join(", ")
    };

    let reply = format!(
        "Mirrored {} from {}: {} created, {} updated (backup saved), {} skipped (+{} line{}): {}.{missing_note}",
        affected.len(),
        entry.title,
        created.len(),
        updated.len(),
        skipped,
        total_lines,
        if total_lines == 1 { "" } else { "s" },
        file_summary
    );
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: true,
        },
        diffs,
        modified_contents,
        pending_batch: None,
    })
}

fn execute_create_from_learned_repo(
    ctx: &ActionExecutionContext<'_>,
    query: &str,
) -> Result<ExecutedAction, String> {
    let web_store = WebWorkflowStore::load_or_default(ctx.guard, ctx.root);
    let matched = web_store.match_for_prompt(query, 1);
    let Some(entry) = matched.first().copied() else {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: "No matching learned repository was found in local Training data. Index it first via Settings -> Training, or specify an explicit filename (for example: create notes.txt).".to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    };

    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    let backups_check = ctx.guard.check_path("local_paths/backups");
    if !backups_check.allowed {
        return Err("Backup storage is unavailable.".to_owned());
    }
    let gate = BackupGate::new(ctx.root.join("local_paths/backups"));

    // Build bounded (rel_path, content) candidates from stored per-file snapshots first,
    // falling back to clean starter files inferred from entrypoints / workspace modules.
    let mut candidates: Vec<(String, String)> = Vec::new();
    if let Some(ref rw) = entry.repo_workflow {
        for snap in rw.file_snapshots.iter().take(MAX_SCAFFOLD_FILES) {
            if let Some(safe_rel) = sanitize_scaffold_rel_path(&snap.path) {
                let raw_src = if !snap.content.trim().is_empty() {
                    snap.content.as_str()
                } else {
                    snap.code_excerpt.as_str()
                };
                let body = if raw_src.trim().is_empty() {
                    synthesize_new_file_content(&safe_rel, &entry.title, &snap.language)
                } else {
                    let mut bounded = raw_src.to_owned();
                    if bounded.len() > MAX_REPO_FILE_BYTES {
                        let mut end = MAX_REPO_FILE_BYTES;
                        while end > 0 && !bounded.is_char_boundary(end) {
                            end -= 1;
                        }
                        bounded.truncate(end);
                    }
                    if !bounded.ends_with('\n') {
                        bounded.push('\n');
                    }
                    bounded
                };
                if !candidates.iter().any(|(p, _)| p == &safe_rel) {
                    candidates.push((safe_rel, body));
                }
            }
        }
        if candidates.is_empty() {
            for ep in rw.entrypoints.iter().take(MAX_SCAFFOLD_FILES) {
                if let Some(safe_rel) = sanitize_scaffold_rel_path(ep) {
                    if !candidates.iter().any(|(p, _)| p == &safe_rel) {
                        let body = synthesize_new_file_content(&safe_rel, &entry.title, ctx.active_lang);
                        candidates.push((safe_rel, body));
                    }
                }
            }
        }
        if candidates.is_empty() {
            for module in rw.workspace_modules.iter().take(MAX_SCAFFOLD_FILES) {
                let raw = format!("{module}/mod.rs");
                if let Some(safe_rel) = sanitize_scaffold_rel_path(&raw) {
                    if !candidates.iter().any(|(p, _)| p == &safe_rel) {
                        let body = synthesize_new_file_content(&safe_rel, &entry.title, "rust");
                        candidates.push((safe_rel, body));
                    }
                }
            }
        }
    }

    if candidates.is_empty() {
        let slug: String = entry
            .title
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(24)
            .collect();
        let fallback_name = if slug.is_empty() {
            "learned_workflow.md".to_owned()
        } else {
            format!("{}_notes.md", slug.to_ascii_lowercase())
        };
        let body = format!(
            "# {}\n\nSource: {}\n\n{}\n",
            entry.title, entry.url, entry.summary
        );
        candidates.push((fallback_name, body));
    }

    let mut affected = Vec::new();
    let mut diffs = Vec::new();
    let mut modified_contents = Vec::new();
    let mut total_lines = 0usize;

    for (rel_path, content) in candidates.into_iter().take(MAX_SCAFFOLD_FILES) {
        if is_dirty(&rel_path, ctx.workspace, ctx.dirty_files) {
            continue;
        }
        if ensure_creatable_target(ctx.guard, ctx.root, &ws_root, &rel_path).is_err() {
            continue;
        }
        let full_workspace_rel = format!("local_paths/workspaces/{}/{rel_path}", ctx.workspace);
        if gate
            .mutate_with_gate(ctx.guard, &full_workspace_rel, &content, true)
            .is_err()
        {
            continue;
        }
        let diff = build_diff(&full_workspace_rel, None, "", &content);
        total_lines += diff.additions;
        diffs.push(diff);
        modified_contents.push((full_workspace_rel, String::new(), content));
        affected.push(rel_path);
    }

    if affected.is_empty() {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: format!(
                    "Matching files from {} already exist or are blocked in the active workspace.",
                    entry.title
                ),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let reply = format!(
        "Created {} file{} from {} (+{} line{}): {}.",
        affected.len(),
        if affected.len() == 1 { "" } else { "s" },
        entry.title,
        total_lines,
        if total_lines == 1 { "" } else { "s" },
        affected.join(", ")
    );
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: true,
        },
        diffs,
        modified_contents,
        pending_batch: None,
    })
}

fn execute_edit_single_file(
    ctx: &ActionExecutionContext<'_>,
    rel_path: &str,
    instruction: &str,
) -> Result<ExecutedAction, String> {
    if is_dirty(rel_path, ctx.workspace, ctx.dirty_files) {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: format!(
                    "{rel_path} has unsaved changes in the editor. Save or discard them before applying a chat edit."
                ),
                affected_files: vec![rel_path.to_owned()],
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    let resolved = checked_target(ctx.guard, ctx.root, &ws_root, rel_path)
        .map_err(|_| "This file is restricted or unavailable for editing.".to_owned())?;
    let before = read_text(&resolved, MAX_FILE_BYTES)
        .map_err(|_| "Could not read the target file cleanly.".to_owned())?;
    let after = ctx
        .proposed_content
        .map(str::to_owned)
        .unwrap_or_else(|| apply_single_file_instruction(rel_path, &before, instruction, ctx.active_lang));

    if before == after {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: format!("No changes were needed for {rel_path}."),
                affected_files: vec![rel_path.to_owned()],
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    validate_with_grammar_and_chunk_gate(ctx.guard, rel_path, ctx.active_lang, &after)?;

    let backups_check = ctx.guard.check_path("local_paths/backups");
    if !backups_check.allowed {
        return Err("Backup storage is unavailable.".to_owned());
    }
    let gate = BackupGate::new(ctx.root.join("local_paths/backups"));
    let full_workspace_rel = format!("local_paths/workspaces/{}/{rel_path}", ctx.workspace);
    gate.mutate_with_gate(ctx.guard, &full_workspace_rel, &after, true)?;

    let diff = build_diff(&full_workspace_rel, None, &before, &after);
    let reply = format!(
        "Updated {rel_path} (+{} / -{} lines).",
        diff.additions, diff.deletions
    );
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: vec![rel_path.to_owned()],
            has_diff: true,
        },
        diffs: vec![diff],
        modified_contents: vec![(full_workspace_rel, before, after)],
        pending_batch: None,
    })
}

fn execute_edit_batch(
    ctx: &ActionExecutionContext<'_>,
    goal: &str,
) -> Result<ExecutedAction, String> {
    let files = collect_workspace_file_summary(ctx.guard, ctx.root, ctx.workspace);
    let mut targets = Vec::new();
    let comment_task = goal
        .lines()
        .last()
        .unwrap_or(goal)
        .trim()
        .replace("*/", "* /");

    // Extract explicit target filenames if present (from `/batch file1 file2\ntask` or prompt).
    let mut candidate_paths: Vec<String> = Vec::new();
    if let Some(rest) = goal.strip_prefix("/batch ") {
        if let Some((first_line, _)) = rest.split_once('\n') {
            let intent_ctx = IntentContext {
                guard: ctx.guard,
                workspace_root: Some(ctx.root),
                workspace_id: ctx.workspace,
                active_file: ctx.active_file,
                workspace_files: &files,
            };
            for tok in first_line.split_whitespace() {
                if let Ok(valid) = validate_target_path(&intent_ctx, tok, false) {
                    if !candidate_paths.contains(&valid) {
                        candidate_paths.push(valid);
                    }
                }
            }
        }
    }
    if candidate_paths.is_empty() {
        for rel in &files {
            if is_project_relative(rel) && !is_dirty(rel, ctx.workspace, ctx.dirty_files) {
                candidate_paths.push(rel.clone());
                if candidate_paths.len() >= 2 {
                    break;
                }
            }
        }
    }

    if candidate_paths.len() < 2 {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: "Multi-file batch staging requires at least two editable workspace files.".to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    let mut diffs = Vec::new();
    let mut affected = Vec::new();

    for (index, rel) in candidate_paths
        .iter()
        .take(ctx.budget.max_files)
        .enumerate()
    {
        if is_dirty(rel, ctx.workspace, ctx.dirty_files) {
            return Ok(ExecutedAction {
                result: ActionResult {
                    reply: format!("{rel} has unsaved editor changes. Save or discard them before staging a batch."),
                    affected_files: vec![rel.clone()],
                    has_diff: false,
                },
                diffs: Vec::new(),
                modified_contents: Vec::new(),
                pending_batch: None,
            });
        }
        let Ok(full) = checked_target(ctx.guard, ctx.root, &ws_root, rel) else {
            continue;
        };
        let Ok(before) = read_text(&full, MAX_FILE_BYTES) else {
            continue;
        };
        let after = apply_single_file_instruction(rel, &before, &comment_task, ctx.active_lang);
        if before == after {
            continue;
        }
        validate_with_grammar_and_chunk_gate(ctx.guard, rel, ctx.active_lang, &after)?;
        let full_rel = format!("local_paths/workspaces/{}/{rel}", ctx.workspace);
        diffs.push(build_diff(&full_rel, None, &before, &after));
        affected.push(rel.clone());
        targets.push(TargetEditSpec {
            relative_path: rel.clone(),
            intent: EditIntent::Core,
            symbols: Vec::new(),
            edit_order_index: index,
            depends_on: Vec::new(),
            replacement: after,
        });
    }

    if targets.len() < 2 {
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: "Could not stage a multi-file batch without at least two distinct edits.".to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let plan = coordinate_batch(
        ctx.guard,
        ctx.root,
        ctx.workspace,
        ctx.active_lang,
        MultiFileProposal { targets },
        ctx.budget,
        || RunnerControlSignal::Continue,
    )
    .map_err(|_| "Could not validate a batch edit plan for these files.".to_owned())?;
    let pending = PendingBatch::stage(ctx.guard, ctx.root, plan)
        .map_err(|_| "Could not stage the batch plan for review.".to_owned())?;

    let reply = format!(
        "Staged {} files for batch review: {}.",
        affected.len(),
        affected.join(", ")
    );
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: true,
        },
        diffs,
        modified_contents: Vec::new(),
        pending_batch: Some(pending),
    })
}

fn execute_check_summary(
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ExecutedAction, String> {
    let files = collect_workspace_file_summary(ctx.guard, ctx.root, ctx.workspace);
    let workflow = scan_workspace_workflow(ctx.guard, ctx.root, ctx.workspace).ok();
    let locale = detect_locale(original_prompt);

    if files.is_empty() && workflow.as_ref().is_none_or(|w| w.total_files_scanned == 0) {
        let reply = match locale {
            ReplyLocale::HindiDevanagari => "इस कार्यक्षेत्र में कोई प्रोजेक्ट फ़ाइल नहीं मिली। शुरू करने के लिए फ़ाइल बनाएँ या फ़ोल्डर खोलें।",
            ReplyLocale::Hinglish => "Is workspace mein abhi koi project file nahi mili. Shuru karne ke liye nayi file banayein ya folder kholein.",
            ReplyLocale::English => "No project files were found in this workspace yet. Create a file or open a project folder to inspect it.",
        };
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: reply.to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let mut lang_counts: std::collections::BTreeMap<String, usize> = workflow
        .as_ref()
        .map(|w| w.language_counts.clone())
        .unwrap_or_default();
    if lang_counts.is_empty() {
        for rel in &files {
            let spec = detect_language_spec(rel);
            *lang_counts.entry(spec.language.to_owned()).or_insert(0) += 1;
        }
    }
    let total_files = workflow
        .as_ref()
        .map(|w| w.total_files_scanned)
        .filter(|&n| n > 0)
        .unwrap_or(files.len());

    let mut lang_pairs: Vec<(String, usize)> = lang_counts.into_iter().collect();
    lang_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let main_langs = if lang_pairs.is_empty() {
        "plain-text".to_owned()
    } else {
        lang_pairs
            .iter()
            .take(4)
            .map(|(lang, count)| format!("{lang} ({count})"))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut source_paths: Vec<String> = files
        .iter()
        .filter(|rel| {
            language_for_file(rel).is_some()
                || matches!(
                    detect_language_spec(rel).language,
                    "rust" | "kotlin" | "java" | "typescript" | "javascript" | "c" | "cpp" | "json" | "python" | "go" | "css" | "html" | "xml"
                )
        })
        .cloned()
        .collect();
    if source_paths.is_empty() {
        source_paths = files.iter().take(8).cloned().collect();
    }

    let path_refs: Vec<&str> = source_paths.iter().map(String::as_str).collect();
    let mut driver = CompilerDriver::default();
    let diagnostics = driver.verify_batch_targets(
        ctx.guard,
        ctx.root,
        ctx.workspace,
        &path_refs,
        ctx.active_lang,
        Arc::new(AtomicBool::new(false)),
    );

    let mut passed = 0usize;
    let mut issues = Vec::new();
    let mut checked = Vec::new();
    for diag in &diagnostics {
        checked.push(diag.relative_path.clone());
        match diag.status {
            BatchCheckStatus::Passed => passed += 1,
            BatchCheckStatus::Failed => {
                if let Some(line) = diag.line {
                    issues.push(format!("{} (line {line})", diag.relative_path));
                } else {
                    issues.push(diag.relative_path.clone());
                }
            }
            BatchCheckStatus::TimedOut => issues.push(format!("{} (timed out)", diag.relative_path)),
            BatchCheckStatus::Cancelled => issues.push(format!("{} (cancelled)", diag.relative_path)),
            BatchCheckStatus::Unsupported | BatchCheckStatus::Unavailable => {}
        }
    }

    let affected = if !checked.is_empty() {
        checked
    } else {
        files.iter().take(10).cloned().collect()
    };

    let ws_prefix = format!("local_paths/workspaces/{}/", ctx.workspace.trim());
    let active_part = ctx
        .active_file
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let unix = s.replace('\\', "/");
            unix.strip_prefix(&ws_prefix).unwrap_or(&unix).to_owned()
        });

    let verification_line = if !issues.is_empty() {
        format!("Issues found in: {}.", issues.join(", "))
    } else if passed > 0 {
        format!(
            "Checks passed for {passed} file{}.",
            if passed == 1 { "" } else { "s" }
        )
    } else {
        "Structure looks clean across the scanned workspace files.".to_owned()
    };

    let purpose = workflow
        .as_ref()
        .map(|w| w.purpose.clone())
        .unwrap_or_else(|| infer_project_purpose(&files, &[], &[]));
    let purpose_lead = format_purpose_lead_line(locale, &purpose);
    let subsystems_note = if purpose.subsystems.is_empty() {
        String::new()
    } else {
        let top: Vec<&str> = purpose.subsystems.iter().take(3).map(String::as_str).collect();
        match locale {
            ReplyLocale::HindiDevanagari => format!("\nमुख्य हिस्से: {}।", top.join("; ")),
            ReplyLocale::Hinglish => format!("\nSubsystems: {}.", top.join("; ")),
            ReplyLocale::English => format!("\nSubsystems: {}.", top.join("; ")),
        }
    };

    let mut reply = match locale {
        ReplyLocale::HindiDevanagari => {
            let active_str = active_part
                .as_deref()
                .map(|p| format!(" खुली फ़ाइल: {p}।"))
                .unwrap_or_default();
            let status_hi = if !issues.is_empty() {
                format!("समस्याएँ मिलीं: {}।", issues.join(", "))
            } else if passed > 0 {
                format!("{passed} फ़ाइलों की जाँच सफल रही।")
            } else {
                "सभी जाँची गई फ़ाइलें व्यवस्थित दिख रही हैं।".to_owned()
            };
            format!(
                "{purpose_lead}{subsystems_note}\nप्रोजेक्ट जाँच ({total_files} फ़ाइलें): मुख्य भाषाएँ: {main_langs}।{active_str} {status_hi}\nअगला कदम: किसी फ़ाइल को पढ़ने, बदलने, या कंपाइल स्कैन चलाने के लिए कहें।"
            )
        }
        ReplyLocale::Hinglish => {
            let active_str = active_part
                .as_deref()
                .map(|p| format!(" Active file: {p}."))
                .unwrap_or_default();
            let status_hg = if !issues.is_empty() {
                format!("Issues mile: {}.", issues.join(", "))
            } else if passed > 0 {
                format!("{passed} file{} ke checks pass hue.", if passed == 1 { "" } else { "s" })
            } else {
                "Scanned workspace files clean dikh rahi hain.".to_owned()
            };
            format!(
                "{purpose_lead}{subsystems_note}\nProject check ({total_files} files): Main languages: {main_langs}.{active_str} {status_hg}\nNext: kisi file ko read/edit karne, compile errors dekhne, ya nayi file banane ko bolein."
            )
        }
        ReplyLocale::English => {
            let active_str = active_part
                .as_deref()
                .map(|p| format!(" Open file: {p}."))
                .unwrap_or_default();
            format!(
                "{purpose_lead}{subsystems_note}\nProject check ({total_files} file{}): Main languages: {main_langs}.{active_str} {verification_line}\nNext: ask me to read or edit any file, search for symbols, or run a compile scan.",
                if total_files == 1 { "" } else { "s" }
            )
        }
    };

    if let Ok(code_report) = inspect_code_contents(
        ctx.guard,
        ctx.root,
        ctx.workspace,
        ctx.active_file,
        original_prompt,
        6,
    ) {
        let code_summary = format_code_contents_summary(&code_report, locale);
        if !code_summary.is_empty() {
            reply.push_str("\n\n");
            reply.push_str(&code_summary);
        }
    }

    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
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
                    "Yeh project{name_label} ek video editing aur media processing engine hai (decoding, timeline tracks, GPU/frame rendering, audio/subtitles, aur media export ke liye)."
                ),
                "ai-workbench" => format!(
                    "Yeh project{name_label} ek local-first AI coding workbench hai jisme Rust core (inference, security, diagnostics) aur Tauri + React multi-pane IDE hai."
                ),
                "compiler-tooling" => format!(
                    "Yeh project{name_label} ek compiler aur static-analysis codebase hai jo code parse karke syntax aur errors check karta hai."
                ),
                "ui-app" => format!(
                    "Yeh project{name_label} ek interactive desktop/web UI application hai jo modular components aur host bridge par chalta hai."
                ),
                "mobile-android" => format!(
                    "Yeh project{name_label} ek Android/JVM application hai jisme Gradle build targets aur native/platform modules hain."
                ),
                "game-engine" => format!(
                    "Yeh project{name_label} ek 3D/game simulation engine hai jo scenes, shaders/rendering, aur frame updates handle karta hai."
                ),
                "cli-tool" => format!(
                    "Yeh project{name_label} ek command-line developer tool hai jo subcommands aur automated workflows chalata hai."
                ),
                "backend-service" => format!(
                    "Yeh project{name_label} ek backend service hai jo API routes, validation, aur data operations handle karti hai."
                ),
                "workspace-config" => format!(
                    "Yeh workspace{name_label} project configuration, graph metadata, aur workspace rules store karta hai."
                ),
                _ => format!(
                    "Yeh project{name_label} ek software codebase hai jisme modular source files aur manifests hain."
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
                    "यह प्रोजेक्ट{name_label} एक लोकल-फ़र्स्ट AI कोडिंग वर्कबेंच है जिसमें Rust कोर और Tauri + React UI शामिल है।"
                ),
                "compiler-tooling" => format!(
                    "यह प्रोजेक्ट{name_label} एक कंपाइलर/स्टैटिक-एनालिसिस कोडबेस है जो सोर्स कोड पार्स करके सिंटैक्स व एरर जाँचता है।"
                ),
                "ui-app" => format!(
                    "यह प्रोजेक्ट{name_label} एक इंटरैक्टिव डेस्कटॉप/वेब UI एप्लिकेशन है।"
                ),
                "mobile-android" => format!(
                    "यह प्रोजेक्ट{name_label} एक Android/JVM एप्लिकेशन है जिसमें Gradle बिल्ड और नेटिव मॉड्यूल हैं।"
                ),
                "game-engine" => format!(
                    "यह प्रोजेक्ट{name_label} एक 3D/गेम सिमुलेशन इंजन है।"
                ),
                "cli-tool" => format!(
                    "यह प्रोजेक्ट{name_label} एक कमांड-लाइन डेवलपर टूल है।"
                ),
                "backend-service" => format!(
                    "यह प्रोजेक्ट{name_label} एक बैकएंड सर्विस है।"
                ),
                "workspace-config" => format!(
                    "यह कार्यक्षेत्र{name_label} प्रोजेक्ट कॉन्फ़िगरेशन और नियम सहेजता है।"
                ),
                _ => format!("यह प्रोजेक्ट{name_label} एक सॉफ़्टवेयर कोडबेस है।"),
            };
            format!("{base}{notes_suffix}")
        }
    }
}

fn collect_key_directories(files: &[String]) -> Vec<String> {
    let mut dirs = Vec::new();
    let priority = [
        "src-tauri",
        "crates",
        "app_ui_windows",
        "core",
        "src",
        "app",
        "packages",
        "tests",
    ];
    for p in priority {
        if files.iter().any(|f| {
            let norm = f.replace('\\', "/");
            norm.starts_with(&format!("{p}/")) || norm.contains(&format!("/{p}/"))
        }) && !dirs.iter().any(|d| d == p)
        {
            dirs.push(p.to_owned());
        }
    }
    for f in files {
        let norm = f.replace('\\', "/");
        if let Some((top, _)) = norm.split_once('/') {
            if !top.is_empty() && !dirs.iter().any(|d| d == top) && dirs.len() < 8 {
                dirs.push(top.to_owned());
            }
        }
    }
    dirs
}

fn describe_build_test_flow(
    ctx: &ActionExecutionContext<'_>,
    files: &[String],
    manifests: &[String],
) -> Vec<String> {
    let mut flow = Vec::new();
    let ws_root = managed_workspace(ctx.guard, ctx.root, ctx.workspace).ok();

    let has_manifest = |name: &str| {
        manifests.iter().chain(files.iter()).any(|p| {
            p.replace('\\', "/")
                .rsplit('/')
                .next()
                .is_some_and(|b| b.eq_ignore_ascii_case(name))
        })
    };

    let has_src_tauri = files
        .iter()
        .any(|f| f.replace('\\', "/").contains("src-tauri/"));
    let has_crates = files
        .iter()
        .any(|f| f.replace('\\', "/").starts_with("crates/") || f.contains("/crates/"));
    let has_ui_win = files
        .iter()
        .any(|f| f.replace('\\', "/").starts_with("app_ui_windows/"));

    if has_manifest("Cargo.toml") {
        let mut is_cargo_ws = has_crates;
        if let Some(ws) = &ws_root {
            for rel in manifests.iter().filter(|m| m.to_ascii_lowercase().ends_with("cargo.toml")) {
                if let Ok(full) = checked_target(ctx.guard, ctx.root, ws, rel) {
                    if let Ok(txt) = read_text(&full, 64 * 1024) {
                        if txt.contains("[workspace]") {
                            is_cargo_ws = true;
                        }
                    }
                }
            }
        }
        if has_src_tauri {
            flow.push("Rust backend + Tauri desktop bridge (typecheck/compile & unit tests via Cargo)".to_owned());
        } else if is_cargo_ws {
            flow.push("Cargo workspace (multi-crate build checks & unit tests)".to_owned());
        } else {
            flow.push("Rust Cargo package (build checks & unit tests)".to_owned());
        }
    }

    if has_manifest("package.json") {
        let mut script_names: Vec<String> = Vec::new();
        if let Some(ws) = &ws_root {
            for rel in manifests.iter().filter(|m| m.to_ascii_lowercase().ends_with("package.json")) {
                if let Ok(full) = checked_target(ctx.guard, ctx.root, ws, rel) {
                    if let Ok(txt) = read_text(&full, 64 * 1024) {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                            if let Some(scripts) = val.get("scripts").and_then(|s| s.as_object()) {
                                for key in ["dev", "build", "lint", "test", "typecheck"] {
                                    if scripts.contains_key(key)
                                        && !script_names.iter().any(|k| k == key)
                                    {
                                        script_names.push(key.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let scope = if has_ui_win {
            "Frontend UI (`app_ui_windows`)"
        } else {
            "Node/TypeScript bundle"
        };
        if script_names.is_empty() {
            flow.push(format!("{scope} managed via `package.json`"));
        } else {
            flow.push(format!(
                "{scope} scripts in `package.json` ({})",
                script_names.join(", ")
            ));
        }
    }

    if manifests
        .iter()
        .chain(files.iter())
        .any(|m| m.to_ascii_lowercase().contains("build.gradle"))
    {
        flow.push("Android/JVM project built & tested via Gradle (`build.gradle*`)".to_owned());
    }

    if has_manifest("CMakeLists.txt") {
        flow.push("C/C++ targets configured & built via `CMakeLists.txt`".to_owned());
    }

    if has_manifest("pyproject.toml") || has_manifest("requirements.txt") {
        flow.push("Python project verified via module compilation/tests".to_owned());
    }

    if has_manifest("go.mod") {
        flow.push("Go module built & tested via `go.mod`".to_owned());
    }

    if flow.is_empty() {
        flow.push("File-level inspection, syntax checks, and staged workspace diffs".to_owned());
    }
    flow
}

fn execute_learn_workflow(
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ExecutedAction, String> {
    let files = collect_workspace_file_summary(ctx.guard, ctx.root, ctx.workspace);
    let workflow = scan_workspace_workflow(ctx.guard, ctx.root, ctx.workspace).ok();
    let locale = detect_locale(original_prompt);

    if files.is_empty() && workflow.as_ref().is_none_or(|w| w.total_files_scanned == 0) {
        let reply = match locale {
            ReplyLocale::HindiDevanagari => "अभी कोई प्रोजेक्ट फ़ोल्डर या फ़ाइलें लोड नहीं हैं। बाईं ओर से फ़ोल्डर खोलें या नई फ़ाइल बनाएँ।",
            ReplyLocale::Hinglish => "Abhi koi project folder ya files load nahi hain. Left side se Open Folder karke folder kholein ya nayi file banayein.",
            ReplyLocale::English => "No project folder or files are loaded yet. Open a folder from the Explorer or create a file so I can inspect the project.",
        };
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: reply.to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let mut lang_counts: std::collections::BTreeMap<String, usize> = workflow
        .as_ref()
        .map(|w| w.language_counts.clone())
        .unwrap_or_default();
    let mut manifests: Vec<String> = workflow
        .as_ref()
        .map(|w| w.manifests.clone())
        .unwrap_or_default();
    let mut entrypoints: Vec<String> = workflow
        .as_ref()
        .map(|w| w.entrypoints.clone())
        .unwrap_or_default();

    for rel in &files {
        let spec = detect_language_spec(rel);
        if workflow.as_ref().is_none_or(|w| w.language_counts.is_empty()) {
            *lang_counts.entry(spec.language.to_owned()).or_insert(0) += 1;
        }
        let base = rel.rsplit(['/', '\\']).next().unwrap_or(rel).to_ascii_lowercase();
        let is_manifest = matches!(
            base.as_str(),
            "cargo.toml"
                | "package.json"
                | "tsconfig.json"
                | "cmakelists.txt"
                | "build.gradle"
                | "build.gradle.kts"
                | "settings.gradle"
                | "settings.gradle.kts"
                | "pyproject.toml"
                | "go.mod"
        );
        if is_manifest && !manifests.contains(rel) && manifests.len() < 12 {
            manifests.push(rel.clone());
        }
        if matches!(
            base.as_str(),
            "main.rs" | "lib.rs" | "app.tsx" | "main.tsx" | "index.ts" | "index.html"
        ) && !entrypoints.contains(rel)
            && entrypoints.len() < 10
        {
            entrypoints.push(rel.clone());
        }
    }

    let total_files = workflow
        .as_ref()
        .map(|w| w.total_files_scanned)
        .filter(|&n| n > 0)
        .unwrap_or(files.len());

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

    let key_dirs = collect_key_directories(&files);
    let dirs_text = if key_dirs.is_empty() {
        "workspace root".to_owned()
    } else {
        key_dirs.join(", ")
    };
    let manifests_text = if manifests.is_empty() {
        "none detected".to_owned()
    } else {
        manifests.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
    };
    let entry_text = if entrypoints.is_empty() {
        "none detected".to_owned()
    } else {
        entrypoints.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
    };
    let flow_steps = describe_build_test_flow(ctx, &files, &manifests);
    let purpose = workflow
        .as_ref()
        .map(|w| w.purpose.clone())
        .unwrap_or_else(|| infer_project_purpose(&files, &[], &entrypoints));
    let purpose_lead = format_purpose_lead_line(locale, &purpose);
    let subsystems_text = if purpose.subsystems.is_empty() {
        "modular workspace files".to_owned()
    } else {
        purpose.subsystems.join("; ")
    };

    let mut reply = match locale {
        ReplyLocale::HindiDevanagari => format!(
            "{purpose_lead}\n- मुख्य हिस्से: {subsystems_text}\n- डेटा प्रवाह: {}\n- मुख्य फ़ोल्डर: {dirs_text}\n- भाषाएँ ({total_files} फ़ाइलें): {langs_text}\n- मैनिफ़ेस्ट: {manifests_text}\n- एंट्रीपॉइंट: {entry_text}\n- बिल्ड/टेस्ट प्रवाह: {}\nअगला कदम: किसी मॉड्यूल को पढ़ने, बदलने या कंपाइल स्कैन चलाने को कहें।",
            purpose.data_flow,
            flow_steps.join("; ")
        ),
        ReplyLocale::Hinglish => format!(
            "{purpose_lead}\n- Subsystems: {subsystems_text}\n- Data flow: {}\n- Key folders: {dirs_text}\n- Languages ({total_files} files): {langs_text}\n- Manifests: {manifests_text}\n- Entrypoints: {entry_text}\n- Build & test flow: {}\nNext: kisi subsystem/file ko read karne, edit karne, ya compile scan chalane ko bolein.",
            purpose.data_flow,
            flow_steps.join("; ")
        ),
        ReplyLocale::English => format!(
            "{purpose_lead}\n- Subsystems: {subsystems_text}\n- Data flow: {}\n- Key folders ({total_files} file{}): {dirs_text}\n- Languages: {langs_text}\n- Manifests: {manifests_text}\n- Entrypoints: {entry_text}\n- Build & test flow: {}\nNext: ask to inspect any subsystem, search a symbol, or run a compile scan.",
            purpose.data_flow,
            if total_files == 1 { "" } else { "s" },
            flow_steps.join("; ")
        ),
    };

    if let Ok(code_report) = inspect_code_contents(
        ctx.guard,
        ctx.root,
        ctx.workspace,
        ctx.active_file,
        original_prompt,
        6,
    ) {
        let code_summary = format_code_contents_summary(&code_report, locale);
        if !code_summary.is_empty() {
            reply.push_str("\n\n");
            reply.push_str(&code_summary);
        }
    }

    let mut affected = Vec::new();
    for m in manifests.into_iter().chain(entrypoints.into_iter()) {
        if !affected.contains(&m) && affected.len() < 12 {
            affected.push(m);
        }
    }
    if affected.is_empty() {
        affected = files.into_iter().take(8).collect();
    }

    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_compile_diagnostics(
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ExecutedAction, String> {
    let report = crate::project_scanner::scan_workspace(ctx.guard, ctx.root, ctx.workspace)?;
    let locale = detect_locale(original_prompt);

    if report.scanned_files == 0 {
        let reply = match locale {
            ReplyLocale::HindiDevanagari => "स्कैन करने के लिए कोई प्रोजेक्ट फ़ाइल नहीं मिली। पहले फ़ोल्डर खोलें या फ़ाइल बनाएँ।",
            ReplyLocale::Hinglish => "Scan karne ke liye koi project file nahi mili. Pehle folder kholein ya file banayein.",
            ReplyLocale::English => "No project files were found to scan. Open a folder or create files first.",
        };
        return Ok(ExecutedAction {
            result: ActionResult {
                reply: reply.to_owned(),
                affected_files: Vec::new(),
                has_diff: false,
            },
            diffs: Vec::new(),
            modified_contents: Vec::new(),
            pending_batch: None,
        });
    }

    let mut affected = Vec::new();
    for item in report.errors.iter().chain(report.unresolved.iter()) {
        if !affected.contains(&item.file_path) && affected.len() < 15 {
            affected.push(item.file_path.clone());
        }
    }

    let reply = if report.total_issues() == 0 {
        match locale {
            ReplyLocale::HindiDevanagari => format!(
                "प्रोजेक्ट स्कैन पूरा हुआ ({} फ़ाइलें जाँची गईं): कोई सिंटैक्स एरर या अनसुलझा रेफ़रेंस नहीं मिला।",
                report.scanned_files
            ),
            ReplyLocale::Hinglish => format!(
                "Compile scan complete ({} files checked): koi syntax error ya unresolved reference nahi mila.",
                report.scanned_files
            ),
            ReplyLocale::English => format!(
                "Compile scan complete ({} file{} checked): no syntax errors or unresolved references found.",
                report.scanned_files,
                if report.scanned_files == 1 { "" } else { "s" }
            ),
        }
    } else {
        let mut sections = Vec::new();
        let header = match locale {
            ReplyLocale::HindiDevanagari => format!(
                "प्रोजेक्ट स्कैन ({} फ़ाइलें): {} त्रुटियाँ, {} अनसुलझे आइटम।",
                report.scanned_files,
                report.errors.len(),
                report.unresolved.len()
            ),
            ReplyLocale::Hinglish => format!(
                "Compile scan ({} files): {} error(s), {} unresolved item(s).",
                report.scanned_files,
                report.errors.len(),
                report.unresolved.len()
            ),
            ReplyLocale::English => format!(
                "Compile scan ({} file{} checked): {} error{}, {} unresolved.",
                report.scanned_files,
                if report.scanned_files == 1 { "" } else { "s" },
                report.errors.len(),
                if report.errors.len() == 1 { "" } else { "s" },
                report.unresolved.len()
            ),
        };
        sections.push(header);

        if !report.errors.is_empty() {
            sections.push("Errors:".to_owned());
            for diag in report.errors.iter().take(12) {
                sections.push(format!("- {}:{} — {}", diag.file_path, diag.line, diag.reason));
            }
            if report.errors.len() > 12 {
                sections.push(format!("- ...and {} more error(s)", report.errors.len() - 12));
            }
        }
        if !report.unresolved.is_empty() {
            sections.push("Unresolved:".to_owned());
            for diag in report.unresolved.iter().take(12) {
                sections.push(format!("- {}:{} — {}", diag.file_path, diag.line, diag.reason));
            }
            if report.unresolved.len() > 12 {
                sections.push(format!(
                    "- ...and {} more unresolved item(s)",
                    report.unresolved.len() - 12
                ));
            }
        }
        sections.join("\n")
    };

    let top_area = report
        .errors
        .first()
        .or_else(|| report.unresolved.first())
        .map(|d| d.file_path.as_str());
    record_compile_scan_feedback(
        ctx.guard,
        ctx.root,
        report.scanned_files,
        report.errors.len(),
        report.unresolved.len(),
        top_area,
    );

    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_self_audit(
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ExecutedAction, String> {
    let locale = detect_locale(original_prompt);
    let mut store = LearnedPatternsStore::load_or_default(ctx.guard, ctx.root);
    store.ingest_baseline_store_if_present(ctx.guard, ctx.root);
    let web_store = WebWorkflowStore::load_or_default(ctx.guard, ctx.root);
    let reply = format_self_learning_status_with_docs(&store, locale, web_store.entries.len());
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: Vec::new(),
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_tech_advice(
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ExecutedAction, String> {
    let files = collect_workspace_file_summary(ctx.guard, ctx.root, ctx.workspace);
    let web_store = WebWorkflowStore::load_or_default(ctx.guard, ctx.root);
    let matched = web_store.match_for_prompt(original_prompt, 2);
    let doc_note = format_matching_workflows_note(&matched);
    let reply = crate::chat_bridge::build_tech_advice_reply(
        original_prompt,
        Some(ctx.workspace),
        &files,
        doc_note.as_deref(),
    );
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: Vec::new(),
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_answer_only(ctx: &ActionExecutionContext<'_>, prompt: &str) -> Result<ExecutedAction, String> {
    let (_memory, _) = prepare_turn_context_with_file(
        ctx.guard,
        ctx.root,
        ctx.workspace,
        ctx.active_lang,
        ctx.active_file,
        prompt,
    )?;
    let locale = detect_locale(prompt);
    let files = collect_workspace_file_summary(ctx.guard, ctx.root, ctx.workspace);
    let web_store = WebWorkflowStore::load_or_default(ctx.guard, ctx.root);
    let matched_docs = web_store.match_for_prompt(prompt, 2);
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    let mut affected_files = Vec::new();
    let reply = if let Some(first) = matched_docs.first() {
        let primary = if is_code_logic_query(trimmed, &lower) {
            format_code_logic_explanation(first, locale)
        } else {
            format_learned_workflow_detail(first, locale)
        };
        let mut details = vec![primary];
        if let Some(second) = matched_docs.get(1) {
            if let Some(note) = format_matching_workflows_note(&[*second]) {
                details.push(note);
            }
        }
        details.join("\n\n")
    } else {
        let mut base = crate::chat_bridge::scoped_conversational_reply_with_workspace(
            prompt,
            Some(ctx.workspace),
            ctx.active_file,
            ctx.active_lang,
            &files,
        );
        if is_code_logic_query(trimmed, &lower)
            || ctx.active_file.is_some()
            || lower.contains("inside")
            || lower.contains("how ")
            || lower.contains("xml")
            || lower.contains("kotlin")
            || lower.contains("rust")
            || lower.contains("function")
            || lower.contains("class")
            || lower.contains("symbol")
            || lower.contains("explain")
        {
            if let Ok(code_report) = inspect_code_contents(
                ctx.guard,
                ctx.root,
                ctx.workspace,
                ctx.active_file,
                prompt,
                6,
            ) {
                for ex in &code_report.excerpts {
                    if !affected_files.contains(&ex.path) && affected_files.len() < 8 {
                        affected_files.push(ex.path.clone());
                    }
                }
                let code_summary = format_code_contents_summary(&code_report, locale);
                if !code_summary.is_empty() {
                    base.push_str("\n\n");
                    base.push_str(&code_summary);
                }
            }
        }
        base
    };
    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files,
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_improve_or_brainstorm(
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
    mode: AdvisorMode,
) -> Result<ExecutedAction, String> {
    let locale = detect_locale(original_prompt);
    let graph = build_repo_graph(ctx.guard, ctx.root, ctx.workspace)?;
    let index = build_symbol_index(ctx.guard, ctx.root, ctx.workspace)?;
    let report = build_advisor_report(&graph, &index);
    let web_store = WebWorkflowStore::load_or_default(ctx.guard, ctx.root);
    let matched_docs = web_store.match_for_prompt(original_prompt, 2);
    let workflow_note = format_matching_workflows_note(&matched_docs);
    let reply = format_advisor_reply_with_workflows(
        &report,
        locale,
        mode,
        workflow_note.as_deref(),
    );

    let mut affected = Vec::new();
    for marker in &index.markers {
        if !affected.contains(&marker.file_path) && affected.len() < 12 {
            affected.push(marker.file_path.clone());
        }
    }
    for gap in index
        .thin_stubs
        .iter()
        .chain(index.missing_tests.iter())
        .chain(index.oversized_files.iter())
    {
        if !affected.contains(&gap.file_path) && affected.len() < 12 {
            affected.push(gap.file_path.clone());
        }
    }
    for extra in graph.entrypoints.iter().chain(graph.scanned_files.iter()) {
        if !affected.contains(extra) && affected.len() < 12 {
            affected.push(extra.clone());
        }
    }

    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

fn execute_deep_explain(
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ExecutedAction, String> {
    let locale = detect_locale(original_prompt);
    let web_store = WebWorkflowStore::load_or_default(ctx.guard, ctx.root);
    let matched_docs = web_store.match_for_prompt(original_prompt, 2);
    let trimmed = original_prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    if is_code_logic_query(trimmed, &lower) {
        if let Some(first) = matched_docs.first() {
            let mut details = vec![format_code_logic_explanation(first, locale)];
            if let Some(second) = matched_docs.get(1) {
                if let Some(note) = format_matching_workflows_note(&[*second]) {
                    details.push(note);
                }
            }
            return Ok(ExecutedAction {
                result: ActionResult {
                    reply: details.join("\n\n"),
                    affected_files: Vec::new(),
                    has_diff: false,
                },
                diffs: Vec::new(),
                modified_contents: Vec::new(),
                pending_batch: None,
            });
        }
    }
    if crate::intent_router::is_named_workflow_query(trimmed, &lower) {
        if let Some(first) = matched_docs.first() {
            let mut details = vec![format_learned_workflow_detail(first, locale)];
            if let Some(second) = matched_docs.get(1) {
                if let Some(note) = format_matching_workflows_note(&[*second]) {
                    details.push(note);
                }
            }
            return Ok(ExecutedAction {
                result: ActionResult {
                    reply: details.join("\n\n"),
                    affected_files: Vec::new(),
                    has_diff: false,
                },
                diffs: Vec::new(),
                modified_contents: Vec::new(),
                pending_batch: None,
            });
        }
    }

    let graph = build_repo_graph(ctx.guard, ctx.root, ctx.workspace)?;
    let index = build_symbol_index(ctx.guard, ctx.root, ctx.workspace)?;
    let mut reply = format_repo_graph_summary(&graph, Some(&index), locale);
    if let Ok(code_report) = inspect_code_contents(
        ctx.guard,
        ctx.root,
        ctx.workspace,
        ctx.active_file,
        original_prompt,
        6,
    ) {
        let code_summary = format_code_contents_summary(&code_report, locale);
        if !code_summary.is_empty() {
            reply.push_str("\n\n");
            reply.push_str(&code_summary);
        }
    }
    if let Some(workflow_note) = format_matching_workflows_note(&matched_docs) {
        reply.push_str("\n\n");
        reply.push_str(&workflow_note);
    }

    let mut affected = Vec::new();
    for pkg in &graph.packages {
        if !affected.contains(&pkg.manifest_path) && affected.len() < 12 {
            affected.push(pkg.manifest_path.clone());
        }
    }
    for entry in graph.entrypoints.iter().chain(graph.scanned_files.iter()) {
        if !affected.contains(entry) && affected.len() < 12 {
            affected.push(entry.clone());
        }
    }

    Ok(ExecutedAction {
        result: ActionResult {
            reply,
            affected_files: affected,
            has_diff: false,
        },
        diffs: Vec::new(),
        modified_contents: Vec::new(),
        pending_batch: None,
    })
}

/// Executes a parsed `UserIntent` and returns clean summary + diff/batch metadata.
pub fn execute_intent_detailed(
    intent: &UserIntent,
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ExecutedAction, String> {
    match intent {
        UserIntent::AnswerOnly => execute_answer_only(ctx, original_prompt),
        UserIntent::ReadFile(path) => execute_read_file(ctx, path),
        UserIntent::SearchCode(query) => execute_search_code(ctx, query),
        UserIntent::CreateFile { path, goal } => execute_create_file(ctx, path, goal),
        UserIntent::CreateFromLearnedRepo { query } => execute_create_from_learned_repo(ctx, query),
        UserIntent::MirrorLearnedRepo { query } => execute_mirror_learned_repo(ctx, query),
        UserIntent::EditSingleFile { path, instruction } => {
            execute_edit_single_file(ctx, path, instruction)
        }
        UserIntent::EditBatch { goal } => execute_edit_batch(ctx, goal),
        UserIntent::CheckSummary => execute_check_summary(ctx, original_prompt),
        UserIntent::CompileDiagnostics => execute_compile_diagnostics(ctx, original_prompt),
        UserIntent::LearnWorkflow => execute_learn_workflow(ctx, original_prompt),
        UserIntent::ImproveProject => {
            execute_improve_or_brainstorm(ctx, original_prompt, AdvisorMode::Improve)
        }
        UserIntent::IdeaBrainstorm => {
            execute_improve_or_brainstorm(ctx, original_prompt, AdvisorMode::Brainstorm)
        }
        UserIntent::DeepExplain => execute_deep_explain(ctx, original_prompt),
        UserIntent::SelfAudit => execute_self_audit(ctx, original_prompt),
        UserIntent::TechAdvice => execute_tech_advice(ctx, original_prompt),
        UserIntent::Correction { instruction, .. } => {
            Ok(ExecutedAction {
                result: ActionResult {
                    reply: format!(
                        "Understood — I won't modify files for this request ({}). Tell me what you'd like explained or changed instead.",
                        instruction.trim()
                    ),
                    affected_files: Vec::new(),
                    has_diff: false,
                },
                diffs: Vec::new(),
                modified_contents: Vec::new(),
                pending_batch: None,
            })
        }
        UserIntent::ResearchTopic {
            query,
            prefer_github,
        } => {
            let source_hint = if *prefer_github { "GitHub" } else { "Research & Train" };
            Ok(ExecutedAction {
                result: ActionResult {
                    reply: format!(
                        "Open Settings → Training → Research & Train to research \"{query}\" via {source_hint} (respecting the Internet for Training toggle and local notes fallback)."
                    ),
                    affected_files: Vec::new(),
                    has_diff: false,
                },
                diffs: Vec::new(),
                modified_contents: Vec::new(),
                pending_batch: None,
            })
        }
    }
}

/// Executes a parsed `UserIntent` returning the public `ActionResult` payload.
pub fn execute_intent(
    intent: &UserIntent,
    ctx: &ActionExecutionContext<'_>,
    original_prompt: &str,
) -> Result<ActionResult, String> {
    execute_intent_detailed(intent, ctx, original_prompt).map(|out| out.result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit_plan::PLAN_DIR;

    fn setup_workspace() -> (tempfile::TempDir, PathGuard) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/workspaces/demo/src")).unwrap();
        fs::create_dir_all(root.join("local_paths/backups")).unwrap();
        fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
        fs::create_dir_all(root.join(PLAN_DIR)).unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/src/lib.rs"),
            "pub fn greet() -> i32 { 1 }\n",
        )
        .unwrap();
        fs::write(
            root.join("local_paths/workspaces/demo/src/main.rs"),
            "pub fn run() -> i32 { 2 }\n",
        )
        .unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);
        (temp, guard)
    }

    fn exec_ctx<'a>(
        guard: &'a PathGuard,
        root: &'a Path,
        dirty: &'a [String],
    ) -> ActionExecutionContext<'a> {
        ActionExecutionContext {
            guard,
            root,
            workspace: "demo",
            active_lang: "rust",
            active_file: Some("src/lib.rs"),
            dirty_files: dirty,
            budget: PlanBudget {
                max_ram_mb: 256,
                used_ram_mb: 32,
                max_files: 10,
            },
            proposed_content: None,
        }
    }

    #[test]
    fn reads_searches_and_verifies_build_cleanly() {
        let (temp, guard) = setup_workspace();
        let ctx = exec_ctx(&guard, temp.path(), &[]);

        let read = execute_intent(&UserIntent::ReadFile("src/lib.rs".into()), &ctx, "").unwrap();
        assert!(!read.has_diff);
        assert!(read.reply.contains("pub fn greet()"));

        let search = execute_intent(&UserIntent::SearchCode("greet".into()), &ctx, "").unwrap();
        assert!(!search.has_diff);
        assert!(search.reply.contains("src/lib.rs:1"));

        let build = execute_intent(&UserIntent::CheckSummary, &ctx, "check this project").unwrap();
        assert!(!build.has_diff);
        assert!(!build.affected_files.is_empty());

        let workflow = execute_intent(
            &UserIntent::LearnWorkflow,
            &ctx,
            "learn this project workflow",
        )
        .unwrap();
        assert!(!workflow.has_diff);
        assert!(workflow.reply.contains("rust"));
        assert!(workflow.reply.contains("src/lib.rs") || workflow.reply.contains("src/main.rs"));

        let diag = execute_intent(&UserIntent::CompileDiagnostics, &ctx, "compile").unwrap();
        assert!(!diag.has_diff);
        assert!(diag.reply.contains("Compile scan"));
    }

    #[test]
    fn edits_single_file_with_backup_and_blocks_dirty_overwrite() {
        let (temp, guard) = setup_workspace();
        let dirty = vec!["src/lib.rs".to_owned()];
        let dirty_ctx = exec_ctx(&guard, temp.path(), &dirty);

        let blocked = execute_intent(
            &UserIntent::EditSingleFile {
                path: "src/lib.rs".into(),
                instruction: "Add note".into(),
            },
            &dirty_ctx,
            "",
        )
        .unwrap();
        assert!(!blocked.has_diff);
        assert!(blocked.reply.contains("unsaved"));

        let clean_ctx = exec_ctx(&guard, temp.path(), &[]);
        let edited = execute_intent(
            &UserIntent::EditSingleFile {
                path: "src/lib.rs".into(),
                instruction: "Add helper note".into(),
            },
            &clean_ctx,
            "",
        )
        .unwrap();
        assert!(edited.has_diff);
        assert_eq!(edited.affected_files, vec!["src/lib.rs"]);
        assert_eq!(fs::read_dir(temp.path().join("local_paths/backups")).unwrap().count(), 1);
    }

    #[test]
    fn creates_file_and_stages_batch_review() {
        let (temp, guard) = setup_workspace();
        let ctx = exec_ctx(&guard, temp.path(), &[]);

        let created = execute_intent(
            &UserIntent::CreateFile {
                path: "src/helper.rs".into(),
                goal: "helper module".into(),
            },
            &ctx,
            "",
        )
        .unwrap();
        assert!(created.has_diff);
        assert!(temp.path().join("local_paths/workspaces/demo/src/helper.rs").is_file());

        let batch = execute_intent_detailed(
            &UserIntent::EditBatch {
                goal: "update headers across files".into(),
            },
            &ctx,
            "",
        )
        .unwrap();
        assert!(batch.result.has_diff);
        assert!(batch.pending_batch.is_some());
        assert!(batch.result.affected_files.len() >= 2);
    }

    #[test]
    fn executes_improve_brainstorm_and_deep_explain_with_evidence() {
        let (temp, guard) = setup_workspace();
        let ws = temp.path().join("local_paths/workspaces/demo");
        fs::write(
            ws.join("Cargo.toml"),
            "[package]\nname = \"demo\"\n",
        )
        .unwrap();
        fs::write(
            ws.join("src/lib.rs"),
            "pub fn greet() -> i32 { 1 }\npub fn helper() {\n    // TODO: optimize lookup\n}\n",
        )
        .unwrap();
        let ctx = exec_ctx(&guard, temp.path(), &[]);

        let improve = execute_intent(
            &UserIntent::ImproveProject,
            &ctx,
            "How can I improve this project?",
        )
        .unwrap();
        assert!(!improve.has_diff);
        assert!(improve.reply.contains("1. Evidence-Based Fixes & Improvements:"));
        assert!(improve.reply.contains("2. Domain-Aware Ideas:"));
        assert!(improve.reply.contains("src/lib.rs:3"));

        let deep = execute_intent(&UserIntent::DeepExplain, &ctx, "deep explain").unwrap();
        assert!(!deep.has_diff);
        assert!(deep.reply.contains("Architecture & Repo Graph"));
        assert!(deep.reply.contains("demo"));
    }
}
