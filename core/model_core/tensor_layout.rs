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

/// Storage ownership is explicit for inference, independently of the legacy shard format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryTier {
    FrozenRom,
    ScratchArena,
    KvRing,
}

pub const SIMD_ALIGNMENT: u64 = 64;

pub trait RamAccounted {
    fn memory_tier(&self) -> MemoryTier;
    fn resident_bytes(&self) -> Result<u64, LayoutError>;
}

/// Checked budget ledger. A reservation failure leaves its balances unchanged.
#[derive(Clone, Copy, Debug)]
pub struct RamBudget {
    limit: u64,
    charged: [u64; 3],
}

impl RamBudget {
    pub fn from_mib(max_ram_mb: u32) -> Self {
        Self {
            limit: u64::from(max_ram_mb) * 1024 * 1024,
            charged: [0; 3],
        }
    }

    pub fn reserve(&mut self, allocation: &impl RamAccounted) -> Result<(), LayoutError> {
        self.reserve_bytes(allocation.memory_tier(), allocation.resident_bytes()?)
    }

    pub fn reserve_bytes(&mut self, tier: MemoryTier, bytes: u64) -> Result<(), LayoutError> {
        if bytes > self.available() {
            return Err(LayoutError::RamBudgetExceeded);
        }
        let index = match tier {
            MemoryTier::FrozenRom => 0,
            MemoryTier::ScratchArena => 1,
            MemoryTier::KvRing => 2,
        };
        self.charged[index] += bytes;
        Ok(())
    }

    pub fn available(self) -> u64 {
        self.limit - self.charged.into_iter().sum::<u64>()
    }
}

impl RamAccounted for ModelTensorLayout {
    fn memory_tier(&self) -> MemoryTier {
        MemoryTier::FrozenRom
    }
    fn resident_bytes(&self) -> Result<u64, LayoutError> {
        self.total_weight_bytes()
            .ok_or(LayoutError::RangeOverflowOrOutOfBounds)
    }
}

/// Explicit stride descriptor for aligned views. Strides are expressed in bytes;
/// the innermost dimension is expressed in storage units (e.g. quantized blocks).
pub struct TensorViewLayout<'a> {
    pub tier: MemoryTier,
    pub shape: &'a [usize],
    pub byte_strides: &'a [u64],
    pub unit_bytes: u64,
    pub byte_offset: u64,
    pub read_only: bool,
}

impl TensorViewLayout<'_> {
    pub fn validate(&self, arena_bytes: u64) -> Result<(), LayoutError> {
        if self.byte_offset % SIMD_ALIGNMENT != 0 {
            return Err(LayoutError::UnalignedOffset);
        }
        if self.tier == MemoryTier::FrozenRom && !self.read_only {
            return Err(LayoutError::MutableTensorRejected);
        }
        if self.shape.is_empty()
            || self.shape.len() != self.byte_strides.len()
            || self.unit_bytes == 0
            || self.shape.contains(&0)
        {
            return Err(LayoutError::InvalidDimensions);
        }
        let span = self.shape.iter().zip(self.byte_strides).rev().try_fold(
            self.unit_bytes,
            |span, (&len, &stride)| {
                if stride < span || stride % self.unit_bytes != 0 {
                    return Err(LayoutError::InvalidDimensions);
                }
                let steps =
                    u64::try_from(len - 1).map_err(|_| LayoutError::RangeOverflowOrOutOfBounds)?;
                stride
                    .checked_mul(steps)
                    .and_then(|n| n.checked_add(span))
                    .ok_or(LayoutError::RangeOverflowOrOutOfBounds)
            },
        )?;
        if self
            .byte_offset
            .checked_add(span)
            .is_none_or(|end| end > arena_bytes)
        {
            return Err(LayoutError::RangeOverflowOrOutOfBounds);
        }
        Ok(())
    }
}

/// Stricter inference contract: validate storage alignment, layer indices and
/// minimum dense/quantized byte coverage without changing the older disk schema.
pub fn validate_inference_layout(
    layout: &ModelTensorLayout,
    max_ram_mb: u32,
) -> Result<(), LayoutError> {
    validate_layout_budget(layout, max_ram_mb, 0)?;
    for shard in &layout.shards {
        for tensor in &shard.tensors {
            if tensor.alignment_bytes < SIMD_ALIGNMENT {
                return Err(LayoutError::InvalidAlignment);
            }
            if tensor.layer_index >= layout.num_layers
                || tensor.shape.is_empty()
                || tensor.shape.contains(&0)
            {
                return Err(LayoutError::InvalidDimensions);
            }
            let quant = !matches!(
                tensor.dtype,
                TensorDType::F32 | TensorDType::F16 | TensorDType::BF16
            );
            let unit = if quant {
                tensor.dtype.bytes_per_32_elements()
            } else {
                tensor.dtype.bytes_per_32_elements() / 32
            };
            let (inner, outer) = tensor
                .shape
                .split_last()
                .ok_or(LayoutError::InvalidDimensions)?;
            let inner = if quant { inner.div_ceil(32) } else { *inner };
            let required = outer.iter().try_fold(
                u64::try_from(inner)
                    .ok()
                    .and_then(|n| n.checked_mul(unit))
                    .ok_or(LayoutError::RangeOverflowOrOutOfBounds)?,
                |n, &dim| {
                    u64::try_from(dim)
                        .ok()
                        .and_then(|d| n.checked_mul(d))
                        .ok_or(LayoutError::RangeOverflowOrOutOfBounds)
                },
            )?;
            if tensor.byte_len < required {
                return Err(LayoutError::RangeOverflowOrOutOfBounds);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tier_tests {
    use super::*;
    #[test]
    fn strided_views_reject_overlap_overflow_and_writable_rom() {
        let mut view = TensorViewLayout {
            tier: MemoryTier::FrozenRom,
            shape: &[2, 4],
            byte_strides: &[64, 4],
            unit_bytes: 4,
            byte_offset: 64,
            read_only: true,
        };
        assert_eq!(view.validate(144), Ok(()));
        assert_eq!(
            view.validate(143),
            Err(LayoutError::RangeOverflowOrOutOfBounds)
        );
        view.byte_strides = &[8, 4];
        assert_eq!(view.validate(144), Err(LayoutError::InvalidDimensions));
        view.read_only = false;
        assert_eq!(view.validate(144), Err(LayoutError::MutableTensorRejected));
    }
}
