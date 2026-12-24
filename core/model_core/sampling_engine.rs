//! Phase 20 — Deterministic/seeded logits sampler with temperature, top-k,
//! repetition penalty, and stop-token checks.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SamplingConfig {
    pub temperature: f32,
    pub top_k: usize,
    pub repetition_penalty: f32,
    pub repetition_window: usize,
    pub seed: u64,
    pub stop_tokens: Vec<u32>,
    pub max_new_tokens: usize,
}

impl Default for SamplingConfig {
    fn default() -> Self {
        Self {
            temperature: 0.7,
            top_k: 40,
            repetition_penalty: 1.1,
            repetition_window: 64,
            seed: 42,
            stop_tokens: Vec::new(),
            max_new_tokens: 128,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleStep {
    pub token_id: u32,
    pub is_stop: bool,
}

/// Deterministic xorshift64* PRNG with zero external dependencies.
#[derive(Debug, Clone)]
pub struct SeededRng {
    state: u64,
}

impl SeededRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    pub fn next_f32(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        let out = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((out >> 40) as f32) / ((1u64 << 24) as f32)
    }
}

/// Filters logits with repetition penalty, temperature, and top-k, then samples
/// deterministically using `rng`.
pub fn sample_next_token(
    logits: &[f32],
    recent_tokens: &[u32],
    cfg: &SamplingConfig,
    rng: &mut SeededRng,
) -> Result<SampleStep, String> {
    if logits.is_empty() {
        return Err("Logits slice cannot be empty.".to_string());
    }

    let mut adjusted: Vec<(u32, f32)> = logits
        .iter()
        .enumerate()
        .map(|(idx, &val)| {
            let clean = if val.is_finite() { val } else { -1.0e9 };
            (idx as u32, clean)
        })
        .collect();

    if cfg.repetition_penalty > 1.0 && cfg.repetition_window > 0 {
        let start = recent_tokens.len().saturating_sub(cfg.repetition_window);
        let window = &recent_tokens[start..];
        for &tok_id in window {
            if let Some(entry) = adjusted.get_mut(tok_id as usize) {
                if entry.1 > 0.0 {
                    entry.1 /= cfg.repetition_penalty;
                } else {
                    entry.1 *= cfg.repetition_penalty;
                }
            }
        }
    }

    // Greedy path when temperature <= 0.
    if !cfg.temperature.is_finite() || cfg.temperature <= 0.0 {
        let best = adjusted
            .iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|x| x.0)
            .unwrap_or(0);
        return Ok(SampleStep {
            token_id: best,
            is_stop: cfg.stop_tokens.contains(&best),
        });
    }

    adjusted.sort_by(|a, b| b.1.total_cmp(&a.1));
    let k = if cfg.top_k == 0 {
        adjusted.len()
    } else {
        cfg.top_k.min(adjusted.len())
    };
    let top = &mut adjusted[..k];

    let temp = cfg.temperature.max(1.0e-5);
    let max_logit = top[0].1;
    let mut probs = Vec::with_capacity(top.len());
    let mut sum = 0.0f32;
    for &(_, logit) in top.iter() {
        let p = ((logit - max_logit) / temp).exp();
        probs.push(p);
        sum += p;
    }

    if !sum.is_finite() || sum <= 0.0 {
        let fallback = top[0].0;
        return Ok(SampleStep {
            token_id: fallback,
            is_stop: cfg.stop_tokens.contains(&fallback),
        });
    }

    let draw = rng.next_f32() * sum;
    let mut acc = 0.0f32;
    let mut picked = top[top.len() - 1].0;
    for (&(tok_id, _), &p) in top.iter().zip(probs.iter()) {
        acc += p;
        if draw <= acc {
            picked = tok_id;
            break;
        }
    }

    Ok(SampleStep {
        token_id: picked,
        is_stop: cfg.stop_tokens.contains(&picked),
    })
}
