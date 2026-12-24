use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionMismatch {
    pub file: String,
    pub ext: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreMountCheck {
    pub valid: bool,
    pub expected_lang: String,
    pub matched_files: Vec<String>,
    pub mismatched_files: Vec<ExtensionMismatch>,
    pub mixed_folder_warning: bool,
}

fn allowed_exts(lang: &str) -> &'static [&'static str] {
    match lang {
        "kotlin" => &["kt", "kts"],
        "java" => &["java"],
        "rust" => &["rs"],
        "cpp" => &["cpp", "cc", "cxx", "h", "hpp"],
        "javascript" => &["js", "mjs", "cjs", "ts", "tsx"],
        "css" => &["css"],
        "xml" => &["xml"],
        _ => &[],
    }
}

/// Host-side pre-mount extension verifier catching mixed or renamed source files.
pub fn verify_before_mount(expected_lang: &str, files: &[String]) -> PreMountCheck {
    let allowed = allowed_exts(expected_lang);
    let mut matched = Vec::new();
    let mut mismatched = Vec::new();

    for file in files {
        let ext = Path::new(file)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if allowed.contains(&ext.as_str()) {
            matched.push(file.clone());
        } else {
            mismatched.push(ExtensionMismatch {
                file: file.clone(),
                ext: if ext.is_empty() { "(none)".into() } else { ext },
                reason: format!("Does not match expected {expected_lang} extensions."),
            });
        }
    }

    PreMountCheck {
        valid: !matched.is_empty() && mismatched.is_empty(),
        expected_lang: expected_lang.into(),
        mixed_folder_warning: !matched.is_empty() && !mismatched.is_empty(),
        matched_files: matched,
        mismatched_files: mismatched,
    }
}
