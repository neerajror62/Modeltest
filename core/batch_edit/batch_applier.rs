//! Pending review and all-backups-before-write batch transaction.
use crate::backup_gate::BackupGate;
use crate::batch_planner_hook::PlanBudget;
use crate::conflict_guard::{check_plan, check_target};
use crate::edit_plan::{checked_target, EditPlan, PlanRejectReason, MAX_FILE_BYTES, PLAN_DIR};
use crate::engine_runner::RunnerControlSignal;
use crate::memory_ledger::{BatchOutcome, MemoryLedger};
use crate::path_guard::PathGuard;
use serde::Serialize;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;

static APPLY_GATE: Mutex<()> = Mutex::new(());

pub struct PendingBatch {
    plan: EditPlan,
    _record: tempfile::NamedTempFile,
}

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    Applied,
    Cancelled,
    Conflict,
    Unavailable,
    RolledBack,
    RecoveryRequired,
}

impl PendingBatch {
    /// Stores only a small, temporary file list. File contents stay in the private plan.
    pub fn stage(guard: &PathGuard, root: &Path, plan: EditPlan) -> Result<Self, PlanRejectReason> {
        let canonical = root
            .canonicalize()
            .map_err(|_| PlanRejectReason::StorageUnavailable)?;
        let dir = canonical.join(PLAN_DIR);
        let checked = guard.check_path(&dir.to_string_lossy());
        if !checked.allowed || Path::new(&checked.canonical_path) != dir {
            return Err(PlanRejectReason::StorageUnavailable);
        }
        let mut record = tempfile::Builder::new()
            .prefix("pending-")
            .suffix(".json")
            .tempfile_in(&dir)
            .map_err(|_| PlanRejectReason::StorageUnavailable)?;
        if !guard.check_path(&record.path().to_string_lossy()).allowed {
            return Err(PlanRejectReason::StorageUnavailable);
        }
        serde_json::to_writer(&mut record, &plan.paths().collect::<Vec<_>>())
            .map_err(|_| PlanRejectReason::StorageUnavailable)?;
        record
            .flush()
            .map_err(|_| PlanRejectReason::StorageUnavailable)?;
        Ok(Self {
            plan,
            _record: record,
        })
    }

    pub(crate) fn plan(&self) -> &EditPlan {
        &self.plan
    }

    pub fn workspace(&self) -> &str {
        self.plan.workspace()
    }
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.plan.paths()
    }
    pub fn language(&self) -> &str {
        &self.plan.language
    }

    pub fn cancel(self, guard: &PathGuard, root: &Path, budget: PlanBudget) -> BatchStatus {
        self.remember(guard, root, budget, BatchStatus::Cancelled);
        BatchStatus::Cancelled
    }

    pub fn apply(
        &self,
        guard: &PathGuard,
        root: &Path,
        dirty: &[String],
        budget: PlanBudget,
        mut poll: impl FnMut() -> RunnerControlSignal,
    ) -> BatchStatus {
        let Ok(_lock) = APPLY_GATE.lock() else {
            return BatchStatus::Unavailable;
        };
        if poll() != RunnerControlSignal::Continue
            || self.plan.memory_bytes.saturating_mul(3) > budget.available()
            || self.plan.targets.len() > budget.max_files
        {
            return BatchStatus::Unavailable;
        }
        if check_plan(guard, root, &self.plan, dirty).is_err() {
            return BatchStatus::Conflict;
        }
        let Ok(root) = root.canonicalize() else {
            return BatchStatus::Unavailable;
        };
        let backup_dir = root.join("local_paths/backups");
        let check = guard.check_path(&backup_dir.to_string_lossy());
        if !check.allowed || Path::new(&check.canonical_path) != backup_dir {
            return BatchStatus::Unavailable;
        }
        let gate = BackupGate::new(backup_dir);
        let mut snapshots = Vec::with_capacity(self.plan.targets.len());
        for target in &self.plan.targets {
            if poll() != RunnerControlSignal::Continue {
                return BatchStatus::Unavailable;
            }
            match gate.stage_existing(guard, &target.canonical, target.before.as_bytes()) {
                Ok(backup) => snapshots.push(backup),
                Err(_) => return BatchStatus::Conflict,
            }
        }
        let mut written = 0;
        for target in &self.plan.targets {
            if poll() != RunnerControlSignal::Continue
                || check_target(guard, &root, &self.plan.workspace_root, target, dirty).is_err()
                || crate::patch_applier::apply_reviewed_file(
                    guard,
                    &target.canonical,
                    target.before.as_bytes(),
                    target.spec.replacement.as_bytes(),
                )
                .is_err()
            {
                break;
            }
            written += 1;
        }
        let status =
            if written == self.plan.targets.len() && poll() == RunnerControlSignal::Continue {
                // Keep successful backups available for manual recovery.
                for backup in snapshots {
                    let _ = backup.keep();
                }
                BatchStatus::Applied
            } else if written == 0 {
                BatchStatus::Conflict
            } else {
                let mut recovered = true;
                for (target, backup) in self.plan.targets[..written]
                    .iter()
                    .zip(snapshots.into_iter().take(written))
                    .rev()
                {
                    let mut original = Vec::new();
                    let permitted = checked_target(
                        guard,
                        &root,
                        &self.plan.workspace_root,
                        &target.spec.relative_path,
                    )
                    .is_ok_and(|path| path == target.canonical);
                    let restored = permitted
                        && backup
                            .reopen()
                            .and_then(|file| {
                                file.take(MAX_FILE_BYTES as u64 + 1)
                                    .read_to_end(&mut original)
                            })
                            .is_ok()
                        && original == target.before.as_bytes()
                        && crate::patch_applier::apply_reviewed_file(
                            guard,
                            &target.canonical,
                            target.spec.replacement.as_bytes(),
                            &original,
                        )
                        .is_ok();
                    if !restored {
                        recovered = false;
                        // Preserve recovery material when a concurrent edit prevents a safe restore.
                        let _ = backup.keep();
                    }
                }
                if recovered {
                    BatchStatus::RolledBack
                } else {
                    BatchStatus::RecoveryRequired
                }
            };
        self.remember(guard, &root, budget, status);
        status
    }

    fn remember(&self, guard: &PathGuard, root: &Path, budget: PlanBudget, status: BatchStatus) {
        let outcome = match status {
            BatchStatus::Applied => BatchOutcome::Applied,
            BatchStatus::Cancelled => BatchOutcome::Cancelled,
            BatchStatus::RolledBack => BatchOutcome::RolledBack,
            _ => return,
        };
        if let Ok(mut memory) = MemoryLedger::load(guard, root, self.workspace()) {
            memory.record_batch_outcome(
                outcome,
                self.paths().filter(|path| {
                    crate::redactor::redact_text(path, guard.restricted_paths(), root).redacted
                        == *path
                }),
                budget.available(),
            );
            let _ = memory.save(guard, root, self.workspace());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch_planner_hook::{
        coordinate_batch, EditIntent, MultiFileProposal, SymbolChange, TargetEditSpec,
    };
    use std::fs;

    const BUDGET: PlanBudget = PlanBudget {
        max_ram_mb: 64,
        used_ram_mb: 4,
        max_files: 10,
    };

    struct Fixture {
        temp: tempfile::TempDir,
        guard: PathGuard,
    }
    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            fs::create_dir_all(root.join("local_paths/workspaces/demo")).unwrap();
            fs::create_dir(root.join(PLAN_DIR)).unwrap();
            fs::create_dir(root.join("local_paths/chat_memory")).unwrap();
            fs::write(
                root.join("local_paths/workspaces/demo/types.rs"),
                "pub fn widget() {}\n",
            )
            .unwrap();
            fs::write(
                root.join("local_paths/workspaces/demo/client.rs"),
                "use crate::widget;\nfn call() { widget(); }\n",
            )
            .unwrap();
            let guard = PathGuard::new(root.into(), None);
            Self { temp, guard }
        }
        fn plan(&self, include_client: bool) -> Result<PendingBatch, PlanRejectReason> {
            let mut targets = vec![
                TargetEditSpec {
                    relative_path: "client.rs".into(),
                    intent: EditIntent::Caller,
                    symbols: vec![],
                    edit_order_index: 0,
                    depends_on: vec![],
                    replacement: "use crate::widget;\nfn call() { widget(1); }\n".into(),
                },
                TargetEditSpec {
                    relative_path: "types.rs".into(),
                    intent: EditIntent::Types,
                    symbols: vec![SymbolChange {
                        name: "widget".into(),
                        header: Some("pub fn widget(n: i32)".into()),
                    }],
                    edit_order_index: 99,
                    depends_on: vec![],
                    replacement: "pub fn widget(n: i32) { let _ = n; }\n".into(),
                },
            ];
            if !include_client {
                targets[0].relative_path = "other.rs".into();
                targets[0].replacement = "fn other() {}\n".into();
                fs::write(self.file("other.rs"), "fn old() {}\n").unwrap();
            }
            let root = self.temp.path();
            let plan = coordinate_batch(
                &self.guard,
                root,
                "demo",
                "rust",
                MultiFileProposal { targets },
                BUDGET,
                || RunnerControlSignal::Continue,
            )?;
            PendingBatch::stage(&self.guard, root, plan)
        }
        fn file(&self, path: &str) -> std::path::PathBuf {
            self.temp
                .path()
                .join("local_paths/workspaces/demo")
                .join(path)
        }
    }

    #[test]
    fn requires_dependent_edits_and_orders_provider_before_caller() {
        let f = Fixture::new();
        assert!(matches!(
            f.plan(false),
            Err(PlanRejectReason::MissingDependent)
        ));
        let pending = f.plan(true).unwrap();
        assert_eq!(
            pending.paths().collect::<Vec<_>>(),
            ["types.rs", "client.rs"]
        );
        let root = f.temp.path();
        let status = pending.apply(&f.guard, root, &[], BUDGET, || {
            RunnerControlSignal::Continue
        });
        assert_eq!(status, BatchStatus::Applied);
        assert!(fs::read_to_string(f.file("client.rs"))
            .unwrap()
            .contains("widget(1)"));
        assert_eq!(
            fs::read_dir(root.join("local_paths/backups"))
                .unwrap()
                .count(),
            2
        );
        let memory = MemoryLedger::load(&f.guard, root, "demo").unwrap();
        assert_eq!(
            memory.latest_batch_outcome().unwrap().0,
            BatchOutcome::Applied
        );
        assert!(!memory.context_json().contains("types.rs"));
    }

    #[test]
    fn blocks_dirty_and_changed_targets_without_writing_other_files() {
        let f = Fixture::new();
        let pending = f.plan(true).unwrap();
        let root = f.temp.path();
        assert_eq!(
            pending.apply(&f.guard, root, &["CLIENT.rs".into()], BUDGET, || {
                RunnerControlSignal::Continue
            }),
            BatchStatus::Conflict
        );
        fs::write(f.file("client.rs"), "// external edit\n").unwrap();
        assert_eq!(
            pending.apply(&f.guard, root, &[], BUDGET, || {
                RunnerControlSignal::Continue
            }),
            BatchStatus::Conflict
        );
        assert_eq!(
            fs::read_to_string(f.file("types.rs")).unwrap(),
            "pub fn widget() {}\n"
        );
        assert!(!root.join("local_paths/backups").exists());
    }

    #[test]
    fn pause_after_first_write_rolls_back_exact_bytes() {
        let f = Fixture::new();
        let pending = f.plan(true).unwrap();
        let root = f.temp.path();
        let mut checks = 0;
        let status = pending.apply(&f.guard, root, &[], BUDGET, || {
            checks += 1;
            if checks >= 5 {
                RunnerControlSignal::Pause
            } else {
                RunnerControlSignal::Continue
            }
        });
        assert_eq!(status, BatchStatus::RolledBack);
        assert_eq!(
            fs::read_to_string(f.file("types.rs")).unwrap(),
            "pub fn widget() {}\n"
        );
        assert!(fs::read_to_string(f.file("client.rs"))
            .unwrap()
            .contains("widget();"));
        assert_eq!(
            MemoryLedger::load(&f.guard, root, "demo")
                .unwrap()
                .latest_batch_outcome()
                .unwrap()
                .0,
            BatchOutcome::RolledBack
        );
    }
}
