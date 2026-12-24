//! Phase 21 — Block-quantized weight descriptors (Q4_0 / Q8_0 tags) and bounded
//! dequantize-into-scratch routines strictly respecting `Max RAM (MB)`.

use crate::tensor_layout::TensorDType;
use serde::{Deserialize, Serialize};

pub const QUANT_BLOCK_ELEMENTS: usize = 32;
pub const Q8_0_BLOCK_BYTES: usize = 34; // 2-byte scale (f16-style) + 32 x i8
pub const Q4_0_BLOCK_BYTES: usize = 18; // 2-byte scale (f16-style) + 16 packed nibble bytes

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuantFormat {
    Q8_0,
    Q4_0,
}

impl QuantFormat {
    pub fn block_bytes(&self) -> usize {
        match self {
            QuantFormat::Q8_0 => Q8_0_BLOCK_BYTES,
            QuantFormat::Q4_0 => Q4_0_BLOCK_BYTES,
        }
    }

    pub fn from_tensor_dtype(dtype: TensorDType) -> Option<Self> {
        match dtype {
            TensorDType::Q8_0 => Some(QuantFormat::Q8_0),
            TensorDType::Q4_0 | TensorDType::Q4KM => Some(QuantFormat::Q4_0),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuantBlockDescriptor {
    pub tensor_name: String,
    pub format: QuantFormat,
    pub block_count: usize,
    pub raw_byte_len: usize,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuantError {
    MutableBlockRejected,
    InvalidBlockLength,
    ScratchTooSmall,
    RamBudgetExceeded,
    IndexOutOfBounds,
}

/// Validates a quantized descriptor's read-only flag and exact byte length.
pub fn validate_quant_descriptor(desc: &QuantBlockDescriptor) -> Result<(), QuantError> {
    if !desc.read_only {
        return Err(QuantError::MutableBlockRejected);
    }
    let expected = desc
        .block_count
        .checked_mul(desc.format.block_bytes())
        .ok_or(QuantError::InvalidBlockLength)?;
    if desc.block_count == 0 || desc.raw_byte_len != expected {
        return Err(QuantError::InvalidBlockLength);
    }
    Ok(())
}

/// Checks whether dequantizing a bounded chunk of `block_count` blocks into `f32`
/// scratch memory fits within `max_ram_mb` given `already_used_bytes`.
pub fn check_dequant_scratch_budget(
    block_count: usize,
    already_used_bytes: u64,
    max_ram_mb: u32,
) -> Result<usize, QuantError> {
    let elements = block_count
        .checked_mul(QUANT_BLOCK_ELEMENTS)
        .ok_or(QuantError::RamBudgetExceeded)?;
    let scratch_bytes = (elements as u64)
        .checked_mul(std::mem::size_of::<f32>() as u64)
        .ok_or(QuantError::RamBudgetExceeded)?;
    let required = already_used_bytes
        .checked_add(scratch_bytes)
        .ok_or(QuantError::RamBudgetExceeded)?;
    let cap = (max_ram_mb as u64)
        .checked_mul(1024 * 1024)
        .ok_or(QuantError::RamBudgetExceeded)?;
    if cap == 0 || required > cap {
        return Err(QuantError::RamBudgetExceeded);
    }
    Ok(elements)
}

/// Decodes an IEEE-754 little-endian binary16 scale tag to `f32` with finite fallback.
#[inline]
fn decode_f16_le(lo: u8, hi: u8) -> f32 {
    let bits = u16::from_le_bytes([lo, hi]);
    let sign = ((bits >> 15) & 1) as u32;
    let exp = ((bits >> 10) & 0x1F) as i32;
    let mant = (bits & 0x03FF) as u32;

    let f = if exp == 0 {
        if mant == 0 {
            0.0f32
        } else {
            (mant as f32) * 2.0f32.powi(-24)
        }
    } else if exp == 31 {
        return 0.0;
    } else {
        let shifted = ((exp + 112) as u32) << 23 | (mant << 13);
        f32::from_bits(shifted)
    };
    if sign == 1 { -f } else { f }
}

/// Dequantizes a single Q8_0 block (34 bytes) into a caller-provided 32-element scratch slice.
pub fn dequant_q8_0_block_into(block: &[u8], scratch_out: &mut [f32]) -> Result<(), QuantError> {
    if block.len() != Q8_0_BLOCK_BYTES {
        return Err(QuantError::InvalidBlockLength);
    }
    if scratch_out.len() < QUANT_BLOCK_ELEMENTS {
        return Err(QuantError::ScratchTooSmall);
    }
    let scale = decode_f16_le(block[0], block[1]);
    for i in 0..QUANT_BLOCK_ELEMENTS {
        let q = block[2 + i] as i8;
        scratch_out[i] = (q as f32) * scale;
    }
    Ok(())
}

/// Dequantizes a single Q4_0 block (18 bytes) into a caller-provided 32-element scratch slice.
pub fn dequant_q4_0_block_into(block: &[u8], scratch_out: &mut [f32]) -> Result<(), QuantError> {
    if block.len() != Q4_0_BLOCK_BYTES {
        return Err(QuantError::InvalidBlockLength);
    }
    if scratch_out.len() < QUANT_BLOCK_ELEMENTS {
        return Err(QuantError::ScratchTooSmall);
    }
    let scale = decode_f16_le(block[0], block[1]);
    for i in 0..16 {
        let byte = block[2 + i];
        let lo = (byte & 0x0F) as i8 - 8;
        let hi = ((byte >> 4) & 0x0F) as i8 - 8;
        scratch_out[i] = (lo as f32) * scale;
        scratch_out[i + 16] = (hi as f32) * scale;
    }
    Ok(())
}

/// Dequantizes a bounded range of blocks into reusable `scratch_out` while verifying RAM caps.
pub fn dequant_range_into_scratch(
    format: QuantFormat,
    raw_bytes: &[u8],
    start_block: usize,
    block_count: usize,
    already_used_bytes: u64,
    max_ram_mb: u32,
    scratch_out: &mut [f32],
) -> Result<usize, QuantError> {
    let needed_elems = check_dequant_scratch_budget(block_count, already_used_bytes, max_ram_mb)?;
    if scratch_out.len() < needed_elems {
        return Err(QuantError::ScratchTooSmall);
    }

    let stride = format.block_bytes();
    let end_block = start_block
        .checked_add(block_count)
        .ok_or(QuantError::IndexOutOfBounds)?;
    let byte_end = end_block
        .checked_mul(stride)
        .ok_or(QuantError::IndexOutOfBounds)?;
    if byte_end > raw_bytes.len() {
        return Err(QuantError::IndexOutOfBounds);
    }

    for idx in 0..block_count {
        let src_start = (start_block + idx) * stride;
        let src = &raw_bytes[src_start..src_start + stride];
        let dst_start = idx * QUANT_BLOCK_ELEMENTS;
        let dst = &mut scratch_out[dst_start..dst_start + QUANT_BLOCK_ELEMENTS];
        match format {
            QuantFormat::Q8_0 => dequant_q8_0_block_into(src, dst)?,
            QuantFormat::Q4_0 => dequant_q4_0_block_into(src, dst)?,
        }
    }

    Ok(needed_elems)
}
