const ALLOWED_CAPABILITIES: &[&str] = &[
    "read_rom_cache",
    "read_workspace",
    "emit_diagnostics",
    "propose_patch",
    "index_symbols",
];

const DENIED_CAPABILITIES: &[&str] = &[
    "bypass_path_guard",
    "raw_shell_exec",
    "network_unrestricted",
    "weaken_restricted_paths",
];

/// Phase 12: Capability sandbox ensuring plugins cannot bypass PathGuard or spawn raw shells.
pub fn check_plugin_capabilities(requested: &[String]) -> Result<(), String> {
    for cap in requested {
        if DENIED_CAPABILITIES.contains(&cap.as_str()) {
            return Err(format!("Sandbox denied forbidden capability '{cap}'."));
        }
        if !ALLOWED_CAPABILITIES.contains(&cap.as_str()) {
            return Err(format!("Sandbox rejected unknown capability '{cap}'."));
        }
    }
    Ok(())
}
