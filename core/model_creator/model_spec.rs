//! Phase 19 — Local AI model creation parameter validator.
//! Strictly checks model ID, architecture tag, quantization label, context limit,
//! and `Max RAM (MB)` ceiling before scaffolding any offline model directory.

use serde::{Deserialize, Serialize};

const ALLOWED_ARCHITECTURES: &[&str] = &[
    "llama",
    "mistral",
    "qwen",
    "phi",
    "gemma",
    "deepseek",
    "custom_transformer",
];

const ALLOWED_QUANTIZATIONS: &[&str] = &[
    "Q4_K_M",
    "Q4_0",
    "Q5_K_M",
    "Q8_0",
    "F16",
];

const MIN_CONTEXT_TOKENS: u32 = 256;
const MAX_CONTEXT_TOKENS: u32 = 131_072;
const MIN_RAM_CEILING_MB: u32 = 256;
const MAX_RAM_CEILING_MB: u32 = 65_536;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalModelSpec {
    pub model_id: String,
    pub architecture: String,
    pub quantization: String,
    pub context_limit: u32,
    pub max_ram_mb: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelSpecError {
    InvalidModelId,
    UnsupportedArchitecture,
    UnsupportedQuantization,
    InvalidContextLimit,
    InvalidRamCeiling,
}

fn is_valid_model_id(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return false;
    }
    trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Validates and normalizes a `LocalModelSpec` before scaffolding under `local_paths/models/`.
pub fn validate_model_spec(raw: &LocalModelSpec) -> Result<LocalModelSpec, ModelSpecError> {
    let model_id = raw.model_id.trim().to_string();
    if !is_valid_model_id(&model_id) {
        return Err(ModelSpecError::InvalidModelId);
    }

    let arch_lower = raw.architecture.trim().to_ascii_lowercase();
    if !ALLOWED_ARCHITECTURES.contains(&arch_lower.as_str()) {
        return Err(ModelSpecError::UnsupportedArchitecture);
    }

    let quant_upper = raw.quantization.trim().to_ascii_uppercase();
    if !ALLOWED_QUANTIZATIONS.contains(&quant_upper.as_str()) {
        return Err(ModelSpecError::UnsupportedQuantization);
    }

    if raw.context_limit < MIN_CONTEXT_TOKENS || raw.context_limit > MAX_CONTEXT_TOKENS {
        return Err(ModelSpecError::InvalidContextLimit);
    }

    if raw.max_ram_mb < MIN_RAM_CEILING_MB || raw.max_ram_mb > MAX_RAM_CEILING_MB {
        return Err(ModelSpecError::InvalidRamCeiling);
    }

    Ok(LocalModelSpec {
        model_id,
        architecture: arch_lower,
        quantization: quant_upper,
        context_limit: raw.context_limit,
        max_ram_mb: raw.max_ram_mb,
    })
}
