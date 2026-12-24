//! Merges available ROM rulebooks in stable toolchain, workflow, symbols, animation order.
use crate::path_guard::{normalize_key, PathGuard};
use serde::Serialize;
use std::{fs::File, io::Read, path::Path};

const ROM: &str = "local_paths/rom_cache";
const MAX_RULE_BYTES: u64 = 32 * 1024;

#[derive(Debug, Serialize)]
pub struct LanguageRulebook {
    pub language: String,
    pub sections: Vec<RuleSection>,
}

#[derive(Debug, Serialize)]
pub struct RuleSection {
    pub kind: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FileWorkflowInfo {
    pub role_label: &'static str,
    pub workflow_hint: &'static str,
}

pub fn describe_file_role(file: &str) -> FileWorkflowInfo {
    let normalized = file.trim().replace('\\', "/");
    let base = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    let base_lower = base.to_ascii_lowercase();

    match base_lower.as_str() {
        "cargo.toml" => {
            return FileWorkflowInfo {
                role_label: "Rust manifest",
                workflow_hint: "Defines crate metadata, dependencies, and workspace targets; verify changes with `cargo check` and tests.",
            };
        }
        "cargo.lock" => {
            return FileWorkflowInfo {
                role_label: "Rust lockfile",
                workflow_hint: "Pins exact resolved Cargo dependency versions; update via Cargo rather than manual edits.",
            };
        }
        "package.json" => {
            return FileWorkflowInfo {
                role_label: "Node/TS package manifest",
                workflow_hint: "Declares scripts, dependencies, and entry points; validate edits with your package bundler or typecheck.",
            };
        }
        "tsconfig.json" => {
            return FileWorkflowInfo {
                role_label: "TypeScript configuration",
                workflow_hint: "Configures compiler options and module resolution; verify with `tsc --noEmit`.",
            };
        }
        "cmakelists.txt" => {
            return FileWorkflowInfo {
                role_label: "CMake build script",
                workflow_hint: "Configures C/C++ targets, include paths, and link dependencies.",
            };
        }
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts"
        | "gradle.properties" => {
            return FileWorkflowInfo {
                role_label: "Gradle build config",
                workflow_hint: "Configures Android/JVM dependencies, SDK versions, and Gradle tasks.",
            };
        }
        ".env.example" => {
            return FileWorkflowInfo {
                role_label: "Environment template",
                workflow_hint: "Documents non-secret environment variable names without storing live credentials.",
            };
        }
        _ => {}
    }

    let ext = Path::new(base)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);

    match ext.as_deref() {
        Some("rs") => FileWorkflowInfo {
            role_label: "Rust source",
            workflow_hint: "Keep module visibility, ownership/borrowing, and error handling clean; verify with `cargo check` or unit tests.",
        },
        Some("kt" | "kts") => FileWorkflowInfo {
            role_label: "Kotlin source",
            workflow_hint: "Preserve null-safety, package structure, and Android/JVM Gradle build compatibility.",
        },
        Some("java") => FileWorkflowInfo {
            role_label: "Java source",
            workflow_hint: "Keep package declarations, class signatures, and JVM/Gradle compilation clean.",
        },
        Some("ts" | "tsx" | "mts" | "cts") => FileWorkflowInfo {
            role_label: "TypeScript source",
            workflow_hint: "Maintain strict types, component props, and IPC boundaries; verify with `tsc` or Vite build.",
        },
        Some("js" | "jsx" | "mjs" | "cjs") => FileWorkflowInfo {
            role_label: "JavaScript source",
            workflow_hint: "Keep module imports/exports and browser/desktop runtime compatibility clean.",
        },
        Some("c" | "cc" | "cpp" | "cxx") => FileWorkflowInfo {
            role_label: "C/C++ source",
            workflow_hint: "Watch buffer bounds, header signatures, and native compiler/CMake targets.",
        },
        Some("h" | "hh" | "hpp") => FileWorkflowInfo {
            role_label: "C/C++ header",
            workflow_hint: "Declares interfaces shared across translation units; keep header guards and signatures aligned with sources.",
        },
        Some("json") => FileWorkflowInfo {
            role_label: "JSON config/data",
            workflow_hint: "Structured data or manifest; keep valid JSON syntax and schema keys.",
        },
        Some("toml") => FileWorkflowInfo {
            role_label: "TOML config",
            workflow_hint: "Typed manifest/settings format; keep valid section headers and key-value syntax.",
        },
        Some("yaml" | "yml") => FileWorkflowInfo {
            role_label: "YAML config",
            workflow_hint: "Indentation-sensitive configuration; keep consistent spacing and valid structure.",
        },
        Some("xml") => FileWorkflowInfo {
            role_label: "XML manifest/layout",
            workflow_hint: "Keep well-formed opening/closing tags and valid attribute quoting.",
        },
        Some("css") => FileWorkflowInfo {
            role_label: "Stylesheet",
            workflow_hint: "Defines styling rules and tokens; keep selectors and braces balanced.",
        },
        Some("md") => FileWorkflowInfo {
            role_label: "Markdown documentation",
            workflow_hint: "Project notes, guides, or specifications.",
        },
        Some("txt") => FileWorkflowInfo {
            role_label: "Plain text notes",
            workflow_hint: "General workspace notes, lists, or plain-text records.",
        },
        _ => FileWorkflowInfo {
            role_label: "Workspace file",
            workflow_hint: "Inspect or update directly within the active workspace.",
        },
    }
}

/// Builds a compact 1-2 line context note for only the active and directly referenced files.
pub fn compact_workflow_context(
    active_file: Option<&str>,
    referenced_files: &[String],
) -> Option<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();

    for candidate in active_file
        .into_iter()
        .chain(referenced_files.iter().map(String::as_str))
    {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = normalize_key(trimmed);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let name = trimmed.replace('\\', "/");
        let short = name.rsplit('/').next().unwrap_or(name.as_str());
        let info = describe_file_role(trimmed);
        lines.push(format!("{short} ({}): {}", info.role_label, info.workflow_hint));
        if lines.len() >= 2 {
            break;
        }
    }

    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

pub fn language_for_file(file: &str) -> Option<&'static str> {
    let ext = Path::new(file).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rust"),
        "kt" | "kts" => Some("kotlin"),
        "java" => Some("java"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" => Some("cpp"),
        "css" => Some("css"),
        "xml" => Some("xml"),
        _ => None,
    }
}

impl LanguageRulebook {
    pub fn load(guard: &PathGuard, language: &str) -> Result<Self, String> {
        let language = language.trim().to_ascii_lowercase();
        if language.is_empty()
            || language.len() > 32
            || !language
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("Invalid rulebook language.".into());
        }
        let toolchain = match language.as_str() {
            "rust" | "cargo" => Some("cargo"),
            "kotlin" | "java" => Some("kotlin"),
            "cpp" | "c" => Some("cpp"),
            "typescript" | "javascript" | "tsc" => Some("tsc"),
            _ => None,
        };
        let mut book = Self {
            language,
            sections: Vec::new(),
        };
        if let Some(tool) = toolchain {
            book.add(
                guard,
                "toolchain",
                &format!("{ROM}/rules/toolchains/{tool}.md"),
            )?;
        }
        let lang_dir = format!("{ROM}/languages/{}", book.language);
        for (kind, file) in [
            ("workflow", "workflow.md"),
            ("symbols", "symbols.json"),
            ("animations", "animations.index.json"),
        ] {
            book.add(guard, kind, &format!("{lang_dir}/{file}"))?;
        }
        Ok(book)
    }

    fn add(&mut self, guard: &PathGuard, kind: &'static str, path: &str) -> Result<(), String> {
        let check = guard.check_path(path);
        let root = guard.check_path(".");
        let expected = Path::new(&root.canonical_path).join(path);
        if !check.allowed
            || !root.allowed
            || normalize_key(&check.canonical_path) != normalize_key(&expected.to_string_lossy())
        {
            return Ok(());
        }
        let file = match File::open(check.canonical_path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err("Could not read the language rulebook.".into()),
        };
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err("Invalid language rulebook.".into());
        }
        let mut text = String::new();
        file.take(MAX_RULE_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|_| "Invalid language rulebook.")?;
        if text.len() as u64 > MAX_RULE_BYTES {
            return Err("Language rulebook exceeds its size limit.".into());
        }
        self.sections.push(RuleSection { kind, text });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_toolchain_and_language_rules_in_order() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let guard = PathGuard::new(root.into(), None);
        let rust = LanguageRulebook::load(&guard, language_for_file("main.RS").unwrap()).unwrap();
        let kinds: Vec<_> = rust.sections.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, ["toolchain", "workflow", "symbols", "animations"]);
        assert!(LanguageRulebook::load(&guard, "../rust").is_err());
    }

    #[test]
    fn describes_roles_across_supported_languages_and_configs() {
        assert_eq!(describe_file_role("Cargo.toml").role_label, "Rust manifest");
        assert_eq!(describe_file_role("src/lib.rs").role_label, "Rust source");
        assert_eq!(describe_file_role("app/MainActivity.kt").role_label, "Kotlin source");
        assert_eq!(describe_file_role("src/App.tsx").role_label, "TypeScript source");
        assert_eq!(describe_file_role("CMakeLists.txt").role_label, "CMake build script");
        assert_eq!(describe_file_role("include/engine.hpp").role_label, "C/C++ header");
        assert_eq!(describe_file_role("project_graph.json").role_label, "JSON config/data");
        assert_eq!(describe_file_role("notes.txt").role_label, "Plain text notes");

        let compact = compact_workflow_context(Some("src/main.rs"), &["notes.txt".to_owned()]).unwrap();
        assert!(compact.contains("main.rs (Rust source)"));
        assert!(compact.contains("notes.txt (Plain text notes)"));
        assert!(compact_workflow_context(None, &[]).is_none());
    }
}
