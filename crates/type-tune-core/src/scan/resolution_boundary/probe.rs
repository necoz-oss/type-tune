//! Filesystem probing and deterministic diagnostics for Native boundary checks.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{Result, TypeTuneError, config::read_package_json};

/// Scan-scoped filesystem identity used by boundary probes.
#[derive(Debug, Clone, Copy)]
pub(super) struct ProbeMetadata {
    pub(super) is_file: bool,
    pub(super) is_dir: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Probe<'a> {
    pub(super) importer: &'a str,
    pub(super) specifier: &'a str,
    pub(super) project_path: &'a str,
}

impl Probe<'_> {
    pub(super) fn error(&self, reason: impl std::fmt::Display, target: &Path) -> TypeTuneError {
        TypeTuneError::new(format!(
            "Native resolution rejected {:?} from {}: {reason} (target {}). {}",
            self.specifier,
            self.importer,
            target.to_string_lossy().replace('\\', "/"),
            bridge_guidance(self.project_path),
        ))
    }
}

pub(super) fn bridge_guidance(project_path: &str) -> String {
    format!(
        "For compiler resolution, run type-tune scan --project {project_path} --resolution-mode compiler-bridge."
    )
}

pub(super) fn metadata(
    path: &Path,
    probe: Probe<'_>,
    cache: &mut HashMap<PathBuf, Option<ProbeMetadata>>,
) -> Result<Option<ProbeMetadata>> {
    if let Some(cached) = cache.get(path) {
        return Ok(*cached);
    }
    let result = match fs::metadata(path) {
        Ok(metadata) => Ok(Some(ProbeMetadata {
            is_file: metadata.is_file(),
            is_dir: metadata.is_dir(),
        })),
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            verify_missing_candidate_path(path, probe)?;
            Ok(None)
        }
        Err(error) => Err(probe.error(error, path)),
    };
    if let Ok(value) = &result {
        cache.insert(path.to_path_buf(), *value);
    }
    result
}

/// A missing candidate is normal. A broken link on its path is not equivalent and must not
/// disappear during fallback.
fn verify_missing_candidate_path(path: &Path, probe: Probe<'_>) -> Result<()> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    ancestor.canonicalize().map_err(|error| {
                        probe.error(
                            format_args!("cannot resolve relevant symlink: {error}"),
                            ancestor,
                        )
                    })?;
                }
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => break,
            Err(error) => return Err(probe.error(error, ancestor)),
        }
    }
    Ok(())
}

pub(super) fn package_metadata(
    directory: &Path,
    probe: Probe<'_>,
    cache: &mut HashMap<PathBuf, Option<ProbeMetadata>>,
) -> Result<Option<Value>> {
    let path = directory.join("package.json");
    if metadata(&path, probe, cache)?.is_none() {
        return Ok(None);
    }
    let content = read_package_json(&path, true).map_err(|error| probe.error(error, &path))?;
    serde_json::from_str(content.trim_start_matches('\u{feff}'))
        .map(Some)
        .map_err(|error| probe.error(error, &path))
}
