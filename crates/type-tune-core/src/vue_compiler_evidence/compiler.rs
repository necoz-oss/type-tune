//! Compiler artifact integrity checks used by evidence evaluation.
//!
//! Behavioral profile probing remains in [`crate::vue_compiler_profile`]. Validation reuses the
//! pinned artifact digest rather than re-running the Node probe.

use std::{fs::File, io::Read, path::Path};

use sha2::{Digest, Sha256};

use crate::{Result, TypeTuneError};

pub(super) fn artifact_digest(path: &Path) -> Result<String> {
    digest_limited(path, 100_000, "Vue compiler artifact")
}

pub(super) fn driver_digest(path: &Path) -> Result<String> {
    digest_limited(path, 100_000, "Vue compiler driver")
}

pub(super) fn embedded_driver_source() -> &'static str {
    include_str!("../../bridge/vue-controlled-compiler.mjs")
}

pub(super) fn embedded_driver_digest() -> String {
    format!("{:x}", Sha256::digest(embedded_driver_source().as_bytes()))
}

fn digest_limited(path: &Path, limit: u64, label: &str) -> Result<String> {
    let file = File::open(path).map_err(|error| {
        TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
    })?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
        })?;
    if bytes.len() as u64 > limit {
        return Err(TypeTuneError::new(format!(
            "{label} {} exceeds the evidence size limit",
            path.display()
        )));
    }
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}
