use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FixOrigin {
    RomCache,
    OfficialDir,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvenanceRecord {
    pub id: String,
    pub origin: FixOrigin,
    pub lang: String,
    pub version: String,
    pub scope: String,
    pub proposed_fix: String,
    pub status: String,
}

impl ProvenanceRecord {
    /// Promotes fix to cache ONLY after explicit user yes/no confirmation.
    pub fn apply_user_confirmation(&mut self, approved: bool) {
        self.status = if approved {
            "PROMOTED".into()
        } else {
            "REJECTED".into()
        };
    }
}
