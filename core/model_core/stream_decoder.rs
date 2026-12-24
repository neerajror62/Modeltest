//! Phase 21 — UTF-8 boundary-safe token-to-text streaming decoder with stop-sequence
//! matching and explicit `Pause` / `Shutdown` / `Cancel` hooks.

use crate::engine_runner::RunnerControlSignal;
use crate::tokenizer_engine::{TokenizerEngine, TokenizerError};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamEvent {
    Chunk(String),
    StopSequenceMatched(String),
    Paused,
    Shutdown,
    Cancelled,
    EndOfStream,
}

#[derive(Debug, Clone)]
pub struct StreamDecoder {
    pending_bytes: Vec<u8>,
    tail_text: String,
    stop_sequences: Vec<String>,
    max_stop_len: usize,
    emitted_tokens: usize,
    needs_space: bool,
    stopped: bool,
}

impl StreamDecoder {
    pub fn new(stop_sequences: Vec<String>) -> Self {
        let filtered: Vec<String> = stop_sequences
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        let max_stop_len = filtered.iter().map(|s| s.len()).max().unwrap_or(0);
        Self {
            pending_bytes: Vec::new(),
            tail_text: String::new(),
            stop_sequences: filtered,
            max_stop_len,
            emitted_tokens: 0,
            needs_space: false,
            stopped: false,
        }
    }

    pub fn emitted_tokens(&self) -> usize {
        self.emitted_tokens
    }

    /// Processes a single token ID against the control signal, preserving valid UTF-8
    /// boundaries and withholding any suffix that could match a stop sequence.
    pub fn push_token<F>(
        &mut self,
        tokenizer: &TokenizerEngine,
        token_id: u32,
        mut poll_control: F,
    ) -> Result<StreamEvent, TokenizerError>
    where
        F: FnMut() -> RunnerControlSignal,
    {
        if self.stopped {
            return Ok(StreamEvent::EndOfStream);
        }

        match poll_control() {
            RunnerControlSignal::Continue => {}
            RunnerControlSignal::Pause => {
                self.stopped = true;
                return Ok(StreamEvent::Paused);
            }
            RunnerControlSignal::Shutdown => {
                self.reset();
                self.stopped = true;
                return Ok(StreamEvent::Shutdown);
            }
            RunnerControlSignal::Cancel => {
                self.reset();
                self.stopped = true;
                return Ok(StreamEvent::Cancelled);
            }
        }

        let special = tokenizer.special_tokens();
        if token_id == special.eos_id {
            self.stopped = true;
            return Ok(StreamEvent::EndOfStream);
        }
        if token_id == special.pad_id || token_id == special.bos_id {
            return Ok(StreamEvent::Chunk(String::new()));
        }

        let piece = tokenizer.decode(&[token_id])?;
        if self.needs_space && !piece.is_empty() {
            self.pending_bytes.push(b' ');
        }
        self.pending_bytes.extend_from_slice(piece.as_bytes());
        self.needs_space = !piece.is_empty();
        self.emitted_tokens += 1;

        let valid_text = self.drain_valid_utf8();
        self.tail_text.push_str(&valid_text);

        if let Some((idx, seq)) = self.find_stop_sequence() {
            let safe_prefix = self.tail_text[..idx].to_string();
            self.tail_text.clear();
            self.pending_bytes.clear();
            self.stopped = true;
            if !safe_prefix.is_empty() {
                // Caller receives matched stop notice; reset internal buffer cleanly.
                let _ = safe_prefix;
            }
            return Ok(StreamEvent::StopSequenceMatched(seq));
        }

        // Hold back at most `max_stop_len - 1` trailing bytes on a valid char boundary
        // so partial stop sequences are never flashed to the UI.
        let emit = self.take_safe_prefix();
        Ok(StreamEvent::Chunk(emit))
    }

    /// Writes an already verified chunk without allocating or exposing partial output.
    /// The runner applies token stops and reserves the complete byte budget up front.
    pub(crate) fn append_verified(
        &mut self, tokenizer: &TokenizerEngine, ids: &[u32], output: &mut String,
    ) -> Result<(), TokenizerError> {
        let mut bytes = output.len();
        let mut space = !output.is_empty();
        for &id in ids {
            let piece = tokenizer.decoded_piece(id).ok_or(TokenizerError::TokenOutOfRange)?;
            if !piece.is_empty() {
                bytes = bytes.checked_add(piece.len() + usize::from(space)).ok_or(TokenizerError::BudgetExceeded)?;
                space = true;
            }
        }
        if bytes > output.capacity() { return Err(TokenizerError::BudgetExceeded); }
        for &id in ids {
            let piece = tokenizer.decoded_piece(id).ok_or(TokenizerError::TokenOutOfRange)?;
            if !piece.is_empty() {
                if !output.is_empty() { output.push(' '); }
                output.push_str(piece);
                self.emitted_tokens += 1;
            }
        }
        Ok(())
    }

    /// Flushes remaining buffered UTF-8 text when generation concludes normally.
    pub fn finish(&mut self) -> String {
        let valid_tail = self.drain_valid_utf8();
        self.tail_text.push_str(&valid_tail);
        self.pending_bytes.clear();
        self.stopped = true;
        std::mem::take(&mut self.tail_text)
    }

    /// Clears all buffered bytes on `Shutdown` or `Cancel`.
    pub fn reset(&mut self) {
        self.pending_bytes.clear();
        self.tail_text.clear();
        self.emitted_tokens = 0;
        self.needs_space = false;
        self.stopped = false;
    }

    fn drain_valid_utf8(&mut self) -> String {
        if self.pending_bytes.is_empty() {
            return String::new();
        }
        match std::str::from_utf8(&self.pending_bytes) {
            Ok(valid) => {
                let s = valid.to_string();
                self.pending_bytes.clear();
                s
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                if err.error_len().is_none() {
                    // Incomplete multi-byte UTF-8 sequence at the end; hold trailing bytes.
                    let s = String::from_utf8_lossy(&self.pending_bytes[..valid_up_to]).into_owned();
                    self.pending_bytes.drain(..valid_up_to);
                    s
                } else {
                    // Invalid byte sequence: emit safe prefix and drop malformed byte.
                    let drop_end = valid_up_to + err.error_len().unwrap_or(1);
                    let s = String::from_utf8_lossy(&self.pending_bytes[..valid_up_to]).into_owned();
                    self.pending_bytes.drain(..drop_end.min(self.pending_bytes.len()));
                    s
                }
            }
        }
    }

    fn find_stop_sequence(&self) -> Option<(usize, String)> {
        let mut earliest: Option<(usize, String)> = None;
        for seq in &self.stop_sequences {
            if let Some(pos) = self.tail_text.find(seq.as_str()) {
                match &earliest {
                    Some((best, _)) if pos >= *best => {}
                    _ => earliest = Some((pos, seq.clone())),
                }
            }
        }
        earliest
    }

    fn take_safe_prefix(&mut self) -> String {
        if self.max_stop_len <= 1 || self.tail_text.len() < self.max_stop_len {
            if self.max_stop_len <= 1 {
                return std::mem::take(&mut self.tail_text);
            }
            return String::new();
        }
        let mut split = self.tail_text.len().saturating_sub(self.max_stop_len - 1);
        while split > 0 && !self.tail_text.is_char_boundary(split) {
            split -= 1;
        }
        if split == 0 {
            return String::new();
        }
        let prefix = self.tail_text[..split].to_string();
        self.tail_text.drain(..split);
        prefix
    }
}
