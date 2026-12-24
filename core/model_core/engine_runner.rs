//! Phase 20 — Single bounded generation pass orchestrator:
//! `tokenizer_engine` -> `transformer_block` -> `sampling_engine`,
//! honoring `Pause`, `Shutdown`, cancellation, `Max RAM`, and `PathGuard`.

use crate::path_guard::PathGuard;
use crate::sampling_engine::{sample_next_token, SamplingConfig, SeededRng};
use crate::tensor_layout::{is_weights_meta_path, validate_layout_budget, ModelTensorLayout};
use crate::tokenizer_engine::TokenizerEngine;
use crate::transformer_block::{
    run_transformer_block, FrozenBlockWeights, ScratchBuffers, TransformerBlockConfig,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunnerControlSignal {
    Continue,
    Pause,
    Shutdown,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GenerationStopReason {
    EosToken,
    MaxNewTokens,
    Paused,
    Shutdown,
    Cancelled,
    RamBudgetExceeded,
    TokenBudgetExceeded,
    PathBlocked,
    InvalidState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerationResult {
    pub ok: bool,
    pub text: String,
    pub generated_count: usize,
    pub stop_reason: GenerationStopReason,
    /// Short plain-language UI notice (no tensor addresses, hashes, or backend logs).
    pub user_notice: String,
}

fn stop_result(
    text: String,
    generated_count: usize,
    reason: GenerationStopReason,
    ok: bool,
    notice: &str,
) -> GenerationResult {
    GenerationResult {
        ok,
        text,
        generated_count,
        stop_reason: reason,
        user_notice: notice.to_string(),
    }
}

/// Runs one bounded generation pass with frozen weights and reusable scratch buffers.
/// Checks `poll_control` before every generated step to honor `Pause`, `Shutdown`, and `Cancel`.
pub fn run_generation_pass<F>(
    guard: &PathGuard,
    layout: &ModelTensorLayout,
    tokenizer: &TokenizerEngine,
    block_weights: &FrozenBlockWeights<'_>,
    lm_head_proj: &[f32],
    prompt: &str,
    max_prompt_tokens: usize,
    max_ram_mb: u32,
    sampling: &SamplingConfig,
    weights_path: &str,
    mut poll_control: F,
) -> GenerationResult
where
    F: FnMut() -> RunnerControlSignal,
{
    // Guard against blocked paths or unapproved access to weights_meta.
    if is_weights_meta_path(weights_path) || !guard.check_path(weights_path).allowed {
        return stop_result(
            String::new(),
            0,
            GenerationStopReason::PathBlocked,
            false,
            "Generation blocked because the model path is not permitted.",
        );
    }

    let h = layout.hidden_dim;
    let f = layout.ffn_dim;
    let vocab_size = tokenizer.vocab_size();
    let scratch_reserve_mb = ((h + f) * 8 / (1024 * 1024)).max(1) as u32;

    if validate_layout_budget(layout, max_ram_mb, scratch_reserve_mb).is_err() {
        return stop_result(
            String::new(),
            0,
            GenerationStopReason::RamBudgetExceeded,
            false,
            "Model cannot start within the configured Max RAM limit.",
        );
    }

    if lm_head_proj.len() != vocab_size * h {
        return stop_result(
            String::new(),
            0,
            GenerationStopReason::InvalidState,
            false,
            "Model output projection dimensions do not match vocabulary size.",
        );
    }

    let mut token_ids = match tokenizer.encode(prompt, max_prompt_tokens, true) {
        Ok(ids) => ids,
        Err(_) => {
            return stop_result(
                String::new(),
                0,
                GenerationStopReason::TokenBudgetExceeded,
                false,
                "Prompt exceeds the allowed token budget.",
            );
        }
    };

    let mut scratch = ScratchBuffers::allocate(h, f);
    let mut state = vec![0.0f32; h];
    let mut next_state = vec![0.0f32; h];
    let mut logits = vec![0.0f32; vocab_size];
    let mut generated = Vec::new();
    let mut rng = SeededRng::new(sampling.seed);

    let block_cfg = TransformerBlockConfig {
        hidden_dim: h,
        ffn_dim: f,
        rms_eps: 1.0e-5,
    };

    // Deterministic bounded seed embedding from prompt token IDs.
    let inv_norm = 1.0 / (h as f32).sqrt();
    for (idx, val) in state.iter_mut().enumerate() {
        let last_tok = token_ids.last().copied().unwrap_or(0) as usize;
        *val = (((last_tok + idx) % 17) as f32 - 8.0) * 0.05 * inv_norm;
    }

    let mut stop_reason = GenerationStopReason::MaxNewTokens;
    for _step in 0..sampling.max_new_tokens {
        match poll_control() {
            RunnerControlSignal::Continue => {}
            RunnerControlSignal::Pause => {
                stop_reason = GenerationStopReason::Paused;
                break;
            }
            RunnerControlSignal::Shutdown => {
                scratch.zero_all();
                stop_reason = GenerationStopReason::Shutdown;
                break;
            }
            RunnerControlSignal::Cancel => {
                scratch.zero_all();
                stop_reason = GenerationStopReason::Cancelled;
                break;
            }
        }

        if run_transformer_block(&block_cfg, block_weights, &state, &mut scratch, &mut next_state)
            .is_err()
        {
            scratch.zero_all();
            return stop_result(
                String::new(),
                generated.len(),
                GenerationStopReason::InvalidState,
                false,
                "Generation stopped because a layer step failed.",
            );
        }
        state.copy_from_slice(&next_state);

        // Project hidden state to vocabulary logits.
        for v in 0..vocab_size {
            let row = &lm_head_proj[v * h..(v + 1) * h];
            logits[v] = row.iter().zip(state.iter()).map(|(&w, &x)| w * x).sum();
        }

        let step = match sample_next_token(&logits, &token_ids, sampling, &mut rng) {
            Ok(s) => s,
            Err(_) => {
                scratch.zero_all();
                return stop_result(
                    String::new(),
                    generated.len(),
                    GenerationStopReason::InvalidState,
                    false,
                    "Generation stopped during token selection.",
                );
            }
        };

        token_ids.push(step.token_id);
        generated.push(step.token_id);

        // Seed next step slightly with chosen token for deterministic progression.
        state[0] += ((step.token_id % 13) as f32 - 6.0) * 0.01;

        if step.is_stop || step.token_id == tokenizer.special_tokens().eos_id {
            stop_reason = GenerationStopReason::EosToken;
            break;
        }
    }

    scratch.zero_all();

    let decoded = tokenizer.decode(&generated).unwrap_or_default();
    let notice = match stop_reason {
        GenerationStopReason::EosToken | GenerationStopReason::MaxNewTokens => "Generation completed.",
        GenerationStopReason::Paused => "Generation paused safely.",
        GenerationStopReason::Shutdown => "Engine shut down and temporary memory cleared.",
        GenerationStopReason::Cancelled => "Generation cancelled.",
        _ => "Generation stopped.",
    };

    stop_result(decoded, generated.len(), stop_reason, true, notice)
}
