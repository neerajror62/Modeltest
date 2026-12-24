//! Phase 20 — Modular frozen-weight transformer block step with reusable bounded scratch buffers.
//! All weight slices are strictly immutable (`&[f32]`); zero in-place weight mutations allowed.

use crate::attention_planner::LayerAttention;
use crate::fusion_kernels::{
    norm_activation, project, swiglu_in_place, Activation, NormActivation,
};
use crate::tensor_layout::{LayoutError, MemoryTier, RamAccounted};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{compiler_fence, Ordering};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerProjectionDesc {
    pub q_proj: String,
    pub k_proj: String,
    pub v_proj: String,
    pub o_proj: String,
    pub gate_proj: String,
    pub up_proj: String,
    pub down_proj: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransformerBlockConfig {
    pub hidden_dim: usize,
    pub ffn_dim: usize,
    pub rms_eps: f32,
}

/// Strictly immutable (frozen) layer weight references.
pub struct FrozenBlockWeights<'a> {
    pub attn_norm: &'a [f32],
    pub ffn_norm: &'a [f32],
    /// Row-major `hidden_dim x hidden_dim` projection weights.
    pub attn_out_proj: &'a [f32],
    /// Row-major `ffn_dim x hidden_dim` gate and up projections.
    pub mlp_gate_proj: &'a [f32],
    pub mlp_up_proj: &'a [f32],
    /// Row-major `hidden_dim x ffn_dim` down projection.
    pub mlp_down_proj: &'a [f32],
}

/// Reusable bounded scratch buffers avoiding per-step heap allocations.
pub struct ScratchBuffers {
    pub norm_buf: Vec<f32>,
    pub attn_buf: Vec<f32>,
    pub gate_buf: Vec<f32>,
    pub up_buf: Vec<f32>,
    pub mlp_buf: Vec<f32>,
}

impl ScratchBuffers {
    pub fn allocate(hidden_dim: usize, ffn_dim: usize) -> Self {
        Self {
            norm_buf: vec![0.0; hidden_dim],
            attn_buf: vec![0.0; hidden_dim],
            gate_buf: vec![0.0; ffn_dim],
            up_buf: vec![0.0; ffn_dim],
            mlp_buf: vec![0.0; hidden_dim],
        }
    }

    pub fn byte_len(&self) -> usize {
        (self.norm_buf.len()
            + self.attn_buf.len()
            + self.gate_buf.len()
            + self.up_buf.len()
            + self.mlp_buf.len())
            * std::mem::size_of::<f32>()
    }

    /// Zeroes all temporary activation buffers on pause/cancel/shutdown.
    pub fn zero_all(&mut self) {
        for slice in [
            self.norm_buf.as_mut_slice(),
            self.attn_buf.as_mut_slice(),
            self.gate_buf.as_mut_slice(),
            self.up_buf.as_mut_slice(),
            self.mlp_buf.as_mut_slice(),
        ] {
            for v in slice.iter_mut() {
                *v = 0.0;
            }
        }
        compiler_fence(Ordering::SeqCst);
    }
}

/// RMSNorm over a hidden state slice using the reusable output buffer.
pub fn rms_norm(input: &[f32], gamma: &[f32], eps: f32, out: &mut [f32]) -> Result<(), String> {
    norm_activation(
        NormActivation {
            epsilon: eps,
            activation: Activation::Identity,
        },
        input,
        gamma,
        out,
    )
}

/// Executes one frozen-weight transformer block step into `output` using reusable `scratch`.
pub fn run_transformer_block(
    cfg: &TransformerBlockConfig,
    weights: &FrozenBlockWeights<'_>,
    input: &[f32],
    scratch: &mut ScratchBuffers,
    output: &mut [f32],
) -> Result<(), String> {
    forward(cfg, weights, input, scratch, output, None)
}

/// Immutable forward descriptor and borrowed, already-budgeted attention state.
pub struct ForwardStep<'a> {
    pub config: &'a TransformerBlockConfig,
    pub attention: &'a LayerAttention,
    pub pending_states: &'a [f32],
    pub norm: NormActivation,
}

pub fn run_planned_transformer_block(
    step: &ForwardStep<'_>,
    weights: &FrozenBlockWeights<'_>,
    input: &[f32],
    scratch: &mut ScratchBuffers,
    output: &mut [f32],
) -> Result<(), String> {
    if step.attention.plan().hidden_width() != step.config.hidden_dim {
        return Err("Attention budget does not match the layer dimensions.".into());
    }
    forward(step.config, weights, input, scratch, output, Some(step))
}

fn forward(
    cfg: &TransformerBlockConfig,
    weights: &FrozenBlockWeights<'_>,
    input: &[f32],
    scratch: &mut ScratchBuffers,
    output: &mut [f32],
    planned: Option<&ForwardStep<'_>>,
) -> Result<(), String> {
    let h = cfg.hidden_dim;
    let f = cfg.ffn_dim;
    if input.len() != h || output.len() != h {
        return Err("Transformer block input/output mismatch.".to_string());
    }
    if scratch.norm_buf.len() != h
        || scratch.attn_buf.len() != h
        || scratch.gate_buf.len() != f
        || scratch.up_buf.len() != f
        || scratch.mlp_buf.len() != h
    {
        return Err("Scratch buffer dimensions do not match layer config.".to_string());
    }

    // 1. Pre-attention RMSNorm + frozen projection + residual add.
    let norm = planned.map_or(
        NormActivation {
            epsilon: cfg.rms_eps,
            activation: Activation::Identity,
        },
        |step| step.norm,
    );
    norm_activation(norm, input, weights.attn_norm, &mut scratch.norm_buf)?;
    if let Some(step) = planned {
        step.attention
            .attend_with_pending(
                &scratch.norm_buf,
                step.pending_states,
                &mut scratch.attn_buf,
            )
            .map_err(|_| "Attention step exceeded its planned bounds.")?;
        for (dst, &context) in scratch.norm_buf.iter_mut().zip(&scratch.attn_buf) {
            *dst += context * 0.125;
        }
    }
    project(
        weights.attn_out_proj,
        &scratch.norm_buf,
        &mut scratch.attn_buf,
    )?;
    for i in 0..h {
        output[i] = input[i] + scratch.attn_buf[i];
    }

    // 2. Pre-MLP RMSNorm + SwiGLU MLP step + residual add.
    norm_activation(norm, output, weights.ffn_norm, &mut scratch.norm_buf)?;
    project(
        weights.mlp_gate_proj,
        &scratch.norm_buf,
        &mut scratch.gate_buf,
    )?;
    project(weights.mlp_up_proj, &scratch.norm_buf, &mut scratch.up_buf)?;
    swiglu_in_place(&mut scratch.gate_buf, &scratch.up_buf)?;
    project(
        weights.mlp_down_proj,
        &scratch.gate_buf,
        &mut scratch.mlp_buf,
    )?;
    for i in 0..h {
        output[i] += scratch.mlp_buf[i];
        if !output[i].is_finite() {
            return Err("Residual exceeds numeric bounds.".into());
        }
    }

    Ok(())
}

impl RamAccounted for ScratchBuffers {
    fn memory_tier(&self) -> MemoryTier {
        MemoryTier::ScratchArena
    }
    fn resident_bytes(&self) -> Result<u64, LayoutError> {
        [
            self.norm_buf.capacity(),
            self.attn_buf.capacity(),
            self.gate_buf.capacity(),
            self.up_buf.capacity(),
            self.mlp_buf.capacity(),
        ]
        .into_iter()
        .try_fold(0u64, |bytes, len| {
            u64::try_from(len)
                .ok()
                .and_then(|n| n.checked_mul(size_of::<f32>() as u64))
                .and_then(|n| bytes.checked_add(n))
                .ok_or(LayoutError::RamBudgetExceeded)
        })
    }
}

impl FrozenBlockWeights<'_> {
    pub fn resident_bytes(&self) -> Option<u64> {
        [
            self.attn_norm.len(),
            self.ffn_norm.len(),
            self.attn_out_proj.len(),
            self.mlp_gate_proj.len(),
            self.mlp_up_proj.len(),
            self.mlp_down_proj.len(),
        ]
        .into_iter()
        .try_fold(0u64, |bytes, len| {
            bytes.checked_add(u64::try_from(len).ok()?.checked_mul(4)?)
        })
    }
}
