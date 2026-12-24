use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PluginState {
    DISABLED,
    ENABLED,
    QUARANTINED,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedPlugin {
    pub id: String,
    pub state: PluginState,
}

impl ManagedPlugin {
    pub fn set_enabled(&mut self, enable: bool) -> Result<(), String> {
        if self.state == PluginState::QUARANTINED && enable {
            return Err("Quarantined plugin cannot be enabled without fresh checksum verification.".into());
        }
        self.state = if enable {
            PluginState::ENABLED
        } else {
            PluginState::DISABLED
        };
        Ok(())
    }

    pub fn quarantine(&mut self) {
        self.state = PluginState::QUARANTINED;
    }
}
