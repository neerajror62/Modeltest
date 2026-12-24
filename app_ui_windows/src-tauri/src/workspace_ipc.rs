//! In-process Explorer and Settings operations. IPC replies deliberately omit backup IDs and hashes.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use winengine_core::{
    backup_gate::BackupGate,
    edit_plan::{checked_target, is_project_relative, managed_workspace},
    path_guard::{normalize_key, PathGuard},
    workspace_manager::{create_isolated_workspace, WorkspaceRecord, WorkspacesRegistry},
};

const REGISTRY: &str = "local_paths/workspaces/workspaces_registry.json";
const PLUGINS: &str = "local_paths/plugins/plugins_registry.json";
const MAX_FILE: usize = 250_000;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkspaceAction {
    Tree,
    Diffs,
    Read {
        path: String,
    },
    Save {
        path: String,
        expected: String,
        content: String,
    },
    Rollback {
        path: String,
    },
    Export,
    AddRestricted {
        path: String,
    },
    RemoveRestricted {
        path: String,
    },
    Probe {
        path: String,
    },
    Create {
        id: String,
        name: String,
        platform: String,
        lang: String,
    },
    Switch {
        id: String,
    },
    Promote {
        id: String,
        lang: String,
        confirmed: bool,
    },
    TogglePlugin {
        id: String,
        enabled: bool,
    },
}

#[derive(Serialize)]
pub struct TreeNode {
    name: String,
    path: String,
    #[serde(rename = "type")]
    kind: &'static str,
    children: Vec<Self>,
}

#[derive(Default)]
pub struct WorkspaceIo {
    changes: BTreeMap<String, (String, String)>,
}

pub fn boot(root: &Path, resources: &Path) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|_| "Could not create application storage.")?;
    let root = root
        .canonicalize()
        .map_err(|_| "Could not open application storage.")?;
    let guard = PathGuard::new(root.clone(), None);
    for path in [
        "local_paths/models",
        "local_paths/workspaces",
        "local_paths/plugins",
        "local_paths/backups",
        "local_paths/chat_memory",
        "local_paths/batch_plans",
        "local_paths/rom_cache",
    ] {
        let canonical = checked(&guard, &root, path)?;
        fs::create_dir_all(canonical).map_err(|_| "Could not prepare application storage.")?;
    }
    fn seed(source: &Path, target: &Path, root: &Path, guard: &PathGuard) -> Result<(), String> {
        if !source.exists() {
            return Ok(());
        }
        let meta = fs::symlink_metadata(source).map_err(|_| "Could not read bundled defaults.")?;
        let relative = target
            .strip_prefix(root)
            .map_err(|_| "Invalid bundled location.")?;
        let target = checked(guard, root, &relative.to_string_lossy())?;
        if meta.is_dir() {
            fs::create_dir_all(&target).map_err(|_| "Could not prepare defaults.")?;
            for entry in fs::read_dir(source).map_err(|_| "Could not read bundled defaults.")? {
                let entry = entry.map_err(|_| "Could not read bundled defaults.")?;
                seed(&entry.path(), &target.join(entry.file_name()), root, guard)?;
            }
        } else if meta.is_file() && !target.exists() {
            let parent = target.parent().ok_or("Invalid bundled location.")?;
            let mut tmp =
                tempfile::NamedTempFile::new_in(parent).map_err(|_| "Could not stage defaults.")?;
            std::io::copy(
                &mut fs::File::open(source).map_err(|_| "Could not read bundled defaults.")?,
                &mut tmp,
            )
            .map_err(|_| "Could not stage defaults.")?;
            match tmp.persist_noclobber(target) {
                Ok(_) => {}
                Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err("Could not install bundled defaults.".into()),
            }
        }
        Ok(())
    }
    for rel in [
        "local_paths/rom_cache/languages",
        "local_paths/rom_cache/rules/toolchains",
        PLUGINS,
    ] {
        seed(
            &resources.join("defaults").join(rel),
            &root.join(rel),
            &root,
            &guard,
        )?;
    }
    if !checked(&guard, &root, REGISTRY)?.exists() {
        let dir = checked(&guard, &root, "local_paths/workspaces/default_ws")?;
        let record = if dir.exists() {
            WorkspaceRecord {
                id: "default_ws".into(),
                name: "Default Workspace".into(),
                platform: "windows".into(),
                default_lang: "rust".into(),
                root_dir: "local_paths/workspaces/default_ws".into(),
                isolated: true,
            }
        } else {
            create_isolated_workspace(
                &root.join("local_paths/workspaces"),
                "default_ws",
                "Default Workspace",
                "windows",
                "rust",
            )
            .map_err(|_| "Could not create the default workspace.")?
        };
        write_json(
            &guard,
            &root,
            REGISTRY,
            &WorkspacesRegistry {
                schema_version: "1.0.0".into(),
                active_workspace_id: record.id.clone(),
                workspaces: vec![record],
            },
        )?;
    }
    Ok(())
}

fn checked(guard: &PathGuard, root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = root.join(relative);
    let check = guard.check_path(relative);
    if !check.allowed
        || normalize_key(&check.canonical_path) != normalize_key(&path.to_string_lossy())
    {
        return Err("This location is restricted.".into());
    }
    Ok(PathBuf::from(check.canonical_path))
}

pub fn read_text(path: &Path, limit: usize) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|_| "Could not open this file.")?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit as u64)
    {
        return Err("This file is too large or is not a regular file.".into());
    }
    let mut content = String::new();
    file.take(limit as u64 + 1)
        .read_to_string(&mut content)
        .map_err(|_| "Could not read this file as text.")?;
    if content.len() > limit || content.contains('\0') {
        return Err("This file cannot be opened as text.".into());
    }
    Ok(content)
}

fn read_json<T: serde::de::DeserializeOwned>(
    guard: &PathGuard,
    root: &Path,
    path: &str,
) -> Result<T, String> {
    serde_json::from_str(&read_text(&checked(guard, root, path)?, MAX_FILE)?)
        .map_err(|_| "Local settings are not valid.".to_owned())
}
fn write_json<T: Serialize>(
    guard: &PathGuard,
    root: &Path,
    path: &str,
    value: &T,
) -> Result<(), String> {
    let target = checked(guard, root, path)?;
    let dir = target.parent().ok_or("Settings location is unavailable.")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| "Could not stage settings.")?;
    serde_json::to_writer_pretty(&mut tmp, value).map_err(|_| "Could not write settings.")?;
    tmp.flush()
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|_| "Could not write settings.")?;
    tmp.persist(target)
        .map_err(|_| "Could not save settings.")?;
    Ok(())
}

pub fn active(root: &Path, guard: &PathGuard) -> Result<(String, String), String> {
    let registry: WorkspacesRegistry = read_json(guard, root, REGISTRY)?;
    let row = registry
        .workspaces
        .into_iter()
        .find(|w| w.id == registry.active_workspace_id)
        .ok_or("No active workspace.")?;
    managed_workspace(guard, root, &row.id).map_err(|_| "The active workspace is unavailable.")?;
    Ok((row.id, row.default_lang))
}

fn plugins(guard: &PathGuard, root: &Path) -> Result<Value, String> {
    let path = checked(guard, root, PLUGINS)?;
    if !path.exists() {
        return Ok(json!({"plugins": []}));
    }
    read_json(guard, root, PLUGINS)
}

impl WorkspaceIo {
    pub fn snapshot(
        &self,
        root: &Path,
        guard: &PathGuard,
        power: &str,
        max_ram_mb: u32,
        used_ram_mb: u32,
    ) -> Result<Value, String> {
        let registry: WorkspacesRegistry = read_json(guard, root, REGISTRY)?;
        let workspaces: Vec<_> = registry.workspaces.iter().map(|w| json!({
            "id": w.id, "name": w.name, "platform": w.platform, "default_lang": w.default_lang, "isolated": w.isolated
        })).collect();
        let plugins = plugins(guard, root)?;
        let plugins: Vec<_> = plugins["plugins"].as_array().into_iter().flatten().map(|p| json!({
            "id":p["id"], "name":p["name"], "version":p["version"], "enabled":p["enabled"], "capabilities":p["capabilities"]
        })).collect();
        Ok(
            json!({ "engine_state": power, "max_ram_mb": max_ram_mb, "used_ram_mb": used_ram_mb,
            "restricted_paths": guard.restricted_paths(), "active_workspace_id": registry.active_workspace_id,
            "dirty_count": self.changes.len(), "workspaces": workspaces, "plugins":plugins }),
        )
    }

    pub fn action(
        &mut self,
        root: &Path,
        mut guard: PathGuard,
        action: WorkspaceAction,
        busy: bool,
    ) -> Result<Value, String> {
        let (workspace, _) = active(root, &guard)?;
        let scope =
            managed_workspace(&guard, root, &workspace).map_err(|_| "Workspace unavailable.")?;
        let prefix = format!("local_paths/workspaces/{workspace}/");
        let file = |path: &str| -> Result<PathBuf, String> {
            let relative = path
                .strip_prefix(&prefix)
                .ok_or("Choose a file in the active workspace.")?;
            checked_target(&guard, root, &scope, relative)
                .map_err(|_| "This workspace file is restricted or unavailable.".into())
        };
        match action {
            WorkspaceAction::Tree => {
                let mut budget = 5_000;
                let children = tree(&guard, root, &scope, &scope, &prefix, &mut budget, 0);
                Ok(
                    json!({"ok":true,"tree":[TreeNode{name:workspace, path:prefix.trim_end_matches('/').into(),kind:"dir",children}]}),
                )
            }
            WorkspaceAction::Read { path } => {
                Ok(json!({"ok":true,"content":read_text(&file(&path)?, MAX_FILE)?,"editable":true}))
            }
            WorkspaceAction::Save {
                path,
                expected,
                content,
            } => {
                if busy
                    || expected.len() > MAX_FILE
                    || content.len() > MAX_FILE
                    || content.contains('\0')
                    || (self.changes.len() >= 16 && !self.changes.contains_key(&path))
                {
                    return Err("Save is unavailable for this file right now.".into());
                }
                let target = file(&path)?;
                if expected != content {
                    let backups = checked(&guard, root, "local_paths/backups")?;
                    BackupGate::new(backups)
                        .save_reviewed_existing(
                            &guard,
                            &target,
                            expected.as_bytes(),
                            content.as_bytes(),
                        )
                        .map_err(|_| "The file changed or could not be saved.")?;
                    self.changes
                        .entry(path)
                        .and_modify(|entry| entry.1.clone_from(&content))
                        .or_insert((expected, content));
                }
                Ok(self.diff_reply())
            }
            WorkspaceAction::Diffs => Ok(self.diff_reply()),
            WorkspaceAction::Rollback { path } => {
                if busy {
                    return Err("Wait for the current edit to finish.".into());
                }
                let target = file(&path)?;
                let (before, current) = self
                    .changes
                    .get(&path)
                    .ok_or("No recent save is available to restore.")?;
                let backups = checked(&guard, root, "local_paths/backups")?;
                BackupGate::new(backups)
                    .save_reviewed_existing(&guard, &target, current.as_bytes(), before.as_bytes())
                    .map_err(|_| "The file changed or could not be restored.")?;
                self.changes.remove(&path);
                Ok(self.diff_reply())
            }
            WorkspaceAction::Probe { path } => {
                Ok(json!({"allowed": guard.check_path(&path).allowed}))
            }
            op @ (WorkspaceAction::AddRestricted { .. }
            | WorkspaceAction::RemoveRestricted { .. }) => {
                let (adding, path) = match op {
                    WorkspaceAction::AddRestricted { path } => (true, path),
                    WorkspaceAction::RemoveRestricted { path } => (false, path),
                    _ => return Err("Unsupported restriction change.".into()),
                };
                if busy
                    || path.trim().is_empty()
                    || path.len() > 1024
                    || path.chars().any(char::is_control)
                {
                    return Err("This restriction cannot be changed right now.".into());
                }
                checked(&guard, root, "local_paths/restricted_paths.json")?;
                checked(&guard, root, "local_paths/restricted_paths.json.tmp")?;
                if adding {
                    let blocked = winengine_core::path_guard::resolve_canonical(&path, root);
                    let settings = root.join("local_paths/restricted_paths.json");
                    if settings.starts_with(&blocked) || root.join(REGISTRY).starts_with(&blocked) {
                        return Err("This rule would prevent access to workspace settings.".into());
                    }
                    guard.add_restricted(&path)
                } else {
                    guard.remove_restricted(&path)
                }
                .map_err(|_| "Could not save the restriction.")?;
                Ok(json!({"ok":true}))
            }
            WorkspaceAction::Create {
                id,
                name,
                platform,
                lang,
            } => {
                if busy
                    || !valid_id(&id)
                    || name.trim().is_empty()
                    || name.len() > 96
                    || !["windows", "android", "web"].contains(&platform.as_str())
                    || !valid_id(&lang)
                {
                    return Err("Check the workspace settings and try again.".into());
                }
                let mut registry: WorkspacesRegistry = read_json(&guard, root, REGISTRY)?;
                if registry.workspaces.len() >= 128
                    || registry.workspaces.iter().any(|w| w.id == id)
                    || checked(&guard, root, &format!("local_paths/workspaces/{id}"))?.exists()
                {
                    return Err("That workspace is unavailable or already exists.".into());
                }
                let record = create_isolated_workspace(
                    &root.join("local_paths/workspaces"),
                    &id,
                    name.trim(),
                    &platform,
                    &lang,
                )
                .map_err(|_| "Could not create the workspace.")?;
                registry.workspaces.push(record);
                write_json(&guard, root, REGISTRY, &registry)?;
                Ok(json!({"ok":true}))
            }
            WorkspaceAction::Switch { id } => {
                if busy || !self.changes.is_empty() {
                    return Err(
                        "Review or roll back pending changes before switching workspaces.".into(),
                    );
                }
                let mut registry: WorkspacesRegistry = read_json(&guard, root, REGISTRY)?;
                if !registry.workspaces.iter().any(|w| w.id == id) {
                    return Err("Workspace not found.".into());
                }
                managed_workspace(&guard, root, &id).map_err(|_| "Workspace unavailable.")?;
                registry.active_workspace_id = id;
                write_json(&guard, root, REGISTRY, &registry)?;
                self.changes.clear();
                Ok(json!({"ok":true}))
            }
            WorkspaceAction::Promote {
                id,
                lang,
                confirmed,
            } => {
                let registry: WorkspacesRegistry = read_json(&guard, root, REGISTRY)?;
                if !registry
                    .workspaces
                    .iter()
                    .any(|w| w.id == id && w.default_lang == lang)
                {
                    return Err("The workspace or language was not found.".into());
                }
                winengine_core::cache_promoter::promote_to_global_cache(
                    &winengine_core::cache_promoter::PromotionRequest {
                        workspace_id: id,
                        lang,
                        version: "1".into(),
                        scope: "workspace".into(),
                        pattern_summary: String::new(),
                        user_confirmed: confirmed,
                    },
                )
                .map_err(|_| "Workspace promotion requires confirmation.")?;
                Ok(json!({"ok":true}))
            }
            WorkspaceAction::TogglePlugin { id, enabled } => {
                let mut reg = plugins(&guard, root)?;
                let row = reg["plugins"]
                    .as_array_mut()
                    .and_then(|rows| rows.iter_mut().find(|p| p["id"] == id))
                    .ok_or("Plugin not found.")?;
                let capabilities: Vec<String> = serde_json::from_value(row["capabilities"].clone())
                    .map_err(|_| "Invalid plugin configuration.")?;
                if enabled {
                    winengine_core::capability_sandbox::check_plugin_capabilities(&capabilities)
                        .map_err(|_| "Plugin capabilities are not permitted.")?;
                }
                row["enabled"] = json!(enabled);
                write_json(&guard, root, PLUGINS, &reg)?;
                Ok(json!({"ok":true}))
            }
            WorkspaceAction::Export => {
                // Existing UI reads only a clean manifest; internal digests do not cross IPC.
                let mut budget = 64;
                let nodes = tree(&guard, root, &scope, &scope, &prefix, &mut budget, 0);
                let mut paths = Vec::new();
                collect(&nodes, &mut paths);
                let data: Vec<_> = paths
                    .iter()
                    .filter_map(|&p| {
                        read_text(&file(p).ok()?, 32 * 1024)
                            .ok()
                            .map(|text| (p, text))
                    })
                    .collect();
                let bytes: Vec<_> = data.iter().map(|(p, text)| (*p, text.as_str())).collect();
                let exported =
                    serde_json::to_value(winengine_core::export_packager::build_sanitized_export(
                        &workspace, &guard, root, &bytes,
                    ))
                    .map_err(|_| "Could not export the workspace.")?;
                let mut manifest = exported;
                if let Some(items) = manifest["included_files"].as_array_mut() {
                    for item in items {
                        if let Some(fields) = item.as_object_mut() {
                            fields.remove("sha256");
                        }
                    }
                }
                Ok(json!({"ok":true,"manifest":manifest}))
            }
        }
    }

    pub fn dirty_relative_paths(&self, workspace: &str) -> Vec<String> {
        let prefix = format!("local_paths/workspaces/{workspace}/");
        self.changes
            .keys()
            .filter_map(|path| path.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }

    pub fn record_diff(&mut self, path: String, before: String, after: String) {
        if before == after {
            return;
        }
        self.changes
            .entry(path)
            .and_modify(|entry| entry.1.clone_from(&after))
            .or_insert((before, after));
    }

    fn diff_reply(&self) -> Value {
        let diffs: Vec<_> = self.changes.iter().map(|(path,(before,after))| {
            // Keep the existing LCS builder bounded for very long editor files.
            let clipped = |text: &str| text.lines().take(400).collect::<Vec<_>>().join("\n");
            let diff = winengine_core::diff_builder::build_diff(path, None, &clipped(before), &clipped(after));
            let lines: Vec<_> = diff.lines.into_iter().map(|line| json!({
                "kind": match line.kind { winengine_core::diff_builder::DiffKind::Added => "added",
                    winengine_core::diff_builder::DiffKind::Removed => "removed", _ => "context" },
                "old_line":line.old_line,"new_line":line.new_line,"text":line.text,
            })).collect();
            json!({"relative_path":path,"created_at":"","additions":diff.additions,"deletions":diff.deletions,"lines":lines})
        }).collect();
        json!({"ok":true,"diffs":diffs,"dirty_count":self.changes.len()})
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
}
fn collect<'a>(nodes: &'a [TreeNode], files: &mut Vec<&'a str>) {
    for node in nodes {
        if node.kind == "file" {
            files.push(&node.path);
        } else {
            collect(&node.children, files);
        }
    }
}
fn tree(
    guard: &PathGuard,
    root: &Path,
    scope: &Path,
    dir: &Path,
    prefix: &str,
    budget: &mut usize,
    depth: usize,
) -> Vec<TreeNode> {
    if depth >= 32 || *budget == 0 {
        return vec![];
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut nodes = Vec::new();
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let Some(relative) = path
            .strip_prefix(scope)
            .ok()
            .and_then(Path::to_str)
            .map(|s| s.replace('\\', "/"))
        else {
            continue;
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !is_project_relative(&relative) {
            continue;
        }
        if kind.is_dir() {
            if path.canonicalize().ok().as_ref() != Some(&path)
                || !guard.check_path(&path.to_string_lossy()).allowed
            {
                continue;
            }
            let children = tree(guard, root, scope, &path, prefix, budget, depth + 1);
            if children.is_empty() {
                continue;
            }
            nodes.push(TreeNode {
                name,
                path: format!("{prefix}{relative}"),
                kind: "dir",
                children,
            });
        } else if kind.is_file() && checked_target(guard, root, scope, &relative).is_ok() {
            nodes.push(TreeNode {
                name,
                path: format!("{prefix}{relative}"),
                kind: "file",
                children: vec![],
            });
        }
    }
    nodes.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    nodes
}
