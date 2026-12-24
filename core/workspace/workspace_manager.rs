use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceRecord {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub default_lang: String,
    pub root_dir: String,
    pub isolated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspacesRegistry {
    pub schema_version: String,
    pub active_workspace_id: String,
    pub workspaces: Vec<WorkspaceRecord>,
}

/// Phase 11: Manages isolated per-workspace caches, overrides, and backup folders.
pub fn load_registry(registry_path: &Path) -> Result<WorkspacesRegistry, String> {
    let raw = fs::read_to_string(registry_path).map_err(|e| e.to_string())?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

pub fn create_isolated_workspace(base_dir: &Path, id: &str, name: &str, platform: &str, lang: &str) -> Result<WorkspaceRecord, String> {
    let safe_id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    if safe_id.is_empty() {
        return Err("Workspace ID cannot be empty.".into());
    }
    let ws_dir = base_dir.join(&safe_id);
    fs::create_dir_all(ws_dir.join("backups")).map_err(|e| e.to_string())?;
    fs::write(ws_dir.join("project_graph.json"), "{ \"nodes\": [] }\n").map_err(|e| e.to_string())?;
    fs::write(ws_dir.join("animations.index.json"), "{ \"entries\": [] }\n").map_err(|e| e.to_string())?;
    fs::write(ws_dir.join("dirty_files.txt"), "# Workspace dirty files\n").map_err(|e| e.to_string())?;
    fs::write(
        ws_dir.join("restricted_paths.override.json"),
        "{\n  \"mode\": \"extend_global_only\",\n  \"additional_restricted_paths\": []\n}\n",
    )
    .map_err(|e| e.to_string())?;

    Ok(WorkspaceRecord {
        id: safe_id.clone(),
        name: name.into(),
        platform: platform.into(),
        default_lang: lang.into(),
        root_dir: format!("local_paths/workspaces/{safe_id}"),
        isolated: true,
    })
}
