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
    collect_forbidden_names(root, root, &mut names)?;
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
    let mut names = Vec::new();
    collect_forbidden_names(root, root, &mut names)?;
    names.sort();
    Ok(names.into_iter().next().map(|entry| {
        entry
            .strip_prefix("present:")
            .unwrap_or(entry.as_str())
            .to_owned()
    }))
}

fn inspect_dir(directory: &Path) -> Result<fs::ReadDir> {
    #[cfg(test)]
    if inject::walk_failure() {
        return Err(TypeTuneError::new(format!(
            "Could not read {}: injected directory inspection failure",
            directory.display()
        )));
    }
    fs::read_dir(directory).map_err(|error| {
        TypeTuneError::new(format!("Could not read {}: {error}", directory.display()))
    })
}

fn read_inspected_text(root: &Path, path: &Path) -> Result<String> {
    let relative = project_relative(root, path)?;
    #[cfg(test)]
    if let Some(reason) = inject::read_failure(&relative) {
        return Err(TypeTuneError::new(reason));
    }
    let bytes = fs::read(path)
        .map_err(|error| TypeTuneError::new(format!("Could not read {relative}: {error}")))?;
    String::from_utf8(bytes)
        .map_err(|_| TypeTuneError::new(format!("{relative} is not valid UTF-8")))
}

fn collect_forbidden_names(root: &Path, directory: &Path, names: &mut Vec<String>) -> Result<()> {
    for entry in inspect_dir(directory)? {
        let entry = entry.map_err(|error| {
            TypeTuneError::new(format!("Could not read directory entry: {error}"))
        })?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "node_modules" || name == ".git" || name == EVIDENCE_DIR {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            TypeTuneError::new(format!("Could not stat {}: {error}", path.display()))
        })?;
        if metadata.file_type().is_symlink() {
            if is_forbidden_config_name(&name) {
                names.push(format!("present:{name}"));
            }
            continue;
        }
        if is_forbidden_config_name(&name) {
            let relative = project_relative(root, &path)?;
            names.push(format!("present:{relative}"));
        }
        if metadata.is_dir() {
            collect_forbidden_names(root, &path, names)?;
        }
    }
    Ok(())
}

const UNSUPPORTED_PACKAGE_NAMES: [&str; 8] = [
    "vite",
    "@vitejs/plugin-vue",
    "nuxt",
    "@nuxt/kit",
    "@vue/cli-service",
    "vue-loader",
    "@vue/compiler-sfc",
    "vue-template-compiler",
];

const COMPILER_REFERENCE_NEEDLES: [&str; 6] = [
    "@vue/compiler-dom",
    "@vue/compiler-sfc",
    "vue/compiler-sfc",
    "vue-template-compiler",
    "@vitejs/plugin-vue",
    "@vue/compiler-vue2",
];

/// Conservative rejection heuristic for known alternative compiler paths.
///
/// A match is sufficient to reject the controlled integration. Absence of a match is **not**
/// evidence that the project's build uses Type Tune's compiler invocation.
pub(super) fn find_unsupported_integration_input(root: &Path) -> Result<Option<String>> {
    if let Some(package) = find_unsupported_package_json(root, root)? {
        return Ok(Some(package));
    }
    find_compiler_reference(root, root)
}

fn find_unsupported_package_json(root: &Path, directory: &Path) -> Result<Option<String>> {
    if let Some(package) = unsupported_package_json(root, &directory.join("package.json"))? {
        return Ok(Some(package));
    }
    for entry in inspect_dir(directory)? {
        let entry = entry.map_err(|error| {
            TypeTuneError::new(format!("Could not read directory entry: {error}"))
        })?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "node_modules" || name == ".git" || name == EVIDENCE_DIR || name.starts_with('.')
        {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            TypeTuneError::new(format!("Could not stat {}: {error}", path.display()))
        })?;
        if metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && let Some(found) = find_unsupported_package_json(root, &path)?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn unsupported_package_json(root: &Path, path: &Path) -> Result<Option<String>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(TypeTuneError::new(format!(
                "Could not stat {}: {error}",
                path.display()
            )));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Ok(Some(
            "package.json is not a regular file; Type Tune does not follow it".into(),
        ));
    }
    let relative = project_relative(root, path)?;
    let text = read_inspected_text(root, path)?;
    let parsed: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            return Ok(Some(format!(
                "{relative} is malformed JSON ({error}); the controlled Vue compiler integration cannot bind project inputs"
            )));
        }
    };
    let Some(object) = parsed.as_object() else {
        return Ok(Some(format!(
            "{relative} is not a JSON object; the controlled Vue compiler integration cannot bind project inputs"
        )));
    };
    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let Some(value) = object.get(field) else {
            continue;
        };
        let Some(map) = value.as_object() else {
            return Ok(Some(format!(
                "{relative} {field} is not an object; the controlled Vue compiler integration cannot bind project inputs"
            )));
        };
        for name in UNSUPPORTED_PACKAGE_NAMES {
            if map.contains_key(name) {
                return Ok(Some(format!(
                    "{relative} {field} includes {name}, which implies an unsupported Vue build integration"
                )));
            }
        }
    }
    Ok(None)
}

fn find_compiler_reference(root: &Path, directory: &Path) -> Result<Option<String>> {
    for entry in inspect_dir(directory)? {
        let entry = entry.map_err(|error| {
            TypeTuneError::new(format!("Could not read directory entry: {error}"))
        })?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "node_modules" || name == ".git" || name == EVIDENCE_DIR || name.starts_with('.')
        {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            TypeTuneError::new(format!("Could not stat {}: {error}", path.display()))
        })?;
        if metadata.file_type().is_symlink() {
            return Ok(Some(format!(
                "refusing symlink while checking Vue compiler references: {}",
                path.display()
            )));
        }
        if metadata.is_dir() {
            if let Some(found) = find_compiler_reference(root, &path)? {
                return Ok(Some(found));
            }
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        let relative = project_relative(root, &path)?;
        if !is_scanned_source(&relative) {
            continue;
        }
        let text = read_inspected_text(root, &path)?;
        for needle in COMPILER_REFERENCE_NEEDLES {
            if text.contains(needle) {
                return Ok(Some(format!(
                    "{relative} references {needle}; the controlled Vue compiler integration does not observe project compiler calls"
                )));
            }
        }
    }
    Ok(None)
}

fn is_scanned_source(path: &str) -> bool {
    matches!(
        Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str()),
        Some("js" | "mjs" | "cjs" | "ts" | "tsx" | "vue" | "json")
    )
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
    let entries = inspect_dir(directory).map_err(|error| error.to_string())?;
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
    #[cfg(test)]
    if let Some(name) = path.file_name().and_then(|name| name.to_str())
        && let Some(reason) = inject::read_failure(name)
    {
        return Err(TypeTuneError::new(reason));
    }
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

#[cfg(test)]
pub(crate) mod inject {
    use std::cell::RefCell;

    thread_local! {
        static READ_FAILURE: RefCell<Option<String>> = const { RefCell::new(None) };
        static WALK_FAILURE: RefCell<bool> = const { RefCell::new(false) };
    }

    pub(crate) struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            READ_FAILURE.with(|slot| *slot.borrow_mut() = None);
            WALK_FAILURE.with(|slot| *slot.borrow_mut() = false);
        }
    }

    pub(crate) fn fail_reads_of(relative: &str) -> Guard {
        READ_FAILURE.with(|slot| {
            *slot.borrow_mut() = Some(format!(
                "Could not read {relative}: injected inspection failure"
            ));
        });
        Guard
    }

    pub(crate) fn fail_directory_walk() -> Guard {
        WALK_FAILURE.with(|slot| *slot.borrow_mut() = true);
        Guard
    }

    pub(super) fn read_failure(relative: &str) -> Option<String> {
        READ_FAILURE.with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|reason| reason.contains(relative))
                .cloned()
        })
    }

    pub(super) fn walk_failure() -> bool {
        WALK_FAILURE.with(|slot| *slot.borrow())
    }
}
