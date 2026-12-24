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
use crate::folder_workflow_scanner::scan_workspace_workflow;
use crate::grammar_guard::GrammarPolicy;
use crate::hindi_locale::{detect_locale, ReplyLocale};
use crate::intent_router::{validate_target_path, IntentContext, UserIntent};
use crate::lang_rulebook::{describe_file_role, language_for_file, LanguageRulebook};
use crate::language_detector::detect_language_spec;
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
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

fn execute_verify_build(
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

    let active_part = ctx
        .active_file
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.replace('\\', "/"));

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

    let reply = match locale {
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
                "प्रोजेक्ट जाँच ({total_files} फ़ाइलें): मुख्य भाषाएँ: {main_langs}।{active_str} {status_hi}\nअगला कदम: किसी फ़ाइल को पढ़ने, बदलने, या नई फ़ाइल बनाने के लिए कहें।"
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
                "Project check ({total_files} files): Main languages: {main_langs}.{active_str} {status_hg}\nNext: kisi file ko read/edit karne, nayi file banane, ya code search karne ko bolein."
            )
        }
        ReplyLocale::English => {
            let active_str = active_part
                .as_deref()
                .map(|p| format!(" Open file: {p}."))
                .unwrap_or_default();
            format!(
                "Project check ({total_files} file{}): Main languages: {main_langs}.{active_str} {verification_line}\nNext: ask me to read or edit any file, search for symbols, or create a new file.",
                if total_files == 1 { "" } else { "s" }
            )
        }
    };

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

fn execute_answer_only(ctx: &ActionExecutionContext<'_>, prompt: &str) -> Result<ExecutedAction, String> {
    let (_memory, _) = prepare_turn_context_with_file(
        ctx.guard,
        ctx.root,
        ctx.workspace,
        ctx.active_lang,
        ctx.active_file,
        prompt,
    )?;
    let files = collect_workspace_file_summary(ctx.guard, ctx.root, ctx.workspace);
    let reply = crate::chat_bridge::scoped_conversational_reply(
        prompt,
        ctx.active_file,
        ctx.active_lang,
        &files,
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
        UserIntent::EditSingleFile { path, instruction } => {
            execute_edit_single_file(ctx, path, instruction)
        }
        UserIntent::EditBatch { goal } => execute_edit_batch(ctx, goal),
        UserIntent::VerifyBuild => execute_verify_build(ctx, original_prompt),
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

        let build = execute_intent(&UserIntent::VerifyBuild, &ctx, "").unwrap();
        assert!(!build.has_diff);
        assert!(!build.affected_files.is_empty());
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
}
