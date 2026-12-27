//! Explicit, user-triggered web-link workflow ingestion (frozen base weights untouched).
//! Validates `https://` public URLs only, blocks loopback/private/link-local targets,
//! strips HTML to plain text, extracts concise workflow/heading/API notes, and stores
//! bounded summaries in `local_paths/rom_cache/web_workflows.json` under `PathGuard`.

use crate::path_guard::PathGuard;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const WEB_WORKFLOWS_PATH: &str = "local_paths/rom_cache/web_workflows.json";
pub const TRAINING_CONFIG_PATH: &str = "local_paths/rom_cache/training_config.json";
pub const MAX_WEB_WORKFLOWS: usize = 24;
pub const MAX_STORE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_FETCH_BYTES: usize = 1024 * 1024;
pub const MAX_REPO_FILES: usize = 64;
pub const MAX_REPO_FILE_BYTES: usize = 64 * 1024;
pub const MAX_FILE_SNAPSHOTS: usize = 64;
pub const MAX_FILE_TREE_PATHS: usize = 250;
pub const MAX_SNAPSHOT_LINES: usize = 120;
pub const MAX_SNAPSHOT_CHARS: usize = 3200;
const MAX_SNAPSHOT_IMPORTS: usize = 10;
const MAX_SNAPSHOT_SYMBOLS: usize = 10;
const MAX_SNAPSHOT_XML_IDS: usize = 12;
pub const MAX_SEARCH_RESULTS: usize = 6;
pub const FETCH_TIMEOUT_SECS: u64 = 8;
const MAX_HEADINGS: usize = 8;
const MAX_WORKFLOW_STEPS: usize = 6;
const MAX_API_TERMS: usize = 10;
const MAX_SUMMARY_CHARS: usize = 600;
const MAX_TITLE_CHARS: usize = 120;
const MAX_EXCERPT_CHARS: usize = 48_000;
const MAX_TOPIC_QUERY_CHARS: usize = 200;

static WORKFLOW_IO_LOCK: Mutex<()> = Mutex::new(());
static TRAINING_CFG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainingSettingsConfig {
    pub schema_version: u32,
    pub training_internet_enabled: bool,
}

impl Default for TrainingSettingsConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            training_internet_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebWorkflowStatus {
    Idle,
    Fetching,
    Researching,
    Indexed,
    Blocked,
    Offline,
    CorsBlocked,
    RateLimited,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepoFileSnapshot {
    pub path: String,
    pub language: String,
    #[serde(default)]
    pub imports: Vec<String>,
    #[serde(default)]
    pub key_symbols: Vec<String>,
    #[serde(default)]
    pub xml_ids: Vec<String>,
    #[serde(default)]
    pub code_excerpt: String,
    #[serde(default)]
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CompactWorkflowGraph {
    #[serde(default)]
    pub entrypoint: String,
    #[serde(default)]
    pub key_modules: Vec<String>,
    #[serde(default)]
    pub edges: Vec<String>,
    #[serde(default)]
    pub flow_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepoWorkflowSummary {
    #[serde(default)]
    pub purpose: String,
    pub stack_languages: Vec<String>,
    pub workspace_modules: Vec<String>,
    pub entrypoints: Vec<String>,
    pub dependency_edges: Vec<String>,
    pub pipeline_stages: Vec<String>,
    #[serde(default)]
    pub execution_flow: Vec<String>,
    pub public_symbols: Vec<String>,
    pub markers: Vec<String>,
    pub files_analyzed: usize,
    #[serde(default)]
    pub file_tree: Vec<String>,
    #[serde(default)]
    pub file_snapshots: Vec<RepoFileSnapshot>,
    #[serde(default)]
    pub workflow_graph: Option<CompactWorkflowGraph>,
    #[serde(default)]
    pub workflow_graphs: Vec<CompactWorkflowGraph>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoFileSnippet {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebWorkflowEntry {
    pub id: String,
    pub url: String,
    pub host: String,
    pub title: String,
    pub summary: String,
    pub headings: Vec<String>,
    pub workflow_steps: Vec<String>,
    pub api_terms: Vec<String>,
    pub source_mode: String, // "web" | "excerpt" | "github_repo" | "topic_research" | "multi_file"
    #[serde(default)]
    pub repo_workflow: Option<RepoWorkflowSummary>,
    #[serde(default)]
    pub topic_query: Option<String>,
    pub updated_at_epoch_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebWorkflowStore {
    pub schema_version: u32,
    pub weights_frozen: bool,
    pub entries: Vec<WebWorkflowEntry>,
}

impl Default for WebWorkflowStore {
    fn default() -> Self {
        Self {
            schema_version: 1,
            weights_frozen: true,
            entries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebWorkflowActionReply {
    pub status: WebWorkflowStatus,
    pub message: String,
    pub entry: Option<WebWorkflowEntry>,
    pub entries: Vec<WebWorkflowEntry>,
    #[serde(default)]
    pub training_internet_enabled: bool,
}

/// Reads persisted training-only internet toggle (defaults strictly to `false` / Offline).
pub fn load_training_internet_enabled(guard: &PathGuard, root: &Path) -> bool {
    let _lock = TRAINING_CFG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(path) = guard.validate(&root.join(TRAINING_CONFIG_PATH)) else {
        return false;
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return false;
    };
    if raw.len() > 4096 {
        return false;
    }
    serde_json::from_str::<TrainingSettingsConfig>(&raw)
        .map(|cfg| cfg.training_internet_enabled)
        .unwrap_or(false)
}

/// Persists the explicit training-only internet toggle under `PathGuard`.
/// Does not affect chat replies, compile scans, or frozen base model weights.
pub fn set_training_internet_enabled(
    guard: &PathGuard,
    root: &Path,
    enabled: bool,
) -> Result<bool, String> {
    let _lock = TRAINING_CFG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = TrainingSettingsConfig {
        schema_version: 1,
        training_internet_enabled: enabled,
    };
    let encoded = serde_json::to_string_pretty(&cfg)
        .map_err(|_| "Could not serialize training internet setting.".to_owned())?;
    let target = guard
        .validate(&root.join(TRAINING_CONFIG_PATH))
        .map_err(|_| "Training settings path is restricted.".to_owned())?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|_| "Could not prepare training settings folder.".to_owned())?;
    }
    fs::write(&target, encoded)
        .map_err(|_| "Could not save training internet setting.".to_owned())?;
    Ok(enabled)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    Html(String),
    Text(String),
    Offline(String),
    CorsBlocked(String),
    RateLimited(String),
    Blocked(String),
}

pub trait WebFetcher {
    fn fetch(&self, url: &str, max_bytes: usize, timeout_secs: u64) -> FetchOutcome;
}

/// Safe default fetcher for offline desktop builds without a bundled TLS stack.
/// Explicit URL checks still run first, and pasted documentation excerpts can be indexed directly.
pub struct OfflineDefaultFetcher;

impl WebFetcher for OfflineDefaultFetcher {
    fn fetch(&self, _url: &str, _max_bytes: usize, _timeout_secs: u64) -> FetchOutcome {
        FetchOutcome::Offline(
            "Offline: live network fetch is unavailable in this desktop build. Paste a documentation excerpt to index it locally.".to_owned(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedUrl {
    pub normalized: String,
    pub host: String,
    pub port: u16,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn is_disallowed_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback() // 127.0.0.0/8
        || ip.is_unspecified() // 0.0.0.0
        || ip.is_private() // 10/8, 172.16/12, 192.168/16
        || ip.is_link_local() // 169.254.0.0/16 (cloud metadata)
        || ip.is_broadcast()
        || ip.is_multicast()
        || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT 100.64.0.0/10
        || (o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2))
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240 // reserved
}

fn is_disallowed_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_disallowed_ipv4(v4);
    }
    let segs = ip.segments();
    ip.is_loopback() // ::1
        || ip.is_unspecified() // ::
        || ip.is_multicast()
        || (segs[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
        || (segs[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        || (segs[0] == 0x2001 && segs[1] == 0x0db8) // documentation
}

pub fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_disallowed_ipv4(v4),
        IpAddr::V6(v6) => is_disallowed_ipv6(v6),
    }
}

fn looks_like_numeric_ipv4_literal(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    parts.iter().all(|part| {
        if part.is_empty() {
            return false;
        }
        let lower = part.to_ascii_lowercase();
        if let Some(hex) = lower.strip_prefix("0x") {
            !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit())
        } else {
            lower.chars().all(|c| c.is_ascii_digit())
        }
    })
}

/// Validates that a user-supplied URL uses `https://`, has no embedded credentials,
/// and does not target localhost, loopback, private IP ranges, metadata endpoints, or `.local` hosts.
pub fn validate_https_public_url(raw: &str) -> Result<ValidatedUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter an https:// URL first.".to_owned());
    }
    if trimmed.len() > 1024 {
        return Err("URL is too long.".to_owned());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("URL contains invalid characters.".to_owned());
    }

    let lower = trimmed.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://") else {
        return Err("Only https:// links are allowed.".to_owned());
    };
    let raw_rest = &trimmed["https://".len()..];

    let authority_end = raw_rest
        .find(|c| matches!(c, '/' | '?' | '#'))
        .unwrap_or(raw_rest.len());
    let authority = &raw_rest[..authority_end];
    if authority.is_empty() {
        return Err("URL must include a public domain name.".to_owned());
    }
    if authority.contains('@') {
        return Err("Embedded credentials in URLs are blocked.".to_owned());
    }

    let (host_raw, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some(end) = after_bracket.find(']') else {
            return Err("Invalid IPv6 host in URL.".to_owned());
        };
        let host = &after_bracket[..end];
        let tail = &after_bracket[end + 1..];
        let port = if tail.is_empty() {
            443
        } else if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>().map_err(|_| "Invalid port in URL.".to_owned())?
        } else {
            return Err("Invalid URL authority.".to_owned());
        };
        (host, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p.parse::<u16>().map_err(|_| "Invalid port in URL.".to_owned())?;
        (h, port)
    } else {
        (authority, 443)
    };

    let host = host_raw.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err("URL must include a valid host.".to_owned());
    }

    // Block localhost, local suffixes, and internal metadata names
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".lan")
        || host.ends_with(".home.arpa")
        || host == "metadata.google.internal"
    {
        return Err("Local and private hosts are blocked.".to_owned());
    }

    // Block raw IPv4/IPv6 literals in private/loopback/link-local ranges (and obfuscated numeric forms)
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_disallowed_ip(ip) {
            return Err("Loopback and private IP addresses are blocked.".to_owned());
        }
    } else if looks_like_numeric_ipv4_literal(&host) {
        return Err("Numeric IP literals are blocked.".to_owned());
    } else if !host.contains('.') {
        return Err("Use a fully qualified public https:// domain.".to_owned());
    }

    // Keep unused variable guard clean while preserving original-case path/query
    let _ = rest;
    let normalized = format!("https://{raw_rest}");

    Ok(ValidatedUrl {
        normalized,
        host,
        port,
    })
}

/// Optional DNS resolution check before connecting to prevent DNS-rebinding to private/loopback IPs.
pub fn verify_resolved_ips_are_public(validated: &ValidatedUrl) -> Result<(), String> {
    let addrs = (validated.host.as_str(), validated.port)
        .to_socket_addrs()
        .map_err(|_| "Offline: could not resolve host.".to_owned())?;
    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if is_disallowed_ip(addr.ip()) {
            return Err("Resolved address is private or loopback and was blocked.".to_owned());
        }
    }
    if !saw_any {
        return Err("Offline: host resolved to no addresses.".to_owned());
    }
    Ok(())
}

fn decode_basic_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn remove_tag_blocks_ci(html: &str, tag: &str) -> String {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut out = String::with_capacity(html.len());
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0usize;

    loop {
        let Some(rel_start) = lower[cursor..].find(&open_pat) else {
            out.push_str(&html[cursor..]);
            break;
        };
        let start = cursor + rel_start;
        out.push_str(&html[cursor..start]);

        // Ensure tag boundary
        let after_name = start + open_pat.len();
        let valid_boundary = html
            .as_bytes()
            .get(after_name)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/');
        if !valid_boundary {
            out.push_str(&html[start..after_name]);
            cursor = after_name;
            continue;
        }

        if let Some(rel_close) = lower[after_name..].find(&close_pat) {
            cursor = after_name + rel_close + close_pat.len();
        } else {
            break;
        }
    }

    out
}

fn extract_tag_contents_ci(html: &str, tag: &str, max_items: usize) -> Vec<String> {
    // Patterns are lowercased to match the lowercased haystack (`groupId`).
    let open_pat = format!("<{tag}").to_ascii_lowercase();
    let close_pat = format!("</{tag}>").to_ascii_lowercase();
    let lower = html.to_ascii_lowercase();
    let mut results = Vec::new();
    let mut cursor = 0usize;

    while results.len() < max_items {
        let Some(rel_start) = lower[cursor..].find(&open_pat) else {
            break;
        };
        let start = cursor + rel_start;
        let after_name = start + open_pat.len();
        let valid_boundary = html
            .as_bytes()
            .get(after_name)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>');
        if !valid_boundary {
            cursor = after_name;
            continue;
        }
        let Some(rel_gt) = html[after_name..].find('>') else {
            break;
        };
        let content_start = after_name + rel_gt + 1;
        let Some(rel_close) = lower[content_start..].find(&close_pat) else {
            break;
        };
        let inner = &html[content_start..content_start + rel_close];
        let clean = strip_tags_only(inner);
        let trimmed = clean.trim();
        if trimmed.len() >= 3 && trimmed.len() <= 160 && !results.iter().any(|r: &String| r.eq_ignore_ascii_case(trimmed)) {
            results.push(trimmed.to_owned());
        }
        cursor = content_start + rel_close + close_pat.len();
    }

    results
}

fn strip_tags_only(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = decode_basic_entities(&out);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Strips HTML comments, scripts, styles, SVGs, and tags into bounded readable plain text.
pub fn strip_html_to_text(html: &str) -> String {
    let bounded = if html.len() > MAX_FETCH_BYTES {
        &html[..MAX_FETCH_BYTES]
    } else {
        html
    };

    // Drop HTML comments
    let mut no_comments = String::with_capacity(bounded.len());
    let mut rest = bounded;
    while let Some(start) = rest.find("<!--") {
        no_comments.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    no_comments.push_str(rest);

    let mut clean = no_comments;
    for tag in ["script", "style", "noscript", "svg", "iframe", "template"] {
        clean = remove_tag_blocks_ci(&clean, tag);
    }

    // Preserve rough line breaks at block elements
    for marker in [
        "</p>", "</div>", "</li>", "</h1>", "</h2>", "</h3>", "</h4>", "<br>", "<br/>", "<br />",
        "</pre>", "</tr>",
    ] {
        clean = clean.replace(marker, "\n");
    }

    let mut out = String::with_capacity(clean.len());
    let mut in_tag = false;
    for ch in clean.chars() {
        match ch {
            '<' => {
                in_tag = true;
            }
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }

    let decoded = decode_basic_entities(&out);
    decoded
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn extract_api_terms(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for raw_tok in text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '-'))) {
        let tok = raw_tok.trim_matches(|c: char| matches!(c, '.' | '-' | '_'));
        if tok.len() < 4 || tok.len() > 42 {
            continue;
        }
        let has_api_shape = tok.contains("::")
            || tok.contains('_')
            || (tok.chars().any(|c| c.is_ascii_uppercase())
                && tok.chars().any(|c| c.is_ascii_lowercase())
                && !tok.chars().next().is_some_and(|c| c.is_ascii_uppercase() && tok.chars().skip(1).all(|x| x.is_ascii_lowercase())));
        if has_api_shape && !terms.iter().any(|t: &String| t.eq_ignore_ascii_case(tok)) {
            terms.push(tok.to_owned());
            if terms.len() >= MAX_API_TERMS {
                break;
            }
        }
    }
    terms
}

fn extract_workflow_lines(text: &str) -> Vec<String> {
    let mut steps = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.len() < 12 || trimmed.len() > 160 {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let is_step = trimmed.starts_with("1.")
            || trimmed.starts_with("2.")
            || trimmed.starts_with("3.")
            || trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("# ")
            || lower.contains("step ")
            || lower.contains("workflow")
            || lower.contains("pipeline")
            || lower.contains("build")
            || lower.contains("install")
            || lower.contains("configure");
        if is_step && !steps.iter().any(|s: &String| s.eq_ignore_ascii_case(trimmed)) {
            steps.push(trimmed.trim_start_matches(['-', '*', '#', ' ']).to_owned());
            if steps.len() >= MAX_WORKFLOW_STEPS {
                break;
            }
        }
    }
    steps
}

fn stable_entry_id(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("wf_{hash:016x}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizedFetchKind {
    Standard,
    Base64Text,
    MavenXml,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedFetchCandidate {
    pub url: String,
    pub kind: NormalizedFetchKind,
}

fn split_url_path_query(normalized: &str) -> (&str, &str) {
    let without_scheme = normalized.strip_prefix("https://").unwrap_or(normalized);
    let path_start = without_scheme.find('/').unwrap_or(without_scheme.len());
    let path_and_rest = &without_scheme[path_start..];
    let end = path_and_rest
        .find(|c| matches!(c, '?' | '#'))
        .unwrap_or(path_and_rest.len());
    let path = &path_and_rest[..end];
    let query = path_and_rest[end..].split('#').next().unwrap_or("");
    (path, query)
}

fn has_safe_url_segments(parts: &[&str]) -> bool {
    !parts.is_empty()
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && !p.contains('\\')
                && !p.chars().any(|c| c.is_control() || c.is_whitespace())
        })
}

fn push_candidate_if_valid(
    out: &mut Vec<NormalizedFetchCandidate>,
    url: String,
    kind: NormalizedFetchKind,
) {
    if validate_https_public_url(&url).is_ok() && !out.iter().any(|c| c.url == url) {
        out.push(NormalizedFetchCandidate { url, kind });
    }
}

/// Auto-normalizes public documentation/repository/Maven URLs to raw fetchable HTTPS endpoints.
/// Every emitted candidate is re-validated against public HTTPS rules before fetching.
pub fn normalize_doc_source_urls(validated: &ValidatedUrl) -> Vec<NormalizedFetchCandidate> {
    let host = validated.host.as_str();
    let (raw_path, query) = split_url_path_query(&validated.normalized);
    let segments: Vec<&str> = raw_path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = Vec::new();

    // GitHub
    if host == "github.com" && has_safe_url_segments(&segments) {
        if segments.len() == 2 {
            let owner = segments[0];
            let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
            if !repo.is_empty() {
                push_candidate_if_valid(
                    &mut out,
                    format!("https://raw.githubusercontent.com/{owner}/{repo}/main/README.md"),
                    NormalizedFetchKind::Standard,
                );
                push_candidate_if_valid(
                    &mut out,
                    format!("https://raw.githubusercontent.com/{owner}/{repo}/master/README.md"),
                    NormalizedFetchKind::Standard,
                );
                return out;
            }
        } else if segments.len() >= 5 && segments[2] == "blob" {
            let owner = segments[0];
            let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
            let branch = segments[3];
            let file_path = segments[4..].join("/");
            push_candidate_if_valid(
                &mut out,
                format!("https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{file_path}"),
                NormalizedFetchKind::Standard,
            );
            return out;
        }
    }

    // GitLab
    if host == "gitlab.com" && has_safe_url_segments(&segments) {
        if segments.len() == 2 {
            let owner = segments[0];
            let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
            if !repo.is_empty() {
                push_candidate_if_valid(
                    &mut out,
                    format!("https://gitlab.com/{owner}/{repo}/-/raw/main/README.md"),
                    NormalizedFetchKind::Standard,
                );
                push_candidate_if_valid(
                    &mut out,
                    format!("https://gitlab.com/{owner}/{repo}/-/raw/master/README.md"),
                    NormalizedFetchKind::Standard,
                );
                return out;
            }
        } else if segments.len() >= 6 && segments[2] == "-" && segments[3] == "blob" {
            let owner = segments[0];
            let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
            let branch = segments[4];
            let file_path = segments[5..].join("/");
            push_candidate_if_valid(
                &mut out,
                format!("https://gitlab.com/{owner}/{repo}/-/raw/{branch}/{file_path}"),
                NormalizedFetchKind::Standard,
            );
            return out;
        }
    }

    // Bitbucket
    if host == "bitbucket.org" && has_safe_url_segments(&segments) {
        if segments.len() >= 5 && segments[2] == "src" {
            let owner = segments[0];
            let repo = segments[1].strip_suffix(".git").unwrap_or(segments[1]);
            let branch = segments[3];
            let file_path = segments[4..].join("/");
            push_candidate_if_valid(
                &mut out,
                format!("https://bitbucket.org/{owner}/{repo}/raw/{branch}/{file_path}"),
                NormalizedFetchKind::Standard,
            );
            return out;
        }
    }

    // Google / Android Git Repos (*.googlesource.com)
    if host.ends_with(".googlesource.com") && host.len() > ".googlesource.com".len() && has_safe_url_segments(&segments) {
        if let Some(plus_idx) = segments.iter().position(|s| *s == "+") {
            if plus_idx >= 1 && segments.len() > plus_idx + 2 {
                let mut url = validated.normalized.split('#').next().unwrap_or(&validated.normalized).to_owned();
                if !query.to_ascii_lowercase().contains("format=text") {
                    if query.is_empty() {
                        url.push_str("?format=TEXT");
                    } else {
                        url.push_str("&format=TEXT");
                    }
                }
                push_candidate_if_valid(&mut out, url, NormalizedFetchKind::Base64Text);
                return out;
            }
        } else {
            let repo_path = segments.join("/");
            push_candidate_if_valid(
                &mut out,
                format!("https://{host}/{repo_path}/+/HEAD/README.md?format=TEXT"),
                NormalizedFetchKind::Base64Text,
            );
            return out;
        }
    }

    // Maven Central & MvnRepository artifact pages
    if (host == "central.sonatype.com" || host == "mvnrepository.com")
        && segments.len() == 4
        && segments[0] == "artifact"
        && has_safe_url_segments(&segments)
    {
        let group = segments[1];
        let artifact = segments[2];
        let version = segments[3];
        if !group.contains("..") && group.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
            let group_path = group.replace('.', "/");
            let central_pom = format!(
                "https://repo1.maven.org/maven2/{group_path}/{artifact}/{version}/{artifact}-{version}.pom"
            );
            push_candidate_if_valid(&mut out, central_pom, NormalizedFetchKind::MavenXml);
            if host == "mvnrepository.com" {
                let google_pom = format!(
                    "https://dl.google.com/dl/android/maven2/{group_path}/{artifact}/{version}/{artifact}-{version}.pom"
                );
                push_candidate_if_valid(&mut out, google_pom, NormalizedFetchKind::MavenXml);
            }
            return out;
        }
    }

    // Direct .pom or maven-metadata.xml links on repo1.maven.org or dl.google.com
    let lower_path = raw_path.to_ascii_lowercase();
    if (host == "repo1.maven.org" || host == "dl.google.com")
        && (lower_path.ends_with(".pom") || lower_path.ends_with("maven-metadata.xml"))
    {
        push_candidate_if_valid(
            &mut out,
            validated.normalized.clone(),
            NormalizedFetchKind::MavenXml,
        );
        return out;
    }

    push_candidate_if_valid(
        &mut out,
        validated.normalized.clone(),
        NormalizedFetchKind::Standard,
    );
    out
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Safely decodes bounded base64 text responses (used for `googlesource.com?format=TEXT`).
/// Returns `None` if the payload isn't valid UTF-8 text base64 or contains binary NUL bytes.
pub fn safe_decode_base64_text(raw: &str) -> Option<String> {
    let cleaned: Vec<u8> = raw
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() || cleaned.len() > MAX_FETCH_BYTES || cleaned.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for chunk in cleaned.chunks_exact(4) {
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = b64_val(chunk[2])?;
            out.push(((b & 0x0f) << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = b64_val(chunk[3])?;
                out.push(((c & 0x03) << 6) | d);
            }
        } else if chunk[3] != b'=' {
            return None;
        }
    }
    if out.contains(&0) {
        return None;
    }
    String::from_utf8(out).ok()
}

fn extract_xml_tag_first(xml: &str, tag: &str) -> Option<String> {
    extract_tag_contents_ci(xml, tag, 1)
        .into_iter()
        .next()
        .filter(|s| !s.is_empty())
}

/// Extracts concise `<name>`, `<description>`, `<dependencies>`, and `<versioning>` summary
/// from Maven `.pom` or `maven-metadata.xml` documents.
pub fn extract_maven_xml_summary(
    validated: &ValidatedUrl,
    xml: &str,
    source_mode: &str,
) -> WebWorkflowEntry {
    let bounded = if xml.len() > MAX_FETCH_BYTES {
        &xml[..MAX_FETCH_BYTES]
    } else {
        xml
    };

    let group_id = extract_xml_tag_first(bounded, "groupId");
    let artifact_id = extract_xml_tag_first(bounded, "artifactId");
    let version = extract_xml_tag_first(bounded, "version");
    let name = extract_xml_tag_first(bounded, "name");
    let description = extract_xml_tag_first(bounded, "description");
    let latest = extract_xml_tag_first(bounded, "latest");
    let release = extract_xml_tag_first(bounded, "release");

    let mut headings = Vec::new();
    let mut workflow_steps = Vec::new();
    let mut api_terms = Vec::new();
    let mut summary_parts = Vec::new();

    let title = name
        .clone()
        .or_else(|| match (&group_id, &artifact_id) {
            (Some(g), Some(a)) => Some(format!("{g}:{a}")),
            (_, Some(a)) => Some(a.clone()),
            _ => None,
        })
        .unwrap_or_else(|| validated.host.clone());

    if let (Some(g), Some(a)) = (&group_id, &artifact_id) {
        let coord = match &version {
            Some(v) => format!("{g}:{a}:{v}"),
            None => format!("{g}:{a}"),
        };
        headings.push(coord.clone());
        api_terms.push(format!("{g}:{a}"));
        summary_parts.push(format!("Artifact: {coord}"));
    }
    if let Some(desc) = &description {
        summary_parts.push(desc.clone());
    }

    // Extract <versioning> summary
    let versions = extract_tag_contents_ci(bounded, "version", 16);
    if latest.is_some() || release.is_some() || bounded.contains("<versioning") {
        let mut ver_bits = Vec::new();
        if let Some(l) = &latest {
            ver_bits.push(format!("latest={l}"));
        }
        if let Some(r) = &release {
            ver_bits.push(format!("release={r}"));
        }
        if !versions.is_empty() {
            ver_bits.push(format!("{} versions", versions.len()));
        }
        if !ver_bits.is_empty() {
            let line = format!("Versioning: {}", ver_bits.join(", "));
            headings.push("Versioning".to_owned());
            workflow_steps.push(line.clone());
            summary_parts.push(line);
        }
    }

    // Extract <dependencies> summary
    let lower = bounded.to_ascii_lowercase();
    let mut dep_items = Vec::new();
    let mut cursor = 0usize;
    while dep_items.len() < 8 {
        let Some(rel_start) = lower[cursor..].find("<dependency>") else {
            break;
        };
        let start = cursor + rel_start;
        let Some(rel_end) = lower[start..].find("</dependency>") else {
            break;
        };
        let block = &bounded[start..start + rel_end + "</dependency>".len()];
        let dg = extract_xml_tag_first(block, "groupId").unwrap_or_default();
        let da = extract_xml_tag_first(block, "artifactId").unwrap_or_default();
        let dv = extract_xml_tag_first(block, "version");
        if !da.is_empty() {
            let dep_label = match (dg.is_empty(), dv) {
                (false, Some(v)) => format!("{dg}:{da}:{v}"),
                (false, None) => format!("{dg}:{da}"),
                (true, Some(v)) => format!("{da}:{v}"),
                (true, None) => da,
            };
            dep_items.push(dep_label.clone());
            if api_terms.len() < MAX_API_TERMS {
                api_terms.push(dep_label);
            }
        }
        cursor = start + rel_end + "</dependency>".len();
    }
    if !dep_items.is_empty() {
        headings.push("Dependencies".to_owned());
        let line = format!("Dependencies: {}", dep_items.join(", "));
        workflow_steps.push(truncate_chars(&line, 160));
        summary_parts.push(line);
    }

    let joined = summary_parts.join(" · ");
    let summary = truncate_chars(
        if summary_parts.is_empty() {
            title.as_str()
        } else {
            &joined
        },
        MAX_SUMMARY_CHARS,
    );

    WebWorkflowEntry {
        id: stable_entry_id(&validated.normalized),
        url: validated.normalized.clone(),
        host: validated.host.clone(),
        title: truncate_chars(&title, MAX_TITLE_CHARS),
        summary,
        headings,
        workflow_steps,
        api_terms,
        source_mode: source_mode.to_owned(),
        repo_workflow: None,
        topic_query: None,
        updated_at_epoch_ms: now_epoch_ms(),
    }
}

/// Extracts a bounded, plain-text workflow summary from HTML or plain documentation text.
pub fn extract_workflow_entry(
    validated: &ValidatedUrl,
    content: &str,
    is_html: bool,
    source_mode: &str,
) -> WebWorkflowEntry {
    let bounded = if content.len() > MAX_EXCERPT_CHARS && !is_html {
        &content[..MAX_EXCERPT_CHARS]
    } else if content.len() > MAX_FETCH_BYTES {
        &content[..MAX_FETCH_BYTES]
    } else {
        content
    };

    let title = if is_html {
        extract_tag_contents_ci(bounded, "title", 1)
            .into_iter()
            .next()
            .unwrap_or_else(|| validated.host.clone())
    } else {
        bounded
            .lines()
            .map(str::trim)
            .find(|l| l.len() >= 3)
            .map(|l| l.trim_start_matches(['#', '-', '*', ' ']).to_owned())
            .unwrap_or_else(|| validated.host.clone())
    };

    let mut headings = Vec::new();
    if is_html {
        for tag in ["h1", "h2", "h3"] {
            for h in extract_tag_contents_ci(bounded, tag, MAX_HEADINGS) {
                if !headings.iter().any(|x: &String| x.eq_ignore_ascii_case(&h)) {
                    headings.push(h);
                }
                if headings.len() >= MAX_HEADINGS {
                    break;
                }
            }
            if headings.len() >= MAX_HEADINGS {
                break;
            }
        }
    } else {
        for line in bounded.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                let h = trimmed.trim_start_matches('#').trim();
                if h.len() >= 3 && h.len() <= 140 && !headings.iter().any(|x: &String| x.eq_ignore_ascii_case(h)) {
                    headings.push(h.to_owned());
                }
                if headings.len() >= MAX_HEADINGS {
                    break;
                }
            }
        }
    }

    let plain_text = if is_html {
        strip_html_to_text(bounded)
    } else {
        bounded
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };

    let workflow_steps = extract_workflow_lines(&plain_text);
    let api_terms = extract_api_terms(&plain_text);

    let summary_source = if !plain_text.is_empty() {
        plain_text
            .lines()
            .filter(|l| l.len() >= 20)
            .take(4)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        headings.join(" · ")
    };
    let summary = truncate_chars(
        if summary_source.is_empty() {
            title.as_str()
        } else {
            summary_source.as_str()
        },
        MAX_SUMMARY_CHARS,
    );

    WebWorkflowEntry {
        id: stable_entry_id(&validated.normalized),
        url: validated.normalized.clone(),
        host: validated.host.clone(),
        title: truncate_chars(&title, MAX_TITLE_CHARS),
        summary,
        headings,
        workflow_steps,
        api_terms,
        source_mode: source_mode.to_owned(),
        repo_workflow: None,
        topic_query: None,
        updated_at_epoch_ms: now_epoch_ms(),
    }
}

// =========================================================================
// 1. GitHub Repository Code Discovery & Workflow Extraction
// =========================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRepoTarget {
    pub owner: String,
    pub repo: String,
    pub branch: Option<String>,
    pub subpath: Option<String>,
    pub is_blob: bool,
}

/// Parses `github.com/<owner>/<repo>`, `/tree/<branch>[/<subdir>]`, and `/blob/<branch>/<file>`.
pub fn parse_github_repo_target(validated: &ValidatedUrl) -> Option<GitHubRepoTarget> {
    if validated.host != "github.com" {
        return None;
    }
    let (raw_path, _) = split_url_path_query(&validated.normalized);
    if raw_path.contains("..") || raw_path.contains('\\') {
        return None;
    }
    let segments: Vec<&str> = raw_path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if !has_safe_url_segments(&segments) || segments.len() < 2 {
        return None;
    }
    let owner = segments[0].to_owned();
    let repo = segments[1]
        .strip_suffix(".git")
        .unwrap_or(segments[1])
        .to_owned();
    if owner.is_empty() || repo.is_empty() {
        return None;
    }

    if segments.len() == 2 {
        return Some(GitHubRepoTarget {
            owner,
            repo,
            branch: None,
            subpath: None,
            is_blob: false,
        });
    }
    if segments.len() >= 4 && segments[2] == "tree" {
        let branch = segments[3].to_owned();
        let subpath = if segments.len() > 4 {
            Some(segments[4..].join("/"))
        } else {
            None
        };
        return Some(GitHubRepoTarget {
            owner,
            repo,
            branch: Some(branch),
            subpath,
            is_blob: false,
        });
    }
    if segments.len() >= 5 && segments[2] == "blob" {
        return Some(GitHubRepoTarget {
            owner,
            repo,
            branch: Some(segments[3].to_owned()),
            subpath: Some(segments[4..].join("/")),
            is_blob: true,
        });
    }
    None
}

fn should_skip_repo_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || parts.iter().any(|p| *p == "." || *p == "..") {
        return true;
    }
    const SKIP_DIRS: &[&str] = &[
        "target",
        "node_modules",
        "dist",
        ".git",
        ".github",
        "build",
        "out",
        ".next",
        ".gradle",
        "vendor",
        "__pycache__",
        ".idea",
        ".vscode",
    ];
    if parts[..parts.len().saturating_sub(1)]
        .iter()
        .any(|dir| SKIP_DIRS.contains(dir))
    {
        return true;
    }
    let file_name = parts[parts.len() - 1];
    const SKIP_FILES: &[&str] = &[
        "cargo.lock",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lockb",
        "poetry.lock",
        "composer.lock",
        "gradle.lockfile",
        "go.sum",
    ];
    if SKIP_FILES.contains(&file_name) {
        return true;
    }
    const SKIP_EXTS: &[&str] = &[
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".svg", ".bmp", ".mp4", ".mov", ".mkv",
        ".avi", ".webm", ".mp3", ".wav", ".flac", ".ogg", ".zip", ".tar", ".gz", ".bz2", ".7z",
        ".so", ".dll", ".exe", ".dylib", ".a", ".lib", ".o", ".obj", ".bin", ".pdf", ".wasm",
        ".gguf", ".safetensors", ".onnx", ".ttf", ".otf", ".woff", ".woff2", ".jar", ".apk", ".aar",
    ];
    SKIP_EXTS.iter().any(|ext| file_name.ends_with(ext))
}

fn repo_file_priority(path: &str) -> Option<u8> {
    if should_skip_repo_path(path) {
        return None;
    }
    let norm = path.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);

    if matches!(
        file_name,
        "cargo.toml"
            | "package.json"
            | "build.gradle"
            | "build.gradle.kts"
            | "settings.gradle"
            | "settings.gradle.kts"
            | "cmakelists.txt"
            | "pyproject.toml"
            | "go.mod"
    ) {
        return Some(0);
    }
    if matches!(
        file_name,
        "main.rs"
            | "lib.rs"
            | "main.kt"
            | "mainactivity.kt"
            | "mainactivity.java"
            | "main.java"
            | "main.ts"
            | "main.tsx"
            | "app.tsx"
            | "index.ts"
            | "index.tsx"
            | "index.js"
            | "main.py"
            | "main.go"
            | "main.cpp"
            | "main.c"
            | "androidmanifest.xml"
            | "readme.md"
    ) {
        return Some(1);
    }
    const SOURCE_EXTS: &[&str] = &[
        ".rs", ".kt", ".kts", ".java", ".gradle", ".ts", ".tsx", ".js", ".py", ".c", ".cc", ".cpp",
        ".h", ".hpp", ".go", ".xml", ".json",
    ];
    if SOURCE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
        return Some(2);
    }
    if file_name.ends_with(".md") {
        return Some(3);
    }
    None
}

fn language_for_repo_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".rs") || lower.ends_with("cargo.toml") {
        "rust"
    } else if lower.ends_with(".kt") || lower.ends_with(".kts") || lower.ends_with(".gradle") {
        "kotlin/gradle"
    } else if lower.ends_with(".java") {
        "java"
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") {
        "typescript"
    } else if lower.ends_with(".js") || lower.ends_with("package.json") {
        "javascript"
    } else if lower.ends_with(".py") || lower.ends_with("pyproject.toml") {
        "python"
    } else if lower.ends_with(".c")
        || lower.ends_with(".cc")
        || lower.ends_with(".cpp")
        || lower.ends_with(".h")
        || lower.ends_with(".hpp")
        || lower.ends_with("cmakelists.txt")
    {
        "c/c++"
    } else if lower.ends_with(".go") || lower.ends_with("go.mod") {
        "go"
    } else if lower.ends_with(".xml") {
        "xml"
    } else {
        "docs"
    }
}

/// Parses GitHub `git/trees/<ref>?recursive=1` JSON and returns prioritized source file paths.
pub fn select_github_tree_paths(
    tree_json: &str,
    subpath: Option<&str>,
    max_files: usize,
) -> Vec<String> {
    #[derive(Deserialize)]
    struct GhTreeItem {
        path: String,
        #[serde(rename = "type")]
        kind: Option<String>,
        size: Option<u64>,
    }
    #[derive(Deserialize)]
    struct GhTreeResponse {
        tree: Option<Vec<GhTreeItem>>,
    }

    let Ok(parsed) = serde_json::from_str::<GhTreeResponse>(tree_json) else {
        return Vec::new();
    };
    let Some(items) = parsed.tree else {
        return Vec::new();
    };

    let prefix = subpath
        .map(|s| s.trim_matches('/').to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut ranked: Vec<(u8, usize, String)> = Vec::new();
    for item in items {
        if item.kind.as_deref() != Some("blob") {
            continue;
        }
        if item.size.is_some_and(|sz| sz > (MAX_REPO_FILE_BYTES as u64) * 3) {
            continue;
        }
        let clean = item.path.replace('\\', "/");
        if let Some(ref p) = prefix {
            let low = clean.to_ascii_lowercase();
            if low != *p && !low.starts_with(&format!("{p}/")) {
                continue;
            }
        }
        if let Some(priority) = repo_file_priority(&clean) {
            ranked.push((priority, clean.len(), clean));
        }
    }
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    ranked
        .into_iter()
        .take(max_files)
        .map(|(_, _, p)| p)
        .collect()
}

/// Parses GitHub `git/trees/<ref>?recursive=1` JSON and returns the full filtered list
/// of non-binary, non-ignored file paths so nested folders are preserved even for unfetched files.
pub fn select_github_full_file_tree(
    tree_json: &str,
    subpath: Option<&str>,
    max_paths: usize,
) -> Vec<String> {
    #[derive(Deserialize)]
    struct GhTreeItem {
        path: String,
        #[serde(rename = "type")]
        kind: Option<String>,
    }
    #[derive(Deserialize)]
    struct GhTreeResponse {
        tree: Option<Vec<GhTreeItem>>,
    }

    let Ok(parsed) = serde_json::from_str::<GhTreeResponse>(tree_json) else {
        return Vec::new();
    };
    let Some(items) = parsed.tree else {
        return Vec::new();
    };
    let prefix = subpath
        .map(|s| s.trim_matches('/').to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut out = Vec::new();
    for item in items {
        if item.kind.as_deref() != Some("blob") {
            continue;
        }
        let clean = item.path.replace('\\', "/").trim_start_matches('/').to_owned();
        if let Some(ref p) = prefix {
            let low = clean.to_ascii_lowercase();
            if low != *p && !low.starts_with(&format!("{p}/")) {
                continue;
            }
        }
        if should_skip_repo_path(&clean) {
            continue;
        }
        if !out.contains(&clean) {
            out.push(clean);
            if out.len() >= max_paths {
                break;
            }
        }
    }
    out.sort();
    out
}

fn push_unique_capped(list: &mut Vec<String>, item: String, max_len: usize) {
    let trimmed = item.trim();
    if trimmed.is_empty() || list.len() >= max_len {
        return;
    }
    if !list.iter().any(|existing| existing.eq_ignore_ascii_case(trimmed)) {
        list.push(truncate_chars(trimmed, 120));
    }
}

fn extract_ident_after(line: &str, keyword: &str) -> Option<String> {
    let idx = line.find(keyword)?;
    let rest = line[idx + keyword.len()..].trim_start();
    let ident: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.len() >= 2 {
        Some(ident)
    } else {
        None
    }
}

/// Extracts compact architecture, dependency edges, pipeline stages, symbols, and markers
/// from one or more source code files (GitHub repo or pasted multi-file snippets).
pub fn extract_repo_workflow_summary(
    files: &[RepoFileSnippet],
) -> (RepoWorkflowSummary, Vec<String>, Vec<String>, Vec<String>) {
    extract_repo_workflow_summary_with_tree(files, &[])
}

pub fn extract_repo_workflow_summary_with_tree(
    files: &[RepoFileSnippet],
    full_file_tree: &[String],
) -> (RepoWorkflowSummary, Vec<String>, Vec<String>, Vec<String>) {
    let mut lang_counts: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    let mut modules = Vec::new();
    let mut entrypoints = Vec::new();
    let mut edges = Vec::new();
    let mut stages = Vec::new();
    let mut symbols = Vec::new();
    let mut markers = Vec::new();
    let mut api_terms = Vec::new();

    let mut has_ingest = false;
    let mut has_decode = false;
    let mut has_transform = false;
    let mut has_output = false;

    let mut snapshot_candidates: Vec<(u8, RepoFileSnapshot)> = Vec::new();
    for file in files.iter().take(MAX_REPO_FILES) {
        let path = file.path.replace('\\', "/");
        let lower_path = path.to_ascii_lowercase();
        let file_name = lower_path.rsplit('/').next().unwrap_or(&lower_path);
        let lang = language_for_repo_path(&path);
        if lang != "docs" {
            *lang_counts.entry(lang).or_insert(0) += 1;
        }

        if let Some((top, _)) = path.split_once('/') {
            if !top.is_empty() && !matches!(top, "src" | "app" | "crates") {
                push_unique_capped(&mut modules, top.to_owned(), 10);
            } else if matches!(top, "crates" | "packages" | "modules" | "app") {
                let parts: Vec<&str> = path.split('/').collect();
                if parts.len() >= 2 {
                    push_unique_capped(&mut modules, format!("{}/{}", parts[0], parts[1]), 10);
                }
            }
        }
        let is_entrypoint_file = repo_file_priority(&path) == Some(1) && !file_name.ends_with(".md");
        if is_entrypoint_file {
            push_unique_capped(&mut entrypoints, path.clone(), 8);
        }

        let bounded = bounded_utf8_prefix(&file.content, MAX_REPO_FILE_BYTES);
        let lower_content = bounded.to_ascii_lowercase();

        if lower_path.contains("ingest")
            || lower_path.contains("input")
            || lower_path.contains("loader")
            || lower_content.contains("read_to_string")
            || lower_content.contains("mediaextractor")
            || lower_content.contains("fetch(")
        {
            has_ingest = true;
        }
        if lower_path.contains("codec")
            || lower_path.contains("demux")
            || lower_path.contains("decode")
            || lower_path.contains("parse")
            || lower_content.contains("mediacodec")
            || lower_content.contains("serde_json")
        {
            has_decode = true;
        }
        if lower_path.contains("render")
            || lower_path.contains("timeline")
            || lower_path.contains("shader")
            || lower_path.contains("transform")
            || lower_content.contains("wgpu")
            || lower_content.contains("vulkan")
            || lower_content.contains("surface")
        {
            has_transform = true;
        }
        if lower_path.contains("export")
            || lower_path.contains("mux")
            || lower_path.contains("ui")
            || lower_path.contains("activity")
            || lower_path.contains("screen")
            || lower_content.contains("mediamuxer")
            || lower_content.contains("invoke(")
        {
            has_output = true;
        }

        let mut file_imports: Vec<String> = Vec::new();
        let mut file_symbols: Vec<String> = Vec::new();
        let mut file_xml_ids: Vec<String> = Vec::new();

        for (line_idx, raw_line) in bounded.lines().enumerate() {
            let line = raw_line.trim();
            let lower_line = line.to_ascii_lowercase();

            // Dependency edges (imports, mod, use, JNI, IPC)
            if let Some(rest) = line.strip_prefix("mod ") {
                let target = rest.trim_end_matches([';', '{', ' ']);
                if !target.is_empty() && !target.contains(' ') {
                    push_unique_capped(&mut edges, format!("{path} -> {target} (mod)"), 10);
                    push_unique_capped(&mut file_imports, target.to_owned(), MAX_SNAPSHOT_IMPORTS);
                }
            } else if line.starts_with("use ") && line.contains("::") {
                let target = line
                    .trim_start_matches("use ")
                    .split("::")
                    .take(2)
                    .collect::<Vec<_>>()
                    .join("::")
                    .trim_end_matches([';', '{', '*', ' '])
                    .to_owned();
                push_unique_capped(&mut edges, format!("{path} -> {target} (use)"), 10);
                push_unique_capped(&mut file_imports, target, MAX_SNAPSHOT_IMPORTS);
            } else if line.starts_with("import ") {
                let cleaned = line
                    .trim_start_matches("import ")
                    .split("from ")
                    .last()
                    .unwrap_or("")
                    .trim_matches(['"', '\'', ';', ' ']);
                if cleaned.len() >= 2 && cleaned.len() <= 64 {
                    push_unique_capped(&mut edges, format!("{path} -> {cleaned} (import)"), 10);
                    push_unique_capped(&mut file_imports, cleaned.to_owned(), MAX_SNAPSHOT_IMPORTS);
                }
            } else if lower_line.starts_with("package ") && !line.contains('{') {
                let pkg = line
                    .trim_start_matches("package ")
                    .trim_end_matches([';', ' ']);
                if pkg.len() >= 2 && pkg.len() <= 64 {
                    push_unique_capped(&mut file_imports, format!("pkg:{pkg}"), MAX_SNAPSHOT_IMPORTS);
                }
            }
            if lower_line.contains("external fun ")
                || lower_line.contains("system.loadlibrary")
                || lower_line.contains("java_")
                || lower_line.contains("jni")
            {
                push_unique_capped(&mut edges, format!("{path} -> native bridge (JNI)"), 10);
                push_unique_capped(&mut api_terms, "JNI".to_owned(), MAX_API_TERMS);
                push_unique_capped(&mut file_imports, "JNI".to_owned(), MAX_SNAPSHOT_IMPORTS);
            }
            if lower_line.contains("tauri::command")
                || lower_line.contains("invoke(")
                || lower_line.contains("invokedesktop")
            {
                push_unique_capped(&mut edges, format!("{path} -> host bridge (IPC)"), 10);
                push_unique_capped(&mut file_imports, "IPC".to_owned(), MAX_SNAPSHOT_IMPORTS);
            }

            // Android XML IDs / layout references
            extract_xml_and_layout_refs(line, &lower_path, &mut file_xml_ids);

            // Key public symbols (per-file snapshot captures broader set including private helpers)
            for (kw, kind) in [
                ("pub struct ", "struct"),
                ("pub enum ", "enum"),
                ("pub trait ", "trait"),
                ("pub async fn ", "fn"),
                ("pub fn ", "fn"),
                ("export default function ", "export function"),
                ("export async function ", "export function"),
                ("export function ", "export function"),
                ("export class ", "export class"),
                ("export interface ", "export interface"),
                ("export const ", "export"),
                ("struct ", "struct"),
                ("enum ", "enum"),
                ("class ", "class"),
                ("interface ", "interface"),
                ("object ", "object"),
                ("override fun ", "fun"),
                ("private fun ", "fun"),
                ("suspend fun ", "fun"),
                ("fun ", "fun"),
                ("fn ", "fn"),
                ("def ", "def"),
            ] {
                if line.starts_with(kw) {
                    if let Some(name) = extract_ident_after(line, kw) {
                        let is_public_or_major = kw.starts_with("pub ")
                            || kw.starts_with("export ")
                            || matches!(kind, "class" | "interface" | "object" | "fun" | "def");
                        if is_public_or_major {
                            push_unique_capped(
                                &mut symbols,
                                format!("{kind} {name} ({path}:{})", line_idx + 1),
                                12,
                            );
                            push_unique_capped(&mut api_terms, name.clone(), MAX_API_TERMS);
                        }
                        push_unique_capped(
                            &mut file_symbols,
                            format!("{kind} {name}"),
                            MAX_SNAPSHOT_SYMBOLS,
                        );
                    }
                    break;
                }
            }

            // Notable markers
            if line.contains("TODO")
                || line.contains("FIXME")
                || line.contains("unimplemented!(")
                || line.contains("todo!(")
            {
                push_unique_capped(
                    &mut markers,
                    format!("{path}:{}: {}", line_idx + 1, truncate_chars(line, 64)),
                    8,
                );
            }
        }

        // Snapshot priority: entrypoints/Activities/layouts first, then source files, then manifests, docs last.
        let snap_rank = if is_entrypoint_file
            || lower_path.contains("activity.")
            || lower_path.contains("res/layout/")
            || file_name == "androidmanifest.xml"
            || matches!(file_name, "main.rs" | "lib.rs" | "main.kt" | "index.ts" | "app.tsx")
        {
            0
        } else if lang != "docs" && repo_file_priority(&path) != Some(0) {
            1
        } else if repo_file_priority(&path) == Some(0) {
            2
        } else {
            3
        };
        let code_excerpt =
            bounded_line_excerpt(bounded, MAX_SNAPSHOT_LINES, MAX_SNAPSHOT_CHARS);
        snapshot_candidates.push((
            snap_rank,
            RepoFileSnapshot {
                path: path.clone(),
                language: lang.to_owned(),
                imports: file_imports,
                key_symbols: file_symbols,
                xml_ids: file_xml_ids,
                code_excerpt,
                content: bounded.to_owned(),
            },
        ));
    }

    snapshot_candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.path.len().cmp(&b.1.path.len()))
            .then_with(|| a.1.path.cmp(&b.1.path))
    });
    let file_snapshots: Vec<RepoFileSnapshot> = snapshot_candidates
        .into_iter()
        .take(MAX_FILE_SNAPSHOTS)
        .map(|(_, s)| s)
        .collect();

    if has_ingest {
        stages.push("input/ingest".to_owned());
    }
    if has_decode {
        stages.push("decode/parse".to_owned());
    }
    if has_transform {
        stages.push("transform/render".to_owned());
    }
    if has_output {
        stages.push("output/export/UI".to_owned());
    }

    let mut pairs: Vec<(&'static str, usize)> = lang_counts.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let stack_languages: Vec<String> = pairs
        .into_iter()
        .take(6)
        .map(|(l, c)| format!("{l} ({c})"))
        .collect();

    let (readme_purpose, readme_headings) = extract_readme_purpose_and_headings(files);

    let mut raw_execution_flow = Vec::new();
    if !entrypoints.is_empty() {
        push_unique_capped(
            &mut raw_execution_flow,
            format!("entry ({})", entrypoints[0]),
            6,
        );
    }
    for stage in &stages {
        push_unique_capped(&mut raw_execution_flow, stage.clone(), 6);
    }
    if raw_execution_flow.len() < 3 && !edges.is_empty() {
        for edge in edges.iter().take(3) {
            let clean_edge = edge
                .split(" (")
                .next()
                .unwrap_or(edge.as_str())
                .trim()
                .to_owned();
            push_unique_capped(&mut raw_execution_flow, clean_edge, 6);
        }
    }
    if raw_execution_flow.len() < 3 && !readme_headings.is_empty() {
        for h in readme_headings.iter().take(4) {
            push_unique_capped(&mut raw_execution_flow, h.clone(), 6);
        }
    }
    let execution_flow =
        crate::self_improvement::deduplicate_workflow_steps(&raw_execution_flow, None, 6);

    let flow_chain_lower = execution_flow.join(" -> ").to_ascii_lowercase();
    let stage_chain_lower = stages.join(" -> ").to_ascii_lowercase();
    let readme_lower = readme_purpose.trim().to_ascii_lowercase();
    let readme_repeats_chain = !readme_purpose.is_empty()
        && (readme_lower.starts_with("how it works:")
            || (!flow_chain_lower.is_empty() && readme_lower.contains(&flow_chain_lower))
            || (!stage_chain_lower.is_empty() && readme_lower.contains(&stage_chain_lower)));

    let purpose = if !readme_purpose.is_empty() && !readme_repeats_chain {
        readme_purpose
    } else if !entrypoints.is_empty() || !modules.is_empty() {
        let lead_stack = stack_languages
            .first()
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("Source");
        let focus = if !modules.is_empty() {
            modules.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        } else {
            entrypoints[0].clone()
        };
        format!("{lead_stack} project organized around {focus}.")
    } else {
        String::new()
    };

    let mut headings = Vec::new();
    if !purpose.is_empty() {
        headings.push(format!("Purpose: {purpose}"));
    }
    if !stack_languages.is_empty() {
        headings.push(format!("Stack: {}", stack_languages.join(", ")));
    }
    if !execution_flow.is_empty() {
        headings.push(format!("How it works: {}", execution_flow.join(" -> ")));
    }
    if !entrypoints.is_empty() {
        headings.push(format!("Entrypoints: {}", entrypoints.join(", ")));
    }
    for h in readme_headings.iter().take(3) {
        push_unique_capped(&mut headings, h.clone(), MAX_HEADINGS);
    }

    let mut workflow_steps = Vec::new();
    if !purpose.is_empty() {
        workflow_steps.push(format!("Purpose: {purpose}"));
    }
    if !execution_flow.is_empty() {
        workflow_steps.push(format!("How it works: {}", execution_flow.join(" -> ")));
    } else if !stages.is_empty() {
        workflow_steps.push(format!("Pipeline: {}", stages.join(" -> ")));
    }
    if !modules.is_empty() {
        workflow_steps.push(format!("Modules: {}", modules.join(", ")));
    }
    if !edges.is_empty() {
        workflow_steps.push(format!(
            "Key links: {}",
            edges.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    if !symbols.is_empty() {
        workflow_steps.push(format!(
            "Symbols: {}",
            symbols.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !markers.is_empty() {
        workflow_steps.push(format!(
            "Markers: {}",
            markers.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
        ));
    }

    let file_tree: Vec<String> = if full_file_tree.is_empty() {
        files
            .iter()
            .take(MAX_REPO_FILES)
            .map(|f| f.path.replace('\\', "/").trim_start_matches('/').to_owned())
            .take(MAX_FILE_TREE_PATHS)
            .collect()
    } else {
        full_file_tree
            .iter()
            .take(MAX_FILE_TREE_PATHS)
            .cloned()
            .collect()
    };

    let workflow_graph = (!entrypoints.is_empty() || !modules.is_empty() || !edges.is_empty())
            .then(|| CompactWorkflowGraph {
                entrypoint: entrypoints
                    .first()
                    .cloned()
                    .or_else(|| file_tree.first().cloned())
                    .unwrap_or_default(),
                key_modules: modules.iter().take(10).cloned().collect(),
                edges: edges.iter().take(12).cloned().collect(),
                flow_steps: if execution_flow.is_empty() {
                    vec![
                        "input".to_owned(),
                        "router/parser".to_owned(),
                        "core engine".to_owned(),
                        "cache/UI".to_owned(),
                    ]
                } else {
                    execution_flow.iter().take(6).cloned().collect()
                },
            });

    let workflow_graphs = entrypoints
            .iter()
            .take(4)
            .map(|ep| CompactWorkflowGraph {
                entrypoint: ep.clone(),
                key_modules: modules.iter().take(6).cloned().collect(),
                edges: edges
                    .iter()
                    .filter(|e| e.starts_with(ep.as_str()))
                    .take(8)
                    .cloned()
                    .collect(),
                flow_steps: if execution_flow.is_empty() {
                    vec![
                        "input".to_owned(),
                        "router/parser".to_owned(),
                        "core engine".to_owned(),
                        "cache/UI".to_owned(),
                    ]
                } else {
                    execution_flow.iter().take(6).cloned().collect()
                },
            })
            .collect();

    let summary = RepoWorkflowSummary {
        purpose,
        stack_languages,
        workspace_modules: modules,
        entrypoints,
        dependency_edges: edges,
        pipeline_stages: stages,
        execution_flow,
        public_symbols: symbols,
        markers,
        files_analyzed: files.len().min(MAX_REPO_FILES),
        file_tree,
        file_snapshots,
        workflow_graph,
        workflow_graphs,
    };
    (summary, headings, workflow_steps, api_terms)
}

fn extract_readme_purpose_and_headings(files: &[RepoFileSnippet]) -> (String, Vec<String>) {
    let Some(readme) = files.iter().find(|f| {
        let lower = f.path.replace('\\', "/").to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower);
        matches!(base, "readme.md" | "readme.markdown" | "readme.txt")
    }) else {
        return (String::new(), Vec::new());
    };

    let mut purpose = String::new();
    let mut headings = Vec::new();
    for raw in bounded_utf8_prefix(&readme.content, MAX_REPO_FILE_BYTES).lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with("![")
            || line.starts_with("[![")
            || line.starts_with("<img")
            || line.starts_with("<p align")
        {
            continue;
        }
        if line.starts_with('#') {
            let heading = line
                .trim_start_matches('#')
                .replace(['`', '*', '_', '~'], "")
                .trim()
                .to_owned();
            if (3..=64).contains(&heading.len()) {
                let lower = heading.to_ascii_lowercase();
                if !matches!(
                    lower.as_str(),
                    "table of contents" | "license" | "contributing" | "badges" | "sponsor" | "sponsors"
                ) {
                    push_unique_capped(&mut headings, heading, 6);
                }
            }
            continue;
        }
        if purpose.is_empty()
            && !line.starts_with("```")
            && !line.starts_with('|')
            && !line.starts_with("---")
            && line.len() >= 24
        {
            let cleaned = strip_html_to_text(line)
                .replace(['`', '*', '_', '~'], "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if cleaned.len() >= 20 && !cleaned.to_ascii_lowercase().starts_with("license") {
                purpose = truncate_chars(&cleaned, 160);
            }
        }
    }
    (purpose, headings)
}

fn bounded_utf8_prefix(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn bounded_line_excerpt(text: &str, max_lines: usize, max_chars: usize) -> String {
    let mut out = String::new();
    let mut chars_used = 0usize;
    for (idx, line) in text.lines().take(max_lines).enumerate() {
        let sep = usize::from(idx > 0);
        let line_chars = line.chars().count();
        if idx > 0 && chars_used + sep + line_chars > max_chars {
            break;
        }
        if idx > 0 {
            out.push('\n');
            chars_used += 1;
        }
        if chars_used + line_chars > max_chars {
            let remain = max_chars.saturating_sub(chars_used);
            for ch in line.chars().take(remain) {
                out.push(ch);
            }
            break;
        }
        out.push_str(line);
        chars_used += line_chars;
    }
    out
}

fn extract_xml_and_layout_refs(line: &str, lower_path: &str, out: &mut Vec<String>) {
    if lower_path.ends_with(".xml") {
        // Root or view tag in Android layouts
        if let Some(after_lt) = line.strip_prefix('<') {
            if !after_lt.starts_with('/') && !after_lt.starts_with('?') && !after_lt.starts_with('!') {
                let tag: String = after_lt
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':'))
                    .collect();
                let short_tag = tag.rsplit('.').next().unwrap_or(&tag);
                if matches!(
                    short_tag,
                    "LinearLayout"
                        | "ConstraintLayout"
                        | "RelativeLayout"
                        | "FrameLayout"
                        | "ScrollView"
                        | "CoordinatorLayout"
                        | "RecyclerView"
                        | "SurfaceView"
                        | "TextureView"
                        | "VideoView"
                        | "activity"
                        | "manifest"
                        | "application"
                        | "service"
                ) {
                    push_unique_capped(out, format!("layout:{short_tag}"), MAX_SNAPSHOT_XML_IDS);
                }
            }
        }
        // android:id="@+id/..." or android:name="..."
        for marker in ["@+id/", "@id/"] {
            let mut rest = line;
            while let Some(pos) = rest.find(marker) {
                let after = &rest[pos + marker.len()..];
                let ident: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !ident.is_empty() {
                    push_unique_capped(out, format!("@id/{ident}"), MAX_SNAPSHOT_XML_IDS);
                }
                rest = after;
            }
        }
        if lower_path.ends_with("androidmanifest.xml") {
            if let Some(pos) = line.find("android:name=\"") {
                let after = &line[pos + "android:name=\"".len()..];
                if let Some(end) = after.find('"') {
                    let val = &after[..end];
                    if !val.is_empty() && val.len() <= 64 {
                        push_unique_capped(out, val.to_owned(), MAX_SNAPSHOT_XML_IDS);
                    }
                }
            }
        }
    } else {
        // Kotlin / Java references to layouts and view IDs
        for marker in ["R.layout.", "R.id."] {
            let mut rest = line;
            while let Some(pos) = rest.find(marker) {
                let after = &rest[pos + marker.len()..];
                let ident: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !ident.is_empty() {
                    push_unique_capped(out, format!("{marker}{ident}"), MAX_SNAPSHOT_XML_IDS);
                }
                rest = after;
            }
        }
    }
}

fn build_repo_entry_from_snippets(
    validated: &ValidatedUrl,
    title: &str,
    snippets: &[RepoFileSnippet],
    source_mode: &str,
) -> WebWorkflowEntry {
    build_repo_entry_from_snippets_with_tree(validated, title, snippets, source_mode, &[])
}

fn build_repo_entry_from_snippets_with_tree(
    validated: &ValidatedUrl,
    title: &str,
    snippets: &[RepoFileSnippet],
    source_mode: &str,
    full_file_tree: &[String],
) -> WebWorkflowEntry {
    let (repo_workflow, headings, workflow_steps, api_terms) =
        extract_repo_workflow_summary_with_tree(snippets, full_file_tree);
    let mut parts = Vec::new();
    if !repo_workflow.stack_languages.is_empty() {
        parts.push(format!("Stack: {}", repo_workflow.stack_languages.join(", ")));
    }
    if !repo_workflow.pipeline_stages.is_empty() {
        parts.push(format!("Flow: {}", repo_workflow.pipeline_stages.join(" -> ")));
    }
    if !repo_workflow.entrypoints.is_empty() {
        parts.push(format!("Entrypoints: {}", repo_workflow.entrypoints.join(", ")));
    }
    if !repo_workflow.workspace_modules.is_empty() {
        parts.push(format!("Modules: {}", repo_workflow.workspace_modules.join(", ")));
    }
    if !repo_workflow.markers.is_empty() {
        parts.push(format!("{} TODO/stub markers", repo_workflow.markers.len()));
    }
    let joined = parts.join(" · ");
    let summary = truncate_chars(
        if parts.is_empty() {
            title
        } else {
            &joined
        },
        MAX_SUMMARY_CHARS,
    );

    WebWorkflowEntry {
        id: stable_entry_id(&validated.normalized),
        url: validated.normalized.clone(),
        host: validated.host.clone(),
        title: truncate_chars(title, MAX_TITLE_CHARS),
        summary,
        headings,
        workflow_steps,
        api_terms,
        source_mode: source_mode.to_owned(),
        repo_workflow: Some(repo_workflow),
        topic_query: None,
        updated_at_epoch_ms: now_epoch_ms(),
    }
}

/// Indexes multiple user-pasted code snippets (`path` + code) locally into a `RepoWorkflowSummary`.
/// Always works offline even when `training_internet_enabled` is `false`.
pub fn learn_repo_from_snippets(
    guard: &PathGuard,
    root: &Path,
    raw_url: &str,
    snippets: &[RepoFileSnippet],
) -> WebWorkflowActionReply {
    let internet_on = load_training_internet_enabled(guard, root);
    let mut store = WebWorkflowStore::load_or_default(guard, root);
    let validated = match validate_https_public_url(raw_url) {
        Ok(v) => v,
        Err(reason) => {
            return WebWorkflowActionReply {
                status: WebWorkflowStatus::Blocked,
                message: reason,
                entry: None,
                entries: store.entries,
                training_internet_enabled: internet_on,
            };
        }
    };
    let clean: Vec<RepoFileSnippet> = snippets
        .iter()
        .filter(|s| !s.path.trim().is_empty() && s.content.trim().len() >= 4 && !should_skip_repo_path(&s.path))
        .take(MAX_REPO_FILES)
        .map(|s| RepoFileSnippet {
            path: s.path.trim().replace('\\', "/"),
            content: s.content.chars().take(MAX_REPO_FILE_BYTES).collect(),
        })
        .collect();
    if clean.is_empty() {
        return WebWorkflowActionReply {
            status: WebWorkflowStatus::Idle,
            message: "Add at least one valid source file path and code snippet to index locally.".to_owned(),
            entry: None,
            entries: store.entries,
            training_internet_enabled: internet_on,
        };
    }
    let title = parse_github_repo_target(&validated)
        .map(|t| format!("{}/{} ({} files)", t.owner, t.repo, clean.len()))
        .unwrap_or_else(|| format!("{} ({} files)", validated.host, clean.len()));
    let entry = build_repo_entry_from_snippets(&validated, &title, &clean, "multi_file");
    store.upsert(entry.clone());
    if let Err(err) = store.save(guard, root) {
        return WebWorkflowActionReply {
            status: WebWorkflowStatus::Blocked,
            message: err,
            entry: None,
            entries: store.entries,
            training_internet_enabled: internet_on,
        };
    }
    WebWorkflowActionReply {
        status: WebWorkflowStatus::Indexed,
        message: format!("Indexed {} source file(s) locally for {}.", clean.len(), entry.host),
        entry: Some(entry),
        entries: store.entries,
        training_internet_enabled: internet_on,
    }
}

fn fetch_github_repo_workflow(
    guard: &PathGuard,
    root: &Path,
    validated: &ValidatedUrl,
    target: &GitHubRepoTarget,
    fetcher: &dyn WebFetcher,
) -> Result<Result<WebWorkflowEntry, (WebWorkflowStatus, String)>, String> {
    if target.is_blob {
        let branch = target.branch.as_deref().unwrap_or("main");
        let file_path = target.subpath.as_deref().unwrap_or("README.md");
        let raw_url = format!(
            "https://raw.githubusercontent.com/{}/{}/{}/{}",
            target.owner, target.repo, branch, file_path
        );
        if !load_training_internet_enabled(guard, root) {
            return Err("Internet for training is OFF".to_owned());
        }
        if validate_https_public_url(&raw_url).is_err() {
            return Ok(Err((WebWorkflowStatus::Blocked, "Invalid GitHub raw URL.".to_owned())));
        }
        return match fetcher.fetch(&raw_url, MAX_REPO_FILE_BYTES, FETCH_TIMEOUT_SECS) {
            FetchOutcome::Text(text) | FetchOutcome::Html(text) => {
                if repo_file_priority(file_path).is_some_and(|p| p <= 2) && !file_path.ends_with(".md") {
                    let entry = build_repo_entry_from_snippets(
                        validated,
                        &format!("{}/{}:{}", target.owner, target.repo, file_path),
                        &[RepoFileSnippet {
                            path: file_path.to_owned(),
                            content: text,
                        }],
                        "github_repo",
                    );
                    Ok(Ok(entry))
                } else {
                    Ok(Ok(extract_workflow_entry(validated, &text, false, "web")))
                }
            }
            FetchOutcome::RateLimited(m) => Ok(Err((WebWorkflowStatus::RateLimited, m))),
            FetchOutcome::CorsBlocked(m) => Ok(Err((WebWorkflowStatus::CorsBlocked, m))),
            FetchOutcome::Offline(m) => Ok(Err((WebWorkflowStatus::Offline, m))),
            FetchOutcome::Blocked(m) => Ok(Err((WebWorkflowStatus::Blocked, m))),
        };
    }

    // Try explicit branch first, then main -> master -> default_branch
    let mut candidate_refs: Vec<String> = Vec::new();
    if let Some(ref b) = target.branch {
        candidate_refs.push(b.clone());
    } else {
        candidate_refs.push("main".to_owned());
        candidate_refs.push("master".to_owned());
    }

    let mut chosen_ref = None;
    let mut selected_paths = Vec::new();
    let mut full_file_tree: Vec<String> = Vec::new();
    let mut last_err = (
        WebWorkflowStatus::Offline,
        "Offline / CORS blocked. Paste source file snippets below to build a RepoWorkflowSummary locally.".to_owned(),
    );

    let mut attempted_default_branch = false;
    let mut idx = 0usize;
    while idx < candidate_refs.len() {
        let ref_name = candidate_refs[idx].clone();
        idx += 1;

        if !load_training_internet_enabled(guard, root) {
            return Err("Internet for training is OFF".to_owned());
        }
        let tree_url = format!(
            "https://api.github.com/repos/{}/{}/git/trees/{}?recursive=1",
            target.owner, target.repo, ref_name
        );
        if validate_https_public_url(&tree_url).is_err() {
            continue;
        }
        match fetcher.fetch(&tree_url, MAX_FETCH_BYTES, FETCH_TIMEOUT_SECS) {
            FetchOutcome::Text(json) | FetchOutcome::Html(json) => {
                let paths = select_github_tree_paths(&json, target.subpath.as_deref(), MAX_REPO_FILES);
                if !paths.is_empty() {
                    chosen_ref = Some(ref_name);
                    full_file_tree = select_github_full_file_tree(
                        &json,
                        target.subpath.as_deref(),
                        MAX_FILE_TREE_PATHS,
                    );
                    selected_paths = paths;
                    break;
                }
            }
            FetchOutcome::RateLimited(m) => {
                return Ok(Err((WebWorkflowStatus::RateLimited, m)));
            }
            FetchOutcome::CorsBlocked(m) => {
                last_err = (WebWorkflowStatus::CorsBlocked, m);
            }
            FetchOutcome::Offline(m) => {
                last_err = (WebWorkflowStatus::Offline, m);
            }
            FetchOutcome::Blocked(m) => {
                return Ok(Err((WebWorkflowStatus::Blocked, m)));
            }
        }

        if chosen_ref.is_none() && idx == candidate_refs.len() && !attempted_default_branch && target.branch.is_none() {
            attempted_default_branch = true;
            if !load_training_internet_enabled(guard, root) {
                return Err("Internet for training is OFF".to_owned());
            }
            let meta_url = format!("https://api.github.com/repos/{}/{}", target.owner, target.repo);
            if let FetchOutcome::Text(meta_json) | FetchOutcome::Html(meta_json) =
                fetcher.fetch(&meta_url, 64 * 1024, FETCH_TIMEOUT_SECS)
            {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&meta_json) {
                    if let Some(def_branch) = val.get("default_branch").and_then(|v| v.as_str()) {
                        if !candidate_refs.iter().any(|r| r == def_branch) {
                            candidate_refs.push(def_branch.to_owned());
                        }
                    }
                }
            }
        }
    }

    let Some(active_ref) = chosen_ref else {
        return Ok(Err(last_err));
    };

    let mut fetched_snippets = Vec::new();
    for rel_path in selected_paths.into_iter().take(MAX_REPO_FILES) {
        if !load_training_internet_enabled(guard, root) {
            return Err("Internet for training is OFF".to_owned());
        }
        let raw_url = format!(
            "https://raw.githubusercontent.com/{}/{}/{}/{}",
            target.owner, target.repo, active_ref, rel_path
        );
        if validate_https_public_url(&raw_url).is_err() {
            continue;
        }
        match fetcher.fetch(&raw_url, MAX_REPO_FILE_BYTES, FETCH_TIMEOUT_SECS) {
            FetchOutcome::Text(content) | FetchOutcome::Html(content) => {
                if !content.trim().is_empty() && !content.contains('\0') {
                    fetched_snippets.push(RepoFileSnippet {
                        path: rel_path,
                        content,
                    });
                }
            }
            FetchOutcome::RateLimited(m) => {
                if fetched_snippets.is_empty() {
                    return Ok(Err((WebWorkflowStatus::RateLimited, m)));
                }
                break;
            }
            _ => continue,
        }
    }

    if fetched_snippets.is_empty() {
        return Ok(Err(last_err));
    }
    let title = format!(
        "{}/{} ({} files)",
        target.owner,
        target.repo,
        fetched_snippets.len()
    );
    Ok(Ok(build_repo_entry_from_snippets_with_tree(
        validated,
        &title,
        &fetched_snippets,
        "github_repo",
        &full_file_tree,
    )))
}

// =========================================================================
// 2. Topic-Based Public Web Research & Train
// =========================================================================

fn percent_encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub fn build_topic_research_url(query: &str) -> Result<ValidatedUrl, String> {
    let clean = truncate_chars(query.trim(), MAX_TOPIC_QUERY_CHARS);
    if clean.len() < 3 {
        return Err("Enter a research topic (at least 3 characters).".to_owned());
    }
    let encoded = percent_encode_query(&clean);
    let url = format!("https://api.duckduckgo.com/?q={encoded}&format=json&no_html=1&skip_disambig=1");
    validate_https_public_url(&url)
}

pub fn build_wikipedia_summary_url(query: &str) -> Result<ValidatedUrl, String> {
    let clean = truncate_chars(query.trim(), 120);
    if clean.len() < 3 {
        return Err("Enter a research topic (at least 3 characters).".to_owned());
    }
    let slug = clean.split_whitespace().collect::<Vec<_>>().join("_");
    let encoded = percent_encode_query(&slug).replace('+', "%20");
    let url = format!("https://en.wikipedia.org/api/rest_v1/page/summary/{encoded}");
    validate_https_public_url(&url)
}

fn distill_wikipedia_summary_to_entry(
    query: &str,
    summary_url: &ValidatedUrl,
    json_raw: &str,
) -> Option<WebWorkflowEntry> {
    let val: serde_json::Value = serde_json::from_str(json_raw).ok()?;
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "disambiguation"
        || kind == "https://mediawiki.org/wiki/HyperSwitch/errors/not_found"
    {
        return None;
    }
    let extract = val
        .get("extract")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.len() >= 40)?;
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| query.trim());
    let description = val
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");

    let mut headings = Vec::new();
    push_unique_capped(&mut headings, title.to_owned(), MAX_HEADINGS);
    if !description.is_empty() {
        push_unique_capped(&mut headings, description.to_owned(), MAX_HEADINGS);
    }
    let mut steps = Vec::new();
    for part in extract.split(". ") {
        let sentence = part.trim().trim_end_matches('.');
        if sentence.len() >= 16 {
            push_unique_capped(
                &mut steps,
                truncate_chars(sentence, 140),
                MAX_WORKFLOW_STEPS,
            );
        }
    }
    let joined = format!("{title}\n{description}\n{extract}");
    let api_terms = extract_api_terms(&joined);
    Some(WebWorkflowEntry {
        id: stable_entry_id(&format!("topic:{}", query.trim().to_ascii_lowercase())),
        url: summary_url.normalized.clone(),
        host: "en.wikipedia.org".to_owned(),
        title: truncate_chars(title, MAX_TITLE_CHARS),
        summary: truncate_chars(extract, MAX_SUMMARY_CHARS),
        headings,
        workflow_steps: steps,
        api_terms,
        source_mode: "topic_research".to_owned(),
        repo_workflow: None,
        topic_query: Some(truncate_chars(query.trim(), MAX_TOPIC_QUERY_CHARS)),
        updated_at_epoch_ms: now_epoch_ms(),
    })
}

fn distill_search_json_to_entry(
    query: &str,
    search_url: &ValidatedUrl,
    json_raw: &str,
) -> Option<WebWorkflowEntry> {
    let val: serde_json::Value = serde_json::from_str(json_raw).ok()?;
    let mut lines = Vec::new();
    let mut headings = Vec::new();
    let mut steps = Vec::new();

    if let Some(heading) = val.get("Heading").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        push_unique_capped(&mut headings, heading.to_owned(), MAX_HEADINGS);
    }
    if let Some(abs) = val
        .get("AbstractText")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        lines.push(abs.trim().to_owned());
    }
    if let Some(topics) = val.get("RelatedTopics").and_then(|v| v.as_array()) {
        for item in topics {
            if lines.len() >= MAX_SEARCH_RESULTS + 1 {
                break;
            }
            if let Some(text) = item.get("Text").and_then(|v| v.as_str()) {
                let clean = text.trim();
                if clean.len() >= 12 {
                    lines.push(clean.to_owned());
                    push_unique_capped(&mut steps, truncate_chars(clean, 140), MAX_WORKFLOW_STEPS);
                }
            } else if let Some(sub) = item.get("Topics").and_then(|v| v.as_array()) {
                for nested in sub {
                    if let Some(text) = nested.get("Text").and_then(|v| v.as_str()) {
                        let clean = text.trim();
                        if clean.len() >= 12 {
                            lines.push(clean.to_owned());
                            push_unique_capped(&mut steps, truncate_chars(clean, 140), MAX_WORKFLOW_STEPS);
                            if lines.len() >= MAX_SEARCH_RESULTS + 1 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    let joined = format!("{}\n{}", headings.join("\n"), lines.join("\n"));
    let api_terms = extract_api_terms(&joined);
    Some(WebWorkflowEntry {
        id: stable_entry_id(&format!("topic:{}", query.trim().to_ascii_lowercase())),
        url: search_url.normalized.clone(),
        host: "web-research".to_owned(),
        title: truncate_chars(query.trim(), MAX_TITLE_CHARS),
        summary: truncate_chars(&lines.join(" · "), MAX_SUMMARY_CHARS),
        headings,
        workflow_steps: steps,
        api_terms,
        source_mode: "topic_research".to_owned(),
        repo_workflow: None,
        topic_query: Some(truncate_chars(query.trim(), MAX_TOPIC_QUERY_CHARS)),
        updated_at_epoch_ms: now_epoch_ms(),
    })
}

fn is_topic_stopword(token: &str) -> bool {
    matches!(
        token,
        "how"
            | "many"
            | "much"
            | "in"
            | "the"
            | "of"
            | "for"
            | "and"
            | "or"
            | "to"
            | "a"
            | "an"
            | "on"
            | "at"
            | "by"
            | "with"
            | "from"
            | "about"
            | "into"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "do"
            | "does"
            | "did"
            | "can"
            | "could"
            | "should"
            | "would"
            | "will"
            | "what"
            | "which"
            | "who"
            | "whom"
            | "where"
            | "when"
            | "why"
            | "me"
            | "my"
            | "your"
            | "our"
            | "their"
            | "this"
            | "that"
            | "these"
            | "those"
            | "tell"
            | "explain"
            | "show"
            | "list"
            | "give"
            | "need"
            | "want"
            | "all"
            | "some"
            | "any"
            | "more"
            | "most"
            | "best"
            | "good"
            | "app"
            | "apps"
            | "software"
            | "program"
            | "tool"
            | "tools"
            | "system"
            | "application"
            | "applications"
            | "feature"
            | "features"
            | "guide"
            | "overview"
            | "difference"
            | "differences"
            | "compare"
            | "comparison"
            | "vs"
            | "versus"
            | "tutorial"
            | "learn"
            | "basics"
            | "basic"
            | "intro"
            | "introduction"
            | "type"
            | "types"
            | "kind"
            | "kinds"
            | "way"
            | "ways"
            | "use"
            | "using"
            | "used"
            | "work"
            | "works"
            | "working"
            | "make"
            | "makes"
            | "kya"
            | "h"
            | "ha"
            | "hai"
            | "hain"
            | "kaise"
            | "kaun"
            | "kitne"
            | "kitna"
            | "kitni"
            | "kuch"
            | "batao"
            | "bataiye"
            | "bare"
            | "mein"
            | "par"
            | "pe"
            | "se"
            | "ke"
            | "ki"
            | "ka"
            | "ko"
            | "ya"
            | "aur"
            | "kyaa"
            | "repo"
            | "repository"
            | "github"
            | "code"
            | "library"
            | "sdk"
            | "crate"
            | "package"
            | "source"
            | "implementation"
            | "example"
            | "examples"
            | "sample"
            | "samples"
            | "opensource"
            | "open"
            | "project"
    )
}

fn contains_word(haystack_lower: &str, needle: &str) -> bool {
    haystack_lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == needle)
}

/// Strips command prefixes/suffixes like `"go to github and research about"`,
/// `"search github for"`, `"research about"`, and `"on github"` before running
/// outbound search queries. Evaluate `is_explicit_repo_code_query` /
/// `is_explicit_github_query` on the raw query first.
pub fn strip_topic_command_prefixes(query: &str) -> String {
    let mut clean = query.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return clean;
    }

    const LEADING_PREFIXES: &[&str] = &[
        "please ",
        "pls ",
        "kindly ",
        "go to github.com and research about ",
        "go to github.com and research on ",
        "go to github.com and research ",
        "go to github.com and search for ",
        "go to github.com and search about ",
        "go to github.com and search ",
        "go to github.com to research ",
        "go to github.com for ",
        "go to github and research about ",
        "go to github and research on ",
        "go to github and research ",
        "go to github and search for ",
        "go to github and search about ",
        "go to github and search ",
        "go to github and find ",
        "go to github to research ",
        "go to github for ",
        "go to github about ",
        "search on github for ",
        "search on github about ",
        "search on github ",
        "search github for ",
        "search github about ",
        "search github ",
        "research on github for ",
        "research on github about ",
        "research on github ",
        "research github for ",
        "research github about ",
        "research github ",
        "find on github for ",
        "find on github ",
        "find github repos for ",
        "find github repo for ",
        "look up on github ",
        "on github, research about ",
        "on github research about ",
        "on github, search for ",
        "on github search for ",
        "on github ",
        "research about ",
        "research on ",
        "research for ",
        "research ",
        "search about ",
        "search for ",
        "search ",
        "look up ",
    ];

    const TRAILING_SUFFIXES: &[&str] = &[
        " on github.com",
        " from github.com",
        " in github.com",
        " via github.com",
        " on github",
        " from github",
        " in github",
        " via github",
        " at github",
    ];

    for _ in 0..4 {
        let before = clean.clone();
        let lower = clean.to_ascii_lowercase();
        for prefix in LEADING_PREFIXES {
            if lower.starts_with(prefix) {
                clean = clean[prefix.len()..].trim().to_owned();
                break;
            }
        }
        let lower_after = clean.to_ascii_lowercase();
        for suffix in TRAILING_SUFFIXES {
            if lower_after.ends_with(suffix) {
                let end = clean.len().saturating_sub(suffix.len());
                clean = clean[..end].trim().to_owned();
                break;
            }
        }
        clean = clean
            .trim_matches(|c: char| matches!(c, ',' | ':' | ';' | '-' | ' '))
            .to_owned();
        if clean == before {
            break;
        }
    }

    let lower_final = clean.to_ascii_lowercase();
    for lead in ["about ", "for ", "on "] {
        if lower_final.starts_with(lead) {
            clean = clean[lead.len()..].trim().to_owned();
            break;
        }
    }

    if clean.len() >= 2 {
        clean
    } else {
        query.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// Returns `true` when the raw query explicitly mentions GitHub.
pub fn is_explicit_github_query(query: &str) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    !lower.is_empty() && (lower.contains("github.com") || contains_word(&lower, "github"))
}

/// Returns `true` only when the query explicitly requests a repo, code, library,
/// SDK, package, implementation, example, or contains a GitHub URL.
pub fn is_explicit_repo_code_query(query: &str) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.contains("github.com")
        || lower.contains("source code")
        || lower.contains("open source")
        || lower.contains("open-source")
        || lower.contains("code example")
        || lower.contains("code sample")
        || lower.contains("api client")
    {
        return true;
    }
    const EXPLICIT_TERMS: &[&str] = &[
        "github",
        "repo",
        "repos",
        "repository",
        "repositories",
        "code",
        "codebase",
        "library",
        "libraries",
        "sdk",
        "crate",
        "crates",
        "package",
        "packages",
        "implementation",
        "binding",
        "bindings",
        "wrapper",
        "module",
        "plugin",
    ];
    EXPLICIT_TERMS.iter().any(|term| contains_word(&lower, term))
}

/// Returns `true` for conceptual or feature-list questions unless the user
/// explicitly requested a repository, code, library, or GitHub source.
pub fn is_conceptual_or_feature_query(query: &str) -> bool {
    let lower = query.trim().to_ascii_lowercase();
    if lower.is_empty() || is_explicit_repo_code_query(&lower) {
        return false;
    }
    const CONCEPTUAL_PHRASES: &[&str] = &[
        "kya h",
        "kya hai",
        "kya ha",
        "kya hota",
        "what is",
        "what are",
        "who is",
        "how many",
        "meaning of",
        "definition of",
    ];
    if CONCEPTUAL_PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    const CONCEPTUAL_WORDS: &[&str] = &[
        "feature",
        "features",
        "guide",
        "overview",
        "difference",
        "differences",
        "compare",
        "comparison",
        "vs",
        "versus",
        "explain",
    ];
    CONCEPTUAL_WORDS.iter().any(|w| contains_word(&lower, w))
}

/// Extracts unique lowercased meaningful query tokens after removing stopwords.
pub fn extract_meaningful_topic_tokens(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in query.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric()) {
        if raw.len() < 2 || is_topic_stopword(raw) {
            continue;
        }
        if !out.iter().any(|t: &String| t == raw) {
            out.push(raw.to_owned());
        }
    }
    out
}

/// Checks whether candidate text has sufficient overlap with meaningful query tokens.
pub fn score_topic_relevance(query: &str, candidate_text: &str) -> (usize, usize, bool) {
    let tokens = extract_meaningful_topic_tokens(query);
    if tokens.is_empty() {
        return (0, 0, false);
    }
    let hay = candidate_text.to_ascii_lowercase();
    let mut matched = 0usize;
    for tok in &tokens {
        if contains_word(&hay, tok) || (tok.len() >= 4 && hay.contains(tok.as_str())) {
            matched += 1;
        }
    }
    let total = tokens.len();
    let required = if total == 1 {
        1
    } else {
        ((total + 1) / 2).max(2)
    };
    let is_relevant = matched >= required && matched * 2 >= total;
    (matched, total, is_relevant)
}

/// Returns a structured local feature breakdown for common conceptual/feature questions
/// (e.g. video editing software/app features) instead of searching GitHub for unrelated repos.
pub fn build_local_topic_feature_breakdown(query: &str) -> Option<String> {
    let lower = query.trim().to_ascii_lowercase();
    if lower.is_empty() || is_explicit_repo_code_query(&lower) {
        return None;
    }
    let is_video_editing = contains_word(&lower, "video")
        && (contains_word(&lower, "edit")
            || contains_word(&lower, "editing")
            || contains_word(&lower, "editor"));
    let asks_features = lower.contains("how many")
        || lower.contains("what are")
        || contains_word(&lower, "feature")
        || contains_word(&lower, "features")
        || contains_word(&lower, "guide")
        || contains_word(&lower, "overview")
        || contains_word(&lower, "list")
        || contains_word(&lower, "capabilities");
    if is_video_editing && asks_features {
        return Some(
            [
                "Typical video editing software/app includes ~10 core feature groups (not saved as a repo):",
                "• Timeline & trimming: multi-track timeline, split, ripple delete, snapping, and slip/slide edits",
                "• Codecs & containers: decoding/encoding MP4, MOV, MKV, H.264, H.265/HEVC, AV1, and ProRes",
                "• Audio & waveform: waveform display, volume envelopes, fades, noise reduction, sync, and ducking",
                "• Transitions & effects: crossfades, wipes, blurs, stabilization, speed ramps, and masking/chroma key",
                "• Keyframes: time-based interpolation for position, scale, rotation, opacity, and effect parameters",
                "• Color & LUTs: exposure, contrast, white balance, color wheels/curves, scopes, and 3D LUT support",
                "• Titles, captions & graphics: animated text, lower thirds, subtitles/SRT import, and auto-captions",
                "• Export & proxy rendering: low-res proxy workflows, hardware acceleration, presets, and batch queue",
                "• Undo/redo & project safety: non-destructive edit history, autosave, and crash recovery",
                "• Media management: bins/folders, metadata tags, favorites, and search/filtering",
                "To index specific specs or architecture notes locally, paste them below.",
            ]
            .join("\n"),
        );
    }
    None
}

/// Hard-gated explicit topic research command.
/// Never runs when `training_internet_enabled` is `false` (returns `Err("Internet for training is OFF")`).
/// Separates conceptual/feature queries from explicit GitHub repo/code searches and enforces
/// relevance + quality gates before saving to Learned Workflows & Research.
pub fn research_topic_online(
    guard: &PathGuard,
    root: &Path,
    query: &str,
    fetcher: &dyn WebFetcher,
) -> Result<WebWorkflowActionReply, String> {
    if !load_training_internet_enabled(guard, root) {
        return Err("Internet for training is OFF".to_owned());
    }
    let raw_query = truncate_chars(query.trim(), MAX_TOPIC_QUERY_CHARS);
    let allow_github_search =
        is_explicit_github_query(&raw_query) || is_explicit_repo_code_query(&raw_query);
    let search_query = truncate_chars(&strip_topic_command_prefixes(&raw_query), MAX_TOPIC_QUERY_CHARS);
    let mut store = WebWorkflowStore::load_or_default(guard, root);

    if is_conceptual_or_feature_query(&raw_query) {
        if let Some(breakdown) = build_local_topic_feature_breakdown(&raw_query) {
            return Ok(WebWorkflowActionReply {
                status: WebWorkflowStatus::Idle,
                message: breakdown,
                entry: None,
                entries: store.entries,
                training_internet_enabled: true,
            });
        }
    }

    let search_url = match build_topic_research_url(&search_query) {
        Ok(v) => v,
        Err(msg) => {
            return Ok(WebWorkflowActionReply {
                status: WebWorkflowStatus::Blocked,
                message: msg,
                entry: None,
                entries: store.entries,
                training_internet_enabled: true,
            });
        }
    };

    let mut last_status = WebWorkflowStatus::CorsBlocked;
    let mut last_msg =
        "CORS / preview network blocked. Paste notes below and click Index Research Notes Locally."
            .to_owned();

    // Primary (FIRST when user mentions `github` or explicitly requests a repo/code/library/implementation):
    if allow_github_search {
        let gh_search_url = format!(
            "https://api.github.com/search/repositories?q={}&per_page=5&sort=stars&order=desc",
            percent_encode_query(&search_query)
        );
        if validate_https_public_url(&gh_search_url).is_ok() {
            if !load_training_internet_enabled(guard, root) {
                return Err("Internet for training is OFF".to_owned());
            }
            match fetcher.fetch(&gh_search_url, MAX_FETCH_BYTES, FETCH_TIMEOUT_SECS) {
                FetchOutcome::Text(body) | FetchOutcome::Html(body) => {
                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                        if let Some(items) = json.get("items").and_then(|v| v.as_array()) {
                            for item in items.iter().take(5) {
                                if item.get("archived").and_then(|v| v.as_bool()).unwrap_or(false) {
                                    continue;
                                }
                                let Some(html_url) = item.get("html_url").and_then(|v| v.as_str()) else {
                                    continue;
                                };
                                if !html_url.starts_with("https://github.com/") {
                                    continue;
                                }
                                let full_name = item
                                    .get("full_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let desc = item
                                    .get("description")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let topics = item
                                    .get("topics")
                                    .and_then(|v| v.as_array())
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|t| t.as_str())
                                            .collect::<Vec<_>>()
                                            .join(" ")
                                    })
                                    .unwrap_or_default();
                                let lang = item
                                    .get("language")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("");
                                let candidate_text = format!(
                                    "{} {desc} {topics} {lang}",
                                    full_name.replace(['/', '_', '-'], " ")
                                );
                                let (_, _, is_relevant) =
                                    score_topic_relevance(&search_query, &candidate_text);
                                if !is_relevant {
                                    continue;
                                }
                                let Ok(validated_repo) = validate_https_public_url(html_url) else {
                                    continue;
                                };
                                let Some(target) = parse_github_repo_target(&validated_repo) else {
                                    continue;
                                };
                                if let Ok(mut entry) = fetch_github_repo_workflow(
                                    guard,
                                    root,
                                    &validated_repo,
                                    &target,
                                    fetcher,
                                )? {
                                    let files_count = entry
                                        .repo_workflow
                                        .as_ref()
                                        .map(|rw| rw.files_analyzed)
                                        .unwrap_or(0);
                                    // Reject single-file noise entries.
                                    if files_count >= 2 {
                                        entry.topic_query = Some(search_query.clone());
                                        entry.source_mode = "topic_research".to_owned();
                                        store.upsert(entry.clone());
                                        if let Err(err) = store.save(guard, root) {
                                            return Ok(WebWorkflowActionReply {
                                                status: WebWorkflowStatus::Blocked,
                                                message: err,
                                                entry: None,
                                                entries: store.entries,
                                                training_internet_enabled: true,
                                            });
                                        }
                                        return Ok(WebWorkflowActionReply {
                                            status: WebWorkflowStatus::Indexed,
                                            message: format!(
                                                "Indexed {files_count} source file(s) from {} for \"{search_query}\".",
                                                entry.title
                                            ),
                                            entry: Some(entry),
                                            entries: store.entries,
                                            training_internet_enabled: true,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                FetchOutcome::RateLimited(m) => {
                    last_status = WebWorkflowStatus::RateLimited;
                    last_msg = m;
                }
                FetchOutcome::CorsBlocked(m) => {
                    last_status = WebWorkflowStatus::CorsBlocked;
                    last_msg = format!("CORS blocked (use paste box). {m}");
                }
                FetchOutcome::Offline(m) => {
                    last_status = WebWorkflowStatus::Offline;
                    last_msg = m;
                }
                FetchOutcome::Blocked(m) => {
                    last_status = WebWorkflowStatus::Blocked;
                    last_msg = m;
                }
            }
        }
    }

    // Fallback 1: bounded HTTPS Wikipedia REST summary (no browser CORS in desktop Rust)
    if last_status != WebWorkflowStatus::RateLimited && last_status != WebWorkflowStatus::Blocked {
        if let Ok(wiki_url) = build_wikipedia_summary_url(&search_query) {
            if !load_training_internet_enabled(guard, root) {
                return Err("Internet for training is OFF".to_owned());
            }
            if let FetchOutcome::Text(body) =
                fetcher.fetch(&wiki_url.normalized, MAX_FETCH_BYTES, FETCH_TIMEOUT_SECS)
            {
                if let Some(entry) =
                    distill_wikipedia_summary_to_entry(&search_query, &wiki_url, &body)
                {
                    let has_signal =
                        entry.summary.trim().len() >= 40 || entry.workflow_steps.len() >= 2;
                    let candidate_text = format!("{} {}", entry.title, entry.summary);
                    let (_, _, is_relevant) =
                        score_topic_relevance(&search_query, &candidate_text);
                    if has_signal && is_relevant {
                        store.upsert(entry.clone());
                        if let Err(err) = store.save(guard, root) {
                            return Ok(WebWorkflowActionReply {
                                status: WebWorkflowStatus::Blocked,
                                message: err,
                                entry: None,
                                entries: store.entries,
                                training_internet_enabled: true,
                            });
                        }
                        return Ok(WebWorkflowActionReply {
                            status: WebWorkflowStatus::Indexed,
                            message: format!(
                                "Indexed Wikipedia summary workflow for \"{search_query}\"."
                            ),
                            entry: Some(entry),
                            entries: store.entries,
                            training_internet_enabled: true,
                        });
                    }
                }
            }
        }
    }

    // Fallback 2: structured JSON instant search with strict relevance & quality gate
    if last_status != WebWorkflowStatus::RateLimited
        && last_status != WebWorkflowStatus::Blocked
        && validate_https_public_url(&search_url.normalized).is_ok()
    {
        if !load_training_internet_enabled(guard, root) {
            return Err("Internet for training is OFF".to_owned());
        }
        match fetcher.fetch(&search_url.normalized, MAX_FETCH_BYTES, FETCH_TIMEOUT_SECS) {
            FetchOutcome::Text(body) => {
                if let Some(entry) = distill_search_json_to_entry(&search_query, &search_url, &body)
                {
                    let has_signal =
                        entry.summary.trim().len() >= 40 || entry.workflow_steps.len() >= 2;
                    let candidate_text = format!("{} {}", entry.title, entry.summary);
                    let (_, _, is_relevant) = score_topic_relevance(&search_query, &candidate_text);
                    if has_signal && is_relevant {
                        store.upsert(entry.clone());
                        if let Err(err) = store.save(guard, root) {
                            return Ok(WebWorkflowActionReply {
                                status: WebWorkflowStatus::Blocked,
                                message: err,
                                entry: None,
                                entries: store.entries,
                                training_internet_enabled: true,
                            });
                        }
                        return Ok(WebWorkflowActionReply {
                            status: WebWorkflowStatus::Indexed,
                            message: format!("Indexed research workflow for \"{search_query}\"."),
                            entry: Some(entry),
                            entries: store.entries,
                            training_internet_enabled: true,
                        });
                    }
                }
            }
            FetchOutcome::RateLimited(m) => {
                last_status = WebWorkflowStatus::RateLimited;
                last_msg = m;
            }
            FetchOutcome::CorsBlocked(m) => {
                last_status = WebWorkflowStatus::CorsBlocked;
                last_msg = format!("CORS blocked (use paste box). {m}");
            }
            FetchOutcome::Offline(m) => {
                last_status = WebWorkflowStatus::Offline;
                last_msg = m;
            }
            FetchOutcome::Blocked(m) => {
                last_status = WebWorkflowStatus::Blocked;
                last_msg = m;
            }
            FetchOutcome::Html(_) => {}
        }
    }

    // Fallback 3: native desktop HTTPS Bing search (no browser CORS; blocks localhost/private IPs & ads)
    if last_status != WebWorkflowStatus::RateLimited && last_status != WebWorkflowStatus::Blocked {
        if let Ok(bing_url) = build_bing_search_url(&search_query) {
            if !load_training_internet_enabled(guard, root) {
                return Err("Internet for training is OFF".to_owned());
            }
            match fetcher.fetch(&bing_url.normalized, MAX_FETCH_BYTES, FETCH_TIMEOUT_SECS) {
                FetchOutcome::Html(html) | FetchOutcome::Text(html) => {
                    if let Some(entry) =
                        distill_bing_search_to_entry(&search_query, &bing_url, &html)
                    {
                        let has_signal =
                            entry.summary.trim().len() >= 40 || entry.workflow_steps.len() >= 2;
                        let candidate_text = format!("{} {}", entry.title, entry.summary);
                        let (_, _, is_relevant) =
                            score_topic_relevance(&search_query, &candidate_text);
                        if has_signal && is_relevant {
                            store.upsert(entry.clone());
                            if let Err(err) = store.save(guard, root) {
                                return Ok(WebWorkflowActionReply {
                                    status: WebWorkflowStatus::Blocked,
                                    message: err,
                                    entry: None,
                                    entries: store.entries,
                                    training_internet_enabled: true,
                                });
                            }
                            return Ok(WebWorkflowActionReply {
                                status: WebWorkflowStatus::Indexed,
                                message: format!(
                                    "Indexed Bing search workflow for \"{search_query}\"."
                                ),
                                entry: Some(entry),
                                entries: store.entries,
                                training_internet_enabled: true,
                            });
                        }
                    }
                }
                FetchOutcome::RateLimited(m) => {
                    last_status = WebWorkflowStatus::RateLimited;
                    last_msg = m;
                }
                FetchOutcome::Offline(m) => {
                    last_status = WebWorkflowStatus::Offline;
                    last_msg = m;
                }
                FetchOutcome::CorsBlocked(m) => {
                    last_status = WebWorkflowStatus::CorsBlocked;
                    last_msg = m;
                }
                FetchOutcome::Blocked(m) => {
                    last_status = WebWorkflowStatus::Blocked;
                    last_msg = m;
                }
            }
        }
    }

    Ok(WebWorkflowActionReply {
        status: last_status,
        message: last_msg,
        entry: None,
        entries: store.entries,
        training_internet_enabled: true,
    })
}

/// Returns `true` when `raw` is a web domain/URL such as `bing.com`, `bigo.com`,
/// `github.com`, or `https://www.bing.com/...` so domain extensions are never
/// misidentified as source-code file extensions.
pub fn is_search_or_doc_domain_token(raw: &str) -> bool {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | ';' | ':'))
        .to_ascii_lowercase();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") || trimmed.starts_with("www.") {
        return true;
    }
    let host = trimmed.split(['/', '?', '#']).next().unwrap_or(&trimmed);
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let tld = labels[labels.len() - 1];
    matches!(
        tld,
        "com" | "org" | "net" | "io" | "dev" | "ai" | "app" | "co" | "edu" | "gov" | "info" | "me"
    )
}

pub fn build_bing_search_url(query: &str) -> Result<ValidatedUrl, String> {
    let clean = strip_topic_command_prefixes(query);
    let bounded = truncate_chars(clean.trim(), MAX_TOPIC_QUERY_CHARS);
    if bounded.len() < 2 {
        return Err("Enter a research topic (at least 2 characters).".to_owned());
    }
    let encoded = percent_encode_query(&bounded);
    let url = format!("https://www.bing.com/search?q={encoded}");
    validate_https_public_url(&url)
}

/// Extracts clean organic Bing search results `(title, url, snippet)`, ignoring ads
/// and navigation noise.
pub fn extract_bing_search_results(html: &str) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = html[cursor..].find("<li class=\"b_algo\"") {
        let start = cursor + rel_start;
        let Some(rel_end) = html[start..].find("</li>") else {
            break;
        };
        let block = &html[start..start + rel_end + 5];
        cursor = start + rel_end + 5;

        let block_lower = block.to_ascii_lowercase();
        if block_lower.contains("b_ad") || block_lower.contains("bing.com/aclick") {
            continue;
        }

        // Extract href + title inside <h2><a href="...">...</a></h2>
        let Some(h2_pos) = block_lower.find("<h2") else {
            continue;
        };
        let after_h2 = &block[h2_pos..];
        let Some(a_pos) = after_h2.to_ascii_lowercase().find("<a ") else {
            continue;
        };
        let a_slice = &after_h2[a_pos..];
        let Some(href_pos) = a_slice.to_ascii_lowercase().find("href=\"") else {
            continue;
        };
        let href_start = href_pos + 6;
        let Some(href_end_rel) = a_slice[href_start..].find('"') else {
            continue;
        };
        let url = a_slice[href_start..href_start + href_end_rel]
            .replace("&amp;", "&")
            .trim()
            .to_owned();
        if !url.starts_with("https://") || url.contains("bing.com/ck/") || url.contains("localhost") {
            continue;
        }

        let Some(tag_close) = a_slice.find('>') else {
            continue;
        };
        let Some(a_end) = a_slice[tag_close + 1..].to_ascii_lowercase().find("</a>") else {
            continue;
        };
        let title = strip_html_to_text(&a_slice[tag_close + 1..tag_close + 1 + a_end])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if title.len() < 4 {
            continue;
        }

        let snippet = if let Some(p_pos) = block_lower.find("<p") {
            let p_slice = &block[p_pos..];
            if let Some(p_open_end) = p_slice.find('>') {
                let p_body = &p_slice[p_open_end + 1..];
                let p_close = p_body.to_ascii_lowercase().find("</p>").unwrap_or(p_body.len());
                strip_html_to_text(&p_body[..p_close])
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        results.push((
            truncate_chars(&title, 120),
            url,
            truncate_chars(&snippet, 220),
        ));
        if results.len() >= MAX_SEARCH_RESULTS {
            break;
        }
    }
    results
}

fn distill_bing_search_to_entry(
    query: &str,
    bing_url: &ValidatedUrl,
    html: &str,
) -> Option<WebWorkflowEntry> {
    let items = extract_bing_search_results(html);
    if items.is_empty() {
        return None;
    }
    let mut headings = Vec::new();
    let mut steps = Vec::new();
    let mut lines = Vec::new();
    for (title, url, snippet) in items {
        push_unique_capped(&mut headings, title.clone(), MAX_HEADINGS);
        let line = if snippet.is_empty() {
            format!("{title} ({url})")
        } else {
            format!("{title}: {snippet}")
        };
        push_unique_capped(&mut steps, truncate_chars(&line, 140), MAX_WORKFLOW_STEPS);
        lines.push(line);
    }
    let joined = format!("{}\n{}", headings.join("\n"), lines.join("\n"));
    let api_terms = extract_api_terms(&joined);
    Some(WebWorkflowEntry {
        id: stable_entry_id(&format!("topic:{}", query.trim().to_ascii_lowercase())),
        url: bing_url.normalized.clone(),
        host: "www.bing.com".to_owned(),
        title: truncate_chars(query.trim(), MAX_TITLE_CHARS),
        summary: truncate_chars(&lines.join(" · "), MAX_SUMMARY_CHARS),
        headings,
        workflow_steps: steps,
        api_terms,
        source_mode: "topic_research".to_owned(),
        repo_workflow: None,
        topic_query: Some(truncate_chars(query.trim(), MAX_TOPIC_QUERY_CHARS)),
        updated_at_epoch_ms: now_epoch_ms(),
    })
}

/// Indexes user-pasted research notes/search results locally for a topic (works offline).
pub fn learn_topic_from_notes(
    guard: &PathGuard,
    root: &Path,
    query: &str,
    notes: &str,
) -> WebWorkflowActionReply {
    let internet_on = load_training_internet_enabled(guard, root);
    let mut store = WebWorkflowStore::load_or_default(guard, root);
    let clean_query = truncate_chars(query.trim(), MAX_TOPIC_QUERY_CHARS);
    let clean_notes = notes.trim();
    if clean_query.len() < 3 {
        return WebWorkflowActionReply {
            status: WebWorkflowStatus::Idle,
            message: "Enter a topic name (at least 3 characters) first.".to_owned(),
            entry: None,
            entries: store.entries,
            training_internet_enabled: internet_on,
        };
    }
    if clean_notes.len() < 12 {
        return WebWorkflowActionReply {
            status: WebWorkflowStatus::Idle,
            message: "Paste at least 12 characters of research notes to index locally.".to_owned(),
            entry: None,
            entries: store.entries,
            training_internet_enabled: internet_on,
        };
    }
    let pseudo_url = build_topic_research_url(&clean_query).unwrap_or_else(|_| ValidatedUrl {
        normalized: format!(
            "https://api.duckduckgo.com/?q={}&format=json",
            percent_encode_query(&clean_query)
        ),
        host: "web-research".to_owned(),
        port: 443,
    });
    let mut entry = extract_workflow_entry(&pseudo_url, clean_notes, false, "topic_research");
    entry.id = stable_entry_id(&format!("topic:{}", clean_query.to_ascii_lowercase()));
    entry.host = "web-research".to_owned();
    entry.title = truncate_chars(&clean_query, MAX_TITLE_CHARS);
    entry.topic_query = Some(clean_query.clone());
    store.upsert(entry.clone());
    if let Err(err) = store.save(guard, root) {
        return WebWorkflowActionReply {
            status: WebWorkflowStatus::Blocked,
            message: err,
            entry: None,
            entries: store.entries,
            training_internet_enabled: internet_on,
        };
    }
    WebWorkflowActionReply {
        status: WebWorkflowStatus::Indexed,
        message: format!("Indexed local research notes for \"{clean_query}\"."),
        entry: Some(entry),
        entries: store.entries,
        training_internet_enabled: internet_on,
    }
}

impl WebWorkflowStore {
    pub fn load_or_default(guard: &PathGuard, root: &Path) -> Self {
        let _lock = WORKFLOW_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(path) = guard.validate(&root.join(WEB_WORKFLOWS_PATH)) else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        if raw.len() > MAX_STORE_BYTES {
            return Self::default();
        }
        let mut parsed: Self = serde_json::from_str(&raw).unwrap_or_default();
        parsed.weights_frozen = true;
        parsed.entries.truncate(MAX_WEB_WORKFLOWS);
        parsed
    }

    pub fn save(&mut self, guard: &PathGuard, root: &Path) -> Result<(), String> {
        let _lock = WORKFLOW_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        self.weights_frozen = true;
        while self.entries.len() > MAX_WEB_WORKFLOWS {
            self.entries.pop();
        }
        let mut encoded = serde_json::to_string_pretty(self)
            .map_err(|_| "Could not serialize learned web workflows.".to_owned())?;
        while encoded.len() > MAX_STORE_BYTES && !self.entries.is_empty() {
            self.entries.pop();
            encoded = serde_json::to_string_pretty(self)
                .map_err(|_| "Could not serialize learned web workflows.".to_owned())?;
        }

        let target = guard
            .validate(&root.join(WEB_WORKFLOWS_PATH))
            .map_err(|_| "Web workflow storage path is restricted.".to_owned())?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|_| "Could not prepare workflow cache folder.".to_owned())?;
        }
        fs::write(&target, encoded)
            .map_err(|_| "Could not save learned web workflows.".to_owned())?;
        Ok(())
    }

    pub fn upsert(&mut self, entry: WebWorkflowEntry) {
        self.entries
            .retain(|existing| !existing.url.eq_ignore_ascii_case(&entry.url));
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_WEB_WORKFLOWS);
    }

    pub fn remove_by_url(&mut self, url: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|existing| !existing.url.eq_ignore_ascii_case(url.trim()));
        self.entries.len() != before
    }

    /// Scores stored workflows against a prompt with case-insensitive + typo-tolerant matching
    /// across repo owner/name, title, stack/languages, modules, entrypoints, symbols, and workflow text.
    pub fn match_for_prompt(&self, prompt: &str, max_results: usize) -> Vec<&WebWorkflowEntry> {
        if self.entries.is_empty() || max_results == 0 {
            return Vec::new();
        }
        let query_tokens: Vec<String> = tokenize_alnum(prompt)
            .into_iter()
            .filter(|t| !is_workflow_stopword(t))
            .collect();
        if query_tokens.is_empty() {
            return Vec::new();
        }

        let mut scored: Vec<(usize, &WebWorkflowEntry)> = Vec::new();
        for entry in &self.entries {
            let owner_repo = extract_owner_repo_from_url(&entry.url);
            let identity_text = format!(
                "{} {} {}",
                entry.title,
                owner_repo,
                entry.topic_query.as_deref().unwrap_or("")
            )
            .to_ascii_lowercase();
            let identity_tokens = tokenize_alnum(&identity_text);

            let headings_text = entry.headings.join(" ");
            let api_text = entry.api_terms.join(" ");
            let mut tech_parts = vec![entry.host.as_str(), &headings_text, &api_text];
            let rw_tech;
            let rw_body;
            if let Some(ref rw) = entry.repo_workflow {
                let snap_text = rw
                    .file_snapshots
                    .iter()
                    .map(|s| {
                        format!(
                            "{} {} {} {} {}",
                            s.path,
                            s.language,
                            s.imports.join(" "),
                            s.key_symbols.join(" "),
                            s.xml_ids.join(" ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                rw_tech = format!(
                    "{} {} {} {} {} {}",
                    rw.stack_languages.join(" "),
                    rw.workspace_modules.join(" "),
                    rw.entrypoints.join(" "),
                    rw.pipeline_stages.join(" "),
                    rw.public_symbols.join(" "),
                    snap_text
                );
                rw_body = format!(
                    "{} {}",
                    rw.dependency_edges.join(" "),
                    rw.markers.join(" ")
                );
                tech_parts.push(&rw_tech);
            } else {
                rw_body = String::new();
            }
            let tech_text = tech_parts.join(" ").to_ascii_lowercase();
            let tech_tokens = tokenize_alnum(&tech_text);
            let body_text = format!(
                "{} {} {}",
                entry.summary,
                entry.workflow_steps.join(" "),
                rw_body
            )
            .to_ascii_lowercase();

            let mut score = 0usize;
            for tok in &query_tokens {
                if identity_text.contains(tok.as_str()) {
                    score += 6;
                } else if has_fuzzy_match(tok, &identity_tokens) {
                    score += 4;
                } else if tech_text.contains(tok.as_str()) {
                    score += 3;
                } else if has_fuzzy_match(tok, &tech_tokens) {
                    score += 2;
                } else if body_text.contains(tok.as_str()) {
                    score += 1;
                }
            }
            if score > 0 {
                scored.push((score, entry));
            }
        }
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.updated_at_epoch_ms.cmp(&a.1.updated_at_epoch_ms))
        });
        scored.into_iter().take(max_results).map(|(_, e)| e).collect()
    }
}

fn tokenize_alnum(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3)
        .map(str::to_owned)
        .collect()
}

fn is_workflow_stopword(tok: &str) -> bool {
    matches!(
        tok,
        "the"
            | "and"
            | "for"
            | "with"
            | "how"
            | "can"
            | "what"
            | "which"
            | "best"
            | "this"
            | "that"
            | "from"
            | "into"
            | "does"
            | "tell"
            | "about"
            | "explain"
            | "describe"
            | "show"
            | "give"
            | "more"
            | "info"
            | "detail"
            | "details"
            | "please"
            | "project"
            | "repo"
            | "repository"
            | "code"
            | "codes"
            | "workflow"
            | "summary"
            | "overview"
            | "copy"
            | "same"
            | "create"
            | "make"
            | "generate"
            | "mirror"
            | "clone"
            | "here"
            | "folder"
            | "folders"
            | "file"
            | "files"
            | "github"
            | "name"
            | "named"
            | "all"
            | "full"
            | "real"
            | "exact"
            | "like"
            | "using"
            | "inside"
            | "workspace"
            | "kya"
            | "kaise"
            | "konsi"
            | "kaunsi"
            | "hai"
            | "hain"
            | "karo"
            | "karna"
            | "karein"
            | "batao"
            | "batayein"
            | "bataiye"
            | "samjhao"
            | "samjho"
            | "mujhe"
            | "baare"
            | "bare"
            | "mein"
            | "aur"
            | "yeh"
            | "iss"
    )
}

fn max_fuzzy_distance(len: usize) -> usize {
    if len <= 3 {
        0
    } else if len <= 6 {
        1
    } else {
        2
    }
}

fn damerau_levenshtein(a: &str, b: &str, max_dist: usize) -> usize {
    if a == b {
        return 0;
    }
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let la = ab.len();
    let lb = bb.len();
    if la.abs_diff(lb) > max_dist {
        return max_dist + 1;
    }
    let mut dp = vec![vec![0usize; lb + 1]; la + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=la {
        let mut row_min = max_dist + 1;
        for j in 1..=lb {
            let cost = usize::from(ab[i - 1] != bb[j - 1]);
            let mut val = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && ab[i - 1] == bb[j - 2] && ab[i - 2] == bb[j - 1] {
                val = val.min(dp[i - 2][j - 2] + 1);
            }
            dp[i][j] = val;
            if val < row_min {
                row_min = val;
            }
        }
        if row_min > max_dist {
            return max_dist + 1;
        }
    }
    dp[la][lb]
}

fn has_fuzzy_match(query_tok: &str, candidates: &[String]) -> bool {
    let max_dist = max_fuzzy_distance(query_tok.len());
    if max_dist == 0 {
        return false;
    }
    candidates.iter().any(|cand| {
        cand.len().abs_diff(query_tok.len()) <= max_dist
            && damerau_levenshtein(query_tok, cand, max_dist) <= max_dist
    })
}

fn extract_owner_repo_from_url(raw_url: &str) -> String {
    let lower = raw_url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://") else {
        return String::new();
    };
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or("");
    if !host.contains("github.com") && !host.contains("gitlab.com") {
        return String::new();
    }
    let owner = parts.next().unwrap_or("");
    let repo = parts.next().unwrap_or("").trim_end_matches(".git");
    if owner.is_empty() || repo.is_empty() {
        String::new()
    } else {
        format!("{owner} {repo}")
    }
}

/// Formats a full, localized summary of an indexed learned workflow / GitHub repo / research note.
pub fn format_learned_workflow_detail(
    entry: &WebWorkflowEntry,
    locale: crate::hindi_locale::ReplyLocale,
) -> String {
    use crate::hindi_locale::ReplyLocale;
    let source_label = match entry.source_mode.as_str() {
        "github_repo" => "GitHub Repo",
        "multi_file" => "Multi-file snippets",
        "topic_research" => "Web Research",
        "excerpt" => "Saved excerpt",
        _ => entry.host.as_str(),
    };
    let mut lines = Vec::new();
    match locale {
        ReplyLocale::HindiDevanagari => {
            lines.push(format!("सीखे गए वर्कफ़्लो का सारांश — {} ({source_label})", entry.title));
        }
        ReplyLocale::Hinglish | ReplyLocale::English => {
            lines.push(format!("Learned workflow summary — {} ({source_label})", entry.title));
        }
    }
    if !entry.url.is_empty() && entry.source_mode != "topic_research" {
        lines.push(match locale {
            ReplyLocale::HindiDevanagari => format!("स्रोत: {}", entry.url),
            _ => format!("Source: {}", entry.url),
        });
    } else if let Some(ref topic) = entry.topic_query {
        lines.push(match locale {
            ReplyLocale::HindiDevanagari => format!("विषय: {topic}"),
            _ => format!("Topic: {topic}"),
        });
    }

    if let Some(ref rw) = entry.repo_workflow {
        if rw.files_analyzed > 0 {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("इंडेक्स की गई सोर्स फ़ाइलें: {}", rw.files_analyzed),
                _ => format!("Indexed source files: {}", rw.files_analyzed),
            });
        }
        if !rw.stack_languages.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("टेक स्टैक: {}", rw.stack_languages.join(", ")),
                _ => format!("Detected stack: {}", rw.stack_languages.join(", ")),
            });
        }
        if !rw.workspace_modules.is_empty() {
            let mods: Vec<&str> = rw.workspace_modules.iter().take(6).map(String::as_str).collect();
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("मुख्य मॉड्यूल: {}", mods.join(", ")),
                _ => format!("Key modules: {}", mods.join(", ")),
            });
        }
        if !rw.entrypoints.is_empty() {
            let eps: Vec<&str> = rw.entrypoints.iter().take(5).map(String::as_str).collect();
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("एंट्रीपॉइंट्स: {}", eps.join(", ")),
                _ => format!("Entrypoints: {}", eps.join(", ")),
            });
        }
        if !rw.pipeline_stages.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("पाइपलाइन फ़्लो: {}", rw.pipeline_stages.join(" -> ")),
                _ => format!("Pipeline flow: {}", rw.pipeline_stages.join(" -> ")),
            });
        }
        if !rw.dependency_edges.is_empty() {
            let edges: Vec<&str> = rw.dependency_edges.iter().take(4).map(String::as_str).collect();
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("डिपेंडेंसी लिंक्स: {}", edges.join("; ")),
                _ => format!("Dependencies: {}", edges.join("; ")),
            });
        }
        let syms = if rw.public_symbols.is_empty() {
            &entry.api_terms
        } else {
            &rw.public_symbols
        };
        if !syms.is_empty() {
            let list: Vec<&str> = syms.iter().take(8).map(String::as_str).collect();
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("मुख्य सिंबल्स / APIs: {}", list.join(", ")),
                _ => format!("Main symbols / APIs: {}", list.join(", ")),
            });
        }
        if !rw.markers.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("नोट्स (TODO/stub): {}", rw.markers.len()),
                _ => format!("Markers (TODO/stub): {}", rw.markers.len()),
            });
        }
        if !rw.file_snapshots.is_empty() {
            lines.push(String::new());
            lines.push(format_code_logic_explanation(entry, locale));
        }
    } else {
        if !entry.summary.is_empty() {
            lines.push(entry.summary.clone());
        }
        if !entry.headings.is_empty() {
            let hs: Vec<&str> = entry.headings.iter().take(5).map(String::as_str).collect();
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("मुख्य शीर्षक: {}", hs.join(" · ")),
                _ => format!("Key sections: {}", hs.join(" · ")),
            });
        }
        if !entry.workflow_steps.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => "मुख्य कदम:".to_owned(),
                _ => "Key steps:".to_owned(),
            });
            for step in entry.workflow_steps.iter().take(4) {
                lines.push(format!("- {step}"));
            }
        }
        if !entry.api_terms.is_empty() {
            let apis: Vec<&str> = entry.api_terms.iter().take(8).map(String::as_str).collect();
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("मुख्य APIs / शब्द: {}", apis.join(", ")),
                _ => format!("Main symbols / APIs: {}", apis.join(", ")),
            });
        }
    }
    lines.join("\n")
}

/// Detects queries asking about the actual code logic / internals of a learned repository.
pub fn is_code_logic_query(trimmed: &str, lower: &str) -> bool {
    if trimmed.is_empty() || lower.starts_with('/') {
        return false;
    }
    [
        "what inside code",
        "what's inside code",
        "whats inside code",
        "what is inside code",
        "what inside ",
        "what's inside ",
        "inside the code",
        "code logic",
        "how does ",
        "kaise kaam karta",
        "kaise kam karta",
        "andar ka code",
        "code samjhao",
        "code explain",
    ]
    .iter()
    .any(|p| lower.contains(p))
        || ["अंदर का कोड", "कोड लॉजिक", "कैसे काम करता"].iter().any(|p| trimmed.contains(p))
}

/// Narrates actual code behavior and call flow from bounded per-file snapshots.
pub fn format_code_logic_explanation(
    entry: &WebWorkflowEntry,
    locale: crate::hindi_locale::ReplyLocale,
) -> String {
    use crate::hindi_locale::ReplyLocale;
    let Some(ref rw) = entry.repo_workflow else {
        return format_learned_workflow_detail(entry, locale);
    };
    if rw.file_snapshots.is_empty() {
        return format_learned_workflow_detail(entry, locale);
    }

    let mut lines: Vec<String> = Vec::new();
    lines.push(match locale {
        ReplyLocale::HindiDevanagari => format!("कोड लॉजिक और फ़्लो ({}):", entry.title),
        ReplyLocale::Hinglish => format!("Code logic & call flow ({}):", entry.title),
        ReplyLocale::English => format!("Code logic & call flow ({}):", entry.title),
    });

    // Summarize high-level call flow from snapshots
    let mut entry_nodes = Vec::new();
    let mut handler_nodes = Vec::new();
    let mut core_nodes = Vec::new();
    let mut output_nodes = Vec::new();

    for snap in &rw.file_snapshots {
        let lp = snap.path.to_ascii_lowercase();
        let le = snap.code_excerpt.to_ascii_lowercase();
        if lp.contains("activity")
            || lp.contains("manifest")
            || lp.contains("res/layout/")
            || lp.ends_with("main.rs")
            || lp.ends_with("main.kt")
            || lp.ends_with("index.ts")
            || lp.ends_with("app.tsx")
        {
            push_unique_capped(&mut entry_nodes, snap.path.clone(), 3);
        }
        if le.contains("onclick")
            || le.contains("oncreate(")
            || le.contains("setcontentview")
            || le.contains("handler")
            || le.contains("invoke(")
            || le.contains("external fun")
        {
            push_unique_capped(&mut handler_nodes, snap.path.clone(), 3);
        }
        if lp.contains("codec")
            || lp.contains("core")
            || lp.contains("engine")
            || lp.contains("timeline")
            || lp.contains("render")
            || lp.contains("lib.rs")
            || le.contains("mediacodec")
            || le.contains("mediaextractor")
        {
            push_unique_capped(&mut core_nodes, snap.path.clone(), 3);
        }
        if lp.contains("export")
            || lp.contains("mux")
            || lp.contains("save")
            || le.contains("mediamuxer")
            || le.contains("write")
        {
            push_unique_capped(&mut output_nodes, snap.path.clone(), 3);
        }
    }

    let mut flow_chain = Vec::new();
    if !entry_nodes.is_empty() {
        flow_chain.push(format!("Entry/UI ({})", entry_nodes.join(", ")));
    }
    if !handler_nodes.is_empty() {
        flow_chain.push(format!("Handlers ({})", handler_nodes.join(", ")));
    }
    if !core_nodes.is_empty() {
        flow_chain.push(format!("Core logic ({})", core_nodes.join(", ")));
    }
    if !output_nodes.is_empty() {
        flow_chain.push(format!("Output ({})", output_nodes.join(", ")));
    }
    if !flow_chain.is_empty() {
        lines.push(match locale {
            ReplyLocale::HindiDevanagari => format!("कॉल फ़्लो: {}", flow_chain.join(" -> ")),
            _ => format!("Call flow: {}", flow_chain.join(" -> ")),
        });
    }

    for snap in rw.file_snapshots.iter().take(6) {
        lines.push(format!("- {} [{}]", snap.path, snap.language));
        if !snap.xml_ids.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => {
                    format!("  लेआउट / IDs: {}", snap.xml_ids.iter().take(8).cloned().collect::<Vec<_>>().join(", "))
                }
                _ => format!(
                    "  Layouts / IDs: {}",
                    snap.xml_ids.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
                ),
            });
        }
        if !snap.imports.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => {
                    format!("  इम्पोर्ट्स / ब्रिज: {}", snap.imports.iter().take(6).cloned().collect::<Vec<_>>().join(", "))
                }
                _ => format!(
                    "  Imports / bridge: {}",
                    snap.imports.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
                ),
            });
        }
        if !snap.key_symbols.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => {
                    format!("  मुख्य सिंबल्स: {}", snap.key_symbols.iter().take(8).cloned().collect::<Vec<_>>().join(", "))
                }
                _ => format!(
                    "  Key symbols: {}",
                    snap.key_symbols.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
                ),
            });
        }
        let behaviors = summarize_excerpt_behaviors(&snap.code_excerpt);
        if !behaviors.is_empty() {
            lines.push(match locale {
                ReplyLocale::HindiDevanagari => format!("  क्या करता है: {}", behaviors.join("; ")),
                _ => format!("  Behavior: {}", behaviors.join("; ")),
            });
        }
    }

    lines.join("\n")
}

fn summarize_excerpt_behaviors(excerpt: &str) -> Vec<String> {
    let mut notes = Vec::new();
    let lower = excerpt.to_ascii_lowercase();
    if lower.contains("setcontentview(") {
        notes.push("binds Activity UI layout".to_owned());
    }
    if lower.contains("findviewbyid") || lower.contains("binding") {
        notes.push("wires layout view references".to_owned());
    }
    if lower.contains("setonclicklistener") || lower.contains("onclick") {
        notes.push("handles button click actions".to_owned());
    }
    if lower.contains("mediaextractor") || lower.contains("mediacodec") {
        notes.push("demuxes/decodes media frames via MediaCodec".to_owned());
    }
    if lower.contains("mediamuxer") || lower.contains("ffmpeg") {
        notes.push("muxes or exports output media".to_owned());
    }
    if lower.contains("external fun") || lower.contains("jni") || lower.contains("system.loadlibrary") {
        notes.push("bridges to native C/C++/Rust layer via JNI".to_owned());
    }
    if lower.contains("coroutine") || lower.contains("suspend fun") || lower.contains("async fn") {
        notes.push("runs asynchronous background work".to_owned());
    }
    if lower.contains("intent(") || lower.contains("startactivity") || lower.contains("activityresult") {
        notes.push("opens picker/secondary Android screens via Intent".to_owned());
    }
    if notes.is_empty() {
        for line in excerpt.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with("//")
                || trimmed.starts_with("/*")
                || trimmed.starts_with('*')
                || trimmed.starts_with("import ")
                || trimmed.starts_with("package ")
                || trimmed.starts_with("use ")
            {
                continue;
            }
            if trimmed.len() >= 12 {
                notes.push(format!("starts with `{}`", truncate_chars(trimmed, 72)));
                break;
            }
        }
    }
    notes.truncate(4);
    notes
}

/// Hard-gated explicit URL workflow fetch with auto-normalization and safe fallbacks.
/// Refuses immediately with `Err("Internet for training is OFF")` before touching any URL or network
/// whenever `training_internet_enabled` is `false`.
pub fn learn_workflow_from_url(
    guard: &PathGuard,
    root: &Path,
    raw_url: &str,
    fetcher: &dyn WebFetcher,
) -> Result<WebWorkflowActionReply, String> {
    if !load_training_internet_enabled(guard, root) {
        return Err("Internet for training is OFF".to_owned());
    }

    let mut store = WebWorkflowStore::load_or_default(guard, root);
    let validated = match validate_https_public_url(raw_url) {
        Ok(v) => v,
        Err(reason) => {
            return Ok(WebWorkflowActionReply {
                status: WebWorkflowStatus::Blocked,
                message: reason,
                entry: None,
                entries: store.entries,
                training_internet_enabled: true,
            });
        }
    };

    // GitHub repo code discovery: inspect git tree & fetch prioritized source files
    if let Some(gh_target) = parse_github_repo_target(&validated) {
        if !gh_target.is_blob || gh_target.subpath.as_deref().is_some_and(|p| repo_file_priority(p).is_some_and(|r| r <= 2) && !p.ends_with(".md")) {
            match fetch_github_repo_workflow(guard, root, &validated, &gh_target, fetcher)? {
                Ok(entry) => {
                    store.upsert(entry.clone());
                    if let Err(err) = store.save(guard, root) {
                        return Ok(WebWorkflowActionReply {
                            status: WebWorkflowStatus::Blocked,
                            message: err,
                            entry: None,
                            entries: store.entries,
                            training_internet_enabled: true,
                        });
                    }
                    return Ok(WebWorkflowActionReply {
                        status: WebWorkflowStatus::Indexed,
                        message: format!("Indexed repository workflow from {}.", entry.title),
                        entry: Some(entry),
                        entries: store.entries,
                        training_internet_enabled: true,
                    });
                }
                Err((status, msg)) => {
                    return Ok(WebWorkflowActionReply {
                        status,
                        message: msg,
                        entry: None,
                        entries: store.entries,
                        training_internet_enabled: true,
                    });
                }
            }
        }
    }

    let candidates = normalize_doc_source_urls(&validated);
    let mut last_status = WebWorkflowStatus::Offline;
    let mut last_offline_msg =
        "Offline / CORS blocked. Paste a documentation excerpt below to index it locally.".to_owned();

    for candidate in candidates {
        // Re-check hard gate and public HTTPS rules before EVERY outbound request.
        if !load_training_internet_enabled(guard, root) {
            return Err("Internet for training is OFF".to_owned());
        }
        if validate_https_public_url(&candidate.url).is_err() {
            continue;
        }

        match fetcher.fetch(&candidate.url, MAX_FETCH_BYTES, FETCH_TIMEOUT_SECS) {
            FetchOutcome::Html(html) => {
                let entry = match candidate.kind {
                    NormalizedFetchKind::MavenXml => extract_maven_xml_summary(&validated, &html, "web"),
                    NormalizedFetchKind::Base64Text => {
                        let decoded = safe_decode_base64_text(&html).unwrap_or(html);
                        extract_workflow_entry(&validated, &decoded, false, "web")
                    }
                    NormalizedFetchKind::Standard => extract_workflow_entry(&validated, &html, true, "web"),
                };
                store.upsert(entry.clone());
                if let Err(err) = store.save(guard, root) {
                    return Ok(WebWorkflowActionReply {
                        status: WebWorkflowStatus::Blocked,
                        message: err,
                        entry: None,
                        entries: store.entries,
                        training_internet_enabled: true,
                    });
                }
                return Ok(WebWorkflowActionReply {
                    status: WebWorkflowStatus::Indexed,
                    message: format!("Indexed workflow from {}.", entry.host),
                    entry: Some(entry),
                    entries: store.entries,
                    training_internet_enabled: true,
                });
            }
            FetchOutcome::Text(text) => {
                let entry = match candidate.kind {
                    NormalizedFetchKind::MavenXml => extract_maven_xml_summary(&validated, &text, "web"),
                    NormalizedFetchKind::Base64Text => {
                        let decoded = safe_decode_base64_text(&text).unwrap_or(text);
                        extract_workflow_entry(&validated, &decoded, false, "web")
                    }
                    NormalizedFetchKind::Standard => extract_workflow_entry(&validated, &text, false, "web"),
                };
                store.upsert(entry.clone());
                if let Err(err) = store.save(guard, root) {
                    return Ok(WebWorkflowActionReply {
                        status: WebWorkflowStatus::Blocked,
                        message: err,
                        entry: None,
                        entries: store.entries,
                        training_internet_enabled: true,
                    });
                }
                return Ok(WebWorkflowActionReply {
                    status: WebWorkflowStatus::Indexed,
                    message: format!("Indexed workflow from {}.", entry.host),
                    entry: Some(entry),
                    entries: store.entries,
                    training_internet_enabled: true,
                });
            }
            FetchOutcome::Blocked(reason) => {
                return Ok(WebWorkflowActionReply {
                    status: WebWorkflowStatus::Blocked,
                    message: reason,
                    entry: None,
                    entries: store.entries,
                    training_internet_enabled: true,
                });
            }
            FetchOutcome::RateLimited(reason) => {
                last_status = WebWorkflowStatus::RateLimited;
                last_offline_msg = reason;
                break;
            }
            FetchOutcome::CorsBlocked(reason) => {
                last_status = WebWorkflowStatus::CorsBlocked;
                last_offline_msg = reason;
            }
            FetchOutcome::Offline(reason) => {
                last_status = WebWorkflowStatus::Offline;
                last_offline_msg = reason;
            }
        }
    }

    Ok(WebWorkflowActionReply {
        status: last_status,
        message: last_offline_msg,
        entry: None,
        entries: store.entries,
        training_internet_enabled: true,
    })
}

/// Explicitly learns a workflow from a URL via the provided fetcher, enforcing the offline-first gate.
pub fn learn_workflow_with_fetcher(
    guard: &PathGuard,
    root: &Path,
    raw_url: &str,
    fetcher: &dyn WebFetcher,
) -> WebWorkflowActionReply {
    match learn_workflow_from_url(guard, root, raw_url, fetcher) {
        Ok(reply) => reply,
        Err(_) => {
            let store = WebWorkflowStore::load_or_default(guard, root);
            WebWorkflowActionReply {
                status: WebWorkflowStatus::Offline,
                message: "Turn on Internet for Training to fetch web links, or paste text below to index locally.".to_owned(),
                entry: None,
                entries: store.entries,
                training_internet_enabled: false,
            }
        }
    }
}

/// Indexes a user-pasted documentation excerpt associated with a validated `https://` URL.
/// Always works offline even when `training_internet_enabled` is `false`.
pub fn learn_workflow_from_excerpt(
    guard: &PathGuard,
    root: &Path,
    raw_url: &str,
    excerpt: &str,
) -> WebWorkflowActionReply {
    let internet_on = load_training_internet_enabled(guard, root);
    let mut store = WebWorkflowStore::load_or_default(guard, root);
    let validated = match validate_https_public_url(raw_url) {
        Ok(v) => v,
        Err(reason) => {
            return WebWorkflowActionReply {
                status: WebWorkflowStatus::Blocked,
                message: reason,
                entry: None,
                entries: store.entries,
                training_internet_enabled: internet_on,
            };
        }
    };
    let clean_excerpt = excerpt.trim();
    if clean_excerpt.len() < 12 {
        return WebWorkflowActionReply {
            status: WebWorkflowStatus::Idle,
            message: "Paste a short documentation excerpt (at least 12 characters) to index it locally.".to_owned(),
            entry: None,
            entries: store.entries,
            training_internet_enabled: internet_on,
        };
    }

    let is_html = clean_excerpt.contains("<html")
        || clean_excerpt.contains("<h1")
        || clean_excerpt.contains("<h2")
        || clean_excerpt.contains("<p>");
    let entry = extract_workflow_entry(&validated, clean_excerpt, is_html, "excerpt");
    store.upsert(entry.clone());
    if let Err(err) = store.save(guard, root) {
        return WebWorkflowActionReply {
            status: WebWorkflowStatus::Blocked,
            message: err,
            entry: None,
            entries: store.entries,
            training_internet_enabled: internet_on,
        };
    }
    WebWorkflowActionReply {
        status: WebWorkflowStatus::Indexed,
        message: format!("Indexed pasted documentation excerpt for {}.", entry.host),
        entry: Some(entry),
        entries: store.entries,
        training_internet_enabled: internet_on,
    }
}

pub fn remove_web_workflow(
    guard: &PathGuard,
    root: &Path,
    raw_url: &str,
) -> WebWorkflowActionReply {
    let internet_on = load_training_internet_enabled(guard, root);
    let mut store = WebWorkflowStore::load_or_default(guard, root);
    let removed = store.remove_by_url(raw_url);
    if removed {
        let _ = store.save(guard, root);
    }
    WebWorkflowActionReply {
        status: WebWorkflowStatus::Idle,
        message: if removed {
            "Removed learned link.".to_owned()
        } else {
            "Link was not found.".to_owned()
        },
        entry: None,
        entries: store.entries,
        training_internet_enabled: internet_on,
    }
}

/// Formats concise plain-language references for chat answers when learned repos, docs, or research match.
pub fn format_matching_workflows_note(entries: &[&WebWorkflowEntry]) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    lines.push("From your learned workflows & research:".to_owned());
    for entry in entries.iter().take(2) {
        let detail = if let Some(ref rw) = entry.repo_workflow {
            let mut bits = Vec::new();
            if !rw.purpose.is_empty() {
                bits.push(format!("Purpose: {}", truncate_chars(&rw.purpose, 120)));
            }
            if !rw.entrypoints.is_empty() {
                bits.push(format!("Entry: {}", rw.entrypoints[0]));
            }
            if !rw.workspace_modules.is_empty() {
                bits.push(format!(
                    "Modules: {}",
                    rw.workspace_modules
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let raw_flow = if !rw.execution_flow.is_empty() {
                &rw.execution_flow
            } else {
                &rw.pipeline_stages
            };
            let clean_flow = crate::self_improvement::deduplicate_workflow_steps(
                raw_flow,
                Some(&rw.purpose),
                5,
            );
            if !clean_flow.is_empty() {
                bits.push(format!("How it works: {}", clean_flow.join(" -> ")));
            }
            if bits.is_empty() && !rw.stack_languages.is_empty() {
                bits.push(format!(
                    "stack: {}",
                    rw.stack_languages
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if bits.is_empty() {
                truncate_chars(&entry.summary, 180)
            } else {
                bits.join(" | ")
            }
        } else if !entry.workflow_steps.is_empty() {
            entry.workflow_steps[0].clone()
        } else if !entry.headings.is_empty() {
            entry.headings.iter().take(3).cloned().collect::<Vec<_>>().join(" · ")
        } else {
            truncate_chars(&entry.summary, 180)
        };
        let label = if entry.source_mode == "topic_research" {
            "Research"
        } else if entry.source_mode == "github_repo" || entry.source_mode == "multi_file" {
            "Repo"
        } else {
            entry.host.as_str()
        };
        lines.push(format!("- {} ({label}): {detail}", entry.title));
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockFetcher(String);
    impl WebFetcher for MockFetcher {
        fn fetch(&self, _url: &str, _max_bytes: usize, _timeout_secs: u64) -> FetchOutcome {
            FetchOutcome::Html(self.0.clone())
        }
    }

    #[test]
    fn blocks_non_https_and_private_hosts() {
        assert!(validate_https_public_url("http://example.com").is_err());
        assert!(validate_https_public_url("file:///etc/passwd").is_err());
        assert!(validate_https_public_url("https://localhost/docs").is_err());
        assert!(validate_https_public_url("https://127.0.0.1:8080/a").is_err());
        assert!(validate_https_public_url("https://0.0.0.0/a").is_err());
        assert!(validate_https_public_url("https://[::1]/a").is_err());
        assert!(validate_https_public_url("https://10.0.0.5/doc").is_err());
        assert!(validate_https_public_url("https://192.168.1.1/doc").is_err());
        assert!(validate_https_public_url("https://169.254.169.254/latest").is_err());
        assert!(validate_https_public_url("https://user:pass@example.com").is_err());
        assert!(validate_https_public_url("https://developer.android.com/media").is_ok());
    }

    #[test]
    fn strips_html_and_persists_bounded_workflow() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/rom_cache")).unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);
        let html = "<html><head><title>MediaCodec Guide</title><script>alert(1)</script></head>\
            <body><h1>Android MediaCodec Workflow</h1><p>1. Configure MediaCodec decoder with Surface output.</p>\
            <h2>Hardware Fallback</h2><p>Handle unsupported H264 profiles cleanly with JNI bridge.</p></body></html>";

        // Default is strictly OFF: must refuse before calling fetcher
        assert!(!load_training_internet_enabled(&guard, root));
        let blocked_err = learn_workflow_from_url(
            &guard,
            root,
            "https://developer.android.com/media/codec",
            &MockFetcher(html.to_owned()),
        );
        assert_eq!(blocked_err, Err("Internet for training is OFF".to_owned()));

        // Pasted excerpt still indexes locally when offline
        let excerpt_reply = learn_workflow_from_excerpt(
            &guard,
            root,
            "https://developer.android.com/media/offline-doc",
            "Android MediaCodec Workflow: configure decoder and handle Surface fallback cleanly.",
        );
        assert_eq!(excerpt_reply.status, WebWorkflowStatus::Indexed);

        // Once explicitly enabled, learn_workflow_from_url succeeds
        set_training_internet_enabled(&guard, root, true).unwrap();
        let reply = learn_workflow_from_url(
            &guard,
            root,
            "https://developer.android.com/media/codec",
            &MockFetcher(html.to_owned()),
        )
        .unwrap();
        assert_eq!(reply.status, WebWorkflowStatus::Indexed);
        assert!(reply.training_internet_enabled);
        assert_eq!(reply.entries.len(), 2);
        assert!(!reply.entries[0].summary.contains("alert(1)"));
        let store = WebWorkflowStore::load_or_default(&guard, root);
        assert!(store.weights_frozen);
        let matches = store.match_for_prompt("android mediacodec video editor", 2);
        assert!(!matches.is_empty());
    }

    #[test]
    fn normalizes_github_gitlab_bitbucket_googlesource_and_maven_urls() {
        let gh = validate_https_public_url("https://github.com/rust-lang/rust").unwrap();
        let gh_c = normalize_doc_source_urls(&gh);
        assert_eq!(gh_c[0].url, "https://raw.githubusercontent.com/rust-lang/rust/main/README.md");
        assert_eq!(gh_c[1].url, "https://raw.githubusercontent.com/rust-lang/rust/master/README.md");

        let gh_blob = validate_https_public_url("https://github.com/foo/bar/blob/dev/docs/guide.md").unwrap();
        assert_eq!(
            normalize_doc_source_urls(&gh_blob)[0].url,
            "https://raw.githubusercontent.com/foo/bar/dev/docs/guide.md"
        );

        let gl = validate_https_public_url("https://gitlab.com/org/proj/-/blob/main/README.md").unwrap();
        assert_eq!(
            normalize_doc_source_urls(&gl)[0].url,
            "https://gitlab.com/org/proj/-/raw/main/README.md"
        );

        let bb = validate_https_public_url("https://bitbucket.org/org/repo/src/main/docs.md").unwrap();
        assert_eq!(
            normalize_doc_source_urls(&bb)[0].url,
            "https://bitbucket.org/org/repo/raw/main/docs.md"
        );

        let gs = validate_https_public_url("https://android.googlesource.com/platform/frameworks/av").unwrap();
        let gs_c = normalize_doc_source_urls(&gs);
        assert_eq!(
            gs_c[0].url,
            "https://android.googlesource.com/platform/frameworks/av/+/HEAD/README.md?format=TEXT"
        );
        assert_eq!(gs_c[0].kind, NormalizedFetchKind::Base64Text);

        let mv = validate_https_public_url("https://mvnrepository.com/artifact/androidx.media3/media3-exoplayer/1.4.1").unwrap();
        let mv_c = normalize_doc_source_urls(&mv);
        assert_eq!(
            mv_c[0].url,
            "https://repo1.maven.org/maven2/androidx/media3/media3-exoplayer/1.4.1/media3-exoplayer-1.4.1.pom"
        );
        assert_eq!(
            mv_c[1].url,
            "https://dl.google.com/dl/android/maven2/androidx/media3/media3-exoplayer/1.4.1/media3-exoplayer-1.4.1.pom"
        );

        assert_eq!(safe_decode_base64_text("SGVsbG8gV29ybGQ=").as_deref(), Some("Hello World"));

        let pom = "<project><groupId>androidx.media3</groupId><artifactId>media3-exoplayer</artifactId><version>1.4.1</version><name>Media3 ExoPlayer</name><description>Android media playback library</description><dependencies><dependency><groupId>androidx.annotation</groupId><artifactId>annotation</artifactId><version>1.8.0</version></dependency></dependencies></project>";
        let entry = extract_maven_xml_summary(&mv, pom, "web");
        assert_eq!(entry.title, "Media3 ExoPlayer");
        assert!(entry.summary.contains("Android media playback library"));
        assert!(entry.summary.contains("androidx.annotation:annotation:1.8.0"), "summary={}", entry.summary);
    }

    #[test]
    fn discovers_github_code_extracts_workflow_and_gates_topic_research() {
        let gh_root = validate_https_public_url("https://github.com/acme/vid-edit").unwrap();
        let target = parse_github_repo_target(&gh_root).unwrap();
        assert_eq!(target.owner, "acme");
        assert_eq!(target.repo, "vid-edit");
        assert_eq!(target.branch, None);

        let gh_tree = validate_https_public_url("https://github.com/acme/vid-edit/tree/dev/crates").unwrap();
        let tree_target = parse_github_repo_target(&gh_tree).unwrap();
        assert_eq!(tree_target.branch.as_deref(), Some("dev"));
        assert_eq!(tree_target.subpath.as_deref(), Some("crates"));

        let tree_json = r#"{"tree":[
            {"path":"node_modules/pkg/index.js","type":"blob","size":500},
            {"path":"target/debug/app.bin","type":"blob","size":500},
            {"path":"Cargo.lock","type":"blob","size":500},
            {"path":"assets/logo.png","type":"blob","size":500},
            {"path":"Cargo.toml","type":"blob","size":200},
            {"path":"crates/codec/src/lib.rs","type":"blob","size":400},
            {"path":"android/MediaBridge.kt","type":"blob","size":400}
        ]}"#;
        let selected = select_github_tree_paths(tree_json, None, 10);
        assert!(selected.contains(&"Cargo.toml".to_owned()));
        assert!(selected.contains(&"crates/codec/src/lib.rs".to_owned()));
        assert!(selected.contains(&"android/MediaBridge.kt".to_owned()));
        assert!(!selected.iter().any(|p| p.contains("node_modules") || p.contains("Cargo.lock") || p.ends_with(".png")));

        let (summary, _, _, _) = extract_repo_workflow_summary(&[
            RepoFileSnippet {
                path: "crates/codec/src/lib.rs".to_owned(),
                content: "mod demux;\nuse serde_json::Value;\npub fn decode_frame() {\n // TODO: AV1\n}\n".to_owned(),
            },
            RepoFileSnippet {
                path: "android/MediaBridge.kt".to_owned(),
                content: "external fun nativeDecode()\nclass MediaBridge {}\n".to_owned(),
            },
        ]);
        assert_eq!(summary.files_analyzed, 2);
        assert!(summary.pipeline_stages.iter().any(|s| s == "decode/parse"));
        assert!(summary.dependency_edges.iter().any(|e| e.contains("JNI")));
        assert!(summary.public_symbols.iter().any(|s| s.contains("decode_frame")));
        assert_eq!(summary.markers.len(), 1);
        let graph = summary.workflow_graph.as_ref().expect("compact workflow graph");
        assert!(!graph.flow_steps.is_empty());
        assert!(!graph.edges.is_empty());

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("local_paths/rom_cache")).unwrap();
        let guard = PathGuard::new(root.to_path_buf(), None);
        let err = research_topic_online(
            &guard,
            root,
            "Kotlin JNI MediaCodec workflow",
            &MockFetcher("{}".to_owned()),
        );
        assert_eq!(err, Err("Internet for training is OFF".to_owned()));

        let notes_reply = learn_topic_from_notes(
            &guard,
            root,
            "Kotlin JNI MediaCodec workflow",
            "Configure MediaCodec decoder on a Surface and bridge buffers through JNI safely.",
        );
        assert_eq!(notes_reply.status, WebWorkflowStatus::Indexed);
        assert_eq!(notes_reply.entry.unwrap().source_mode, "topic_research");
    }
}
