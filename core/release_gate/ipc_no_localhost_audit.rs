//! Phase 26: Zero-localhost and embedded IPC audit for Windows release readiness.
//! Violations stay strictly inside backend release checks and are never serialized as raw telemetry to the UI.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalhostViolation {
    pub source_label: String,
    pub pattern: String,
    pub line_number: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoLocalhostAuditReport {
    pub passed: bool,
    pub scanned_sources: usize,
    pub violations: Vec<LocalhostViolation>,
}

pub struct AuditSource<'a> {
    pub label: &'a str,
    pub content: &'a str,
}

struct ForbiddenRule {
    label: &'static str,
    needle: &'static str,
    case_insensitive: bool,
}

const FORBIDDEN_RULES: &[ForbiddenRule] = &[
    ForbiddenRule {
        label: "localhost",
        needle: "localhost",
        case_insensitive: true,
    },
    ForbiddenRule {
        label: "127.0.0.1",
        needle: "127.0.0.1",
        case_insensitive: false,
    },
    ForbiddenRule {
        label: "0.0.0.0",
        needle: "0.0.0.0",
        case_insensitive: false,
    },
    ForbiddenRule {
        label: "axum",
        needle: "axum",
        case_insensitive: true,
    },
    ForbiddenRule {
        label: "actix",
        needle: "actix",
        case_insensitive: true,
    },
    ForbiddenRule {
        label: "tokio::net::TcpListener",
        needle: "tokio::net::TcpListener",
        case_insensitive: false,
    },
    ForbiddenRule {
        label: "new WebSocket",
        needle: "new WebSocket",
        case_insensitive: false,
    },
];

fn contains_rule(line: &str, rule: &ForbiddenRule) -> bool {
    if rule.case_insensitive {
        line.to_ascii_lowercase()
            .contains(&rule.needle.to_ascii_lowercase())
    } else {
        line.contains(rule.needle)
    }
}

pub fn audit_source_str(label: &str, content: &str) -> NoLocalhostAuditReport {
    audit_sources(&[AuditSource { label, content }])
}

pub fn audit_sources(sources: &[AuditSource<'_>]) -> NoLocalhostAuditReport {
    let mut violations = Vec::new();

    for source in sources {
        for (idx, line) in source.content.lines().enumerate() {
            for rule in FORBIDDEN_RULES {
                if contains_rule(line, rule) {
                    violations.push(LocalhostViolation {
                        source_label: source.label.to_owned(),
                        pattern: rule.label.to_owned(),
                        line_number: idx + 1,
                    });
                }
            }
        }
    }

    NoLocalhostAuditReport {
        passed: violations.is_empty(),
        scanned_sources: sources.len(),
        violations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_clean_embedded_ipc_sources() {
        let report = audit_sources(&[
            AuditSource {
                label: "bridge.ts",
                content: "export function invokeDesktop(cmd: string) { return window.__TAURI__.core.invoke(cmd); }",
            },
            AuditSource {
                label: "bridge.rs",
                content: "#[tauri::command] pub fn release_readiness_summary() -> bool { true }",
            },
        ]);
        assert!(report.passed);
        assert!(report.violations.is_empty());
    }

    #[test]
    fn catches_all_forbidden_loopback_and_server_patterns() {
        let sample = [
            "const url = 'http://localhost:3000';",
            "let addr = \"127.0.0.1:8080\";",
            "let bind = \"0.0.0.0:3000\";",
            "use axum::Router;",
            "use actix_web::HttpServer;",
            "let listener = tokio::net::TcpListener::bind(addr);",
            "const ws = new WebSocket('ws://invalid');",
        ]
        .join("\n");

        let report = audit_source_str("bad_bridge.rs", &sample);
        assert!(!report.passed);
        assert_eq!(report.violations.len(), 7);
    }
}
