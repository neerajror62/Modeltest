//! Connects the app's approved batch edits to verification, the dataset, and
//! closed-loop AST repair-rule mining. Off unless `config/safety.toml` has
//! `record_verified = true`, because verification runs project build scripts and tests.

use crate::ast_tools::AstTools;
use crate::batch_applier::PendingBatch;
use crate::language_registry::LanguageRegistry;
use crate::path_guard::PathGuard;
use crate::verified_log::{record, Logged, Trajectory};
use crate::verify_pipeline::{verify, VerifyReport, VerifyRequest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DEFAULT_LANGUAGES: &str = include_str!("../../config/languages.toml");

#[derive(Default, serde::Deserialize)]
struct Safety {
    #[serde(default)]
    record_verified: bool,
}

/// A missing or unreadable setting means off.
pub fn recording_enabled(root: &Path) -> bool {
    std::fs::read_to_string(root.join("config/safety.toml"))
        .ok()
        .and_then(|text| toml::from_str::<Safety>(&text).ok())
        .unwrap_or_default()
        .record_verified
}

struct Change {
    file: String,
    intent: String,
    before: String,
    after: String,
}

/// Owned copy of an applied batch, so recording can run after review returns.
pub struct AppliedBatch {
    workspace: PathBuf,
    changes: Vec<Change>,
}

impl AppliedBatch {
    pub fn capture(batch: &PendingBatch) -> Self {
        let plan = batch.plan();
        Self {
            workspace: plan.workspace_root.clone(),
            changes: plan
                .targets
                .iter()
                .map(|t| Change {
                    file: t.spec.relative_path.clone(),
                    intent: format!("{:?}", t.spec.intent),
                    before: t.before.clone(),
                    after: t.spec.replacement.clone(),
                })
                .collect(),
        }
    }

    /// Verifies each language group present in the applied batch once, then logs
    /// one row per changed file using its own language group's verification report.
    pub fn record(&self, guard: &PathGuard, root: &Path) -> Result<Vec<Logged>, String> {
        if !recording_enabled(root) {
            return Ok(Vec::new());
        }
        let registry = match std::fs::read_to_string(root.join("config/languages.toml")) {
            Ok(text) => LanguageRegistry::parse(&text)?,
            Err(_) => LanguageRegistry::parse(DEFAULT_LANGUAGES)?,
        };
        if self.changes.is_empty() {
            return Ok(Vec::new());
        }
        // Someone may have edited the files since approval: log only what was tested.
        let unchanged = || {
            self.changes.iter().all(|c| {
                std::fs::read_to_string(self.workspace.join(&c.file)).is_ok_and(|now| now == c.after)
            })
        };
        if !unchanged() {
            return Ok(vec![Logged::Skipped("files changed after approval")]);
        }

        // Verify once per language group (or per file if command uses `{file}`).
        let mut reports_by_group: BTreeMap<String, VerifyReport> = BTreeMap::new();
        let tools = AstTools::default();
        for change in &self.changes {
            let Some((language, entry)) = registry.for_file(&change.file) else {
                continue;
            };
            let per_file = entry
                .check
                .iter()
                .chain(entry.test.iter())
                .any(|a| a.contains("{file}"));
            let group_key = if per_file {
                format!("{language}:{}", change.file)
            } else {
                language.to_owned()
            };
            if reports_by_group.contains_key(&group_key) {
                continue;
            }
            let report = verify(
                guard,
                &registry,
                &tools,
                &VerifyRequest {
                    workspace: &self.workspace,
                    file: &change.file,
                    candidate: &change.after,
                    rule_file: None,
                    repairs: &[],
                    allow_execution: true,
                },
            )?;
            reports_by_group.insert(group_key, report);
        }

        if !unchanged() {
            return Ok(vec![Logged::Skipped("files changed after approval")]);
        }

        let files: Vec<&str> = self.changes.iter().map(|c| c.file.as_str()).collect();
        self.changes
            .iter()
            .map(|change| {
                let Some((language, entry)) = registry.for_file(&change.file) else {
                    return Ok(Logged::Skipped("unknown language"));
                };
                let per_file = entry
                    .check
                    .iter()
                    .chain(entry.test.iter())
                    .any(|a| a.contains("{file}"));
                let group_key = if per_file {
                    format!("{language}:{}", change.file)
                } else {
                    language.to_owned()
                };
                let Some(report) = reports_by_group.get(&group_key) else {
                    return Ok(Logged::Skipped("unverified language group"));
                };
                let prompt = format!(
                    "{} change to {} (batch: {})",
                    change.intent,
                    change.file,
                    files.join(", ")
                );
                let logged = record(
                    guard,
                    root,
                    &Trajectory {
                        prompt: &prompt,
                        language,
                        before_code: &change.before,
                        rule_or_patch: "reviewed_file_replacement",
                    },
                    &VerifyReport {
                        verdict: report.verdict.clone(),
                        content: change.after.clone(),
                        attempts: report.attempts,
                        checks: report.checks.clone(),
                    },
                )?;
                if logged == Logged::Verified {
                    let _ = crate::auto_learning_engine::mine_repair_rule_from_verified_diff(
                        guard,
                        root,
                        language,
                        &change.before,
                        &change.after,
                        &prompt,
                    );
                }
                Ok(logged)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch_applier::BatchStatus;
    use crate::batch_planner_hook::{
        coordinate_batch, EditIntent, MultiFileProposal, PlanBudget, TargetEditSpec,
    };
    use crate::engine_runner::RunnerControlSignal;

    #[test]
    fn approved_batch_is_verified_and_logged_only_when_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("local_paths/workspaces/demo");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::create_dir_all(root.join(crate::edit_plan::PLAN_DIR)).unwrap();
        std::fs::create_dir_all(root.join("local_paths/chat_memory")).unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        let files = [
            ("Cargo.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            ("src/lib.rs", "mod util;\npub fn a() -> i32 { util::one() }\n"),
            ("src/util.rs", "pub fn one() -> i32 { 1 }\n"),
        ];
        for (path, text) in files {
            std::fs::write(project.join(path), text).unwrap();
        }
        let guard = PathGuard::new(root.clone(), None);
        let budget = PlanBudget {
            max_ram_mb: 64,
            used_ram_mb: 4,
            max_files: 10,
        };
        let target = |path: &str, order, replacement: &str| TargetEditSpec {
            relative_path: path.into(),
            intent: EditIntent::Caller,
            symbols: vec![],
            edit_order_index: order,
            depends_on: vec![],
            replacement: replacement.into(),
        };
        let plan = coordinate_batch(
            &guard,
            &root,
            "demo",
            "rust",
            MultiFileProposal {
                targets: vec![
                    target("src/lib.rs", 0, "mod util;\npub fn a() -> i32 { util::one() + 1 }\n"),
                    target("src/util.rs", 1, "pub fn one() -> i32 { 2 }\n"),
                ],
            },
            budget,
            || RunnerControlSignal::Continue,
        )
        .unwrap();
        let pending = PendingBatch::stage(&guard, &root, plan).unwrap();
        let applied = AppliedBatch::capture(&pending);
        assert_eq!(
            pending.apply(&guard, &root, &[], budget, || RunnerControlSignal::Continue),
            BatchStatus::Applied
        );

        assert!(applied.record(&guard, &root).unwrap().is_empty());
        std::fs::write(root.join("config/safety.toml"), "record_verified = true\n").unwrap();
        assert_eq!(
            applied.record(&guard, &root).unwrap(),
            [Logged::Verified, Logged::Verified]
        );
    }
}
