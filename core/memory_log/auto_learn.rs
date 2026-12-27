//! Keyword-driven GitHub research. Repos are read as text and saved as notes:
//! nothing downloaded is executed and no source code is edited. Runs only while
//! "Internet for Training" is on.

use crate::path_guard::PathGuard;
use crate::web_workflow_trainer::{
    learn_workflow_from_url, load_training_internet_enabled, FetchOutcome, WebFetcher,
    WebWorkflowStatus, WebWorkflowStore,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CONFIG: &str = "config/learn_keywords.toml";
const MAX_PER_RUN: usize = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AutoLearnReport {
    pub internet_enabled: bool,
    pub learned: Vec<String>,
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
    pub notes: Vec<String>,
}

/// HTTPS through the system `curl`, limited to two GitHub hosts.
pub struct GithubFetcher;

fn allowed(url: &str) -> bool {
    ["https://api.github.com/", "https://raw.githubusercontent.com/"]
        .iter()
        .any(|prefix| url.starts_with(prefix))
}

impl WebFetcher for GithubFetcher {
    fn fetch(&self, url: &str, max_bytes: usize, timeout_secs: u64) -> FetchOutcome {
        if !allowed(url) {
            return FetchOutcome::Blocked("Only GitHub is allowed for auto research.".into());
        }
        let max_time = timeout_secs.clamp(1, 30);
        let connect_timeout = max_time.min(10);
        let mut command = Command::new("curl");
        // `-q` ignores a user curlrc; redirects are not followed.
        command
            .args([
                "-q",
                "--silent",
                "--fail",
                "--proto",
                "=https",
                "--connect-timeout",
            ])
            .arg(connect_timeout.to_string())
            .arg("--max-time")
            .arg(max_time.to_string())
            .args(["--user-agent", "winengine-learner", "--url", url])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // no console window
        }
        let Ok(mut child) = command.spawn() else {
            return FetchOutcome::Offline("curl is not available.".into());
        };
        let mut body = Vec::new();
        if let Some(out) = child.stdout.take() {
            let _ = out.take(max_bytes as u64 + 1).read_to_end(&mut body);
        }
        if body.len() > max_bytes {
            let _ = child.kill();
            let _ = child.wait();
            return FetchOutcome::Blocked("Response is too large.".into());
        }
        let deadline = Instant::now() + Duration::from_secs(max_time + 2);
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s.code(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return FetchOutcome::Offline("GitHub request timed out.".into());
                }
            }
        };
        match status {
            Some(0) => FetchOutcome::Text(String::from_utf8_lossy(&body).into_owned()),
            // `--fail` reports HTTP errors, including GitHub rate limits, as 22.
            Some(22) => FetchOutcome::RateLimited("GitHub refused the request.".into()),
            _ => FetchOutcome::Offline("GitHub could not be reached.".into()),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Keywords {
    keywords: Vec<String>,
}

fn normalize_keyword(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Indexes the best-matching repo for `keyword` that can be read.
fn learn_keyword(
    guard: &PathGuard,
    root: &Path,
    keyword: &str,
    fetcher: &dyn WebFetcher,
) -> Result<(bool, String), String> {
    let encoded: String = keyword
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' => (b as char).to_string(),
            b' ' => "+".to_owned(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let url = format!("https://api.github.com/search/repositories?q={encoded}&per_page=5");
    let body = match fetcher.fetch(&url, 1024 * 1024, 20) {
        FetchOutcome::Text(body) | FetchOutcome::Html(body) => body,
        other => return Ok((false, format!("search failed: {other:?}"))),
    };
    let json: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let repos = json["items"].as_array().into_iter().flatten();
    for repo in repos.filter(|r| r["archived"] != true) {
        let Some(link) = repo["html_url"]
            .as_str()
            .filter(|u| u.starts_with("https://github.com/"))
        else {
            continue;
        };
        let reply = learn_workflow_from_url(guard, root, link, fetcher)?;
        let Some(mut entry) = reply.entry else {
            continue;
        };
        if reply.status == WebWorkflowStatus::Indexed {
            // Remember the exact normalized keyword so the next run moves on cleanly.
            entry.topic_query = Some(normalize_keyword(keyword));
            let mut store = WebWorkflowStore::load_or_default(guard, root);
            store.upsert(entry);
            store.save(guard, root)?;
            return Ok((true, format!("learned {link}")));
        }
    }
    Ok((false, "no readable repo found".to_owned()))
}

/// Researches up to three new keywords (or custom extra queries) and returns a structured report.
pub fn auto_learn_detailed(
    guard: &PathGuard,
    root: &Path,
    extra_keywords: &[String],
    fetcher: &dyn WebFetcher,
) -> Result<AutoLearnReport, String> {
    let mut report = AutoLearnReport::default();
    if !load_training_internet_enabled(guard, root) {
        report.internet_enabled = false;
        return Ok(report);
    }
    report.internet_enabled = true;

    let mut candidates: Vec<String> = extra_keywords
        .iter()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .collect();
    if let Ok(text) = std::fs::read_to_string(root.join(CONFIG)) {
        let config: Keywords = toml::from_str(&text).map_err(|e| e.to_string())?;
        candidates.extend(
            config
                .keywords
                .into_iter()
                .map(|k| k.trim().to_owned())
                .filter(|k| !k.is_empty()),
        );
    } else if candidates.is_empty() {
        report.notes.push(format!("No keywords: create {CONFIG}."));
        return Ok(report);
    }

    let learned: HashSet<String> = WebWorkflowStore::load_or_default(guard, root)
        .entries
        .into_iter()
        .filter_map(|e| e.topic_query)
        .map(|q| normalize_keyword(&q))
        .collect();

    let mut seen_run = HashSet::new();
    let mut run_count = 0usize;
    for keyword in candidates {
        let norm = normalize_keyword(&keyword);
        if norm.is_empty() || !seen_run.insert(norm.clone()) {
            continue;
        }
        // Exact normalized match avoids skipping "rust tokenizer" when "rust" is learned.
        if learned.contains(&norm) {
            report.skipped.push(keyword);
            continue;
        }
        if run_count >= MAX_PER_RUN {
            break;
        }
        run_count += 1;
        match learn_keyword(guard, root, &keyword, fetcher) {
            Ok((true, note)) => {
                report.learned.push(format!("{keyword}: {note}"));
                report.notes.push(format!("{keyword}: {note}"));
            }
            Ok((false, note)) => {
                report.errors.push(format!("{keyword}: {note}"));
                report.notes.push(format!("{keyword}: {note}"));
            }
            Err(err) => {
                report.errors.push(format!("{keyword}: {err}"));
                report.notes.push(format!("{keyword}: {err}"));
            }
        }
    }
    Ok(report)
}

/// Researches up to three keywords that have not been learned yet.
pub fn auto_learn(
    guard: &PathGuard,
    root: &Path,
    fetcher: &dyn WebFetcher,
) -> Result<Vec<String>, String> {
    Ok(auto_learn_detailed(guard, root, &[], fetcher)?.notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_workflow_trainer::set_training_internet_enabled;

    #[test]
    fn only_github_hosts_are_fetched() {
        assert!(!allowed("https://example.com/"));
        assert!(!allowed("https://api.github.com.evil.test/"));
        assert!(allowed("https://api.github.com/repos/a/b"));
    }

    #[test]
    fn normalized_keyword_matching_does_not_false_skip_substrings() {
        assert_ne!(normalize_keyword("rust"), normalize_keyword("rust tokenizer"));
        assert_eq!(
            normalize_keyword("  Rust   Tokenizer "),
            normalize_keyword("rust tokenizer")
        );
    }

    /// Needs the network: `cargo test live_github -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_github_search_learns_a_repo() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::create_dir_all(root.join("local_paths/rom_cache")).unwrap();
        std::fs::write(root.join(CONFIG), "keywords = [\"rust tokenizer\"]\n").unwrap();
        let guard = PathGuard::new(root.clone(), None);
        assert!(auto_learn(&guard, &root, &GithubFetcher).unwrap().is_empty());
        set_training_internet_enabled(&guard, &root, true).unwrap();
        println!("{:?}", auto_learn(&guard, &root, &GithubFetcher).unwrap());
        for e in WebWorkflowStore::load_or_default(&guard, &root).entries {
            println!("LEARNED {:?} {:?}", e.title, e.topic_query);
        }
    }
}
