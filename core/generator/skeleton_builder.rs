use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkeletonFile {
    pub path: String,
    pub order: usize,
    pub lang: String,
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkeletonPlan {
    pub project_name: String,
    pub directories: Vec<String>,
    pub contracts: Vec<String>,
    pub files: Vec<SkeletonFile>,
}

/// Skeleton-first generator creating directories and cross-language contracts
/// (JNI / Rust C-ABI / color tokens) before ordered implementation files.
pub fn build_skeleton(project_name: &str, langs: &[&str]) -> SkeletonPlan {
    let mut dirs = vec![format!("{project_name}/contracts")];
    let mut contracts = Vec::new();
    let mut files = Vec::new();
    let mut order = 1usize;

    for lang in langs {
        match *lang {
            "rust" => {
                dirs.push(format!("{project_name}/rust/src"));
                contracts.push("FFI: #[no_mangle] pub extern \"C\" fn engine_compute_frame(i64) -> i32".into());
                files.push(SkeletonFile {
                    path: format!("{project_name}/rust/src/lib.rs"),
                    order,
                    lang: "rust".into(),
                    role: "contract".into(),
                    content: "#[no_mangle]\npub extern \"C\" fn engine_compute_frame(delta_ms: i64) -> i32 {\n    let _pi = std::f64::consts::PI;\n    if delta_ms >= 0 { 0 } else { 1 }\n}\n".into(),
                });
                order += 1;
            }
            "kotlin" => {
                dirs.push(format!("{project_name}/android/src/main/kotlin"));
                contracts.push("JNI: external fun computeFrame(deltaMs: Long): Int".into());
                files.push(SkeletonFile {
                    path: format!("{project_name}/android/src/main/kotlin/EngineBridge.kt"),
                    order,
                    lang: "kotlin".into(),
                    role: "contract".into(),
                    content: "package com.winengine\nimport kotlin.math.PI\nobject EngineBridge { external fun computeFrame(deltaMs: Long): Int; fun pi() = PI }\n".into(),
                });
                order += 1;
            }
            "cpp" => {
                dirs.push(format!("{project_name}/native/include"));
                contracts.push("C-ABI: int32_t engine_compute_frame(int64_t delta_ms)".into());
                files.push(SkeletonFile {
                    path: format!("{project_name}/native/include/engine_abi.h"),
                    order,
                    lang: "cpp".into(),
                    role: "contract".into(),
                    content: "#pragma once\n#include <cstdint>\nextern \"C\" int32_t engine_compute_frame(int64_t delta_ms);\n".into(),
                });
                order += 1;
            }
            _ => {}
        }
    }

    SkeletonPlan {
        project_name: project_name.into(),
        directories: dirs,
        contracts,
        files,
    }
}
