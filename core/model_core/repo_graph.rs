//! Phase 30 — Bounded, PathGuard-safe Deep Repo Knowledge Graph.
//! Builds a structured graph of workspace crates/packages, subsystems, domain roles,
//! key entrypoints, README purpose excerpt, and cross-module dependency edges.

use crate::edit_plan::{is_project_relative, managed_workspace, read_text};
use crate::folder_workflow_scanner::{infer_project_purpose, ProjectPurposeSummary};
use crate::hindi_locale::ReplyLocale;
use crate::language_detector::{detect_language_spec, FileRole};
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use crate::symbol_index::SymbolIndex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const MAX_GRAPH_DEPTH: usize = 10;
const MAX_GRAPH_FILES: usize = 384;
const MAX_MANIFEST_READ_BYTES: usize = 64 * 1024;
const MAX_SOURCE_EDGE_BYTES: usize = 64 * 1024;
const MAX_TOTAL_READ_BYTES: usize = 3 * 1024 * 1024;
const MAX_SNIPPET_FILES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CratePackageNode {
    pub name: String,
    pub manifest_path: String,
    pub kind: String,
    pub dependencies: Vec<String>,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemNode {
    pub name: String,
    pub role: String,
    pub file_count: usize,
    pub sample_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyEdge {
    pub from: String,
    pub to: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoGraph {
    pub workspace_name: String,
    pub packages: Vec<CratePackageNode>,
    pub subsystems: Vec<SubsystemNode>,
    pub entrypoints: Vec<String>,
    pub readme_excerpt: Option<String>,
    pub edges: Vec<DependencyEdge>,
    pub purpose: ProjectPurposeSummary,
    pub language_counts: BTreeMap<String, usize>,
    pub scanned_files: Vec<String>,
    pub total_files_scanned: usize,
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

fn is_manifest_base(base_lower: &str) -> bool {
    matches!(
        base_lower,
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
    )
}

fn is_readme_base(base_lower: &str) -> bool {
    matches!(
        base_lower,
        "readme.md" | "readme.txt" | "readme" | "readme.rst" | "readme.adoc"
    )
}

fn is_source_for_edges(rel_lower: &str) -> bool {
    [
        ".rs",
        ".ts",
        ".tsx",
        ".js",
        ".jsx",
        ".mts",
        ".cts",
        ".mjs",
        ".cjs",
        ".kt",
        ".kts",
        ".java",
        ".xml",
        ".gradle",
        ".gradle.kts",
        ".py",
        ".go",
        ".c",
        ".cc",
        ".cpp",
        ".cxx",
        ".h",
        ".hpp",
        ".css",
        ".html",
    ]
    .iter()
    .any(|ext| rel_lower.ends_with(ext))
}

fn strip_inline_toml_comment(raw: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return raw[..idx].trim(),
            _ => {}
        }
    }
    raw.trim()
}

fn parse_cargo_toml_node(manifest_path: &str, text: &str) -> CratePackageNode {
    let mut name = String::new();
    let mut dependencies = Vec::new();
    let mut members = Vec::new();
    let mut section = String::new();
    let mut reading_members_array = false;

    for raw_line in text.lines() {
        let line = strip_inline_toml_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        if reading_members_array {
            for part in line.split(',') {
                let item = part
                    .trim()
                    .trim_matches(|c: char| matches!(c, '[' | ']' | '"' | '\''))
                    .trim();
                if !item.is_empty() && !members.iter().any(|m| m == item) {
                    members.push(item.to_owned());
                }
            }
            if line.contains(']') {
                reading_members_array = false;
            }
            continue;
        }

        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }

        let Some((key_raw, val_raw)) = line.split_once('=') else {
            continue;
        };
        let key = key_raw.trim().trim_matches(|c: char| matches!(c, '"' | '\''));
        let val = val_raw.trim();

        if section == "package" && key == "name" && name.is_empty() {
            let parsed = val.trim_matches(|c: char| matches!(c, '"' | '\'')).trim();
            if !parsed.is_empty() {
                name = parsed.to_owned();
            }
        } else if section == "workspace" && key == "members" {
            for part in val.split(',') {
                let item = part
                    .trim()
                    .trim_matches(|c: char| matches!(c, '[' | ']' | '"' | '\''))
                    .trim();
                if !item.is_empty() && !members.iter().any(|m| m == item) {
                    members.push(item.to_owned());
                }
            }
            if val.contains('[') && !val.contains(']') {
                reading_members_array = true;
            }
        } else if matches!(
            section.as_str(),
            "dependencies" | "dev-dependencies" | "build-dependencies"
        ) || section.starts_with("workspace.dependencies")
        {
            if !key.is_empty() && !dependencies.iter().any(|d| d == key) && dependencies.len() < 32 {
                dependencies.push(key.to_owned());
            }
        }
    }

    if name.is_empty() {
        let unix_path = manifest_path.replace('\\', "/");
        let dir = unix_path
            .rsplit_once('/')
            .map(|(d, _)| d)
            .unwrap_or("workspace");
        name = dir.rsplit('/').next().unwrap_or("workspace").to_owned();
    }

    CratePackageNode {
        name,
        manifest_path: manifest_path.to_owned(),
        kind: if !members.is_empty() {
            "cargo-workspace".to_owned()
        } else {
            "cargo".to_owned()
        },
        dependencies,
        members,
    }
}

fn parse_package_json_node(manifest_path: &str, text: &str) -> CratePackageNode {
    let mut name = String::new();
    let mut dependencies = Vec::new();
    let mut members = Vec::new();

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
        if let Some(n) = val.get("name").and_then(|v| v.as_str()) {
            name = n.trim().to_owned();
        }
        for section in ["dependencies", "devDependencies", "peerDependencies"] {
            if let Some(obj) = val.get(section).and_then(|v| v.as_object()) {
                for dep in obj.keys() {
                    if !dependencies.iter().any(|d| d == dep) && dependencies.len() < 32 {
                        dependencies.push(dep.clone());
                    }
                }
            }
        }
        if let Some(ws_arr) = val.get("workspaces").and_then(|v| v.as_array()) {
            for entry in ws_arr.iter().filter_map(|v| v.as_str()) {
                let clean = entry.trim();
                if !clean.is_empty() && !members.iter().any(|m| m == clean) {
                    members.push(clean.to_owned());
                }
            }
        }
    }

    if name.is_empty() {
        let unix_path = manifest_path.replace('\\', "/");
        let dir = unix_path
            .rsplit_once('/')
            .map(|(d, _)| d)
            .unwrap_or("node-app");
        name = dir.rsplit('/').next().unwrap_or("node-app").to_owned();
    }

    CratePackageNode {
        name,
        manifest_path: manifest_path.to_owned(),
        kind: "npm".to_owned(),
        dependencies,
        members,
    }
}

fn parse_gradle_node(manifest_path: &str, text: &str) -> CratePackageNode {
    let mut dependencies = Vec::new();
    let mut members = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("include(").or_else(|| trimmed.strip_prefix("include ")) {
            for part in rest.split(',') {
                let clean = part
                    .trim()
                    .trim_matches(|c: char| matches!(c, '(' | ')' | '"' | '\'' | ':'))
                    .trim();
                if !clean.is_empty() && !members.iter().any(|m| m == clean) {
                    members.push(clean.to_owned());
                }
            }
        }
        if trimmed.contains("project(") {
            if let Some(start) = trimmed.find("project(") {
                let tail = &trimmed[start + "project(".len()..];
                if let Some(end) = tail.find(')') {
                    let dep = tail[..end]
                        .trim()
                        .trim_matches(|c: char| matches!(c, '"' | '\'' | ':'))
                        .to_owned();
                    if !dep.is_empty() && !dependencies.iter().any(|d| d == &dep) {
                        dependencies.push(dep);
                    }
                }
            }
        } else if (trimmed.starts_with("implementation") || trimmed.starts_with("api"))
            && (trimmed.contains('"') || trimmed.contains('\''))
        {
            let quote = if trimmed.contains('"') { '"' } else { '\'' };
            if let Some(first) = trimmed.find(quote) {
                let after = &trimmed[first + 1..];
                if let Some(second) = after.find(quote) {
                    let dep = after[..second].trim();
                    if !dep.is_empty()
                        && !dependencies.iter().any(|d| d == dep)
                        && dependencies.len() < 32
                    {
                        dependencies.push(dep.to_owned());
                    }
                }
            }
        }
    }

    let unix_path = manifest_path.replace('\\', "/");
    let dir = unix_path
        .rsplit_once('/')
        .map(|(d, _)| d)
        .unwrap_or("android");
    let name = dir.rsplit('/').next().unwrap_or("android").to_owned();

    CratePackageNode {
        name,
        manifest_path: manifest_path.to_owned(),
        kind: "gradle".to_owned(),
        dependencies,
        members,
    }
}

fn parse_cmake_node(manifest_path: &str, text: &str) -> CratePackageNode {
    let mut name = String::new();
    let mut dependencies = Vec::new();

    for line in text.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if lower.starts_with("project(") && name.is_empty() {
            if let Some(inner) = line
                .trim()
                .strip_prefix("project(")
                .or_else(|| line.trim().strip_prefix("PROJECT("))
            {
                let token = inner
                    .split(|c: char| c.is_whitespace() || c == ')')
                    .find(|s| !s.is_empty());
                if let Some(proj) = token {
                    name = proj.to_owned();
                }
            }
        } else if lower.starts_with("target_link_libraries(") {
            if let Some(start) = line.find('(') {
                if let Some(end) = line[start + 1..].find(')') {
                    let inner = &line[start + 1..start + 1 + end];
                    for tok in inner.split_whitespace().skip(1) {
                        if !matches!(tok, "PUBLIC" | "PRIVATE" | "INTERFACE")
                            && !dependencies.iter().any(|d| d == tok)
                            && dependencies.len() < 24
                        {
                            dependencies.push(tok.to_owned());
                        }
                    }
                }
            }
        }
    }

    if name.is_empty() {
        let unix_path = manifest_path.replace('\\', "/");
        let dir = unix_path
            .rsplit_once('/')
            .map(|(d, _)| d)
            .unwrap_or("cpp-target");
        name = dir.rsplit('/').next().unwrap_or("cpp-target").to_owned();
    }

    CratePackageNode {
        name,
        manifest_path: manifest_path.to_owned(),
        kind: "cmake".to_owned(),
        dependencies,
        members: Vec::new(),
    }
}

fn classify_subsystem_bucket(rel_path: &str) -> (String, &'static str) {
    let norm = rel_path.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    let bucket = if parts.len() <= 1 {
        "root".to_owned()
    } else if matches!(parts[0], "crates" | "packages" | "modules" | "core" | "apps" | "android")
        && parts.len() >= 3
    {
        format!("{}/{}", parts[0], parts[1])
    } else {
        parts[0].to_owned()
    };

    let lower = norm.to_ascii_lowercase();
    let role = if lower.contains("codec")
        || lower.contains("container")
        || lower.contains("demux")
        || lower.contains("mux")
    {
        "codecs & containers"
    } else if lower.contains("timeline") || lower.contains("track") || lower.contains("clip") {
        "timeline & composition"
    } else if lower.contains("render")
        || lower.contains("wgpu")
        || lower.contains("shader")
        || lower.contains("gpu")
    {
        "rendering & GPU pipeline"
    } else if lower.contains("audio") {
        "audio processing"
    } else if lower.contains("subtitle") {
        "subtitles & captions"
    } else if lower.contains("export") || lower.contains("transcode") {
        "media export & transcoding"
    } else if lower.contains("jni")
        || lower.contains("mediacodec")
        || lower.contains("android")
        || lower.contains("ndk")
    {
        "Android / JNI platform bridge"
    } else if lower.contains("src-tauri") {
        "Tauri desktop IPC bridge"
    } else if lower.contains("app_ui")
        || lower.contains("components")
        || lower.contains("ui")
        || lower.ends_with(".tsx")
        || lower.ends_with(".jsx")
    {
        "frontend UI & panels"
    } else if lower.contains("model_core") || lower.contains("model_creator") {
        "local model runtime & chat core"
    } else if lower.contains("compiler") || lower.contains("audit") {
        "diagnostics & static analysis"
    } else if lower.contains("security") || lower.contains("path_guard") {
        "security & path policy"
    } else if lower.contains("test") || lower.contains("verify_gate") || lower.contains("smoke") {
        "tests & verification gates"
    } else if lower.contains("tool") || lower.contains("script") {
        "developer tools & scripts"
    } else if lower.ends_with(".md") || lower.contains("docs") {
        "documentation"
    } else {
        "core source module"
    };

    (bucket, role)
}

fn push_edge(edges: &mut Vec<DependencyEdge>, from: &str, to: &str, reason: &str) {
    if from.is_empty() || to.is_empty() || from == to || edges.len() >= 48 {
        return;
    }
    if !edges
        .iter()
        .any(|e| e.from == from && e.to == to && e.reason == reason)
    {
        edges.push(DependencyEdge {
            from: from.to_owned(),
            to: to.to_owned(),
            reason: reason.to_owned(),
        });
    }
}

fn resolve_relative_dir(from_file: &str, spec: &str) -> Option<String> {
    let base_dir = from_file.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut stack: Vec<&str> = base_dir
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let unix_spec = spec.replace('\\', "/");
    for seg in unix_spec.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop()?;
        } else {
            stack.push(seg);
        }
    }
    if stack.is_empty() {
        None
    } else {
        Some(stack.join("/"))
    }
}

fn assemble_repo_graph(
    workspace_name: &str,
    paths: &[String],
    contents: &BTreeMap<String, String>,
    truncated: bool,
) -> RepoGraph {
    let mut language_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut entrypoints = Vec::new();
    let mut packages = Vec::new();
    let mut snippets: Vec<(String, String)> = Vec::new();
    let mut subsystem_map: BTreeMap<String, (String, usize, Vec<String>)> = BTreeMap::new();

    for rel in paths {
        let norm = rel.replace('\\', "/");
        let spec = detect_language_spec(&norm);
        *language_counts
            .entry(spec.language.to_owned())
            .or_insert(0) += 1;

        if spec.role == FileRole::Entrypoint
            && !entrypoints.contains(&norm)
            && entrypoints.len() < 12
        {
            entrypoints.push(norm.clone());
        }

        let (bucket, role) = classify_subsystem_bucket(&norm);
        let entry = subsystem_map
            .entry(bucket)
            .or_insert_with(|| (role.to_owned(), 0, Vec::new()));
        entry.1 += 1;
        if entry.2.len() < 4 {
            entry.2.push(norm.clone());
        }

        let base_lower = norm
            .rsplit('/')
            .next()
            .unwrap_or(norm.as_str())
            .to_ascii_lowercase();

        if let Some(body) = contents.get(&norm) {
            if (is_manifest_base(&base_lower) || is_readme_base(&base_lower))
                && snippets.len() < MAX_SNIPPET_FILES
            {
                snippets.push((norm.clone(), body.clone()));
            }
            if base_lower == "cargo.toml" {
                packages.push(parse_cargo_toml_node(&norm, body));
            } else if base_lower == "package.json" {
                packages.push(parse_package_json_node(&norm, body));
            } else if base_lower == "build.gradle"
                || base_lower == "build.gradle.kts"
                || base_lower == "settings.gradle"
                || base_lower == "settings.gradle.kts"
            {
                packages.push(parse_gradle_node(&norm, body));
            } else if base_lower == "cmakelists.txt" {
                packages.push(parse_cmake_node(&norm, body));
            }
        }
    }

    let mut subsystems: Vec<SubsystemNode> = subsystem_map
        .into_iter()
        .map(|(name, (role, file_count, sample_files))| SubsystemNode {
            name,
            role,
            file_count,
            sample_files,
        })
        .collect();
    subsystems.sort_by(|a, b| b.file_count.cmp(&a.file_count).then_with(|| a.name.cmp(&b.name)));

    // Build dependency edges across known workspace packages & subsystem buckets.
    let mut edges = Vec::new();
    let pkg_names: BTreeSet<String> = packages
        .iter()
        .map(|p| p.name.clone())
        .chain(packages.iter().map(|p| p.name.replace('-', "_")))
        .collect();

    for pkg in &packages {
        for member in &pkg.members {
            let member_norm = member.trim_matches('/').to_owned();
            if !member_norm.is_empty() {
                push_edge(&mut edges, &pkg.name, &member_norm, "workspace-member");
            }
        }
        for dep in &pkg.dependencies {
            if pkg_names.contains(dep) || pkg_names.contains(&dep.replace('-', "_")) {
                push_edge(&mut edges, &pkg.name, dep, "manifest-dependency");
            }
        }
    }

    let subsystem_buckets: BTreeSet<String> = subsystems.iter().map(|s| s.name.clone()).collect();

    for (rel, body) in contents {
        let lower = rel.to_ascii_lowercase();
        if !is_source_for_edges(&lower) {
            continue;
        }
        let (from_bucket, _) = classify_subsystem_bucket(rel);
        for line in body.lines().take(240) {
            let trimmed = line.trim();
            if lower.ends_with(".rs") {
                if let Some(rest) = trimmed.strip_prefix("use crate::") {
                    if let Some(target_mod) = rest
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .next()
                        .filter(|s| !s.is_empty())
                    {
                        for bucket in &subsystem_buckets {
                            if bucket.ends_with(target_mod) || bucket == target_mod {
                                push_edge(&mut edges, &from_bucket, bucket, "rust-crate-use");
                            }
                        }
                    }
                } else if trimmed.starts_with("use ") && trimmed.contains("::") {
                    if let Some(crate_seg) = trimmed
                        .strip_prefix("use ")
                        .and_then(|s| s.split("::").next())
                        .map(str::trim)
                    {
                        if pkg_names.contains(crate_seg) {
                            push_edge(&mut edges, &from_bucket, crate_seg, "rust-use");
                        }
                    }
                }
            } else if (lower.ends_with(".ts")
                || lower.ends_with(".tsx")
                || lower.ends_with(".js")
                || lower.ends_with(".jsx"))
                && (trimmed.starts_with("import ") || trimmed.starts_with("export "))
            {
                if let Some(from_idx) = trimmed.find(" from ") {
                    let quote_tail = trimmed[from_idx + 6..].trim();
                    let quote_char = quote_tail.chars().next();
                    if matches!(quote_char, Some('\'') | Some('"')) {
                        let q = quote_char.unwrap();
                        if let Some(end_idx) = quote_tail[1..].find(q) {
                            let spec = &quote_tail[1..1 + end_idx];
                            if spec.starts_with('.') {
                                if let Some(resolved) = resolve_relative_dir(rel, spec) {
                                    let (to_bucket, _) = classify_subsystem_bucket(&resolved);
                                    push_edge(&mut edges, &from_bucket, &to_bucket, "ts-import");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let purpose = infer_project_purpose(paths, &snippets, &entrypoints);
    let readme_excerpt = purpose.readme_excerpt.clone();

    RepoGraph {
        workspace_name: workspace_name.to_owned(),
        packages,
        subsystems,
        entrypoints,
        readme_excerpt,
        edges,
        purpose,
        language_counts,
        scanned_files: paths.to_vec(),
        total_files_scanned: paths.len(),
        truncated,
    }
}

/// Builds a `RepoGraph` purely from an in-memory map of relative paths -> file contents.
pub fn build_repo_graph_from_memory(
    workspace_name: &str,
    files: &BTreeMap<String, String>,
) -> RepoGraph {
    let paths: Vec<String> = files
        .keys()
        .take(MAX_GRAPH_FILES)
        .map(|k| k.replace('\\', "/"))
        .collect();
    let truncated = files.len() > MAX_GRAPH_FILES;
    let mut normalized = BTreeMap::new();
    for path in &paths {
        if let Some(body) = files.get(path).or_else(|| files.get(&path.replace('/', "\\"))) {
            normalized.insert(path.clone(), body.clone());
        }
    }
    assemble_repo_graph(workspace_name, &paths, &normalized, truncated)
}

/// Scans a bounded folder tree respecting `PathGuard` and `restricted_paths` to build `RepoGraph`.
pub fn build_repo_graph_in_folder(
    guard: &PathGuard,
    root: &Path,
    folder: &Path,
    workspace_label: &str,
) -> Result<RepoGraph, String> {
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
    let mut scanned_paths = Vec::new();
    let mut contents = BTreeMap::new();
    let mut total_bytes_read = 0usize;
    let mut truncated = false;

    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_GRAPH_DEPTH || scanned_paths.len() >= MAX_GRAPH_FILES {
            if scanned_paths.len() >= MAX_GRAPH_FILES {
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
            if scanned_paths.len() >= MAX_GRAPH_FILES {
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
                    if depth == MAX_GRAPH_DEPTH {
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

            scanned_paths.push(rel.clone());
            let base_lower = name.to_ascii_lowercase();
            let rel_lower = rel.to_ascii_lowercase();
            let should_read = is_manifest_base(&base_lower)
                || is_readme_base(&base_lower)
                || is_source_for_edges(&rel_lower);
            if should_read && total_bytes_read < MAX_TOTAL_READ_BYTES {
                let cap = if is_manifest_base(&base_lower) || is_readme_base(&base_lower) {
                    MAX_MANIFEST_READ_BYTES
                } else {
                    MAX_SOURCE_EDGE_BYTES
                };
                if let Ok(raw) = read_text(&canon, cap) {
                    let clean = redact_text(&raw, guard.restricted_paths(), root).redacted;
                    total_bytes_read = total_bytes_read.saturating_add(clean.len());
                    contents.insert(rel, clean);
                }
            }
        }
    }

    scanned_paths.sort();
    Ok(assemble_repo_graph(
        workspace_label,
        &scanned_paths,
        &contents,
        truncated,
    ))
}

/// Builds a `RepoGraph` for the active managed workspace under `PathGuard`.
pub fn build_repo_graph(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
) -> Result<RepoGraph, String> {
    let ws_root = managed_workspace(guard, root, workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    build_repo_graph_in_folder(guard, root, &ws_root, workspace)
}

/// Formats a structured `DeepExplain` architectural overview from `RepoGraph` and `SymbolIndex`.
pub fn format_repo_graph_summary(
    graph: &RepoGraph,
    index: Option<&SymbolIndex>,
    locale: ReplyLocale,
) -> String {
    if graph.total_files_scanned == 0 {
        return match locale {
            ReplyLocale::HindiDevanagari => "अभी कोई प्रोजेक्ट फ़ाइलें लोड नहीं हैं। आर्किटेक्चर देखने के लिए बाईं ओर से फ़ोल्डर खोलें या फ़ाइल बनाएँ।".to_owned(),
            ReplyLocale::Hinglish => "Abhi koi project files load nahi hain. Architecture dekhne ke liye Open Folder se folder kholein ya nayi file banayein.".to_owned(),
            ReplyLocale::English => "No project files are loaded yet. Open a folder from the Explorer or create files to inspect the repository architecture.".to_owned(),
        };
    }

    let pkgs = if graph.packages.is_empty() {
        "none detected".to_owned()
    } else {
        graph
            .packages
            .iter()
            .take(6)
            .map(|p| format!("{} ({}, {})", p.name, p.kind, p.manifest_path))
            .collect::<Vec<_>>()
            .join("; ")
    };

    let subs = if graph.subsystems.is_empty() {
        "workspace root".to_owned()
    } else {
        graph
            .subsystems
            .iter()
            .take(6)
            .map(|s| format!("{} [{} — {} files]", s.name, s.role, s.file_count))
            .collect::<Vec<_>>()
            .join("; ")
    };

    let entries = if graph.entrypoints.is_empty() {
        "none detected".to_owned()
    } else {
        graph
            .entrypoints
            .iter()
            .take(6)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    };

    let edges_text = if graph.edges.is_empty() {
        "no cross-module links detected".to_owned()
    } else {
        graph
            .edges
            .iter()
            .take(6)
            .map(|e| format!("{} -> {} ({})", e.from, e.to, e.reason))
            .collect::<Vec<_>>()
            .join("; ")
    };

    let sym_line = if let Some(idx) = index {
        let top_syms = idx
            .declarations
            .iter()
            .take(6)
            .map(|d| format!("{} ({}:{})", d.name, d.file_path, d.line))
            .collect::<Vec<_>>()
            .join(", ");
        let sample_note = if top_syms.is_empty() {
            String::new()
        } else {
            format!(" Sample symbols: {top_syms}.")
        };
        format!(
            "{} symbols, {} TODO/stub markers, {} missing-test modules, {} oversized files.{sample_note}",
            idx.declarations.len(),
            idx.markers.len(),
            idx.missing_tests.len(),
            idx.oversized_files.len(),
        )
    } else {
        "symbol index not requested".to_owned()
    };

    match locale {
        ReplyLocale::HindiDevanagari => format!(
            "प्रोजेक्ट आर्किटेक्चर सारांश ({}, {} फ़ाइलें):\n- उद्देश्य और डोमेन: {} ({})\n- पैकेज/क्रेट्स: {pkgs}\n- मुख्य सबसिस्टम: {subs}\n- एंट्रीपॉइंट: {entries}\n- क्रॉस-मॉड्यूल लिंक: {edges_text}\n- सिंबल और कोड स्वास्थ्य: {sym_line}\n- डेटा प्रवाह: {}",
            graph.workspace_name,
            graph.total_files_scanned,
            graph.purpose.primary_domain,
            graph.purpose.summary_line,
            graph.purpose.data_flow,
        ),
        ReplyLocale::Hinglish => format!(
            "Repo architecture breakdown ({}, {} files):\n- Domain & purpose: {} — {}\n- Packages/crates: {pkgs}\n- Subsystems: {subs}\n- Entrypoints: {entries}\n- Cross-module edges: {edges_text}\n- Symbol & health index: {sym_line}\n- Data flow: {}",
            graph.workspace_name,
            graph.total_files_scanned,
            graph.purpose.primary_domain,
            graph.purpose.summary_line,
            graph.purpose.data_flow,
        ),
        ReplyLocale::English => format!(
            "Architecture & Repo Graph ({}, {} file{}):\n- Domain & purpose: {} — {}\n- Packages/crates: {pkgs}\n- Subsystems: {subs}\n- Entrypoints: {entries}\n- Cross-module dependencies: {edges_text}\n- Symbol & health index: {sym_line}\n- Data flow: {}",
            graph.workspace_name,
            graph.total_files_scanned,
            if graph.total_files_scanned == 1 { "" } else { "s" },
            graph.purpose.primary_domain,
            graph.purpose.summary_line,
            graph.purpose.data_flow,
        ),
    }
}

const MAX_EXCERPT_FILES: usize = 8;
const MAX_EXCERPT_FILE_BYTES: usize = 24 * 1024;
const MAX_EXCERPT_TOTAL_BYTES: usize = 192 * 1024;
const MAX_EXCERPT_LINES_PER_FILE: usize = 18;
const MAX_EXCERPT_ITEMS: usize = 8;

/// Bounded per-file code facts and preview lines extracted safely from real file content.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeFileExcerpt {
    pub path: String,
    pub language: String,
    pub line_count: usize,
    pub imports: Vec<String>,
    pub declarations: Vec<String>,
    pub xml_ids: Vec<String>,
    pub behaviors: Vec<String>,
    pub excerpt_lines: Vec<String>,
    pub is_active: bool,
}

/// Bounded report of code contents inspected across workspace or in-memory files.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeInspectionReport {
    pub files_inspected: usize,
    pub total_files_available: usize,
    pub total_bytes_read: usize,
    pub truncated: bool,
    pub excerpts: Vec<CodeFileExcerpt>,
}

fn is_binary_or_lockfile(rel_lower: &str) -> bool {
    let base = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    if matches!(
        base,
        "package-lock.json"
            | "cargo.lock"
            | "yarn.lock"
            | "pnpm-lock.yaml"
            | "bun.lock"
            | "bun.lockb"
            | "composer.lock"
            | "poetry.lock"
            | "gemfile.lock"
    ) {
        return true;
    }
    [
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".bmp", ".svgz", ".mp4", ".mov",
        ".mkv", ".avi", ".mp3", ".wav", ".ogg", ".flac", ".zip", ".tar", ".gz", ".7z", ".rar",
        ".pdf", ".exe", ".dll", ".so", ".dylib", ".bin", ".dat", ".o", ".a", ".class", ".jar",
        ".apk", ".aab", ".dex", ".wasm", ".ttf", ".otf", ".woff", ".woff2", ".db", ".sqlite",
        ".gguf", ".safetensors", ".pt", ".onnx", ".bak",
    ]
    .iter()
    .any(|ext| rel_lower.ends_with(ext))
}

fn is_inspectable_code_file(rel_lower: &str) -> bool {
    if is_binary_or_lockfile(rel_lower) {
        return false;
    }
    let base = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    is_source_for_edges(rel_lower)
        || matches!(
            base,
            "cargo.toml"
                | "package.json"
                | "tsconfig.json"
                | "androidmanifest.xml"
                | "cmakelists.txt"
                | "pyproject.toml"
                | "go.mod"
                | "readme.md"
                | "readme.txt"
        )
        || rel_lower.ends_with(".toml")
        || rel_lower.ends_with(".json")
        || rel_lower.ends_with(".md")
}

fn push_unique_str(list: &mut Vec<String>, item: String, max_len: usize) {
    let trimmed = item.trim();
    if trimmed.is_empty() || list.len() >= max_len {
        return;
    }
    if !list.iter().any(|existing| existing.eq_ignore_ascii_case(trimmed)) {
        list.push(truncate_chars(trimmed, 96));
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn bounded_utf8(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

fn extract_ident_token(text: &str, keyword: &str) -> Option<String> {
    let idx = text.find(keyword)?;
    let rest = text[idx + keyword.len()..].trim_start();
    let ident: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.len() >= 2 {
        Some(ident)
    } else {
        None
    }
}

fn extract_xml_facts(line: &str, rel_lower: &str, xml_ids: &mut Vec<String>) {
    if rel_lower.ends_with(".xml") {
        let trimmed = line.trim();
        if trimmed.starts_with('<')
            && !trimmed.starts_with("</")
            && !trimmed.starts_with("<?")
            && !trimmed.starts_with("<!--")
        {
            let tag: String = trimmed[1..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.' || *c == ':')
                .collect();
            if !tag.is_empty() && tag.len() <= 48 {
                let short_tag = tag.rsplit('.').next().unwrap_or(&tag);
                if matches!(
                    short_tag,
                    "manifest"
                        | "application"
                        | "activity"
                        | "service"
                        | "receiver"
                        | "provider"
                        | "uses-permission"
                        | "ConstraintLayout"
                        | "LinearLayout"
                        | "FrameLayout"
                        | "RelativeLayout"
                        | "ScrollView"
                        | "RecyclerView"
                        | "SurfaceView"
                        | "TextureView"
                        | "PlayerView"
                        | "Button"
                        | "ImageButton"
                        | "TextView"
                        | "EditText"
                        | "SeekBar"
                        | "ProgressBar"
                        | "Toolbar"
                        | "FragmentContainerView"
                        | "ComposeView"
                ) {
                    push_unique_str(xml_ids, format!("<{short_tag}>"), MAX_EXCERPT_ITEMS);
                }
            }
        }
        if let Some(pos) = line.find("android:name=\"") {
            let after = &line[pos + "android:name=\"".len()..];
            if let Some(end) = after.find('"') {
                let val = &after[..end];
                if !val.is_empty() && val.len() <= 64 {
                    push_unique_str(xml_ids, val.to_owned(), MAX_EXCERPT_ITEMS);
                }
            }
        }
        for marker in ["@+id/", "@id/"] {
            if let Some(pos) = line.find(marker) {
                let after = &line[pos + marker.len()..];
                let name: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    push_unique_str(xml_ids, format!("@id/{name}"), MAX_EXCERPT_ITEMS);
                }
            }
        }
        if let Some(pos) = line.find("tools:context=\"") {
            let after = &line[pos + "tools:context=\"".len()..];
            if let Some(end) = after.find('"') {
                push_unique_str(xml_ids, format!("ctx:{}", &after[..end]), MAX_EXCERPT_ITEMS);
            }
        }
    }
    for prefix in ["R.id.", "R.layout."] {
        let mut cursor = line;
        while let Some(pos) = cursor.find(prefix) {
            let after = &cursor[pos + prefix.len()..];
            let name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                push_unique_str(xml_ids, format!("{prefix}{name}"), MAX_EXCERPT_ITEMS);
            }
            cursor = after;
        }
    }
}

fn summarize_code_excerpt(rel_path: &str, raw_content: &str, is_active: bool) -> CodeFileExcerpt {
    let rel = rel_path.replace('\\', "/");
    let rel_lower = rel.to_ascii_lowercase();
    let spec = detect_language_spec(&rel);
    let bounded = bounded_utf8(raw_content, MAX_EXCERPT_FILE_BYTES);
    let line_count = raw_content.lines().count();
    let mut imports = Vec::new();
    let mut declarations = Vec::new();
    let mut xml_ids = Vec::new();
    let mut behaviors = Vec::new();
    let mut excerpt_lines = Vec::new();

    let lower_all = bounded.to_ascii_lowercase();
    if lower_all.contains("setcontentview(") {
        push_unique_str(&mut behaviors, "binds Activity UI layout".to_owned(), 4);
    }
    if lower_all.contains("findviewbyid") || lower_all.contains("viewbinding") || lower_all.contains("binding.") {
        push_unique_str(&mut behaviors, "wires view references".to_owned(), 4);
    }
    if lower_all.contains("setonclicklistener") || lower_all.contains("onclick") {
        push_unique_str(&mut behaviors, "handles click actions".to_owned(), 4);
    }
    if lower_all.contains("mediaextractor") || lower_all.contains("mediacodec") {
        push_unique_str(&mut behaviors, "demuxes/decodes media frames".to_owned(), 4);
    }
    if lower_all.contains("mediamuxer") || lower_all.contains("ffmpeg") {
        push_unique_str(&mut behaviors, "muxes/exports media".to_owned(), 4);
    }
    if lower_all.contains("external fun") || lower_all.contains("system.loadlibrary") || lower_all.contains("jni") {
        push_unique_str(&mut behaviors, "bridges to native layer via JNI".to_owned(), 4);
    }
    if lower_all.contains("tauri::command") || lower_all.contains("invoke(") || lower_all.contains("invokedesktop") {
        push_unique_str(&mut behaviors, "communicates over host IPC".to_owned(), 4);
    }
    if lower_all.contains("suspend fun") || lower_all.contains("async fn") || lower_all.contains("async function") {
        push_unique_str(&mut behaviors, "runs async work".to_owned(), 4);
    }
    if lower_all.contains("intent(") || lower_all.contains("startactivity") {
        push_unique_str(&mut behaviors, "launches Android Intents/screens".to_owned(), 4);
    }

    for raw_line in bounded.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let lower_line = line.to_ascii_lowercase();

        extract_xml_facts(line, &rel_lower, &mut xml_ids);

        if let Some(rest) = line.strip_prefix("use ") {
            let target = rest.trim_end_matches([';', ' ']);
            if target.contains("::") {
                push_unique_str(&mut imports, target.to_owned(), MAX_EXCERPT_ITEMS);
            }
        } else if let Some(rest) = line.strip_prefix("mod ") {
            let target = rest.trim_end_matches([';', '{', ' ']);
            if !target.is_empty() && !target.contains(' ') {
                push_unique_str(&mut imports, format!("mod {target}"), MAX_EXCERPT_ITEMS);
            }
        } else if line.starts_with("import ") {
            let cleaned = line
                .trim_start_matches("import ")
                .split("from ")
                .last()
                .unwrap_or("")
                .trim_matches(['"', '\'', ';', ' ']);
            if cleaned.len() >= 2 && cleaned.len() <= 80 {
                push_unique_str(&mut imports, cleaned.to_owned(), MAX_EXCERPT_ITEMS);
            }
        } else if lower_line.starts_with("#include ") {
            push_unique_str(
                &mut imports,
                line["#include ".len()..].trim().to_owned(),
                MAX_EXCERPT_ITEMS,
            );
        }

        // Declarations across Rust / Kotlin / Java / TS / JS / Python / Go / C/C++
        for (kw, kind) in [
            ("class ", "class"),
            ("interface ", "interface"),
            ("object ", "object"),
            ("struct ", "struct"),
            ("enum ", "enum"),
            ("trait ", "trait"),
            ("fun ", "fun"),
            ("fn ", "fn"),
            ("function ", "function"),
            ("func ", "func"),
            ("def ", "def"),
        ] {
            if let Some(ident) = extract_ident_token(line, kw) {
                let is_decl_pos = line.starts_with(kw)
                    || line.contains(&format!(" {kw}"))
                    || line.starts_with("pub ")
                    || line.starts_with("export ")
                    || line.starts_with("private ")
                    || line.starts_with("internal ")
                    || line.starts_with("override ")
                    || line.starts_with("suspend ")
                    || line.starts_with("async ");
                if is_decl_pos && !matches!(ident.as_str(), "new" | "if" | "for" | "while" | "match")
                {
                    push_unique_str(&mut declarations, format!("{kind} {ident}"), MAX_EXCERPT_ITEMS);
                }
            }
        }

        if excerpt_lines.len() < MAX_EXCERPT_LINES_PER_FILE
            && !line.starts_with("//")
            && !line.starts_with("/*")
            && !line.starts_with('*')
            && line.len() >= 3
        {
            excerpt_lines.push(truncate_chars(line, 110));
        }
    }

    if rel_lower.ends_with(".json") {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(bounded) {
            if let Some(obj) = val.as_object() {
                for key in obj.keys().take(MAX_EXCERPT_ITEMS) {
                    push_unique_str(&mut declarations, format!("key:{key}"), MAX_EXCERPT_ITEMS);
                }
            }
        }
    }

    CodeFileExcerpt {
        path: rel,
        language: spec.language.to_owned(),
        line_count,
        imports,
        declarations,
        xml_ids,
        behaviors,
        excerpt_lines,
        is_active,
    }
}

fn file_inspection_priority(rel_lower: &str, active_lower: Option<&str>, query_tokens: &[String]) -> u8 {
    if active_lower.is_some_and(|a| a == rel_lower || rel_lower.ends_with(a)) {
        return 0;
    }
    let base = rel_lower.rsplit('/').next().unwrap_or(rel_lower);
    if !query_tokens.is_empty()
        && query_tokens
            .iter()
            .any(|tok| tok.len() >= 3 && (rel_lower.contains(tok) || base.contains(tok)))
    {
        return 1;
    }
    if base == "androidmanifest.xml"
        || base.starts_with("mainactivity.")
        || matches!(base, "main.rs" | "lib.rs" | "main.kt" | "app.tsx" | "main.tsx" | "index.ts")
    {
        return 2;
    }
    if rel_lower.contains("res/layout/") && rel_lower.ends_with(".xml") {
        return 3;
    }
    if matches!(
        base,
        "cargo.toml" | "package.json" | "build.gradle" | "build.gradle.kts" | "cmakelists.txt"
    ) {
        return 4;
    }
    if is_source_for_edges(rel_lower) && !rel_lower.ends_with(".json") && !rel_lower.ends_with(".md") {
        return 5;
    }
    if is_readme_base(base) {
        return 6;
    }
    7
}

fn tokenize_prompt_for_files(prompt: &str) -> Vec<String> {
    prompt
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.' && c != '-')
        .filter(|tok| tok.len() >= 3)
        .filter(|tok| {
            !matches!(
                *tok,
                "the" | "and" | "for" | "with" | "this" | "that" | "what" | "how" | "does"
                    | "inside" | "file" | "files" | "code" | "project" | "workspace" | "explain"
                    | "show" | "read" | "tell" | "about" | "work" | "works" | "from"
            )
        })
        .take(12)
        .map(str::to_owned)
        .collect()
}

/// Reads bounded code excerpts from an in-memory map, prioritizing the active editor file
/// and files mentioned in `prompt`.
pub fn inspect_code_contents_from_memory(
    files: &BTreeMap<String, String>,
    active_file: Option<&str>,
    prompt: &str,
    max_files: usize,
) -> CodeInspectionReport {
    let cap_files = max_files.clamp(1, MAX_EXCERPT_FILES);
    let active_lower = active_file
        .map(|s| s.trim().replace('\\', "/").to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let query_tokens = tokenize_prompt_for_files(prompt);

    let mut ranked: Vec<(u8, String, &String)> = Vec::new();
    for (raw_path, content) in files {
        let rel = raw_path.replace('\\', "/");
        let rel_lower = rel.to_ascii_lowercase();
        if !is_inspectable_code_file(&rel_lower) || content.trim().is_empty() || content.contains('\0') {
            continue;
        }
        let priority = file_inspection_priority(&rel_lower, active_lower.as_deref(), &query_tokens);
        ranked.push((priority, rel, content));
    }
    let total_files_available = ranked.len();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut excerpts = Vec::new();
    let mut total_bytes_read = 0usize;
    let mut truncated = total_files_available > cap_files;

    for (priority, rel, content) in ranked.into_iter().take(cap_files) {
        if total_bytes_read >= MAX_EXCERPT_TOTAL_BYTES {
            truncated = true;
            break;
        }
        let remaining = MAX_EXCERPT_TOTAL_BYTES - total_bytes_read;
        let bounded_len = content.len().min(MAX_EXCERPT_FILE_BYTES).min(remaining);
        let bounded = bounded_utf8(content, bounded_len);
        total_bytes_read += bounded.len();
        excerpts.push(summarize_code_excerpt(&rel, bounded, priority == 0));
    }

    CodeInspectionReport {
        files_inspected: excerpts.len(),
        total_files_available,
        total_bytes_read,
        truncated,
        excerpts,
    }
}

/// Bounded, symlink-free walk of one managed workspace.
fn walk_workspace_files(
    guard: &PathGuard,
    root: &Path,
    ws_dir: &Path,
    dir: &Path,
    depth: usize,
    out: &mut Vec<String>,
    truncated: &mut bool,
) {
    const MAX_DEPTH: usize = 8;
    const MAX_FILES: usize = 512;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if out.len() >= MAX_FILES {
            *truncated = true;
            return;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(ws_dir) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if kind.is_symlink() || is_sensitive_or_restricted_rel(guard, root, &path, &rel) {
            continue;
        }
        if kind.is_dir() {
            if depth >= MAX_DEPTH {
                *truncated = true;
            } else if !is_hidden_or_build_dir(&entry.file_name().to_string_lossy()) {
                walk_workspace_files(guard, root, ws_dir, &path, depth + 1, out, truncated);
            }
        } else if kind.is_file() {
            out.push(rel);
        }
    }
}

/// Bounded `PathGuard`-safe workspace code inspection helper.
/// Reads real source/XML/manifest files (including the active open editor file) while skipping
/// binaries, lockfiles, symlinks, and restricted paths.
pub fn inspect_code_contents(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
    active_file: Option<&str>,
    prompt: &str,
    max_files: usize,
) -> Result<CodeInspectionReport, String> {
    let ws = workspace.trim();
    let ws_prefix = format!("local_paths/workspaces/{ws}");
    let Ok(ws_dir) = managed_workspace(guard, root, ws) else {
        return Ok(CodeInspectionReport::default());
    };

    let mut rel_paths = Vec::new();
    let mut truncated = false;
    walk_workspace_files(
        guard,
        root,
        &ws_dir,
        &ws_dir,
        0,
        &mut rel_paths,
        &mut truncated,
    );
    rel_paths.sort();

    let active_clean = active_file.map(|raw| {
        let unix = raw.trim().replace('\\', "/");
        let strip_prefix = format!("{ws_prefix}/");
        unix.strip_prefix(&strip_prefix).unwrap_or(&unix).to_owned()
    });
    let active_lower = active_clean
        .as_deref()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let query_tokens = tokenize_prompt_for_files(prompt);

    let mut ranked: Vec<(u8, String)> = rel_paths
        .into_iter()
        .filter(|rel| is_inspectable_code_file(&rel.to_ascii_lowercase()))
        .map(|rel| {
            let p = file_inspection_priority(&rel.to_ascii_lowercase(), active_lower.as_deref(), &query_tokens);
            (p, rel)
        })
        .collect();
    if let Some(ref act) = active_clean {
        if !act.is_empty()
            && is_project_relative(act)
            && !is_sensitive_or_restricted_rel(guard, root, &ws_dir.join(act), act)
            && is_inspectable_code_file(&act.to_ascii_lowercase())
            && !ranked.iter().any(|(_, r)| r.eq_ignore_ascii_case(act))
        {
            ranked.push((0, act.clone()));
        }
    }
    let total_files_available = ranked.len();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let cap_files = max_files.clamp(1, MAX_EXCERPT_FILES);
    if total_files_available > cap_files {
        truncated = true;
    }

    let mut excerpts = Vec::new();
    let mut total_bytes_read = 0usize;
    for (priority, rel) in ranked.into_iter() {
        if excerpts.len() >= cap_files || total_bytes_read >= MAX_EXCERPT_TOTAL_BYTES {
            truncated = true;
            break;
        }
        let target = ws_dir.join(&rel);
        let Ok(canonical) = guard.validate(&target) else {
            continue;
        };
        let remaining = MAX_EXCERPT_TOTAL_BYTES - total_bytes_read;
        let max_len = MAX_EXCERPT_FILE_BYTES.min(remaining);
        let Ok(raw) = read_text(&canonical, max_len) else {
            continue;
        };
        if raw.trim().is_empty() || raw.contains('\0') {
            continue;
        }
        total_bytes_read += raw.len();
        excerpts.push(summarize_code_excerpt(&rel, &raw, priority == 0));
    }

    Ok(CodeInspectionReport {
        files_inspected: excerpts.len(),
        total_files_available,
        total_bytes_read,
        truncated,
        excerpts,
    })
}

/// Alias for bounded excerpt reads across workspace files (honoring `PathGuard`).
pub fn read_file_excerpts(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
    active_file: Option<&str>,
    prompt: &str,
    max_files: usize,
) -> Result<Vec<CodeFileExcerpt>, String> {
    Ok(inspect_code_contents(guard, root, workspace, active_file, prompt, max_files)?.excerpts)
}

/// Formats inspected real code facts (classes, functions, imports, XML IDs, behavior notes)
/// without falling back to bare extension counts.
pub fn format_code_contents_summary(report: &CodeInspectionReport, locale: ReplyLocale) -> String {
    if report.excerpts.is_empty() {
        return String::new();
    }
    let mut lines = Vec::new();
    lines.push(match locale {
        ReplyLocale::HindiDevanagari => format!(
            "वास्तविक कोड निरीक्षण ({} फ़ाइलें पढ़ी गईं):",
            report.files_inspected
        ),
        ReplyLocale::Hinglish => format!(
            "Actual code highlights ({} file{} inspected):",
            report.files_inspected,
            if report.files_inspected == 1 { "" } else { "s" }
        ),
        ReplyLocale::English => format!(
            "Code highlights ({} file{} inspected):",
            report.files_inspected,
            if report.files_inspected == 1 { "" } else { "s" }
        ),
    });

    for ex in report.excerpts.iter().take(MAX_EXCERPT_FILES) {
        let active_tag = if ex.is_active { " [active]" } else { "" };
        lines.push(format!(
            "- {} [{}, {} lines]{active_tag}",
            ex.path, ex.language, ex.line_count
        ));
        if !ex.declarations.is_empty() {
            lines.push(format!(
                "  Symbols: {}",
                ex.declarations.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if !ex.xml_ids.is_empty() {
            lines.push(format!(
                "  XML/IDs: {}",
                ex.xml_ids.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if !ex.imports.is_empty() {
            lines.push(format!(
                "  Imports: {}",
                ex.imports.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if !ex.behaviors.is_empty() {
            lines.push(format!("  Logic: {}", ex.behaviors.join("; ")));
        }
        if ex.declarations.is_empty() && ex.xml_ids.is_empty() && ex.behaviors.is_empty() {
            if let Some(first) = ex.excerpt_lines.first() {
                lines.push(format!("  Starts with: `{first}`"));
            }
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_bounded_repo_graph_with_crates_subsystems_edges_and_skips_restricted() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("local_paths/workspaces/novacut");
        fs::create_dir_all(ws.join("crates/codecs/src")).unwrap();
        fs::create_dir_all(ws.join("crates/timeline/src")).unwrap();
        fs::create_dir_all(ws.join("crates/render/src")).unwrap();
        fs::create_dir_all(ws.join("android/jni")).unwrap();
        fs::create_dir_all(ws.join("secrets")).unwrap();

        fs::write(
            ws.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/codecs\", \"crates/timeline\", \"crates/render\"]\n",
        )
        .unwrap();
        fs::write(
            ws.join("crates/codecs/Cargo.toml"),
            "[package]\nname = \"novacut-codecs\"\n[dependencies]\nffmpeg-next = \"7\"\n",
        )
        .unwrap();
        fs::write(
            ws.join("crates/timeline/Cargo.toml"),
            "[package]\nname = \"novacut-timeline\"\n[dependencies]\nnovacut-codecs = { path = \"../codecs\" }\n",
        )
        .unwrap();
        fs::write(
            ws.join("crates/render/Cargo.toml"),
            "[package]\nname = \"novacut-render\"\n[dependencies]\nwgpu = \"0.20\"\n",
        )
        .unwrap();
        fs::write(
            ws.join("crates/codecs/src/lib.rs"),
            "pub fn demux_mp4() {}\n",
        )
        .unwrap();
        fs::write(
            ws.join("crates/timeline/src/lib.rs"),
            "use novacut_codecs::demux_mp4;\npub fn compose() { demux_mp4(); }\n",
        )
        .unwrap();
        fs::write(
            ws.join("crates/render/src/lib.rs"),
            "pub fn draw_frame() {}\n",
        )
        .unwrap();
        fs::write(
            ws.join("android/jni/build.gradle.kts"),
            "dependencies { implementation(\"androidx.media3:media3-common:1.2.0\") }\n",
        )
        .unwrap();
        fs::write(
            ws.join("README.md"),
            "# NovaCut\nMulti-track video editor with hardware codecs and wgpu rendering.\n",
        )
        .unwrap();
        fs::write(ws.join("secrets/api.key"), "TOP_SECRET").unwrap();

        let mut guard = PathGuard::new(root.clone(), None);
        guard
            .add_restricted("local_paths/workspaces/novacut/secrets")
            .unwrap();

        let graph = build_repo_graph(&guard, &root, "novacut").unwrap();
        assert_eq!(graph.purpose.primary_domain, "video-editor");
        assert!(graph.packages.iter().any(|p| p.name == "novacut-codecs"));
        assert!(graph.packages.iter().any(|p| p.name == "novacut-timeline"));
        assert!(graph
            .edges
            .iter()
            .any(|e| e.from == "novacut-timeline" && e.to == "novacut-codecs"));
        assert!(graph
            .subsystems
            .iter()
            .any(|s| s.role.contains("codecs") || s.name.contains("codecs")));
        assert!(!graph.scanned_files.iter().any(|f| f.contains("secrets")));
        assert!(graph.readme_excerpt.is_some());
    }
}
