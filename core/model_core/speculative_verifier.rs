//! Bounded proposals with target-logit evidence and transactional grammar checks.
use crate::chunk_gate::{ChunkError, ChunkGate, MAX_CHUNK_TOKENS};

pub const MAX_DRAFT_TOKENS: usize = 16;

#[derive(Clone, Copy, Debug)]
pub struct VerifierConfig {
    pub max_draft_tokens: usize,
    pub min_confidence: f32,
    pub min_margin: f32,
    pub max_retries: usize,
}

impl Default for VerifierConfig {
    fn default() -> Self {
        Self {
            max_draft_tokens: 4,
            min_confidence: 0.45,
            min_margin: 0.10,
            max_retries: 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectReason {
    EmptySpan,
    SpanTooLong,
    LowConfidence,
    Grammar(ChunkError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyVerdict {
    Accepted,
    TrimmedAt(usize),
    Rejected(RejectReason),
}

#[derive(Clone, Copy)]
pub struct TokenEvidence {
    pub confidence: f32,
    pub margin: f32,
}

impl TokenEvidence {
    /// Compare the candidate with competing legal tokens using full-support
    /// softmax probabilities. Competing tokens are masked by the same grammar.
    pub fn from_logits(logits: &[f32], token: u32, mut permits: impl FnMut(u32) -> bool) -> Self {
        let candidate = logits
            .get(token as usize)
            .copied()
            .unwrap_or(f32::NEG_INFINITY);
        let none = Self {
            confidence: 0.0,
            margin: -1.0,
        };
        if !candidate.is_finite() || !permits(token) {
            return none;
        }
        let mut maximum = f64::from(candidate);
        let mut total = 1.0;
        let mut rival = f64::NEG_INFINITY;
        for (i, &score) in logits.iter().enumerate() {
            let Ok(i) = u32::try_from(i) else {
                break;
            };
            if i == token || !score.is_finite() || !permits(i) {
                continue;
            }
            let score = f64::from(score);
            rival = rival.max(score);
            let next = maximum.max(score);
            total = total * (maximum - next).exp() + (score - next).exp();
            maximum = next;
        }
        let probability = (f64::from(candidate) - maximum).exp() / total;
        Self {
            confidence: probability as f32,
            margin: (probability - (rival - maximum).exp() / total) as f32,
        }
    }

    pub(crate) const FALLBACK: Self = Self {
        confidence: 1.0,
        margin: 1.0,
    };
}

#[derive(Clone, Copy)]
pub struct DraftSpan {
    tokens: [u32; MAX_DRAFT_TOKENS],
    evidence: [TokenEvidence; MAX_DRAFT_TOKENS],
    len: usize,
}

impl Default for DraftSpan {
    fn default() -> Self {
        Self {
            tokens: [0; MAX_DRAFT_TOKENS],
            evidence: [TokenEvidence::FALLBACK; MAX_DRAFT_TOKENS],
            len: 0,
        }
    }
}

impl DraftSpan {
    pub fn push(&mut self, token: u32, evidence: TokenEvidence) -> Result<(), RejectReason> {
        *self
            .tokens
            .get_mut(self.len)
            .ok_or(RejectReason::SpanTooLong)? = token;
        self.evidence[self.len] = evidence;
        self.len += 1;
        Ok(())
    }
    pub fn tokens(&self) -> &[u32] {
        &self.tokens[..self.len]
    }
}

pub struct SpeculativeVerifier {
    config: VerifierConfig,
    rejections: usize,
}

impl SpeculativeVerifier {
    pub fn new(mut config: VerifierConfig) -> Self {
        config.max_draft_tokens = config
            .max_draft_tokens
            .clamp(1, MAX_DRAFT_TOKENS.min(MAX_CHUNK_TOKENS));
        if !config.min_confidence.is_finite() {
            config.min_confidence = VerifierConfig::default().min_confidence;
        }
        if !config.min_margin.is_finite() {
            config.min_margin = VerifierConfig::default().min_margin;
        }
        config.min_confidence = config.min_confidence.clamp(0.0, 1.0);
        config.min_margin = config.min_margin.clamp(0.0, 1.0);
        config.max_retries = config.max_retries.min(crate::chunk_gate::MAX_RETRIES);
        Self {
            config,
            rejections: 0,
        }
    }

    pub fn draft_limit(&self) -> usize {
        if self.is_fallback() {
            1
        } else {
            self.config.max_draft_tokens
        }
    }

    pub fn is_fallback(&self) -> bool {
        self.rejections >= self.config.max_retries
    }

    pub fn accepts_evidence(&self, evidence: TokenEvidence) -> bool {
        evidence.confidence.is_finite()
            && evidence.margin.is_finite()
            && evidence.confidence >= self.config.min_confidence
            && evidence.margin >= self.config.min_margin
    }

    /// An accepted prefix updates the chunk gate. A rejected span leaves it unchanged.
    /// Even single-step fallback must pass grammar and terminal-boundary checks.
    pub fn verify<'a>(
        &mut self,
        draft: &DraftSpan,
        gate: &mut ChunkGate,
        terminal: bool,
        piece: impl Fn(u32) -> Option<&'a str>,
    ) -> VerifyVerdict {
        if draft.len == 0 {
            return self.reject(RejectReason::EmptySpan);
        }
        if draft.len > self.draft_limit() {
            return self.reject(RejectReason::SpanTooLong);
        }
        let mut accepted = 0;
        let mut checkpoint = gate.clone();
        let mut reason = RejectReason::LowConfidence;
        for (&token, &evidence) in draft.tokens().iter().zip(&draft.evidence) {
            if !self.is_fallback() && !self.accepts_evidence(evidence) {
                break;
            }
            let mut trial = checkpoint.clone();
            let result = trial.push(token).and_then(|()| {
                trial
                    .verify(terminal && accepted + 1 == draft.len, &piece)
                    .map(|_| ())
            });
            if let Err(error) = result {
                reason = RejectReason::Grammar(error);
                break;
            }
            checkpoint = trial;
            accepted += 1;
        }
        if accepted == draft.len {
            *gate = checkpoint;
            return VerifyVerdict::Accepted;
        }
        self.rejections = self.rejections.saturating_add(1);
        if accepted == 0 {
            VerifyVerdict::Rejected(reason)
        } else {
            *gate = checkpoint;
            VerifyVerdict::TrimmedAt(accepted)
        }
    }

    fn reject(&mut self, reason: RejectReason) -> VerifyVerdict {
        self.rejections = self.rejections.saturating_add(1);
        VerifyVerdict::Rejected(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn low_evidence_trims_prefix_then_forces_single_step() {
        let mut verifier = SpeculativeVerifier::new(VerifierConfig {
            max_retries: 1,
            ..VerifierConfig::default()
        });
        let mut gate = ChunkGate::new(4);
        let mut span = DraftSpan::default();
        span.push(1, TokenEvidence::FALLBACK).unwrap();
        span.push(
            2,
            TokenEvidence {
                confidence: 0.01,
                margin: -0.2,
            },
        )
        .unwrap();
        assert_eq!(
            verifier.verify(&span, &mut gate, false, |_| Some("text")),
            VerifyVerdict::TrimmedAt(1)
        );
        assert_eq!(verifier.draft_limit(), 1);
        assert_eq!(
            verifier.verify(&span, &mut gate, false, |_| Some("text")),
            VerifyVerdict::Rejected(RejectReason::SpanTooLong)
        );
        let mut fallback = DraftSpan::default();
        fallback.push(9, TokenEvidence::FALLBACK).unwrap();
        assert!(matches!(
            verifier.verify(&fallback, &mut gate, true, |_| Some("```rust")),
            VerifyVerdict::Rejected(_)
        ));
    }
}
