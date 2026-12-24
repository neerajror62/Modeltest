//! Phase 21 — Fixed-capacity KV ring buffer with deterministic wrap-around overwrite
//! and full zero-wipe reset when the engine transitions to `Off`.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{compiler_fence, Ordering};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KvRingError {
    ZeroCapacity,
    CapacityOverflow,
    SlotDimensionMismatch,
    SlotUnavailable,
}

#[derive(Debug, Clone)]
pub struct KvRingBuffer {
    capacity_slots: usize,
    kv_dim: usize,
    keys: Vec<f32>,
    values: Vec<f32>,
    write_cursor: usize,
    filled_slots: usize,
    total_written: u64,
}

impl KvRingBuffer {
    pub fn allocate(capacity_slots: usize, kv_dim: usize) -> Result<Self, KvRingError> {
        if capacity_slots == 0 || kv_dim == 0 {
            return Err(KvRingError::ZeroCapacity);
        }
        let total_elems = capacity_slots
            .checked_mul(kv_dim)
            .ok_or(KvRingError::CapacityOverflow)?;
        Ok(Self {
            capacity_slots,
            kv_dim,
            keys: vec![0.0; total_elems],
            values: vec![0.0; total_elems],
            write_cursor: 0,
            filled_slots: 0,
            total_written: 0,
        })
    }

    pub fn capacity(&self) -> usize {
        self.capacity_slots
    }

    pub fn len(&self) -> usize {
        self.filled_slots
    }

    pub fn is_empty(&self) -> bool {
        self.filled_slots == 0
    }

    pub fn byte_len(&self) -> usize {
        (self.keys.len() + self.values.len()) * std::mem::size_of::<f32>()
    }

    /// Writes one `(key, value)` pair at the deterministic ring cursor, overwriting
    /// the oldest slot once capacity is reached.
    pub fn push(&mut self, key: &[f32], value: &[f32]) -> Result<usize, KvRingError> {
        if key.len() != self.kv_dim || value.len() != self.kv_dim {
            return Err(KvRingError::SlotDimensionMismatch);
        }
        let slot = self.write_cursor;
        let offset = slot * self.kv_dim;
        self.keys[offset..offset + self.kv_dim].copy_from_slice(key);
        self.values[offset..offset + self.kv_dim].copy_from_slice(value);

        self.write_cursor = (self.write_cursor + 1) % self.capacity_slots;
        if self.filled_slots < self.capacity_slots {
            self.filled_slots += 1;
        }
        self.total_written = self.total_written.saturating_add(1);
        Ok(slot)
    }

    /// Returns `(key, value)` slices ordered from oldest retained slot (`age_idx = 0`)
    /// to newest retained slot (`age_idx = len() - 1`).
    pub fn get_oldest_first(&self, age_idx: usize) -> Result<(&[f32], &[f32]), KvRingError> {
        if age_idx >= self.filled_slots {
            return Err(KvRingError::SlotUnavailable);
        }
        let oldest = if self.filled_slots < self.capacity_slots {
            0
        } else {
            self.write_cursor
        };
        let slot = (oldest + age_idx) % self.capacity_slots;
        let offset = slot * self.kv_dim;
        Ok((
            &self.keys[offset..offset + self.kv_dim],
            &self.values[offset..offset + self.kv_dim],
        ))
    }

    /// Deterministically zeroes all key/value storage and resets cursors on engine `Off`.
    pub fn reset_and_wipe(&mut self) {
        for v in self.keys.iter_mut() {
            *v = 0.0;
        }
        for v in self.values.iter_mut() {
            *v = 0.0;
        }
        self.write_cursor = 0;
        self.filled_slots = 0;
        self.total_written = 0;
        compiler_fence(Ordering::SeqCst);
    }
}
