//! Small deterministic readiness gate, using only an isolated temporary fixture.
use crate::{
    grammar_guard::{GrammarGuard, GrammarPolicy},
    path_guard::PathGuard,
};
use serde::Serialize;
use std::fs;

pub struct BridgeSources<'a> {
    pub tauri_config: &'a str,
    pub typescript_bridge: &'a str,
    pub command_registry: &'a str,
    pub package_json: &'a str,
}

pub fn audit_embedded_config(sources: &BridgeSources<'_>) -> bool {
    let Ok(config) = serde_json::from_str::<serde_json::Value>(sources.tauri_config) else {
        return false;
    };
    let Ok(package) = serde_json::from_str::<serde_json::Value>(sources.package_json) else {
        return false;
    };
    let build = &config["build"];
    let csp = config["app"]["security"]["csp"].as_str().unwrap_or("");
    let local_policy = csp
        .split(';')
        .find_map(|part| part.trim().strip_prefix("connect-src "))
        .is_some_and(|directive| {
            directive
                .split_whitespace()
                .all(|item| matches!(item, "ipc:" | "http://ipc.localhost"))
        });
    let build_scripts_clean = ["build", "tauri", "postbuild"].iter().all(|name| {
        package["scripts"]
            .get(*name)
            .and_then(|v| v.as_str())
            .is_none_or(|cmd| {
                !cmd.contains("vite dev")
                    && !cmd.contains("vite preview")
                    && !cmd.contains("0.0.0.0")
                    && !cmd.contains("127.0.0.1")
            })
    });
    build.get("devUrl").is_none()
        && build.get("beforeDevCommand").is_none()
        && build["frontendDist"]
            .as_str()
            .is_some_and(|p| !p.contains("://"))
        && config["app"]["withGlobalTauri"] == true
        && local_policy
        && build_scripts_clean
        && ![
            "fetch(",
            "WebSocket",
            "XMLHttpRequest",
            "127.0.0.1",
            "localhost:",
            "/api/",
        ]
        .iter()
        .any(|text| sources.typescript_bridge.contains(text))
        && [
            "set_engine_power",
            "handle_chat_message",
            "pick_local_folder",
            "resolve_batch_review",
            "runtime_readiness",
        ]
        .iter()
        .all(|name| {
            sources.typescript_bridge.contains(name)
                && sources
                    .command_registry
                    .contains(&format!("bridge::{name}"))
        })
}

#[derive(Clone, Debug, Serialize)]
pub struct SmokeSummary {
    pub wiring: bool,
    pub path_guard: bool,
    pub backup_rollback: bool,
    pub grammar: bool,
    pub kv_budget: bool,
    pub embedded_config: bool,
}

impl SmokeSummary {
    pub fn passed(&self) -> bool {
        self.wiring
            && self.path_guard
            && self.backup_rollback
            && self.grammar
            && self.kv_budget
            && self.embedded_config
    }
}

pub fn run_offline_smoke(sources: &BridgeSources<'_>) -> SmokeSummary {
    let mut grammar = GrammarGuard::new(GrammarPolicy::default());
    let mut summary = SmokeSummary {
        wiring: false,
        path_guard: false,
        backup_rollback: false,
        grammar: grammar.advance("```json").is_ok()
            && grammar.advance("{\"a\": [1]}").is_ok()
            && !grammar.can_finish()
            && grammar.advance("```").is_ok()
            && grammar.can_finish(),
        kv_budget: crate::wiring_audit::audit_kv_budget(),
        embedded_config: audit_embedded_config(sources),
    };
    let Ok(temp) = tempfile::tempdir() else {
        return summary;
    };
    let Ok(root) = temp.path().canonicalize() else {
        return summary;
    };
    let guard = PathGuard::new(root.clone(), None);
    summary.path_guard = !guard.check_path("../outside.txt").allowed;
    summary.wiring = crate::wiring_audit::audit_wiring(&guard, &root);
    let target = root.join("sample.txt");
    let backup = root.join("backups");
    if fs::write(&target, b"original\r\n").is_ok() {
        let gate = crate::backup_gate::BackupGate::new(backup.clone());
        let stale = gate
            .save_reviewed_existing(&guard, &target, b"stale", b"should not be written")
            .is_err();
        if stale
            && gate
                .save_reviewed_existing(&guard, &target, b"original\r\n", b"edited")
                .is_ok()
        {
            let stored = fs::read_dir(&backup)
                .ok()
                .and_then(|mut entries| entries.next()?.ok())
                .map(|item| item.path());
            summary.backup_rollback = stored.is_some_and(|stored| {
                crate::rollback_manager::rollback_to_snapshot(&guard, &backup, &stored, &target)
                    .is_ok()
            }) && fs::read(&target).is_ok_and(|b| b == b"original\r\n");
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn repository_bridge_and_offline_checks_pass() {
        let sources = BridgeSources {
            tauri_config: include_str!("../../app_ui_windows/src-tauri/tauri.conf.json"),
            typescript_bridge: include_str!("../../app_ui_windows/host/bridge.ts"),
            command_registry: include_str!("../../app_ui_windows/src-tauri/src/main.rs"),
            package_json: include_str!("../../package.json"),
        };
        let summary = run_offline_smoke(&sources);
        assert!(summary.passed(), "{summary:?}");
        assert!(!audit_embedded_config(&BridgeSources {
            tauri_config: r#"{"build":{"devUrl":"http://127.0.0.1:3000"}}"#,
            ..sources
        }));
    }

    fn model_fixture(root: &std::path::Path) -> (Vec<u8>, serde_json::Value) {
        fs::create_dir_all(root.join("local_paths/models")).unwrap();
        let vocabulary = br#"{"schema_version":"1","special_tokens":{"bos_id":0,"eos_id":1,"pad_id":2,"unk_id":3},"tokens":["<bos>","<eos>","<pad>","prompt","answer"],"stop_ids":[1]}"#;
        let mut header = serde_json::Map::new();
        let mut offset = 0;
        for (name, shape) in [
            ("attn_norm", vec![2]),
            ("ffn_norm", vec![2]),
            ("attn_out_proj", vec![2, 2]),
            ("mlp_gate_proj", vec![2, 2]),
            ("mlp_up_proj", vec![2, 2]),
            ("mlp_down_proj", vec![2, 2]),
            ("lm_head_proj", vec![5, 2]),
        ] {
            let length = shape.iter().product::<usize>() * 4;
            header.insert(
                name.into(),
                serde_json::json!({"dtype":"F32","shape":shape,
                "data_offsets":[offset, offset + length]}),
            );
            offset += length;
        }
        let header = serde_json::to_vec(&header).unwrap();
        let mut data = Vec::new();
        data.extend_from_slice(&(header.len() as u64).to_le_bytes());
        data.extend_from_slice(&header);
        data.resize(data.len() + offset, 0);
        let artifact = |path: &str, bytes: &[u8]| {
            serde_json::json!({
                "relative_path": path, "byte_len": bytes.len(), "sha256": hex::encode(Sha256::digest(bytes))
            })
        };
        let weights = "local_paths/models/fixture.safetensors";
        let vocab = "local_paths/models/fixture-vocab.json";
        fs::write(root.join(weights), &data).unwrap();
        fs::write(root.join(vocab), vocabulary).unwrap();
        let manifest = serde_json::json!({"version":1,"architecture":"winengine_single_block_v1","format":"safetensors",
            "hidden_dim":2,"ffn_dim":2,"num_heads":1,"vocab_size":5,"context_tokens":64,
            "weights":artifact(weights,&data),"vocabulary":artifact(vocab,vocabulary)});
        fs::write(
            root.join(crate::weight_loader::RUNTIME_MANIFEST),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        (data, manifest)
    }

    #[test]
    fn loads_verified_real_weight_bytes_and_generates_offline() {
        use crate::{
            engine_runner::{run_generation_pass, RunnerControlSignal},
            runtime_self_check::EmbeddedRuntime,
            sampling_engine::SamplingConfig,
            weight_loader::MountError,
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (mut data, manifest) = model_fixture(root);
        let guard = PathGuard::new(root.into(), None);
        assert!(matches!(
            EmbeddedRuntime::mount(&guard, root, 1),
            Err(MountError::RamLimit)
        ));
        let model = EmbeddedRuntime::mount(&guard, root, 32).unwrap();
        let result = run_generation_pass(
            &guard,
            model.weights.layout(),
            &model.vocab.tokenizer,
            &model.weights.block(),
            model.weights.projection(),
            "prompt",
            model.context_tokens,
            32,
            &SamplingConfig {
                temperature: 0.0,
                max_new_tokens: 3,
                ..Default::default()
            },
            &model.weights.path().to_string_lossy(),
            || RunnerControlSignal::Continue,
        );
        assert!(result.ok);
        assert_eq!(result.text, "answer answer answer");
        *data.last_mut().unwrap() = 1;
        fs::write(
            root.join(manifest["weights"]["relative_path"].as_str().unwrap()),
            data,
        )
        .unwrap();
        assert!(matches!(
            EmbeddedRuntime::mount(&guard, root, 32),
            Err(MountError::Integrity)
        ));
    }
}
