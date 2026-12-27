//! `winengine-core`: Local-first, low-RAM modular AI coding engine (Phases 0–30).
//! Strictly Rust with zero TypeScript inside `core/`.

#[path = "../security/path_guard.rs"]
pub mod path_guard;
#[path = "../security/redactor.rs"]
pub mod redactor;
#[path = "../security/backup_gate.rs"]
pub mod backup_gate;

#[path = "../router/hierarchical_router.rs"]
pub mod hierarchical_router;
#[path = "../router/extension_verifier.rs"]
pub mod extension_verifier;

#[path = "../audit/symbol_auditor.rs"]
pub mod symbol_auditor;
#[path = "../audit/bracket_checker.rs"]
pub mod bracket_checker;

#[path = "../generator/skeleton_builder.rs"]
pub mod skeleton_builder;

#[path = "../compiler/partition_pool.rs"]
pub mod partition_pool;
#[path = "../compiler/watchdog.rs"]
pub mod watchdog;
#[path = "../compiler/error_normalizer.rs"]
pub mod error_normalizer;
#[path = "../compiler/project_scanner.rs"]
pub mod project_scanner;

#[path = "../terminal/command_allowlist.rs"]
pub mod command_allowlist;
#[path = "../terminal/patch_applier.rs"]
pub mod patch_applier;

#[path = "../lifecycle/sync_scheduler.rs"]
pub mod sync_scheduler;
#[path = "../lifecycle/provenance_controller.rs"]
pub mod provenance_controller;
#[path = "../lifecycle/ram_degradation.rs"]
pub mod ram_degradation;

#[path = "../runtime/model_loader.rs"]
pub mod model_loader;
#[path = "../runtime/kv_cache_manager.rs"]
pub mod kv_cache_manager;
#[path = "../runtime/execution_loop.rs"]
pub mod execution_loop;

#[path = "../context/context_assembler.rs"]
pub mod context_assembler;
#[path = "../context/token_budgeter.rs"]
pub mod token_budgeter;

#[path = "../tools/tool_parser.rs"]
pub mod tool_parser;
#[path = "../tools/schema_validator.rs"]
pub mod schema_validator;
#[path = "../tools/loop_breaker.rs"]
pub mod loop_breaker;

#[path = "../helpers/math_helper.rs"]
pub mod math_helper;
#[path = "../helpers/line_offset_tracker.rs"]
pub mod line_offset_tracker;
#[path = "../helpers/dirty_sync.rs"]
pub mod dirty_sync;

#[path = "../state/task_journal.rs"]
pub mod task_journal;
#[path = "../state/audit_logger.rs"]
pub mod audit_logger;
#[path = "../state/crash_recovery.rs"]
pub mod crash_recovery;

#[path = "../workspace/workspace_manager.rs"]
pub mod workspace_manager;
#[path = "../workspace/switch_guard.rs"]
pub mod switch_guard;
#[path = "../workspace/cache_promoter.rs"]
pub mod cache_promoter;

#[path = "../plugins/plugin_loader.rs"]
pub mod plugin_loader;
#[path = "../plugins/capability_sandbox.rs"]
pub mod capability_sandbox;
#[path = "../plugins/plugin_lifecycle.rs"]
pub mod plugin_lifecycle;

#[path = "../review/diff_builder.rs"]
pub mod diff_builder;
#[path = "../review/rollback_manager.rs"]
pub mod rollback_manager;
#[path = "../review/export_packager.rs"]
pub mod export_packager;

#[path = "../integrity/artifact_verifier.rs"]
pub mod artifact_verifier;
#[path = "../integrity/quarantine_vault.rs"]
pub mod quarantine_vault;
#[path = "../integrity/safe_import.rs"]
pub mod safe_import;

#[path = "../custom_phase/spec_parser.rs"]
pub mod custom_phase_spec_parser;
#[path = "../custom_phase/scope_lock.rs"]
pub mod scope_lock;
#[path = "../custom_phase/executor.rs"]
pub mod custom_phase_executor;

#[path = "../cleanup/reset_planner.rs"]
pub mod reset_planner;
#[path = "../cleanup/safe_wiper.rs"]
pub mod safe_wiper;
#[path = "../cleanup/uninstall_manifest.rs"]
pub mod uninstall_manifest;

#[path = "../portability/bundle_builder.rs"]
pub mod bundle_builder;
#[path = "../portability/bundle_inspector.rs"]
pub mod bundle_inspector;
#[path = "../portability/bundle_unpacker.rs"]
pub mod bundle_unpacker;

#[path = "../model_creator/model_spec.rs"]
pub mod model_spec;
#[path = "../model_creator/scaffolder.rs"]
pub mod model_scaffolder;
#[path = "../model_creator/chat_bridge.rs"]
pub mod chat_bridge;

#[path = "../model_core/tensor_layout.rs"]
pub mod tensor_layout;
#[path = "../model_core/tokenizer_engine.rs"]
pub mod tokenizer_engine;
#[path = "../model_core/transformer_block.rs"]
pub mod transformer_block;
#[path = "../model_core/sampling_engine.rs"]
pub mod sampling_engine;
#[path = "../model_core/engine_runner.rs"]
pub mod engine_runner;
#[path = "../model_core/rope_gqa.rs"]
pub mod rope_gqa;
#[path = "../model_core/quant_kernels.rs"]
pub mod quant_kernels;
#[path = "../model_core/kv_ring.rs"]
pub mod kv_ring;
#[path = "../model_core/stream_decoder.rs"]
pub mod stream_decoder;

#[path = "../terminal_host/output_filter.rs"]
pub mod output_filter;
#[path = "../terminal_host/cmd_session.rs"]
pub mod cmd_session;







#[path = "../model_core/memory_ledger.rs"]
pub mod memory_ledger;
#[path = "../model_core/lang_rulebook.rs"]
pub mod lang_rulebook;
#[path = "../model_core/compiler_driver.rs"]
pub mod compiler_driver;
#[path = "../model_core/fusion_kernels.rs"]
pub mod fusion_kernels;
#[path = "../model_core/intent_router.rs"]
pub mod intent_router;
#[path = "../model_core/action_executor.rs"]
pub mod action_executor;
#[path = "../model_core/language_detector.rs"]
pub mod language_detector;
#[path = "../model_core/folder_workflow_scanner.rs"]
pub mod folder_workflow_scanner;
#[path = "../model_core/plan_first_planner.rs"]
pub mod plan_first_planner;
#[path = "../model_core/hindi_locale.rs"]
pub mod hindi_locale;
#[path = "../model_core/repo_graph.rs"]
pub mod repo_graph;
#[path = "../model_core/symbol_index.rs"]
pub mod symbol_index;
#[path = "../model_core/improvement_advisor.rs"]
pub mod improvement_advisor;
#[path = "../model_core/self_improvement.rs"]
pub mod self_improvement;
#[path = "../model_core/web_workflow_trainer.rs"]
pub mod web_workflow_trainer;

#[path = "../batch_edit/edit_plan.rs"]
pub mod edit_plan;
#[path = "../batch_edit/conflict_guard.rs"]
pub mod conflict_guard;
#[path = "../batch_edit/batch_applier.rs"]
pub mod batch_applier;
#[path = "../model_core/batch_planner_hook.rs"]
pub mod batch_planner_hook;
#[path = "../model_core/chunk_gate.rs"]
pub mod chunk_gate;

#[path = "../model_core/attention_planner.rs"]
pub mod attention_planner;
#[path = "../model_core/grammar_guard.rs"]
pub mod grammar_guard;
#[path = "../model_core/speculative_verifier.rs"]
pub mod speculative_verifier;
#[path = "../model_core/model_telemetry_sink.rs"]
pub(crate) mod model_telemetry_sink;

#[cfg(feature = "weights_runtime")]
#[path = "../weights_runtime/weight_loader.rs"]
pub mod weight_loader;
#[cfg(feature = "weights_runtime")]
#[path = "../weights_runtime/vocab_bridge.rs"]
pub mod vocab_bridge;
#[cfg(feature = "weights_runtime")]
#[path = "../weights_runtime/runtime_self_check.rs"]
pub mod runtime_self_check;
#[cfg(feature = "verify_gate")]
#[path = "../verify_gate/wiring_audit.rs"]
pub mod wiring_audit;
#[cfg(feature = "verify_gate")]
#[path = "../verify_gate/smoke_runner.rs"]
pub mod smoke_runner;

#[cfg(feature = "release_gate")]
#[path = "../release_gate"]
pub mod release_gate {
    #[path = "pr_boundary_check.rs"]
    pub mod pr_boundary_check;
    #[path = "ipc_no_localhost_audit.rs"]
    pub mod ipc_no_localhost_audit;
}

#[path = "../registry/language_registry.rs"]
pub mod language_registry;

#[path = "../ast_tools/mod.rs"]
pub mod ast_tools;

#[path = "../verify/pipeline.rs"]
pub mod verify_pipeline;

#[path = "../memory_log/verified_log.rs"]
pub mod verified_log;

#[path = "../memory_log/recorder.rs"]
pub mod verified_recorder;

#[path = "../memory_log/auto_learn.rs"]
pub mod auto_learn;

#[path = "../model_core/thinking_engine.rs"]
pub mod thinking_engine;

#[path = "../model_core/auto_learning_engine.rs"]
pub mod auto_learning_engine;
