//! Cross-module signatures and checks for the embedded runtime. No subprocess is launched by this audit.
use crate::{
    attention_planner::{AttentionMode, AttentionPlan, AttentionRequest},
    batch_applier::{BatchStatus, PendingBatch},
    batch_planner_hook::{coordinate_batch, PlanBudget},
    chunk_gate::ChunkGate,
    compiler_driver::{BatchDiagnostic, CompilerDriver},
    engine_runner::RunnerControlSignal,
    grammar_guard::{GrammarGuard, GrammarPolicy},
    path_guard::PathGuard,
    speculative_verifier::{
        DraftSpan, SpeculativeVerifier, TokenEvidence, VerifierConfig, VerifyVerdict,
    },
};
use std::{
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

/// Verifies that the scoped planner output, pending batch and compiler report
/// still compose without adapting them through a serializable UI payload.
pub fn audit_wiring(guard: &PathGuard, root: &Path) -> bool {
    use crate::batch_planner_hook::{MultiFileProposal, PlanRejectReason};
    use crate::edit_plan::EditPlan;
    let planner: fn(
        &PathGuard,
        &Path,
        &str,
        &str,
        MultiFileProposal,
        PlanBudget,
        fn() -> RunnerControlSignal,
    ) -> Result<EditPlan, PlanRejectReason> = coordinate_batch;
    let proposal = MultiFileProposal { targets: vec![] };
    let budget = PlanBudget {
        max_ram_mb: 128,
        used_ram_mb: 0,
        max_files: 10,
    };
    let stopped = matches!(
        planner(guard, root, "demo", "rust", proposal, budget, || {
            RunnerControlSignal::Pause
        }),
        Err(PlanRejectReason::EngineUnavailable)
    );

    let _stage: fn(&PathGuard, &Path, EditPlan) -> Result<PendingBatch, PlanRejectReason> =
        PendingBatch::stage;
    let _approval: fn(
        &PathGuard,
        &Path,
        &PendingBatch,
        &[String],
        PlanBudget,
        &mut CompilerDriver,
        Arc<AtomicBool>,
        fn() -> RunnerControlSignal,
    ) -> (BatchStatus, Vec<BatchDiagnostic>) = crate::engine_runner::finish_approved_code_edit;

    let mut grammar = GrammarGuard::new(GrammarPolicy::default());
    let grammar_ok = grammar.advance("```rust").is_ok()
        && !grammar.can_finish()
        && grammar.advance("fn answer() {").is_ok()
        && !grammar.permits("]", false);
    let mut gate = ChunkGate::new(2);
    let mut verifier = SpeculativeVerifier::new(VerifierConfig::default());
    let mut draft = DraftSpan::default();
    let verified = draft
        .push(
            0,
            TokenEvidence {
                confidence: 1.0,
                margin: 1.0,
            },
        )
        .is_ok()
        && verifier.verify(&draft, &mut gate, true, |_| Some("ready")) == VerifyVerdict::Accepted;
    use crate::artifact_verifier::{verify_artifact, ArtifactManifest, VerifyFailureReason};
    let integrity = verify_artifact(
        guard,
        &ArtifactManifest {
            schema_version: "1".into(),
            artifacts: Default::default(),
        },
        "probe",
        &root.join("../outside-model"),
    );
    stopped
        && grammar_ok
        && verified
        && integrity.failure_reason == Some(VerifyFailureReason::PathBlocked)
}

pub fn audit_kv_budget() -> bool {
    let request = AttentionRequest {
        layer_count: 2,
        query_heads: 2,
        kv_heads: 1,
        head_width: 2,
        window: 8,
        pinned_anchors: 1,
    };
    AttentionPlan::build(request, 256).is_ok_and(|p| p.mode() == AttentionMode::FullWindow)
        && AttentionPlan::build(request, 64).is_ok_and(|p| {
            p.mode() == AttentionMode::PinnedAnchorPlusRing
                && p.active_slots(1) == Some(2)
                && p.active_slots(2).is_none()
        })
        && AttentionPlan::build(request, 0)
            .is_ok_and(|p| p.mode() == AttentionMode::CompactFallback)
}

pub fn run_pre_release_checks_with_root(guard: &PathGuard, root: &Path) -> bool {
    if !audit_wiring(guard, root) || !audit_kv_budget() {
        return false;
    }

    #[cfg(feature = "release_gate")]
    {
        use crate::release_gate::{
            ipc_no_localhost_audit::{audit_sources, AuditSource},
            pr_boundary_check::check_diff_paths_with_guard,
        };

        let clean_diff = vec![
            "core/release_gate/pr_boundary_check.rs".to_owned(),
            "app_ui_windows/src/App.tsx".to_owned(),
            "local_paths/release_gates/.gitkeep".to_owned(),
        ];
        let mixed_legacy_diff = vec![
            "src/App.tsx".to_owned(),
            "app_ui_windows/src/App.tsx".to_owned(),
        ];
        let clean_report = check_diff_paths_with_guard(&clean_diff, guard);
        let mixed_report = check_diff_paths_with_guard(&mixed_legacy_diff, guard);
        if !clean_report.passed || mixed_report.passed {
            return false;
        }

        let clean_ipc = audit_sources(&[
            AuditSource {
                label: "bridge.ts",
                content: "export const invokeDesktop = (cmd: string) => (window as any).__TAURI__.core.invoke(cmd);",
            },
            AuditSource {
                label: "bridge.rs",
                content: "pub fn release_readiness_summary() -> bool { true }",
            },
        ]);
        if !clean_ipc.passed {
            return false;
        }
    }

    true
}

pub fn run_pre_release_checks() -> bool {
    let Ok(temp) = tempfile::tempdir() else {
        return false;
    };
    let Ok(root) = temp.path().canonicalize() else {
        return false;
    };
    let guard = PathGuard::new(root.clone(), None);
    run_pre_release_checks_with_root(&guard, &root)
}
