//! Backend-only compiler adapter. Never deserialized from chat, HTTP, or desktop IPC.
use crate::backup_gate::BackupGate;
use crate::cmd_session::CmdSessionRequest;
use crate::memory_ledger::MEMORY_DIR;
use crate::partition_pool::PartitionPool;
use crate::patch_applier::apply_patch_range;
use crate::path_guard::{normalize_key, PathGuard};
use std::path::{Path, PathBuf};
use std::sync::{atomic::AtomicBool, Arc};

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
            3,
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

/// Backend-only result. Messages are generated here, not copied from tool output.
#[derive(Debug, PartialEq, Eq)]
pub enum BatchCheckStatus {
    Passed,
    Failed,
    TimedOut,
    Cancelled,
    Unsupported,
    Unavailable,
}

#[derive(Debug)]
pub struct BatchDiagnostic {
    pub relative_path: String,
    pub status: BatchCheckStatus,
    pub line: Option<u32>,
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
        use crate::cmd_session::CmdStopReason;
        use std::sync::atomic::Ordering;
        let cwd = crate::edit_plan::managed_workspace(guard, root, workspace).ok();
        let mut output = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        for &path in paths.iter().take(crate::edit_plan::DEFAULT_MAX_FILES) {
            let Some(cwd) = &cwd else { break };
            let Ok(file) = crate::edit_plan::checked_target(guard, root, cwd, path) else {
                continue;
            };
            if crate::redactor::redact_text(path, guard.restricted_paths(), root).redacted != path {
                continue;
            }
            let mut diag = BatchDiagnostic {
                relative_path: path.into(),
                status: BatchCheckStatus::Unavailable,
                line: None,
            };
            if cancel.load(Ordering::SeqCst) {
                diag.status = BatchCheckStatus::Cancelled;
                output.push(diag);
                break;
            }
            let remaining = deadline
                .saturating_duration_since(std::time::Instant::now())
                .as_millis();
            if remaining < 250 {
                diag.status = BatchCheckStatus::TimedOut;
                output.push(diag);
                break;
            }
            let lang = crate::lang_rulebook::language_for_file(path);
            let same_partition = |lang| {
                PartitionPool::pool_for_lang(lang) == PartitionPool::pool_for_lang(active_lang)
            };
            let spec = match lang.filter(|&lang| same_partition(lang)) {
                Some("rust") => Some((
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
                Some("kotlin")
                    if file
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("kt")) =>
                {
                    Some(("kotlin", "kotlin", "kotlinc", vec!["-J-Xmx256m"]))
                }
                Some("java") => Some(("java", "kotlin", "javac", vec!["-J-Xmx256m", "-proc:none"])),
                Some("cpp")
                    if file
                        .extension()
                        .is_some_and(|ext| !ext.eq_ignore_ascii_case("c")) =>
                {
                    Some(("cpp", "cpp", "g++", vec!["-x", "c++", "-fsyntax-only"]))
                }
                Some("typescript") => Some((
                    "typescript",
                    "tsc",
                    "tsc",
                    vec!["--noEmit", "--pretty", "false", "--jsx", "preserve"],
                )),
                Some("javascript") => Some((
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
            let Some((lang, rulebook, binary, fixed)) = spec else {
                diag.status = BatchCheckStatus::Unsupported;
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
                    output.push(diag);
                    continue;
                };
                let target = match lang {
                    "rust" => dir.path().join("check.rmeta"),
                    "kotlin" => dir.path().join("check.jar"),
                    _ => dir.path().to_path_buf(),
                };
                if !guard.check_path(&target.to_string_lossy()).allowed {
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
            let result = crate::watchdog::run_hidden_build(
                guard,
                root,
                CmdSessionRequest {
                    binary: binary.into(),
                    args,
                    cwd: lease.mount_dir,
                    timeout_ms: remaining as u64,
                },
                Arc::clone(&cancel),
            );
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
            output.push(diag);
        }
        output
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
    }
}
