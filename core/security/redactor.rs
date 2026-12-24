use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::path_guard::resolve_canonical;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedactionResult {
    pub redacted: String,
    pub redaction_count: usize,
    pub categories: Vec<String>,
}

/// Strips API secrets, bearer tokens, and restricted filesystem paths from
/// logs, stdout/stderr, audit records, and external AI pre-check prompts.
pub fn redact_text(input: &str, restricted_paths: &[String], workspace_root: &Path) -> RedactionResult {
    let mut out = input.to_string();
    let mut count = 0usize;
    let mut categories: Vec<String> = Vec::new();

    let patterns: &[(&str, &str, &str)] = &[
        ("secret_key", r"\b(sk-[A-Za-z0-9_-]{16,}|AIza[0-9A-Za-z_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,})\b", "[REDACTED_SECRET]"),
        ("bearer_token", r"(?i)Bearer\s+[A-Za-z0-9._~+/=-]{16,}", "Bearer [REDACTED_TOKEN]"),
        ("env_secret", r"(?i)\b(API_KEY|SECRET_KEY|ACCESS_TOKEN|PASSWORD|PRIVATE_KEY)\s*[:=]\s*['\"]?[^\s'\"]{6,}['\"]?", "$1=[REDACTED_SECRET]"),
    ];

    for (cat, pat, replacement) in patterns {
        if let Ok(re) = Regex::new(pat) {
            let matches = re.find_iter(&out).count();
            if matches > 0 {
                count += matches;
                categories.push((*cat).to_string());
                out = re.replace_all(&out, *replacement).into_owned();
            }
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
