use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LanguageSource {
    ExplicitPrompt,
    UserPreference,
    Default,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteDecision {
    pub platform: String,
    pub language: String,
    pub language_source: LanguageSource,
    pub pool: String,
    pub rulebook_ref: String,
    pub dag_path: Vec<String>,
    pub workflow_ref: String,
}

fn detect_explicit_language(prompt: &str) -> Option<&'static str> {
    let lower = prompt.to_lowercase();
    if lower.contains("kotlin") || lower.contains(".kt") || lower.contains("kotlinc") {
        Some("kotlin")
    } else if lower.contains("java") || lower.contains(".java") {
        Some("java")
    } else if lower.contains("rust") || lower.contains(".rs") || lower.contains("cargo") {
        Some("rust")
    } else if lower.contains("c++") || lower.contains("cpp") || lower.contains("ndk") {
        Some("cpp")
    } else if lower.contains("javascript") || lower.contains("typescript") || lower.contains(".ts") {
        Some("javascript")
    } else if lower.contains("css") {
        Some("css")
    } else if lower.contains("xml") {
        Some("xml")
    } else {
        None
    }
}

/// Hierarchical router: Platform -> Language (explicit > preference > default) -> DAG Recipe.
pub fn resolve_route(
    platform: &str,
    prompt: &str,
    user_preference: Option<&str>,
    default_lang: &str,
    has_jni: bool,
) -> RouteDecision {
    let (language, language_source) = if let Some(explicit) = detect_explicit_language(prompt) {
        (explicit.to_string(), LanguageSource::ExplicitPrompt)
    } else if let Some(pref) = user_preference {
        (pref.to_string(), LanguageSource::UserPreference)
    } else {
        (default_lang.to_string(), LanguageSource::Default)
    };

    let (pool, rulebook_ref) = match language.as_str() {
        "kotlin" | "java" => ("jvm", "local_paths/rom_cache/rules/toolchains/kotlin.md"),
        "rust" => ("rust", "local_paths/rom_cache/rules/toolchains/cargo.md"),
        "cpp" => ("native", "local_paths/rom_cache/rules/toolchains/cpp.md"),
        _ => ("web", "local_paths/rom_cache/rules/toolchains/tsc.md"),
    };

    let mut dag_path = vec!["platform_entry".to_string()];
    match (platform, language.as_str()) {
        ("android", "kotlin" | "java") => dag_path.push("jvm_android_branch".into()),
        ("windows", "rust") => {
            dag_path.push("native_abi_branch".into());
            dag_path.push("rust_cargo_fork".into());
        }
        (_, "cpp") if has_jni => dag_path.push("jni_bridge_fork".into()),
        ("web", _) => dag_path.push("web_ui_branch".into()),
        _ => dag_path.push("native_abi_branch".into()),
    }
    dag_path.push("compile_and_audit".into());

    RouteDecision {
        platform: platform.into(),
        workflow_ref: format!("local_paths/rom_cache/languages/{language}/workflow.md"),
        language,
        language_source,
        pool: pool.into(),
        rulebook_ref: rulebook_ref.into(),
        dag_path,
    }
}
