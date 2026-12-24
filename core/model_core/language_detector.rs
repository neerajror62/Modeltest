//! Phase 28 — All-language detector mapping file extensions and manifests to
//! compiler partitions, file roles, and compact basic coding rules.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompilerPartition {
    Rust,
    Jvm,
    Native,
    Web,
    Script,
    Config,
    Docs,
}

impl CompilerPartition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Jvm => "jvm",
            Self::Native => "native",
            Self::Web => "web",
            Self::Script => "script",
            Self::Config => "config",
            Self::Docs => "docs",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    Entrypoint,
    Manifest,
    Source,
    Test,
    Config,
    Doc,
}

impl FileRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Entrypoint => "entrypoint",
            Self::Manifest => "manifest",
            Self::Source => "source",
            Self::Test => "test",
            Self::Config => "config",
            Self::Doc => "doc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LanguageSpec {
    pub language: &'static str,
    pub partition: CompilerPartition,
    pub role: FileRole,
    pub coding_rules: &'static [&'static str],
}

const RUST_RULES: &[&str] = &[
    "Keep ownership, borrowing, and error propagation explicit with Result.",
    "Maintain bounded module visibility and verify edits with cargo check/test.",
];

const KOTLIN_RULES: &[&str] = &[
    "Respect null-safety, immutable val bindings, and Android/JVM package layout.",
    "Keep Gradle dependencies and Kotlin stdlib usage consistent.",
];

const JAVA_RULES: &[&str] = &[
    "Match public class names with filenames and keep package declarations valid.",
    "Avoid unchecked casts and verify compilation with javac or Gradle.",
];

const TS_RULES: &[&str] = &[
    "Preserve strict TypeScript types, module boundaries, and IPC contracts.",
    "Avoid unsafe any escapes and verify changes with tsc --noEmit.",
];

const JS_RULES: &[&str] = &[
    "Keep ES module imports/exports consistent and validate runtime error paths.",
    "Avoid blocking main UI threads and keep syntax valid.",
];

const C_RULES: &[&str] = &[
    "Check pointer validity, explicit buffer lengths, and header include guards.",
    "Keep function prototypes aligned between .h headers and .c sources.",
];

const CPP_RULES: &[&str] = &[
    "Prefer RAII ownership, const-correctness, and bounded container access.",
    "Keep headers self-contained and compatible with CMake/g++ syntax checks.",
];

const PYTHON_RULES: &[&str] = &[
    "Keep 4-space indentation, explicit imports, and clear type hints consistent.",
    "Avoid bare except blocks and handle file/IO errors explicitly.",
];

const GO_RULES: &[&str] = &[
    "Return and check explicit error values and keep package names consistent.",
    "Format code cleanly and keep exported identifiers documented.",
];

const WEB_MARKUP_RULES: &[&str] = &[
    "Keep HTML tags balanced and semantic accessibility attributes intact.",
    "Keep CSS rules scoped with balanced braces and valid property names.",
];

const CONFIG_RULES: &[&str] = &[
    "Preserve valid structured syntax (quotes, commas, indentation, and closing tags).",
    "Never place live credentials or API secrets inside committed config files.",
];

const SQL_RULES: &[&str] = &[
    "Use parameterized queries and explicit column lists instead of string interpolation.",
    "Keep DDL/DML statements clean and properly terminated.",
];

const SHELL_RULES: &[&str] = &[
    "Quote variable expansions, fail fast on errors, and avoid unsafe dynamic eval.",
    "Keep script paths relative and portable.",
];

const DOC_RULES: &[&str] = &[
    "Keep headings, lists, and plain-language notes concise and accurate.",
];

fn is_test_path(lower_path: &str, base_lower: &str) -> bool {
    lower_path.contains("/tests/")
        || lower_path.contains("/test/")
        || lower_path.starts_with("tests/")
        || lower_path.starts_with("test/")
        || base_lower.starts_with("test_")
        || base_lower.contains(".test.")
        || base_lower.contains(".spec.")
        || base_lower.ends_with("_test.rs")
        || base_lower.ends_with("_test.go")
        || base_lower.ends_with("test.kt")
        || base_lower.ends_with("test.java")
}

fn is_entrypoint_name(base_lower: &str) -> bool {
    matches!(
        base_lower,
        "main.rs"
            | "lib.rs"
            | "mod.rs"
            | "main.kt"
            | "mainactivity.kt"
            | "main.java"
            | "mainactivity.java"
            | "index.ts"
            | "index.tsx"
            | "app.tsx"
            | "main.ts"
            | "main.tsx"
            | "index.js"
            | "app.jsx"
            | "server.ts"
            | "main.c"
            | "main.cpp"
            | "main.py"
            | "__main__.py"
            | "app.py"
            | "main.go"
            | "index.html"
    )
}

/// Maps a normalized language name to its canonical compiler partition.
pub fn partition_for_language(lang: &str) -> CompilerPartition {
    match lang.trim().to_ascii_lowercase().as_str() {
        "rust" | "cargo" => CompilerPartition::Rust,
        "kotlin" | "java" | "jvm" => CompilerPartition::Jvm,
        "c" | "cpp" | "c++" | "go" | "native" => CompilerPartition::Native,
        "typescript" | "javascript" | "tsc" | "html" | "css" | "web" => CompilerPartition::Web,
        "python" | "sql" | "shell" | "sh" | "bash" | "powershell" | "script" => {
            CompilerPartition::Script
        }
        "json" | "toml" | "yaml" | "xml" | "config" => CompilerPartition::Config,
        "markdown" | "txt" | "plain-text" | "docs" => CompilerPartition::Docs,
        _ => CompilerPartition::Web,
    }
}

/// Detects language, compiler partition, file role, and compact coding rules from a path.
pub fn detect_language_spec(path: &str) -> LanguageSpec {
    let normalized = path.trim().replace('\\', "/");
    let lower_path = normalized.to_ascii_lowercase();
    let base_lower = lower_path.rsplit('/').next().unwrap_or(lower_path.as_str());

    match base_lower {
        "cargo.toml" | "cargo.lock" => {
            return LanguageSpec {
                language: "rust",
                partition: CompilerPartition::Rust,
                role: FileRole::Manifest,
                coding_rules: RUST_RULES,
            };
        }
        "build.gradle.kts" | "settings.gradle.kts" => {
            return LanguageSpec {
                language: "kotlin",
                partition: CompilerPartition::Jvm,
                role: FileRole::Manifest,
                coding_rules: KOTLIN_RULES,
            };
        }
        "build.gradle" | "settings.gradle" | "gradle.properties" | "pom.xml" => {
            return LanguageSpec {
                language: "java",
                partition: CompilerPartition::Jvm,
                role: FileRole::Manifest,
                coding_rules: JAVA_RULES,
            };
        }
        "tsconfig.json" => {
            return LanguageSpec {
                language: "typescript",
                partition: CompilerPartition::Web,
                role: FileRole::Manifest,
                coding_rules: TS_RULES,
            };
        }
        "package.json" | "package-lock.json" => {
            return LanguageSpec {
                language: "javascript",
                partition: CompilerPartition::Web,
                role: FileRole::Manifest,
                coding_rules: JS_RULES,
            };
        }
        "cmakelists.txt" | "makefile" => {
            return LanguageSpec {
                language: "cpp",
                partition: CompilerPartition::Native,
                role: FileRole::Manifest,
                coding_rules: CPP_RULES,
            };
        }
        "pyproject.toml" | "requirements.txt" | "setup.py" => {
            return LanguageSpec {
                language: "python",
                partition: CompilerPartition::Script,
                role: FileRole::Manifest,
                coding_rules: PYTHON_RULES,
            };
        }
        "go.mod" | "go.sum" => {
            return LanguageSpec {
                language: "go",
                partition: CompilerPartition::Native,
                role: FileRole::Manifest,
                coding_rules: GO_RULES,
            };
        }
        ".env.example" => {
            return LanguageSpec {
                language: "config",
                partition: CompilerPartition::Config,
                role: FileRole::Config,
                coding_rules: CONFIG_RULES,
            };
        }
        "readme" | "readme.md" | "readme.txt" => {
            return LanguageSpec {
                language: if base_lower.ends_with(".txt") {
                    "txt"
                } else {
                    "markdown"
                },
                partition: CompilerPartition::Docs,
                role: FileRole::Doc,
                coding_rules: DOC_RULES,
            };
        }
        _ => {}
    }

    let ext = Path::new(base_lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");

    let role_for_code = || {
        if is_test_path(&lower_path, base_lower) {
            FileRole::Test
        } else if is_entrypoint_name(base_lower) {
            FileRole::Entrypoint
        } else {
            FileRole::Source
        }
    };

    match ext {
        "rs" => LanguageSpec {
            language: "rust",
            partition: CompilerPartition::Rust,
            role: role_for_code(),
            coding_rules: RUST_RULES,
        },
        "kt" | "kts" => LanguageSpec {
            language: "kotlin",
            partition: CompilerPartition::Jvm,
            role: role_for_code(),
            coding_rules: KOTLIN_RULES,
        },
        "java" => LanguageSpec {
            language: "java",
            partition: CompilerPartition::Jvm,
            role: role_for_code(),
            coding_rules: JAVA_RULES,
        },
        "ts" | "tsx" | "mts" | "cts" => LanguageSpec {
            language: "typescript",
            partition: CompilerPartition::Web,
            role: role_for_code(),
            coding_rules: TS_RULES,
        },
        "js" | "jsx" | "mjs" | "cjs" => LanguageSpec {
            language: "javascript",
            partition: CompilerPartition::Web,
            role: role_for_code(),
            coding_rules: JS_RULES,
        },
        "c" | "h" => LanguageSpec {
            language: "c",
            partition: CompilerPartition::Native,
            role: role_for_code(),
            coding_rules: C_RULES,
        },
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => LanguageSpec {
            language: "cpp",
            partition: CompilerPartition::Native,
            role: role_for_code(),
            coding_rules: CPP_RULES,
        },
        "py" | "pyw" => LanguageSpec {
            language: "python",
            partition: CompilerPartition::Script,
            role: role_for_code(),
            coding_rules: PYTHON_RULES,
        },
        "go" => LanguageSpec {
            language: "go",
            partition: CompilerPartition::Native,
            role: role_for_code(),
            coding_rules: GO_RULES,
        },
        "html" | "htm" => LanguageSpec {
            language: "html",
            partition: CompilerPartition::Web,
            role: if is_entrypoint_name(base_lower) {
                FileRole::Entrypoint
            } else {
                FileRole::Source
            },
            coding_rules: WEB_MARKUP_RULES,
        },
        "css" | "scss" => LanguageSpec {
            language: "css",
            partition: CompilerPartition::Web,
            role: FileRole::Source,
            coding_rules: WEB_MARKUP_RULES,
        },
        "json" => LanguageSpec {
            language: "json",
            partition: CompilerPartition::Config,
            role: FileRole::Config,
            coding_rules: CONFIG_RULES,
        },
        "toml" => LanguageSpec {
            language: "toml",
            partition: CompilerPartition::Config,
            role: FileRole::Config,
            coding_rules: CONFIG_RULES,
        },
        "yaml" | "yml" => LanguageSpec {
            language: "yaml",
            partition: CompilerPartition::Config,
            role: FileRole::Config,
            coding_rules: CONFIG_RULES,
        },
        "xml" => LanguageSpec {
            language: "xml",
            partition: CompilerPartition::Config,
            role: FileRole::Config,
            coding_rules: CONFIG_RULES,
        },
        "sql" => LanguageSpec {
            language: "sql",
            partition: CompilerPartition::Script,
            role: FileRole::Source,
            coding_rules: SQL_RULES,
        },
        "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" => LanguageSpec {
            language: "shell",
            partition: CompilerPartition::Script,
            role: FileRole::Source,
            coding_rules: SHELL_RULES,
        },
        "md" | "mdx" => LanguageSpec {
            language: "markdown",
            partition: CompilerPartition::Docs,
            role: FileRole::Doc,
            coding_rules: DOC_RULES,
        },
        "txt" => LanguageSpec {
            language: "txt",
            partition: CompilerPartition::Docs,
            role: FileRole::Doc,
            coding_rules: DOC_RULES,
        },
        _ => LanguageSpec {
            language: "txt",
            partition: CompilerPartition::Docs,
            role: FileRole::Doc,
            coding_rules: DOC_RULES,
        },
    }
}

/// Returns a concise one-line coding rule summary for a target path.
pub fn compact_rules_summary(path: &str) -> String {
    let spec = detect_language_spec(path);
    format!(
        "{} [{} / {}]: {}",
        spec.language,
        spec.partition.as_str(),
        spec.role.as_str(),
        spec.coding_rules.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_all_requested_languages_partitions_and_roles() {
        let rust_main = detect_language_spec("core/src/main.rs");
        assert_eq!(rust_main.language, "rust");
        assert_eq!(rust_main.partition, CompilerPartition::Rust);
        assert_eq!(rust_main.role, FileRole::Entrypoint);

        let cargo = detect_language_spec("core/Cargo.toml");
        assert_eq!(cargo.partition, CompilerPartition::Rust);
        assert_eq!(cargo.role, FileRole::Manifest);

        let kt = detect_language_spec("app/src/MainActivity.kt");
        assert_eq!(kt.language, "kotlin");
        assert_eq!(kt.partition, CompilerPartition::Jvm);
        assert_eq!(kt.role, FileRole::Entrypoint);

        let java = detect_language_spec("src/test/ServiceTest.java");
        assert_eq!(java.language, "java");
        assert_eq!(java.partition, CompilerPartition::Jvm);
        assert_eq!(java.role, FileRole::Test);

        let tsx = detect_language_spec("app_ui_windows/src/App.tsx");
        assert_eq!(tsx.language, "typescript");
        assert_eq!(tsx.partition, CompilerPartition::Web);
        assert_eq!(tsx.role, FileRole::Entrypoint);

        let js = detect_language_spec("scripts/build.mjs");
        assert_eq!(js.language, "javascript");
        assert_eq!(js.partition, CompilerPartition::Web);

        let c_hdr = detect_language_spec("include/engine.h");
        assert_eq!(c_hdr.language, "c");
        assert_eq!(c_hdr.partition, CompilerPartition::Native);

        let cpp_src = detect_language_spec("src/engine.cpp");
        assert_eq!(cpp_src.language, "cpp");
        assert_eq!(cpp_src.partition, CompilerPartition::Native);

        let py = detect_language_spec("tools/verify.py");
        assert_eq!(py.language, "python");
        assert_eq!(py.partition, CompilerPartition::Script);

        let go = detect_language_spec("cmd/server/main.go");
        assert_eq!(go.language, "go");
        assert_eq!(go.partition, CompilerPartition::Native);
        assert_eq!(go.role, FileRole::Entrypoint);

        let html = detect_language_spec("index.html");
        assert_eq!(html.language, "html");
        assert_eq!(html.partition, CompilerPartition::Web);

        let css = detect_language_spec("styles.css");
        assert_eq!(css.language, "css");
        assert_eq!(css.partition, CompilerPartition::Web);

        let json = detect_language_spec("package.json");
        assert_eq!(json.partition, CompilerPartition::Web);
        assert_eq!(json.role, FileRole::Manifest);

        let yaml = detect_language_spec("ci.yml");
        assert_eq!(yaml.language, "yaml");
        assert_eq!(yaml.partition, CompilerPartition::Config);

        let sql = detect_language_spec("migrations/001.sql");
        assert_eq!(sql.language, "sql");
        assert_eq!(sql.partition, CompilerPartition::Script);

        let sh = detect_language_spec("scripts/run.ps1");
        assert_eq!(sh.language, "shell");
        assert_eq!(sh.partition, CompilerPartition::Script);

        let md = detect_language_spec("README.md");
        assert_eq!(md.language, "markdown");
        assert_eq!(md.partition, CompilerPartition::Docs);
        assert_eq!(md.role, FileRole::Doc);

        let txt = detect_language_spec("notes.txt");
        assert_eq!(txt.language, "txt");
        assert_eq!(txt.partition, CompilerPartition::Docs);
        assert_eq!(txt.role, FileRole::Doc);
    }
}
