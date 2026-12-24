use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use winengine_core::cmd_session::{run_cmd_session, CmdSessionRequest, CmdSessionResult};
use winengine_core::capability_sandbox::check_plugin_capabilities;
use winengine_core::diff_builder::{build_diff, FileDiff};
use winengine_core::execution_loop::ExecutionLoop;
use winengine_core::export_packager::{build_sanitized_export, ExportPackageManifest};
use winengine_core::path_guard::PathGuard;
use winengine_core::ram_degradation::{evaluate_ram_ladder, RamStatus};
use winengine_core::artifact_verifier::ArtifactManifest;
use winengine_core::chat_bridge::{handle_chat_turn, ChatTurnRequest, ChatTurnResponse};
use winengine_core::model_scaffolder::{scaffold_local_model, ScaffoldResult};
use winengine_core::model_spec::LocalModelSpec;
use winengine_core::rollback_manager::{rollback_to_snapshot, RollbackResult};
use winengine_core::safe_import::{run_safe_import, SafeImportResult};
use winengine_core::switch_guard::{validate_workspace_switch, SwitchGuardCheck};

pub struct HostState {
    pub workspace_root: PathBuf,
    pub guard: Mutex<PathGuard>,
    pub exec_loop: Mutex<ExecutionLoop>,
    pub max_ram_mb: Mutex<u32>,
    pub engine_state: Mutex<String>,
    pub cmd_cancel: Mutex<Arc<AtomicBool>>,
}

impl HostState {
    pub fn new(root: PathBuf) -> Self {
        Self {
            workspace_root: root.clone(),
            guard: Mutex::new(PathGuard::new(root, None)),
            exec_loop: Mutex::new(ExecutionLoop::new()),
            max_ram_mb: Mutex::new(1024),
            engine_state: Mutex::new("OFF".to_string()),
            cmd_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
        }
    }
}

#[tauri::command]
pub fn get_ram_status(state: tauri::State<HostState>, used_mb: u32) -> RamStatus {
    let cap = *state.max_ram_mb.lock().unwrap();
    evaluate_ram_ladder(used_mb, cap, 4096)
}

#[tauri::command]
pub fn add_restricted_path(state: tauri::State<HostState>, entry: String) -> Result<Vec<String>, String> {
    let mut guard = state.guard.lock().unwrap();
    guard.add_restricted(&entry)?;
    Ok(guard.restricted_paths().to_vec())
}

#[tauri::command]
pub fn check_workspace_switch(
    has_active_lease: bool,
    has_dirty_files: bool,
    mid_write: bool,
) -> SwitchGuardCheck {
    validate_workspace_switch(has_active_lease, has_dirty_files, mid_write)
}

#[tauri::command]
pub fn verify_plugin_caps(capabilities: Vec<String>) -> Result<(), String> {
    check_plugin_capabilities(&capabilities)
}

#[tauri::command]
pub fn build_diff_preview(
    relative_path: String,
    snapshot_id: Option<String>,
    before: String,
    after: String,
) -> FileDiff {
    build_diff(&relative_path, snapshot_id, &before, &after)
}

#[tauri::command]
pub fn restore_backup_snapshot(
    state: tauri::State<HostState>,
    snapshot_path: String,
    target_path: String,
) -> Result<RollbackResult, String> {
    let guard = state.guard.lock().unwrap();
    let backup_root = state.workspace_root.join("local_paths/backups");
    rollback_to_snapshot(
        &guard,
        &backup_root,
        Path::new(&snapshot_path),
        Path::new(&target_path),
    )
}

#[tauri::command]
pub fn export_sanitized_workspace(
    state: tauri::State<HostState>,
    workspace_id: String,
    files: Vec<(String, String)>,
) -> ExportPackageManifest {
    let guard = state.guard.lock().unwrap();
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    build_sanitized_export(&workspace_id, &guard, &state.workspace_root, &borrowed)
}

#[tauri::command]
pub fn safe_import_artifact(
    state: tauri::State<HostState>,
    manifest: ArtifactManifest,
    artifact_id: String,
    incoming_path: String,
    target_path: String,
) -> SafeImportResult {
    let guard = state.guard.lock().unwrap();
    let staging_dir = state.workspace_root.join("local_paths/rom_cache/staging");
    let backup_dir = state.workspace_root.join("local_paths/backups");
    let quarantine_root = state.workspace_root.join("local_paths/quarantine");
    run_safe_import(
        &guard,
        &state.workspace_root,
        &manifest,
        &artifact_id,
        Path::new(&incoming_path),
        Path::new(&target_path),
        &staging_dir,
        &backup_dir,
        &quarantine_root,
    )
}

#[tauri::command]
pub fn scaffold_model(
    state: tauri::State<HostState>,
    spec: LocalModelSpec,
) -> Result<ScaffoldResult, String> {
    let guard = state.guard.lock().unwrap();
    let models_root = state.workspace_root.join("local_paths/models");
    scaffold_local_model(&guard, &models_root, &spec)
}

#[tauri::command]
pub fn handle_chat_message(
    state: tauri::State<HostState>,
    request: ChatTurnRequest,
) -> ChatTurnResponse {
    let guard = state.guard.lock().unwrap();
    handle_chat_turn(&guard, &state.workspace_root, &request)
}

#[tauri::command]
pub fn set_engine_power(state: tauri::State<HostState>, action: String) -> Result<String, String> {
    let mut cur = state.engine_state.lock().unwrap();
    let next = match action.trim().to_uppercase().as_str() {
        "ON" => "RUNNING",
        "PAUSE" if *cur == "RUNNING" => "PAUSED",
        "RESUME" if *cur == "PAUSED" => "RUNNING",
        "OFF" | "SHUTDOWN" => {
            state.cmd_cancel.lock().unwrap().store(true, Ordering::SeqCst);
            "OFF"
        }
        _ => return Err("Power action is not valid in the current state.".to_string()),
    };
    *cur = next.to_string();
    Ok(cur.clone())
}

#[tauri::command]
pub fn run_background_cmd(
    state: tauri::State<HostState>,
    request: CmdSessionRequest,
) -> CmdSessionResult {
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut active = state.cmd_cancel.lock().unwrap();
        active.store(true, Ordering::SeqCst);
        *active = Arc::clone(&flag);
    }
    let guard = state.guard.lock().unwrap().clone();
    run_cmd_session(&guard, &state.workspace_root, &request, flag)
}

#[tauri::command]
pub fn stop_background_cmd(state: tauri::State<HostState>) -> bool {
    state.cmd_cancel.lock().unwrap().store(true, Ordering::SeqCst);
    true
}


