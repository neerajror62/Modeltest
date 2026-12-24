//! Phase 16 — Strict parser for user-defined custom phase specifications.
//! Accepts ONLY `title`, `allowed_paths`, and `instructions` and rejects
//! empty values, unknown/unapproved fields, or overly broad paths.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomPhaseSpec {
    pub title: String,
    pub allowed_paths: Vec<String>,
    pub instructions: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpecError {
    InvalidJson(String),
    EmptyTitle,
    EmptyAllowedPaths,
    InvalidAllowedPath(String),
    EmptyInstructions,
}

fn is_broad_or_unsafe_pattern(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return true;
    }
    let norm = trimmed.replace('\\', "/").to_lowercase();
    if norm == "/" || norm == "*" || norm == "**" || norm == "." || norm == ".." {
        return true;
    }
    if norm.contains('*') || norm.contains('?') {
        return true;
    }
    // Reject bare drive roots like "c:" or "c:/"
    if norm.len() <= 3 && norm.ends_with(":/") || (norm.len() == 2 && norm.ends_with(':')) {
        return true;
    }
    false
}

/// Parses and validates a JSON user-defined phase spec.
/// Rejects unknown fields via `#[serde(deny_unknown_fields)]` so no unapproved scope leaks in.
pub fn parse_phase_spec(raw_json: &str) -> Result<CustomPhaseSpec, SpecError> {
    let spec: CustomPhaseSpec =
        serde_json::from_str(raw_json).map_err(|e| SpecError::InvalidJson(e.to_string()))?;

    let title = spec.title.trim().to_string();
    if title.is_empty() {
        return Err(SpecError::EmptyTitle);
    }

    if spec.allowed_paths.is_empty() {
        return Err(SpecError::EmptyAllowedPaths);
    }

    let mut clean_paths = Vec::with_capacity(spec.allowed_paths.len());
    for entry in &spec.allowed_paths {
        let p = entry.trim();
        if is_broad_or_unsafe_pattern(p) {
            return Err(SpecError::InvalidAllowedPath(
                "Each allowed path must be a specific non-wildcard path.".to_string(),
            ));
        }
        clean_paths.push(p.to_string());
    }

    let instructions = spec.instructions.trim().to_string();
    if instructions.is_empty() {
        return Err(SpecError::EmptyInstructions);
    }

    Ok(CustomPhaseSpec {
        title,
        allowed_paths: clean_paths,
        instructions,
    })
}
