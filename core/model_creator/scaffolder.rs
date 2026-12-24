//! Phase 19 — Isolated offline model scaffolder.
//! Creates `local_paths/models/<model_id>/` with manifest and config templates
//! strictly under canonical `PathGuard` enforcement.

use crate::model_spec::{validate_model_spec, LocalModelSpec};
use crate::path_guard::{normalize_key, PathGuard};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManifestTemplate {
    pub schema_version: String,
    pub model_id: String,
    pub architecture: String,
    pub quantization: String,
    pub context_limit: u32,
    pub max_ram_mb: u32,
    pub read_only_base: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRuntimeConfig {
    pub model_id: String,
    pub auto_start: bool,
    pub threads_hint: u8,
    pub context_limit: u32,
    pub max_ram_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScaffoldResult {
    pub model_id: String,
    pub relative_dir: String,
    pub created_files: Vec<String>,
    /// Short plain-language UI notice (no hashes or internal telemetry).
    pub user_notice: String,
}

/// Hard-deny check ensuring `local_paths/models/` is never mounted by compilers.
pub fn is_models_dir_path(raw_path: &str) -> bool {
    let key = normalize_key(raw_path);
    key == "local_paths/models"
        || key.starts_with("local_paths/models/")
        || key.contains("/local_paths/models/")
}

fn write_atomic_json<T: Serialize>(path: &Path, payload: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(payload)
        .map_err(|e| format!("Failed serializing model config: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = File::create(&tmp).map_err(|e| format!("Failed creating temp file: {e}"))?;
        f.write_all(&bytes).map_err(|e| format!("Failed writing temp file: {e}"))?;
        f.sync_all().map_err(|e| format!("Failed syncing temp file: {e}"))?;
    }
    fs::rename(&tmp, path).map_err(|e| format!("Failed saving model file: {e}"))
}

/// Creates an isolated offline model directory under `models_root/<model_id>/`
/// with manifest and runtime config templates.
pub fn scaffold_local_model(
    guard: &PathGuard,
    models_root: &Path,
    spec: &LocalModelSpec,
) -> Result<ScaffoldResult, String> {
    let valid = validate_model_spec(spec)
        .map_err(|_| "Model specification is invalid. Check model ID, architecture, quantization, context, and RAM limit.".to_string())?;

    let root_check = guard.check_path(&models_root.to_string_lossy());
    if !root_check.allowed {
        return Err("Models directory is blocked by PathGuard.".to_string());
    }

    let model_dir_candidate = models_root.join(&valid.model_id);
    let dir_check = guard.check_path(&model_dir_candidate.to_string_lossy());
    if !dir_check.allowed {
        return Err("Target model folder is blocked by PathGuard.".to_string());
    }

    let model_dir = Path::new(&dir_check.canonical_path);
    if model_dir.exists() {
        return Err("A local model with that ID already exists.".to_string());
    }

    fs::create_dir_all(model_dir).map_err(|e| format!("Failed creating model directory: {e}"))?;

    let manifest = ModelManifestTemplate {
        schema_version: "1.0.0".to_string(),
        model_id: valid.model_id.clone(),
        architecture: valid.architecture.clone(),
        quantization: valid.quantization.clone(),
        context_limit: valid.context_limit,
        max_ram_mb: valid.max_ram_mb,
        read_only_base: true,
        created_at: Utc::now().to_rfc3339(),
    };

    let config = ModelRuntimeConfig {
        model_id: valid.model_id.clone(),
        auto_start: false,
        threads_hint: 4,
        context_limit: valid.context_limit,
        max_ram_mb: valid.max_ram_mb,
    };

    let manifest_path = model_dir.join("manifest.json");
    let config_path = model_dir.join("config.json");
    write_atomic_json(&manifest_path, &manifest)?;
    write_atomic_json(&config_path, &config)?;

    let relative_dir = format!("local_paths/models/{}", valid.model_id);
    Ok(ScaffoldResult {
        model_id: valid.model_id,
        created_files: vec![
            format!("{relative_dir}/manifest.json"),
            format!("{relative_dir}/config.json"),
        ],
        relative_dir,
        user_notice: "Local model folder created in read-only offline mode.".to_string(),
    })
}
