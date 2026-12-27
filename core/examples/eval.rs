//! Intent-understanding benchmark. `cargo run --example eval` fails if a case
//! listed in `eval_suite/baseline.txt` stops passing. `-- --update` rewrites
//! the baseline and refuses to drop a case.

use std::collections::BTreeSet;
use std::path::Path;
use winengine_core::intent_router::{parse_user_intent, IntentContext};
use winengine_core::path_guard::PathGuard;

fn main() {
    let suite = Path::new(env!("CARGO_MANIFEST_DIR")).join("../eval_suite");
    let cases = std::fs::read_to_string(suite.join("intent_cases.jsonl")).expect("cases file");
    let temp = std::env::temp_dir();
    let guard = PathGuard::new(temp, None);
    let files = vec!["src/lib.rs".to_owned(), "src/main.rs".to_owned()];
    let ctx = IntentContext {
        guard: &guard,
        workspace_root: None,
        workspace_id: "default_ws",
        active_file: None,
        workspace_files: &files,
    };

    let mut passed = BTreeSet::new();
    let mut total = 0;
    for line in cases.lines().filter(|l| !l.trim().is_empty()) {
        let case: serde_json::Value = serde_json::from_str(line).expect("valid case");
        let field = |name: &str| case[name].as_str().expect("string field").to_owned();
        total += 1;
        let got = format!("{:?}", parse_user_intent(&field("prompt"), &ctx));
        // `got` looks like `Ok(ReadFile("src/main.rs"))`.
        let variant = got
            .strip_prefix("Ok(")
            .unwrap_or(&got)
            .split(['(', ' ', ')'])
            .next()
            .unwrap_or_default();
        if variant == field("expect") {
            passed.insert(field("id"));
        } else {
            println!("MISS {} {:?}: want {}, got {got}", field("id"), field("prompt"), field("expect"));
        }
    }

    let baseline_path = suite.join("baseline.txt");
    let baseline: BTreeSet<String> = std::fs::read_to_string(&baseline_path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    let regressed: Vec<_> = baseline.difference(&passed).collect();
    println!("passed {}/{total}", passed.len());
    if !regressed.is_empty() {
        println!("REGRESSED: {regressed:?}");
        std::process::exit(1);
    }
    if std::env::args().any(|a| a == "--update") {
        let text: String = passed.iter().map(|id| format!("{id}\n")).collect();
        std::fs::write(baseline_path, text).expect("write baseline");
    }
}
