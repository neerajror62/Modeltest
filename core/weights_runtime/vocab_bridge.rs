//! Signed-offline-manifest vocabulary bound to the existing whitespace tokenizer.
use crate::weight_loader::{verified_snapshot, MountError, WeightManifest};
use crate::{
    path_guard::PathGuard,
    tokenizer_engine::{TokenizerEngine, VocabFile},
};
use serde::Deserialize;
use std::{collections::HashSet, path::Path};

#[derive(Deserialize)]
struct VocabularyAsset {
    #[serde(flatten)]
    vocab: VocabFile,
    #[serde(default)]
    stop_ids: Vec<u32>,
}

pub struct LocalVocabulary {
    pub tokenizer: TokenizerEngine,
    pub stop_ids: Vec<u32>,
    pub resident_bytes: u64,
    pub path: std::path::PathBuf,
}

pub fn load_vocabulary(
    guard: &PathGuard,
    root: &Path,
    manifest: &WeightManifest,
) -> Result<LocalVocabulary, MountError> {
    let (path, bytes) = verified_snapshot(guard, root, &manifest.vocabulary, 16 * 1024 * 1024)?;
    let file: VocabularyAsset =
        serde_json::from_slice(&bytes).map_err(|_| MountError::InvalidFormat)?;
    let special = &file.vocab.special_tokens;
    let ids = [
        special.bos_id,
        special.eos_id,
        special.pad_id,
        special.unk_id,
    ];
    let n = file.vocab.tokens.len();
    if n != manifest.vocab_size
        || !matches!(file.vocab.schema_version.as_str(), "1" | "1.0.0")
        || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        || ids.iter().any(|&id| id as usize >= n)
        || file.stop_ids.len() > 128
        || file
            .stop_ids
            .iter()
            .any(|&id| id as usize >= n || id == special.bos_id || id == special.pad_id)
        || file
            .vocab
            .tokens
            .iter()
            .any(|token| token.is_empty() || token.len() > 4096 || token.contains('\0'))
        || file.vocab.tokens.iter().collect::<HashSet<_>>().len() != n
    {
        return Err(MountError::InvalidFormat);
    }
    let mut stop_ids = file.stop_ids;
    stop_ids.sort_unstable();
    stop_ids.dedup();
    Ok(LocalVocabulary {
        tokenizer: TokenizerEngine::from_vocab(file.vocab)
            .map_err(|_| MountError::InvalidFormat)?,
        stop_ids,
        path,
        resident_bytes: manifest
            .vocabulary
            .byte_len
            .saturating_mul(5)
            .saturating_add(n as u64 * 96),
    })
}
