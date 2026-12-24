//! Backend-only compiler adapter. Never deserialized from chat, HTTP, or desktop IPC.
use crate::backup_gate::BackupGate;
use crate::bracket_checker::check_brackets;
use crate::cmd_session::{CmdSessionRequest, CmdStopReason};
use crate::edit_plan::{checked_target, managed_workspace, read_text, DEFAULT_MAX_FILES, MAX_FILE_BYTES};
use crate::language_detector::detect_language_spec;
use crate::memory_ledger::MEMORY_DIR;
use crate::partition_pool::{PartitionPool, MAX_WATCHDOG_RETRIES};
use crate::patch_applier::apply_patch_range;
use crate::path_guard::{normalize_key, PathGuard};
use crate::redactor::redact_text;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub enum BuildTask<'a> {
    CargoCheck,
    KotlinCheck(&'a str),
    JavaCheck(&'a str),
    CppCheck(&'a str),
    TypeScriptCheck,
}

impl BuildTask<'_> {
    fn spec(
        &self,
    ) -> (
        &'static str,
        &'static str,
        &'static str,
        &'static [&'static str],
    ) {
        match self {
            Self::CargoCheck => (
                "rust",
                "cargo",
                "cargo",
                &["check", "--offline", "--locked", "-j", "1"],
            ),
            Self::KotlinCheck(_) => ("kotlin", "kotlin", "kotlinc", &["-J-Xmx256m"]),
            Self::JavaCheck(_) => ("java", "kotlin", "javac", &["-J-Xmx256m", "-proc:none"]),
            Self::CppCheck(_) => ("cpp", "cpp", "g++", &["-fsyntax-only"]),
            Self::TypeScriptCheck => (
                "typescript",
                "tsc",
                "tsc",
                &[
                    "--noEmit",
                    "--pretty",
                    "false",
                    "--project",
                    "tsconfig.json",
                    "--incremental",
                    "false",
                ],
            ),
        }
    }

    fn input(&self) -> (&str, &[&str]) {
        match self {
            Self::CargoCheck => ("Cargo.toml", &["toml"]),
            Self::KotlinCheck(source) => (source, &["kt"]),
            Self::JavaCheck(source) => (source, &["java"]),
            Self::CppCheck(source) => (source, &["cpp", "cc", "cxx"]),
            Self::TypeScriptCheck => ("tsconfig.json", &["json"]),
        }
    }
}

pub struct ScopedPatch<'a> {
    pub relative_file: &'a str,
    pub first_row: usize,
    pub last_row: usize,
    pub replacement: &'a str,
}

#[derive(Default)]
pub struct CompilerDriver {
    pool: PartitionPool,
}

fn within(parent: &Path, target: &Path) -> bool {
    target.starts_with(parent)
}

impl CompilerDriver {
    /// For trusted managed projects only. Cargo builds can execute project code.
    /// Hosts must authorize a build before handing it to this adapter.
    pub fn run_trusted_build(
        &mut self,
        guard: &PathGuard,
        root: &Path,
        workspace: &str,
        task: BuildTask<'_>,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), &'static str> {
        let cwd = workspace_path(guard, root, workspace)?;
        let (language, rulebook, binary, args) = task.spec();
        let pre = PartitionPool::pre_compile_check(guard, &cwd, language, 1);
        if !pre.passed {
            return Err("Workspace build directory failed pre-compile checks.");
        }
        let (input, extensions) = task.input();
        let source = scoped_file(guard, &cwd, input)?;
        if !source
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| extensions.contains(&ext))
        {
            return Err("Unsupported project file for this tool.");
        }
        let mut args: Vec<String> = args.iter().map(|s| (*s).into()).collect();
        let staging = if matches!(task, BuildTask::JavaCheck(_) | BuildTask::KotlinCheck(_)) {
            let work_dir = tempfile::Builder::new()
                .prefix(".winengine-check-")
                .tempdir_in(&cwd)
                .map_err(|_| "Could not stage compiler output.")?;
            let output = work_dir
                .path()
                .join(if matches!(task, BuildTask::KotlinCheck(_)) {
                    "check.jar"
                } else {
                    "."
                });
            if !guard.check_path(&output.to_string_lossy()).allowed {
                return Err("Compiler output directory is restricted.");
            }
            args.extend(["-d".into(), output.to_string_lossy().into_owned()]);
            Some(work_dir)
        } else {
            None
        };
        if matches!(
            task,
            BuildTask::JavaCheck(_) | BuildTask::KotlinCheck(_) | BuildTask::CppCheck(_)
        ) {
            args.push(source.to_string_lossy().into_owned());
        }
        let lease = self.pool.mount(language, &cwd.to_string_lossy(), rulebook);
        let report = crate::watchdog::run_hidden_build(
            guard,
            root,
            CmdSessionRequest {
                binary: binary.into(),
                args,
                cwd: lease.mount_dir,
                timeout_ms: 15_000,
            },
            cancel,
        );
        self.pool.release(&lease.lease_id);
        drop(staging);
        if report.ok {
            Ok(())
        } else {
            Err("The project check did not complete successfully.")
        }
    }

    /// Patches only a confirmed file inside the managed workspace through BackupGate.
    pub fn apply_confirmed_patch(
        &self,
        guard: &PathGuard,
        root: &Path,
        workspace: &str,
        backup: &BackupGate,
        patch: ScopedPatch<'_>,
        attempt: u8,
        confirmed: bool,
    ) -> Result<(), &'static str> {
        if !confirmed {
            return Err("Confirm the file change first.");
        }
        let cwd = workspace_path(guard, root, workspace)?;
        let file = scoped_file(guard, &cwd, patch.relative_file)?;
        let file = file
            .strip_prefix(
                root.canonicalize()
                    .map_err(|_| "Managed workspace unavailable.")?,
            )
            .map_err(|_| "File is outside the active project.")?;
        apply_patch_range(
            guard,
            backup,
            &file.to_string_lossy(),
            patch.first_row,
            patch.last_row,
            patch.replacement,
            attempt,
            MAX_WATCHDOG_RETRIES,
            true,
        )
        .map(|_| ())
        .map_err(|_| "Could not apply the file change.")
    }
}

fn scoped_file(guard: &PathGuard, cwd: &Path, requested: &str) -> Result<PathBuf, &'static str> {
    let candidate = Path::new(requested);
    if requested.is_empty()
        || !candidate
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err("File is outside the active project.");
    }
    let check = guard.check_path(&cwd.join(candidate).to_string_lossy());
    let file = PathBuf::from(check.canonical_path);
    if !check.allowed || !within(cwd, &file) || !file.is_file() {
        return Err("File is outside the active project.");
    }
    Ok(file)
}

fn workspace_path(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
) -> Result<PathBuf, &'static str> {
    if workspace.is_empty()
        || workspace.len() > 64
        || !workspace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err("Invalid managed workspace.");
    }
    let requested = format!("local_paths/workspaces/{workspace}");
    let check = guard.check_path(&requested);
    let root = root
        .canonicalize()
        .map_err(|_| "Managed workspace unavailable.")?;
    let actual = PathBuf::from(check.canonical_path);
    let expected = root.join(requested);
    let memory = root.join(MEMORY_DIR);
    let plans = root.join(crate::edit_plan::PLAN_DIR);
    if !check.allowed
        || normalize_key(&actual.to_string_lossy()) != normalize_key(&expected.to_string_lossy())
        || within(&memory, &actual)
        || within(&actual, &memory)
        || within(&plans, &actual)
        || within(&actual, &plans)
        || !actual.is_dir()
    {
        return Err("Managed workspace unavailable.");
    }
    Ok(actual)
}

/// Backend-only result. Messages are generated and redacted here, not copied raw from tool output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchCheckStatus {
    Passed,
    Failed,
    TimedOut,
    Cancelled,
    Unsupported,
    Unavailable,
}

#[derive(Debug, Clone)]
pub struct BatchDiagnostic {
    pub relative_path: String,
    pub status: BatchCheckStatus,
    pub line: Option<u32>,
    pub coding_rules: Vec<String>,
    pub summary: String,
}

fn strip_hash_or_sql_comments(source: &str, line_comment: &str) -> String {
    source
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with(line_comment) {
                ""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn verify_in_process_syntax(
    file: &Path,
    language: &str,
) -> (BatchCheckStatus, Option<u32>, String) {
    let Ok(text) = read_text(file, MAX_FILE_BYTES) else {
        return (
            BatchCheckStatus::Unavailable,
            None,
            "Could not read file as bounded UTF-8 text.".to_owned(),
        );
    };
    if text.contains('\0') {
        return (
            BatchCheckStatus::Failed,
            None,
            "Binary or NUL bytes are not allowed in workspace text/source files.".to_owned(),
        );
    }

    match language {
        "json" => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(_) => (BatchCheckStatus::Passed, None, "Valid JSON syntax.".to_owned()),
            Err(err) => {
                let line = u32::try_from(err.line()).ok().filter(|&l| l > 0);
                (
                    BatchCheckStatus::Failed,
                    line,
                    "Invalid JSON syntax.".to_owned(),
                )
            }
        },
        "markdown" | "txt" => (
            BatchCheckStatus::Passed,
            None,
            "Valid UTF-8 workspace document.".to_owned(),
        ),
        "python" | "toml" | "yaml" | "shell" => {
            let cleaned = strip_hash_or_sql_comments(&text, "#");
            let balance = check_brackets(&cleaned);
            if balance.balanced {
                (
                    BatchCheckStatus::Passed,
                    None,
                    format!("Balanced {language} syntax check passed."),
                )
            } else {
                let line = balance
                    .issues
                    .first()
                    .and_then(|i| u32::try_from(i.line).ok())
                    .filter(|&l| l > 0);
                (
                    BatchCheckStatus::Failed,
                    line,
                    format!("Unbalanced brackets or delimiters in {language} file."),
                )
            }
        }
        "sql" => {
            let cleaned = strip_hash_or_sql_comments(&text, "--");
            let balance = check_brackets(&cleaned);
            if balance.balanced {
                (
                    BatchCheckStatus::Passed,
                    None,
                    "Balanced SQL syntax check passed.".to_owned(),
                )
            } else {
                let line = balance
                    .issues
                    .first()
                    .and_then(|i| u32::try_from(i.line).ok())
                    .filter(|&l| l > 0);
                (
                    BatchCheckStatus::Failed,
                    line,
                    "Unbalanced SQL parentheses or quotes.".to_owned(),
                )
            }
        }
        "go" | "css" | "html" | "xml" => {
            let balance = check_brackets(&text);
            if !balance.balanced {
                let line = balance
                    .issues
                    .first()
                    .and_then(|i| u32::try_from(i.line).ok())
                    .filter(|&l| l > 0);
                return (
                    BatchCheckStatus::Failed,
                    line,
                    format!("Unbalanced delimiters in {language} file."),
                );
            }
            if matches!(language, "xml" | "html")
                && text.matches('<').count() != text.matches('>').count()
            {
                return (
                    BatchCheckStatus::Failed,
                    None,
                    format!("Mismatched angle brackets in {language} file."),
                );
            }
            (
                BatchCheckStatus::Passed,
                None,
                format!("Valid {language} syntax structure."),
            )
        }
        _ => (
            BatchCheckStatus::Unsupported,
            None,
            "No local verifier configured for this file type.".to_owned(),
        ),
    }
}

fn clean_summary(raw: &str, guard: &PathGuard, root: &Path) -> String {
    let redacted = redact_text(raw, guard.restricted_paths(), root).redacted;
    redacted
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn summarize_status(status: &BatchCheckStatus, language: &str, line: Option<u32>) -> String {
    match status {
        BatchCheckStatus::Passed => format!("Verified {language} check passed."),
        BatchCheckStatus::Failed => match line {
            Some(row) => format!("Check failed in {language} file near line {row}."),
            None => format!("Check failed in {language} file."),
        },
        BatchCheckStatus::TimedOut => format!("{language} check timed out safely."),
        BatchCheckStatus::Cancelled => "Verification cancelled.".to_owned(),
        BatchCheckStatus::Unsupported => format!("No compiler verifier active for {language}."),
        BatchCheckStatus::Unavailable => "Verifier unavailable for this target.".to_owned(),
    }
}

impl CompilerDriver {
    /// Type-checks touched source entries only, without running workspace build scripts.
    /// Compilers can resolve source dependencies normally; nothing mounts batch records.
    pub fn verify_batch_targets(
        &mut self,
        guard: &PathGuard,
        root: &Path,
        workspace: &str,
        paths: &[&str],
        active_lang: &str,
        cancel: Arc<AtomicBool>,
    ) -> Vec<BatchDiagnostic> {
        let cwd = managed_workspace(guard, root, workspace).ok();
        let mut output = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);

        if let Some(dir) = &cwd {
            let pre = PartitionPool::pre_compile_check(guard, dir, active_lang, 1);
            if !pre.passed {
                let reason = pre
                    .blocking_reason
                    .unwrap_or_else(|| "Workspace verification blocked.".to_owned());
                let clean = clean_summary(&reason, guard, root);
                for &path in paths.iter().take(DEFAULT_MAX_FILES) {
                    let lang_spec = detect_language_spec(path);
                    output.push(BatchDiagnostic {
                        relative_path: path.into(),
                        status: BatchCheckStatus::Unavailable,
                        line: None,
                        coding_rules: lang_spec.coding_rules.iter().map(|s| (*s).to_owned()).collect(),
                        summary: clean.clone(),
                    });
                }
                return output;
            }
        }

        for &path in paths.iter().take(DEFAULT_MAX_FILES) {
            let Some(cwd) = &cwd else { break };
            let Ok(file) = checked_target(guard, root, cwd, path) else {
                continue;
            };
            if redact_text(path, guard.restricted_paths(), root).redacted != path {
                continue;
            }
            let lang_spec = detect_language_spec(path);
            let coding_rules: Vec<String> = lang_spec
                .coding_rules
                .iter()
                .map(|s| (*s).to_owned())
                .collect();

            let mut diag = BatchDiagnostic {
                relative_path: path.into(),
                status: BatchCheckStatus::Unavailable,
                line: None,
                coding_rules,
                summary: String::new(),
            };
            if cancel.load(Ordering::SeqCst) {
                diag.status = BatchCheckStatus::Cancelled;
                diag.summary = summarize_status(&diag.status, lang_spec.language, None);
                output.push(diag);
                break;
            }
            let remaining = deadline
                .saturating_duration_since(std::time::Instant::now())
                .as_millis();
            if remaining < 250 {
                diag.status = BatchCheckStatus::TimedOut;
                diag.summary = summarize_status(&diag.status, lang_spec.language, None);
                output.push(diag);
                break;
            }

            let same_partition = PartitionPool::pool_for_lang(lang_spec.language)
                == PartitionPool::pool_for_lang(active_lang);
            if !same_partition {
                diag.status = BatchCheckStatus::Unsupported;
                diag.summary = summarize_status(&diag.status, lang_spec.language, None);
                output.push(diag);
                continue;
            }

            let compiler_spec = match lang_spec.language {
                "rust" if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("rs")) => Some((
                    "rust",
                    "cargo",
                    "rustc",
                    vec![
                        "--crate-name",
                        "winengine_batch_check",
                        "--crate-type",
                        "lib",
                        "--edition",
                        "2021",
                        "--emit",
                        "metadata",
                    ],
                )),
                "kotlin"
                    if file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("kt")) =>
                {
                    Some(("kotlin", "kotlin", "kotlinc", vec!["-J-Xmx256m"]))
                }
                "java" => Some(("java", "kotlin", "javac", vec!["-J-Xmx256m", "-proc:none"])),
                "c" if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("c")) => {
                    Some(("c", "cpp", "g++", vec!["-x", "c", "-fsyntax-only"]))
                }
                "cpp"
                    if file
                        .extension()
                        .is_some_and(|ext| !ext.eq_ignore_ascii_case("c")) =>
                {
                    Some(("cpp", "cpp", "g++", vec!["-x", "c++", "-fsyntax-only"]))
                }
                "typescript" => Some((
                    "typescript",
                    "tsc",
                    "tsc",
                    vec!["--noEmit", "--pretty", "false", "--jsx", "preserve"],
                )),
                "javascript" => Some((
                    "javascript",
                    "tsc",
                    "tsc",
                    vec![
                        "--noEmit",
                        "--pretty",
                        "false",
                        "--allowJs",
                        "--checkJs",
                        "--jsx",
                        "preserve",
                    ],
                )),
                _ => None,
            };

            let Some((lang, rulebook, binary, fixed)) = compiler_spec else {
                let (status, line, raw_summary) =
                    verify_in_process_syntax(&file, lang_spec.language);
                diag.status = status;
                diag.line = line;
                diag.summary = clean_summary(&raw_summary, guard, root);
                output.push(diag);
                continue;
            };

            let mut args: Vec<String> = fixed.into_iter().map(str::to_owned).collect();
            let mut staging = None;
            if matches!(lang, "rust" | "kotlin" | "java") {
                let Ok(dir) = tempfile::Builder::new()
                    .prefix(".winengine-verify-")
                    .tempdir_in(cwd)
                else {
                    diag.summary = summarize_status(&diag.status, lang, None);
                    output.push(diag);
                    continue;
                };
                let target = match lang {
                    "rust" => dir.path().join("check.rmeta"),
                    "kotlin" => dir.path().join("check.jar"),
                    _ => dir.path().to_path_buf(),
                };
                if !guard.check_path(&target.to_string_lossy()).allowed {
                    diag.summary = summarize_status(&diag.status, lang, None);
                    output.push(diag);
                    continue;
                }
                args.extend([
                    if lang == "rust" {
                        "-o".into()
                    } else {
                        "-d".into()
                    },
                    target.to_string_lossy().into_owned(),
                ]);
                staging = Some(dir);
            }
            args.push(file.to_string_lossy().into_owned());

            let lease = self.pool.mount(lang, &cwd.to_string_lossy(), rulebook);
            let mut attempts = 0u8;
            let mut result = crate::watchdog::run_hidden_build(
                guard,
                root,
                CmdSessionRequest {
                    binary: binary.into(),
                    args: args.clone(),
                    cwd: lease.mount_dir.clone(),
                    timeout_ms: remaining as u64,
                },
                Arc::clone(&cancel),
            );
            attempts += 1;

            if matches!(result.stop_reason, CmdStopReason::SpawnFailed)
                && attempts < MAX_WATCHDOG_RETRIES.min(2)
                && !cancel.load(Ordering::SeqCst)
            {
                let rem_retry = deadline
                    .saturating_duration_since(std::time::Instant::now())
                    .as_millis();
                if rem_retry >= 250 {
                    result = crate::watchdog::run_hidden_build(
                        guard,
                        root,
                        CmdSessionRequest {
                            binary: binary.into(),
                            args,
                            cwd: lease.mount_dir,
                            timeout_ms: rem_retry as u64,
                        },
                        Arc::clone(&cancel),
                    );
                }
            }

            self.pool.release(&lease.lease_id);
            drop(staging);
            diag.status = match result.stop_reason {
                CmdStopReason::Completed if result.ok => BatchCheckStatus::Passed,
                CmdStopReason::Completed => BatchCheckStatus::Failed,
                CmdStopReason::TimedOut => BatchCheckStatus::TimedOut,
                CmdStopReason::Cancelled => BatchCheckStatus::Cancelled,
                _ => BatchCheckStatus::Unavailable,
            };
            if diag.status == BatchCheckStatus::Failed {
                let name = file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("");
                diag.line = [&result.stderr, &result.stdout]
                    .into_iter()
                    .flat_map(|text| crate::error_normalizer::normalize_diagnostics(text, lang))
                    .find(|entry| {
                        !name.is_empty() && entry.file.rsplit(['/', '\\']).next() == Some(name)
                    })
                    .and_then(|entry| u32::try_from(entry.row).ok())
                    .filter(|&row| row > 0);
            }
            let raw_summary = summarize_status(&diag.status, lang, diag.line);
            diag.summary = clean_summary(&raw_summary, guard, root);
            output.push(diag);
        }
        output
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn rejects_workspace_alias_to_private_storage_before_mount() {
        let sandbox = tempfile::tempdir().unwrap();
        let root = sandbox.path();
        fs::create_dir_all(root.join(MEMORY_DIR)).unwrap();
        fs::create_dir_all(root.join("local_paths/workspaces")).unwrap();
        symlink(
            root.join(MEMORY_DIR),
            root.join("local_paths/workspaces/alias"),
        )
        .unwrap();
        let guard = PathGuard::new(root.into(), None);
        let mut driver = CompilerDriver::default();
        assert!(driver
            .run_trusted_build(
                &guard,
                root,
                "alias",
                BuildTask::CargoCheck,
                Arc::new(AtomicBool::new(false))
            )
            .is_err());
        assert_eq!(driver.pool.clear_orphans(), 0);
    }
}

#[cfg(test)]
mod scoped_verification_tests {
    use super::*;

    #[test]
    fn rust_verifier_ignores_unrelated_sources() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let workspace = root.join("local_paths/workspaces/demo");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("edited.rs"), "pub fn edited() -> i32 { 42 }").unwrap();
        std::fs::write(
            workspace.join("unrelated.rs"),
            "this is invalid Rust syntax",
        )
        .unwrap();
        let guard = PathGuard::new(root.into(), None);
        let result = CompilerDriver::default().verify_batch_targets(
            &guard,
            root,
            "demo",
            &["edited.rs"],
            "rust",
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].relative_path, "edited.rs");
        assert_eq!(result[0].status, BatchCheckStatus::Passed);
        assert!(!result[0].coding_rules.is_empty());
        assert!(!result[0].summary.is_empty());
    }

    #[test]
    fn verifies_json_python_and_blocks_restricted_pre_compile() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let workspace = root.join("local_paths/workspaces/demo");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("good.json"), "{\n  \"ok\": true\n}\n").unwrap();
        std::fs::write(workspace.join("bad.json"), "{\n  \"ok\": \n}\n").unwrap();
        std::fs::write(workspace.join("tool.py"), "# don't fail on apostrophe\ndef ok():\n    return (1 + 2)\n").unwrap();
        std::fs::write(workspace.join("bad.py"), "def broken(:\n    pass\n").unwrap();

        let guard = PathGuard::new(root.into(), None);
        let mut driver = CompilerDriver::default();

        let json_res = driver.verify_batch_targets(
            &guard,
            root,
            "demo",
            &["good.json", "bad.json"],
            "json",
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(json_res.len(), 2);
        assert_eq!(json_res[0].status, BatchCheckStatus::Passed);
        assert_eq!(json_res[1].status, BatchCheckStatus::Failed);
        assert!(!json_res[0].coding_rules.is_empty());

        let py_res = driver.verify_batch_targets(
            &guard,
            root,
            "demo",
            &["tool.py", "bad.py"],
            "python",
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(py_res.len(), 2);
        assert_eq!(py_res[0].status, BatchCheckStatus::Passed);
        assert_eq!(py_res[1].status, BatchCheckStatus::Failed);
    }
}
