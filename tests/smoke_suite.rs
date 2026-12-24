use winengine_core::bracket_checker::check_brackets;
use winengine_core::capability_sandbox::check_plugin_capabilities;
use winengine_core::context_assembler::{assemble_context, ContextSnippet};
use winengine_core::hierarchical_router::resolve_route;
use winengine_core::loop_breaker::LoopBreaker;
use winengine_core::math_helper::eval_binary;
use winengine_core::model_loader::{Quantization, QuantizedModelLoader};
use winengine_core::plugin_loader::verify_plugin_checksum;
use winengine_core::skeleton_builder::build_skeleton;
use winengine_core::switch_guard::validate_workspace_switch;
use winengine_core::symbol_auditor::{audit_symbols, AuditSeverity, SymbolDef, SymbolRef};

#[test]
fn task_1_multi_language_skeleton() {
    let plan = build_skeleton("win_bridge", &["rust", "kotlin", "cpp"]);
    assert_eq!(plan.files.len(), 3);
    assert!(plan.contracts.len() >= 3);
}

#[test]
fn task_2_symbol_mismatch_audit() {
    let defs = vec![
        SymbolDef {
            name: "compute".into(),
            signature: "(i64) -> i32".into(),
            file: "lib.rs".into(),
            line: 4,
            incomplete: false,
        },
        SymbolDef {
            name: "stub_fn".into(),
            signature: "()".into(),
            file: "stub.rs".into(),
            line: 2,
            incomplete: true,
        },
    ];
    let refs = vec![
        SymbolRef {
            name: "compute".into(),
            expected_signature: Some("(i32) -> i32".into()),
            file: "main.rs".into(),
            line: 10,
        },
        SymbolRef {
            name: "missing_fn".into(),
            expected_signature: None,
            file: "main.rs".into(),
            line: 12,
        },
    ];
    let diags = audit_symbols(&defs, &refs);
    assert!(diags.iter().any(|d| d.severity == AuditSeverity::MISMATCH));
    assert!(diags.iter().any(|d| d.severity == AuditSeverity::MISSING));
    assert!(diags.iter().any(|d| d.severity == AuditSeverity::INCOMPLETE));
}

#[test]
fn task_3_lexer_bracket_repair() {
    let broken = "// { ignored\nfn run() {\n let x = (1 + 2;\n";
    let res = check_brackets(broken);
    assert!(!res.balanced);
    let fixed = res.suggested_fix.expect("expected repair suggestion");
    assert!(check_brackets(&fixed).balanced);
}

#[test]
fn phases_6_to_12_core_invariants() {
    let route = resolve_route("windows", "Build a Rust cargo service", Some("kotlin"), "kotlin", false);
    assert_eq!(route.language, "rust");

    let mut loader = QuantizedModelLoader::new();
    assert!(loader.load_manual(Quantization::Q4KM, 1024, false).is_err());
    assert!(loader.load_manual(Quantization::Q4KM, 1024, true).is_ok());
    assert!(loader.shutdown_and_zero() > 0);

    let snippet = ContextSnippet {
        source: "rom_cache".into(),
        path: "a.rs".into(),
        lines: Some("1-1".into()),
        version_pin: "1.83".into(),
        content: "fn ok() {}".into(),
    };
    let ctx = assemble_context(
        512,
        [
            ("sys", 20, vec![snippet.clone()]),
            ("wf", 20, vec![snippet]),
            ("rom", 20, vec![]),
            ("diag", 20, vec![]),
            ("user", 20, vec![]),
        ],
    );
    assert_eq!(ctx.deduplicated_count, 1);

    let mut breaker = LoopBreaker::new(2, 5);
    assert!(breaker.check_and_record("read_lines", "a").allowed);
    assert!(breaker.check_and_record("read_lines", "a").allowed);
    assert_eq!(breaker.check_and_record("read_lines", "a").status, "LOOP_DETECTED");

    let m = eval_binary('+', 2.0, 3.0, "rust").unwrap();
    assert_eq!(m.value, 5.0);
    assert_eq!(m.native_const_hint, "std::f64::consts::PI");

    assert!(!validate_workspace_switch(true, false, false).can_switch);
    assert!(validate_workspace_switch(false, false, false).can_switch);

    assert!(verify_plugin_checksum(
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        b"",
    )
    .is_ok());
    assert!(check_plugin_capabilities(&["raw_shell_exec".into()]).is_err());
}

#[test]
fn task_5_phase_13_diff_rollback_and_sanitized_export() {
    use std::path::PathBuf;
    use winengine_core::diff_builder::{build_diff, DiffKind};
    use winengine_core::export_packager::build_sanitized_export;
    use winengine_core::path_guard::PathGuard;

    let diff = build_diff(
        "src/main.rs",
        Some("snap_001".into()),
        "fn main() {\n    println!(\"old\");\n}\n",
        "fn main() {\n    println!(\"new\");\n}\n",
    );
    assert_eq!(diff.additions, 1);
    assert_eq!(diff.deletions, 1);
    assert!(diff.lines.iter().any(|l| l.kind == DiffKind::Added));
    assert!(diff.lines.iter().any(|l| l.kind == DiffKind::Removed));

    let guard = PathGuard::new(PathBuf::from("."), None);
    let manifest = build_sanitized_export(
        "default_ws",
        &guard,
        std::path::Path::new("."),
        &[
            ("src/main.rs", "fn main() {}"),
            ("local_paths/rom_cache/manifest.json", "{\"secret\":true}"),
            ("local_paths/restricted_paths.json", "{\"paths\":[]}"),
            (".env", "SECRET=123"),
        ],
    );
    assert_eq!(manifest.included_files.len(), 1);
    assert_eq!(manifest.included_files[0].relative_path, "src/main.rs");
    assert_eq!(manifest.excluded_count, 3);
}

#[test]
fn task_6_phase_14_integrity_and_quarantine() {
    use std::collections::HashMap;
    use std::fs;
    use winengine_core::artifact_verifier::{verify_artifact, ArtifactManifest, ManifestArtifactEntry};
    use winengine_core::path_guard::PathGuard;
    use winengine_core::quarantine_vault::is_quarantined_path;
    use winengine_core::safe_import::{run_safe_import, ImportOutcome};

    assert!(is_quarantined_path("local_paths/quarantine/20261224_bad/model.gguf"));

    let base = std::env::temp_dir().join(format!("winengine_p14_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let staging = base.join("local_paths/rom_cache/staging");
    let backups = base.join("local_paths/backups");
    let quarantine = base.join("local_paths/quarantine");
    let incoming_dir = base.join("incoming");
    fs::create_dir_all(&incoming_dir).unwrap();
    fs::create_dir_all(&staging).unwrap();
    fs::create_dir_all(&backups).unwrap();
    fs::create_dir_all(&quarantine).unwrap();

    let good_bytes = b"good-rulebook";
    let bad_bytes = b"corrupt-rulebook";
    let incoming_good = incoming_dir.join("good.md");
    let incoming_bad = incoming_dir.join("bad.md");
    let target = base.join("local_paths/rom_cache/rule.md");
    fs::write(&incoming_good, good_bytes).unwrap();
    fs::write(&incoming_bad, bad_bytes).unwrap();

    let mut artifacts = HashMap::new();
    artifacts.insert(
        "rule_v1".into(),
        ManifestArtifactEntry {
            id: "rule_v1".into(),
            // SHA-256 of "good-rulebook"
            expected_sha256: "768c6da5762854552db81b85e9ed5079cf44e2ad4b956b2fbe74b3e933c2808c".into(),
            expected_size_bytes: Some(good_bytes.len() as u64),
            kind: "rulebook".into(),
        },
    );
    let manifest = ArtifactManifest {
        schema_version: "1.0.0".into(),
        artifacts,
    };

    let guard = PathGuard::new(base.clone(), None);
    let bad_check = verify_artifact(&guard, &manifest, "rule_v1", &incoming_bad);
    assert!(!bad_check.valid);

    fs::write(&target, good_bytes).unwrap();
    let res = run_safe_import(
        &guard,
        &base,
        &manifest,
        "rule_v1",
        &incoming_bad,
        &target,
        &staging,
        &backups,
        &quarantine,
    );
    assert_eq!(res.outcome, ImportOutcome::Quarantined);
    assert!(res.kept_previous_version);
    assert_eq!(fs::read(&target).unwrap(), good_bytes);

    let ok_res = run_safe_import(
        &guard,
        &base,
        &manifest,
        "rule_v1",
        &incoming_good,
        &target,
        &staging,
        &backups,
        &quarantine,
    );
    assert_eq!(ok_res.outcome, ImportOutcome::Promoted);
    assert!(ok_res.backup_created);
    assert_eq!(fs::read(&target).unwrap(), good_bytes);

    let _ = fs::remove_dir_all(&base);
}


