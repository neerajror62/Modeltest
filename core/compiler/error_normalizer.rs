use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedError {
    pub file: String,
    pub row: usize,
    pub code: String,
    pub severity: String,
    pub lang: String,
    pub message: String,
}

/// Normalizes tsc, rustc, kotlinc, and g++/clang diagnostic lines into uniform JSON structs.
pub fn normalize_diagnostics(raw_output: &str, lang: &str) -> Vec<NormalizedError> {
    let mut out = Vec::new();
    let ts_re = Regex::new(r"^(.+?)\((\d+),\d+\):\s*(error|warning)\s+(TS\d+):\s*(.+)$").ok();
    let gen_re = Regex::new(r"^([^:\s]+):(\d+)(?::\d+)?:\s*(error|warning)(?:\[([^\]]+)\])?:\s*(.+)$").ok();

    for line in raw_output.lines() {
        if let Some(re) = &ts_re {
            if let Some(cap) = re.captures(line) {
                out.push(NormalizedError {
                    file: cap[1].trim().into(),
                    row: cap[2].parse().unwrap_or(0),
                    severity: cap[3].to_lowercase(),
                    code: cap[4].into(),
                    lang: lang.into(),
                    message: cap[5].trim().into(),
                });
                continue;
            }
        }
        if let Some(cap) = gen_re.as_ref().and_then(|re| re.captures(line)) {
            out.push(NormalizedError {
                file: cap[1].trim().into(),
                row: cap[2].parse().unwrap_or(0),
                severity: cap[3].to_lowercase(),
                code: cap.get(4).map(|m| m.as_str()).unwrap_or("DIAG").into(),
                lang: lang.into(),
                message: cap[5].trim().into(),
            });
        }
    }
    out
}
