use serde::{Deserialize, Serialize};

use crate::token_budgeter::estimate_tokens;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KvSlot {
    pub id: String,
    pub label: String,
    pub content: String,
    pub tokens: usize,
    pub pinned: bool,
}

/// KV-cache manager enforcing hard token cap while never evicting pinned system slots.
pub struct KvCacheManager {
    max_tokens: usize,
    slots: Vec<KvSlot>,
    pub evicted_count: usize,
}

impl KvCacheManager {
    pub fn new(max_tokens: usize) -> Self {
        Self {
            max_tokens: max_tokens.max(256),
            slots: Vec::new(),
            evicted_count: 0,
        }
    }

    pub fn set_cap(&mut self, max_tokens: usize) {
        self.max_tokens = max_tokens.max(256);
        self.evict_oldest_turns();
    }

    pub fn used_tokens(&self) -> usize {
        self.slots.iter().map(|s| s.tokens).sum()
    }

    pub fn pin_system(&mut self, id: &str, label: &str, content: &str) {
        let tokens = estimate_tokens(content);
        self.slots.retain(|s| s.id != id);
        self.slots.insert(
            0,
            KvSlot {
                id: id.into(),
                label: label.into(),
                content: content.into(),
                tokens,
                pinned: true,
            },
        );
        self.evict_oldest_turns();
    }

    pub fn push_turn(&mut self, id: &str, label: &str, content: &str) {
        self.slots.push(KvSlot {
            id: id.into(),
            label: label.into(),
            content: content.into(),
            tokens: estimate_tokens(content),
            pinned: false,
        });
        self.evict_oldest_turns();
    }

    fn evict_oldest_turns(&mut self) {
        while self.used_tokens() > self.max_tokens {
            if let Some(pos) = self.slots.iter().position(|s| !s.pinned) {
                self.slots.remove(pos);
                self.evicted_count += 1;
            } else {
                break;
            }
        }
    }

    pub fn drop_and_zero(&mut self) -> usize {
        let count = self.slots.len();
        for slot in &mut self.slots {
            slot.content.clear();
            slot.tokens = 0;
        }
        self.slots.clear();
        count
    }
}
