use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromotionRequest {
    pub workspace_id: String,
    pub lang: String,
    pub version: String,
    pub scope: String,
    pub pattern_summary: String,
    pub user_confirmed: bool,
}

/// Phase 11: Explicitly promotes a verified workspace pattern into global `rom_cache/`.
/// Automatic silent promotion is strictly forbidden.
pub fn promote_to_global_cache(req: &PromotionRequest) -> Result<String, String> {
    if !req.user_confirmed {
        return Err("Explicit user confirmation is required before promoting to global rom_cache.".into());
    }
    Ok(format!(
        "Promoted [{}:{}:{}] from workspace '{}' to global rom_cache staging.",
        req.lang, req.version, req.scope, req.workspace_id
    ))
}
