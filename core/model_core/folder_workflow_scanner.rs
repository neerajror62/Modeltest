//! Phase 28 — Bounded, PathGuard-safe project folder & workflow scanner.
//! Summarizes manifests, backend-only workflow commands, language counts, and entrypoints
//! without exposing restricted paths, secrets, or raw terminal state.

use crate::edit_plan::{is_project_relative, managed_workspace};
use crate::language_detector::{detect_language_spec, FileRole};
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const MAX_SCAN_DEPTH: usize = 8;
const MAX_SCAN_FILES: usize = 256;
const MAX_MANIFESTS: usize = 16;
const MAX_ENTRYPOINTS: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderWorkflowSummary {
    pub manifests: Vec<String>,
    /// Backend-only build/test workflow hints derived strictly from manifests.
    pub workflow_commands: Vec<String>,
    pub language_counts: BTreeMap<String, usize>,
    pub entrypoints: Vec<String>,
    pub total_files_scanned: usize,
    pub truncated: bool,
}

impl FolderWorkflowSummary {
    pub fn primary_language(&self) -> Option<&str> {
        self.language_counts
            .iter()
            .filter(|(lang, _)| !matches!(lang.as_str(), "json" | "toml" | "yaml" | "xml" | "txt" | "markdown" | "config"))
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
            "Files: {} | Languages: {} | Manifests: {} | Entrypoints: {}",
            self.total_files_scanned,
            if langs.is_empty() { "none".into() } else { langs.join(", ") },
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
}
