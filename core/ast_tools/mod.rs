//! Read-only wrapper around the `ast-grep` CLI (`outline`, `run`, `scan`).
//! Nothing here writes to source files: `rewrite` only returns a preview.
//! `ast-grep` is never downloaded; if it is missing, callers get `Unavailable`.

use crate::path_guard::PathGuard;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
const MAX_STDERR: u64 = 4 * 1024;
const MAX_SOURCE: u64 = 512 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum AstError {
    Unavailable,
    PathBlocked,
    TimedOut,
    Failed(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Symbol {
    pub kind: String,
    pub name: String,
    pub signature: String,
    pub line: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub rule: String,
    pub severity: String,
    pub message: String,
    pub line: u64,
}

#[derive(Debug)]
pub struct Preview {
    pub matches: usize,
    pub new_content: String,
}

pub struct AstTools {
    binary: PathBuf,
    timeout: Duration,
}

impl Default for AstTools {
    fn default() -> Self {
        Self::new("ast-grep")
    }
}

impl AstTools {
    pub fn new(binary: impl Into<PathBuf>) -> Self {
        Self {
            binary: binary.into(),
            timeout: Duration::from_secs(20),
        }
    }

    /// Checks whether the configured `ast-grep` binary can be launched.
    pub fn is_available(&self) -> bool {
        let Ok(cwd) = tempfile::tempdir() else {
            return false;
        };
        Command::new(&self.binary)
            .arg("--version")
            .current_dir(cwd.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn exec(&self, args: &[String]) -> Result<Vec<Value>, AstError> {
        // A neutral directory, so a workspace `sgconfig.yml` cannot load
        // native grammar libraries into the process.
        let cwd = tempfile::tempdir().map_err(|e| AstError::Failed(e.to_string()))?;
        let mut child = Command::new(&self.binary)
            .args(args)
            .current_dir(cwd.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| AstError::Unavailable)?;
        let stdout = child.stdout.take().ok_or(AstError::Unavailable)?;
        let stderr = child.stderr.take().ok_or(AstError::Unavailable)?;
        let out_reader = std::thread::spawn(move || {
            let mut out = String::new();
            let _ = stdout.take(MAX_OUTPUT).read_to_string(&mut out);
            out
        });
        let err_reader = std::thread::spawn(move || {
            let mut err = String::new();
            let _ = stderr.take(MAX_STDERR).read_to_string(&mut err);
            err
        });
        let started = Instant::now();
        while child
            .try_wait()
            .map_err(|e| AstError::Failed(e.to_string()))?
            .is_none()
        {
            if started.elapsed() > self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                // Wait briefly for closed pipes to flush so threads don't accumulate.
                let grace = Instant::now();
                while (!out_reader.is_finished() || !err_reader.is_finished())
                    && grace.elapsed() < Duration::from_millis(250)
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                if out_reader.is_finished() {
                    let _ = out_reader.join();
                }
                if err_reader.is_finished() {
                    let _ = err_reader.join();
                }
                return Err(AstError::TimedOut);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Exit code 1 also means "no match" or "errors found": trust the JSON.
        let out = out_reader.join().unwrap_or_default();
        let err = err_reader.join().unwrap_or_default();
        serde_json::from_str(out.trim()).map_err(|_| {
            let detail = err.trim();
            if detail.is_empty() {
                AstError::Failed("ast-grep returned no JSON (bad pattern or rule?)".into())
            } else {
                let short: String = detail.chars().take(240).collect();
                AstError::Failed(format!("ast-grep returned no JSON: {short}"))
            }
        })
    }

    fn checked(guard: &PathGuard, file: &Path) -> Result<String, AstError> {
        let path = guard.validate(file).map_err(|_| AstError::PathBlocked)?;
        let meta = std::fs::metadata(&path).map_err(|_| AstError::PathBlocked)?;
        if !meta.is_file() || meta.len() > MAX_SOURCE {
            return Err(AstError::PathBlocked);
        }
        Ok(path.to_string_lossy().into_owned())
    }

    pub fn outline(&self, guard: &PathGuard, file: &Path) -> Result<Vec<Symbol>, AstError> {
        let file = Self::checked(guard, file)?;
        let out = self.exec(&["outline".into(), "--json=compact".into(), file])?;
        Ok(out
            .iter()
            .filter_map(|f| f["items"].as_array())
            .flatten()
            .map(|item| Symbol {
                kind: text(&item["symbolType"]),
                name: text(&item["name"]),
                signature: text(&item["signature"]),
                line: line(item),
            })
            .collect())
    }

    /// Structural search and replace, returned as a preview.
    pub fn rewrite(
        &self,
        guard: &PathGuard,
        file: &Path,
        language: &str,
        pattern: &str,
        replacement: &str,
    ) -> Result<Preview, AstError> {
        let file = Self::checked(guard, file)?;
        let mut content = std::fs::read(&file).map_err(|e| AstError::Failed(e.to_string()))?;
        let out = self.exec(&[
            "run".into(),
            format!("--pattern={pattern}"),
            format!("--rewrite={replacement}"),
            format!("--lang={language}"),
            "--json=compact".into(),
            file,
        ])?;
        let mut edits: Vec<(usize, usize, &str)> = out
            .iter()
            .filter_map(|m| {
                Some((
                    m["replacementOffsets"]["start"].as_u64()? as usize,
                    m["replacementOffsets"]["end"].as_u64()? as usize,
                    m["replacement"].as_str()?,
                ))
            })
            .collect();
        // Apply from the end so earlier offsets stay valid; refuse overlaps.
        edits.sort_by(|a, b| b.0.cmp(&a.0));
        let mut limit = content.len();
        for (start, end, new) in &edits {
            if start > end || *end > limit {
                return Err(AstError::Failed("overlapping or stale matches".into()));
            }
            content.splice(*start..*end, new.bytes());
            limit = *start;
        }
        Ok(Preview {
            matches: edits.len(),
            new_content: String::from_utf8(content)
                .map_err(|_| AstError::Failed("file is not UTF-8".into()))?,
        })
    }

    pub fn scan(
        &self,
        guard: &PathGuard,
        file: &Path,
        rule_file: &Path,
    ) -> Result<Vec<Diagnostic>, AstError> {
        let file = Self::checked(guard, file)?;
        let rule = Self::checked(guard, rule_file)?;
        let out = self.exec(&[
            "scan".into(),
            format!("--rule={rule}"),
            "--json=compact".into(),
            file,
        ])?;
        Ok(out
            .iter()
            .map(|d| Diagnostic {
                rule: text(&d["ruleId"]),
                severity: text(&d["severity"]),
                message: text(&d["message"]),
                line: line(d),
            })
            .collect())
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

/// ast-grep lines are zero-based.
fn line(v: &Value) -> u64 {
    v["range"]["start"]["line"].as_u64().unwrap_or(0) + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "// नमस्ते\npub fn add(a: i32) -> i32 { a }\nfn f() { x.unwrap(); y.unwrap(); }\n";

    fn fixture() -> (tempfile::TempDir, PathGuard, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let file = root.join("s.rs");
        std::fs::write(&file, SOURCE).unwrap();
        (dir, PathGuard::new(root, None), file)
    }

    #[test]
    fn missing_binary_and_outside_paths_are_reported() {
        let (_dir, guard, file) = fixture();
        let tools = AstTools::new("no-such-ast-grep");
        assert!(!tools.is_available());
        assert_eq!(tools.outline(&guard, &file), Err(AstError::Unavailable));
        assert_eq!(
            tools.outline(&guard, Path::new("/etc/hostname")),
            Err(AstError::PathBlocked)
        );
    }

    #[test]
    fn outline_rewrite_preview_and_scan() {
        let tools = AstTools::default();
        if !tools.is_available() {
            return eprintln!("SKIPPED: ast-grep not installed");
        }
        let (dir, guard, file) = fixture();
        let symbols = tools.outline(&guard, &file).unwrap();
        assert!(symbols.iter().any(|s| s.name == "add" && s.line == 2));

        let preview = tools
            .rewrite(&guard, &file, "rust", "$A.unwrap()", "$A?")
            .unwrap();
        assert_eq!(preview.matches, 2);
        assert!(preview.new_content.contains("x?; y?;"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SOURCE);

        let rule = dir.path().join("rule.yml");
        std::fs::write(&rule, "id: no-unwrap\nlanguage: rust\nseverity: error\nmessage: avoid unwrap\nrule:\n  pattern: $A.unwrap()\n").unwrap();
        let found = tools.scan(&guard, &file, &rule).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].rule.as_str(), found[0].line), ("no-unwrap", 3));
    }
}
