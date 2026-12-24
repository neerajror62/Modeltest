//! Phase 20 — Read-only tensor layout descriptors, alignment checks, and RAM-budget validation.
//! Enforces frozen weights (read-only), checked byte bounds, and `Max RAM (MB)` ceilings.

use crate::path_guard::normalize_key;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TensorDType {
    F32,
    F16,
    BF16,
    Q8_0,
    Q5KM,
    Q4KM,
    Q4_0,
}

impl TensorDType {
    /// Approximate bytes per 32 elements for budget sanity checks.
    pub fn bytes_per_32_elements(&self) -> u64 {
        match self {
            TensorDType::F32 => 128,
            TensorDType::F16 | TensorDType::BF16 => 64,
            TensorDType::Q8_0 => 34,
            TensorDType::Q5KM => 22,
            TensorDType::Q4KM | TensorDType::Q4_0 => 18,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TensorDescriptor {
    pub name: String,
    pub layer_index: usize,
    pub dtype: TensorDType,
    pub shape: Vec<usize>,
    pub byte_offset: u64,
    pub byte_len: u64,
    pub alignment_bytes: u64,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShardDescriptor {
    pub shard_id: String,
    pub relative_path: String,
    pub total_bytes: u64,
    pub tensors: Vec<TensorDescriptor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelTensorLayout {
    pub model_id: String,
    pub hidden_dim: usize,
    pub ffn_dim: usize,
    pub num_layers: usize,
    pub num_heads: usize,
    pub shards: Vec<ShardDescriptor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutError {
    EmptyModelId,
    InvalidDimensions,
    EmptyShards,
    MutableTensorRejected,
    InvalidAlignment,
    UnalignedOffset,
    RangeOverflowOrOutOfBounds,
    OverlappingTensors,
    RamBudgetExceeded,
}

/// Hard-deny check ensuring `local_paths/models/weights_meta/` is never mounted
/// by compilers or injected into user prompts.
pub fn is_weights_meta_path(raw_path: &str) -> bool {
    let key = normalize_key(raw_path);
    key == "local_paths/models/weights_meta"
        || key.starts_with("local_paths/models/weights_meta/")
        || key.contains("/local_paths/models/weights_meta/")
}

impl ModelTensorLayout {
    pub fn total_weight_bytes(&self) -> Option<u64> {
        let mut sum: u64 = 0;
        for shard in &self.shards {
            sum = sum.checked_add(shard.total_bytes)?;
        }
        Some(sum)
    }
}

/// Validates read-only flags, alignment, non-overlapping shard offsets,
/// and total weight + scratch reserve bytes against `max_ram_mb`.
pub fn validate_layout_budget(
    layout: &ModelTensorLayout,
    max_ram_mb: u32,
    scratch_reserve_mb: u32,
) -> Result<u64, LayoutError> {
    if layout.model_id.trim().is_empty() {
        return Err(LayoutError::EmptyModelId);
    }
    if layout.hidden_dim == 0
        || layout.ffn_dim == 0
        || layout.num_layers == 0
        || layout.num_heads == 0
        || layout.hidden_dim % layout.num_heads != 0
    {
        return Err(LayoutError::InvalidDimensions);
    }
    if layout.shards.is_empty() {
        return Err(LayoutError::EmptyShards);
    }

    for shard in &layout.shards {
        let mut ranges: Vec<(u64, u64)> = Vec::with_capacity(shard.tensors.len());
        for t in &shard.tensors {
            if !t.read_only {
                return Err(LayoutError::MutableTensorRejected);
            }
            if t.alignment_bytes < 16 || !t.alignment_bytes.is_power_of_two() {
                return Err(LayoutError::InvalidAlignment);
            }
            if t.byte_offset % t.alignment_bytes != 0 {
                return Err(LayoutError::UnalignedOffset);
            }
            let end = t
                .byte_offset
                .checked_add(t.byte_len)
                .ok_or(LayoutError::RangeOverflowOrOutOfBounds)?;
            if end > shard.total_bytes || t.byte_len == 0 {
                return Err(LayoutError::RangeOverflowOrOutOfBounds);
            }
            ranges.push((t.byte_offset, end));
        }

        ranges.sort_by_key(|r| r.0);
        for pair in ranges.windows(2) {
            if pair[0].1 > pair[1].0 {
                return Err(LayoutError::OverlappingTensors);
            }
        }
    }

    let total_bytes = layout
        .total_weight_bytes()
        .ok_or(LayoutError::RangeOverflowOrOutOfBounds)?;
    let scratch_bytes = (scratch_reserve_mb as u64)
        .checked_mul(1024 * 1024)
        .ok_or(LayoutError::RamBudgetExceeded)?;
    let required_bytes = total_bytes
        .checked_add(scratch_bytes)
        .ok_or(LayoutError::RamBudgetExceeded)?;
    let budget_bytes = (max_ram_mb as u64)
        .checked_mul(1024 * 1024)
        .ok_or(LayoutError::RamBudgetExceeded)?;

    if budget_bytes == 0 || required_bytes > budget_bytes {
        return Err(LayoutError::RamBudgetExceeded);
    }

    Ok(total_bytes)
}
