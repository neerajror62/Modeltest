//! Staged verification of a candidate file: scan -> check -> test, with a
//! bounded repair loop. Everything happens in a throwaway copy of the
//! workspace; the original files are never written.
//!
//! The copy is NOT an OS sandbox: build scripts and tests are real programs.
//! They run only when the caller sets `allow_execution`.

use crate::ast_tools::AstTools;
use crate::cmd_session::{run_cmd_session, CmdSessionRequest};
use crate::edit_plan::is_project_relative;
use crate::language_registry::LanguageRegistry;
use crate::path_guard::PathGuard;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{atomic::AtomicBool, Arc};

const MAX_COPY_FILES: usize = 2000;
const MAX_COPY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ERRORS: usize = 10;
const MAX_RETRIES: usize = 3;

pub struct Repair<'a> {
    pub pattern: &'a str,
    pub replacement: &'a str,
}

pub struct VerifyRequest<'a> {
    /// Project directory, inside the guard's root.
    pub workspace: &'a Path,
    pub file: &'a str,
    pub candidate: &'a str,
    pub rule_file: Option<&'a Path>,
    /// Deterministic structural rewrites tried, in order, after a failure.
    pub repairs: &'a [Repair<'a>],
    pub allow_execution: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    Failed(Vec<String>),
    /// A required stage could not run. Never treat this as a pass.
    Unverified(String),
}

#[derive(Debug, Clone)]
pub struct VerifyReport {
    pub verdict: Verdict,
    pub content: String,
    pub attempts: usize,
    pub checks: Vec<&'static str>,
}

fn copy_tree(
    guard: &PathGuard,
    from: &Path,
    to: &Path,
    budget: &mut (usize, u64),
) -> Result<(), String> {
    for entry in std::fs::read_dir(from).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let skip = matches!(
            name.to_str(),
            Some("target" | "node_modules" | ".git" | ".env")
        ) || name.to_string_lossy().starts_with(".winengine-verify-");
        if skip || kind.is_symlink() || guard.validate(&entry.path()).is_err() {
            continue;
        }
        if kind.is_dir() {
            std::fs::create_dir(to.join(&name)).map_err(|e| e.to_string())?;
            copy_tree(guard, &entry.path(), &to.join(&name), budget)?;
        } else {
            budget.0 += 1;
            budget.1 += entry.metadata().map_err(|e| e.to_string())?.len();
            if budget.0 > MAX_COPY_FILES || budget.1 > MAX_COPY_BYTES {
                return Err("Project is too large to verify.".into());
            }
            std::fs::copy(entry.path(), to.join(&name)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Keeps only short, de-duplicated error spans.
fn error_spans(output: &str) -> Vec<String> {
    let lines: Vec<&str> = output.lines().collect();
    let mut seen = HashSet::new();
    let mut spans = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("error")
            || line.contains("panicked at")
            || line.contains("SyntaxError")
            || line.contains("syntax error")
        {
            let location = lines.get(i + 1).map_or("", |l| l.trim());
            let span: String = format!("{line} {location}").chars().take(240).collect();
            if seen.insert(span.clone()) {
                spans.push(span);
            }
        }
        if spans.len() == MAX_ERRORS {
            break;
        }
    }
    if spans.is_empty() {
        spans.push("The command failed without a recognised error line.".into());
    }
    spans
}

fn expand_args(args: &[String], rel_file: &str) -> Vec<String> {
    args.iter()
        .map(|arg| {
            if arg == "{file}" {
                rel_file.to_owned()
            } else {
                arg.replace("{file}", rel_file)
            }
        })
        .collect()
}

fn run_stages(
    guard: &PathGuard,
    registry: &LanguageRegistry,
    tools: &AstTools,
    stage: &Path,
    request: &VerifyRequest<'_>,
    checks: &mut Vec<&'static str>,
) -> Verdict {
    checks.clear();
    if let Some(rule) = request.rule_file {
        match tools.scan(guard, &stage.join(request.file), rule) {
            Ok(found) => {
                let errors: Vec<String> = found
                    .iter()
                    .filter(|d| d.severity == "error")
                    .take(MAX_ERRORS)
                    .map(|d| format!("{}: {} (line {})", d.rule, d.message, d.line))
                    .collect();
                if !errors.is_empty() {
                    return Verdict::Failed(errors);
                }
                checks.push("scan");
            }
            Err(e) => return Verdict::Unverified(format!("scan could not run: {e:?}")),
        }
    }
    let Some((name, language)) = registry.for_file(request.file) else {
        return Verdict::Unverified("Unknown language.".into());
    };
    if language.check.is_empty() {
        return Verdict::Unverified(format!("No check command for {name}."));
    }
    if !request.allow_execution {
        return Verdict::Unverified("Running build commands was not allowed.".into());
    }
    for (label, command) in [("check", &language.check), ("test", &language.test)] {
        let Some((binary, raw_args)) = command.split_first() else {
            continue;
        };
        let args = expand_args(raw_args, request.file);
        let result = run_cmd_session(
            guard,
            stage,
            &CmdSessionRequest {
                binary: binary.clone(),
                args,
                cwd: stage.to_string_lossy().into_owned(),
                timeout_ms: 60_000,
            },
            Arc::new(AtomicBool::new(false)),
        );
        if result.ok {
            checks.push(label);
        } else if result.exit_code.is_some() {
            return Verdict::Failed(error_spans(&format!("{}\n{}", result.stderr, result.stdout)));
        } else {
            return Verdict::Unverified(result.user_notice);
        }
    }
    Verdict::Passed
}

pub fn verify(
    guard: &PathGuard,
    registry: &LanguageRegistry,
    tools: &AstTools,
    request: &VerifyRequest<'_>,
) -> Result<VerifyReport, String> {
    if !is_project_relative(request.file) {
        return Err("File must be a relative path inside the project.".into());
    }
    let workspace = guard.validate(request.workspace)?;
    let original = guard.validate(&workspace.join(request.file))?;
    if !original.starts_with(&workspace) {
        return Err("File is outside the project.".into());
    }
    // The staging copy lives beside the project so the guard still covers it.
    let parent = workspace.parent().ok_or("Project has no parent directory.")?;
    let stage = tempfile::Builder::new()
        .prefix(".winengine-verify-")
        .tempdir_in(guard.validate(parent)?)
        .map_err(|e| e.to_string())?;
    copy_tree(guard, &workspace, stage.path(), &mut (0, 0))?;
    let target = stage.path().join(request.file);

    let mut content = request.candidate.to_owned();
    let mut checks = Vec::new();
    let mut seen = HashSet::new();
    let mut repairs = request.repairs.iter();
    let mut attempts = 0;
    let verdict = loop {
        std::fs::write(&target, &content).map_err(|e| e.to_string())?;
        attempts += 1;
        let verdict = run_stages(guard, registry, tools, stage.path(), request, &mut checks);
        let Verdict::Failed(errors) = &verdict else {
            break verdict;
        };
        // Stop early when a repair did not change the errors.
        let hash = Sha256::digest(errors.join("\n").as_bytes());
        if !seen.insert(hash) || attempts > MAX_RETRIES {
            break verdict;
        }
        let language = registry.for_file(request.file).map(|(name, _)| name);
        let next = repairs.by_ref().find_map(|repair| {
            let preview = tools
                .rewrite(guard, &target, language?, repair.pattern, repair.replacement)
                .ok()?;
            (preview.matches > 0).then_some(preview.new_content)
        });
        match next {
            Some(repaired) => content = repaired,
            None => break verdict,
        }
    };
    Ok(VerifyReport {
        verdict,
        content,
        attempts,
        checks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "pub fn answer() -> i32 { 42 }\n#[test]\nfn t() { assert_eq!(answer(), 42); }\n";

    fn run(candidate: &str, repairs: &[Repair<'_>], allow: bool) -> VerifyReport {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("demo");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(project.join("src/lib.rs"), GOOD).unwrap();
        let registry =
            LanguageRegistry::parse(include_str!("../../config/languages.toml")).unwrap();
        let report = verify(
            &PathGuard::new(root, None),
            &registry,
            &AstTools::default(),
            &VerifyRequest {
                workspace: &project,
                file: "src/lib.rs",
                candidate,
                rule_file: None,
                repairs,
                allow_execution: allow,
            },
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(project.join("src/lib.rs")).unwrap(), GOOD);
        report
    }

    #[test]
    fn passes_only_after_check_and_test() {
        let report = run(GOOD, &[], true);
        assert_eq!(report.verdict, Verdict::Passed);
        assert_eq!(report.checks, ["check", "test"]);
    }

    #[test]
    fn failing_candidate_stops_without_a_repair() {
        let report = run("pub fn answer() -> i32 { missing }\n", &[], true);
        assert!(matches!(report.verdict, Verdict::Failed(ref e) if e[0].contains("E0425")));
        assert_eq!(report.attempts, 1);
    }

    #[test]
    fn repair_rule_fixes_a_failing_candidate() {
        if !AstTools::default().is_available() {
            return eprintln!("SKIPPED: ast-grep not installed");
        }
        let broken = GOOD.replace("{ 42 }", "{ missing }");
        let report = run(
            &broken,
            &[Repair { pattern: "missing", replacement: "42" }],
            true,
        );
        assert_eq!(report.verdict, Verdict::Passed, "{report:?}");
        assert_eq!(report.attempts, 2);
    }

    #[test]
    fn shell_syntax_check_uses_file_placeholder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("shdemo");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("ok.sh"), "echo hello\n").unwrap();
        let registry =
            LanguageRegistry::parse(include_str!("../../config/languages.toml")).unwrap();
        let bad = verify(
            &PathGuard::new(root.clone(), None),
            &registry,
            &AstTools::default(),
            &VerifyRequest {
                workspace: &project,
                file: "ok.sh",
                candidate: "if then\n",
                rule_file: None,
                repairs: &[],
                allow_execution: true,
            },
        )
        .unwrap();
        assert!(matches!(bad.verdict, Verdict::Failed(_)), "{bad:?}");
        let ok = verify(
            &PathGuard::new(root, None),
            &registry,
            &AstTools::default(),
            &VerifyRequest {
                workspace: &project,
                file: "ok.sh",
                candidate: "echo ok\n",
                rule_file: None,
                repairs: &[],
                allow_execution: true,
            },
        )
        .unwrap();
        assert_eq!(ok.verdict, Verdict::Passed, "{ok:?}");
        assert_eq!(ok.checks, ["check"]);
    }

    #[test]
    fn nothing_runs_without_permission() {
        assert!(matches!(run(GOOD, &[], false).verdict, Verdict::Unverified(_)));
    }
}
