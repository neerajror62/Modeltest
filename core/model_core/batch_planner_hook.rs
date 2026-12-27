//! Checks a model proposal against workspace targets and the active language reference.
pub use crate::edit_plan::PlanRejectReason;
use crate::edit_plan::{
    checked_target, is_project_relative, read_text, validate_targets, EditPlan, MAX_FILE_BYTES,
};
use crate::engine_runner::RunnerControlSignal;
use crate::lang_rulebook::{language_for_file, LanguageRulebook};
use crate::path_guard::{normalize_key, PathGuard};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
#[derive(Debug)]
pub enum EditIntent {
    Config,
    Types,
    Core,
    Caller,
    Ui,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolChange {
    pub name: String,
    /// New declaration header. An absent header declares removal.
    pub header: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TargetEditSpec {
    pub relative_path: String,
    pub intent: EditIntent,
    pub symbols: Vec<SymbolChange>,
    pub edit_order_index: usize,
    pub depends_on: Vec<String>,
    pub replacement: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultiFileProposal {
    pub targets: Vec<TargetEditSpec>,
}

#[derive(Clone, Copy)]
pub struct PlanBudget {
    pub max_ram_mb: u32,
    pub used_ram_mb: u32,
    pub max_files: usize,
}
impl PlanBudget {
    pub fn available(self) -> usize {
        usize::try_from(u64::from(self.max_ram_mb.saturating_sub(self.used_ram_mb)) * 1024 * 1024)
            .unwrap_or(usize::MAX)
    }
}

fn check_control(poll: &mut impl FnMut() -> RunnerControlSignal) -> Result<(), PlanRejectReason> {
    (poll() == RunnerControlSignal::Continue)
        .then_some(())
        .ok_or(PlanRejectReason::EngineUnavailable)
}

fn symbol_ref(content: &str, symbol: &str) -> bool {
    let name = symbol.rsplit('.').next().unwrap_or(symbol);
    content
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .any(|part| part == name)
}

// Recognize common exported declarations independently of the model's metadata.
fn exported_headers(source: &str, lang: &str) -> BTreeMap<String, BTreeSet<String>> {
    use std::sync::OnceLock;
    type Matcher = (&'static str, regex::Regex);
    static MATCHERS: OnceLock<Vec<Matcher>> = OnceLock::new();
    let matchers = MATCHERS.get_or_init(|| [
        ("rust", r#"(?m)^\s*pub(?:\([^\r\n)]*\))?\s+(?:(?:async|unsafe|const|extern[ \t]+"[^"]+")[ \t]+)*(?:fn|struct|enum|trait|type|const|static)\s+([A-Za-z_]\w*)[^{};\r\n]*"#),
        ("web", r"(?m)^\s*export\s+(?:(?:default|async|declare|abstract)\s+)*(?:function|class|interface|type|enum|const|let|var)\s+([A-Za-z_$][\w$]*)[^{};\r\n]*"),
        ("kotlin", r"(?m)^\s*(?:(?:public|open|data|sealed|abstract|suspend|inline)\s+)*(?:fun|class|interface|object|typealias)\s+([A-Za-z_]\w*)[^{};\r\n]*"),
        ("java", r"(?m)^\s*public\s+(?:(?:static|final|abstract)\s+)*(?:(?:class|record|interface|enum)\s+|[A-Za-z_][\w.<>\[\], ?]*\s+)([A-Za-z_]\w*)[^{};\r\n]*"),
    ].into_iter().map(|(lang, pattern)| (lang, regex::Regex::new(pattern).expect("static declaration matcher"))).collect());
    let language = if matches!(lang, "typescript" | "javascript") {
        "web"
    } else {
        lang
    };
    let mut index = BTreeMap::<String, BTreeSet<String>>::new();
    if let Some((_, matcher)) = matchers
        .iter()
        .find(|(candidate, _)| *candidate == language)
    {
        for capture in matcher.captures_iter(source) {
            let header = capture[0].split_whitespace().collect::<Vec<_>>().join(" ");
            index
                .entry(capture[1].to_owned())
                .or_default()
                .insert(header);
        }
    }
    index
}

pub fn coordinate_batch(
    guard: &PathGuard,
    root: &Path,
    workspace: &str,
    active_lang: &str,
    proposal: MultiFileProposal,
    budget: PlanBudget,
    mut poll: impl FnMut() -> RunnerControlSignal,
) -> Result<EditPlan, PlanRejectReason> {
    check_control(&mut poll)?;
    if budget.available() == 0 {
        return Err(PlanRejectReason::RamLimit);
    }
    let book =
        LanguageRulebook::load(guard, active_lang).map_err(|_| PlanRejectReason::InvalidDraft)?;
    let mut plan = validate_targets(
        guard,
        root,
        workspace,
        proposal.targets,
        budget.max_files,
        budget.available(),
        book.language.clone(),
        || poll() == RunnerControlSignal::Continue,
    )?;
    let by_path: BTreeMap<String, usize> = plan
        .targets
        .iter()
        .enumerate()
        .map(|(i, t)| (normalize_key(&t.spec.relative_path), i))
        .collect();
    let mut edges = vec![BTreeSet::new(); plan.targets.len()];
    let mut changed = Vec::new();
    let mut symbol_owners = BTreeSet::new();

    for (idx, target) in plan.targets.iter().enumerate() {
        check_control(&mut poll)?;
        if target.spec.symbols.len() > 16 || target.spec.depends_on.len() > budget.max_files {
            return Err(PlanRejectReason::InvalidSize);
        }
        for dep in &target.spec.depends_on {
            if !is_project_relative(dep) {
                return Err(PlanRejectReason::InvalidTarget);
            }
            let owner = by_path
                .get(&normalize_key(dep))
                .ok_or(PlanRejectReason::MissingDependent)?;
            edges[idx].insert(*owner);
        }
        if let Some(lang) = language_for_file(&target.spec.relative_path) {
            let before = exported_headers(&target.before, lang);
            let after = exported_headers(&target.spec.replacement, lang);
            for name in before.keys().chain(after.keys()) {
                if before.get(name) != after.get(name)
                    && !target
                        .spec
                        .symbols
                        .iter()
                        .any(|change| change.name.rsplit('.').next() == Some(name.as_str()))
                {
                    return Err(PlanRejectReason::InvalidSymbolChange);
                }
            }
        }
        for symbol in &target.spec.symbols {
            if symbol.name.is_empty()
                || symbol.name.len() > 96
                || !symbol
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.$".contains(&b))
                || !symbol_owners.insert(symbol.name.as_str())
            {
                return Err(PlanRejectReason::InvalidSymbolChange);
            }
            if let Some(header) = &symbol.header {
                if header.is_empty()
                    || header.len() > 160
                    || header.chars().any(char::is_control)
                    || !symbol_ref(header, &symbol.name)
                    || !target.spec.replacement.contains(header)
                    || target.before.contains(header)
                {
                    return Err(PlanRejectReason::InvalidSymbolChange);
                }
            } else if !symbol_ref(&target.before, &symbol.name)
                || symbol_ref(&target.spec.replacement, &symbol.name)
            {
                return Err(PlanRejectReason::InvalidSymbolChange);
            }
            changed.push((idx, symbol));
        }
    }

    for (owner, change) in &changed {
        for (idx, target) in plan.targets.iter().enumerate() {
            if idx != *owner && symbol_ref(&target.spec.replacement, &change.name) {
                if change.header.is_none() {
                    return Err(PlanRejectReason::InvalidSymbolChange);
                }
                edges[idx].insert(*owner);
            }
        }
    }

    // ROM-declared owners are authoritative for known symbols. Changed declarations
    // also require every detectable workspace consumer to be present in the batch.
    let symbols = book
        .sections
        .iter()
        .find(|s| s.kind == "symbols")
        .map(|s| serde_json::from_str::<serde_json::Value>(&s.text))
        .transpose()
        .map_err(|_| PlanRejectReason::InvalidSymbolChange)?;
    if let Some(entries) = symbols.as_ref().and_then(|v| v["symbols"].as_array()) {
        for entry in entries {
            if let (Some(name), Some(file), Some(header)) = (
                entry["name"].as_str(),
                entry["file"].as_str(),
                entry["signature"].as_str(),
            ) {
                if let Some(&idx) = by_path.get(&normalize_key(file)) {
                    let target = &plan.targets[idx];
                    if target.before.contains(header)
                        && !target.spec.replacement.contains(header)
                        && !target.spec.symbols.iter().any(|s| s.name == name)
                    {
                        return Err(PlanRejectReason::InvalidSymbolChange);
                    }
                }
                if changed.iter().any(|(i, change)| {
                    change.name == name
                        && normalize_key(&plan.targets[*i].spec.relative_path)
                            != normalize_key(file)
                }) {
                    return Err(PlanRejectReason::InvalidSymbolChange);
                }
            }
        }
    }
    if !changed.is_empty() {
        let mut stack = vec![(plan.workspace_root.clone(), 0)];
        let mut open_count = 0;
        let mut byte_count = 0usize;
        while let Some((dir, depth)) = stack.pop() {
            if depth > 32 {
                return Err(PlanRejectReason::InvalidSize);
            }
            for entry in fs::read_dir(&dir).map_err(|_| PlanRejectReason::InvalidTarget)? {
                check_control(&mut poll)?;
                let entry = entry.map_err(|_| PlanRejectReason::InvalidTarget)?;
                open_count += 1;
                if open_count > 2_048 {
                    return Err(PlanRejectReason::InvalidSize);
                }
                let path = entry.path();
                let relative = path
                    .strip_prefix(&plan.workspace_root)
                    .map_err(|_| PlanRejectReason::InvalidTarget)?
                    .to_str()
                    .ok_or(PlanRejectReason::InvalidTarget)?
                    .replace('\\', "/");
                let kind = entry
                    .file_type()
                    .map_err(|_| PlanRejectReason::InvalidTarget)?;
                if !is_project_relative(&relative) {
                    continue;
                }
                if kind.is_dir() {
                    let real = path
                        .canonicalize()
                        .map_err(|_| PlanRejectReason::InvalidTarget)?;
                    if real != path || !guard.check_path(&path.to_string_lossy()).allowed {
                        continue;
                    }
                    stack.push((path, depth + 1));
                } else if kind.is_file() && language_for_file(&relative).is_some() {
                    let Ok(checked) = checked_target(guard, root, &plan.workspace_root, &relative)
                    else {
                        continue;
                    };
                    let contents = read_text(&checked, MAX_FILE_BYTES)?;
                    byte_count += contents.len();
                    if byte_count > budget.available().min(8 * 1024 * 1024) {
                        return Err(PlanRejectReason::RamLimit);
                    }
                    for (owner, change) in &changed {
                        if symbol_ref(&contents, &change.name) {
                            let &dependent = by_path
                                .get(&normalize_key(&relative))
                                .ok_or(PlanRejectReason::MissingDependent)?;
                            if dependent != *owner {
                                if change.header.is_none()
                                    && symbol_ref(
                                        &plan.targets[dependent].spec.replacement,
                                        &change.name,
                                    )
                                {
                                    return Err(PlanRejectReason::InvalidSymbolChange);
                                }
                                edges[dependent].insert(*owner);
                            }
                        }
                    }
                }
            }
        }
    }

    if edges.iter().enumerate().any(|(index, dependencies)| {
        dependencies
            .iter()
            .any(|dep| plan.targets[*dep].spec.intent > plan.targets[index].spec.intent)
    }) {
        return Err(PlanRejectReason::DependencyCycle);
    }
    let mut order = Vec::with_capacity(edges.len());
    while order.len() < edges.len() {
        check_control(&mut poll)?;
        let next = (0..edges.len())
            .filter(|i| !order.contains(i) && edges[*i].iter().all(|p| order.contains(p)))
            .min_by_key(|&i| {
                (
                    plan.targets[i].spec.intent,
                    plan.targets[i].spec.edit_order_index,
                    normalize_key(&plan.targets[i].spec.relative_path),
                )
            })
            .ok_or(PlanRejectReason::DependencyCycle)?;
        order.push(next);
    }
    let mut slots: Vec<_> = plan.targets.into_iter().map(Some).collect();
    plan.targets = order
        .into_iter()
        .map(|i| slots[i].take().expect("unique topological index"))
        .collect();
    Ok(plan)
}
