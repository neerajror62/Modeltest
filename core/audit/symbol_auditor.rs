use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum AuditSeverity {
    MISSING,
    INCOMPLETE,
    MISMATCH,
    DUPLICATE,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolDef {
    pub name: String,
    pub signature: String,
    pub file: String,
    pub line: usize,
    pub incomplete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolRef {
    pub name: String,
    pub expected_signature: Option<String>,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolDiagnostic {
    pub severity: AuditSeverity,
    pub symbol: String,
    pub location: String,
    pub message: String,
}

/// Cross-file A -> B -> C symbol auditor emitting MISSING, INCOMPLETE, MISMATCH, DUPLICATE.
pub fn audit_symbols(defs: &[SymbolDef], refs: &[SymbolRef]) -> Vec<SymbolDiagnostic> {
    let mut diagnostics = Vec::new();
    let mut index: HashMap<&str, Vec<&SymbolDef>> = HashMap::new();

    for def in defs {
        index.entry(&def.name).or_default().push(def);
        if def.incomplete {
            diagnostics.push(SymbolDiagnostic {
                severity: AuditSeverity::INCOMPLETE,
                symbol: def.name.clone(),
                location: format!("{}:{}", def.file, def.line),
                message: format!("Symbol '{}' is incomplete or stubbed.", def.name),
            });
        }
    }

    for (name, group) in &index {
        if group.len() > 1 {
            for dup in &group[1..] {
                diagnostics.push(SymbolDiagnostic {
                    severity: AuditSeverity::DUPLICATE,
                    symbol: (*name).to_string(),
                    location: format!("{}:{}", dup.file, dup.line),
                    message: format!("Duplicate symbol '{}' already defined at {}:{}.", name, group[0].file, group[0].line),
                });
            }
        }
    }

    for r in refs {
        match index.get(r.name.as_str()) {
            None => diagnostics.push(SymbolDiagnostic {
                severity: AuditSeverity::MISSING,
                symbol: r.name.clone(),
                location: format!("{}:{}", r.file, r.line),
                message: format!("Unresolved symbol reference '{}'.", r.name),
            }),
            Some(group) => {
                if let Some(expected) = &r.expected_signature {
                    if expected.trim() != group[0].signature.trim() {
                        diagnostics.push(SymbolDiagnostic {
                            severity: AuditSeverity::MISMATCH,
                            symbol: r.name.clone(),
                            location: format!("{}:{}", r.file, r.line),
                            message: format!("Expected signature '{}', found '{}'.", expected, group[0].signature),
                        });
                    }
                }
            }
        }
    }

    diagnostics
}
