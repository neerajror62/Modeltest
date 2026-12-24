//! Phase 29 — Bounded, PathGuard-enforced project scanner for syntax errors,
//! broken relative imports/modules, unresolved symbols/TODOs, and manifest mismatches.

use crate::bracket_checker::check_brackets;
use crate::edit_plan::{is_project_relative, managed_workspace, read_text, MAX_FILE_BYTES};
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const MAX_SCAN_DEPTH: usize = 16;
const MAX_SCAN_FILES: usize = 512;
const MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;
const MAX_DIAGNOSTICS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticCategory {
    Error,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDiagnostic {
    pub category: DiagnosticCategory,
    pub file_path: String,
    pub line: usize,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectScanReport {
    pub scanned_files: usize,
    pub errors: Vec<ProjectDiagnostic>,
    pub unresolved: Vec<ProjectDiagnostic>,
}

impl ProjectScanReport {
    pub fn total_issues(&self) -> usize {
        self.errors.len() + self.unresolved.len()
    }
}

fn is_ignored_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        ".git" | ".hg" | ".svn" | "node_modules" | "target" | "dist" | "build" | ".gradle"
    )
}

fn is_sensitive_or_restricted(guard: &PathGuard, root: &Path, full: &Path, rel: &str) -> bool {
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
    if !check.allowed {
        return true;
    }
    redact_text(rel, guard.restricted_paths(), root).redacted != rel
}

fn normalize_rel_join(base_dir: &str, rel_spec: &str) -> Option<String> {
    let mut parts: Vec<String> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    for seg in rel_spec.replace('\\', "/").split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.is_empty() {
                    return None;
                }
                parts.pop();
            }
            other => parts.push(other.to_owned()),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn parent_dir(rel_path: &str) -> &str {
    match rel_path.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => "",
    }
}

fn push_diagnostic(
    report: &mut ProjectScanReport,
    category: DiagnosticCategory,
    file_path: &str,
    line: usize,
    reason: String,
) {
    if report.total_issues() >= MAX_DIAGNOSTICS {
        return;
    }
    let diag = ProjectDiagnostic {
        category,
        file_path: file_path.to_owned(),
        line: line.max(1),
        reason,
    };
    match category {
        DiagnosticCategory::Error => report.errors.push(diag),
        DiagnosticCategory::Unresolved => report.unresolved.push(diag),
    }
}

fn check_js_ts_imports(
    rel_path: &str,
    content: &str,
    known_paths: &BTreeSet<String>,
    report: &mut ProjectScanReport,
) {
    let Ok(import_re) = Regex::new(
        r#"(?:import\s+(?:[^'"]*?\s+from\s+)?|export\s+[^'"]*?\s+from\s+|require\s*\(\s*|import\s*\(\s*)['"](\.[^'"]+)['"]"#,
    ) else {
        return;
    };

    let base_dir = parent_dir(rel_path);
    const CANDIDATE_EXTS: &[&str] = &[
        "", ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs", ".json", ".css",
    ];
    const INDEX_FILES: &[&str] = &[
        "/index.ts",
        "/index.tsx",
        "/index.js",
        "/index.jsx",
        "/index.mts",
        "/index.mjs",
    ];

    for (idx, line_text) in content.lines().enumerate() {
        let trimmed = line_text.trim();
        if trimmed.starts_with("//") || trimmed.starts_with('*') {
            continue;
        }
        for cap in import_re.captures_iter(line_text) {
            let spec = &cap[1];
            let Some(resolved) = normalize_rel_join(base_dir, spec) else {
                push_diagnostic(
                    report,
                    DiagnosticCategory::Unresolved,
                    rel_path,
                    idx + 1,
                    format!("Relative import '{spec}' escapes the project root."),
                );
                continue;
            };

            let mut stems = vec![resolved.clone()];
            if let Some(stripped) = resolved.strip_suffix(".js") {
                stems.push(format!("{stripped}.ts"));
                stems.push(format!("{stripped}.tsx"));
            } else if let Some(stripped) = resolved.strip_suffix(".mjs") {
                stems.push(format!("{stripped}.mts"));
            } else if let Some(stripped) = resolved.strip_suffix(".cjs") {
                stems.push(format!("{stripped}.cts"));
            }

            let found = stems.iter().any(|stem| {
                CANDIDATE_EXTS
                    .iter()
                    .any(|ext| known_paths.contains(&format!("{stem}{ext}").to_ascii_lowercase()))
                    || INDEX_FILES
                        .iter()
                        .any(|sfx| known_paths.contains(&format!("{stem}{sfx}").to_ascii_lowercase()))
            });

            if !found {
                push_diagnostic(
                    report,
                    DiagnosticCategory::Unresolved,
                    rel_path,
                    idx + 1,
                    format!("Unresolved relative import '{spec}' (target file not found)."),
                );
            }
        }
    }
}

fn check_rust_modules(
    rel_path: &str,
    content: &str,
    known_paths: &BTreeSet<String>,
    report: &mut ProjectScanReport,
) {
    let Ok(mod_re) = Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*;")
    else {
        return;
    };
    let Ok(path_attr_re) = Regex::new(r#"#\[path\s*=\s*"([^"]+)"\]"#) else {
        return;
    };

    let base_dir = parent_dir(rel_path);
    let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let lines: Vec<&str> = content.lines().collect();

    for (idx, line_text) in lines.iter().enumerate() {
        let Some(cap) = mod_re.captures(line_text) else {
            continue;
        };
        let mod_name = &cap[1];

        // Check up to 3 preceding lines for `#[path = "..."]`.
        let mut explicit_path: Option<String> = None;
        for back in 1..=3 {
            if idx >= back {
                if let Some(attr_cap) = path_attr_re.captures(lines[idx - back]) {
                    explicit_path = Some(attr_cap[1].to_owned());
                    break;
                }
            }
        }

        if let Some(attr_rel) = explicit_path {
            let resolved = normalize_rel_join(base_dir, &attr_rel);
            let exists = resolved
                .as_deref()
                .is_some_and(|p| known_paths.contains(&p.to_ascii_lowercase()));
            if !exists {
                push_diagnostic(
                    report,
                    DiagnosticCategory::Unresolved,
                    rel_path,
                    idx + 1,
                    format!("Unresolved Rust module '{mod_name}' (#[path = \"{attr_rel}\"] not found)."),
                );
            }
            continue;
        }

        let mod_dir = if matches!(file_name, "lib.rs" | "main.rs" | "mod.rs") {
            base_dir.to_owned()
        } else {
            let stem = file_name.strip_suffix(".rs").unwrap_or(file_name);
            if base_dir.is_empty() {
                stem.to_owned()
            } else {
                format!("{base_dir}/{stem}")
            }
        };

        let direct = if mod_dir.is_empty() {
            format!("{mod_name}.rs")
        } else {
            format!("{mod_dir}/{mod_name}.rs")
        };
        let nested = if mod_dir.is_empty() {
            format!("{mod_name}/mod.rs")
        } else {
            format!("{mod_dir}/{mod_name}/mod.rs")
        };

        if !known_paths.contains(&direct.to_ascii_lowercase())
            && !known_paths.contains(&nested.to_ascii_lowercase())
        {
            push_diagnostic(
                report,
                DiagnosticCategory::Unresolved,
                rel_path,
                idx + 1,
                format!("Unresolved Rust module '{mod_name}' (expected {direct} or {nested})."),
            );
        }
    }
}

fn check_cpp_includes(
    rel_path: &str,
    content: &str,
    known_paths: &BTreeSet<String>,
    report: &mut ProjectScanReport,
) {
    let Ok(inc_re) = Regex::new(r#"^\s*#include\s+"([^"]+)""#) else {
        return;
    };
    let base_dir = parent_dir(rel_path);
    for (idx, line_text) in content.lines().enumerate() {
        let Some(cap) = inc_re.captures(line_text) else {
            continue;
        };
        let header = &cap[1];
        let candidates = [
            normalize_rel_join(base_dir, header),
            normalize_rel_join("", header),
            normalize_rel_join("include", header),
        ];
        let found = candidates
            .into_iter()
            .flatten()
            .any(|p| known_paths.contains(&p.to_ascii_lowercase()));
        if !found {
            push_diagnostic(
                report,
                DiagnosticCategory::Unresolved,
                rel_path,
                idx + 1,
                format!("Unresolved local header '{header}'."),
            );
        }
    }
}

fn check_todo_and_stub_markers(rel_path: &str, content: &str, report: &mut ProjectScanReport) {
    let Ok(todo_re) = Regex::new(r"\b(TODO|FIXME|XXX|UNIMPLEMENTED)\b[:\s-]*(.*)$") else {
        return;
    };
    for (idx, line_text) in content.lines().enumerate() {
        if line_text.contains("todo!(") || line_text.contains("unimplemented!(") {
            push_diagnostic(
                report,
                DiagnosticCategory::Unresolved,
                rel_path,
                idx + 1,
                "Unimplemented Rust placeholder macro found.".to_owned(),
            );
            continue;
        }
        if let Some(cap) = todo_re.captures(line_text) {
            let tag = &cap[1];
            let detail = cap[2].trim();
            let reason = if detail.is_empty() {
                format!("Unresolved {tag} marker.")
            } else {
                let short: String = detail.chars().take(80).collect();
                format!("Unresolved {tag}: {short}")
            };
            push_diagnostic(report, DiagnosticCategory::Unresolved, rel_path, idx + 1, reason);
        }
    }
}

fn check_manifest_file(
    rel_path: &str,
    content: &str,
    known_paths: &BTreeSet<String>,
    report: &mut ProjectScanReport,
) {
    let base = rel_path.rsplit('/').next().unwrap_or(rel_path).to_ascii_lowercase();
    let base_dir = parent_dir(rel_path);

    if base == "package.json" {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(content) {
            for field in ["main", "module", "types"] {
                if let Some(target) = val.get(field).and_then(|v| v.as_str()) {
                    let trimmed = target.trim();
                    if !trimmed.is_empty()
                        && !trimmed.starts_with("http")
                        && !trimmed.starts_with("dist/")
                        && !trimmed.starts_with("./dist/")
                    {
                        if let Some(resolved) = normalize_rel_join(base_dir, trimmed) {
                            if !known_paths.contains(&resolved.to_ascii_lowercase()) {
                                push_diagnostic(
                                    report,
                                    DiagnosticCategory::Unresolved,
                                    rel_path,
                                    1,
                                    format!("Manifest entry '{trimmed}' in package.json '{field}' was not found."),
                                );
                            }
                        }
                    }
                }
            }
        }
    } else if base == "cargo.toml" {
        let has_workspace = content.contains("[workspace]");
        let Ok(path_re) = Regex::new(r#"(?m)^\s*path\s*=\s*"([^"]+)""#) else {
            return;
        };
        let mut explicit_paths = Vec::new();
        for (idx, line_text) in content.lines().enumerate() {
            if let Some(cap) = path_re.captures(line_text) {
                let target = cap[1].trim();
                explicit_paths.push((idx + 1, target.to_owned()));
            }
        }
        for (line_no, target) in &explicit_paths {
            let exists = normalize_rel_join(base_dir, target)
                .is_some_and(|p| known_paths.contains(&p.to_ascii_lowercase()));
            if !exists {
                push_diagnostic(
                    report,
                    DiagnosticCategory::Unresolved,
                    rel_path,
                    *line_no,
                    format!("Cargo.toml target path '{target}' was not found."),
                );
            }
        }
        if !has_workspace && explicit_paths.is_empty() {
            let lib_rs = normalize_rel_join(base_dir, "src/lib.rs")
                .is_some_and(|p| known_paths.contains(&p.to_ascii_lowercase()));
            let main_rs = normalize_rel_join(base_dir, "src/main.rs")
                .is_some_and(|p| known_paths.contains(&p.to_ascii_lowercase()));
            if !lib_rs && !main_rs {
                push_diagnostic(
                    report,
                    DiagnosticCategory::Unresolved,
                    rel_path,
                    1,
                    "Cargo.toml has no src/lib.rs, src/main.rs, or explicit target path.".to_owned(),
                );
            }
        }
    }
}

fn preprocess_rust_for_brackets(content: &str) -> String {
    let chars: Vec<char> = content.chars().collect();
    let mut out = String::with_capacity(content.len());
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied().unwrap_or('\0');

        // Preserve line comments verbatim (bracket_checker skips them, keep \n intact)
        if ch == '/' && next == '/' {
            while i < chars.len() && chars[i] != '\n' {
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }
        // Preserve block comments verbatim
        if ch == '/' && next == '*' {
            out.push('/');
            out.push('*');
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                out.push(chars[i]);
                i += 1;
            }
            if i + 1 < chars.len() {
                out.push('*');
                out.push('/');
                i += 2;
            }
            continue;
        }

        // Handle Rust raw string literals: r#"..."#, r##"..."##, br#"..."#
        let is_raw_prefix = (ch == 'r' || (ch == 'b' && next == 'r'))
            && (i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_'));
        if is_raw_prefix {
            let mut cursor = if ch == 'b' { i + 2 } else { i + 1 };
            let mut hashes = 0usize;
            while cursor < chars.len() && chars[cursor] == '#' {
                hashes += 1;
                cursor += 1;
            }
            if hashes > 0 && cursor < chars.len() && chars[cursor] == '"' {
                // Replace raw string body with spaces (preserving newlines) so internal quotes/brackets are ignored
                out.push_str("\"");
                cursor += 1;
                while cursor < chars.len() {
                    if chars[cursor] == '"' {
                        let mut matched = 0usize;
                        while matched < hashes
                            && cursor + 1 + matched < chars.len()
                            && chars[cursor + 1 + matched] == '#'
                        {
                            matched += 1;
                        }
                        if matched == hashes {
                            cursor += 1 + hashes;
                            break;
                        }
                    }
                    out.push(if chars[cursor] == '\n' { '\n' } else { ' ' });
                    cursor += 1;
                }
                out.push('"');
                i = cursor;
                continue;
            }
        }

        // Normal double-quoted string
        if ch == '"' {
            out.push('"');
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                out.push(c);
                if c == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                i += 1;
                if c == '"' {
                    break;
                }
            }
            continue;
        }

        // Single quote: Rust char literal ('x', '\n', '\u{...}') vs lifetime ('a, 'static)
        if ch == '\'' {
            if next == '\\' {
                out.push('\'');
                out.push('\\');
                i += 2;
                let limit = (i + 12).min(chars.len());
                while i < limit && chars[i] != '\n' {
                    let c = chars[i];
                    out.push(c);
                    i += 1;
                    if c == '\'' {
                        break;
                    }
                }
                continue;
            }
            if i + 2 < chars.len() && next != '\n' && next != '\'' && chars[i + 2] == '\'' {
                out.push('\'');
                out.push(next);
                out.push('\'');
                i += 3;
                continue;
            }
            // Lifetime apostrophe -> blank it so bracket_checker never treats it as a quote
            out.push(' ');
            i += 1;
            continue;
        }

        out.push(ch);
        i += 1;
    }
    out
}

/// Scans an in-memory map of `(relative_path -> content)` entries.
pub fn scan_in_memory_files(files: &BTreeMap<String, String>) -> ProjectScanReport {
    let mut report = ProjectScanReport {
        scanned_files: files.len(),
        errors: Vec::new(),
        unresolved: Vec::new(),
    };
    let known_paths: BTreeSet<String> = files.keys().map(|k| k.to_ascii_lowercase()).collect();

    for (rel_path, content) in files {
        let lower = rel_path.to_ascii_lowercase();
        let ext = lower.rsplit('.').next().unwrap_or("");

        if ext == "json" {
            if let Err(err) = serde_json::from_str::<serde_json::Value>(content) {
                push_diagnostic(
                    &mut report,
                    DiagnosticCategory::Error,
                    rel_path,
                    err.line().max(1),
                    format!("Invalid JSON syntax: {err}"),
                );
            }
        } else if matches!(
            ext,
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "mts"
                | "cts"
                | "mjs"
                | "cjs"
                | "kt"
                | "kts"
                | "java"
                | "c"
                | "cc"
                | "cpp"
                | "cxx"
                | "h"
                | "hpp"
                | "css"
                | "scss"
        ) {
            let balance = if ext == "rs" {
                let normalized = preprocess_rust_for_brackets(content);
                check_brackets(&normalized)
            } else {
                check_brackets(content)
            };
            for issue in balance.issues {
                push_diagnostic(
                    &mut report,
                    DiagnosticCategory::Error,
                    rel_path,
                    issue.line,
                    issue.message,
                );
            }
        }

        if matches!(ext, "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs") {
            check_js_ts_imports(rel_path, content, &known_paths, &mut report);
        } else if ext == "rs" {
            check_rust_modules(rel_path, content, &known_paths, &mut report);
        } else if matches!(ext, "c" | "cc" | "cpp" | "cxx" | "h" | "hpp") {
            check_cpp_includes(rel_path, content, &known_paths, &mut report);
        }

        if !matches!(ext, "md" | "txt") {
            check_todo_and_stub_markers(rel_path, content, &mut report);
        }

        check_manifest_file(rel_path, content, &known_paths, &mut report);
    }

    report
}

/// Scans a bounded folder tree respecting `PathGuard` and `restricted_paths`.
pub fn scan_folder(
    guard: &PathGuard,
    root: &Path,
    folder: &Path,
) -> Result<ProjectScanReport, String> {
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

    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let mut stack = vec![(folder_canon.clone(), 0usize)];
    let mut total_bytes = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH || files.len() >= MAX_SCAN_FILES {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.flatten().collect();
        children.sort_by_key(|e| e.file_name());

        for entry in children {
            if files.len() >= MAX_SCAN_FILES || total_bytes >= MAX_TOTAL_BYTES {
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
                if !is_ignored_dir(&name) && !is_sensitive_or_restricted(guard, root, &canon, &rel)
                {
                    stack.push((canon, depth + 1));
                }
                continue;
            }
            if !kind.is_file() || is_sensitive_or_restricted(guard, root, &canon, &rel) {
                continue;
            }
            if let Ok(content) = read_text(&canon, MAX_FILE_BYTES) {
                total_bytes = total_bytes.saturating_add(content.len());
                files.insert(rel, content);
            }
        }
    }

    Ok(scan_in_memory_files(&files))
}

/// Scans the active managed workspace respecting `PathGuard` and `restricted_paths`.
pub fn scan_workspace(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
) -> Result<ProjectScanReport, String> {
    let ws_root = managed_workspace(guard, root, workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    scan_folder(guard, root, &ws_root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_syntax_errors_broken_imports_todos_and_manifest_mismatches() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("local_paths/workspaces/demo");
        fs::create_dir_all(ws.join("src")).unwrap();
        fs::create_dir_all(ws.join("secrets")).unwrap();

        fs::write(ws.join("package.json"), r#"{"name":"demo","main":"src/missing.ts"}"#).unwrap();
        fs::write(
            ws.join("src/app.ts"),
            "import { ok } from './missing_dep';\nexport function run() {\n  const x = (1 + 2;\n  // TODO: handle edge case\n}\n",
        )
        .unwrap();
        fs::write(ws.join(".env"), "API_KEY=secret\n").unwrap();
        fs::write(ws.join("secrets/broken.json"), "{invalid").unwrap();

        let mut guard = PathGuard::new(root.clone(), None);
        guard
            .add_restricted("local_paths/workspaces/demo/secrets")
            .unwrap();

        let report = scan_workspace(&guard, &root, "demo").unwrap();
        assert_eq!(report.scanned_files, 2);
        assert!(report
            .errors
            .iter()
            .any(|d| d.file_path == "src/app.ts" && (d.line == 5 || d.reason.contains("3:"))));
        assert!(report
            .unresolved
            .iter()
            .any(|d| d.file_path == "src/app.ts" && d.reason.contains("./missing_dep")));
        assert!(report
            .unresolved
            .iter()
            .any(|d| d.file_path == "src/app.ts" && d.reason.contains("TODO")));
        assert!(report
            .unresolved
            .iter()
            .any(|d| d.file_path == "package.json" && d.reason.contains("src/missing.ts")));
        assert!(!report.errors.iter().any(|d| d.file_path.contains("secrets")));
    }
}
