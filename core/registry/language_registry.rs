//! Data-driven language registry loaded from `config/languages.toml`.

use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageEntry {
    pub tier: u8,
    pub extensions: Vec<String>,
    #[serde(default)]
    pub check: Vec<String>,
    #[serde(default)]
    pub test: Vec<String>,
    #[serde(default)]
    pub grammar_path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryFile {
    languages: BTreeMap<String, LanguageEntry>,
}

#[derive(Debug)]
pub struct LanguageRegistry {
    languages: BTreeMap<String, LanguageEntry>,
    by_extension: HashMap<String, String>,
}

impl LanguageRegistry {
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: RegistryFile = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut by_extension = HashMap::new();
        for (name, entry) in &file.languages {
            if !(1..=3).contains(&entry.tier) {
                return Err(format!("{name}: tier must be 1, 2 or 3"));
            }
            if entry.extensions.is_empty() {
                return Err(format!("{name}: no file extensions"));
            }
            for ext in &entry.extensions {
                if let Some(other) = by_extension.insert(ext.to_ascii_lowercase(), name.clone()) {
                    return Err(format!("extension '{ext}' is claimed by {other} and {name}"));
                }
            }
        }
        Ok(Self {
            languages: file.languages,
            by_extension,
        })
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        Self::parse(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
    }

    /// `None` means unknown: callers must treat the file as unverified.
    pub fn for_file(&self, path: &str) -> Option<(&str, &LanguageEntry)> {
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        let name = self.by_extension.get(&ext)?;
        Some((name.as_str(), self.languages.get(name)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_registry_is_valid() {
        let registry = LanguageRegistry::parse(include_str!("../../config/languages.toml")).unwrap();
        assert_eq!(registry.for_file("src/Main.KT").unwrap().0, "kotlin");
        assert!(registry.for_file("notes.unknown").is_none());
    }

    #[test]
    fn rejects_duplicate_extensions() {
        let text = "[languages.a]\ntier=1\nextensions=[\"x\"]\n[languages.b]\ntier=3\nextensions=[\"x\"]\n";
        assert!(LanguageRegistry::parse(text).is_err());
    }
}
