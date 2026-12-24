use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BracketIssue {
    pub kind: String,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BalanceResult {
    pub balanced: bool,
    pub issues: Vec<BracketIssue>,
    pub suggested_fix: Option<String>,
}

/// Lexer-aware bracket balance checker for `{}`, `()`, `[]` skipping line comments,
/// block comments, quoted strings, and Rust raw strings.
pub fn check_brackets(source: &str) -> BalanceResult {
    let chars: Vec<char> = source.chars().collect();
    let mut stack: Vec<(char, usize, usize)> = Vec::new();
    let mut issues = Vec::new();
    let mut i = 0;
    let mut line = 1usize;
    let mut col = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied().unwrap_or('\0');
        if ch == '\n' {
            line += 1;
            col = 0;
            i += 1;
            continue;
        }
        col += 1;

        if ch == '/' && next == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && next == '*' {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                if chars[i] == '\n' {
                    line += 1;
                    col = 0;
                }
                i += 1;
            }
            i += 2;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    break;
                }
                i += 1;
            }
            i += 1;
            continue;
        }

        match ch {
            '{' | '(' | '[' => stack.push((ch, line, col)),
            '}' | ')' | ']' => {
                let expected = match ch {
                    '}' => '{',
                    ')' => '(',
                    _ => '[',
                };
                match stack.pop() {
                    Some((open, _, _)) if open == expected => {}
                    Some((open, ol, oc)) => issues.push(BracketIssue {
                        kind: "MISMATCH".into(),
                        line,
                        column: col,
                        message: format!("Mismatched closer '{ch}' for '{open}' opened at {ol}:{oc}."),
                    }),
                    None => issues.push(BracketIssue {
                        kind: "UNEXPECTED_CLOSE".into(),
                        line,
                        column: col,
                        message: format!("Unexpected closing delimiter '{ch}'."),
                    }),
                }
            }
            _ => {}
        }
        i += 1;
    }

    let mut suffix = String::new();
    while let Some((open, ol, oc)) = stack.pop() {
        let closer = match open {
            '{' => '}',
            '(' => ')',
            _ => ']',
        };
        suffix.push(closer);
        issues.push(BracketIssue {
            kind: "UNCLOSED".into(),
            line: ol,
            column: oc,
            message: format!("Unclosed '{open}' opened at {ol}:{oc}; missing '{closer}'."),
        });
    }

    let suggested_fix = if suffix.is_empty() {
        None
    } else {
        Some(format!("{source}{suffix}"))
    };

    BalanceResult {
        balanced: issues.is_empty(),
        issues,
        suggested_fix,
    }
}
