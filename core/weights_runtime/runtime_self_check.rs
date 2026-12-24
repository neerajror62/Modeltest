//! Readiness shared by the embedded host and offline verification. No sensitive metadata leaves this API.
use crate::{lang_rulebook::LanguageRulebook, path_guard::PathGuard};
use crate::{
    vocab_bridge::{load_vocabulary, LocalVocabulary},
    weight_loader::{mount_weights, read_manifest, FrozenWeights, MountError},
};
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Serialize)]
pub struct Readiness {
    pub weights_loaded: bool,
    pub vocab_ready: bool,
    pub rulebooks_present: bool,
    pub ram_budget_ok: bool,
    pub ready: bool,
    pub message: &'static str,
}

pub struct EmbeddedRuntime {
    pub weights: FrozenWeights,
    pub vocab: LocalVocabulary,
    pub context_tokens: usize,
    pub required_bytes: u64,
}

impl EmbeddedRuntime {
    pub fn mount(guard: &PathGuard, root: &Path, cap_mb: u32) -> Result<Self, MountError> {
        let manifest = read_manifest(guard, root)?;
        let cap = u64::from(cap_mb) * 1024 * 1024;
        let required_bytes = manifest
            .required_bytes()?
            .checked_add(manifest.vocab_size as u64 * 96)
            .ok_or(MountError::RamLimit)?;
        if required_bytes > cap {
            return Err(MountError::RamLimit);
        }
        let weights = mount_weights(guard, root, &manifest, cap)?;
        let vocab = load_vocabulary(guard, root, &manifest)?;
        Ok(Self {
            weights,
            vocab,
            context_tokens: manifest.context_tokens,
            required_bytes,
        })
    }

    pub fn used_mb(&self) -> u32 {
        (self.weights.layout().total_weight_bytes().unwrap_or(0) + self.vocab.resident_bytes)
            .div_ceil(1024 * 1024)
            .min(u64::from(u32::MAX)) as u32
    }

    /// The runner accounts for frozen weights itself; only reserve tokenizer
    /// memory here to avoid double-counting the frozen buffers.
    pub fn inference_ram_mb(&self, max_ram_mb: u32) -> u32 {
        max_ram_mb.saturating_sub(self.vocab.resident_bytes.div_ceil(1024 * 1024) as u32)
    }
}

pub fn readiness_check(
    guard: &PathGuard,
    runtime: Option<&EmbeddedRuntime>,
    lang: &str,
    cap_mb: u32,
    last_error: Option<MountError>,
) -> Readiness {
    let weights_loaded = runtime.is_some_and(|model| {
        guard
            .check_path(&model.weights.path().to_string_lossy())
            .allowed
    });
    let vocab_ready = runtime.is_some_and(|model| {
        model.vocab.tokenizer.vocab_size() >= 4
            && guard
                .check_path(&model.vocab.path.to_string_lossy())
                .allowed
    });
    let rulebooks_present =
        LanguageRulebook::load(guard, lang).is_ok_and(|book| !book.sections.is_empty());
    let ram_budget_ok =
        runtime.is_some_and(|model| model.required_bytes <= u64::from(cap_mb) * 1024 * 1024);
    let ready = weights_loaded && vocab_ready && rulebooks_present && ram_budget_ok;
    let message = if ready {
        "The local model is ready."
    } else if let Some(error) = last_error {
        error.notice()
    } else if !weights_loaded {
        "Turn on the engine to load the local model."
    } else if !rulebooks_present {
        "No local rulebook is available for this workspace language."
    } else if !ram_budget_ok {
        MountError::RamLimit.notice()
    } else {
        MountError::InvalidFormat.notice()
    };
    Readiness {
        weights_loaded,
        vocab_ready,
        rulebooks_present,
        ram_budget_ok,
        ready,
        message,
    }
}
