use std::fs;
use std::path::PathBuf;
use winengine_core::path_guard::PathGuard;
use winengine_core::redactor::redact_text;

#[test]
fn task_5_blocks_traversal_and_redacts_leaks() {
    let base = std::env::temp_dir().join("winengine_path_bypass_test");
    let ws = base.join("workspace");
    let vault = base.join("SecretVault");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&ws).unwrap();
    fs::create_dir_all(&vault).unwrap();

    let cfg = base.join("restricted_paths.json");
    let mut guard = PathGuard::new(ws.clone(), Some(cfg));
    guard.add_restricted(&vault.to_string_lossy()).unwrap();

    let traversal = format!("{}/../secretvault/keys.env", ws.to_string_lossy());
    assert!(!guard.check_path(&traversal).allowed);

    #[cfg(unix)]
    {
        let link: PathBuf = ws.join("escape_symlink");
        std::os::unix::fs::symlink(&vault, &link).unwrap();
        let via_link = link.join("keys.env");
        assert!(!guard.check_path(&via_link.to_string_lossy()).allowed);
    }

    let raw_log = format!(
        "Error reading {} with key sk-1234567890abcdefghijklmnop",
        vault.to_string_lossy()
    );
    let redacted = redact_text(&raw_log, guard.restricted_paths(), &ws);
    assert!(!redacted.redacted.contains("sk-1234567890"));
    assert!(redacted.redaction_count >= 2);

    let _ = fs::remove_dir_all(&base);
}
