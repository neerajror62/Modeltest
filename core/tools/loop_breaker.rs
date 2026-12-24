use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoopCheck {
    pub allowed: bool,
    pub status: String,
    pub repeat_count: usize,
    pub read_count: usize,
    pub message: String,
}

/// Hard loop breaker tracking `(tool_name, args_hash)` and total file reads.
pub struct LoopBreaker {
    max_repeat: usize,
    max_reads: usize,
    counts: HashMap<String, usize>,
    read_count: usize,
}

impl LoopBreaker {
    pub fn new(max_repeat: usize, max_reads: usize) -> Self {
        Self {
            max_repeat: max_repeat.max(1),
            max_reads: max_reads.max(1),
            counts: HashMap::new(),
            read_count: 0,
        }
    }

    pub fn check_and_record(&mut self, tool: &str, args_canonical: &str) -> LoopCheck {
        let mut hasher = Sha256::new();
        hasher.update(args_canonical.as_bytes());
        let hash = &hex::encode(hasher.finalize())[..12];
        let key = format!("{tool}:{hash}");
        let next = self.counts.get(&key).copied().unwrap_or(0) + 1;

        if next > self.max_repeat {
            return LoopCheck {
                allowed: false,
                status: "LOOP_DETECTED".into(),
                repeat_count: next,
                read_count: self.read_count,
                message: format!("Repeated call '{tool}' exceeded max_repeat={}.", self.max_repeat),
            };
        }
        if tool == "read_lines" && self.read_count + 1 > self.max_reads {
            return LoopCheck {
                allowed: false,
                status: "LOOP_DETECTED".into(),
                repeat_count: next,
                read_count: self.read_count + 1,
                message: format!("File reads exceeded max_reads={}.", self.max_reads),
            };
        }

        self.counts.insert(key, next);
        if tool == "read_lines" {
            self.read_count += 1;
        }
        LoopCheck {
            allowed: true,
            status: "OK".into(),
            repeat_count: next,
            read_count: self.read_count,
            message: "Allowed.".into(),
        }
    }
}
