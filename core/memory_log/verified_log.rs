//! Append-only dataset of verified work. Only a `Passed` report whose tests ran
//! reaches `memory/verified_dataset.jsonl`; failures go to `memory/rejected.jsonl`.
//! Records that look like they hold a secret or an email are dropped, not
//! rewritten, because editing verified code would make it unverified.

use crate::hindi_locale::{detect_locale, ReplyLocale};
use crate::path_guard::PathGuard;
use crate::redactor::contains_sensitive_data;
use crate::verify_pipeline::{Verdict, VerifyReport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Mutex;

static LOG_LOCK: Mutex<()> = Mutex::new(());
const MAX_FIELD: usize = 64 * 1024;
pub const VERIFIED_PATH: &str = "memory/verified_dataset.jsonl";
pub const REJECTED_PATH: &str = "memory/rejected.jsonl";
const VERIFIED_IDS: &str = "memory/verified_dataset.ids";
const REJECTED_IDS: &str = "memory/rejected.ids";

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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetStats {
    pub verified_total: usize,
    pub rejected_total: usize,
    pub train_count: usize,
    pub val_count: usize,
    pub by_language: BTreeMap<String, usize>,
    pub by_human_lang: BTreeMap<String, usize>,
    pub malformed_lines: usize,
}

fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

fn id_exists_streaming(ids_path: &Path, jsonl_path: &Path, target_id: &str) -> Result<bool, String> {
    if ids_path.is_file() {
        let file = std::fs::File::open(ids_path).map_err(|e| e.to_string())?;
        for line in BufReader::new(file).lines() {
            let line = line.map_err(|e| e.to_string())?;
            if line.trim() == target_id {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let file = match std::fs::File::open(jsonl_path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|e| e.to_string())?;
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if v["id"].as_str() == Some(target_id) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn needs_leading_newline(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::{Read, Seek, SeekFrom};
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if meta.len() == 0 {
        return false;
    }
    if file.seek(SeekFrom::End(-1)).is_err() {
        return false;
    }
    let mut byte = [0u8; 1];
    file.read_exact(&mut byte).is_ok() && byte[0] != b'\n'
}

pub fn record(
    guard: &PathGuard,
    root: &Path,
    entry: &Trajectory<'_>,
    report: &VerifyReport,
) -> Result<Logged, String> {
    let (path, ids_rel, errors) = match &report.verdict {
        Verdict::Passed if !report.checks.contains(&"test") => {
            return Ok(Logged::Skipped("no tests ran"))
        }
        Verdict::Passed if report.content == entry.before_code => {
            return Ok(Logged::Skipped("nothing changed"))
        }
        Verdict::Passed => (VERIFIED_PATH, VERIFIED_IDS, Vec::new()),
        Verdict::Failed(errors) => (REJECTED_PATH, REJECTED_IDS, errors.clone()),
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
    if fields
        .iter()
        .any(|f| contains_sensitive_data(f, guard.restricted_paths(), root, true))
    {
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
    let ids_target = guard.validate(&root.join(ids_rel))?;
    if id_exists_streaming(&ids_target, &target, &id)? {
        return Ok(Logged::Duplicate);
    }
    std::fs::create_dir_all(target.parent().ok_or("No memory directory.")?)
        .map_err(|e| e.to_string())?;
    let gap = if needs_leading_newline(&target) { "\n" } else { "" };
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&target)
        .map_err(|e| e.to_string())?;
    // A half-written earlier line must not swallow this record.
    file.write_all(format!("{gap}{line}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    if let Ok(mut ids_file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ids_target)
    {
        let _ = ids_file.write_all(format!("{id}\n").as_bytes());
    }
    Ok(if errors.is_empty() {
        Logged::Verified
    } else {
        Logged::Rejected
    })
}

/// Computes quality metrics over `memory/verified_dataset.jsonl` and `memory/rejected.jsonl`
/// using streaming reads to stay within the low-RAM budget.
pub fn dataset_stats(root: &Path) -> DatasetStats {
    let mut stats = DatasetStats::default();
    if let Ok(file) = std::fs::File::open(root.join(VERIFIED_PATH)) {
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(&line) {
                Ok(v) => {
                    stats.verified_total += 1;
                    match v["split"].as_str() {
                        Some("val") => stats.val_count += 1,
                        _ => stats.train_count += 1,
                    }
                    if let Some(lang) = v["language"].as_str() {
                        *stats.by_language.entry(lang.to_owned()).or_insert(0) += 1;
                    }
                    if let Some(hl) = v["human_lang"].as_str() {
                        *stats.by_human_lang.entry(hl.to_owned()).or_insert(0) += 1;
                    }
                }
                Err(_) => stats.malformed_lines += 1,
            }
        }
    }
    if let Ok(file) = std::fs::File::open(root.join(REJECTED_PATH)) {
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            if serde_json::from_str::<Value>(&line).is_ok() {
                stats.rejected_total += 1;
            } else {
                stats.malformed_lines += 1;
            }
        }
    }
    stats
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
        assert!(matches!(
            log("z2", Verdict::Passed, "let k = \"AKIAIOSFODNN7EXAMPLE\";"),
            Logged::Skipped(_)
        ));
        let verified = std::fs::read_to_string(root.join(VERIFIED_PATH)).unwrap();
        assert_eq!(verified.lines().count(), 1);
        let row: Value = serde_json::from_str(verified.trim()).unwrap();
        assert_eq!(row["test_status"], "pass");
        assert!(!verified.contains("hunter2222"));

        let stats = dataset_stats(&root);
        assert_eq!(stats.verified_total, 1);
        assert_eq!(stats.rejected_total, 1);
        assert_eq!(stats.by_language.get("rust"), Some(&1));
        assert_eq!(stats.by_human_lang.get("hinglish"), Some(&1));
    }
}
