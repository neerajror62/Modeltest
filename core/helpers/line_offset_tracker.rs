use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineDelta {
    pub file: String,
    pub start_row: usize,
    pub end_row: usize,
    pub delta: isize,
}

/// Computes exact line delta after a `patch_range` edit.
pub fn compute_delta(file: &str, start_row: usize, end_row: usize, replacement: &str) -> LineDelta {
    let old_lines = (end_row.saturating_sub(start_row) + 1) as isize;
    let new_lines = replacement.lines().count().max(1) as isize;
    LineDelta {
        file: file.into(),
        start_row,
        end_row,
        delta: new_lines - old_lines,
    }
}

pub fn shift_line(line: usize, event: &LineDelta) -> usize {
    if line > event.end_row {
        ((line as isize) + event.delta).max(1) as usize
    } else {
        line
    }
}
