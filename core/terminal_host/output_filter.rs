//! Phase 21 — Redacts secrets, bearer tokens, ANSI control codes, and restricted paths
//! from background terminal output before it crosses the Tauri bridge.

use crate::redactor::redact_text;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilteredTerminalOutput {
    pub text: String,
    pub redaction_count: usize,
    pub truncated: bool,
}

/// Strips ANSI escape sequences (CSI/OSC) so the VS-Code terminal view renders clean plain text.
pub fn strip_ansi_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if let Some(&next) = chars.peek() {
                if next == '[' {
                    let _ = chars.next();
                    while let Some(ctrl) = chars.next() {
                        if ('@'..='~').contains(&ctrl) {
                            break;
                        }
                    }
                    continue;
                }
                if next == ']' {
                    let _ = chars.next();
                    while let Some(ctrl) = chars.next() {
                        if ctrl == '\x07' {
                            break;
                        }
                        if ctrl == '\x1b' && chars.peek() == Some(&'\\') {
                            let _ = chars.next();
                            break;
                        }
                    }
                    continue;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Filters terminal stdout/stderr: strips ANSI codes, redacts secrets & restricted paths,
/// and enforces a bounded UTF-8-safe byte ceiling.
pub fn filter_terminal_output(
    raw: &str,
    restricted_paths: &[String],
    workspace_root: &Path,
    max_bytes: usize,
) -> FilteredTerminalOutput {
    let clean_ansi = strip_ansi_sequences(raw);
    let mut all_restricted = restricted_paths.to_vec();
    // Always scrub isolated internal folders from terminal output.
    for isolated in [
        "local_paths/terminals",
        "local_paths/quarantine",
        "local_paths/models/weights_meta",
    ] {
        all_restricted.push(isolated.to_string());
    }

    let result = redact_text(&clean_ansi, &all_restricted, workspace_root);
    let cap = if max_bytes == 0 {
        DEFAULT_MAX_OUTPUT_BYTES
    } else {
        max_bytes
    };

    if result.redacted.len() <= cap {
        return FilteredTerminalOutput {
            text: result.redacted,
            redaction_count: result.redaction_count,
            truncated: false,
        };
    }

    let mut cut = cap;
    while cut > 0 && !result.redacted.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut clipped = result.redacted[..cut].to_string();
    clipped.push_str("\n[output truncated]");
    FilteredTerminalOutput {
        text: clipped,
        redaction_count: result.redaction_count,
        truncated: true,
    }
}
