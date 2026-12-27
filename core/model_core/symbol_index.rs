//! Phase 30 — Bounded, PathGuard-safe lightweight Symbol & Code Health Index.
//! Indexes core declarations (`fn`, `struct`, `enum`, `trait`, `class`, `interface`,
//! `export function`), TODO/FIXME/unimplemented markers with file:line locations,
//! missing test/doc signals, oversized files, and thin stub modules.

use crate::edit_plan::{is_project_relative, managed_workspace, read_text};
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const MAX_INDEX_DEPTH: usize = 10;
const MAX_INDEX_FILES: usize = 384;
const MAX_INDEX_FILE_BYTES: usize = 128 * 1024;
const MAX_INDEX_TOTAL_BYTES: usize = 3 * 1024 * 1024;
const MAX_DECLS: usize = 400;
const MAX_MARKERS: usize = 150;
const MAX_GAPS: usize = 100;
const OVERSIZED_LINE_THRESHOLD: usize = 450;
const THIN_STUB_CODE_LINE_THRESHOLD: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolDecl {
    pub file_path: String,
    pub line: usize,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeMarker {
    pub file_path: String,
    pub line: usize,
    pub kind: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleGap {
    pub file_path: String,
    pub kind: String,
    pub reason: String,
    pub metric: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolIndex {
    pub indexed_files: usize,
    pub declarations: Vec<SymbolDecl>,
    pub markers: Vec<CodeMarker>,
    pub oversized_files: Vec<ModuleGap>,
    pub thin_stubs: Vec<ModuleGap>,
    pub missing_tests: Vec<ModuleGap>,
    pub missing_docs: Vec<ModuleGap>,
    pub truncated: bool,
}

fn is_hidden_or_build_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git" | ".hg" | ".svn" | "node_modules" | "target" | "dist" | "build" | ".gradle"
    )
}

fn is_sensitive_or_restricted_rel(guard: &PathGuard, root: &Path, full: &Path, rel: &str) -> bool {
    if !is_project_relative(rel) {
        return true;
    }
    let lower = rel.to_ascii_lowercase();
    if lower.split('/').any(|seg| {
        seg == ".git"
            || seg == ".env"
            || seg.starts_with(".env.")
            || matches!(
                seg,
                "restricted_paths.json"
                    | "restricted_paths.override.json"
                    | "workspaces_registry.json"
                    | "plugins_registry.json"
            )
    }) {
        return true;
    }
    if [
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
    ]
    .iter()
    .any(|area| lower == *area || lower.starts_with(&format!("{area}/")))
    {
        return true;
    }

    let check = guard.check_path(&full.to_string_lossy());
    if !check.allowed
        || normalize_key(&check.canonical_path) != normalize_key(&full.to_string_lossy())
    {
        return true;
    }

    let rel_key = normalize_key(rel);
    for rule in guard.restricted_paths() {
        let rule_key = normalize_key(rule);
        if rule_key.is_empty() {
            continue;
        }
        let rule_full = normalize_key(&root.join(rule).to_string_lossy());
        let full_key = normalize_key(&full.to_string_lossy());
        if rel_key == rule_key
            || rel_key.starts_with(&format!("{rule_key}/"))
            || full_key == rule_full
            || full_key.starts_with(&format!("{rule_full}/"))
        {
            return true;
        }
    }
    false
}

fn is_android_xml_or_resource_path(rel_lower: &str) -> bool {
    let base = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    rel_lower.ends_with(".xml")
        || base == "androidmanifest.xml"
        || rel_lower.contains("/res/layout/")
        || rel_lower.starts_with("res/layout/")
        || rel_lower.contains("/res/values")
        || rel_lower.starts_with("res/values")
        || rel_lower.contains("/res/drawable")
        || rel_lower.starts_with("res/drawable")
}

/// Real code-logic files eligible for oversized, stub, and missing-test health checks.
/// Strictly excludes XML, AndroidManifest, layouts, values/strings, drawables, and build scripts.
fn is_source_code_file(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if is_android_xml_or_resource_path(&lower) {
        return false;
    }
    [
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs", ".kt", ".java",
        ".py", ".go", ".c", ".cc", ".cpp", ".cxx",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn extract_ident(after_kw: &str) -> Option<String> {
    let trimmed = after_kw.trim_start();
    let ident: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() {
        None
    } else {
        Some(ident)
    }
}

fn strip_rust_vis_prefix(line: &str) -> &str {
    let mut s = line.trim_start();
    for prefix in ["pub(crate) ", "pub(super) ", "pub(in ", "pub "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            if prefix == "pub(in " {
                if let Some((_, after)) = rest.split_once(')') {
                    s = after.trim_start();
                }
            } else {
                s = rest.trim_start();
            }
            break;
        }
    }
    for qual in ["async ", "unsafe ", "const ", "extern \"C\" "] {
        if let Some(rest) = s.strip_prefix(qual) {
            s = rest.trim_start();
        }
    }
    s
}

fn extract_symbol_from_line(trimmed: &str, rel_lower: &str) -> Option<(&'static str, String, bool)> {
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with('#')
    {
        return None;
    }

    let is_exported = trimmed.starts_with("pub ")
        || trimmed.starts_with("pub(")
        || trimmed.starts_with("export ");

    if rel_lower.ends_with(".rs") {
        let s = strip_rust_vis_prefix(trimmed);
        for (kw, kind) in [
            ("fn ", "fn"),
            ("struct ", "struct"),
            ("enum ", "enum"),
            ("trait ", "trait"),
        ] {
            if let Some(rest) = s.strip_prefix(kw) {
                if let Some(name) = extract_ident(rest) {
                    return Some((kind, name, is_exported));
                }
            }
        }
    } else if [
        ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs",
    ]
    .iter()
    .any(|ext| rel_lower.ends_with(ext))
    {
        let mut s = trimmed;
        for prefix in ["export default ", "export ", "declare ", "async "] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim_start();
            }
        }
        for (kw, kind) in [
            ("function ", "function"),
            ("class ", "class"),
            ("interface ", "interface"),
            ("enum ", "enum"),
        ] {
            if let Some(rest) = s.strip_prefix(kw) {
                if let Some(name) = extract_ident(rest) {
                    return Some((kind, name, is_exported));
                }
            }
        }
        if is_exported {
            if let Some(rest) = s.strip_prefix("const ") {
                if let Some(name) = extract_ident(rest) {
                    return Some(("const", name, true));
                }
            }
        }
    } else if rel_lower.ends_with(".kt")
        || rel_lower.ends_with(".kts")
        || rel_lower.ends_with(".java")
    {
        let mut s = trimmed;
        for prefix in [
            "public ",
            "internal ",
            "private ",
            "protected ",
            "open ",
            "abstract ",
            "data ",
            "sealed ",
            "suspend ",
        ] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim_start();
            }
        }
        for (kw, kind) in [
            ("fun ", "fn"),
            ("class ", "class"),
            ("interface ", "interface"),
            ("enum ", "enum"),
            ("object ", "class"),
        ] {
            if let Some(rest) = s.strip_prefix(kw) {
                if let Some(name) = extract_ident(rest) {
                    return Some((kind, name, !trimmed.starts_with("private ")));
                }
            }
        }
    } else if rel_lower.ends_with(".py") {
        if let Some(rest) = trimmed
            .strip_prefix("async def ")
            .or_else(|| trimmed.strip_prefix("def "))
        {
            if let Some(name) = extract_ident(rest) {
                let public = !name.starts_with('_');
                return Some(("fn", name, public));
            }
        } else if let Some(rest) = trimmed.strip_prefix("class ") {
            if let Some(name) = extract_ident(rest) {
                let public = !name.starts_with('_');
                return Some(("class", name, public));
            }
        }
    } else if [".c", ".cc", ".cpp", ".cxx", ".h", ".hpp"]
        .iter()
        .any(|ext| rel_lower.ends_with(ext))
    {
        for (kw, kind) in [("class ", "class"), ("struct ", "struct"), ("enum ", "enum")] {
            if let Some(rest) = trimmed.strip_prefix(kw) {
                if let Some(name) = extract_ident(rest) {
                    return Some((kind, name, true));
                }
            }
        }
    } else if rel_lower.ends_with(".go") {
        if let Some(rest) = trimmed.strip_prefix("func ") {
            if let Some(name) = extract_ident(rest) {
                let pub_go = name.chars().next().is_some_and(|c| c.is_ascii_uppercase());
                return Some(("fn", name, pub_go));
            }
        } else if let Some(rest) = trimmed.strip_prefix("type ") {
            if let Some(name) = extract_ident(rest) {
                let pub_go = name.chars().next().is_some_and(|c| c.is_ascii_uppercase());
                return Some(("struct", name, pub_go));
            }
        }
    }

    None
}

fn contains_marker_word(text: &str, needle: &str) -> bool {
    let mut start = 0usize;
    while let Some(pos) = text[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0 || !text.as_bytes()[abs - 1].is_ascii_alphanumeric();
        let after = abs + needle.len();
        let after_ok = after >= text.len() || !text.as_bytes()[after].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = abs + needle.len();
    }
    false
}

fn strip_quoted_literals(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut in_quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        if let Some(q) = in_quote {
            if ch == '\\' {
                let _ = chars.next();
            } else if ch == q {
                in_quote = None;
                out.push(q);
            }
        } else if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            out.push(ch);
        } else {
            out.push(ch);
        }
    }
    out
}

fn extract_comment_segment(trimmed: &str, rel_lower: &str) -> Option<String> {
    if is_android_xml_or_resource_path(rel_lower) {
        if let Some(start) = trimmed.find("<!--") {
            let after = &trimmed[start + 4..];
            let body = after.split("-->").next().unwrap_or(after);
            return Some(body.to_owned());
        }
        return None;
    }
    if rel_lower.ends_with(".py") {
        let stripped = strip_quoted_literals(trimmed);
        return stripped.find('#').map(|idx| stripped[idx + 1..].to_owned());
    }
    if trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*') {
        return Some(trimmed.to_owned());
    }
    let stripped = strip_quoted_literals(trimmed);
    if let Some(idx) = stripped.find("//") {
        return Some(stripped[idx + 2..].to_owned());
    }
    if let Some(idx) = stripped.find("/*") {
        return Some(stripped[idx + 2..].to_owned());
    }
    None
}

/// Flags only real comment markers (`TODO`, `FIXME`, `XXX`) or non-string Rust
/// placeholder macros (`todo!()`, `unimplemented!()`). Never matches normal XML strings
/// such as `<string name="str_apply_to_all">`.
fn extract_marker(line_text: &str, rel_lower: &str) -> Option<(&'static str, String)> {
    let trimmed = line_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let is_code_comment =
        trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*');
    if !is_android_xml_or_resource_path(rel_lower) && !is_code_comment {
        let code_no_strings = strip_quoted_literals(trimmed);
        if code_no_strings.contains("unimplemented!(") {
            return Some(("unimplemented!", trimmed.chars().take(100).collect()));
        }
        if code_no_strings.contains("todo!(") {
            return Some(("todo!", trimmed.chars().take(100).collect()));
        }
    }
    let comment_text = extract_comment_segment(trimmed, rel_lower)?;
    let upper = comment_text.to_ascii_uppercase();
    for kw in ["FIXME", "TODO", "XXX"] {
        if contains_marker_word(&upper, kw) {
            return Some((kw, trimmed.chars().take(100).collect()));
        }
    }
    None
}

fn is_test_file_path(rel_lower: &str) -> bool {
    let base = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    rel_lower.contains("/tests/")
        || rel_lower.starts_with("tests/")
        || rel_lower.contains("/__tests__/")
        || base.contains("_test.")
        || base.contains(".test.")
        || base.contains(".spec.")
        || base.starts_with("test_")
}

fn is_barrel_or_entry(rel_lower: &str) -> bool {
    let base = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    matches!(
        base,
        "lib.rs" | "main.rs" | "mod.rs" | "index.ts" | "index.tsx" | "index.js" | "main.tsx"
    )
}

fn file_stem_key(rel_lower: &str) -> String {
    let base = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    base.split('.').next().unwrap_or(base).to_owned()
}

fn assemble_symbol_index(files: &BTreeMap<String, String>, truncated: bool) -> SymbolIndex {
    let mut index = SymbolIndex {
        indexed_files: files.len(),
        truncated,
        ..Default::default()
    };

    let all_lower_paths: BTreeSet<String> = files
        .keys()
        .map(|k| k.replace('\\', "/").to_ascii_lowercase())
        .collect();
    let test_stems: BTreeSet<String> = all_lower_paths
        .iter()
        .filter(|p| is_test_file_path(p))
        .map(|p| {
            file_stem_key(p)
                .trim_end_matches("_test")
                .trim_end_matches(".test")
                .trim_end_matches(".spec")
                .trim_start_matches("test_")
                .to_owned()
        })
        .collect();

    struct PendingCheck {
        rel: String,
        rel_lower: String,
        decl_count: usize,
        has_public_decl: bool,
        has_doc_comment: bool,
        has_inline_tests: bool,
        code_lines: usize,
        total_lines: usize,
        marker_count: usize,
    }

    let mut per_file_checks = Vec::new();

    for (raw_rel, body) in files {
        let rel = raw_rel.replace('\\', "/");
        let rel_lower = rel.to_ascii_lowercase();
        if !is_source_code_file(&rel_lower) {
            continue;
        }

        let lines: Vec<&str> = body.lines().collect();
        let total_lines = lines.len();
        let mut code_lines = 0usize;
        let mut has_doc_comment = false;
        let mut has_inline_tests = false;
        let mut decl_count = 0usize;
        let mut has_public_decl = false;
        let mut marker_count = 0usize;

        for (idx, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("///") || trimmed.starts_with("//!") || trimmed.starts_with("/**")
            {
                has_doc_comment = true;
            }
            if trimmed.contains("#[cfg(test)]")
                || trimmed.contains("mod tests")
                || trimmed.contains("describe(")
                || trimmed.contains("it(")
                || trimmed.contains("test(")
                || trimmed.contains("@Test")
            {
                has_inline_tests = true;
            }
            if !trimmed.is_empty()
                && !trimmed.starts_with("//")
                && !trimmed.starts_with("/*")
                && !trimmed.starts_with('*')
                && !trimmed.starts_with('#')
            {
                code_lines += 1;
            }

            if let Some((kind, name, is_pub)) = extract_symbol_from_line(trimmed, &rel_lower) {
                decl_count += 1;
                if is_pub {
                    has_public_decl = true;
                }
                if index.declarations.len() < MAX_DECLS {
                    index.declarations.push(SymbolDecl {
                        file_path: rel.clone(),
                        line: idx + 1,
                        kind: kind.to_owned(),
                        name,
                    });
                }
            }

            if let Some((kind, excerpt)) = extract_marker(line, &rel_lower) {
                marker_count += 1;
                if index.markers.len() < MAX_MARKERS {
                    index.markers.push(CodeMarker {
                        file_path: rel.clone(),
                        line: idx + 1,
                        kind: kind.to_owned(),
                        excerpt,
                    });
                }
            }
        }

        per_file_checks.push(PendingCheck {
            rel,
            rel_lower,
            decl_count,
            has_public_decl,
            has_doc_comment,
            has_inline_tests,
            code_lines,
            total_lines,
            marker_count,
        });
    }

    for item in per_file_checks {
        if item.total_lines >= OVERSIZED_LINE_THRESHOLD && index.oversized_files.len() < MAX_GAPS {
            index.oversized_files.push(ModuleGap {
                file_path: item.rel.clone(),
                kind: "oversized_file".to_owned(),
                reason: format!(
                    "{} has {} lines (consider splitting focused responsibilities).",
                    item.rel, item.total_lines
                ),
                metric: item.total_lines,
            });
        }

        let is_test = is_test_file_path(&item.rel_lower);
        let is_barrel = is_barrel_or_entry(&item.rel_lower);
        if !is_test
            && !is_barrel
            && item.code_lines <= THIN_STUB_CODE_LINE_THRESHOLD
            && (item.code_lines <= 6 || item.marker_count > 0 || item.decl_count <= 1)
            && index.thin_stubs.len() < MAX_GAPS
        {
            index.thin_stubs.push(ModuleGap {
                file_path: item.rel.clone(),
                kind: "thin_stub".to_owned(),
                reason: format!(
                    "{} has only {} code line(s){} and looks like an early stub.",
                    item.rel,
                    item.code_lines,
                    if item.marker_count > 0 {
                        " with placeholder markers"
                    } else {
                        ""
                    }
                ),
                metric: item.code_lines,
            });
        }

        let stem = file_stem_key(&item.rel_lower);
        let has_sibling_test = test_stems.contains(&stem);
        if !is_test
            && !is_barrel
            && item.decl_count >= 2
            && !item.has_inline_tests
            && !has_sibling_test
            && index.missing_tests.len() < MAX_GAPS
        {
            index.missing_tests.push(ModuleGap {
                file_path: item.rel.clone(),
                kind: "missing_test".to_owned(),
                reason: format!(
                    "{} defines {} symbol(s) without inline or sibling unit tests.",
                    item.rel, item.decl_count
                ),
                metric: item.decl_count,
            });
        }

        if !is_test
            && item.code_lines >= 15
            && item.has_public_decl
            && !item.has_doc_comment
            && index.missing_docs.len() < MAX_GAPS
        {
            index.missing_docs.push(ModuleGap {
                file_path: item.rel,
                kind: "missing_docs".to_owned(),
                reason: "Public declarations lack module/doc comments (`///` or `/**`).".to_owned(),
                metric: item.code_lines,
            });
        }
    }

    index
}

/// Builds a `SymbolIndex` from an in-memory map of relative paths -> contents.
pub fn build_symbol_index_from_memory(files: &BTreeMap<String, String>) -> SymbolIndex {
    let mut bounded = BTreeMap::new();
    for (k, v) in files.iter().take(MAX_INDEX_FILES) {
        bounded.insert(k.replace('\\', "/"), v.clone());
    }
    assemble_symbol_index(&bounded, files.len() > MAX_INDEX_FILES)
}

/// Indexes workspace source files under `PathGuard` & `restricted_paths`.
pub fn build_symbol_index_in_folder(
    guard: &PathGuard,
    root: &Path,
    folder: &Path,
) -> Result<SymbolIndex, String> {
    let folder_canon = folder
        .canonicalize()
        .map_err(|_| "Selected folder is unavailable.".to_owned())?;
    let folder_check = guard.check_path(&folder_canon.to_string_lossy());
    if !folder_check.allowed
        || normalize_key(&folder_check.canonical_path)
            != normalize_key(&folder_canon.to_string_lossy())
        || !folder_canon.is_dir()
    {
        return Err("Selected folder is blocked by workspace security policy.".to_owned());
    }

    let mut stack = vec![(folder_canon.clone(), 0usize)];
    let mut files = BTreeMap::new();
    let mut visited_count = 0usize;
    let mut total_bytes = 0usize;
    let mut truncated = false;

    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_INDEX_DEPTH || visited_count >= MAX_INDEX_FILES {
            if visited_count >= MAX_INDEX_FILES {
                truncated = true;
            }
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.flatten().collect();
        children.sort_by_key(|e| e.file_name());

        for entry in children {
            if visited_count >= MAX_INDEX_FILES {
                truncated = true;
                break;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            let Ok(canon) = path.canonicalize() else {
                continue;
            };
            if !canon.starts_with(&folder_canon) {
                continue;
            }
            let Some(rel) = canon
                .strip_prefix(&folder_canon)
                .ok()
                .and_then(Path::to_str)
                .map(|s| s.replace('\\', "/"))
            else {
                continue;
            };

            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_dir() {
                if !is_hidden_or_build_dir(&name)
                    && !is_sensitive_or_restricted_rel(guard, root, &canon, &rel)
                {
                    if depth == MAX_INDEX_DEPTH {
                        truncated = true;
                    } else {
                        stack.push((canon, depth + 1));
                    }
                }
                continue;
            }

            if !kind.is_file() || is_sensitive_or_restricted_rel(guard, root, &canon, &rel) {
                continue;
            }

            visited_count += 1;
            if is_source_code_file(&rel) && total_bytes < MAX_INDEX_TOTAL_BYTES {
                if let Ok(raw) = read_text(&canon, MAX_INDEX_FILE_BYTES) {
                    let clean = redact_text(&raw, guard.restricted_paths(), root).redacted;
                    total_bytes = total_bytes.saturating_add(clean.len());
                    files.insert(rel, clean);
                }
            }
        }
    }

    Ok(assemble_symbol_index(&files, truncated))
}

/// Indexes the active managed workspace under `PathGuard`.
pub fn build_symbol_index(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
) -> Result<SymbolIndex, String> {
    let ws_root = managed_workspace(guard, root, workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    build_symbol_index_in_folder(guard, root, &ws_root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_declarations_markers_stubs_and_missing_tests_with_lines() {
        let mut files = BTreeMap::new();
        files.insert(
            "crates/codecs/src/decoder.rs".to_owned(),
            "pub struct MediaDecoder {}\npub fn open_stream() {\n    // TODO: support HEVC fallback\n}\npub fn decode_frame() {\n    unimplemented!()\n}\n"
                .to_owned(),
        );
        files.insert(
            "crates/render/src/stub.rs".to_owned(),
            "pub fn init_gpu() {}\n".to_owned(),
        );
        let mut large_body = String::from("pub fn big_entry() {}\n");
        for i in 0..460 {
            large_body.push_str(&format!("fn step_{i}() {{}}\n"));
        }
        files.insert("crates/timeline/src/engine.rs".to_owned(), large_body);

        let idx = build_symbol_index_from_memory(&files);
        assert!(idx
            .declarations
            .iter()
            .any(|d| d.name == "MediaDecoder" && d.line == 1));
        assert!(idx
            .declarations
            .iter()
            .any(|d| d.name == "open_stream" && d.line == 2));
        assert!(idx
            .markers
            .iter()
            .any(|m| m.kind == "TODO" && m.file_path == "crates/codecs/src/decoder.rs" && m.line == 3));
        assert!(idx
            .markers
            .iter()
            .any(|m| m.kind == "unimplemented!" && m.file_path == "crates/codecs/src/decoder.rs" && m.line == 6));
        assert!(idx
            .thin_stubs
            .iter()
            .any(|g| g.file_path == "crates/render/src/stub.rs"));
        assert!(idx
            .missing_tests
            .iter()
            .any(|g| g.file_path == "crates/codecs/src/decoder.rs"));
        assert!(idx
            .oversized_files
            .iter()
            .any(|g| g.file_path == "crates/timeline/src/engine.rs"));
    }

    #[test]
    fn skips_xml_manifest_drawables_and_normal_strings_from_health_checks() {
        let mut files = BTreeMap::new();
        files.insert(
            "app/src/main/AndroidManifest.xml".to_owned(),
            "<manifest><application android:name=\".App\"><activity android:name=\".MainActivity\"/></application></manifest>".to_owned(),
        );
        files.insert(
            "app/src/main/res/drawable/ic_play.xml".to_owned(),
            "<vector android:width=\"24dp\" android:height=\"24dp\"><path android:pathData=\"M8,5v14l11,-7z\"/></vector>".to_owned(),
        );
        files.insert(
            "app/src/main/res/layout/activity_main.xml".to_owned(),
            "<LinearLayout><Button android:id=\"@+id/btn_export\"/></LinearLayout>".to_owned(),
        );
        files.insert(
            "app/src/main/res/values/strings.xml".to_owned(),
            "<resources><string name=\"str_apply_to_all\">Apply to all</string><string name=\"todo_title\">Tasks</string></resources>".to_owned(),
        );

        let idx = build_symbol_index_from_memory(&files);
        assert!(idx.markers.is_empty());
        assert!(idx.thin_stubs.is_empty());
        assert!(idx.missing_tests.is_empty());
        assert!(idx.missing_docs.is_empty());
        assert!(idx.oversized_files.is_empty());
    }
}
