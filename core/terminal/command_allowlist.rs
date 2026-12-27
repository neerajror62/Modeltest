const ALLOWED_BINARIES: &[&str] = &[
    "cargo", "rustc", "kotlinc", "javac", "gradle", "gradlew", "tsc", "g++", "clang++", "cmake",
    "go", "swift", "dotnet", "python3", "python", "bash", "sh",
];

const FORBIDDEN_CHARS: &[char] = &[';', '&', '|', '`', '$', '<', '>', '\0'];

/// Host-enforced command allowlist rejecting unapproved binaries, arbitrary shell
/// evaluation flags, and shell metacharacters.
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

    // Interpreters are strictly limited to safe syntax/check/test invocations.
    match stripped {
        "bash" | "sh" => {
            if args.first() != Some(&"-n") || args.len() != 2 {
                return Err("Shell commands are restricted to syntax check (`-n <file>`).".into());
            }
        }
        "python" | "python3" => {
            let safe_module = args.len() >= 2
                && args[0] == "-m"
                && matches!(args[1], "compileall" | "unittest" | "pytest");
            if !safe_module {
                return Err(
                    "Python commands are restricted to `-m compileall`, `-m unittest`, or `-m pytest`."
                        .into(),
                );
            }
        }
        _ => {}
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_safe_language_tools_and_blocks_arbitrary_shells() {
        assert!(is_command_allowed("cargo", &["check", "--offline"]).is_ok());
        assert!(is_command_allowed("go", &["vet", "./..."]).is_ok());
        assert!(is_command_allowed("python3", &["-m", "compileall", "-q", "."]).is_ok());
        assert!(is_command_allowed("bash", &["-n", "scripts/build.sh"]).is_ok());
        assert!(is_command_allowed("bash", &["-c", "echo hi"]).is_err());
        assert!(is_command_allowed("python3", &["-c", "print(1)"]).is_err());
        assert!(is_command_allowed("node", &["-e", "1"]).is_err());
    }
}
