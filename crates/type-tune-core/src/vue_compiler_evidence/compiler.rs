//! Compiler artifact integrity checks used by evidence evaluation.
//!
//! Behavioral profile probing remains in [`crate::vue_compiler_profile`]. Validation reuses the
//! pinned artifact digest rather than re-running the Node probe.

use std::{fs::File, io::Read, path::Path};

use sha2::{Digest, Sha256};

use crate::{Result, TypeTuneError};

pub(super) fn artifact_digest(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|error| {
        TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
    })?;
    let mut bytes = Vec::new();
    file.take(100_001)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
        })?;
    if bytes.len() > 100_000 {
        return Err(TypeTuneError::new(format!(
            "Vue compiler artifact {} exceeds the evidence size limit",
            path.display()
        )));
    }
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}
