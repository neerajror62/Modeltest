//! Phase 20 — Modular frozen-weight transformer block step with reusable bounded scratch buffers.
//! All weight slices are strictly immutable (`&[f32]`); zero in-place weight mutations allowed.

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

#[inline]
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

/// Numerically stable RMSNorm over a hidden state slice.
pub fn rms_norm(input: &[f32], gamma: &[f32], eps: f32, out: &mut [f32]) -> Result<(), String> {
    if input.len() != gamma.len() || input.len() != out.len() || input.is_empty() {
        return Err("RMSNorm dimension mismatch.".to_string());
    }
    let mean_sq = input.iter().map(|v| v * v).sum::<f32>() / (input.len() as f32);
    let inv_rms = 1.0 / (mean_sq + eps).sqrt();
    for ((dst, &x), &g) in out.iter_mut().zip(input.iter()).zip(gamma.iter()) {
        *dst = x * inv_rms * g;
    }
    Ok(())
}

fn matvec_frozen(matrix: &[f32], rows: usize, cols: usize, x: &[f32], out: &mut [f32]) -> Result<(), String> {
    if matrix.len() != rows * cols || x.len() != cols || out.len() != rows {
        return Err("Frozen projection dimension mismatch.".to_string());
    }
    for r in 0..rows {
        let row = &matrix[r * cols..(r + 1) * cols];
        let mut acc = 0.0f32;
        for (&w, &v) in row.iter().zip(x.iter()) {
            acc += w * v;
        }
        out[r] = acc;
    }
    Ok(())
}

/// Executes one frozen-weight transformer block step into `output` using reusable `scratch`.
pub fn run_transformer_block(
    cfg: &TransformerBlockConfig,
    weights: &FrozenBlockWeights<'_>,
    input: &[f32],
    scratch: &mut ScratchBuffers,
    output: &mut [f32],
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
    rms_norm(input, weights.attn_norm, cfg.rms_eps, &mut scratch.norm_buf)?;
    matvec_frozen(weights.attn_out_proj, h, h, &scratch.norm_buf, &mut scratch.attn_buf)?;
    for i in 0..h {
        output[i] = input[i] + scratch.attn_buf[i];
    }

    // 2. Pre-MLP RMSNorm + SwiGLU MLP step + residual add.
    rms_norm(output, weights.ffn_norm, cfg.rms_eps, &mut scratch.norm_buf)?;
    matvec_frozen(weights.mlp_gate_proj, f, h, &scratch.norm_buf, &mut scratch.gate_buf)?;
    matvec_frozen(weights.mlp_up_proj, f, h, &scratch.norm_buf, &mut scratch.up_buf)?;
    for i in 0..f {
        scratch.gate_buf[i] = silu(scratch.gate_buf[i]) * scratch.up_buf[i];
    }
    matvec_frozen(weights.mlp_down_proj, h, f, &scratch.gate_buf, &mut scratch.mlp_buf)?;
    for i in 0..h {
        output[i] += scratch.mlp_buf[i];
    }

    Ok(())
}
