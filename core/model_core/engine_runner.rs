//! Bounded, cooperatively controlled generation with verified draft spans.
//! `tokenizer_engine` -> `transformer_block` -> `sampling_engine`,
//! honoring `Pause`, `Shutdown`, cancellation, `Max RAM`, and `PathGuard`.

use crate::attention_planner::{AttentionPlan, AttentionRequest, LayerAttention};
use crate::chunk_gate::{ChunkGate, DEFAULT_CHUNK_TOKENS};
use crate::fusion_kernels::project;
use crate::fusion_kernels::{Activation, NormActivation};
use crate::grammar_guard::GrammarPolicy;
use crate::path_guard::PathGuard;
use crate::sampling_engine::{sample_masked, GrammarMask, SamplingConfig, SeededRng};
use crate::speculative_verifier::{
    DraftSpan, SpeculativeVerifier, TokenEvidence, VerifierConfig, VerifyVerdict, MAX_DRAFT_TOKENS,
};
use crate::stream_decoder::StreamDecoder;
use crate::tensor_layout::{
    is_weights_meta_path, validate_inference_layout, LayoutError, MemoryTier, ModelTensorLayout,
    RamBudget,
};
use crate::tokenizer_engine::TokenizerEngine;
use crate::transformer_block::{
    run_planned_transformer_block, ForwardStep, FrozenBlockWeights, ScratchBuffers,
    TransformerBlockConfig,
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
    DraftRejected,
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
    poll_control: F,
) -> GenerationResult
where
    F: FnMut() -> RunnerControlSignal,
{
    run_generation_with_chunk_size(
        guard,
        layout,
        tokenizer,
        block_weights,
        lm_head_proj,
        prompt,
        max_prompt_tokens,
        max_ram_mb,
        sampling,
        weights_path,
        DEFAULT_CHUNK_TOKENS,
        poll_control,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_generation_with_chunk_size<F>(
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
    chunk_tokens: usize,
    poll_control: F,
) -> GenerationResult
where
    F: FnMut() -> RunnerControlSignal,
{
    run_generation_with_options(
        guard,
        layout,
        tokenizer,
        block_weights,
        lm_head_proj,
        prompt,
        max_prompt_tokens,
        max_ram_mb,
        sampling,
        weights_path,
        InferenceOptions {
            chunk_tokens,
            ..Default::default()
        },
        poll_control,
    )
}

#[derive(Clone, Copy)]
pub struct InferenceOptions<'a> {
    pub chunk_tokens: usize,
    pub verifier: VerifierConfig,
    pub grammar: GrammarPolicy,
    pub attention_window: usize,
    pub kv_heads: Option<usize>,
    /// Already validated workspace header supplied by the trusted host.
    pub active_file_header: Option<&'a str>,
    /// Number of leading tokenizer positions reserved by the batch scope.
    pub pinned_prefix_tokens: usize,
    /// Optional live Max RAM ceiling sampled at span boundaries.
    pub current_ram_mb: Option<&'a dyn Fn() -> u32>,
}

impl Default for InferenceOptions<'_> {
    fn default() -> Self {
        Self {
            chunk_tokens: DEFAULT_CHUNK_TOKENS,
            verifier: VerifierConfig::default(),
            grammar: GrammarPolicy::default(),
            attention_window: 256,
            kv_heads: None,
            active_file_header: None,
            pinned_prefix_tokens: 0,
            current_ram_mb: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_generation_with_options(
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
    options: InferenceOptions<'_>,
    mut poll_control: impl FnMut() -> RunnerControlSignal,
) -> GenerationResult {
    const MAX_TOKENS: usize = 8192;
    const MAX_OUTPUT_BYTES: usize = 512 * 1024;
    let max_new_tokens = sampling.max_new_tokens.min(MAX_TOKENS);
    let max_prompt_tokens = max_prompt_tokens.min(MAX_TOKENS);
    let brief = |reason: GenerationStopReason| generation_end(String::new(), 0, reason);
    if let Some(reason) = control_stop(poll_control()) {
        return generation_end(String::new(), 0, reason);
    }
    let weights = guard.check_path(weights_path);
    if !weights.allowed
        || is_weights_meta_path(weights_path)
        || is_weights_meta_path(&weights.canonical_path)
    {
        return brief(GenerationStopReason::PathBlocked);
    }
    let max_ram = || {
        options
            .current_ram_mb
            .map_or(max_ram_mb, |read| read().min(max_ram_mb))
    };
    let initial_cap = max_ram();
    let mut observed_cap = initial_cap;
    if let Err(err) = validate_inference_layout(layout, initial_cap) {
        return brief(if err == LayoutError::RamBudgetExceeded {
            GenerationStopReason::RamBudgetExceeded
        } else {
            GenerationStopReason::InvalidState
        });
    }

    let h = layout.hidden_dim;
    let f = layout.ffn_dim;
    let vocab = tokenizer.vocab_size();
    if vocab == 0 || h.checked_mul(vocab) != Some(lm_head_proj.len()) {
        return brief(GenerationStopReason::InvalidState);
    }
    let chunk_size = options
        .chunk_tokens
        .clamp(1, crate::chunk_gate::MAX_CHUNK_TOKENS);
    let mut config = options.verifier;
    config.max_draft_tokens = config
        .max_draft_tokens
        .clamp(1, chunk_size.min(MAX_DRAFT_TOKENS));
    let mut verifier = SpeculativeVerifier::new(config);
    let Some(weight_bytes) = block_weights
        .resident_bytes()
        .and_then(|n| {
            u64::try_from(lm_head_proj.len())
                .ok()?
                .checked_mul(4)?
                .checked_add(n)
        })
        .and_then(|n| Some(n.max(layout.total_weight_bytes()?)))
    else {
        return brief(GenerationStopReason::RamBudgetExceeded);
    };
    let Some(scratch_bytes) = h
        .checked_mul(5 + config.max_draft_tokens)
        .and_then(|n| n.checked_add(f.checked_mul(2)?))
        .and_then(|n| n.checked_add(vocab.checked_mul(4)?))
        .and_then(|n| n.checked_mul(size_of::<f32>()))
        .and_then(|n| {
            n.checked_add(MAX_OUTPUT_BYTES + (3 * max_prompt_tokens + max_new_tokens) * 4)
        })
        .and_then(|n| n.checked_add(16 * 1024)) // fixed buffers, counters and bounded header metadata
        .and_then(|n| u64::try_from(n).ok())
    else {
        return brief(GenerationStopReason::RamBudgetExceeded);
    };
    let headroom = |cap| -> Option<u64> {
        let mut budget = RamBudget::from_mib(cap);
        budget
            .reserve_bytes(MemoryTier::FrozenRom, weight_bytes)
            .ok()?;
        budget
            .reserve_bytes(MemoryTier::ScratchArena, scratch_bytes)
            .ok()?;
        Some(budget.available())
    };
    let Some(available) = headroom(initial_cap) else {
        return brief(GenerationStopReason::RamBudgetExceeded);
    };

    let header = options.active_file_header.unwrap_or("");
    if header.len() > 512 || header.chars().any(char::is_control) {
        return brief(GenerationStopReason::InvalidState);
    }
    let header_count = header.split_whitespace().count();
    let mut token_ids = Vec::with_capacity(max_prompt_tokens + max_new_tokens);
    let prompt_words = prompt.split_whitespace().count();
    if 1 + header_count + prompt_words > max_prompt_tokens {
        return brief(GenerationStopReason::TokenBudgetExceeded);
    }
    // The tokenizer has a legacy allocating interface. Its temporary prompt
    // vectors are covered by the token budget and freed before inference.
    let Ok(mut head) = tokenizer.encode(header, max_prompt_tokens, true) else {
        return brief(GenerationStopReason::TokenBudgetExceeded);
    };
    let Ok(mut body) = tokenizer.encode(prompt, max_prompt_tokens, false) else {
        return brief(GenerationStopReason::TokenBudgetExceeded);
    };
    token_ids.append(&mut head);
    token_ids.append(&mut body);
    drop((head, body));
    let prompt_len = token_ids.len();
    let pins = 1usize
        .saturating_add(header_count)
        .saturating_add(options.pinned_prefix_tokens)
        .min(prompt_len);
    let heads = layout.num_heads;
    let kv_heads = options.kv_heads.unwrap_or_else(|| {
        [4, 3, 2]
            .into_iter()
            .find(|g| heads % g == 0)
            .map_or(heads, |g| heads / g)
    });
    let request = AttentionRequest {
        layer_count: layout.num_layers,
        query_heads: heads,
        kv_heads,
        head_width: h / heads,
        window: options.attention_window.clamp(1, 4096),
        pinned_anchors: pins,
    };
    let Ok(plan) = AttentionPlan::build(request, available) else {
        return brief(GenerationStopReason::InvalidState);
    };
    let Ok(mut cache) = LayerAttention::new(plan, 0) else {
        return brief(GenerationStopReason::RamBudgetExceeded);
    };

    let mut scratch = ScratchBuffers::allocate(h, f);
    let mut state = vec![0.0f32; h];
    let mut checkpoints = vec![0.0f32; config.max_draft_tokens * h];
    let mut target_logits = vec![0.0f32; vocab];
    let mut draft_logits = vec![0.0f32; vocab];
    let mut sampler = Vec::with_capacity(vocab);
    let mut gate = ChunkGate::with_policy(chunk_size, options.grammar);
    let mut decoder = StreamDecoder::new(Vec::new());
    let mut decoded = String::with_capacity(MAX_OUTPUT_BYTES);
    let mut rng = SeededRng::new(sampling.seed);
    let mut draft_rng = SeededRng::new(sampling.seed ^ 0xA076_1D64_78BD_642F);
    let lookup = |id| {
        let special = tokenizer.special_tokens();
        if id == special.bos_id || id == special.pad_id {
            return None;
        }
        tokenizer.decoded_piece(id)
    };
    let eos = tokenizer.special_tokens().eos_id;
    let normal = NormActivation {
        epsilon: 1.0e-5,
        activation: Activation::Identity,
    };
    let block = TransformerBlockConfig {
        hidden_dim: h,
        ffn_dim: f,
        rms_eps: normal.epsilon,
    };

    seed_pins(&mut cache, &token_ids[..pins], &mut state);
    let context_seed = token_ids.iter().fold(0u64, |state, &id| {
        state
            .rotate_left(7)
            .wrapping_mul(0x9E37_79B9)
            .wrapping_add(u64::from(id) + 1)
    });
    seed_activation(&mut state, context_seed);
    let mut warm = false;
    let mut last_safe = (0, 0);
    let mut rejected = 0;
    let mut excluded = None;
    let mut stop_reason = GenerationStopReason::MaxNewTokens;

    'generation: while token_ids.len() - prompt_len < max_new_tokens {
        if let Some(reason) = control_stop(poll_control()) {
            stop_reason = reason;
            break;
        }
        let started = std::time::Instant::now();
        observed_cap = observed_cap.min(max_ram());
        let Some(now) = headroom(observed_cap) else {
            stop_reason = GenerationStopReason::RamBudgetExceeded;
            break;
        };
        let Ok(next_plan) = AttentionPlan::build(request, now) else {
            stop_reason = GenerationStopReason::InvalidState;
            break;
        };
        if next_plan.active_slots(0) < cache.plan().active_slots(0) {
            // Release the larger arena before allocating the smaller one.
            cache.reset_and_wipe();
            drop(cache);
            match LayerAttention::new(next_plan, 0) {
                Ok(mut next) => {
                    seed_pins(&mut next, &token_ids[..pins], &mut checkpoints[..h]);
                    cache = next;
                    warm = false;
                }
                Err(_) => {
                    scratch.zero_all();
                    state.fill(0.0);
                    checkpoints.fill(0.0);
                    draft_logits.fill(0.0);
                    target_logits.fill(0.0);
                    return brief(GenerationStopReason::RamBudgetExceeded);
                }
            }
        }
        let using_draft = warm && !verifier.is_fallback() && excluded.is_none();
        let limit = if using_draft {
            verifier.draft_limit()
        } else {
            1
        };
        let committed = token_ids.len();
        let mut trial = gate.grammar();
        let mut span = DraftSpan::default();
        let mut final_span = false;
        let mut stopped = false;
        for i in 0..limit.min(max_new_tokens - (committed - prompt_len)) {
            if let Some(reason) = control_stop(poll_control()) {
                stop_reason = reason;
                break 'generation;
            }
            let at_end = token_ids.len() - prompt_len + 1 == max_new_tokens;
            let (pending, free) = checkpoints.split_at_mut(i * h);
            let input = if i == 0 {
                &state
            } else {
                &pending[(i - 1) * h..i * h]
            };
            let output = &mut free[..h];
            if run_planned_transformer_block(
                &ForwardStep {
                    config: &block,
                    attention: &cache,
                    pending_states: pending,
                    norm: normal,
                },
                block_weights,
                input,
                &mut scratch,
                output,
            )
            .is_err()
                || project(lm_head_proj, output, &mut target_logits).is_err()
            {
                stop_reason = GenerationStopReason::InvalidState;
                break 'generation;
            }
            let mask = GrammarMask {
                grammar: trial,
                token_piece: &lookup,
                eos_id: eos,
                stop_tokens: &sampling.stop_tokens,
                final_position: at_end,
                exclude: excluded,
            };
            let sampled = if using_draft {
                sample_masked(
                    &draft_logits,
                    &token_ids,
                    sampling,
                    &mut draft_rng,
                    &mut sampler,
                    Some(&mask),
                )
            } else {
                sample_masked(
                    &target_logits,
                    &token_ids,
                    sampling,
                    &mut rng,
                    &mut sampler,
                    Some(&mask),
                )
            };
            let Ok(step) = sampled else {
                break;
            };
            let evidence = if using_draft {
                TokenEvidence::from_logits(&target_logits, step.token_id, |id| mask.allows(id))
            } else {
                TokenEvidence::FALLBACK
            };
            if span.push(step.token_id, evidence).is_err() {
                stop_reason = GenerationStopReason::InvalidState;
                break 'generation;
            }
            // A failed proposal is the end of this provisional span. No KV
            // entries or rendered text have been committed yet.
            if using_draft && !verifier.accepts_evidence(evidence) {
                break;
            }
            if trial
                .advance(lookup(step.token_id).unwrap_or_default())
                .is_err()
            {
                break;
            }
            output[0] += ((step.token_id % 13) as f32 - 6.0) * 0.01;
            token_ids.push(step.token_id);
            stopped = step.is_stop || step.token_id == eos;
            final_span = stopped || at_end;
            if final_span {
                break;
            }
        }
        token_ids.truncate(committed);
        if let Some(reason) = control_stop(poll_control()) {
            stop_reason = reason;
            break;
        }
        observed_cap = observed_cap.min(max_ram());
        let now = headroom(observed_cap);
        if now.is_none() {
            stop_reason = GenerationStopReason::RamBudgetExceeded;
            break;
        }
        use crate::tensor_layout::RamAccounted;
        if cache
            .plan()
            .resident_bytes()
            .is_ok_and(|bytes| bytes > now.unwrap_or(0))
        {
            continue;
        }

        let (accepted, retried) = match verifier.verify(&span, &mut gate, final_span, lookup) {
            VerifyVerdict::Accepted => (span.tokens().len(), false),
            VerifyVerdict::TrimmedAt(n) => (n, true),
            VerifyVerdict::Rejected(_) => (0, true),
        };
        warm = accepted > 0 && !retried;
        if warm {
            draft_logits.copy_from_slice(&target_logits);
        }
        let mut evictions = 0;
        if accepted == 0 {
            rejected += 1;
            // Do not retry the exact same invalid one-token fallback.
            excluded = if using_draft {
                None
            } else {
                span.tokens().first().copied()
            };
            telemetry(started, 1, 0);
            if rejected > crate::chunk_gate::MAX_RETRIES {
                stop_reason = GenerationStopReason::DraftRejected;
                break;
            }
            continue;
        }
        rejected = 0;
        excluded = None;
        let verified = &span.tokens()[..accepted];
        if decoder
            .append_verified(tokenizer, verified, &mut decoded)
            .is_err()
        {
            stop_reason = GenerationStopReason::DraftRejected;
            break;
        }
        token_ids.extend_from_slice(verified);
        for checkpoint in checkpoints[..accepted * h].chunks_exact(h) {
            match cache.remember(checkpoint, false) {
                Ok(evicted) => evictions += usize::from(evicted),
                Err(_) => {
                    stop_reason = GenerationStopReason::InvalidState;
                    break 'generation;
                }
            }
        }
        state.copy_from_slice(&checkpoints[(accepted - 1) * h..accepted * h]);
        if gate.has_complete_output() {
            last_safe = (decoded.len(), token_ids.len() - prompt_len);
        }
        telemetry(started, usize::from(retried), evictions);
        if stopped && accepted == span.tokens().len() {
            stop_reason = GenerationStopReason::EosToken;
            break;
        }
        std::thread::yield_now();
    }

    cache.reset_and_wipe();
    scratch.zero_all();
    state.fill(0.0);
    checkpoints.fill(0.0);
    target_logits.fill(0.0);
    draft_logits.fill(0.0);
    token_ids.fill(0);
    decoded.truncate(last_safe.0);
    generation_end(decoded, last_safe.1, stop_reason)
}

fn telemetry(started: std::time::Instant, retries: usize, evictions: usize) {
    crate::model_telemetry_sink::record(crate::model_telemetry_sink::SpanMetrics::redact(
        started.elapsed(),
        retries,
        evictions,
    ));
}

fn seed_activation(state: &mut [f32], seed: u64) {
    let scale = 0.05 / (state.len() as f32).sqrt();
    for (index, value) in state.iter_mut().enumerate() {
        let lane = seed.rotate_left((index % 64) as u32) % 17;
        *value = (((lane as usize + index % 17) % 17) as f32 - 8.0) * scale;
    }
}

fn seed_pins(cache: &mut LayerAttention, tokens: &[u32], temp: &mut [f32]) {
    for (i, &token) in tokens.iter().take(cache.plan().pinned_slots()).enumerate() {
        seed_activation(
            temp,
            u64::from(token)
                .wrapping_mul(0x9E37_79B9)
                .rotate_left((i % 64) as u32),
        );
        let _ = cache.remember(temp, true); // The budget and source width were checked at allocation.
    }
}

fn generation_notice(reason: &GenerationStopReason) -> &'static str {
    match reason {
        GenerationStopReason::EosToken | GenerationStopReason::MaxNewTokens => {
            "Generation completed."
        }
        GenerationStopReason::Paused => "Generation paused safely.",
        GenerationStopReason::Shutdown => "Engine shut down and temporary memory cleared.",
        GenerationStopReason::Cancelled => "Generation cancelled.",
        GenerationStopReason::DraftRejected => "The draft could not be verified.",
        GenerationStopReason::RamBudgetExceeded => {
            "Generation cannot continue within the configured Max RAM limit."
        }
        GenerationStopReason::PathBlocked => {
            "Generation blocked because the model path is not permitted."
        }
        GenerationStopReason::TokenBudgetExceeded => "Prompt exceeds the allowed token budget.",
        GenerationStopReason::InvalidState => {
            "Generation stopped because the model state is invalid."
        }
    }
}
fn generation_end(
    mut text: String,
    mut count: usize,
    reason: GenerationStopReason,
) -> GenerationResult {
    let ok = !matches!(
        reason,
        GenerationStopReason::DraftRejected
            | GenerationStopReason::InvalidState
            | GenerationStopReason::RamBudgetExceeded
            | GenerationStopReason::PathBlocked
            | GenerationStopReason::TokenBudgetExceeded
    );
    if matches!(
        reason,
        GenerationStopReason::Shutdown | GenerationStopReason::Cancelled
    ) {
        text.clear();
        count = 0;
    }
    let notice = generation_notice(&reason);
    stop_result(text, count, reason, ok, notice)
}

fn control_stop(control: RunnerControlSignal) -> Option<GenerationStopReason> {
    match control {
        RunnerControlSignal::Continue => None,
        RunnerControlSignal::Pause => Some(GenerationStopReason::Paused),
        RunnerControlSignal::Shutdown => Some(GenerationStopReason::Shutdown),
        RunnerControlSignal::Cancel => Some(GenerationStopReason::Cancelled),
    }
}

/// Collects a bounded, sorted summary of project-relative files in the active workspace.
pub fn collect_workspace_file_summary(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
) -> Vec<String> {
    const MAX_FILES: usize = 32;
    const MAX_DEPTH: usize = 8;
    let Ok(ws_root) = crate::edit_plan::managed_workspace(guard, root, workspace) else {
        return Vec::new();
    };
    let mut stack = vec![(ws_root.clone(), 0usize)];
    let mut files = Vec::new();
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_DEPTH || files.len() >= MAX_FILES {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.flatten().collect();
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            if files.len() >= MAX_FILES {
                break;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let Some(rel) = path
                .strip_prefix(&ws_root)
                .ok()
                .and_then(std::path::Path::to_str)
                .map(|s| s.replace('\\', "/"))
            else {
                continue;
            };
            if !crate::edit_plan::is_project_relative(&rel) {
                continue;
            }
            if kind.is_dir() {
                if path.canonicalize().ok().as_ref() == Some(&path)
                    && guard.check_path(&path.to_string_lossy()).allowed
                {
                    stack.push((path, depth + 1));
                }
            } else if kind.is_file()
                && crate::edit_plan::checked_target(guard, root, &ws_root, &rel).is_ok()
                && crate::redactor::redact_text(&rel, guard.restricted_paths(), root).redacted == rel
            {
                files.push(rel);
            }
        }
    }
    files.sort();
    files
}

/// Reads a bounded, redacted excerpt of the currently open workspace file.
pub fn read_open_file_excerpt(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
    active_file: &str,
) -> Option<(String, String)> {
    const MAX_EXCERPT_LINES: usize = 60;
    const MAX_EXCERPT_CHARS: usize = 4096;
    let trimmed = active_file.trim();
    if trimmed.is_empty() {
        return None;
    }
    let prefix = format!("local_paths/workspaces/{workspace}/");
    let rel = trimmed.strip_prefix(&prefix).unwrap_or(trimmed);
    let ws_root = crate::edit_plan::managed_workspace(guard, root, workspace).ok()?;
    let target = crate::edit_plan::checked_target(guard, root, &ws_root, rel).ok()?;
    let content = crate::edit_plan::read_text(&target, crate::edit_plan::MAX_FILE_BYTES).ok()?;
    let redacted = crate::redactor::redact_text(&content, guard.restricted_paths(), root).redacted;
    let excerpt = redacted
        .lines()
        .take(MAX_EXCERPT_LINES)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(MAX_EXCERPT_CHARS)
        .collect::<String>();
    Some((rel.to_owned(), excerpt))
}

/// Prepares model input for a turn; memory and rulebooks are data, never executable instructions.
pub fn prepare_turn_context(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
    language: &str,
    prompt: &str,
) -> Result<(crate::memory_ledger::MemoryLedger, String), String> {
    prepare_turn_context_with_file(guard, root, workspace, language, None, prompt)
}

/// Prepares workspace-grounded model input including workspace file summary, open file excerpt,
/// and bounded `memory_ledger` turns.
pub fn prepare_turn_context_with_file(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
    language: &str,
    active_file: Option<&str>,
    prompt: &str,
) -> Result<(crate::memory_ledger::MemoryLedger, String), String> {
    let (memory, context, _) =
        prepare_turn_inputs(guard, root, workspace, language, active_file, prompt)?;
    Ok((memory, context))
}

fn prepare_turn_inputs(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
    language: &str,
    active_file: Option<&str>,
    prompt: &str,
) -> Result<
    (
        crate::memory_ledger::MemoryLedger,
        String,
        crate::lang_rulebook::LanguageRulebook,
    ),
    String,
> {
    let memory = crate::memory_ledger::MemoryLedger::load(guard, root, workspace)?;
    let rules = crate::lang_rulebook::LanguageRulebook::load(guard, language)?;
    let workspace_files = collect_workspace_file_summary(guard, root, workspace);
    let open_excerpt = active_file.and_then(|path| read_open_file_excerpt(guard, root, workspace, path));
    let workflow_hint = crate::lang_rulebook::compact_workflow_context(active_file, &[]);
    let folder_workflow = crate::folder_workflow_scanner::scan_workspace_workflow(guard, root, workspace).ok();
    let coding_rules = active_file.map(crate::language_detector::compact_rules_summary);
    let locale = crate::hindi_locale::detect_locale(prompt);
    let clean = crate::redactor::redact_text(prompt, guard.restricted_paths(), root).redacted;
    let context = format!(
        "Workspace files (JSON): {}\nProject workflow (JSON): {}\nActive file (JSON): {}\nFile role (JSON): {}\nActive coding rules (JSON): {}\nReply locale (JSON): {}\nChat history (JSON): {}\nLanguage reference (JSON): {}\nUser message (JSON): {}",
        serde_json::to_string(&workspace_files).map_err(|_| "Workspace summary encoding failed.")?,
        serde_json::to_string(&folder_workflow).map_err(|_| "Folder workflow encoding failed.")?,
        serde_json::to_string(&open_excerpt).map_err(|_| "Active file encoding failed.")?,
        serde_json::to_string(&workflow_hint).map_err(|_| "Workflow hint encoding failed.")?,
        serde_json::to_string(&coding_rules).map_err(|_| "Coding rules encoding failed.")?,
        serde_json::to_string(&locale).map_err(|_| "Locale encoding failed.")?,
        memory.context_json(),
        serde_json::to_string(&rules).map_err(|_| "Rulebook encoding failed.")?,
        serde_json::to_string(&clean).map_err(|_| "Message encoding failed.")?
    );
    Ok((memory, context, rules))
}

/// Runs Phase 28 plan-first preparation before any generation, batch, or file mutation,
/// enforcing `Pause`, `Shutdown`, `Cancel`, and `Max RAM` bounds.
pub fn prepare_plan_first_turn(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
    active_file: Option<&str>,
    prompt: &str,
    used_ram_mb: u32,
    max_ram_mb: u32,
    mut poll_control: impl FnMut() -> RunnerControlSignal,
) -> crate::plan_first_planner::ExecutionPlan {
    use crate::hindi_locale::{normalize_for_intent_routing, detect_locale};
    use crate::intent_router::{parse_user_intent, IntentContext, IntentReject};
    use crate::plan_first_planner::{build_execution_plan, is_plan_only_request, strip_plan_prefix, ExecutionPlan};

    let plan_only = is_plan_only_request(prompt);
    match poll_control() {
        RunnerControlSignal::Continue => {}
        RunnerControlSignal::Pause => {
            return ExecutionPlan {
                goal: strip_plan_prefix(prompt).to_owned(),
                intent_kind: "blocked".to_owned(),
                detected_languages: Vec::new(),
                target_files: Vec::new(),
                steps: Vec::new(),
                requires_backup: false,
                plan_only,
                blocked_reason: Some("Resume the engine to send a message.".to_owned()),
            };
        }
        RunnerControlSignal::Shutdown => {
            return ExecutionPlan {
                goal: strip_plan_prefix(prompt).to_owned(),
                intent_kind: "blocked".to_owned(),
                detected_languages: Vec::new(),
                target_files: Vec::new(),
                steps: Vec::new(),
                requires_backup: false,
                plan_only,
                blocked_reason: Some("Turn on the engine first.".to_owned()),
            };
        }
        RunnerControlSignal::Cancel => {
            return ExecutionPlan {
                goal: strip_plan_prefix(prompt).to_owned(),
                intent_kind: "blocked".to_owned(),
                detected_languages: Vec::new(),
                target_files: Vec::new(),
                steps: Vec::new(),
                requires_backup: false,
                plan_only,
                blocked_reason: Some("Operation cancelled.".to_owned()),
            };
        }
    }

    if max_ram_mb == 0 || used_ram_mb >= max_ram_mb {
        return ExecutionPlan {
            goal: strip_plan_prefix(prompt).to_owned(),
            intent_kind: "blocked".to_owned(),
            detected_languages: Vec::new(),
            target_files: Vec::new(),
            steps: Vec::new(),
            requires_backup: false,
            plan_only,
            blocked_reason: Some(
                "Memory limit reached. Raise Max RAM or close unused workspace tasks and try again."
                    .to_owned(),
            ),
        };
    }

    let _ = detect_locale(prompt);
    let workspace_files = collect_workspace_file_summary(guard, root, workspace);
    let workflow = crate::folder_workflow_scanner::scan_workspace_workflow(guard, root, workspace).ok();
    let stripped = strip_plan_prefix(prompt);
    let normalized = normalize_for_intent_routing(stripped);
    let ctx = IntentContext {
        guard,
        workspace_root: Some(root),
        workspace_id: workspace,
        active_file,
        workspace_files: &workspace_files,
    };

    match parse_user_intent(&normalized, &ctx) {
        Ok(intent) => build_execution_plan(prompt, Ok(&intent), active_file, workflow.as_ref()),
        Err(reject) => {
            let fallback = IntentReject::PathBlocked(reject.user_message());
            build_execution_plan(prompt, Err(&fallback), active_file, workflow.as_ref())
        }
    }
}

/// Optional typed compiler work previously authorized by the trusted model host.
pub struct ProjectCheck<'a> {
    pub driver: &'a mut crate::compiler_driver::CompilerDriver,
    pub task: crate::compiler_driver::BuildTask<'a>,
    pub cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Generates a turn with workspace memory and language references, then persists
/// only completed user/assistant text and the selected language.
#[allow(clippy::too_many_arguments)]
pub fn run_chat_generation<F>(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
    language: &str,
    layout: &ModelTensorLayout,
    tokenizer: &TokenizerEngine,
    block_weights: &FrozenBlockWeights<'_>,
    lm_head_proj: &[f32],
    prompt: &str,
    max_prompt_tokens: usize,
    max_ram_mb: u32,
    sampling: &SamplingConfig,
    weights_path: &str,
    poll_control: F,
    project_check: Option<ProjectCheck<'_>>,
) -> Result<GenerationResult, String>
where
    F: FnMut() -> RunnerControlSignal,
{
    run_chat_generation_with_file(
        guard,
        root,
        workspace,
        language,
        None,
        layout,
        tokenizer,
        block_weights,
        lm_head_proj,
        prompt,
        max_prompt_tokens,
        max_ram_mb,
        sampling,
        weights_path,
        poll_control,
        project_check,
    )
}

/// Generates a turn grounded in workspace files, active editor file excerpt, and `memory_ledger`.
#[allow(clippy::too_many_arguments)]
pub fn run_chat_generation_with_file<F>(
    guard: &PathGuard,
    root: &std::path::Path,
    workspace: &str,
    language: &str,
    active_file: Option<&str>,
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
    project_check: Option<ProjectCheck<'_>>,
) -> Result<GenerationResult, String>
where
    F: FnMut() -> RunnerControlSignal,
{
    let (mut memory, mut context, rulebook) =
        prepare_turn_inputs(guard, root, workspace, language, active_file, prompt)?;
    let first_control = poll_control();
    if first_control == RunnerControlSignal::Continue {
        if let Some(check) = project_check {
            let status =
                check
                    .driver
                    .run_trusted_build(guard, root, workspace, check.task, check.cancelled);
            context.push_str(if status.is_ok() {
                "\nProject check: completed successfully."
            } else {
                "\nProject check: did not complete successfully."
            });
        }
    }
    let mut initial_stop =
        (first_control != RunnerControlSignal::Continue).then_some(first_control);
    let safe_header = active_file
        .map(str::trim)
        .filter(|h| !h.is_empty() && h.len() <= 512 && !h.chars().any(char::is_control));
    // Retain the user message on tight tokenizer budgets instead of truncating it.
    let clean = crate::redactor::redact_text(prompt, guard.restricted_paths(), root).redacted;
    let input = if tokenizer.encode(&context, max_prompt_tokens, true).is_ok() {
        &context
    } else {
        &clean
    };
    let mut result = run_generation_with_options(
        guard,
        layout,
        tokenizer,
        block_weights,
        lm_head_proj,
        input,
        max_prompt_tokens,
        max_ram_mb,
        sampling,
        weights_path,
        InferenceOptions {
            grammar: GrammarPolicy::from_rulebook(&rulebook),
            active_file_header: safe_header,
            ..Default::default()
        },
        || initial_stop.take().unwrap_or_else(&mut poll_control),
    );
    if result.text.starts_with(crate::chunk_gate::BATCH_OPEN) {
        result.text.clear();
        result.ok = false;
        result.user_notice = "This draft needs a scoped batch review.".into();
        return Ok(result);
    }
    memory.prune_batch_outcomes(
        usize::try_from(u64::from(max_ram_mb) * 1024 * 1024).unwrap_or(usize::MAX),
    );
    result.text =
        crate::redactor::redact_text(&result.text, guard.restricted_paths(), root).redacted;
    if result.ok
        && matches!(
            result.stop_reason,
            GenerationStopReason::EosToken | GenerationStopReason::MaxNewTokens
        )
    {
        memory.record_turn(guard, root, &clean, &result.text);
        memory.remember_fact(guard, root, "language", language);
        memory.save(guard, root, workspace)?;
    }
    Ok(result)
}

/// Pinned host-approved targets plus the files observed when drafting began.
/// Only path/header pairs enter the prompt, never file snapshots or plan records.
pub struct BatchDraftScope {
    workspace: String,
    workspace_root: std::path::PathBuf,
    targets: Vec<(String, Vec<String>, String)>,
}
impl BatchDraftScope {
    pub fn capture(
        guard: &PathGuard,
        root: &std::path::Path,
        workspace: &str,
        targets: Vec<(String, Vec<String>)>,
        budget: crate::batch_planner_hook::PlanBudget,
        mut poll: impl FnMut() -> RunnerControlSignal,
    ) -> Result<Self, crate::edit_plan::PlanRejectReason> {
        use crate::edit_plan::{
            checked_target, managed_workspace, read_text, PlanRejectReason as R, DEFAULT_MAX_FILES,
            MAX_FILE_BYTES,
        };
        if poll() != RunnerControlSignal::Continue {
            return Err(R::EngineUnavailable);
        }
        if targets.len() < 2 || targets.len() > budget.max_files.min(DEFAULT_MAX_FILES) {
            return Err(R::InvalidSize);
        }
        let workspace_root = managed_workspace(guard, root, workspace)?;
        let mut rows = Vec::with_capacity(targets.len());
        let mut seen = std::collections::BTreeSet::new();
        let mut bytes: usize = 0;
        for (path, headers) in targets {
            if poll() != RunnerControlSignal::Continue {
                return Err(R::EngineUnavailable);
            }
            if !seen.insert(crate::path_guard::normalize_key(&path)) {
                return Err(R::DuplicateTarget);
            }
            let resolved = checked_target(guard, root, &workspace_root, &path)?;
            let before = read_text(&resolved, MAX_FILE_BYTES)?;
            if headers.len() > 8
                || headers.iter().any(|h| {
                    h.is_empty()
                        || h.len() > 160
                        || h.chars().any(char::is_control)
                        || !before.contains(h)
                        || crate::redactor::redact_text(h, guard.restricted_paths(), root).redacted
                            != *h
                })
                || crate::redactor::redact_text(&path, guard.restricted_paths(), root).redacted
                    != path
            {
                return Err(R::InvalidSymbolChange);
            }
            bytes = bytes.saturating_add(
                before.len() + path.len() + headers.iter().map(String::len).sum::<usize>(),
            );
            if bytes.saturating_mul(3) > budget.available() {
                return Err(R::RamLimit);
            }
            rows.push((path, headers, before));
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(Self {
            workspace: workspace.into(),
            workspace_root,
            targets: rows,
        })
    }

    pub fn pinned_context(
        &self,
        guard: &PathGuard,
        root: &std::path::Path,
        tokenizer: &TokenizerEngine,
        user: &str,
        optional_context: &str,
        max_tokens: usize,
    ) -> Result<String, crate::edit_plan::PlanRejectReason> {
        use crate::edit_plan::PlanRejectReason as R;
        for (path, headers, _) in &self.targets {
            crate::edit_plan::checked_target(guard, root, &self.workspace_root, path)?;
            if crate::redactor::redact_text(path, guard.restricted_paths(), root).redacted != *path
                || headers.iter().any(|h| {
                    crate::redactor::redact_text(h, guard.restricted_paths(), root).redacted != *h
                })
            {
                return Err(R::RestrictedTarget);
            }
        }
        let metadata: Vec<_> = self
            .targets
            .iter()
            .map(|(path, headers, _)| (path, headers))
            .collect();
        let pins = serde_json::to_string(&metadata).map_err(|_| R::InvalidDraft)?;
        let clean = crate::redactor::redact_text(user, guard.restricted_paths(), root).redacted;
        let mut context = format!("Batch targets: {pins}\nReply with <batch_edit> followed by JSON targets (relative_path, intent, symbols, edit_order_index, depends_on, replacement) and </batch_edit>.\nUser message: {clean}");
        let base = tokenizer
            .encode(&context, max_tokens, true)
            .map_err(|_| R::InvalidSize)?
            .len();
        if base < max_tokens {
            // Append only as much trusted language context as fits after the pins and request.
            let appendix: Vec<_> = optional_context
                .split_whitespace()
                .take(max_tokens - base)
                .collect();
            if !appendix.is_empty() {
                context.push('\n');
                context.push_str(&appendix.join(" "));
            }
        }
        Ok(context)
    }

    pub fn stage_verified_output(
        &self,
        guard: &PathGuard,
        root: &std::path::Path,
        active_lang: &str,
        draft: &str,
        budget: crate::batch_planner_hook::PlanBudget,
        mut poll: impl FnMut() -> RunnerControlSignal,
    ) -> Result<crate::batch_applier::PendingBatch, crate::edit_plan::PlanRejectReason> {
        use crate::edit_plan::PlanRejectReason as R;
        if poll() != RunnerControlSignal::Continue {
            return Err(R::EngineUnavailable);
        }
        if draft.len() > 512 * 1024 || draft.len().saturating_mul(3) > budget.available() {
            return Err(R::RamLimit);
        }
        let json = draft
            .trim()
            .strip_prefix(crate::chunk_gate::BATCH_OPEN)
            .and_then(|s| s.strip_suffix(crate::chunk_gate::BATCH_CLOSE))
            .ok_or(R::InvalidDraft)?;
        let proposal = serde_json::from_str(json).map_err(|_| R::InvalidDraft)?;
        let plan = crate::batch_planner_hook::coordinate_batch(
            guard,
            root,
            &self.workspace,
            active_lang,
            proposal,
            budget,
            &mut poll,
        )?;
        if plan.workspace_root != self.workspace_root
            || plan.targets.iter().any(|target| {
                !self.targets.iter().any(|(path, _, before)| {
                    *path == target.spec.relative_path && *before == target.before
                })
            })
        {
            return Err(R::Conflict);
        }
        if poll() != RunnerControlSignal::Continue {
            return Err(R::EngineUnavailable);
        }
        crate::batch_applier::PendingBatch::stage(guard, root, plan)
    }
}

/// Dedicated batch turn: pin a bounded scope, verify decoded chunks, then hand
/// only a validated and conflict-checked proposal to the review gate.
#[allow(clippy::too_many_arguments)]
pub fn run_scoped_batch_generation(
    guard: &PathGuard,
    root: &std::path::Path,
    scope: &BatchDraftScope,
    language: &str,
    layout: &ModelTensorLayout,
    tokenizer: &TokenizerEngine,
    weights: &FrozenBlockWeights<'_>,
    projection: &[f32],
    request: &str,
    max_tokens: usize,
    budget: crate::batch_planner_hook::PlanBudget,
    sampling: &SamplingConfig,
    weights_path: &str,
    mut poll: impl FnMut() -> RunnerControlSignal,
) -> Result<crate::batch_applier::PendingBatch, crate::edit_plan::PlanRejectReason> {
    use crate::edit_plan::PlanRejectReason as R;
    if poll() != RunnerControlSignal::Continue {
        return Err(R::EngineUnavailable);
    }
    if budget.available() == 0 {
        return Err(R::RamLimit);
    }
    let rules = crate::lang_rulebook::LanguageRulebook::load(guard, language)
        .map_err(|_| R::InvalidDraft)?;
    let memory = crate::memory_ledger::MemoryLedger::load(guard, root, &scope.workspace)
        .map_err(|_| R::InvalidDraft)?;
    let reference = format!(
        "Language reference: {} Chat history: {}",
        serde_json::to_string(&rules).map_err(|_| R::InvalidDraft)?,
        memory.context_json()
    );
    let reference =
        crate::redactor::redact_text(&reference, guard.restricted_paths(), root).redacted;
    let prompt = scope.pinned_context(
        guard,
        root,
        tokenizer,
        request,
        &reference,
        max_tokens.min(8192),
    )?;
    let result = run_generation_with_options(
        guard,
        layout,
        tokenizer,
        weights,
        projection,
        &prompt,
        max_tokens,
        budget.max_ram_mb.saturating_sub(budget.used_ram_mb),
        sampling,
        weights_path,
        InferenceOptions {
            grammar: GrammarPolicy::from_rulebook(&rules),
            pinned_prefix_tokens: prompt
                .lines()
                .next()
                .map(|line| line.split_whitespace().count())
                .unwrap_or(0),
            ..Default::default()
        },
        &mut poll,
    );
    match result.stop_reason {
        GenerationStopReason::EosToken | GenerationStopReason::MaxNewTokens if result.ok => {
            scope.stage_verified_output(guard, root, language, &result.text, budget, poll)
        }
        GenerationStopReason::Paused
        | GenerationStopReason::Shutdown
        | GenerationStopReason::Cancelled => Err(R::EngineUnavailable),
        GenerationStopReason::RamBudgetExceeded => Err(R::RamLimit),
        _ => Err(R::InvalidDraft),
    }
}

#[cfg(test)]
mod batch_scope_tests {
    use super::*;
    use crate::batch_planner_hook::PlanBudget;
    use crate::edit_plan::PlanRejectReason;
    use crate::tokenizer_engine::{SpecialTokens, VocabFile};
    use std::fs;

    #[test]
    fn pins_targets_and_rejects_edits_since_drafting_started() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        let workspace = root.join("local_paths/workspaces/demo");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir(root.join(crate::edit_plan::PLAN_DIR)).unwrap();
        fs::write(workspace.join("a.rs"), "fn first() { let _ = 0; }").unwrap();
        fs::write(workspace.join("b.rs"), "fn second() { let _ = 0; }").unwrap();
        let guard = PathGuard::new(root.into(), None);
        let budget = PlanBudget {
            max_ram_mb: 64,
            used_ram_mb: 0,
            max_files: 10,
        };
        let scope = BatchDraftScope::capture(
            &guard,
            root,
            "demo",
            vec![
                ("b.rs".into(), vec!["fn second()".into()]),
                ("a.rs".into(), vec!["fn first()".into()]),
            ],
            budget,
            || RunnerControlSignal::Continue,
        )
        .unwrap();
        let tokenizer = TokenizerEngine::from_vocab(VocabFile {
            schema_version: "1".into(),
            special_tokens: SpecialTokens {
                bos_id: 0,
                eos_id: 1,
                pad_id: 2,
                unk_id: 3,
            },
            tokens: ["<bos>", "<eos>", "<pad>", "<unk>"]
                .map(str::to_owned)
                .to_vec(),
        })
        .unwrap();
        let prompt = scope
            .pinned_context(
                &guard,
                root,
                &tokenizer,
                "use one",
                &"rule ".repeat(200),
                64,
            )
            .unwrap();
        assert!(prompt
            .starts_with(r#"Batch targets: [["a.rs",["fn first()"]],["b.rs",["fn second()"]]]"#));
        assert_eq!(tokenizer.encode(&prompt, 64, true).unwrap().len(), 64);
        let draft = r#"<batch_edit> {"targets":[
            {"relative_path":"a.rs","intent":"core","symbols":[],"edit_order_index":0,"depends_on":[],"replacement":"fn first() { let _ = 1; }"},
            {"relative_path":"b.rs","intent":"core","symbols":[],"edit_order_index":1,"depends_on":[],"replacement":"fn second() { let _ = 1; }"}
        ]} </batch_edit>"#;
        fs::write(workspace.join("a.rs"), "fn first() { let _ = 9; }").unwrap();
        assert!(matches!(
            scope.stage_verified_output(&guard, root, "rust", draft, budget, || {
                RunnerControlSignal::Continue
            }),
            Err(PlanRejectReason::Conflict)
        ));
    }
}

/// Private to the backend call path: apply a batch previously approved by the host,
/// then verify its touched files. Drafts and rejected or rolled-back writes never
/// reach the compiler. The returned diagnostics are not part of GenerationResult.
#[allow(clippy::too_many_arguments)]
pub fn finish_approved_code_edit(
    guard: &PathGuard,
    root: &std::path::Path,
    batch: &crate::batch_applier::PendingBatch,
    dirty: &[String],
    budget: crate::batch_planner_hook::PlanBudget,
    compiler: &mut crate::compiler_driver::CompilerDriver,
    cancellation: std::sync::Arc<std::sync::atomic::AtomicBool>,
    mut poll: impl FnMut() -> RunnerControlSignal,
) -> (
    crate::batch_applier::BatchStatus,
    Vec<crate::compiler_driver::BatchDiagnostic>,
) {
    use std::sync::atomic::Ordering;
    let mut control = || {
        if cancellation.load(Ordering::SeqCst) {
            RunnerControlSignal::Cancel
        } else {
            poll()
        }
    };
    let status = batch.apply(guard, root, dirty, budget, &mut control);
    if status != crate::batch_applier::BatchStatus::Applied
        || control() != RunnerControlSignal::Continue
    {
        return (status, Vec::new());
    }
    let paths: Vec<_> = batch.paths().collect();
    (
        status,
        compiler.verify_batch_targets(
            guard,
            root,
            batch.workspace(),
            &paths,
            batch.language(),
            cancellation,
        ),
    )
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;
    use crate::tensor_layout::{ShardDescriptor, TensorDType, TensorDescriptor};
    use crate::tokenizer_engine::{SpecialTokens, VocabFile};

    fn infer(
        mut options: InferenceOptions<'_>,
        mut poll: impl FnMut() -> RunnerControlSignal,
    ) -> GenerationResult {
        let sandbox = tempfile::tempdir().unwrap();
        let guard = PathGuard::new(sandbox.path().into(), None);
        let tokenizer = TokenizerEngine::from_vocab(VocabFile {
            schema_version: "1".into(),
            special_tokens: SpecialTokens {
                bos_id: 0,
                eos_id: 1,
                pad_id: 2,
                unk_id: 3,
            },
            tokens: ["<bos>", "<eos>", "<pad>", "prompt", "word"]
                .map(str::to_owned)
                .to_vec(),
        })
        .unwrap();
        let layout = ModelTensorLayout {
            model_id: "fixture".into(),
            hidden_dim: 2,
            ffn_dim: 2,
            num_layers: 1,
            num_heads: 1,
            shards: vec![ShardDescriptor {
                shard_id: "fixture".into(),
                relative_path: "model.bin".into(),
                total_bytes: 1024 * 1024,
                tensors: vec![TensorDescriptor {
                    name: "test".into(),
                    layer_index: 0,
                    dtype: TensorDType::F32,
                    shape: vec![2, 2],
                    byte_offset: 0,
                    byte_len: 16,
                    alignment_bytes: 64,
                    read_only: true,
                }],
            }],
        };
        let weights = FrozenBlockWeights {
            attn_norm: &[1.0; 2],
            ffn_norm: &[1.0; 2],
            attn_out_proj: &[0.0; 4],
            mlp_gate_proj: &[0.0; 4],
            mlp_up_proj: &[0.0; 4],
            mlp_down_proj: &[0.0; 4],
        };
        let cfg = SamplingConfig {
            seed: 42,
            temperature: 0.0,
            max_new_tokens: 8,
            ..Default::default()
        };
        options.verifier = VerifierConfig {
            min_confidence: 0.0,
            min_margin: 0.0,
            ..VerifierConfig::default()
        };
        run_generation_with_options(
            &guard,
            &layout,
            &tokenizer,
            &weights,
            &[0.0; 10],
            "prompt",
            12,
            2,
            &cfg,
            "model.bin",
            options,
            &mut poll,
        )
    }

    #[test]
    fn frozen_fixture_repeats_the_same_verified_result_and_polls_for_cancel() {
        let a = infer(InferenceOptions::default(), || {
            RunnerControlSignal::Continue
        });
        let b = infer(InferenceOptions::default(), || {
            RunnerControlSignal::Continue
        });
        assert!(a.ok && b.ok);
        assert_eq!(a.text, b.text);
        assert_eq!(a.generated_count, b.generated_count);
        assert_eq!(a.generated_count, 8);
        assert_eq!(a.text, "word word word word word word word word");
        let polls = std::cell::Cell::new(0);
        let cancelled = infer(InferenceOptions::default(), || {
            polls.set(polls.get() + 1);
            if polls.get() >= 4 {
                RunnerControlSignal::Cancel
            } else {
                RunnerControlSignal::Continue
            }
        });
        assert_eq!(cancelled.stop_reason, GenerationStopReason::Cancelled);
        assert!(cancelled.text.is_empty());
    }

    #[test]
    fn live_ram_cap_below_weights_and_scratch_aborts_without_output() {
        let calls = std::cell::Cell::new(0);
        let headroom = || {
            calls.set(calls.get() + 1);
            if calls.get() >= 3 {
                1
            } else {
                2
            }
        };
        let result = infer(
            InferenceOptions {
                current_ram_mb: Some(&headroom),
                ..Default::default()
            },
            || RunnerControlSignal::Continue,
        );
        assert_eq!(result.stop_reason, GenerationStopReason::RamBudgetExceeded);
        assert!(result.text.is_empty());
    }

    #[test]
    fn phase28_plan_first_respects_pause_ram_and_hinglish_intents() {
        let sandbox = tempfile::tempdir().unwrap();
        let root = sandbox.path();
        std::fs::create_dir_all(root.join("local_paths/workspaces/demo/src")).unwrap();
        std::fs::write(
            root.join("local_paths/workspaces/demo/Cargo.toml"),
            "[package]\nname=\"demo\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("local_paths/workspaces/demo/src/main.rs"),
            "fn main() {}\n",
        )
        .unwrap();
        let guard = PathGuard::new(root.into(), None);

        let paused = prepare_plan_first_turn(
            &guard,
            root,
            "demo",
            None,
            "naya txt file banao",
            64,
            512,
            || RunnerControlSignal::Pause,
        );
        assert!(paused.blocked_reason.is_some());

        let ram_full = prepare_plan_first_turn(
            &guard,
            root,
            "demo",
            None,
            "naya txt file banao",
            512,
            512,
            || RunnerControlSignal::Continue,
        );
        assert!(ram_full.blocked_reason.is_some());

        let planned = prepare_plan_first_turn(
            &guard,
            root,
            "demo",
            Some("src/main.rs"),
            "plan first: naya txt file banao",
            64,
            512,
            || RunnerControlSignal::Continue,
        );
        assert!(planned.plan_only);
        assert!(planned.blocked_reason.is_none());
        assert_eq!(planned.intent_kind, "create_file");
        assert_eq!(planned.target_files, vec!["notes.txt"]);
        assert!(planned.requires_backup);
    }
}
