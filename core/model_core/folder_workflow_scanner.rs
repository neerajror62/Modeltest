//! Phase 28–30 — Bounded, PathGuard-safe project folder, purpose & workflow scanner.
//! Summarizes project domain purpose, subsystems, data flow, manifests, workflow commands,
//! language counts, and entrypoints without exposing restricted paths, secrets, or telemetry.

use crate::edit_plan::{is_project_relative, managed_workspace, read_text};
use crate::language_detector::{detect_language_spec, FileRole};
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const MAX_SCAN_DEPTH: usize = 8;
const MAX_SCAN_FILES: usize = 256;
const MAX_MANIFESTS: usize = 16;
const MAX_ENTRYPOINTS: usize = 12;
const MAX_SNIPPET_BYTES: usize = 16 * 1024;
const MAX_SNIPPET_FILES: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPurposeSummary {
    pub primary_domain: String,
    pub domain_tags: Vec<String>,
    pub subsystems: Vec<String>,
    pub data_flow: String,
    pub summary_line: String,
    pub readme_excerpt: Option<String>,
    pub manifest_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderWorkflowSummary {
    pub manifests: Vec<String>,
    /// Backend-only build/test workflow hints derived strictly from manifests.
    pub workflow_commands: Vec<String>,
    pub language_counts: BTreeMap<String, usize>,
    pub entrypoints: Vec<String>,
    pub key_directories: Vec<String>,
    pub purpose: ProjectPurposeSummary,
    pub total_files_scanned: usize,
    pub truncated: bool,
}

impl FolderWorkflowSummary {
    pub fn primary_language(&self) -> Option<&str> {
        self.language_counts
            .iter()
            .filter(|(lang, _)| {
                !matches!(
                    lang.as_str(),
                    "json" | "toml" | "yaml" | "xml" | "txt" | "markdown" | "config"
                )
            })
            .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
            .map(|(lang, _)| lang.as_str())
    }

    pub fn compact_brief(&self) -> String {
        let langs: Vec<String> = self
            .language_counts
            .iter()
            .take(5)
            .map(|(k, v)| format!("{k}:{v}"))
            .collect();
        let manifests = if self.manifests.is_empty() {
            "none".to_owned()
        } else {
            self.manifests.join(", ")
        };
        let entrypoints = if self.entrypoints.is_empty() {
            "none".to_owned()
        } else {
            self.entrypoints.join(", ")
        };
        format!(
            "Purpose: {} | Files: {} | Languages: {} | Manifests: {} | Entrypoints: {}",
            self.purpose.summary_line,
            self.total_files_scanned,
            if langs.is_empty() {
                "none".into()
            } else {
                langs.join(", ")
            },
            manifests,
            entrypoints
        )
    }
}

fn infer_workflow_commands(manifests: &[String]) -> Vec<String> {
    let mut cmds = Vec::new();
    let push_unique = |out: &mut Vec<String>, cmd: &str| {
        if !out.iter().any(|existing| existing == cmd) {
            out.push(cmd.to_owned());
        }
    };

    for manifest in manifests {
        let base = manifest
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match base.as_str() {
            "cargo.toml" => {
                push_unique(&mut cmds, "cargo check --offline --locked -j 1");
                push_unique(&mut cmds, "cargo test --offline");
            }
            "package.json" => {
                push_unique(&mut cmds, "npm run build");
            }
            "tsconfig.json" => {
                push_unique(&mut cmds, "tsc --noEmit");
            }
            "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => {
                push_unique(&mut cmds, "gradle test --offline");
            }
            "cmakelists.txt" => {
                push_unique(&mut cmds, "cmake -B build && cmake --build build");
            }
            "pyproject.toml" | "requirements.txt" => {
                push_unique(&mut cmds, "python -m py_compile");
            }
            "go.mod" => {
                push_unique(&mut cmds, "go test ./...");
            }
            _ => {}
        }
    }
    cmds
}

fn is_hidden_or_private_dir(name: &str) -> bool {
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
    if !check.allowed {
        return true;
    }
    redact_text(rel, guard.restricted_paths(), root).redacted != rel
}

fn collect_key_dirs(paths: &[String]) -> Vec<String> {
    let mut dirs = Vec::new();
    let priority = [
        "codecs",
        "timeline",
        "render",
        "audio",
        "subtitle",
        "export",
        "media",
        "jni",
        "src-tauri",
        "crates",
        "app_ui_windows",
        "core",
        "engine",
        "runtime",
        "compiler",
        "src",
        "app",
        "packages",
        "tests",
    ];
    for p in priority {
        if paths.iter().any(|f| {
            let norm = f.replace('\\', "/").to_ascii_lowercase();
            norm.starts_with(&format!("{p}/")) || norm.contains(&format!("/{p}/"))
        }) && !dirs.iter().any(|d: &String| d.eq_ignore_ascii_case(p))
        {
            dirs.push(p.to_owned());
        }
    }
    for f in paths {
        let norm = f.replace('\\', "/");
        if let Some((top, _)) = norm.split_once('/') {
            if !top.is_empty() && !dirs.iter().any(|d| d == top) && dirs.len() < 10 {
                dirs.push(top.to_owned());
            }
        }
    }
    dirs
}

fn is_manifest_name(base_lower: &str) -> bool {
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
            | "gradle.properties"
            | "pyproject.toml"
            | "requirements.txt"
            | "go.mod"
    )
}

fn is_readme_name(base_lower: &str) -> bool {
    matches!(
        base_lower,
        "readme.md" | "readme.txt" | "readme" | "readme.rst" | "readme.adoc"
    )
}

fn extract_readme_excerpt(snippets: &[(String, String)]) -> Option<String> {
    for (path, text) in snippets {
        let base = path
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !is_readme_name(&base) {
            continue;
        }
        let mut lines = Vec::new();
        for raw in text.lines() {
            let trimmed = raw.trim().trim_start_matches('#').trim();
            if trimmed.is_empty()
                || trimmed.starts_with("![")
                || trimmed.starts_with("[![")
                || trimmed.starts_with("```")
                || trimmed.starts_with("===")
                || trimmed.starts_with("---")
            {
                continue;
            }
            lines.push(trimmed.to_owned());
            if lines.join(" ").len() >= 180 || lines.len() >= 2 {
                break;
            }
        }
        let joined = lines.join(" — ");
        let clean: String = joined.chars().take(220).collect();
        if !clean.is_empty() {
            return Some(clean);
        }
    }
    None
}

fn extract_manifest_names_and_descriptions(
    snippets: &[(String, String)],
) -> (Vec<String>, Vec<String>) {
    let mut names = Vec::new();
    let mut descs = Vec::new();

    for (path, text) in snippets {
        let base = path
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if base == "package.json" {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
                if let Some(n) = val.get("name").and_then(|v| v.as_str()) {
                    let t = n.trim();
                    if !t.is_empty() && !names.iter().any(|x| x == t) {
                        names.push(t.to_owned());
                    }
                }
                if let Some(d) = val.get("description").and_then(|v| v.as_str()) {
                    let t = d.trim();
                    if !t.is_empty() && descs.len() < 3 {
                        descs.push(t.chars().take(180).collect());
                    }
                }
            }
        } else if base == "cargo.toml" {
            for line in text.lines() {
                let trim = line.trim();
                if let Some(rest) = trim.strip_prefix("name") {
                    if let Some((_, val)) = rest.split_once('=') {
                        let clean = val.trim().trim_matches('"').trim_matches('\'').trim();
                        if !clean.is_empty() && !names.iter().any(|x| x == clean) {
                            names.push(clean.to_owned());
                        }
                    }
                } else if let Some(rest) = trim.strip_prefix("description") {
                    if let Some((_, val)) = rest.split_once('=') {
                        let clean = val.trim().trim_matches('"').trim_matches('\'').trim();
                        if !clean.is_empty() && descs.len() < 3 {
                            descs.push(clean.chars().take(180).collect());
                        }
                    }
                }
            }
        } else if base == "cmakelists.txt" {
            let lower = text.to_ascii_lowercase();
            if let Some(idx) = lower.find("project(") {
                let slice = &text[idx + 8..];
                if let Some(end) = slice.find([')', ' ', '\n', '\r']) {
                    let clean = slice[..end].trim();
                    if !clean.is_empty() && !names.iter().any(|x| x == clean) {
                        names.push(clean.to_owned());
                    }
                }
            }
        }
    }

    (names, descs)
}

fn corpus_tokens(paths: &[String], snippets: &[(String, String)]) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let push_text = |text: &str, out: &mut BTreeSet<String>| {
        for word in text
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
        {
            if word.len() >= 2 {
                out.insert(word.to_owned());
            }
        }
    };
    for p in paths {
        push_text(p, &mut tokens);
    }
    for (p, text) in snippets {
        push_text(p, &mut tokens);
        push_text(text, &mut tokens);
    }
    tokens
}

fn has_any_signal(tokens: &BTreeSet<String>, corpus_lower: &str, needles: &[&str]) -> usize {
    needles
        .iter()
        .filter(|needle| {
            if needle.contains('_') || needle.contains('-') || needle.contains('.') || needle.contains('/') {
                corpus_lower.contains(**needle)
            } else {
                tokens.contains(**needle)
            }
        })
        .count()
}

/// Infers project domain tags, subsystems, and data flow from visible paths and readable manifest/README snippets.
pub fn infer_project_purpose(
    paths: &[String],
    snippets: &[(String, String)],
    entrypoints: &[String],
) -> ProjectPurposeSummary {
    if paths.is_empty() && snippets.is_empty() {
        return ProjectPurposeSummary {
            primary_domain: "empty-workspace".to_owned(),
            domain_tags: Vec::new(),
            subsystems: Vec::new(),
            data_flow: "No files are loaded yet.".to_owned(),
            summary_line: "No project files are loaded yet.".to_owned(),
            readme_excerpt: None,
            manifest_names: Vec::new(),
        };
    }

    let mut corpus_lower = String::new();
    for p in paths {
        corpus_lower.push_str(&p.to_ascii_lowercase());
        corpus_lower.push('\n');
    }
    for (p, text) in snippets {
        corpus_lower.push_str(&p.to_ascii_lowercase());
        corpus_lower.push('\n');
        corpus_lower.push_str(&text.to_ascii_lowercase());
        corpus_lower.push('\n');
    }
    let tokens = corpus_tokens(paths, snippets);
    let (manifest_names, manifest_descs) = extract_manifest_names_and_descriptions(snippets);
    let readme_excerpt = extract_readme_excerpt(snippets);

    // Weighted domain signal counts
    let video_core = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "codec",
            "codecs",
            "container",
            "containers",
            "demux",
            "demuxer",
            "mux",
            "muxer",
            "remux",
            "timeline",
            "keyframe",
            "keyframes",
            "mediacodec",
            "ffmpeg",
            "transcode",
            "subtitle",
            "subtitles",
            "video",
            "mp4",
            "mkv",
            "webm",
            "h264",
            "hevc",
            "av1",
            "yuv",
            "color_grade",
            "filtergraph",
            "compositor",
        ],
    );
    let video_support = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "frame",
            "frames",
            "render",
            "renderer",
            "wgpu",
            "jni",
            "audio",
            "export",
            "clip",
            "clips",
            "track",
            "tracks",
            "decode",
            "decoder",
            "encode",
            "encoder",
            "playback",
            "scrub",
            "shader",
        ],
    );
    let video_score = video_core * 3 + if video_core >= 1 { video_support } else { 0 };

    let ai_runtime_score = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "tokenizer",
            "kv_cache",
            "kv_ring",
            "transformer",
            "sampling",
            "quant",
            "weights",
            "vocab",
            "model_core",
            "engine_runner",
            "intent_router",
            "context_assembler",
            "rope_gqa",
            "inference",
            "llm",
        ],
    ) * 2;

    let compiler_score = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "compiler",
            "parser",
            "lexer",
            "ast",
            "project_scanner",
            "diagnostic",
            "diagnostics",
            "bracket_checker",
            "symbol_auditor",
            "grammar_guard",
            "rulebook",
            "typecheck",
            "bytecode",
            "codegen",
        ],
    ) * 2;

    let ui_score = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "src-tauri",
            "tauri",
            "react",
            "vite",
            "tailwind",
            "components",
            "workbench",
            "webview",
            "app_ui_windows",
            "tsx",
            "jsx",
            "html",
            "css",
        ],
    ) * 2;

    let mobile_score = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "build.gradle",
            "build.gradle.kts",
            "android",
            "kotlin",
            "mediacodec",
            "jni",
            "ndk",
            "compose",
            "activity",
            "apk",
        ],
    ) * 2;

    let game_score = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "physics",
            "collision",
            "mesh",
            "ecs",
            "voxel",
            "sprite",
            "camera",
            "threejs",
            "opengl",
            "vulkan",
            "game",
        ],
    ) * 2;

    let cli_score = has_any_signal(
        &tokens,
        &corpus_lower,
        &["clap", "structopt", "cli", "subcommand", "argv"],
    ) * 2;

    let backend_score = has_any_signal(
        &tokens,
        &corpus_lower,
        &[
            "axum",
            "actix",
            "express",
            "server",
            "endpoint",
            "database",
            "postgres",
            "sqlite",
            "graphql",
            "grpc",
        ],
    ) * 2;

    let mut ranked = vec![
        ("video-editor", video_score),
        ("ai-workbench", ai_runtime_score),
        ("compiler-tooling", compiler_score),
        ("ui-app", ui_score),
        ("mobile-android", mobile_score),
        ("game-engine", game_score),
        ("cli-tool", cli_score),
        ("backend-service", backend_score),
    ];
    ranked.sort_by(|a, b| b.1.cmp(&a.1));

    let primary_domain = if video_score >= 4 && (video_core >= 2 || (video_core >= 1 && video_support >= 2)) {
        "video-editor".to_owned()
    } else if ai_runtime_score >= 6 && ui_score >= 4 {
        "ai-workbench".to_owned()
    } else if let Some((best, score)) = ranked.first() {
        if *score >= 4 {
            (*best).to_owned()
        } else {
            let only_config = paths.iter().all(|p| {
                let l = p.to_ascii_lowercase();
                l.ends_with(".json") || l.ends_with(".txt") || l.ends_with(".md") || l.ends_with(".toml")
            });
            if only_config {
                "workspace-config".to_owned()
            } else {
                "general-software".to_owned()
            }
        }
    } else {
        "general-software".to_owned()
    };

    let mut domain_tags = Vec::new();
    for (tag, score) in &ranked {
        if *score >= 4 && domain_tags.len() < 4 {
            domain_tags.push((*tag).to_owned());
        }
    }
    if domain_tags.is_empty() {
        domain_tags.push(primary_domain.clone());
    }

    // Identify architectural subsystems
    let mut subsystems = Vec::new();
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["codec", "codecs", "container", "containers", "demux", "demuxer", "mux", "muxer", "mp4", "mkv", "ffmpeg", "decode", "encode"],
    ) > 0
    {
        subsystems.push("core codecs & containers (demux/mux/decode/encode)".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["timeline", "track", "tracks", "clip", "clips", "audio", "subtitle", "subtitles", "keyframe"],
    ) > 0
    {
        subsystems.push("timeline composition, audio & subtitles".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["render", "renderer", "wgpu", "shader", "compositor", "gpu", "vulkan", "opengl"],
    ) > 0
    {
        subsystems.push("GPU / frame rendering pipeline".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["jni", "mediacodec", "ndk", "android", "build.gradle"],
    ) > 0
    {
        subsystems.push("Android / JNI & MediaCodec hardware bridge".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["export", "transcode", "remux"],
    ) > 0 && primary_domain == "video-editor"
    {
        subsystems.push("media export & transcode pipeline".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["model_core", "tokenizer", "kv_cache", "kv_ring", "transformer", "sampling", "intent_router", "weights"],
    ) > 0
    {
        subsystems.push("local model runtime, tokenizer & intent router".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["path_guard", "backup_gate", "project_scanner", "bracket_checker", "diff_builder", "verify_gate"],
    ) > 0
    {
        subsystems.push("workspace security, diagnostics & diff review".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["src-tauri", "app_ui_windows", "react", "vite", "components", "tsx"],
    ) > 0
    {
        subsystems.push("desktop / React UI bridge (IPC)".to_owned());
    }
    if has_any_signal(
        &tokens,
        &corpus_lower,
        &["tests", "test", "bench", "smoke_runner", "wiring_audit", "scripts", "tools"],
    ) > 0
    {
        subsystems.push("automated tests & verification tools".to_owned());
    }
    if subsystems.is_empty() && !entrypoints.is_empty() {
        subsystems.push(format!("main modules anchored at {}", entrypoints.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
    }

    let name_label = if !manifest_names.is_empty() {
        format!(" ({})", manifest_names.iter().take(2).cloned().collect::<Vec<_>>().join(", "))
    } else {
        String::new()
    };

    let data_flow = match primary_domain.as_str() {
        "video-editor" => {
            if subsystems.iter().any(|s| s.contains("MediaCodec")) {
                "Media inputs are demuxed from containers and decoded via codecs or Android MediaCodec/JNI -> arranged on timeline tracks with audio and subtitles -> frames are composited/rendered (GPU/wgpu) -> muxed and exported."
            } else {
                "Media files are demuxed and decoded by codec modules -> sequenced on timeline tracks with audio and subtitles -> composited/rendered frame-by-frame -> muxed into an exported container."
            }
            .to_owned()
        }
        "ai-workbench" => {
            "User prompts and workspace files pass through PathGuard and intent routing -> local model/rulebook and project scanner run diagnostics or stage diffs -> results are reviewed and applied in the UI via direct IPC.".to_owned()
        }
        "compiler-tooling" => {
            "Source files are tokenized/parsed against language rules -> analyzed for syntax and unresolved symbols -> emitted as structured diagnostics or checked outputs.".to_owned()
        }
        "ui-app" => {
            "Interactive UI panels dispatch typed actions through host bridge modules -> update workspace/app state -> render views and reviews cleanly.".to_owned()
        }
        "mobile-android" => {
            "Android UI/Kotlin layers invoke native or platform media/runtime modules via Gradle/JNI -> process data and render updates back to the app.".to_owned()
        }
        "game-engine" => {
            "Scene and entity systems update physics/state per tick -> submit meshes/shaders to the rendering pipeline -> present frames cleanly.".to_owned()
        }
        "backend-service" => {
            "Requests enter routing handlers -> execute domain validation/storage operations -> return structured service responses.".to_owned()
        }
        "workspace-config" => {
            "Workspace metadata and configuration JSON/text manifests define file graphs, change tracking, and security rules.".to_owned()
        }
        _ => {
            "Entrypoint modules load project configuration -> coordinate core domain modules -> produce outputs verified by build/test checks.".to_owned()
        }
    };

    let base_summary = match primary_domain.as_str() {
        "video-editor" => format!("This project{name_label} is a video editing & media processing engine for decoding, timeline editing, GPU/frame rendering, audio/subtitles, and exporting media."),
        "ai-workbench" => format!("This project{name_label} is a local-first AI coding workbench combining a Rust inference/security/diagnostics core with a Tauri + React multi-pane IDE."),
        "compiler-tooling" => format!("This project{name_label} is a compiler/static-analysis codebase that parses source code, validates syntax/rules, and reports diagnostics."),
        "ui-app" => format!("This project{name_label} is an interactive desktop/web UI application structured around modular frontend components and host bindings."),
        "mobile-android" => format!("This project{name_label} is an Android/JVM application with Gradle build targets and native/platform integrations."),
        "game-engine" => format!("This project{name_label} is a 3D/game simulation engine handling scenes, shaders/rendering, and real-time updates."),
        "cli-tool" => format!("This project{name_label} is a command-line developer tool built around subcommands and automated file/build workflows."),
        "backend-service" => format!("This project{name_label} is a backend service handling routed requests, storage, and domain APIs."),
        "workspace-config" => format!("This workspace{name_label} holds project configuration, workspace graph metadata, and rule definitions."),
        _ => format!("This project{name_label} is a software codebase organized around {}.", if entrypoints.is_empty() { "modular source and manifest files".to_owned() } else { entrypoints.iter().take(2).cloned().collect::<Vec<_>>().join(", ") }),
    };

    let summary_line = if let Some(desc) = manifest_descs.first() {
        format!("{base_summary} Manifest description: {desc}")
    } else if let Some(excerpt) = &readme_excerpt {
        format!("{base_summary} Notes: {excerpt}")
    } else {
        base_summary
    };

    ProjectPurposeSummary {
        primary_domain,
        domain_tags,
        subsystems,
        data_flow,
        summary_line,
        readme_excerpt,
        manifest_names,
    }
}

/// Scans a bounded folder tree respecting `PathGuard` and `restricted_paths`.
pub fn scan_folder_workflow(
    guard: &PathGuard,
    root: &Path,
    folder: &Path,
) -> Result<FolderWorkflowSummary, String> {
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

    let mut summary = FolderWorkflowSummary::default();
    let mut stack = vec![(folder_canon.clone(), 0usize)];
    let mut scanned_paths: Vec<String> = Vec::new();
    let mut snippets: Vec<(String, String)> = Vec::new();

    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH || summary.total_files_scanned >= MAX_SCAN_FILES {
            if summary.total_files_scanned >= MAX_SCAN_FILES {
                summary.truncated = true;
            }
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.flatten().collect();
        children.sort_by_key(|e| e.file_name());

        for entry in children {
            if summary.total_files_scanned >= MAX_SCAN_FILES {
                summary.truncated = true;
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
                if !is_hidden_or_private_dir(&name)
                    && !is_sensitive_or_restricted_rel(guard, root, &canon, &rel)
                {
                    if depth == MAX_SCAN_DEPTH {
                        summary.truncated = true;
                    } else {
                        stack.push((canon, depth + 1));
                    }
                }
                continue;
            }

            if !kind.is_file() || is_sensitive_or_restricted_rel(guard, root, &canon, &rel) {
                continue;
            }

            summary.total_files_scanned += 1;
            scanned_paths.push(rel.clone());

            let base_lower = name.to_ascii_lowercase();
            if snippets.len() < MAX_SNIPPET_FILES
                && (is_manifest_name(&base_lower) || is_readme_name(&base_lower))
            {
                if let Ok(raw) = read_text(&canon, MAX_SNIPPET_BYTES) {
                    let clean = redact_text(&raw, guard.restricted_paths(), root).redacted;
                    snippets.push((rel.clone(), clean));
                }
            }

            let spec = detect_language_spec(&rel);
            *summary
                .language_counts
                .entry(spec.language.to_owned())
                .or_insert(0) += 1;

            if spec.role == FileRole::Manifest && summary.manifests.len() < MAX_MANIFESTS {
                summary.manifests.push(rel.clone());
            } else if spec.role == FileRole::Entrypoint
                && summary.entrypoints.len() < MAX_ENTRYPOINTS
            {
                summary.entrypoints.push(rel);
            }
        }
    }

    summary.manifests.sort();
    summary.entrypoints.sort();
    summary.workflow_commands = infer_workflow_commands(&summary.manifests);
    summary.key_directories = collect_key_dirs(&scanned_paths);
    summary.purpose = infer_project_purpose(&scanned_paths, &snippets, &summary.entrypoints);
    Ok(summary)
}

/// Convenience helper for scanning the active managed workspace.
pub fn scan_workspace_workflow(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
) -> Result<FolderWorkflowSummary, String> {
    let ws_root = managed_workspace(guard, root, workspace)
        .map_err(|_| "Active workspace is unavailable.".to_owned())?;
    scan_folder_workflow(guard, root, &ws_root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_manifests_entrypoints_languages_and_excludes_restricted_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("local_paths/workspaces/demo");
        fs::create_dir_all(ws.join("src")).unwrap();
        fs::create_dir_all(ws.join("secrets")).unwrap();

        fs::write(ws.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(ws.join("src/helper.rs"), "pub fn ok() {}\n").unwrap();
        fs::write(ws.join("package.json"), "{}\n").unwrap();
        fs::write(ws.join(".env"), "SECRET=123\n").unwrap();
        fs::write(ws.join("secrets/key.txt"), "private\n").unwrap();

        let mut guard = PathGuard::new(root.clone(), None);
        guard
            .add_restricted("local_paths/workspaces/demo/secrets")
            .unwrap();

        let summary = scan_workspace_workflow(&guard, &root, "demo").unwrap();
        assert_eq!(summary.total_files_scanned, 4);
        assert!(summary.manifests.contains(&"Cargo.toml".to_owned()));
        assert!(summary.manifests.contains(&"package.json".to_owned()));
        assert!(summary.entrypoints.contains(&"src/main.rs".to_owned()));
        assert_eq!(summary.language_counts.get("rust"), Some(&3));
        assert!(summary
            .workflow_commands
            .iter()
            .any(|c| c.contains("cargo check")));
        assert!(!summary.entrypoints.iter().any(|e| e.contains("secrets")));
    }

    #[test]
    fn infers_video_editor_domain_subsystems_and_data_flow() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let ws = root.join("local_paths/workspaces/video_ws");
        fs::create_dir_all(ws.join("crates/codecs")).unwrap();
        fs::create_dir_all(ws.join("crates/timeline")).unwrap();
        fs::create_dir_all(ws.join("crates/render")).unwrap();
        fs::create_dir_all(ws.join("android/jni")).unwrap();

        fs::write(
            ws.join("Cargo.toml"),
            "[workspace]\nmembers=[\"crates/codecs\",\"crates/timeline\",\"crates/render\"]\n[dependencies]\nwgpu=\"0.20\"\n",
        )
        .unwrap();
        fs::write(
            ws.join("README.md"),
            "# NovaCut Engine\nFast multi-track video editing engine with demux/mux containers, MediaCodec hardware decode, and wgpu frame export.\n",
        )
        .unwrap();
        fs::write(ws.join("crates/codecs/demux_mp4.rs"), "pub fn demux() {}\n").unwrap();
        fs::write(ws.join("crates/codecs/mux_export.rs"), "pub fn mux() {}\n").unwrap();
        fs::write(ws.join("crates/timeline/audio_subtitle_track.rs"), "pub fn sync() {}\n").unwrap();
        fs::write(ws.join("crates/render/frame_compositor.rs"), "pub fn render() {}\n").unwrap();
        fs::write(ws.join("android/jni/mediacodec_bridge.kt"), "class Bridge {}\n").unwrap();

        let guard = PathGuard::new(root.clone(), None);
        let summary = scan_workspace_workflow(&guard, &root, "video_ws").unwrap();

        assert_eq!(summary.purpose.primary_domain, "video-editor");
        assert!(summary.purpose.domain_tags.contains(&"video-editor".to_owned()));
        assert!(summary
            .purpose
            .subsystems
            .iter()
            .any(|s| s.contains("codecs & containers")));
        assert!(summary
            .purpose
            .subsystems
            .iter()
            .any(|s| s.contains("GPU / frame rendering")));
        assert!(summary
            .purpose
            .subsystems
            .iter()
            .any(|s| s.contains("MediaCodec")));
        assert!(summary.purpose.data_flow.to_ascii_lowercase().contains("demux"));
        assert!(summary.purpose.readme_excerpt.is_some());
    }
}

