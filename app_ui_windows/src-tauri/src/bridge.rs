use crate::workspace_ipc::{active, WorkspaceAction, WorkspaceIo};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
};
use tauri::Manager;
use winengine_core::auto_learn::{auto_learn, GithubFetcher};
use winengine_core::verified_recorder::AppliedBatch;
use winengine_core::{
    action_executor::{execute_intent_detailed, ActionExecutionContext},
    batch_applier::{BatchStatus, PendingBatch},
    batch_planner_hook::PlanBudget,
    chat_bridge::{
        get_training_internet_enabled as bridge_get_training_internet,
        learn_repo_snippets_via_bridge, learn_web_workflow_via_bridge,
        reindex_web_workflow_via_bridge, remove_web_workflow_via_bridge,
        research_web_topic_via_bridge, resolve_with_last_turn, sanitize_assistant_reply, scoped_conversational_reply,
        set_training_internet_setting,
    },
    compiler_driver::{BatchCheckStatus, BatchDiagnostic, CompilerDriver},
    engine_runner::{
        collect_workspace_file_summary, finish_approved_code_edit, prepare_turn_context_with_file,
        run_chat_generation_with_file, run_scoped_batch_generation, BatchDraftScope,
        RunnerControlSignal,
    },
    hindi_locale::normalize_for_intent_routing,
    intent_router::{parse_user_intent, IntentContext, UserIntent},
    path_guard::PathGuard,
    project_scanner::{scan_folder, scan_workspace, ProjectScanReport},
    runtime_self_check::{readiness_check, EmbeddedRuntime, Readiness},
    sampling_engine::SamplingConfig,
    self_improvement::{
        apply_improvement_proposal, dismiss_improvement_proposal, record_compile_scan_feedback,
        record_correction_lesson, record_diff_review_feedback, run_self_improvement_audit,
        set_self_improvement_enabled as store_self_improvement_enabled, DiffFeedbackDecision,
        LearnedPatternsStore, SelfImprovementsStore,
    },
    smoke_runner::{run_offline_smoke, BridgeSources},
    web_workflow_trainer::{
        RepoFileSnippet, WebWorkflowActionReply, WebWorkflowEntry, WebWorkflowStore,
    },
    weight_loader::MountError,
};

const CONFIG: &str = include_str!("../tauri.conf.json");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Power {
    Off,
    Running,
    Paused,
}
impl Power {
    fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Running => "RUNNING",
            Self::Paused => "PAUSED",
        }
    }
}

struct Engine {
    power: Power,
    epoch: u64,
    cap_mb: u32,
    model: Option<Arc<EmbeddedRuntime>>,
    error: Option<MountError>,
    turn: Option<u32>,
    cancelled: std::collections::VecDeque<u32>,
    batch_stop: Option<Arc<AtomicBool>>,
}
impl Engine {
    fn stop(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.power = Power::Off;
        self.model = None;
        self.error = None;
        if let Some(stop) = &self.batch_stop {
            stop.store(true, Ordering::SeqCst);
        }
    }
}

pub struct HostState {
    workspace_root: PathBuf,
    local_folder: Mutex<Option<PathBuf>>,
    engine: Mutex<Engine>,
    workspace: Mutex<WorkspaceIo>,
    exclusive: AtomicBool,
    pending_batch: Mutex<Option<(u32, PendingBatch)>>,
    batch_revision: AtomicU32,
    diagnostics: Mutex<Vec<BatchDiagnostic>>,
    verify_running: Arc<AtomicBool>,
    gate_passed: bool,
}

struct Exclusive<'a>(&'a AtomicBool);
impl Drop for Exclusive<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl HostState {
    pub fn new(root: PathBuf, resources: &Path) -> Result<Self, String> {
        crate::workspace_ipc::boot(&root, resources)?;
        let root = root
            .canonicalize()
            .map_err(|_| "Application storage is unavailable.")?;
        let gate_passed = run_offline_smoke(&BridgeSources {
            tauri_config: CONFIG,
            typescript_bridge: include_str!("../../host/bridge.ts"),
            command_registry: include_str!("main.rs"),
            package_json: include_str!("../../../package.json"),
        })
        .passed();
        Ok(Self {
            workspace_root: root,
            local_folder: Mutex::new(None),
            engine: Mutex::new(Engine {
                power: Power::Off,
                epoch: 0,
                cap_mb: 1024,
                model: None,
                error: None,
                turn: None,
                cancelled: Default::default(),
                batch_stop: None,
            }),
            workspace: Mutex::new(WorkspaceIo::default()),
            exclusive: AtomicBool::new(false),
            pending_batch: Mutex::new(None),
            batch_revision: AtomicU32::new(0),
            diagnostics: Mutex::new(Vec::new()),
            verify_running: Arc::new(AtomicBool::new(false)),
            gate_passed,
        })
    }
    fn guard(&self) -> PathGuard {
        PathGuard::new(self.workspace_root.clone(), None)
    }
    fn acquire(&self) -> Result<Exclusive<'_>, String> {
        if self.exclusive.swap(true, Ordering::SeqCst) {
            return Err("Wait for the current operation to finish.".into());
        }
        Ok(Exclusive(&self.exclusive))
    }
    fn snapshot(&self) -> Result<Value, String> {
        let (power, cap, used) = {
            let e = self.engine.lock().unwrap_or_else(|e| e.into_inner());
            (
                e.power,
                e.cap_mb,
                e.model.as_ref().map_or(0, |m| m.used_mb()),
            )
        };
        self.workspace.lock().unwrap_or_else(|e| e.into_inner()).snapshot(
            &self.workspace_root,
            &self.guard(),
            power.label(),
            cap,
            used,
        )
    }
    fn publish(&self, batch: PendingBatch, epoch: u64, request: u32) -> bool {
        let engine = self.engine.lock().unwrap_or_else(|e| e.into_inner());
        if engine.power != Power::Running || engine.epoch != epoch || engine.turn != Some(request) {
            return false;
        }
        let mut pending = self.pending_batch.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_some() {
            return false;
        }
        let revision = self
            .batch_revision
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        *pending = Some((revision, batch));
        self.diagnostics.lock().unwrap_or_else(|e| e.into_inner()).clear();
        true
    }
    pub fn shutdown(&self) {
        self.engine.lock().unwrap_or_else(|e| e.into_inner()).stop();
        self.pending_batch.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.diagnostics.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

#[tauri::command]
pub fn get_snapshot(state: tauri::State<HostState>) -> Result<Value, String> {
    state.snapshot()
}

#[tauri::command]
pub fn runtime_readiness(state: tauri::State<HostState>) -> Readiness {
    let guard = state.guard();
    let lang = active(&state.workspace_root, &guard)
        .map(|(_, lang)| lang)
        .unwrap_or_default();
    let e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
    let mut readiness = readiness_check(&guard, e.model.as_deref(), &lang, e.cap_mb, e.error);
    if !state.gate_passed {
        readiness.ready = false;
        readiness.message = "The embedded runtime did not pass its offline checks.";
    }
    readiness
}

#[derive(Serialize)]
pub struct ReleaseReadinessSummary {
    ready: bool,
    notice: String,
}

#[tauri::command]
pub fn release_readiness_summary(state: tauri::State<HostState>) -> ReleaseReadinessSummary {
    let guard = state.guard();
    let lang = active(&state.workspace_root, &guard)
        .map(|(_, lang)| lang)
        .unwrap_or_default();
    let e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
    let readiness = readiness_check(&guard, e.model.as_deref(), &lang, e.cap_mb, e.error);
    let pre_release_ok = state.gate_passed
        && winengine_core::wiring_audit::run_pre_release_checks_with_root(
            &guard,
            &state.workspace_root,
        );
    let ready = pre_release_ok && readiness.ready;
    let notice = if !pre_release_ok {
        "Release checks need attention."
    } else if readiness.ready {
        "Windows build ready"
    } else if e.power == Power::Off {
        "Build checks passed · Engine off"
    } else {
        readiness.message
    };
    ReleaseReadinessSummary {
        ready,
        notice: notice.to_owned(),
    }
}

#[tauri::command]
pub async fn set_engine_power(app: tauri::AppHandle, action: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let mut message = None;
        let ok = match action.as_str() {
            "OFF" | "SHUTDOWN" => {
                state.shutdown();
                true
            }
            "PAUSE" => {
                let mut e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                if e.power != Power::Running {
                    false
                } else {
                    e.epoch = e.epoch.wrapping_add(1);
                    e.power = Power::Paused;
                    if let Some(stop) = &e.batch_stop {
                        stop.store(true, Ordering::SeqCst);
                    }
                    true
                }
            }
            "RESUME" => {
                let mut e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                if e.power != Power::Paused || e.model.is_none() {
                    false
                } else {
                    e.power = Power::Running;
                    true
                }
            }
            "ON" => {
                let _busy = state.acquire()?;
                let guard = state.guard();
                let (_, lang) = active(&state.workspace_root, &guard)?;
                let (epoch, cap_mb) = {
                    let e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                    if e.power != Power::Off {
                        return Err("The engine is already on.".into());
                    }
                    (e.epoch, e.cap_mb)
                };
                if !state.gate_passed {
                    message = Some("The embedded runtime did not pass its offline checks.");
                    false
                } else if !winengine_core::lang_rulebook::LanguageRulebook::load(&guard, &lang)
                    .is_ok_and(|book| !book.sections.is_empty())
                {
                    message = Some("No local rulebook is available for this workspace language.");
                    false
                } else {
                    let loaded = EmbeddedRuntime::mount(&guard, &state.workspace_root, cap_mb);
                    let mut e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                    if epoch != e.epoch || cap_mb != e.cap_mb {
                        false
                    } else {
                        match loaded {
                            Ok(model) => {
                                e.model = Some(Arc::new(model));
                                e.error = None;
                                e.power = Power::Running;
                                true
                            }
                            Err(error) => {
                                e.error = Some(error);
                                message = Some(error.notice());
                                false
                            }
                        }
                    }
                }
            }
            _ => false,
        };
        Ok(json!({"ok":ok,"message":message,"snapshot":state.snapshot()?}))
    })
    .await
    .map_err(|_| "Could not change engine power.".to_owned())?
}

#[tauri::command]
pub fn set_engine_ram_cap(state: tauri::State<HostState>, cap: u32) -> Result<Value, String> {
    let cap = cap.clamp(256, 32_768);
    let stopped = {
        let mut e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        if cap < e.cap_mb {
            if let Some(stop) = &e.batch_stop {
                stop.store(true, Ordering::SeqCst);
            }
        }
        e.cap_mb = cap;
        if e.model
            .as_ref()
            .is_some_and(|m| m.required_bytes > u64::from(cap) * 1024 * 1024)
        {
            e.stop();
            e.error = Some(MountError::RamLimit);
            true
        } else {
            false
        }
    };
    if stopped {
        state.pending_batch.lock().unwrap_or_else(|e| e.into_inner()).take();
        state.diagnostics.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    Ok(json!({"ok":true, "snapshot":state.snapshot()?}))
}

#[tauri::command]
pub fn workspace_action(
    state: tauri::State<HostState>,
    action: WorkspaceAction,
) -> Result<Value, String> {
    let readonly = matches!(
        action,
        WorkspaceAction::Tree
            | WorkspaceAction::Diffs
            | WorkspaceAction::Read { .. }
            | WorkspaceAction::Probe { .. }
    );
    let switching = matches!(action, WorkspaceAction::Switch { .. });
    let _exclusive = if readonly {
        None
    } else {
        Some(state.acquire()?)
    };
    if switching && state.pending_batch.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        return Err("Review or cancel the pending batch before switching workspaces.".into());
    }
    let mut result = state.workspace.lock().unwrap_or_else(|e| e.into_inner()).action(
        &state.workspace_root,
        state.guard(),
        action,
        false,
    )?;
    if switching {
        state.diagnostics.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    if !readonly {
        result["snapshot"] = state.snapshot()?;
    }
    Ok(result)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatReply {
    ok: bool,
    reply: String,
    affected_files: Vec<String>,
    has_diff: bool,
}
fn chat(ok: bool, reply: impl Into<String>) -> ChatReply {
    ChatReply {
        ok,
        reply: reply.into(),
        affected_files: Vec::new(),
        has_diff: false,
    }
}
fn chat_action(
    ok: bool,
    reply: impl Into<String>,
    affected_files: Vec<String>,
    has_diff: bool,
) -> ChatReply {
    ChatReply {
        ok,
        reply: reply.into(),
        affected_files,
        has_diff,
    }
}

#[tauri::command]
pub async fn handle_chat_message(
    app: tauri::AppHandle,
    request_id: u32,
    prompt: String,
    active_file_path: Option<String>,
) -> Result<ChatReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let prompt = prompt.trim();
        if prompt.is_empty() || prompt.len() > 16 * 1024 {
            return Ok(chat(false, "Enter a message up to 16 KB."));
        }
        let _busy = state.acquire()?;
        let guard = state.guard();
        let root = &state.workspace_root;
        let (workspace, lang) = active(root, &guard)?;
        let (model, epoch, budget) = {
            let mut e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
            let readiness = readiness_check(&guard, e.model.as_deref(), &lang, e.cap_mb, e.error);
            if e.power != Power::Running || !readiness.ready {
                return Ok(chat(
                    false,
                    if e.power == Power::Paused {
                        "Resume the engine to send a message."
                    } else {
                        readiness.message
                    },
                ));
            }
            let model = Arc::clone(e.model.as_ref().ok_or("Turn on the engine first.")?);
            if let Some(index) = e.cancelled.iter().position(|&id| id == request_id) {
                e.cancelled.remove(index);
                return Ok(chat(false, "Chat was cancelled."));
            }
            e.turn = Some(request_id);
            let budget = PlanBudget {
                max_ram_mb: e.cap_mb,
                used_ram_mb: model.used_mb(),
                max_files: winengine_core::edit_plan::DEFAULT_MAX_FILES,
            };
            (model, e.epoch, budget)
        };
        struct Turn<'a>(&'a Mutex<Engine>, u32);
        impl Drop for Turn<'_> {
            fn drop(&mut self) {
                let mut e = self.0.lock().unwrap_or_else(|e| e.into_inner());
                if e.turn == Some(self.1) {
                    e.turn = None;
                }
            }
        }
        let _turn = Turn(&state.engine, request_id);
        let poll = || {
            let e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
            if e.turn != Some(request_id) {
                return RunnerControlSignal::Cancel;
            }
            match e.power {
                Power::Off => RunnerControlSignal::Shutdown,
                Power::Paused => RunnerControlSignal::Pause,
                Power::Running if e.epoch == epoch && e.cap_mb >= budget.max_ram_mb => {
                    RunnerControlSignal::Continue
                }
                _ => RunnerControlSignal::Cancel,
            }
        };
        let prefix = format!("local_paths/workspaces/{workspace}/");
        let file = active_file_path.as_deref().and_then(|path| path.strip_prefix(&prefix));
        if let Some(path) = file {
            let managed = winengine_core::edit_plan::managed_workspace(&guard, root, &workspace)
                .map_err(|_| "The workspace is restricted.")?;
            winengine_core::edit_plan::checked_target(&guard, root, &managed, path)
                .map_err(|_| "The selected file is restricted or unavailable.")?;
        }

        let workspace_files = collect_workspace_file_summary(&guard, root, &workspace);
        let learned = LearnedPatternsStore::load_or_default(&guard, root);
        let typo_fixed = learned.apply_typo_corrections(prompt);
        // "isko fix karo" refers to the file named in the previous turn.
        let followed = resolve_with_last_turn(&guard, root, &workspace, &typo_fixed, &workspace_files);
        let normalized_prompt = normalize_for_intent_routing(&followed);
        let parsed_intent = parse_user_intent(
            &normalized_prompt,
            &IntentContext {
                guard: &guard,
                workspace_root: Some(root),
                workspace_id: &workspace,
                active_file: file,
                workspace_files: &workspace_files,
            },
        );
        let _thinking = run_thinking_pass(
            &guard,
            root,
            &ThinkingInput {
                raw_prompt: prompt,
                resolved_prompt: &followed,
                active_file: file,
                workspace_files: &workspace_files,
                intent: parsed_intent.as_ref(),
            },
        );
        let intent = match parsed_intent {
            Ok(intent) => intent,
            Err(reject) => {
                return Ok(chat(
                    false,
                    sanitize_assistant_reply(&reject.user_message()),
                ));
            }
        };

        let sampling = SamplingConfig {
            stop_tokens: model.vocab.stop_ids.clone(),
            max_new_tokens: 192,
            ..Default::default()
        };
        let weights_path = model.weights.path().to_string_lossy();
        let dirty_files = state.workspace.lock().unwrap_or_else(|e| e.into_inner()).dirty_relative_paths(&workspace);

        if let UserIntent::EditBatch { goal } = &intent {
            if state.pending_batch.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                return Ok(chat(false, "Apply or cancel the pending batch first."));
            }
            if let Some(rest) = goal.strip_prefix("/batch ") {
                let Some((names, task)) = rest.split_once('\n') else {
                    return Ok(chat(
                        false,
                        "Put the workspace file names on the first line and the edit request on the next.",
                    ));
                };
                let task = task.trim();
                let names: Vec<_> = names
                    .split_whitespace()
                    .take(budget.max_files + 1)
                    .map(|name| (name.to_owned(), vec![]))
                    .collect();
                if task.is_empty() {
                    return Ok(chat(false, "Describe the requested edits on the next line."));
                }
                let plan = BatchDraftScope::capture(&guard, root, &workspace, names, budget, &poll)
                    .and_then(|scope| {
                        run_scoped_batch_generation(
                            &guard,
                            root,
                            &scope,
                            &lang,
                            model.weights.layout(),
                            &model.vocab.tokenizer,
                            &model.weights.block(),
                            model.weights.projection(),
                            task,
                            model.context_tokens,
                            budget,
                            &sampling,
                            &weights_path,
                            &poll,
                        )
                    });
                if let Ok(batch) = plan {
                    let affected: Vec<String> = batch.paths().map(str::to_owned).collect();
                    if state.publish(batch, epoch, request_id) {
                        return Ok(chat_action(
                            true,
                            "Review the affected files before applying the batch.",
                            affected,
                            true,
                        ));
                    }
                }
                return Ok(chat(
                    false,
                    "Could not prepare a valid batch for these files.",
                ));
            }

            let exec = execute_intent_detailed(
                &intent,
                &ActionExecutionContext {
                    guard: &guard,
                    root,
                    workspace: &workspace,
                    active_lang: &lang,
                    active_file: file,
                    dirty_files: &dirty_files,
                    budget,
                    proposed_content: None,
                },
                prompt,
            );
            return Ok(match exec {
                Ok(mut outcome) => {
                    if let Some(batch) = outcome.pending_batch.take() {
                        if !state.publish(batch, epoch, request_id) {
                            return Ok(chat(
                                false,
                                "Could not stage this batch while another operation is pending.",
                            ));
                        }
                    }
                    let clean_reply = sanitize_assistant_reply(&outcome.result.reply);
                    chat_action(
                        true,
                        clean_reply,
                        outcome.result.affected_files,
                        outcome.result.has_diff,
                    )
                }
                Err(msg) => chat(false, sanitize_assistant_reply(&msg)),
            });
        }

        if !matches!(intent, UserIntent::AnswerOnly) {
            let exec = execute_intent_detailed(
                &intent,
                &ActionExecutionContext {
                    guard: &guard,
                    root,
                    workspace: &workspace,
                    active_lang: &lang,
                    active_file: file,
                    dirty_files: &dirty_files,
                    budget,
                    proposed_content: None,
                },
                prompt,
            );
            return Ok(match exec {
                Ok(outcome) => {
                    if !outcome.modified_contents.is_empty() {
                        let mut ws = state.workspace.lock().unwrap_or_else(|e| e.into_inner());
                        for (full_path, before, after) in outcome.modified_contents {
                            ws.record_diff(full_path, before, after);
                        }
                    }
                    let clean_reply = sanitize_assistant_reply(&outcome.result.reply);
                    if let Ok((mut memory, _)) = prepare_turn_context_with_file(
                        &guard,
                        root,
                        &workspace,
                        &lang,
                        file,
                        prompt,
                    ) {
                        memory.remember_fact(&guard, root, "language", &lang);
                        memory.record_turn(&guard, root, prompt, &clean_reply);
                        let _ = memory.save(&guard, root, &workspace);
                    }
                    chat_action(
                        true,
                        clean_reply,
                        outcome.result.affected_files,
                        outcome.result.has_diff,
                    )
                }
                Err(msg) => chat(false, sanitize_assistant_reply(&msg)),
            });
        }

        let diagnostics = std::mem::take(&mut *state.diagnostics.lock().unwrap_or_else(|e| e.into_inner()));
        let failed = diagnostics
            .iter()
            .filter(|d| d.status != BatchCheckStatus::Passed)
            .count();
        let mut request = prompt.to_owned();
        if let Some(path) = file {
            request.push_str(&format!("\nActive project file: {path}"));
        }
        if !diagnostics.is_empty() {
            request.push_str(&format!(
                "\nPrevious batch checks: {} passed; {} not passed.",
                diagnostics.len() - failed,
                failed
            ));
        }
        let result = run_chat_generation_with_file(
            &guard,
            root,
            &workspace,
            &lang,
            file,
            model.weights.layout(),
            &model.vocab.tokenizer,
            &model.weights.block(),
            model.weights.projection(),
            &request,
            model.context_tokens,
            model.inference_ram_mb(budget.max_ram_mb),
            &sampling,
            &weights_path,
            poll,
            None,
        );
        Ok(match result {
            Ok(result) if result.ok && !result.text.trim().is_empty() => {
                chat(true, sanitize_assistant_reply(&result.text))
            }
            Ok(result) if result.ok => chat(
                true,
                scoped_conversational_reply(prompt, file, &lang, &workspace_files),
            ),
            Ok(result) => chat(false, sanitize_assistant_reply(&result.user_notice)),
            Err(_) => chat(false, "Could not complete the local chat turn."),
        })
    })
    .await
    .map_err(|_| "Could not complete the local chat turn.".to_owned())?
}

#[tauri::command]
pub fn cancel_chat_message(state: tauri::State<HostState>, request_id: u32) {
    let mut e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
    if e.turn == Some(request_id) {
        e.turn = None;
    } else {
        // Cancel may reach IPC before a queued request starts its blocking work.
        if e.cancelled.len() >= 64 {
            e.cancelled.pop_front();
        }
        e.cancelled.push_back(request_id);
    }
}

#[derive(serde::Serialize)]
pub struct LocalFileEntry {
    name: String,
    path: String,
    kind: &'static str,
    children: Vec<LocalFileEntry>,
}

#[derive(serde::Serialize)]
pub struct LocalFolderSelection {
    name: String,
    tree: Vec<LocalFileEntry>,
}

fn local_folder_guard(state: &HostState, root: &Path) -> PathGuard {
    PathGuard::new(
        root.to_path_buf(),
        Some(
            state
                .workspace_root
                .join("local_paths/restricted_paths.json"),
        ),
    )
}

fn checked_local_path(guard: &PathGuard, root: &Path, path: &Path) -> Option<PathBuf> {
    let candidate = std::fs::canonicalize(path).ok()?;
    let local = candidate.strip_prefix(root).ok()?;
    let name = local.to_str()?.replace('\\', "/").to_ascii_lowercase();
    if name
        .split('/')
        .any(|part| part == ".git" || part == ".env" || part.starts_with(".env."))
        || [
            "chat_memory",
            "batch_plans",
            "models",
            "backups",
            "rom_cache",
            "journal",
            "logs",
            "quarantine",
            "terminals",
            "mounts",
            "plugins",
        ]
        .iter()
        .any(|area| {
            let private = format!("/local_paths/{area}/");
            format!("/{name}/").contains(&private)
                || format!(
                    "{}/",
                    winengine_core::path_guard::normalize_key(&candidate.to_string_lossy())
                )
                .contains(&private)
        })
    {
        return None;
    }
    if candidate
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            [
                "restricted_paths.json",
                "restricted_paths.override.json",
                "workspaces_registry.json",
                "plugins_registry.json",
            ]
            .iter()
            .any(|p| name.eq_ignore_ascii_case(p))
        })
    {
        return None;
    }
    guard
        .check_path(candidate.to_str()?)
        .allowed
        .then_some(candidate)
}

#[cfg(windows)]
fn list_local_folder(
    guard: &PathGuard,
    root: &Path,
    dir: &Path,
    depth: usize,
    remaining: &mut usize,
) -> Vec<LocalFileEntry> {
    if depth >= 64 {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut tree = Vec::new();
    for entry in entries.flatten() {
        if *remaining == 0 {
            break;
        }
        *remaining -= 1;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let Some(canonical) = checked_local_path(guard, root, &path) else {
            continue;
        };
        if canonical != path || (!kind.is_file() && !kind.is_dir()) {
            continue;
        }
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
            continue;
        };
        tree.push(LocalFileEntry {
            name,
            path: relative.replace('\\', "/"),
            kind: if kind.is_dir() { "dir" } else { "file" },
            children: if kind.is_dir() {
                list_local_folder(guard, root, &path, depth + 1, remaining)
            } else {
                Vec::new()
            },
        });
    }
    tree.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    tree
}

#[tauri::command]
pub async fn pick_local_folder(
    state: tauri::State<'_, HostState>,
) -> Result<Option<LocalFolderSelection>, String> {
    #[cfg(windows)]
    {
        let Some(folder) = rfd::AsyncFileDialog::new()
            .set_title("Open Project Folder")
            .pick_folder()
            .await
        else {
            return Ok(None);
        };
        let root = folder
            .path()
            .canonicalize()
            .map_err(|_| "Could not open this folder.")?;
        let guard = local_folder_guard(&state, &root);
        checked_local_path(&guard, &root, &root).ok_or("This folder is restricted.")?;
        let mut remaining = 5_000;
        let tree = list_local_folder(&guard, &root, &root, 0, &mut remaining);
        if remaining == 0 {
            return Err("Choose a smaller project folder.".into());
        }
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Local folder")
            .to_owned();
        *state
            .local_folder
            .lock()
            .map_err(|_| "Could not open this folder.")? = Some(root);
        Ok(Some(LocalFolderSelection { name, tree }))
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        Err("The desktop folder picker is available on Windows.".into())
    }
}

#[tauri::command]
pub fn read_local_file(
    state: tauri::State<HostState>,
    relative_path: String,
) -> Result<String, String> {
    use std::io::Read;
    let relative = Path::new(&relative_path);
    if !winengine_core::edit_plan::is_project_relative(&relative_path) {
        return Err("Could not open this file.".into());
    }
    let folder = state
        .local_folder
        .lock()
        .map_err(|_| "Could not open this file.")?;
    let root = folder.as_deref().ok_or("Open a project folder first.")?;
    let guard = local_folder_guard(&state, root);
    let requested = root.join(relative);
    let checked = checked_local_path(&guard, root, &requested).ok_or("This file is restricted.")?;
    if checked != requested || !checked.is_file() {
        return Err("Could not open this file.".into());
    }
    let mut text = String::new();
    std::fs::File::open(checked)
        .and_then(|file| file.take(250_001).read_to_string(&mut text))
        .map_err(|_| "Could not read this file.")?;
    if text.len() > 250_000 || text.contains('\0') {
        return Err("This file cannot be opened in the editor.".into());
    }
    Ok(text)
}

#[tauri::command]
pub fn scan_project_diagnostics(
    state: tauri::State<HostState>,
    use_local_folder: Option<bool>,
) -> Result<ProjectScanReport, String> {
    if use_local_folder.unwrap_or(false) {
        let folder = state
            .local_folder
            .lock()
            .map_err(|_| "Could not access the selected folder.")?;
        if let Some(root) = folder.as_deref() {
            let guard = local_folder_guard(&state, root);
            return scan_folder(&guard, root, root);
        }
    }
    let guard = state.guard();
    let (workspace, _) = active(&state.workspace_root, &guard)?;
    let report = scan_workspace(&guard, &state.workspace_root, &workspace)?;
    let top_area = report
        .errors
        .first()
        .or_else(|| report.unresolved.first())
        .map(|d| d.file_path.as_str());
    record_compile_scan_feedback(
        &guard,
        &state.workspace_root,
        report.scanned_files,
        report.errors.len(),
        report.unresolved.len(),
        top_area,
    );
    Ok(report)
}

#[derive(Serialize)]
pub struct BatchReviewSummary {
    revision: u32,
    paths: Vec<String>,
    workspace: String,
}

#[tauri::command]
pub fn get_batch_review(state: tauri::State<HostState>) -> Option<BatchReviewSummary> {
    let (workspace, _) = active(&state.workspace_root, &state.guard()).ok()?;
    let pending = state.pending_batch.lock().ok()?;
    let (revision, batch) = pending.as_ref()?;
    (workspace == batch.workspace()).then(|| BatchReviewSummary {
        revision: *revision,
        paths: batch.paths().map(str::to_owned).collect(),
        workspace,
    })
}

#[tauri::command]
pub async fn resolve_batch_review(
    app: tauri::AppHandle,
    revision: u32,
    apply: bool,
    dirty_paths: Vec<String>,
) -> Result<BatchStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        if dirty_paths.len() > 1024 || dirty_paths.iter().any(|p| p.len() > 240) {
            return Err("Too many open editor changes.".into());
        }
        let _busy = state.acquire()?;
        let root = &state.workspace_root;
        let guard = state.guard();
        let (workspace, _) = active(root, &guard)?;
        let (epoch, budget) = {
            let e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
            (
                e.epoch,
                PlanBudget {
                    max_ram_mb: e.cap_mb,
                    used_ram_mb: e.model.as_ref().map_or(0, |m| m.used_mb()),
                    max_files: winengine_core::edit_plan::DEFAULT_MAX_FILES,
                },
            )
        };
        let batch = {
            let mut pending = state.pending_batch.lock().unwrap_or_else(|e| e.into_inner());
            if !pending
                .as_ref()
                .is_some_and(|(id, batch)| *id == revision && batch.workspace() == workspace)
            {
                return Err("This batch is no longer available.".into());
            }
            pending.take().unwrap().1
        };
        let feedback_scope = batch.paths().next().unwrap_or(&workspace).to_owned();
        if !apply {
            record_diff_review_feedback(
                &guard,
                root,
                DiffFeedbackDecision::Rejected,
                &feedback_scope,
            );
            return Ok(batch.cancel(&guard, root, budget));
        }
        let stop = Arc::new(AtomicBool::new(false));
        state.engine.lock().unwrap_or_else(|e| e.into_inner()).batch_stop = Some(Arc::clone(&stop));
        let (status, diagnostics) = finish_approved_code_edit(
            &guard,
            root,
            &batch,
            &dirty_paths,
            budget,
            &mut CompilerDriver::default(),
            stop,
            || {
                let e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
                if e.power == Power::Running && e.epoch == epoch && e.cap_mb >= budget.max_ram_mb {
                    RunnerControlSignal::Continue
                } else {
                    RunnerControlSignal::Cancel
                }
            },
        );
        match status {
            BatchStatus::Applied => {
                record_diff_review_feedback(
                    &guard,
                    root,
                    DiffFeedbackDecision::Accepted,
                    &feedback_scope,
                );
            }
            BatchStatus::RolledBack | BatchStatus::RecoveryRequired => {
                record_diff_review_feedback(
                    &guard,
                    root,
                    DiffFeedbackDecision::RolledBack,
                    &feedback_scope,
                );
            }
            _ => {}
        }
        // Verification runs tests, so it is opt-in, off the review path, and single-flight.
        if status == BatchStatus::Applied
            && diagnostics.is_empty()
            && !state.verify_running.swap(true, Ordering::SeqCst)
        {
            let applied = AppliedBatch::capture(&batch);
            let (guard, root) = (state.guard(), root.clone());
            let flag = Arc::clone(&state.verify_running);
            std::thread::spawn(move || {
                struct ResetFlag(Arc<AtomicBool>);
                impl Drop for ResetFlag {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::SeqCst);
                    }
                }
                let _reset = ResetFlag(flag);
                if let Err(err) = applied.record(&guard, &root) {
                    eprintln!("Verified logging failed: {err}");
                }
            });
        }
        let mut e = state.engine.lock().unwrap_or_else(|e| e.into_inner());
        e.batch_stop = None;
        if e.epoch == epoch {
            *state.diagnostics.lock().unwrap_or_else(|e| e.into_inner()) = diagnostics;
            if matches!(status, BatchStatus::Conflict | BatchStatus::Unavailable) {
                *state.pending_batch.lock().unwrap_or_else(|e| e.into_inner()) = Some((revision, batch));
            }
        }
        Ok(status)
    })
    .await
    .map_err(|_| "Could not finish reviewing the batch.".to_owned())?
}

#[tauri::command]
pub fn get_training_internet_enabled(state: tauri::State<HostState>) -> bool {
    let guard = state.guard();
    bridge_get_training_internet(&guard, &state.workspace_root)
}

#[tauri::command]
pub fn set_training_internet_enabled(
    state: tauri::State<HostState>,
    enabled: bool,
) -> Result<bool, String> {
    let guard = state.guard();
    set_training_internet_setting(&guard, &state.workspace_root, enabled)
}

#[tauri::command]
pub fn list_web_workflows(state: tauri::State<HostState>) -> Result<Vec<WebWorkflowEntry>, String> {
    let guard = state.guard();
    let store = WebWorkflowStore::load_or_default(&guard, &state.workspace_root);
    Ok(store.entries)
}

#[tauri::command]
pub async fn learn_web_workflow(
    app: tauri::AppHandle,
    url: String,
    excerpt: Option<String>,
) -> Result<WebWorkflowActionReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let guard = state.guard();
        learn_web_workflow_via_bridge(&guard, &state.workspace_root, &url, excerpt.as_deref())
    })
    .await
    .map_err(|_| "Could not index this workflow link.".to_owned())
}

#[tauri::command]
pub async fn reindex_web_workflow(
    app: tauri::AppHandle,
    url: String,
) -> Result<WebWorkflowActionReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let guard = state.guard();
        reindex_web_workflow_via_bridge(&guard, &state.workspace_root, &url)
    })
    .await
    .map_err(|_| "Could not re-index this workflow link.".to_owned())
}

#[tauri::command]
pub fn remove_web_workflow(
    state: tauri::State<HostState>,
    url: String,
) -> Result<WebWorkflowActionReply, String> {
    let guard = state.guard();
    Ok(remove_web_workflow_via_bridge(
        &guard,
        &state.workspace_root,
        &url,
    ))
}

#[tauri::command]
pub async fn research_web_topic(
    app: tauri::AppHandle,
    query: String,
    notes: Option<String>,
) -> Result<WebWorkflowActionReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let guard = state.guard();
        research_web_topic_via_bridge(&guard, &state.workspace_root, &query, notes.as_deref())
    })
    .await
    .map_err(|_| "Could not research this topic.".to_owned())
}

#[tauri::command]
pub async fn learn_repo_snippets(
    app: tauri::AppHandle,
    url: String,
    snippets: Vec<RepoFileSnippet>,
) -> Result<WebWorkflowActionReply, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let guard = state.guard();
        learn_repo_snippets_via_bridge(&guard, &state.workspace_root, &url, &snippets)
    })
    .await
    .map_err(|_| "Could not index these repository snippets.".to_owned())
}

#[tauri::command]
pub fn get_self_improvement_enabled(state: tauri::State<HostState>) -> bool {
    let guard = state.guard();
    SelfImprovementsStore::load_or_default(&guard, &state.workspace_root).self_improvement_enabled
}

#[tauri::command]
pub fn get_self_improvements_state(
    state: tauri::State<HostState>,
) -> Result<SelfImprovementsStore, String> {
    let guard = state.guard();
    Ok(SelfImprovementsStore::load_or_default(&guard, &state.workspace_root))
}

#[tauri::command]
pub fn set_self_improvement_enabled(
    state: tauri::State<HostState>,
    enabled: bool,
) -> Result<SelfImprovementsStore, String> {
    let guard = state.guard();
    store_self_improvement_enabled(&guard, &state.workspace_root, enabled)
}

fn collect_auditable_files(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
) -> Result<Vec<(String, String)>, String> {
    let managed = winengine_core::edit_plan::managed_workspace(guard, root, workspace)
        .map_err(|_| "The workspace is restricted.")?;
    Ok(collect_workspace_file_summary(guard, root, workspace)
        .into_iter()
        .filter_map(|path| {
            let target = winengine_core::edit_plan::checked_target(guard, root, &managed, &path).ok()?;
            if std::fs::metadata(&target).ok()?.len() > 256 * 1024 {
                return None;
            }
            Some((path, std::fs::read_to_string(target).ok()?))
        })
        .collect())
}

/// Audits the active workspace, runs self-search + gated GitHub research, and creates reviewable proposals.
#[tauri::command]
pub async fn run_self_improvement_check(
    app: tauri::AppHandle,
) -> Result<SelfImprovementsStore, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let root = &state.workspace_root;
        let guard = state.guard();
        if !SelfImprovementsStore::load_or_default(&guard, root).self_improvement_enabled {
            return Err("Turn self-improvement on first.".to_owned());
        }
        let (workspace, _) = active(root, &guard)?;
        let files = collect_auditable_files(&guard, root, &workspace)?;
        if let Err(err) = core_self_search_upgrade(&guard, root, &files, &[], &GithubFetcher) {
            eprintln!("Self-search upgrade failed: {err}");
        }
        run_self_improvement_audit(&guard, root, &files)
    })
    .await
    .map_err(|_| "Could not run the self-improvement check.".to_owned())?
}

#[tauri::command]
pub fn record_self_correction(
    state: tauri::State<HostState>,
    prompt_pattern: String,
    wrong_intent: String,
    expected_intent: String,
) -> Result<SelfImprovementsStore, String> {
    if [&prompt_pattern, &wrong_intent, &expected_intent]
        .iter()
        .any(|v| v.len() > 512)
    {
        return Err("That correction is too long.".into());
    }
    let guard = state.guard();
    record_correction_lesson(
        &guard,
        &state.workspace_root,
        &prompt_pattern,
        &wrong_intent,
        &expected_intent,
    )?;
    Ok(SelfImprovementsStore::load_or_default(
        &guard,
        &state.workspace_root,
    ))
}

#[tauri::command]
pub fn apply_self_improvement_proposal(
    state: tauri::State<HostState>,
    proposal_id: String,
) -> Result<SelfImprovementsStore, String> {
    let guard = state.guard();
    apply_improvement_proposal(&guard, &state.workspace_root, &proposal_id)
}

#[tauri::command]
pub fn dismiss_self_improvement_proposal(
    state: tauri::State<HostState>,
    proposal_id: String,
) -> Result<SelfImprovementsStore, String> {
    let guard = state.guard();
    dismiss_improvement_proposal(&guard, &state.workspace_root, &proposal_id)
}

fn learned_summary_json(store: &LearnedPatternsStore) -> Value {
    let s = store.summary();
    json!({
        "weights_frozen": s.weights_frozen,
        "active_typo_rules": s.active_typo_rules,
        "active_rejected_guards": s.active_rejected_guards,
        "active_hints": s.active_hints,
        "quarantined_items": s.quarantined_items,
        "compile_scans": s.compile_scans,
        "diffs_accepted": s.diffs_accepted,
        "diffs_rejected": s.diffs_rejected,
        "diff_rollbacks": s.diff_rollbacks,
        "baseline_regressions": s.baseline_regressions,
    })
}

#[tauri::command]
pub fn self_learning_status(
    state: tauri::State<HostState>,
    prompt: Option<String>,
) -> Value {
    let guard = state.guard();
    let store = LearnedPatternsStore::load_or_default(&guard, &state.workspace_root);
    let summary = learned_summary_json(&store);
    let locale = winengine_core::hindi_locale::detect_locale(
        prompt.as_deref().unwrap_or("self learning status"),
    );
    let docs = WebWorkflowStore::load_or_default(&guard, &state.workspace_root).entries.len();
    let auto_status = core_auto_learning_status(&guard, &state.workspace_root);
    let message = format!(
        "{}\n- Mined AST repair rules: {}\n- Verified dataset samples: {} (train: {}, val: {})\n- Active session turns: {}",
        winengine_core::self_improvement::format_self_learning_status_with_docs(&store, locale, docs),
        auto_status.mined_rules_count,
        auto_status.dataset.verified_total,
        auto_status.dataset.train_count,
        auto_status.dataset.val_count,
        auto_status.session_turn_count,
    );
    json!({
        "summary": summary,
        "message": message,
    })
}

#[tauri::command]
pub fn record_typo_correction(
    state: tauri::State<HostState>,
    typo: String,
    canonical: String,
    confirmed: bool,
) -> Result<Value, String> {
    let guard = state.guard();
    let mut store = LearnedPatternsStore::load_or_default(&guard, &state.workspace_root);
    store.record_typo_correction(&typo, &canonical, confirmed);
    store.save(&guard, &state.workspace_root)?;
    Ok(learned_summary_json(&store))
}

#[tauri::command]
pub fn record_rejected_intent(
    state: tauri::State<HostState>,
    prompt_pattern: String,
    wrong_intent: String,
    preferred_intent: String,
) -> Result<Value, String> {
    let guard = state.guard();
    let mut store = LearnedPatternsStore::load_or_default(&guard, &state.workspace_root);
    store.record_rejected_intent(&prompt_pattern, &wrong_intent, &preferred_intent);
    store.save(&guard, &state.workspace_root)?;
    Ok(learned_summary_json(&store))
}

#[tauri::command]
pub fn record_diff_decision(
    state: tauri::State<HostState>,
    decision: DiffFeedbackDecision,
    scope: String,
) -> Result<Value, String> {
    let guard = state.guard();
    record_diff_review_feedback(&guard, &state.workspace_root, decision, &scope);
    let store = LearnedPatternsStore::load_or_default(&guard, &state.workspace_root);
    Ok(learned_summary_json(&store))
}

#[tauri::command]
pub fn record_baseline_regression(
    state: tauri::State<HostState>,
    metric_name: String,
    detail_note: String,
) -> Result<Value, String> {
    let guard = state.guard();
    let mut store = LearnedPatternsStore::load_or_default(&guard, &state.workspace_root);
    store.record_baseline_regression(&metric_name, &detail_note);
    store.save(&guard, &state.workspace_root)?;
    Ok(learned_summary_json(&store))
}

#[tauri::command]
pub fn get_latest_thinking(state: tauri::State<HostState>) -> Option<ThinkingReport> {
    let guard = state.guard();
    load_latest_thinking(&guard, &state.workspace_root)
}

#[tauri::command]
pub fn get_auto_learning_status(state: tauri::State<HostState>) -> AutoLearningStatus {
    let guard = state.guard();
    core_auto_learning_status(&guard, &state.workspace_root)
}

#[tauri::command]
pub async fn run_self_search_upgrade(
    app: tauri::AppHandle,
    extra_keywords: Option<Vec<String>>,
) -> Result<SelfSearchUpgradeReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<HostState>();
        let root = &state.workspace_root;
        let guard = state.guard();
        let (workspace, _) = active(root, &guard)?;
        let files = collect_auditable_files(&guard, root, &workspace)?;
        let keywords = extra_keywords.unwrap_or_default();
        core_self_search_upgrade(&guard, root, &files, &keywords, &GithubFetcher)
    })
    .await
    .map_err(|_| "Could not run self-search upgrade.".to_owned())?
}

#[tauri::command]
pub fn get_dataset_stats(state: tauri::State<HostState>) -> DatasetStats {
    dataset_stats(&state.workspace_root)
}
