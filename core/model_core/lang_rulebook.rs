//! Merges available ROM rulebooks in stable toolchain, workflow, symbols, animation order.
use crate::path_guard::{normalize_key, PathGuard};
use serde::Serialize;
use std::{fs::File, io::Read, path::Path};

const ROM: &str = "local_paths/rom_cache";
const MAX_RULE_BYTES: u64 = 32 * 1024;

#[derive(Debug, Serialize)]
pub struct LanguageRulebook {
    pub language: String,
    pub sections: Vec<RuleSection>,
}

#[derive(Debug, Serialize)]
pub struct RuleSection {
    pub kind: &'static str,
    pub text: String,
}

pub fn language_for_file(file: &str) -> Option<&'static str> {
    let ext = Path::new(file).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Some("rust"),
        "kt" | "kts" => Some("kotlin"),
        "java" => Some("java"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" => Some("cpp"),
        "css" => Some("css"),
        "xml" => Some("xml"),
        _ => None,
    }
}

impl LanguageRulebook {
    pub fn load(guard: &PathGuard, language: &str) -> Result<Self, String> {
        let language = language.trim().to_ascii_lowercase();
        if language.is_empty()
            || language.len() > 32
            || !language
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("Invalid rulebook language.".into());
        }
        let toolchain = match language.as_str() {
            "rust" | "cargo" => Some("cargo"),
            "kotlin" | "java" => Some("kotlin"),
            "cpp" | "c" => Some("cpp"),
            "typescript" | "javascript" | "tsc" => Some("tsc"),
            _ => None,
        };
        let mut book = Self {
            language,
            sections: Vec::new(),
        };
        if let Some(tool) = toolchain {
            book.add(
                guard,
                "toolchain",
                &format!("{ROM}/rules/toolchains/{tool}.md"),
            )?;
        }
        let lang_dir = format!("{ROM}/languages/{}", book.language);
        for (kind, file) in [
            ("workflow", "workflow.md"),
            ("symbols", "symbols.json"),
            ("animations", "animations.index.json"),
        ] {
            book.add(guard, kind, &format!("{lang_dir}/{file}"))?;
        }
        Ok(book)
    }

    fn add(&mut self, guard: &PathGuard, kind: &'static str, path: &str) -> Result<(), String> {
        let check = guard.check_path(path);
        let root = guard.check_path(".");
        let expected = Path::new(&root.canonical_path).join(path);
        if !check.allowed
            || !root.allowed
            || normalize_key(&check.canonical_path) != normalize_key(&expected.to_string_lossy())
        {
            return Ok(());
        }
        let file = match File::open(check.canonical_path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err("Could not read the language rulebook.".into()),
        };
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err("Invalid language rulebook.".into());
        }
        let mut text = String::new();
        file.take(MAX_RULE_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|_| "Invalid language rulebook.")?;
        if text.len() as u64 > MAX_RULE_BYTES {
            return Err("Language rulebook exceeds its size limit.".into());
        }
        self.sections.push(RuleSection { kind, text });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_toolchain_and_language_rules_in_order() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let guard = PathGuard::new(root.into(), None);
        let rust = LanguageRulebook::load(&guard, language_for_file("main.RS").unwrap()).unwrap();
        let kinds: Vec<_> = rust.sections.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, ["toolchain", "workflow", "symbols", "animations"]);
        assert!(LanguageRulebook::load(&guard, "../rust").is_err());
    }
}
