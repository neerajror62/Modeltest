//! Phase 14 — Streaming offline artifact integrity verifier.
//! Checks existence, non-zero size, manifest registration, and SHA-256 digest
//! in fixed 64 KiB chunks so large models stay within low-RAM limits.

use crate::path_guard::{normalize_key, PathGuard};
use crate::quarantine_vault::is_quarantined_path;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const CHUNK_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestArtifactEntry {
    pub id: String,
    pub expected_sha256: String,
    pub expected_size_bytes: Option<u64>,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactManifest {
    pub schema_version: String,
    pub artifacts: HashMap<String, ManifestArtifactEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerifyFailureReason {
    PathBlocked,
    QuarantinedSource,
    MissingManifestEntry,
    FileMissing,
    NotAFile,
    EmptyFile,
    SizeMismatch,
    DigestMismatch,
    IoError,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactVerification {
    pub artifact_id: String,
    pub valid: bool,
    pub size_bytes: u64,
    pub failure_reason: Option<VerifyFailureReason>,
    pub user_notice: String,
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

fn compute_file_sha256_streaming(path: &Path) -> Result<(String, u64), std::io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut total: u64 = 0;

    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total += read as u64;
    }

    Ok((hex::encode(hasher.finalize()), total))
}

fn fail(id: &str, size_bytes: u64, reason: VerifyFailureReason, notice: &str) -> ArtifactVerification {
    ArtifactVerification {
        artifact_id: id.to_string(),
        valid: false,
        size_bytes,
        failure_reason: Some(reason),
        user_notice: notice.to_string(),
    }
}

/// Verifies an offline model, rulebook, or cache artifact before load or swap.
pub fn verify_artifact(
    guard: &PathGuard,
    manifest: &ArtifactManifest,
    artifact_id: &str,
    artifact_path: &Path,
) -> ArtifactVerification {
    let raw_path = artifact_path.to_string_lossy();
    if is_quarantined_path(&raw_path) || normalize_key(&raw_path).contains("/quarantine/") {
        return fail(
            artifact_id,
            0,
            VerifyFailureReason::QuarantinedSource,
            "Import rejected because the file is inside quarantine.",
        );
    }

    let check = guard.check_path(&raw_path);
    if !check.allowed {
        return fail(
            artifact_id,
            0,
            VerifyFailureReason::PathBlocked,
            "Import rejected because the file path is not allowed.",
        );
    }

    let entry = match manifest.artifacts.get(artifact_id) {
        Some(e) => e,
        None => {
            return fail(
                artifact_id,
                0,
                VerifyFailureReason::MissingManifestEntry,
                "Import rejected because the item is not listed in the offline manifest.",
            );
        }
    };

    let canon = Path::new(&check.canonical_path);
    let meta = match fs::metadata(canon) {
        Ok(m) => m,
        Err(_) => {
            return fail(
                artifact_id,
                0,
                VerifyFailureReason::FileMissing,
                "Import rejected because the file could not be found.",
            );
        }
    };

    if !meta.is_file() {
        return fail(
            artifact_id,
            0,
            VerifyFailureReason::NotAFile,
            "Import rejected because the target is not a regular file.",
        );
    }

    if meta.len() == 0 {
        return fail(
            artifact_id,
            0,
            VerifyFailureReason::EmptyFile,
            "Import rejected because the file is empty.",
        );
    }

    if let Some(expected_len) = entry.expected_size_bytes {
        if meta.len() != expected_len {
            return fail(
                artifact_id,
                meta.len(),
                VerifyFailureReason::SizeMismatch,
                "Import rejected because the file appears incomplete or modified.",
            );
        }
    }

    let (actual_digest, read_bytes) = match compute_file_sha256_streaming(canon) {
        Ok(res) => res,
        Err(_) => {
            return fail(
                artifact_id,
                meta.len(),
                VerifyFailureReason::IoError,
                "Import rejected because the file could not be read safely.",
            );
        }
    };

    if !constant_time_eq_hex(&actual_digest, &entry.expected_sha256) {
        return fail(
            artifact_id,
            read_bytes,
            VerifyFailureReason::DigestMismatch,
            "Import rejected because integrity verification failed.",
        );
    }

    ArtifactVerification {
        artifact_id: artifact_id.to_string(),
        valid: true,
        size_bytes: read_bytes,
        failure_reason: None,
        user_notice: "Artifact verified.".to_string(),
    }
}
