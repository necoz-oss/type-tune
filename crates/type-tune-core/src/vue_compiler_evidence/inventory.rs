//! Vue SFC inventory and configuration digest calculation.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::Path,
};

use sha2::{Digest, Sha256};

use super::{
    EVIDENCE_DIR, FORBIDDEN_CONFIG_PREFIXES, FORBIDDEN_DIR_NAMES, VueSfcDigest,
    is_forbidden_config_name, persist::project_relative,
};
use crate::{Result, TypeTuneError, source::is_vue_sfc_path};

const MAX_SFC_BYTES: u64 = 2_000_000;

pub(super) fn configuration_input_digest(root: &Path) -> Result<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read project root {}: {error}",
            root.display()
        ))
    })? {
        let entry = entry.map_err(|error| {
            TypeTuneError::new(format!("Could not read project root entry: {error}"))
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_forbidden_config_name(&name) {
            names.push(format!("present:{name}"));
        }
    }
    // Record the supported absence set so adding a config file changes the digest.
    for prefix in FORBIDDEN_CONFIG_PREFIXES {
        names.push(format!("absent-prefix:{prefix}"));
    }
    for name in FORBIDDEN_DIR_NAMES {
        names.push(format!("absent-dir:{name}"));
    }
    names.sort();
    names.dedup();
    Ok(crate::hash::sha256(&names.join("\n")))
}

pub(super) fn find_forbidden_configuration(root: &Path) -> Result<Option<String>> {
    for entry in fs::read_dir(root).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read project root {}: {error}",
            root.display()
        ))
    })? {
        let entry = entry.map_err(|error| {
            TypeTuneError::new(format!("Could not read project root entry: {error}"))
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_forbidden_config_name(&name) {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

pub(super) fn inventory_vue_sfcs(root: &Path) -> std::result::Result<Vec<VueSfcDigest>, String> {
    let mut inventory = BTreeMap::new();
    collect_vue_sfcs(root, root, &mut inventory)?;
    Ok(inventory.into_values().collect())
}

fn collect_vue_sfcs(
    root: &Path,
    directory: &Path,
    inventory: &mut BTreeMap<String, VueSfcDigest>,
) -> std::result::Result<(), String> {
    let entries = fs::read_dir(directory).map_err(|error| {
        format!(
            "could not read directory {} while inventorying Vue SFCs: {error}",
            directory.display()
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("could not read directory entry: {error}"))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // Skip dependency and VCS trees before symlink checks so a linked node_modules is ignored
        // without following it or treating it as a project Vue source.
        if name == "node_modules" || name == ".git" || name == EVIDENCE_DIR || name.starts_with('.')
        {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("could not stat {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "refusing symlink while inventorying Vue sources: {}",
                path.display()
            ));
        }
        if metadata.is_dir() {
            collect_vue_sfcs(root, &path, inventory)?;
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        let relative = project_relative(root, &path).map_err(|error| error.to_string())?;
        if !is_vue_sfc_path(&relative) {
            continue;
        }
        let digest = hash_file_limited(&path).map_err(|error| error.to_string())?;
        inventory.insert(
            relative.clone(),
            VueSfcDigest {
                path: relative,
                sha256: digest,
            },
        );
    }
    Ok(())
}

fn hash_file_limited(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|error| {
        TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_SFC_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
        })?;
    if bytes.len() as u64 > MAX_SFC_BYTES {
        return Err(TypeTuneError::new(format!(
            "Vue SFC {} exceeds the evidence size limit",
            path.display()
        )));
    }
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}
