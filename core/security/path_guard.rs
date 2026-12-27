use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PathCheckResult {
    pub allowed: bool,
    pub requested_path: String,
    pub canonical_path: String,
    pub matched_rule: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RestrictedConfigFile {
    pub schema_version: String,
    pub updated_at: String,
    pub paths: Vec<String>,
}

/// Normalize separators and lowercase for Windows/POSIX case-variant blocking.
pub fn normalize_key(input: &str) -> String {
    let mut s = input.replace('\\', "/");
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    if s.len() > 1 {
        s = s.trim_end_matches('/').to_string();
    }
    s.to_lowercase()
}

/// Resolves symlinks/junctions on the deepest existing ancestor while normalizing `..`.
pub fn resolve_canonical(target: &str, workspace_root: &Path) -> PathBuf {
    let trimmed = target.trim();
    let candidate = Path::new(trimmed);
    let abs = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        workspace_root.join(candidate)
    };

    let mut clean = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other.as_os_str()),
        }
    }

    let mut current = clean.clone();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !current.exists() {
        if let Some(name) = current.file_name() {
            tail.push(name.to_os_string());
        }
        if !current.pop() {
            break;
        }
    }

    let mut resolved = fs::canonicalize(&current).unwrap_or(current);
    for seg in tail.into_iter().rev() {
        resolved.push(seg);
    }
    resolved
}

#[derive(Debug, Clone)]
pub struct PathGuard {
    workspace_root: PathBuf,
    restricted_config_path: PathBuf,
    restricted_paths: Vec<String>,
    cached_root_key: String,
    cached_rules: Vec<(String, String)>,
}

impl PathGuard {
    pub fn new(workspace_root: PathBuf, restricted_config_path: Option<PathBuf>) -> Self {
        let cfg = restricted_config_path
            .unwrap_or_else(|| workspace_root.join("local_paths/restricted_paths.json"));
        let mut guard = Self {
            workspace_root,
            restricted_config_path: cfg,
            restricted_paths: Vec::new(),
            cached_root_key: String::new(),
            cached_rules: Vec::new(),
        };
        guard.reload();
        guard
    }

    fn rebuild_cache(&mut self) {
        let root_canon = resolve_canonical(".", &self.workspace_root);
        self.cached_root_key = normalize_key(&root_canon.to_string_lossy());
        self.cached_rules = self
            .restricted_paths
            .iter()
            .map(|rule| {
                let rule_canon = resolve_canonical(rule, &self.workspace_root);
                (
                    normalize_key(&rule_canon.to_string_lossy()),
                    normalize_key(rule),
                )
            })
            .collect();
    }

    pub fn reload(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.restricted_config_path) {
            if let Ok(parsed) = serde_json::from_str::<RestrictedConfigFile>(&raw) {
                self.restricted_paths = parsed
                    .paths
                    .into_iter()
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect();
            }
        }
        self.rebuild_cache();
    }

    pub fn restricted_paths(&self) -> &[String] {
        &self.restricted_paths
    }

    pub fn add_restricted(&mut self, entry: &str) -> Result<bool, String> {
        let trimmed = entry.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err("Invalid restricted path entry.".into());
        }
        let key = normalize_key(trimmed);
        if self.restricted_paths.iter().any(|p| normalize_key(p) == key) {
            return Ok(false);
        }
        self.restricted_paths.push(trimmed.to_string());
        self.save()?;
        self.rebuild_cache();
        Ok(true)
    }

    pub fn remove_restricted(&mut self, entry: &str) -> Result<bool, String> {
        let key = normalize_key(entry.trim());
        let before = self.restricted_paths.len();
        self.restricted_paths.retain(|p| normalize_key(p) != key);
        let removed = self.restricted_paths.len() < before;
        if removed {
            self.save()?;
            self.rebuild_cache();
        }
        Ok(removed)
    }

    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.restricted_config_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let payload = RestrictedConfigFile {
            schema_version: "1.0.0".into(),
            updated_at: chrono::Utc::now().to_rfc3339(),
            paths: self.restricted_paths.clone(),
        };
        let tmp = self.restricted_config_path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &self.restricted_config_path).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// `check_path` as a `Result`, returning the canonical path when allowed.
    pub fn validate(&self, target: &Path) -> Result<PathBuf, String> {
        let check = self.check_path(&target.to_string_lossy());
        if check.allowed {
            Ok(PathBuf::from(check.canonical_path))
        } else {
            Err(check.reason)
        }
    }

    pub fn check_path(&self, target: &str) -> PathCheckResult {
        let trimmed = target.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return PathCheckResult {
                allowed: false,
                requested_path: "[INVALID_PATH]".into(),
                canonical_path: String::new(),
                matched_rule: None,
                reason: "Empty or null-byte path rejected.".into(),
            };
        }

        let canonical = resolve_canonical(trimmed, &self.workspace_root);
        let canonical_key = normalize_key(&canonical.to_string_lossy());
        let raw_key = normalize_key(trimmed);

        for (rule_key, rule_raw) in &self.cached_rules {
            if canonical_key == *rule_key
                || canonical_key.starts_with(&format!("{rule_key}/"))
                || raw_key == *rule_raw
                || raw_key.starts_with(&format!("{rule_raw}/"))
            {
                return PathCheckResult {
                    allowed: false,
                    requested_path: "[REDACTED_RESTRICTED_PATH]".into(),
                    canonical_path: "[REDACTED_RESTRICTED_PATH]".into(),
                    matched_rule: Some("[RESTRICTED_RULE]".into()),
                    reason: "Blocked by canonical PathGuard restricted area policy.".into(),
                };
            }
        }

        let root_key = &self.cached_root_key;
        if canonical_key != *root_key && !canonical_key.starts_with(&format!("{root_key}/")) {
            return PathCheckResult {
                allowed: false,
                requested_path: trimmed.into(),
                canonical_path: "[OUTSIDE_WORKSPACE]".into(),
                matched_rule: Some("workspace_boundary".into()),
                reason: "Path escapes workspace root boundary.".into(),
            };
        }

        PathCheckResult {
            allowed: true,
            requested_path: trimmed.into(),
            canonical_path: canonical.to_string_lossy().into_owned(),
            matched_rule: None,
            reason: "Allowed by canonical PathGuard.".into(),
        }
    }
}
