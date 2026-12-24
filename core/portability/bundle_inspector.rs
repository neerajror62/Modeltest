//! Phase 18 — Pre-unpack inspector for incoming offline bundles.
//! Rejects path traversal, symlink/junction escapes, disallowed target roots
//! (including `sources/`), duplicates, and tampered entries before unpacking.

use crate::bundle_builder::OfflineBundle;
use crate::path_guard::normalize_key;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const ALLOWED_TARGET_PREFIXES: &[&str] = &[
    "local_paths/workspaces/",
    "local_paths/rom_cache/",
];

const FORBIDDEN_TARGET_SEGMENTS: &[&str] = &[
    "sources",
    "local_paths/chat_memory",
    "local_paths/batch_plans",
    "local_paths/restricted_paths.json",
    "local_paths/transfers",
    "local_paths/quarantine",
    "local_paths/cleanup_logs",
    "local_paths/custom_phases",
    "local_paths/backups",
    "local_paths/mounts",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BundleRejectionReason {
    EmptyBundle,
    PathTraversal,
    AbsoluteOrDrivePath,
    SymlinkOrJunctionEscape,
    DisallowedTargetLayout,
    DuplicateEntry,
    TamperedContent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleInspection {
    pub valid: bool,
    pub entry_count: usize,
    pub reason: Option<BundleRejectionReason>,
    /// Short plain-language UI notice (no hashes or internal logs).
    pub user_notice: String,
}

fn has_traversal_or_absolute(raw: &str) -> Option<BundleRejectionReason> {
    if raw.is_empty() || raw.contains('\0') {
        return Some(BundleRejectionReason::PathTraversal);
    }
    let norm = raw.replace('\\', "/");
    if norm.starts_with('/') || norm.starts_with("//") {
        return Some(BundleRejectionReason::AbsoluteOrDrivePath);
    }
    let bytes = norm.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(BundleRejectionReason::AbsoluteOrDrivePath);
    }
    for segment in norm.split('/') {
        if segment == ".." || segment == "." || segment.is_empty() {
            return Some(BundleRejectionReason::PathTraversal);
        }
    }
    None
}

fn sha256_hex(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

fn constant_time_eq_hex(a: &str, b: &str) -> bool {
    let ab = a.trim().to_ascii_lowercase();
    let bb = b.trim().to_ascii_lowercase();
    if ab.len() != bb.len() || ab.len() != 64 {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in ab.bytes().zip(bb.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn reject(count: usize, reason: BundleRejectionReason, notice: &str) -> BundleInspection {
    BundleInspection {
        valid: false,
        entry_count: count,
        reason: Some(reason),
        user_notice: notice.to_string(),
    }
}

/// Pre-validates every entry of an incoming `OfflineBundle` prior to unpacking.
pub fn inspect_bundle(bundle: &OfflineBundle) -> BundleInspection {
    let count = bundle.entries.len();
    if count == 0 {
        return reject(
            0,
            BundleRejectionReason::EmptyBundle,
            "Import rejected because the bundle contains no files.",
        );
    }

    let mut seen = HashSet::new();
    for entry in &bundle.entries {
        if entry.is_symlink {
            return reject(
                count,
                BundleRejectionReason::SymlinkOrJunctionEscape,
                "Import rejected because links or junctions are not allowed inside bundles.",
            );
        }

        if let Some(reason) = has_traversal_or_absolute(&entry.relative_path) {
            return reject(
                count,
                reason,
                "Import rejected because a file path inside the bundle is unsafe.",
            );
        }

        let key = normalize_key(&entry.relative_path);
        if !seen.insert(key.clone()) {
            return reject(
                count,
                BundleRejectionReason::DuplicateEntry,
                "Import rejected because the bundle contains duplicate file entries.",
            );
        }

        let forbidden = FORBIDDEN_TARGET_SEGMENTS
            .iter()
            .any(|seg| key == *seg || key.starts_with(&format!("{seg}/")));
        let allowed_root = ALLOWED_TARGET_PREFIXES.iter().any(|p| key.starts_with(p));
        if forbidden || !allowed_root {
            return reject(
                count,
                BundleRejectionReason::DisallowedTargetLayout,
                "Import rejected because the bundle targets a protected or unsupported folder.",
            );
        }

        if entry.content.len() != entry.size_bytes {
            return reject(
                count,
                BundleRejectionReason::TamperedContent,
                "Import rejected because the bundle appears incomplete or altered.",
            );
        }

        let actual_digest = sha256_hex(&entry.content);
        if !constant_time_eq_hex(&actual_digest, &entry.sha256) {
            return reject(
                count,
                BundleRejectionReason::TamperedContent,
                "Import rejected because integrity verification failed.",
            );
        }
    }

    BundleInspection {
        valid: true,
        entry_count: count,
        reason: None,
        user_notice: format!("Bundle passed pre-check ({count} file(s))."),
    }
}
