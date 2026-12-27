//! Phase 26: Pre-merge PR diff boundary check.
//! Flags legacy `src/` edits mixed with `app_ui_windows/`, sensitive secret/env/key/token
//! filenames, and enforces `PathGuard` on any `local_paths/` entries.

use crate::path_guard::{normalize_key, PathGuard};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundaryFinding {
    pub category: String,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundaryReport {
    pub passed: bool,
    pub checked_count: usize,
    pub findings: Vec<BoundaryFinding>,
}

fn sanitize_diff_path(raw: &str) -> String {
    let mut normalized = raw.trim().replace('\\', "/");
    while normalized.starts_with("./") {
        normalized = normalized[2..].to_string();
    }
    normalized.trim_start_matches('/').to_string()
}

fn is_sensitive_filename(normalized_path: &str) -> bool {
    let file_name = normalized_path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if file_name.is_empty() {
        return false;
    }

    if file_name == ".env" || file_name.starts_with(".env.") {
        return true;
    }

    let sensitive_extensions = [".key", ".pem", ".p12", ".pfx", ".crt", ".token"];
    if sensitive_extensions.iter().any(|ext| file_name.ends_with(ext)) {
        return true;
    }

    let is_source_code = [
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".md", ".css", ".html", ".toml",
    ]
    .iter()
    .any(|ext| file_name.ends_with(ext));

    if !is_source_code {
        let sensitive_markers = [
            "secret",
            "api_key",
            "apikey",
            "private_key",
            "credential",
            "auth_token",
            "access_token",
        ];
        if sensitive_markers.iter().any(|m| file_name.contains(m))
            || file_name == "token"
            || file_name.starts_with("token.")
            || file_name.ends_with("_token")
            || file_name.contains("_token.")
            || file_name == "key"
            || file_name.starts_with("key.")
            || file_name.ends_with("_key")
            || file_name.contains("_key.")
        {
            return true;
        }
    }

    false
}

fn is_protected_release_or_runtime_path(normalized_key: &str) -> bool {
    if normalized_key.starts_with("local_paths/release_gates/")
        && normalized_key != "local_paths/release_gates/.gitkeep"
    {
        return true;
    }
    [
        "local_paths/backups/",
        "local_paths/quarantine/",
        "local_paths/restricted_vault/",
        "local_paths/chat_memory/",
        "local_paths/logs/",
        "local_paths/models/weights_meta/",
    ]
    .iter()
    .any(|prefix| normalized_key.starts_with(prefix))
}

pub fn check_diff_paths(paths: &[String]) -> BoundaryReport {
    let guard = PathGuard::new(PathBuf::from("."), None);
    check_diff_paths_with_guard(paths, &guard)
}

pub fn check_diff_paths_with_guard(paths: &[String], guard: &PathGuard) -> BoundaryReport {
    let mut findings = Vec::new();
    let mut legacy_src_paths = Vec::new();
    let mut has_app_ui_windows = false;

    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            findings.push(BoundaryFinding {
                category: "InvalidPath".into(),
                path: "[INVALID_PATH]".into(),
                message: "Empty or null-byte diff path is not allowed.".into(),
            });
            continue;
        }

        let clean = sanitize_diff_path(trimmed);
        let key = normalize_key(&clean);

        if key == "src" || key.starts_with("src/") {
            legacy_src_paths.push(clean.clone());
        }
        if key == "app_ui_windows" || key.starts_with("app_ui_windows/") {
            has_app_ui_windows = true;
        }

        if is_sensitive_filename(&clean) {
            findings.push(BoundaryFinding {
                category: "SensitiveFile".into(),
                path: clean.clone(),
                message: "Sensitive environment, key, or token file cannot be included in PR diffs."
                    .into(),
            });
        }

        if key == "local_paths"
            || key.starts_with("local_paths/")
            || key.contains("/local_paths/")
        {
            let guard_res = guard.check_path(&clean);
            // The tracked placeholder is the one file allowed in the gate folder.
            let placeholder = key == "local_paths/release_gates/.gitkeep";
            if !placeholder && (!guard_res.allowed || is_protected_release_or_runtime_path(&key)) {
                findings.push(BoundaryFinding {
                    category: "RestrictedPath".into(),
                    path: "[REDACTED_RESTRICTED_PATH]".into(),
                    message: "PathGuard blocked a restricted or runtime-isolated local_paths entry."
                        .into(),
                });
            }
        }
    }

    if has_app_ui_windows && !legacy_src_paths.is_empty() {
        for legacy in legacy_src_paths {
            findings.push(BoundaryFinding {
                category: "LegacyBoundary".into(),
                path: legacy,
                message: "Legacy src/ entry cannot be modified alongside app_ui_windows/ in the same PR.".into(),
            });
        }
    }

    BoundaryReport {
        passed: findings.is_empty(),
        checked_count: paths.len(),
        findings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_clean_app_ui_and_core_diff() {
        let report = check_diff_paths(&[
            "core/release_gate/pr_boundary_check.rs".into(),
            "app_ui_windows/src/App.tsx".into(),
            "local_paths/release_gates/.gitkeep".into(),
        ]);
        assert!(report.passed, "{:?}", report.findings);
    }

    #[test]
    fn flags_legacy_src_alongside_app_ui_windows() {
        let report = check_diff_paths(&[
            "src/App.tsx".into(),
            "app_ui_windows/src/App.tsx".into(),
        ]);
        assert!(!report.passed);
        assert!(report
            .findings
            .iter()
            .any(|f| f.category == "LegacyBoundary" && f.path == "src/App.tsx"));
    }

    #[test]
    fn flags_env_key_and_token_files() {
        let report = check_diff_paths(&[
            ".env.local".into(),
            "app_ui_windows/secrets/signing.key".into(),
            "config/api_token.json".into(),
        ]);
        assert!(!report.passed);
        assert_eq!(report.findings.len(), 3);
        assert!(report
            .findings
            .iter()
            .all(|f| f.category == "SensitiveFile"));
    }

    #[test]
    fn enforces_path_guard_on_local_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let guard = PathGuard::new(root, None);
        let report = check_diff_paths_with_guard(
            &[
                "local_paths/restricted_vault/secret.txt".into(),
                "local_paths/release_gates/internal_report.json".into(),
            ],
            &guard,
        );
        assert!(!report.passed);
        // Both are blocked as restricted; `secret.txt` is also flagged by name.
        let restricted = report
            .findings
            .iter()
            .filter(|f| f.category == "RestrictedPath")
            .count();
        assert_eq!(restricted, 2, "{:?}", report.findings);
    }
}
