const ALLOWED_BINARIES: &[&str] = &[
    "cargo", "rustc", "kotlinc", "javac", "gradle", "gradlew", "tsc", "node", "npx", "g++",
    "clang++", "cmake",
];

const FORBIDDEN_CHARS: &[char] = &[';', '&', '|', '`', '$', '<', '>', '\0'];

/// Host-enforced command allowlist rejecting unapproved binaries and shell metacharacters.
pub fn is_command_allowed(binary: &str, args: &[&str]) -> Result<(), String> {
    let base = binary
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    let stripped = base
        .trim_end_matches(".exe")
        .trim_end_matches(".cmd")
        .trim_end_matches(".bat");

    if !ALLOWED_BINARIES.contains(&stripped) {
        return Err(format!("Binary '{base}' is not in the command allowlist."));
    }

    for arg in args {
        if arg.chars().any(|c| FORBIDDEN_CHARS.contains(&c)) {
            return Err("Shell metacharacters are forbidden in command arguments.".into());
        }
    }
    Ok(())
}
