#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod workspace_ipc;

use bridge::HostState;
use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let root = app.path().app_local_data_dir()?;
            let resources = app.path().resource_dir()?;
            app.manage(HostState::new(root, &resources).map_err(std::io::Error::other)?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bridge::get_snapshot,
            bridge::runtime_readiness,
            bridge::release_readiness_summary,
            bridge::set_engine_power,
            bridge::set_engine_ram_cap,
            bridge::workspace_action,
            bridge::handle_chat_message,
            bridge::cancel_chat_message,
            bridge::pick_local_folder,
            bridge::read_local_file,
            bridge::scan_project_diagnostics,
            bridge::get_batch_review,
            bridge::resolve_batch_review,
            bridge::get_training_internet_enabled,
            bridge::set_training_internet_enabled,
            bridge::list_web_workflows,
            bridge::learn_web_workflow,
            bridge::reindex_web_workflow,
            bridge::remove_web_workflow,
            bridge::research_web_topic,
            bridge::learn_repo_snippets,
            bridge::get_self_improvement_enabled,
            bridge::get_self_improvements_state,
            bridge::set_self_improvement_enabled,
            bridge::run_self_improvement_check,
            bridge::record_self_correction,
            bridge::apply_self_improvement_proposal,
            bridge::dismiss_self_improvement_proposal,
            bridge::self_learning_status,
            bridge::record_typo_correction,
            bridge::record_rejected_intent,
            bridge::record_diff_decision,
            bridge::record_baseline_regression,
            bridge::get_latest_thinking,
            bridge::get_auto_learning_status,
            bridge::run_self_search_upgrade,
            bridge::get_dataset_stats,
        ])
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                window.state::<HostState>().shutdown();
            }
        })
        .run(tauri::generate_context!())
        .expect("could not start the embedded workbench");
}
