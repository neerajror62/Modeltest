//! RAM-bounded, layer-addressed grouped KV storage. No allocation on a forward step.
use crate::rope_gqa::GqaMapping;
use crate::tensor_layout::{LayoutError, MemoryTier, RamAccounted};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttentionMode {
    FullWindow,
    PinnedAnchorPlusRing,
    CompactFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttentionError {
    InvalidDimensions,
    Overflow,
    Allocation,
    InvalidSlot,
}

#[derive(Clone, Copy)]
pub struct AttentionRequest {
    pub layer_count: usize,
    pub query_heads: usize,
    pub kv_heads: usize,
    pub head_width: usize,
    pub window: usize,
    pub pinned_anchors: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct AttentionPlan {
    mode: AttentionMode,
    mapping: GqaMapping,
    layers: usize,
    head_width: usize,
    slots: usize,
    pin_count: usize,
    kv_width: usize,
    bytes: u64,
}

impl AttentionPlan {
    pub fn build(request: AttentionRequest, available_bytes: u64) -> Result<Self, AttentionError> {
        let mapping = GqaMapping::new(request.query_heads, request.kv_heads)
            .map_err(|_| AttentionError::InvalidDimensions)?;
        if request.layer_count == 0 || request.head_width == 0 || request.window == 0 {
            return Err(AttentionError::InvalidDimensions);
        }
        let kv_width = request
            .kv_heads
            .checked_mul(request.head_width)
            .ok_or(AttentionError::Overflow)?;
        request
            .query_heads
            .checked_mul(request.head_width)
            .ok_or(AttentionError::Overflow)?;
        let bytes_per_slot = kv_width
            .checked_mul(request.layer_count)
            .and_then(|n| n.checked_mul(2 * size_of::<f32>()))
            .ok_or(AttentionError::Overflow)?;
        let affordable =
            usize::try_from(available_bytes / bytes_per_slot as u64).unwrap_or(usize::MAX);
        let slots = affordable.min(request.window);
        let pin_count = request.pinned_anchors.min(slots.saturating_sub(1));
        let mode = if slots == request.window {
            AttentionMode::FullWindow
        } else if slots >= 2 && pin_count == request.pinned_anchors {
            AttentionMode::PinnedAnchorPlusRing
        } else {
            AttentionMode::CompactFallback
        };
        let bytes = slots
            .checked_mul(bytes_per_slot)
            .ok_or(AttentionError::Overflow)? as u64;
        Ok(Self {
            mode,
            mapping,
            layers: request.layer_count,
            head_width: request.head_width,
            slots,
            pin_count,
            kv_width,
            bytes,
        })
    }

    pub fn mode(self) -> AttentionMode {
        self.mode
    }
    pub fn active_slots(self, layer: usize) -> Option<usize> {
        (layer < self.layers).then_some(self.slots)
    }
    pub fn pinned_slots(self) -> usize {
        self.pin_count
    }
    pub fn hidden_width(self) -> usize {
        self.mapping.num_q_heads * self.head_width
    }
    pub fn kv_width(self) -> usize {
        self.kv_width
    }
}

impl RamAccounted for AttentionPlan {
    fn memory_tier(&self) -> MemoryTier {
        MemoryTier::KvRing
    }
    fn resident_bytes(&self) -> Result<u64, LayoutError> {
        Ok(self.bytes)
    }
}

/// Cache for one layer. The planner charges the ceiling for all configured layers.
pub struct LayerAttention {
    plan: AttentionPlan,
    keys: Vec<f32>,
    values: Vec<f32>,
    pinned: usize,
    filled: usize,
    cursor: usize,
    started: bool,
}

impl LayerAttention {
    pub fn new(plan: AttentionPlan, layer: usize) -> Result<Self, AttentionError> {
        let slots = plan
            .active_slots(layer)
            .ok_or(AttentionError::InvalidSlot)?;
        let width = slots
            .checked_mul(plan.kv_width)
            .ok_or(AttentionError::Overflow)?;
        fn zeros(len: usize) -> Result<Vec<f32>, AttentionError> {
            let mut values = Vec::new();
            values
                .try_reserve_exact(len)
                .map_err(|_| AttentionError::Allocation)?;
            values.resize(len, 0.0);
            Ok(values)
        }
        Ok(Self {
            plan,
            keys: zeros(width)?,
            values: zeros(width)?,
            pinned: 0,
            filled: 0,
            cursor: 0,
            started: false,
        })
    }

    pub fn plan(&self) -> AttentionPlan {
        self.plan
    }

    fn range(&self, slot: usize) -> Result<std::ops::Range<usize>, AttentionError> {
        if slot >= self.plan.slots {
            return Err(AttentionError::InvalidSlot);
        }
        let start = slot
            .checked_mul(self.plan.kv_width)
            .ok_or(AttentionError::Overflow)?;
        let end = start
            .checked_add(self.plan.kv_width)
            .ok_or(AttentionError::Overflow)?;
        if end > self.keys.len() || end > self.values.len() {
            return Err(AttentionError::InvalidSlot);
        }
        Ok(start..end)
    }

    /// Write grouped K/V from a frozen block activation. Existing layouts have
    /// no separate K/V weights, so each group shares the mean of its query lanes.
    pub fn remember(&mut self, state: &[f32], pin: bool) -> Result<bool, AttentionError> {
        if state.len() != self.plan.hidden_width() {
            return Err(AttentionError::InvalidDimensions);
        }
        if self.plan.slots == 0 {
            return Ok(false);
        }
        let (slot, evicted) = if pin {
            if self.started || self.pinned >= self.plan.pin_count {
                return Err(AttentionError::InvalidSlot);
            }
            (self.pinned, false)
        } else {
            self.started = true;
            let ring = self.plan.slots - self.pinned;
            (self.pinned + self.cursor, self.filled == ring)
        };
        let range = self.range(slot)?;
        let width = self.plan.head_width;
        let group = self.plan.mapping.group_size;
        for (i, (k, v)) in self.keys[range.clone()]
            .iter_mut()
            .zip(&mut self.values[range])
            .enumerate()
        {
            let head = i / width;
            let lane = i % width;
            let stride = group * width;
            let from = head * stride;
            let mean = state[from..from + stride]
                .chunks_exact(width)
                .map(|query| f64::from(query[lane]))
                .sum::<f64>()
                / group as f64;
            *k = mean as f32;
            *v = mean as f32;
        }
        if pin {
            self.pinned += 1;
        } else {
            let ring = self.plan.slots - self.pinned;
            self.cursor = (self.cursor + 1) % ring;
            self.filled = self.filled.saturating_add(1).min(ring);
        }
        Ok(evicted)
    }

    /// Numerically stable scaled dot product against retained keys, without a logits buffer.
    pub fn attend(&self, query: &[f32], out: &mut [f32]) -> Result<(), AttentionError> {
        self.attend_with_pending(query, &[], out)
    }

    /// Include provisional span states without writing any unverified token to the ring.
    /// Pending entries logically overwrite the corresponding oldest ring slots.
    pub fn attend_with_pending(
        &self,
        query: &[f32],
        pending: &[f32],
        out: &mut [f32],
    ) -> Result<(), AttentionError> {
        let hidden = self.plan.hidden_width();
        if query.len() != hidden || out.len() != query.len() || pending.len() % hidden != 0 {
            return Err(AttentionError::InvalidDimensions);
        }
        out.fill(0.0);
        let width = self.plan.head_width;
        let ring_slots = self.plan.slots - self.pinned;
        if self.plan.slots == 0 {
            return Ok(());
        }
        let pending_count = pending.len() / hidden;
        let pending_start = pending_count.saturating_sub(ring_slots);
        let skip_old = self
            .filled
            .saturating_add(pending_count)
            .saturating_sub(ring_slots)
            .min(self.filled);
        let oldest = if self.filled < ring_slots {
            0
        } else {
            self.cursor
        };
        for (head, (q, dst)) in query
            .chunks_exact(width)
            .zip(out.chunks_exact_mut(width))
            .enumerate()
        {
            let (start, end) = self
                .plan
                .mapping
                .kv_slice_range(head, width, self.plan.kv_width)
                .map_err(|_| AttentionError::InvalidSlot)?;
            let group = self.plan.mapping.group_size;
            let from = start * group;
            let to = end * group;
            let mut max = f64::NEG_INFINITY;
            let mut total: f64 = 0.0;
            for slot in (0..self.pinned).chain(
                (skip_old..self.filled).map(|index| self.pinned + (oldest + index) % ring_slots),
            ) {
                let range = self.range(slot)?;
                let k = &self.keys[range.clone()][start..end];
                let v = &self.values[range][start..end];
                accumulate(q, dst, |i| k[i], |i| v[i], &mut max, &mut total)?;
            }
            for state in pending.chunks_exact(hidden).skip(pending_start) {
                let pooled = |i| {
                    (state[from..to]
                        .chunks_exact(width)
                        .map(|q| f64::from(q[i]))
                        .sum::<f64>()
                        / group as f64) as f32
                };
                accumulate(q, dst, pooled, pooled, &mut max, &mut total)?;
            }
        }
        Ok(())
    }

    pub fn reset_and_wipe(&mut self) {
        self.keys.fill(0.0);
        self.values.fill(0.0);
        self.pinned = 0;
        self.filled = 0;
        self.cursor = 0;
        self.started = false;
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

fn accumulate(
    query: &[f32],
    dst: &mut [f32],
    key: impl Fn(usize) -> f32,
    value: impl Fn(usize) -> f32,
    max: &mut f64,
    total: &mut f64,
) -> Result<(), AttentionError> {
    let score = query
        .iter()
        .enumerate()
        .map(|(i, &q)| f64::from(q) * f64::from(key(i)))
        .sum::<f64>()
        / (query.len() as f64).sqrt();
    if !score.is_finite() {
        return Err(AttentionError::InvalidDimensions);
    }
    let next_max = max.max(score);
    let old = *total * (*max - next_max).exp();
    let inc = (score - next_max).exp();
    *total = old + inc;
    for (i, acc) in dst.iter_mut().enumerate() {
        *acc = (f64::from(*acc) * (old / *total) + f64::from(value(i)) * (inc / *total)) as f32;
    }
    *max = next_max;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_downgrade_preserves_pins_and_bounds() {
        let request = AttentionRequest {
            layer_count: 2,
            query_heads: 2,
            kv_heads: 1,
            head_width: 2,
            window: 8,
            pinned_anchors: 1,
        };
        assert_eq!(
            AttentionPlan::build(request, 256).unwrap().mode(),
            AttentionMode::FullWindow
        );
        let plan = AttentionPlan::build(request, 64).unwrap();
        assert_eq!(plan.mode(), AttentionMode::PinnedAnchorPlusRing);
        assert_eq!(plan.active_slots(2), None);
        assert_eq!(
            AttentionPlan::build(request, 31).unwrap().mode(),
            AttentionMode::CompactFallback
        );
        let mut layer = LayerAttention::new(plan, 0).unwrap();
        assert!(!layer.remember(&[2.0; 4], true).unwrap());
        assert!(!layer.remember(&[4.0; 4], false).unwrap());
        assert!(layer.remember(&[6.0; 4], false).unwrap());
        let mut out = [0.0; 4];
        layer.attend(&[0.0; 4], &mut out).unwrap();
        assert_eq!(out, [4.0; 4]);
        layer.reset_and_wipe();
        layer.attend(&[0.0; 4], &mut out).unwrap();
        assert_eq!(out, [0.0; 4]);
    }
}
