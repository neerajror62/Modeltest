//! Phase 21 — Rotary Position Embedding (RoPE) tables, frequency scaling, and
//! Grouped-Query Attention (GQA) KV-head mapping with strict bounds checks.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RopeGqaError {
    InvalidHeadDim,
    InvalidHeadCounts,
    InvalidBaseOrScale,
    InvalidMaxPositions,
    PositionOutOfBounds,
    QueryHeadOutOfBounds,
    SliceLengthMismatch,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RopeConfig {
    pub head_dim: usize,
    pub max_positions: usize,
    pub base: f32,
    pub linear_scale: f32,
}

impl Default for RopeConfig {
    fn default() -> Self {
        Self {
            head_dim: 64,
            max_positions: 2048,
            base: 10_000.0,
            linear_scale: 1.0,
        }
    }
}

/// Precomputed cos/sin rotary lookup tables bounded to `max_positions * (head_dim / 2)`.
#[derive(Debug, Clone)]
pub struct RopeTable {
    head_dim: usize,
    half_dim: usize,
    max_positions: usize,
    cos: Vec<f32>,
    sin: Vec<f32>,
}

impl RopeTable {
    pub fn build(cfg: RopeConfig) -> Result<Self, RopeGqaError> {
        if cfg.head_dim == 0 || cfg.head_dim % 2 != 0 {
            return Err(RopeGqaError::InvalidHeadDim);
        }
        if cfg.max_positions == 0 {
            return Err(RopeGqaError::InvalidMaxPositions);
        }
        if !cfg.base.is_finite()
            || cfg.base <= 1.0
            || !cfg.linear_scale.is_finite()
            || cfg.linear_scale <= 0.0
        {
            return Err(RopeGqaError::InvalidBaseOrScale);
        }

        let half_dim = cfg.head_dim / 2;
        let total = cfg
            .max_positions
            .checked_mul(half_dim)
            .ok_or(RopeGqaError::InvalidMaxPositions)?;
        let mut cos = Vec::with_capacity(total);
        let mut sin = Vec::with_capacity(total);

        let inv_scale = 1.0 / cfg.linear_scale;
        for pos in 0..cfg.max_positions {
            let scaled_pos = (pos as f32) * inv_scale;
            for i in 0..half_dim {
                let exponent = (2 * i) as f32 / (cfg.head_dim as f32);
                let inv_freq = cfg.base.powf(-exponent);
                let angle = scaled_pos * inv_freq;
                cos.push(angle.cos());
                sin.push(angle.sin());
            }
        }

        Ok(Self {
            head_dim: cfg.head_dim,
            half_dim,
            max_positions: cfg.max_positions,
            cos,
            sin,
        })
    }

    pub fn byte_len(&self) -> usize {
        (self.cos.len() + self.sin.len()) * std::mem::size_of::<f32>()
    }

    pub fn max_positions(&self) -> usize {
        self.max_positions
    }

    /// Applies RoPE rotation in place to a single attention head vector at `position`.
    pub fn apply_in_place(&self, position: usize, head: &mut [f32]) -> Result<(), RopeGqaError> {
        if position >= self.max_positions {
            return Err(RopeGqaError::PositionOutOfBounds);
        }
        if head.len() != self.head_dim {
            return Err(RopeGqaError::SliceLengthMismatch);
        }
        let base_idx = position * self.half_dim;
        for i in 0..self.half_dim {
            let c = self.cos[base_idx + i];
            let s = self.sin[base_idx + i];
            let x0 = head[2 * i];
            let x1 = head[2 * i + 1];
            head[2 * i] = x0 * c - x1 * s;
            head[2 * i + 1] = x0 * s + x1 * c;
        }
        Ok(())
    }
}

/// Validates and maps query heads onto grouped KV heads (`num_q_heads % num_kv_heads == 0`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct GqaMapping {
    pub num_q_heads: usize,
    pub num_kv_heads: usize,
    pub group_size: usize,
}

impl GqaMapping {
    pub fn new(num_q_heads: usize, num_kv_heads: usize) -> Result<Self, RopeGqaError> {
        if num_q_heads == 0 || num_kv_heads == 0 || num_q_heads < num_kv_heads {
            return Err(RopeGqaError::InvalidHeadCounts);
        }
        if num_q_heads % num_kv_heads != 0 {
            return Err(RopeGqaError::InvalidHeadCounts);
        }
        Ok(Self {
            num_q_heads,
            num_kv_heads,
            group_size: num_q_heads / num_kv_heads,
        })
    }

    /// Maps a query head index to its shared KV head index with bounds checking.
    pub fn kv_head_for_query(&self, q_head: usize) -> Result<usize, RopeGqaError> {
        if q_head >= self.num_q_heads {
            return Err(RopeGqaError::QueryHeadOutOfBounds);
        }
        Ok(q_head / self.group_size)
    }

    /// Computes element offset for a KV head slice inside a packed `[num_kv_heads, head_dim]` buffer.
    pub fn kv_slice_range(
        &self,
        q_head: usize,
        head_dim: usize,
        buffer_len: usize,
    ) -> Result<(usize, usize), RopeGqaError> {
        let kv_head = self.kv_head_for_query(q_head)?;
        let start = kv_head
            .checked_mul(head_dim)
            .ok_or(RopeGqaError::SliceLengthMismatch)?;
        let end = start
            .checked_add(head_dim)
            .ok_or(RopeGqaError::SliceLengthMismatch)?;
        if end > buffer_len {
            return Err(RopeGqaError::SliceLengthMismatch);
        }
        Ok((start, end))
    }
}
