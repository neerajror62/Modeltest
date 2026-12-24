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
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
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
    let mut scratch = Vec::with_capacity(logits.len());
    sample_with_scratch(logits, recent_tokens, cfg, rng, &mut scratch)
}

pub(crate) fn sample_with_scratch(
    logits: &[f32],
    recent_tokens: &[u32],
    cfg: &SamplingConfig,
    rng: &mut SeededRng,
    adjusted: &mut Vec<(u32, f32)>,
) -> Result<SampleStep, String> {
    sample_masked(logits, recent_tokens, cfg, rng, adjusted, None)
}

/// Optional grammar hint evaluated before ranking or drawing any token.
pub struct GrammarMask<'a> {
    pub grammar: crate::grammar_guard::GrammarGuard,
    pub token_piece: &'a dyn Fn(u32) -> Option<&'a str>,
    pub eos_id: u32,
    pub stop_tokens: &'a [u32],
    pub final_position: bool,
    pub exclude: Option<u32>,
}

impl GrammarMask<'_> {
    pub fn allows(&self, token: u32) -> bool {
        self.exclude != Some(token)
            && (self.token_piece)(token).is_some_and(|piece| {
                self.grammar.permits(
                    piece,
                    self.final_position
                        || token == self.eos_id
                        || self.stop_tokens.contains(&token),
                )
            })
    }
}

pub fn sample_masked(
    logits: &[f32],
    recent_tokens: &[u32],
    cfg: &SamplingConfig,
    rng: &mut SeededRng,
    adjusted: &mut Vec<(u32, f32)>,
    mask: Option<&GrammarMask<'_>>,
) -> Result<SampleStep, String> {
    if logits.is_empty() || u32::try_from(logits.len() - 1).is_err() {
        return Err("Logits slice cannot be empty.".to_string());
    }

    adjusted.clear();
    adjusted.extend(logits.iter().enumerate().map(|(idx, &val)| {
        let clean = if val.is_finite() { val } else { -1.0e9 };
        (idx as u32, clean)
    }));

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

    if let Some(mask) = mask {
        adjusted.retain(|&(token, _)| logits[token as usize].is_finite() && mask.allows(token));
    }
    if adjusted.is_empty() {
        return Err("No token satisfies the current grammar.".into());
    }
    let tie = |a: u32, b: u32| {
        if mask.is_some() {
            seeded_rank(cfg.seed, a)
                .cmp(&seeded_rank(cfg.seed, b))
                .then_with(|| a.cmp(&b))
        } else {
            a.cmp(&b)
        }
    };

    // Greedy path when temperature <= 0.
    if !cfg.temperature.is_finite() || cfg.temperature <= 0.0 {
        let best = adjusted
            .iter()
            .max_by(|a, b| {
                a.1.total_cmp(&b.1).then_with(|| {
                    if mask.is_some() {
                        tie(b.0, a.0)
                    } else {
                        a.0.cmp(&b.0)
                    }
                })
            })
            .map(|x| x.0)
            .unwrap_or(0);
        return Ok(SampleStep {
            token_id: best,
            is_stop: cfg.stop_tokens.contains(&best),
        });
    }

    adjusted.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| tie(a.0, b.0)));
    let k = if cfg.top_k == 0 {
        adjusted.len()
    } else {
        cfg.top_k.min(adjusted.len())
    };
    let top = &mut adjusted[..k];

    let temp = cfg.temperature.max(1.0e-5);
    let max_logit = top[0].1;
    let mut sum = 0.0f32;
    for &(_, logit) in top.iter() {
        let p = ((logit - max_logit) / temp).exp();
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
    for &(tok_id, logit) in top.iter() {
        acc += ((logit - max_logit) / temp).exp();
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

fn seeded_rank(seed: u64, token: u32) -> u64 {
    let mut x = seed ^ (u64::from(token).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[cfg(test)]
mod grammar_sampling_tests {
    use super::*;
    #[test]
    fn masks_illegal_closers_and_stop_sequences_before_top_k() {
        let mut grammar = crate::grammar_guard::GrammarGuard::new(Default::default());
        grammar.advance("```rust").unwrap();
        grammar.advance("{").unwrap();
        let pieces = ["", "]", "}", "value", "```"];
        let lookup = |id: u32| pieces.get(id as usize).copied();
        let mask = GrammarMask {
            grammar,
            token_piece: &lookup,
            eos_id: 0,
            stop_tokens: &[3],
            final_position: false,
            exclude: None,
        };
        let cfg = SamplingConfig {
            top_k: 1,
            temperature: 0.0,
            ..Default::default()
        };
        let mut scratch = Vec::with_capacity(5);
        let mut rng = SeededRng::new(cfg.seed);
        let picked = sample_masked(
            &[100.0, 90.0, 0.0, 80.0, 70.0],
            &[],
            &cfg,
            &mut rng,
            &mut scratch,
            Some(&mask),
        )
        .unwrap();
        assert_eq!(picked.token_id, 2);
    }
}
