//! Internal benchmarking and audit counters. No text payloads, identifiers,
//! serialization, Tauri commands or user-facing conversions.
use std::sync::Mutex;

const CAPACITY: usize = 64;

#[derive(Clone, Copy, Default)]
pub(crate) struct SpanMetrics {
    pub(crate) elapsed_micros: u32,
    pub(crate) retries: u16,
    pub(crate) evictions: u16,
}

impl SpanMetrics {
    /// Redaction by construction: quantize latency and saturate every counter.
    pub(crate) fn redact(latency: std::time::Duration, retries: usize, evictions: usize) -> Self {
        Self {
            elapsed_micros: (latency.as_micros().min(u128::from(u32::MAX)) as u32 / 100) * 100,
            retries: u16::try_from(retries).unwrap_or(u16::MAX),
            evictions: u16::try_from(evictions).unwrap_or(u16::MAX),
        }
    }
}

struct Ring {
    entries: [SpanMetrics; CAPACITY],
    cursor: usize,
    filled: usize,
}
impl Ring {
    const fn new() -> Self {
        Self {
            entries: [SpanMetrics {
                elapsed_micros: 0,
                retries: 0,
                evictions: 0,
            }; CAPACITY],
            cursor: 0,
            filled: 0,
        }
    }
    fn push(&mut self, metrics: SpanMetrics) {
        self.entries[self.cursor] = metrics;
        self.cursor = (self.cursor + 1) % CAPACITY;
        self.filled = (self.filled + 1).min(CAPACITY);
    }
    fn copy_to(&self, out: &mut [SpanMetrics]) -> usize {
        let len = out.len().min(self.filled);
        let from = (self.cursor + CAPACITY - len) % CAPACITY;
        for (i, slot) in out[..len].iter_mut().enumerate() {
            let entry = self.entries[(from + i) % CAPACITY];
            *slot = SpanMetrics {
                elapsed_micros: entry.elapsed_micros,
                retries: entry.retries,
                evictions: entry.evictions,
            };
        }
        len
    }
}

static BACKEND: Mutex<Ring> = Mutex::new(Ring::new());

pub(crate) fn record(metrics: SpanMetrics) {
    // Diagnostics never block inference or affect its outcome.
    if let Ok(mut ring) = BACKEND.try_lock() {
        ring.push(metrics);
    }
}

#[allow(dead_code)] // Backend benchmark/audit integration seam.
pub(crate) fn copy_recent_for_audit(out: &mut [SpanMetrics]) -> usize {
    BACKEND.lock().map_or(0, |ring| ring.copy_to(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_reports_latest_entries_in_order_after_wrap() {
        let mut ring = Ring::new();
        for i in 0..CAPACITY + 2 {
            ring.push(SpanMetrics::redact(
                std::time::Duration::from_micros(155),
                i,
                0,
            ));
        }
        let mut out = [SpanMetrics::default(); CAPACITY];
        assert_eq!(ring.copy_to(&mut out), CAPACITY);
        assert_eq!(out[0].retries, 2);
        assert_eq!(out[CAPACITY - 1].retries, CAPACITY as u16 + 1);
        assert_eq!(out[0].elapsed_micros, 100);
    }
}
