//! Append-only dataset of verified work. Only a `Passed` report whose tests ran
//! reaches `memory/verified_dataset.jsonl`; failures go to `memory/rejected.jsonl`.
//! Records that look like they hold a secret or an email are dropped, not
//! rewritten, because editing verified code would make it unverified.

use crate::hindi_locale::{detect_locale, ReplyLocale};
use crate::path_guard::PathGuard;
use crate::redactor::redact_text;
use crate::verify_pipeline::{Verdict, VerifyReport};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

static LOG_LOCK: Mutex<()> = Mutex::new(());
const MAX_FIELD: usize = 64 * 1024;
const VERIFIED: &str = "memory/verified_dataset.jsonl";
const REJECTED: &str = "memory/rejected.jsonl";

pub struct Trajectory<'a> {
    pub prompt: &'a str,
    pub language: &'a str,
    pub before_code: &'a str,
    pub rule_or_patch: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Logged {
    Verified,
    Rejected,
    Duplicate,
    Skipped(&'static str),
}

fn looks_sensitive(guard: &PathGuard, root: &Path, text: &str) -> bool {
    const EXTRA: &str = concat!(
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
        r"|\bAKIA[0-9A-Z]{16}\b",
        // allows a type between the name and the value: `password: &str = ".."`
        r#"|(?i:password|passwd|secret|token|api_?key)[^\n]{0,40}?[:=]\s*["'][^"']{6,}["']"#,
        r"|\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b",
    );
    redact_text(text, guard.restricted_paths(), root).redaction_count > 0
        || Regex::new(EXTRA).map_or(true, |re| re.is_match(text))
}

fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

pub fn record(
    guard: &PathGuard,
    root: &Path,
    entry: &Trajectory<'_>,
    report: &VerifyReport,
) -> Result<Logged, String> {
    let (path, errors) = match &report.verdict {
        Verdict::Passed if !report.checks.contains(&"test") => {
            return Ok(Logged::Skipped("no tests ran"))
        }
        Verdict::Passed if report.content == entry.before_code => {
            return Ok(Logged::Skipped("nothing changed"))
        }
        Verdict::Passed => (VERIFIED, Vec::new()),
        Verdict::Failed(errors) => (REJECTED, errors.clone()),
        Verdict::Unverified(_) => return Ok(Logged::Skipped("unverified")),
    };
    let fields = [
        entry.prompt,
        entry.before_code,
        entry.rule_or_patch,
        &report.content,
        &errors.join("\n"),
    ];
    if fields.iter().any(|f| f.len() > MAX_FIELD) {
        return Ok(Logged::Skipped("too large"));
    }
    if fields.iter().any(|f| looks_sensitive(guard, root, f)) {
        return Ok(Logged::Skipped("possible secret or personal data"));
    }

    let id = hash(&[entry.prompt, entry.language, entry.before_code, &report.content]);
    // Split by task, so attempts at one task never land in both splits.
    let task = hash(&[entry.prompt, entry.language, entry.before_code]);
    let split = if u8::from_str_radix(&task[..2], 16).unwrap_or(0) < 26 {
        "val"
    } else {
        "train"
    };
    let human_lang = match detect_locale(entry.prompt) {
        ReplyLocale::HindiDevanagari => "hi",
        ReplyLocale::Hinglish => "hinglish",
        ReplyLocale::English => "en_or_other",
    };
    let line = json!({
        "id": id,
        "prompt": entry.prompt,
        "language": entry.language,
        "human_lang": human_lang,
        "before_code": entry.before_code,
        "ast_rule_or_patch": entry.rule_or_patch,
        "after_code": report.content,
        "test_status": if errors.is_empty() { "pass" } else { "fail" },
        "errors": errors,
        "checks": report.checks,
        "split": split,
    });

    let _lock = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let target = guard.validate(&root.join(path))?;
    let existing = match std::fs::read_to_string(&target) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let duplicate = existing
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .any(|v| v["id"] == line["id"]);
    if duplicate {
        return Ok(Logged::Duplicate);
    }
    std::fs::create_dir_all(target.parent().ok_or("No memory directory.")?)
        .map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&target)
        .map_err(|e| e.to_string())?;
    // A half-written earlier line must not swallow this record.
    let gap = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    file.write_all(format!("{gap}{line}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(if errors.is_empty() {
        Logged::Verified
    } else {
        Logged::Rejected
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(verdict: Verdict, content: &str) -> VerifyReport {
        VerifyReport {
            verdict,
            content: content.into(),
            attempts: 1,
            checks: vec!["check", "test"],
        }
    }

    fn entry(prompt: &str) -> Trajectory<'_> {
        Trajectory {
            prompt,
            language: "rust",
            before_code: "fn a() {}",
            rule_or_patch: "rename",
        }
    }

    #[test]
    fn only_verified_clean_unique_work_is_logged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let guard = PathGuard::new(root.clone(), None);
        let log = |prompt: &str, verdict, content: &str| {
            record(&guard, &root, &entry(prompt), &report(verdict, content)).unwrap()
        };
        let hindi = "isko rename karo";
        assert_eq!(log(hindi, Verdict::Passed, "fn b() {}"), Logged::Verified);
        assert_eq!(log(hindi, Verdict::Passed, "fn b() {}"), Logged::Duplicate);
        assert_eq!(
            log("x", Verdict::Failed(vec!["error[E0425]".into()]), "fn c() {}"),
            Logged::Rejected
        );
        assert!(matches!(
            log("y", Verdict::Unverified("no tool".into()), "fn d() {}"),
            Logged::Skipped(_)
        ));
        assert!(matches!(
            log("z", Verdict::Passed, "const password: &str = \"hunter2222\";"),
            Logged::Skipped(_)
        ));
        let verified = std::fs::read_to_string(root.join(VERIFIED)).unwrap();
        assert_eq!(verified.lines().count(), 1);
        let row: Value = serde_json::from_str(verified.trim()).unwrap();
        assert_eq!(row["test_status"], "pass");
        assert!(!verified.contains("hunter2222"));
    }
}
