//! Phase 30 — Evidence-Based Improvement Advisor & Domain-Aware Idea Engine.
//! Combines `RepoGraph` and `SymbolIndex` to answer open-ended improvement and
//! feature-brainstorming questions with two clearly separated sections:
//!   1. Evidence-Based Fixes & Improvements (referencing real files, crates, and lines)
//!   2. Domain-Aware Ideas (tied to detected subsystems and project domain)

use crate::hindi_locale::ReplyLocale;
use crate::repo_graph::RepoGraph;
use crate::symbol_index::SymbolIndex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvisorMode {
    Improve,
    Brainstorm,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImprovementItem {
    pub area: String,
    pub evidence: String,
    pub recommendation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainIdeaItem {
    pub title: String,
    pub target_area: String,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvisorReport {
    pub domain: String,
    pub evidence_fixes: Vec<ImprovementItem>,
    pub domain_ideas: Vec<DomainIdeaItem>,
}

fn find_subsystem_target(graph: &RepoGraph, keywords: &[&str], fallback: &str) -> String {
    for sub in &graph.subsystems {
        let lower_name = sub.name.to_ascii_lowercase();
        let lower_role = sub.role.to_ascii_lowercase();
        if keywords
            .iter()
            .any(|k| lower_name.contains(k) || lower_role.contains(k))
        {
            return sub.name.clone();
        }
    }
    if let Some(pkg) = graph.packages.first() {
        return pkg.name.clone();
    }
    if let Some(sub) = graph.subsystems.first() {
        return sub.name.clone();
    }
    fallback.to_owned()
}

fn is_xml_or_resource_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(lower.as_str());
    lower.ends_with(".xml")
        || base == "androidmanifest.xml"
        || lower.contains("/res/layout/")
        || lower.contains("/res/values")
        || lower.contains("/res/drawable")
}

fn find_concrete_domain_target(graph: &RepoGraph, keywords: &[&str], fallback: &str) -> String {
    for path in &graph.scanned_files {
        let lower = path.to_ascii_lowercase();
        if is_xml_or_resource_path(&lower) {
            continue;
        }
        if keywords.iter().any(|k| lower.contains(k)) {
            return path.clone();
        }
    }
    for ep in &graph.entrypoints {
        let lower = ep.to_ascii_lowercase();
        if is_xml_or_resource_path(&lower) {
            continue;
        }
        if keywords.iter().any(|k| lower.contains(k)) {
            return ep.clone();
        }
    }
    find_subsystem_target(graph, keywords, fallback)
}

fn push_fix(fixes: &mut Vec<ImprovementItem>, area: &str, evidence: String, recommendation: String) {
    if fixes.len() >= 5 {
        return;
    }
    if !fixes.iter().any(|f| f.evidence == evidence) {
        fixes.push(ImprovementItem {
            area: area.to_owned(),
            evidence,
            recommendation,
        });
    }
}

fn build_domain_ideas(graph: &RepoGraph) -> Vec<DomainIdeaItem> {
    let domain = graph.purpose.primary_domain.as_str();
    match domain {
        "video-editor" => vec![
            DomainIdeaItem {
                title: "Timeline & playback controller separation".to_owned(),
                target_area: find_concrete_domain_target(
                    graph,
                    &["timeline", "player", "playback", "editor", "controller", "activity"],
                    "timeline",
                ),
                rationale: "Keep seek, trim, undo/redo, and playback clock state inside a dedicated testable controller rather than UI callbacks.".to_owned(),
            },
            DomainIdeaItem {
                title: "Hardware/software codec fallback matrix".to_owned(),
                target_area: find_concrete_domain_target(
                    graph,
                    &["codec", "demux", "container", "mediacodec", "ffmpeg", "jni"],
                    "codecs",
                ),
                rationale: "Auto-fall back between hardware MediaCodec/JNI and software decoding when unsupported profiles or frames fail.".to_owned(),
            },
            DomainIdeaItem {
                title: "Proxy media & background waveform peak cache".to_owned(),
                target_area: find_concrete_domain_target(
                    graph,
                    &["waveform", "proxy", "audio", "thumbnail", "cache", "track"],
                    "timeline",
                ),
                rationale: "Precompute low-res timeline proxy frames and audio peak thumbnails for smooth multi-track scrubbing.".to_owned(),
            },
            DomainIdeaItem {
                title: "Export preset profiles & container validation".to_owned(),
                target_area: find_concrete_domain_target(
                    graph,
                    &["export", "mux", "encoder", "render", "save"],
                    "export",
                ),
                rationale: "Add MP4/WebM export presets with pre-export track sync, resolution, and bitrate sanity checks.".to_owned(),
            },
        ],
        "ai-workbench" => vec![
            DomainIdeaItem {
                title: "Multi-file symbol rename preview".to_owned(),
                target_area: find_subsystem_target(
                    graph,
                    &["model_core", "compiler", "diff", "ui"],
                    "model_core",
                ),
                rationale: "Use the symbol index to stage cross-crate/TS reference renames into Diff Review before writing.".to_owned(),
            },
            DomainIdeaItem {
                title: "Cached workspace diagnostic & graph snapshots".to_owned(),
                target_area: find_subsystem_target(
                    graph,
                    &["compiler", "diagnostics", "model_core"],
                    "compiler",
                ),
                rationale: "Persist incremental per-file hashes in memory so re-scans only re-parse dirty files.".to_owned(),
            },
            DomainIdeaItem {
                title: "Language rulebook quick-fix suggestions".to_owned(),
                target_area: find_subsystem_target(
                    graph,
                    &["rulebook", "grammar", "ui", "frontend"],
                    "app_ui_windows",
                ),
                rationale: "Offer one-click staged patches for common unresolved imports and delimiter mismatches.".to_owned(),
            },
        ],
        "compiler-tooling" => vec![
            DomainIdeaItem {
                title: "Incremental AST & symbol cache".to_owned(),
                target_area: find_subsystem_target(graph, &["compiler", "parser", "audit"], "core"),
                rationale: "Skip re-lexing unchanged modules during interactive compile scans.".to_owned(),
            },
            DomainIdeaItem {
                title: "Fix-it patch suggestions for unresolved references".to_owned(),
                target_area: find_subsystem_target(graph, &["diagnostic", "symbol", "audit"], "core"),
                rationale: "Match unresolved module/import names against close symbols in the repo graph.".to_owned(),
            },
            DomainIdeaItem {
                title: "Cross-module dependency cycle detector".to_owned(),
                target_area: find_subsystem_target(graph, &["graph", "compiler", "src"], "src"),
                rationale: "Highlight circular module imports early before full compilation.".to_owned(),
            },
        ],
        "ui-app" => vec![
            DomainIdeaItem {
                title: "Keyboard-first command palette".to_owned(),
                target_area: find_subsystem_target(graph, &["frontend", "ui", "components"], "src"),
                rationale: "Let users jump straight to symbols, recent files, and project scans without leaving the keyboard.".to_owned(),
            },
            DomainIdeaItem {
                title: "Component state & accessibility audit test suite".to_owned(),
                target_area: find_subsystem_target(graph, &["test", "ui", "components"], "src"),
                rationale: "Verify ARIA labels, focus trapping in drawers/dialogs, and responsive pane layouts automatically.".to_owned(),
            },
            DomainIdeaItem {
                title: "Persistent workspace layout & tab session restore".to_owned(),
                target_area: find_subsystem_target(graph, &["state", "ui", "tauri"], "src"),
                rationale: "Restore split-pane ratios and open file tabs cleanly per workspace.".to_owned(),
            },
        ],
        "mobile-android" => vec![
            DomainIdeaItem {
                title: "JNI / native boundary contract tests".to_owned(),
                target_area: find_subsystem_target(graph, &["jni", "android", "test"], "android"),
                rationale: "Validate native handle lifecycles and null/error propagation across Kotlin and C++/Rust JNI.".to_owned(),
            },
            DomainIdeaItem {
                title: "Offline Gradle build variant smoke checks".to_owned(),
                target_area: find_subsystem_target(graph, &["gradle", "android", "app"], "app"),
                rationale: "Verify debug/release ProGuard rules and native ABI splits consistently.".to_owned(),
            },
        ],
        "game-engine" => vec![
            DomainIdeaItem {
                title: "Deterministic fixed-timestep physics replay".to_owned(),
                target_area: find_subsystem_target(graph, &["physics", "engine", "src"], "src"),
                rationale: "Record input ticks so simulation glitches can be replayed deterministically.".to_owned(),
            },
            DomainIdeaItem {
                title: "Hot-reload shader & asset watcher".to_owned(),
                target_area: find_subsystem_target(graph, &["render", "shader", "assets"], "src"),
                rationale: "Recompile edited shaders and surface line diagnostics without restarting the scene.".to_owned(),
            },
        ],
        "cli-tool" => vec![
            DomainIdeaItem {
                title: "Machine-readable `--json` output mode".to_owned(),
                target_area: find_subsystem_target(graph, &["cli", "src"], "src"),
                rationale: "Complement human summaries with deterministic JSON for CI scripting.".to_owned(),
            },
            DomainIdeaItem {
                title: "Dry-run diff preview flag (`--dry-run`)".to_owned(),
                target_area: find_subsystem_target(graph, &["src", "tools"], "src"),
                rationale: "Preview workspace changes before writing files on disk.".to_owned(),
            },
        ],
        "backend-service" => vec![
            DomainIdeaItem {
                title: "Request validation & structured error taxonomy".to_owned(),
                target_area: find_subsystem_target(graph, &["api", "server", "src"], "src"),
                rationale: "Enforce boundary schema checks at handlers before hitting storage layers.".to_owned(),
            },
            DomainIdeaItem {
                title: "Integration test fixtures with isolated storage".to_owned(),
                target_area: find_subsystem_target(graph, &["test", "db", "src"], "tests"),
                rationale: "Exercise endpoint contracts in repeatable temporary environments.".to_owned(),
            },
        ],
        "empty-workspace" => vec![
            DomainIdeaItem {
                title: "Open a project folder or scaffold a starter manifest".to_owned(),
                target_area: "workspace root".to_owned(),
                rationale: "Once files or manifests are present, I can index modules, gaps, and domain-specific feature ideas.".to_owned(),
            },
        ],
        _ => vec![
            DomainIdeaItem {
                title: "Shared contract tests across core subsystems".to_owned(),
                target_area: find_subsystem_target(graph, &["core", "src", "test"], "src"),
                rationale: "Lock public module boundaries with fast unit tests covering edge cases and error paths.".to_owned(),
            },
            DomainIdeaItem {
                title: "Module README & architecture entry guide".to_owned(),
                target_area: find_subsystem_target(graph, &["docs", "root", "src"], "root"),
                rationale: "Document how data enters the primary entrypoint and flows across subsystems.".to_owned(),
            },
            DomainIdeaItem {
                title: "Incremental static verification script".to_owned(),
                target_area: find_subsystem_target(graph, &["tools", "scripts", "tests"], "root"),
                rationale: "Automate lint, typecheck, and module checks cleanly before changes land.".to_owned(),
            },
        ],
    }
}

/// Classifies whether a prompt should put **New Feature Ideas** first (`Brainstorm`)
/// or **Real Code Health** first (`Improve`).
pub fn classify_advisor_mode(prompt: &str) -> AdvisorMode {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.is_empty() {
        return AdvisorMode::Improve;
    }

    let has_word = |hay: &str, needle: &str| -> bool {
        let mut start = 0;
        while let Some(pos) = hay[start..].find(needle) {
            let abs = start + pos;
            let before_ok = abs == 0 || !hay.as_bytes()[abs - 1].is_ascii_alphanumeric();
            let after = abs + needle.len();
            let after_ok = after >= hay.len() || !hay.as_bytes()[after].is_ascii_alphanumeric();
            if before_ok && after_ok {
                return true;
            }
            start = abs + needle.len();
        }
        false
    };

    let has_health_intent = [
        "audit",
        "fix",
        "fixes",
        "bug",
        "bugs",
        "error",
        "errors",
        "review",
        "improve",
        "improvement",
        "improvements",
        "health",
        "refactor",
        "cleanup",
        "clean up",
        "sudhar",
        "sudharo",
        "sudharein",
        "behtar",
        "lint",
        "issue",
        "issues",
        "broken",
        "crash",
        "warning",
        "warnings",
        "tighten",
        "diagnose",
        "scan",
    ]
    .iter()
    .any(|kw| has_word(&lower, kw))
        || ["सुधार", "बग", "गलती", "ऑडिट", "समीक्षा"]
            .iter()
            .any(|kw| trimmed.contains(kw));

    let has_idea_intent = [
        "new feature",
        "new features",
        "next feature",
        "next features",
        "feature idea",
        "feature ideas",
        "new idea",
        "new ideas",
        "project idea",
        "project ideas",
        "what can i add",
        "what else can i add",
        "what should i add",
        "what could i add",
        "what can we add",
        "what to add",
        "suggest feature",
        "suggest features",
        "suggest idea",
        "suggest ideas",
        "brainstorm",
        "kya add kar",
        "kya naya add",
        "kya jodein",
        "kya jodo",
        "ideas do",
        "idea do",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || ["नए फीचर", "नया फीचर", "आइडिया दो", "आइडिया", "क्या जोड़ें", "क्या ऐड कर"]
            .iter()
            .any(|p| trimmed.contains(p))
        || has_word(&lower, "idea")
        || has_word(&lower, "ideas");

    if has_health_intent {
        AdvisorMode::Improve
    } else if has_idea_intent {
        AdvisorMode::Brainstorm
    } else {
        AdvisorMode::Improve
    }
}

/// Builds a high-signal improvement + domain idea report from `RepoGraph` and `SymbolIndex`.
/// Suppresses low-confidence doc-comment and XML/resource noise by default.
pub fn build_advisor_report(graph: &RepoGraph, index: &SymbolIndex) -> AdvisorReport {
    build_advisor_report_for_prompt(graph, index, false)
}

pub fn build_advisor_report_for_prompt(
    graph: &RepoGraph,
    index: &SymbolIndex,
    include_lint_audit: bool,
) -> AdvisorReport {
    let mut fixes = Vec::new();

    if graph.total_files_scanned == 0 {
        push_fix(
            &mut fixes,
            "workspace",
            "0 files are currently loaded in the active workspace.".to_owned(),
            "Open a project folder from the Explorer or create starter files so real code gaps can be indexed.".to_owned(),
        );
        return AdvisorReport {
            domain: graph.purpose.primary_domain.clone(),
            evidence_fixes: fixes,
            domain_ideas: build_domain_ideas(graph),
        };
    }

    // 1. Real comment markers (`TODO`, `FIXME`, `XXX`, `todo!()`, `unimplemented!()`) on code files only
    for marker in index
        .markers
        .iter()
        .filter(|m| include_lint_audit || !is_xml_or_resource_path(&m.file_path))
        .take(2)
    {
        push_fix(
            &mut fixes,
            &marker.file_path,
            format!(
                "{} marker at {}:{} (`{}`)",
                marker.kind, marker.file_path, marker.line, marker.excerpt
            ),
            format!(
                "Resolve or implement the {} placeholder in {} (line {}).",
                marker.kind, marker.file_path, marker.line
            ),
        );
    }

    // 2. Oversized code files (> 450 lines) worth splitting
    for big in index
        .oversized_files
        .iter()
        .filter(|b| !is_xml_or_resource_path(&b.file_path))
        .take(2)
    {
        push_fix(
            &mut fixes,
            &big.file_path,
            big.reason.clone(),
            format!(
                "Split {} into smaller focused modules to keep edits safer and easier to review.",
                big.file_path
            ),
        );
    }

    // 3. Real code stubs (never XML drawables/manifests/resources)
    for stub in index
        .thin_stubs
        .iter()
        .filter(|s| !is_xml_or_resource_path(&s.file_path))
        .take(2)
    {
        push_fix(
            &mut fixes,
            &stub.file_path,
            stub.reason.clone(),
            format!(
                "Flesh out {} with full implementation logic and error handling, or remove unused boilerplate.",
                stub.file_path
            ),
        );
    }

    // 4. Logic classes/modules missing tests (never XML/resource files)
    for gap in index
        .missing_tests
        .iter()
        .filter(|g| !is_xml_or_resource_path(&g.file_path))
        .take(2)
    {
        push_fix(
            &mut fixes,
            &gap.file_path,
            gap.reason.clone(),
            format!(
                "Add unit tests covering the core functions/classes in {}.",
                gap.file_path
            ),
        );
    }

    // 5. Doc-comment checks are suppressed unless the user explicitly asks for a lint/doc audit.
    if include_lint_audit {
        if let Some(doc_gap) = index
            .missing_docs
            .iter()
            .find(|d| !is_xml_or_resource_path(&d.file_path))
        {
            push_fix(
                &mut fixes,
                &doc_gap.file_path,
                format!("{} — {}", doc_gap.file_path, doc_gap.reason),
                format!(
                    "Document public APIs and invariants at the top of {}.",
                    doc_gap.file_path
                ),
            );
        }
    }

    if fixes.is_empty() {
        let sample = graph
            .entrypoints
            .iter()
            .find(|p| !is_xml_or_resource_path(p))
            .or_else(|| graph.scanned_files.iter().find(|p| !is_xml_or_resource_path(p)))
            .cloned()
            .unwrap_or_else(|| "workspace".to_owned());
        push_fix(
            &mut fixes,
            &sample,
            format!(
                "{} file(s) and {} symbol declaration(s) scanned cleanly with zero TODO/stub markers.",
                graph.total_files_scanned,
                index.declarations.len()
            ),
            format!(
                "Run `Compile` / integration checks around {sample} and expand edge-case coverage."
            ),
        );
    }

    AdvisorReport {
        domain: graph.purpose.primary_domain.clone(),
        evidence_fixes: fixes,
        domain_ideas: build_domain_ideas(graph),
    }
}

/// Formats `AdvisorReport` cleanly into two clearly separated sections in the user's locale.
pub fn format_advisor_reply(
    report: &AdvisorReport,
    locale: ReplyLocale,
    mode: AdvisorMode,
) -> String {
    let mut out = Vec::new();
    let domain_label = if report.domain.is_empty() {
        "software"
    } else {
        report.domain.as_str()
    };

    match (locale, mode) {
        (ReplyLocale::HindiDevanagari, AdvisorMode::Brainstorm) => {
            out.push(format!(
                "इस `{domain_label}` प्रोजेक्ट के लिए नए फीचर आइडिया (प्राथमिक):"
            ));
            out.push(String::new());
            out.push("1. नए फीचर आइडिया (New Feature Ideas):".to_owned());
            for idea in &report.domain_ideas {
                out.push(format!("- {} (लक्ष्य: `{}`): {}", idea.title, idea.target_area, idea.rationale));
            }
            out.push(String::new());
            out.push("2. कोड स्वास्थ्य नोट (Real Code Health — संक्षिप्त):".to_owned());
            for item in report.evidence_fixes.iter().take(2) {
                out.push(format!("- [{}] {}", item.area, item.evidence));
            }
        }
        (ReplyLocale::HindiDevanagari, AdvisorMode::Improve) => {
            out.push(format!(
                "इस `{domain_label}` प्रोजेक्ट की वास्तविक फ़ाइलों और सिंबल इंडेक्स के आधार पर सुधार और नए आइडिया:"
            ));
            out.push(String::new());
            out.push("1. वास्तविक कोड स्वास्थ्य (Real Code Health):".to_owned());
            for item in &report.evidence_fixes {
                out.push(format!("- [{}] {} -> सुझाव: {}", item.area, item.evidence, item.recommendation));
            }
            out.push(String::new());
            out.push("2. आर्किटेक्चर और डोमेन आइडिया (Architecture & Domain Ideas):".to_owned());
            for idea in &report.domain_ideas {
                out.push(format!("- {} (लक्ष्य: `{}`): {}", idea.title, idea.target_area, idea.rationale));
            }
        }
        (ReplyLocale::Hinglish, AdvisorMode::Brainstorm) => {
            out.push(format!(
                "Is `{domain_label}` project ke liye naye feature ideas (pehle ye add kar sakte ho):"
            ));
            out.push(String::new());
            out.push("1. New Feature Ideas:".to_owned());
            for idea in &report.domain_ideas {
                out.push(format!("- {} (target: `{}`): {}", idea.title, idea.target_area, idea.rationale));
            }
            out.push(String::new());
            out.push("2. Real Code Health (Note):".to_owned());
            for item in report.evidence_fixes.iter().take(2) {
                out.push(format!("- [{}] {}", item.area, item.evidence));
            }
        }
        (ReplyLocale::Hinglish, AdvisorMode::Improve) => {
            out.push(format!(
                "Is `{domain_label}` project ke repo graph aur symbol scan ke base par improvements aur ideas:"
            ));
            out.push(String::new());
            out.push("1. Real Code Health:".to_owned());
            for item in &report.evidence_fixes {
                out.push(format!("- [{}] {} -> Action: {}", item.area, item.evidence, item.recommendation));
            }
            out.push(String::new());
            out.push("2. Architecture & Domain Ideas:".to_owned());
            for idea in &report.domain_ideas {
                out.push(format!("- {} (target: `{}`): {}", idea.title, idea.target_area, idea.rationale));
            }
        }
        (ReplyLocale::English, AdvisorMode::Brainstorm) => {
            out.push(format!(
                "Here are domain-aware new feature ideas you can add to this `{domain_label}` project:"
            ));
            out.push(String::new());
            out.push("1. New Feature Ideas:".to_owned());
            for idea in &report.domain_ideas {
                out.push(format!("- {} (target: `{}`): {}", idea.title, idea.target_area, idea.rationale));
            }
            out.push(String::new());
            out.push("2. Real Code Health (Note):".to_owned());
            for item in report.evidence_fixes.iter().take(2) {
                out.push(format!("- [{}] {}", item.area, item.evidence));
            }
        }
        (ReplyLocale::English, AdvisorMode::Improve) => {
            out.push(format!(
                "Here are grounded improvements and feature ideas for this `{domain_label}` project:"
            ));
            out.push(String::new());
            out.push("1. Real Code Health:".to_owned());
            for item in &report.evidence_fixes {
                out.push(format!("- [{}] {} -> Fix: {}", item.area, item.evidence, item.recommendation));
            }
            out.push(String::new());
            out.push("2. Architecture & Domain Ideas:".to_owned());
            for idea in &report.domain_ideas {
                out.push(format!("- {} (target: `{}`): {}", idea.title, idea.target_area, idea.rationale));
            }
        }
    }

    out.join("\n")
}

/// Appends matching user-indexed web workflow references to an advisor reply when relevant.
pub fn format_advisor_reply_with_workflows(
    report: &AdvisorReport,
    locale: ReplyLocale,
    mode: AdvisorMode,
    workflow_note: Option<&str>,
) -> String {
    let mut text = format_advisor_reply(report, locale, mode);
    if let Some(note) = workflow_note {
        let trimmed = note.trim();
        if !trimmed.is_empty() {
            text.push_str("\n\n");
            text.push_str(trimmed);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo_graph::build_repo_graph_from_memory;
    use crate::symbol_index::build_symbol_index_from_memory;
    use std::collections::BTreeMap;

    #[test]
    fn generates_two_separated_sections_grounded_in_video_editor_repo() {
        let mut files = BTreeMap::new();
        files.insert(
            "Cargo.toml".to_owned(),
            "[workspace]\nmembers = [\"crates/codecs\", \"crates/timeline\", \"crates/render\"]\n"
                .to_owned(),
        );
        files.insert(
            "crates/codecs/Cargo.toml".to_owned(),
            "[package]\nname = \"codecs\"\n".to_owned(),
        );
        files.insert(
            "crates/codecs/src/demux_mp4.rs".to_owned(),
            "pub fn demux() {\n    // TODO: handle fragmented mp4\n}\npub fn mux() {}\n".to_owned(),
        );
        files.insert(
            "crates/timeline/src/track.rs".to_owned(),
            "pub fn cut() {\n    unimplemented!()\n}\n".to_owned(),
        );
        files.insert(
            "crates/render/src/wgpu_pass.rs".to_owned(),
            "pub fn draw() {}\n".to_owned(),
        );

        let graph = build_repo_graph_from_memory("novacut", &files);
        let index = build_symbol_index_from_memory(&files);
        let report = build_advisor_report(&graph, &index);
        let reply = format_advisor_reply(&report, ReplyLocale::English, AdvisorMode::Improve);

        assert!(reply.contains("1. Real Code Health:"));
        assert!(reply.contains("2. Architecture & Domain Ideas:"));
        assert!(reply.contains("crates/codecs/src/demux_mp4.rs:2"));
        assert!(reply.contains("crates/timeline/src/track.rs:2"));
        assert!(reply.to_ascii_lowercase().contains("codec") || reply.to_ascii_lowercase().contains("proxy"));

        let ideas_reply =
            format_advisor_reply(&report, ReplyLocale::English, AdvisorMode::Brainstorm);
        assert!(ideas_reply.find("1. New Feature Ideas:").unwrap() < ideas_reply.find("2. Real Code Health (Note):").unwrap());
        assert_eq!(classify_advisor_mode("kya add kar sakta hoon"), AdvisorMode::Brainstorm);
        assert_eq!(classify_advisor_mode("new features"), AdvisorMode::Brainstorm);
        assert_eq!(classify_advisor_mode("audit and fix bugs"), AdvisorMode::Improve);
    }
}
