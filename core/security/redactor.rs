use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;

use crate::path_guard::resolve_canonical;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactionResult {
    pub redacted: String,
    pub redaction_count: usize,
    pub categories: Vec<String>,
}

struct CompiledPattern {
    category: &'static str,
    regex: Regex,
    replacement: &'static str,
}

fn secret_patterns() -> &'static [CompiledPattern] {
    static PATTERNS: OnceLock<Vec<CompiledPattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let specs: &[(&'static str, &'static str, &'static str)] = &[
            (
                "private_key",
                r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
                "[REDACTED_PRIVATE_KEY]",
            ),
            (
                "secret_key",
                r"\b(sk-[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16})\b",
                "[REDACTED_SECRET]",
            ),
            (
                "jwt_token",
                r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b",
                "[REDACTED_JWT]",
            ),
            (
                "bearer_token",
                r"(?i)Bearer\s+[A-Za-z0-9._~+/=-]{16,}",
                "Bearer [REDACTED_TOKEN]",
            ),
            (
                "env_secret",
                r#"(?i)\b(API_?KEY|SECRET_?KEY|ACCESS_?TOKEN|AWS_SECRET_ACCESS_KEY|PASSWD|PASSWORD|SECRET|TOKEN|PRIVATE_?KEY)\s*[:=]\s*['"]?[^\s'"]{6,}['"]?"#,
                "$1=[REDACTED_SECRET]",
            ),
            (
                "typed_secret",
                r#"(?i)(?:password|passwd|secret|token|api_?key)[^\n]{0,40}?[:=]\s*["'][^"']{6,}["']"#,
                "[REDACTED_SECRET]",
            ),
        ];
        specs
            .iter()
            .filter_map(|(category, pat, replacement)| {
                Regex::new(pat).ok().map(|regex| CompiledPattern {
                    category,
                    regex,
                    replacement,
                })
            })
            .collect()
    })
}

fn email_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b").ok()
    })
    .as_ref()
}

/// Shared sensitivity check used by both log redaction and verified dataset gating.
/// When `include_email` is true, email addresses also count as sensitive personal data.
pub fn contains_sensitive_data(
    input: &str,
    restricted_paths: &[String],
    workspace_root: &Path,
    include_email: bool,
) -> bool {
    if secret_patterns().iter().any(|p| p.regex.is_match(input)) {
        return true;
    }
    if include_email && email_regex().is_none_or(|re| re.is_match(input)) {
        return true;
    }
    redact_text(input, restricted_paths, workspace_root).redaction_count > 0
}

/// Strips API secrets, bearer tokens, and restricted filesystem paths from
/// logs, stdout/stderr, audit records, and external AI pre-check prompts.
pub fn redact_text(input: &str, restricted_paths: &[String], workspace_root: &Path) -> RedactionResult {
    let mut out = input.to_string();
    let mut count = 0usize;
    let mut categories: Vec<String> = Vec::new();

    for pattern in secret_patterns() {
        let matches = pattern.regex.find_iter(&out).count();
        if matches > 0 {
            count += matches;
            if !categories.iter().any(|c| c == pattern.category) {
                categories.push(pattern.category.to_string());
            }
            out = pattern
                .regex
                .replace_all(&out, pattern.replacement)
                .into_owned();
        }
    }

    let mut variants: Vec<String> = Vec::new();
    for p in restricted_paths {
        let trimmed = p.trim();
        if trimmed.len() < 3 {
            continue;
        }
        variants.push(trimmed.to_string());
        variants.push(trimmed.replace('\\', "/"));
        variants.push(trimmed.replace('/', "\\"));
        let canon = resolve_canonical(trimmed, workspace_root);
        variants.push(canon.to_string_lossy().into_owned());
    }
    variants.sort_by_key(|v| std::cmp::Reverse(v.len()));
    variants.dedup();

    for v in variants {
        let escaped = regex::escape(&v);
        if let Ok(re) = Regex::new(&format!("(?i){escaped}")) {
            let matches = re.find_iter(&out).count();
            if matches > 0 {
                count += matches;
                if !categories.iter().any(|c| c == "restricted_path") {
                    categories.push("restricted_path".into());
                }
                out = re.replace_all(&out, "[REDACTED_PATH]").into_owned();
            }
        }
    }

    RedactionResult {
        redacted: out,
        redaction_count: count,
        categories,
    }
}
