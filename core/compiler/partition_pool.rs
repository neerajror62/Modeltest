use crate::language_detector::{partition_for_language, CompilerPartition};
use crate::path_guard::PathGuard;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

pub const MAX_WATCHDOG_RETRIES: u8 = 3;
const MAX_ACTIVE_LEASES: usize = 16;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompilerPoolId {
    Jvm,
    Rust,
    Native,
    Web,
    Script,
    Config,
    Docs,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreCompileCheck {
    pub passed: bool,
    pub warnings: Vec<String>,
    pub blocking_reason: Option<String>,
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
        match partition_for_language(lang) {
            CompilerPartition::Jvm => CompilerPoolId::Jvm,
            CompilerPartition::Rust => CompilerPoolId::Rust,
            CompilerPartition::Native => CompilerPoolId::Native,
            CompilerPartition::Web => CompilerPoolId::Web,
            CompilerPartition::Script => CompilerPoolId::Script,
            CompilerPartition::Config => CompilerPoolId::Config,
            CompilerPartition::Docs => CompilerPoolId::Docs,
        }
    }

    /// Runs pre-compile safety, directory, symlink, and retry-cap checks without touching UI.
    pub fn pre_compile_check(
        guard: &PathGuard,
        cwd: &Path,
        lang: &str,
        requested_retries: u8,
    ) -> PreCompileCheck {
        if requested_retries > MAX_WATCHDOG_RETRIES {
            return PreCompileCheck {
                passed: false,
                warnings: Vec::new(),
                blocking_reason: Some("Retry budget exceeded the safe compiler limit.".to_owned()),
            };
        }

        let check = guard.check_path(&cwd.to_string_lossy());
        if !check.allowed || !cwd.is_dir() {
            return PreCompileCheck {
                passed: false,
                warnings: Vec::new(),
                blocking_reason: Some("Selected workspace directory is restricted or unavailable.".to_owned()),
            };
        }

        let mut warnings = Vec::new();
        match Self::pool_for_lang(lang) {
            CompilerPoolId::Rust => {
                if !cwd.join("Cargo.toml").is_file() {
                    warnings.push("No Cargo.toml found; verifying standalone Rust target.".to_owned());
                }
            }
            CompilerPoolId::Web => {
                if !cwd.join("package.json").is_file() && !cwd.join("tsconfig.json").is_file() {
                    warnings.push("No package.json or tsconfig.json found; verifying standalone web file.".to_owned());
                }
            }
            CompilerPoolId::Native => {
                if !cwd.join("CMakeLists.txt").is_file() && !cwd.join("go.mod").is_file() {
                    warnings.push("No native build manifest found; using single-unit syntax check.".to_owned());
                }
            }
            _ => {}
        }

        PreCompileCheck {
            passed: true,
            warnings,
            blocking_reason: None,
        }
    }

    pub fn mount(&mut self, lang: &str, mount_dir: &str, rulebook_ref: &str) -> CompilerLease {
        if self.leases.values().filter(|l| l.active).count() >= MAX_ACTIVE_LEASES {
            self.clear_orphans();
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn maps_all_phase28_partitions_and_enforces_pre_compile_checks() {
        assert_eq!(PartitionPool::pool_for_lang("rust"), CompilerPoolId::Rust);
        assert_eq!(PartitionPool::pool_for_lang("kotlin"), CompilerPoolId::Jvm);
        assert_eq!(PartitionPool::pool_for_lang("cpp"), CompilerPoolId::Native);
        assert_eq!(PartitionPool::pool_for_lang("go"), CompilerPoolId::Native);
        assert_eq!(PartitionPool::pool_for_lang("typescript"), CompilerPoolId::Web);
        assert_eq!(PartitionPool::pool_for_lang("python"), CompilerPoolId::Script);
        assert_eq!(PartitionPool::pool_for_lang("json"), CompilerPoolId::Config);
        assert_eq!(PartitionPool::pool_for_lang("markdown"), CompilerPoolId::Docs);

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let ws = root.join("local_paths/workspaces/demo");
        fs::create_dir_all(&ws).unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);

        let exceeded = PartitionPool::pre_compile_check(&guard, &ws, "rust", MAX_WATCHDOG_RETRIES + 1);
        assert!(!exceeded.passed);
        assert!(exceeded.blocking_reason.is_some());

        let standalone = PartitionPool::pre_compile_check(&guard, &ws, "rust", 1);
        assert!(standalone.passed);
        assert!(!standalone.warnings.is_empty());

        let mut pool = PartitionPool::new();
        let lease = pool.mount("python", &ws.to_string_lossy(), "python");
        assert_eq!(lease.pool, CompilerPoolId::Script);
        assert!(pool.unmount(&lease.lease_id));
        pool.release(&lease.lease_id);
        assert_eq!(pool.clear_orphans(), 0);
    }
}
