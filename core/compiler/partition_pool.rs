use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompilerPoolId {
    Jvm,
    Rust,
    Native,
    Web,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompilerLease {
    pub lease_id: String,
    pub pool: CompilerPoolId,
    pub lang: String,
    pub mount_dir: String,
    pub rulebook_ref: String,
    pub active: bool,
}

pub struct PartitionPool {
    leases: HashMap<String, CompilerLease>,
    counter: u64,
}

impl Default for PartitionPool {
    fn default() -> Self {
        Self::new()
    }
}

impl PartitionPool {
    pub fn new() -> Self {
        Self {
            leases: HashMap::new(),
            counter: 0,
        }
    }

    pub fn pool_for_lang(lang: &str) -> CompilerPoolId {
        match lang {
            "kotlin" | "java" => CompilerPoolId::Jvm,
            "rust" => CompilerPoolId::Rust,
            "cpp" => CompilerPoolId::Native,
            _ => CompilerPoolId::Web,
        }
    }

    pub fn mount(&mut self, lang: &str, mount_dir: &str, rulebook_ref: &str) -> CompilerLease {
        self.counter += 1;
        let pool = Self::pool_for_lang(lang);
        let lease_id = format!("lease-{:?}-{}", pool, self.counter).to_lowercase();
        let lease = CompilerLease {
            lease_id: lease_id.clone(),
            pool,
            lang: lang.into(),
            mount_dir: mount_dir.into(),
            rulebook_ref: rulebook_ref.into(),
            active: true,
        };
        self.leases.insert(lease_id, lease.clone());
        lease
    }

    pub fn unmount(&mut self, lease_id: &str) -> bool {
        if let Some(lease) = self.leases.get_mut(lease_id) {
            lease.active = false;
            return true;
        }
        false
    }

    pub(crate) fn release(&mut self, lease_id: &str) {
        self.leases.remove(lease_id);
    }

    pub fn clear_orphans(&mut self) -> usize {
        let mut cleared = 0;
        for lease in self.leases.values_mut() {
            if lease.active {
                lease.active = false;
                cleared += 1;
            }
        }
        cleared
    }
}
