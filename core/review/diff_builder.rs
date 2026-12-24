//! Phase 13 — Clean before/after diff builder for user code review.
//! Generates deterministic line-level hunks with zero internal backend metadata.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDiff {
    pub relative_path: String,
    pub snapshot_id: Option<String>,
    pub additions: usize,
    pub deletions: usize,
    pub lines: Vec<DiffLine>,
}

/// Computes a clean line-by-line diff between `before` and `after` using LCS.
pub fn build_diff(
    relative_path: &str,
    snapshot_id: Option<String>,
    before: &str,
    after: &str,
) -> FileDiff {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let m = a.len();
    let n = b.len();

    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut lines = Vec::new();
    let mut i = 0;
    let mut j = 0;
    let mut additions = 0;
    let mut deletions = 0;

    while i < m && j < n {
        if a[i] == b[j] {
            lines.push(DiffLine {
                kind: DiffKind::Context,
                old_line: Some(i + 1),
                new_line: Some(j + 1),
                text: a[i].to_string(),
            });
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            lines.push(DiffLine {
                kind: DiffKind::Removed,
                old_line: Some(i + 1),
                new_line: None,
                text: a[i].to_string(),
            });
            deletions += 1;
            i += 1;
        } else {
            lines.push(DiffLine {
                kind: DiffKind::Added,
                old_line: None,
                new_line: Some(j + 1),
                text: b[j].to_string(),
            });
            additions += 1;
            j += 1;
        }
    }

    while i < m {
        lines.push(DiffLine {
            kind: DiffKind::Removed,
            old_line: Some(i + 1),
            new_line: None,
            text: a[i].to_string(),
        });
        deletions += 1;
        i += 1;
    }

    while j < n {
        lines.push(DiffLine {
            kind: DiffKind::Added,
            old_line: None,
            new_line: Some(j + 1),
            text: b[j].to_string(),
        });
        additions += 1;
        j += 1;
    }

    FileDiff {
        relative_path: relative_path.to_string(),
        snapshot_id,
        additions,
        deletions,
        lines,
    }
}
