//! Incremental verification for typed batch envelopes and fenced code, with fixed storage.
pub const DEFAULT_CHUNK_TOKENS: usize = 32;
pub const MAX_CHUNK_TOKENS: usize = 128;
pub const MAX_RETRIES: usize = 3;
pub const BATCH_OPEN: &str = "<batch_edit>";
pub const BATCH_CLOSE: &str = "</batch_edit>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkError {
    Syntax,
    Marker,
    Repetition,
    Capacity,
}

use crate::grammar_guard::{GrammarError, GrammarGuard, GrammarPolicy};

#[derive(Clone, Copy)]
struct State {
    grammar: GrammarGuard,
    recent: [u32; 24],
    seen: usize,
}
impl State {
    fn feed(&mut self, id: u32, piece: &str) -> Result<(), ChunkError> {
        self.recent[self.seen % 24] = id;
        self.seen += 1;
        if self.seen >= 24
            && (1..=4).any(|period| {
                (period..24).all(|i| {
                    self.recent[(self.seen + i) % 24] == self.recent[(self.seen + i - period) % 24]
                })
            })
        {
            return Err(ChunkError::Repetition);
        }
        self.grammar.advance(piece).map_err(|err| match err {
            GrammarError::Fence | GrammarError::Header | GrammarError::Language => {
                ChunkError::Marker
            }
            GrammarError::Depth => ChunkError::Capacity,
            _ => ChunkError::Syntax,
        })
    }
}

#[derive(Clone)]
pub struct ChunkGate {
    state: State,
    tokens: [u32; MAX_CHUNK_TOKENS],
    size: usize,
    len: usize,
    failures: usize,
}
impl ChunkGate {
    pub fn new(size: usize) -> Self {
        Self::with_policy(size, GrammarPolicy::default())
    }

    pub fn with_policy(size: usize, policy: GrammarPolicy) -> Self {
        Self {
            state: State {
                grammar: GrammarGuard::new(policy),
                recent: [0; 24],
                seen: 0,
            },
            tokens: [0; MAX_CHUNK_TOKENS],
            size: size.clamp(1, MAX_CHUNK_TOKENS),
            len: 0,
            failures: 0,
        }
    }

    pub fn push(&mut self, token: u32) -> Result<(), ChunkError> {
        if self.len >= self.size {
            return Err(ChunkError::Capacity);
        }
        self.tokens[self.len] = token;
        self.len += 1;
        Ok(())
    }
    pub fn is_full(&self) -> bool {
        self.len == self.size
    }
    pub fn has_complete_output(&self) -> bool {
        self.state.grammar.can_finish()
    }
    pub fn grammar(&self) -> GrammarGuard {
        self.state.grammar
    }

    pub fn can_retry(&self) -> bool {
        self.failures <= MAX_RETRIES
    }

    /// Commit parser state only if the whole draft chunk is valid.
    pub fn verify<'a>(
        &mut self,
        final_chunk: bool,
        mut piece: impl FnMut(u32) -> Option<&'a str>,
    ) -> Result<&[u32], ChunkError> {
        let mut next = self.state;
        let parsed = (|| {
            for &id in &self.tokens[..self.len] {
                let value = piece(id).ok_or(ChunkError::Syntax)?;
                if !value.is_empty() {
                    next.feed(id, value)?;
                }
            }
            if final_chunk && !next.grammar.can_finish() {
                return Err(ChunkError::Syntax);
            }
            Ok(())
        })();
        let len = std::mem::take(&mut self.len);
        if let Err(err) = parsed {
            self.failures += 1;
            return Err(err);
        }
        self.state = next;
        Ok(&self.tokens[..len])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn carries_syntax_across_chunks_and_discards_only_failed_draft() {
        let pieces = [
            BATCH_OPEN,
            "{",
            "\"array\":",
            "[",
            "}",
            "1",
            "]}",
            BATCH_CLOSE,
        ];
        let get = |id: u32| pieces.get(id as usize).copied();
        let mut gate = ChunkGate::new(4);
        for id in 0..4 {
            gate.push(id).unwrap();
        }
        assert!(gate.verify(false, get).is_ok());
        gate.push(4).unwrap();
        assert_eq!(gate.verify(false, get), Err(ChunkError::Syntax));
        for id in 5..8 {
            gate.push(id).unwrap();
        }
        assert!(gate.verify(true, get).is_ok());
        assert!(gate.has_complete_output());
    }
}
