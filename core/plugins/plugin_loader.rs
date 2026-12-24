use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub checksum_sha256: String,
    pub capabilities: Vec<String>,
    pub entry: String,
}

/// Phase 12: Verifies SHA-256 checksum integrity before allowing a plugin to load.
pub fn verify_plugin_checksum(expected_hex: &str, payload: &[u8]) -> Result<(), String> {
    let mut hasher = Sha256::new();
    hasher.update(payload);
    let actual = hex::encode(hasher.finalize());
    if actual.eq_ignore_ascii_case(expected_hex.trim()) {
        Ok(())
    } else {
        Err(format!(
            "Plugin checksum mismatch: expected {}, got {}.",
            expected_hex.trim(),
            actual
        ))
    }
}
