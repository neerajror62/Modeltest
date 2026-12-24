#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;

use bridge::HostState;
use std::env;

fn main() {
    let workspace_root = env::current_dir().unwrap_or_default();
    let host_state = HostState::new(workspace_root);

    tauri::Builder::default()
        .manage(host_state)
        .invoke_handler(tauri::generate_handler![
            bridge::get_ram_status,
            bridge::add_restricted_path,
            bridge::check_workspace_switch,
            bridge::verify_plugin_caps,
            bridge::build_diff_preview,
            bridge::restore_backup_snapshot,
            bridge::export_sanitized_workspace,
            bridge::safe_import_artifact,
            bridge::scaffold_model,
            bridge::handle_chat_message,
            bridge::set_engine_power,
            bridge::run_background_cmd,
            bridge::stop_background_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("error while running WinEngine Workbench");
}
