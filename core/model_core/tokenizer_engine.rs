//! Phase 20 — Local vocabulary/special-token loader, deterministic encode/decode,
//! and hard token-budget guards.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpecialTokens {
    pub bos_id: u32,
    pub eos_id: u32,
    pub pad_id: u32,
    pub unk_id: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VocabFile {
    pub schema_version: String,
    pub special_tokens: SpecialTokens,
    pub tokens: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenizerError {
    IoError(String),
    InvalidVocab(String),
    BudgetExceeded,
    TokenOutOfRange,
}

#[derive(Debug, Clone)]
pub struct TokenizerEngine {
    id_to_token: Vec<String>,
    token_to_id: HashMap<String, u32>,
    special: SpecialTokens,
}

impl TokenizerEngine {
    pub fn from_vocab(vocab: VocabFile) -> Result<Self, TokenizerError> {
        if vocab.tokens.is_empty() {
            return Err(TokenizerError::InvalidVocab("Vocabulary cannot be empty.".into()));
        }
        let max_id = vocab.tokens.len() as u32;
        for id in [
            vocab.special_tokens.bos_id,
            vocab.special_tokens.eos_id,
            vocab.special_tokens.pad_id,
            vocab.special_tokens.unk_id,
        ] {
            if id >= max_id {
                return Err(TokenizerError::InvalidVocab(
                    "Special token ID exceeds vocabulary size.".into(),
                ));
            }
        }

        let mut token_to_id = HashMap::with_capacity(vocab.tokens.len());
        for (idx, tok) in vocab.tokens.iter().enumerate() {
            token_to_id.entry(tok.clone()).or_insert(idx as u32);
        }

        Ok(Self {
            id_to_token: vocab.tokens,
            token_to_id,
            special: vocab.special_tokens,
        })
    }

    pub fn load_from_json_file(path: &Path) -> Result<Self, TokenizerError> {
        let raw = fs::read_to_string(path).map_err(|e| TokenizerError::IoError(e.to_string()))?;
        let vocab: VocabFile =
            serde_json::from_str(&raw).map_err(|e| TokenizerError::InvalidVocab(e.to_string()))?;
        Self::from_vocab(vocab)
    }

    pub fn vocab_size(&self) -> usize {
        self.id_to_token.len()
    }

    pub fn special_tokens(&self) -> &SpecialTokens {
        &self.special
    }

    /// Deterministically encodes text into token IDs while enforcing a hard `max_tokens` ceiling.
    pub fn encode(&self, text: &str, max_tokens: usize, add_bos: bool) -> Result<Vec<u32>, TokenizerError> {
        if max_tokens == 0 {
            return Err(TokenizerError::BudgetExceeded);
        }

        let mut out = Vec::new();
        if add_bos {
            out.push(self.special.bos_id);
        }

        for word in text.split_whitespace() {
            if out.len() >= max_tokens {
                return Err(TokenizerError::BudgetExceeded);
            }
            if let Some(&id) = self.token_to_id.get(word) {
                out.push(id);
            } else {
                // Deterministic longest-prefix fallback before falling back to UNK.
                let lower = word.to_ascii_lowercase();
                if let Some(&id) = self.token_to_id.get(&lower) {
                    out.push(id);
                } else {
                    out.push(self.special.unk_id);
                }
            }
        }

        Ok(out)
    }

    /// Borrow a decoded token piece for the allocation-free chunk path.
    pub(crate) fn decoded_piece(&self, id: u32) -> Option<&str> {
        if id == self.special.eos_id || id == self.special.pad_id || id == self.special.bos_id {
            return Some("");
        }
        self.id_to_token.get(id as usize).map(String::as_str)
    }

    /// Decodes token IDs back to text, skipping `pad` and stopping at `eos`.
    pub fn decode(&self, ids: &[u32]) -> Result<String, TokenizerError> {
        let mut parts = Vec::new();
        for &id in ids {
            if id == self.special.eos_id {
                break;
            }
            if id == self.special.pad_id || id == self.special.bos_id {
                continue;
            }
            let tok = self
                .id_to_token
                .get(id as usize)
                .ok_or(TokenizerError::TokenOutOfRange)?;
            parts.push(tok.as_str());
        }
        Ok(parts.join(" "))
    }
}
