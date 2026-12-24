use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

use crate::token_budgeter::{estimate_tokens, truncate_to_budget};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextSnippet {
    pub source: String,
    pub path: String,
    pub lines: Option<String>,
    pub version_pin: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssembledContext {
    pub max_tokens: usize,
    pub used_tokens: usize,
    pub deduplicated_count: usize,
    pub rendered_prompt: String,
}

/// Deterministic 5-slice context assembler with deduplication and provenance headers.
pub fn assemble_context(
    max_tokens: usize,
    slots: [(&str, usize, Vec<ContextSnippet>); 5],
) -> AssembledContext {
    let mut seen: HashSet<String> = HashSet::new();
    let mut used_total = 0usize;
    let mut dedup = 0usize;
    let mut sections = Vec::new();

    for (name, pct, items) in slots {
        let slot_cap = ((max_tokens * pct) / 100).max(32);
        let mut remaining = slot_cap.min(max_tokens.saturating_sub(used_total));
        let mut blocks = Vec::new();

        for item in items {
            let mut hasher = Sha256::new();
            hasher.update(item.content.trim().as_bytes());
            let hash = hex::encode(hasher.finalize());
            if !seen.insert(hash) {
                dedup += 1;
                continue;
            }
            if remaining <= 8 {
                break;
            }
            let lines_part = item
                .lines
                .as_ref()
                .map(|l| format!(" | lines: {l}"))
                .unwrap_or_default();
            let header = format!(
                "[source: {} | path: {}{} | version_pin: {}]",
                item.source, item.path, lines_part, item.version_pin
            );
            let h_tok = estimate_tokens(&header);
            let fitted = truncate_to_budget(&item.content, remaining.saturating_sub(h_tok));
            let b_tok = h_tok + estimate_tokens(&fitted);
            used_total += b_tok;
            remaining = remaining.saturating_sub(b_tok);
            blocks.push(format!("{header}\n{fitted}"));
        }

        if !blocks.is_empty() {
            sections.push(format!("=== {name} ===\n{}", blocks.join("\n\n")));
        }
    }

    AssembledContext {
        max_tokens,
        used_tokens: used_total,
        deduplicated_count: dedup,
        rendered_prompt: sections.join("\n\n"),
    }
}
