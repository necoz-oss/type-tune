//! Filesystem safety and evidence persistence under `.type-tune/`.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use super::{EVIDENCE_DIR, EVIDENCE_FILE, VueCompilerEvidence};
use crate::{
    Result, TypeTuneError, path::normalize_project_path, vue_compiler_profile::ARTIFACT_HASH,
};

pub(super) fn canonicalize_root(project_root: &Path) -> Result<PathBuf> {
    fs::canonicalize(project_root).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve project root {}: {error}",
            project_root.display()
        ))
    })
}

pub(super) fn project_relative(root: &Path, path: &Path) -> Result<String> {
    let canonical = fs::canonicalize(path).map_err(|error| {
        TypeTuneError::new(format!("Could not resolve {}: {error}", path.display()))
    })?;
    let relative = canonical.strip_prefix(root).map_err(|_| {
        TypeTuneError::new(format!(
            "Path {} escapes project root {}",
            path.display(),
            root.display()
        ))
    })?;
    normalize_project_path(&relative.to_string_lossy().replace('\\', "/"))
}

pub(super) fn is_path_inside_root(root: &Path, path: &Path) -> Result<bool> {
    let canonical = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) => return Ok(false),
    };
    Ok(canonical.starts_with(root))
}

pub(super) fn path_exists_as_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

pub(super) fn prepare_evidence_directory(root: &Path) -> Result<PathBuf> {
    let evidence_dir = root.join(EVIDENCE_DIR);
    match fs::symlink_metadata(&evidence_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(TypeTuneError::new(format!(
                "Refusing to write Vue compiler evidence through symlink {}",
                evidence_dir.display()
            )));
        }
        Ok(metadata) if metadata.is_file() => {
            return Err(TypeTuneError::new(format!(
                "Refusing to use {} as evidence directory: path exists as a regular file",
                evidence_dir.display()
            )));
        }
        Ok(metadata) if metadata.is_dir() => {
            let canonical = fs::canonicalize(&evidence_dir).map_err(|error| {
                TypeTuneError::new(format!(
                    "Could not resolve evidence directory {}: {error}",
                    evidence_dir.display()
                ))
            })?;
            if !canonical.starts_with(root) {
                return Err(TypeTuneError::new(format!(
                    "Evidence directory {} escapes project root {}",
                    evidence_dir.display(),
                    root.display()
                )));
            }
            return Ok(canonical);
        }
        Ok(_) => {
            return Err(TypeTuneError::new(format!(
                "Refusing to use {} as evidence directory: unsupported file type",
                evidence_dir.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(TypeTuneError::new(format!(
                "Could not inspect {}: {error}",
                evidence_dir.display()
            )));
        }
    }

    fs::create_dir(&evidence_dir).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not create {}: {error}",
            evidence_dir.display()
        ))
    })?;
    let metadata = fs::symlink_metadata(&evidence_dir).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not revalidate {}: {error}",
            evidence_dir.display()
        ))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        let _ = fs::remove_dir(&evidence_dir);
        return Err(TypeTuneError::new(format!(
            "Evidence directory {} was replaced by an unsafe path during creation",
            evidence_dir.display()
        )));
    }
    let canonical = fs::canonicalize(&evidence_dir).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve evidence directory {}: {error}",
            evidence_dir.display()
        ))
    })?;
    if !canonical.starts_with(root) {
        let _ = fs::remove_dir(&evidence_dir);
        return Err(TypeTuneError::new(format!(
            "Evidence directory {} escapes project root {}",
            evidence_dir.display(),
            root.display()
        )));
    }
    Ok(canonical)
}

pub(super) fn install_controlled_driver(root: &Path, destination: &Path) -> Result<()> {
    reject_unsafe_destination(root, destination, "controlled Vue compiler driver")?;
    atomic_replace_file(
        root,
        destination,
        super::compiler::embedded_driver_source().as_bytes(),
        "controlled Vue compiler driver",
    )
}

pub(super) fn install_pinned_compiler(
    root: &Path,
    source: &Path,
    destination: &Path,
) -> Result<()> {
    reject_unsafe_destination(root, destination, "pinned Vue compiler artifact")?;
    let source_canonical = fs::canonicalize(source).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve compiler artifact {}: {error}",
            source.display()
        ))
    })?;
    if let Ok(dest_canonical) = fs::canonicalize(destination)
        && dest_canonical == source_canonical
    {
        // Source already is the pinned destination with verified bytes.
        return Ok(());
    }
    let bytes = fs::read(source).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read compiler artifact {}: {error}",
            source.display()
        ))
    })?;
    if format!("{:x}", Sha256::digest(&bytes)) != ARTIFACT_HASH {
        return Err(TypeTuneError::new(
            "Compiler artifact digest changed before it could be pinned under .type-tune",
        ));
    }
    atomic_replace_file(root, destination, &bytes, "pinned Vue compiler artifact")
}

fn reject_unsafe_destination(root: &Path, destination: &Path, label: &str) -> Result<()> {
    let parent = destination.parent().ok_or_else(|| {
        TypeTuneError::new(format!(
            "Could not determine parent for {label} {}",
            destination.display()
        ))
    })?;
    let parent_canonical = fs::canonicalize(parent).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve parent of {label} {}: {error}",
            destination.display()
        ))
    })?;
    if !parent_canonical.starts_with(root) {
        return Err(TypeTuneError::new(format!(
            "Refusing to write {label} outside project root: {}",
            destination.display()
        )));
    }
    match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(TypeTuneError::new(format!(
            "Refusing to write {label} through symlink {}",
            destination.display()
        ))),
        Ok(metadata) if metadata.is_dir() => Err(TypeTuneError::new(format!(
            "Refusing to write {label} over directory {}",
            destination.display()
        ))),
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(TypeTuneError::new(format!(
            "Refusing to write {label} over unsupported file type {}",
            destination.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Broken symlinks often report NotFound on some platforms via metadata; check read_link.
            if fs::read_link(destination).is_ok() {
                return Err(TypeTuneError::new(format!(
                    "Refusing to write {label} through broken symlink {}",
                    destination.display()
                )));
            }
            Ok(())
        }
        Err(error) => Err(TypeTuneError::new(format!(
            "Could not inspect {label} {}: {error}",
            destination.display()
        ))),
    }
}

fn atomic_replace_file(root: &Path, destination: &Path, bytes: &[u8], label: &str) -> Result<()> {
    reject_unsafe_destination(root, destination, label)?;
    let parent = destination.parent().expect("destination has parent");
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| TypeTuneError::new(format!("Could not read system clock: {error}")))?
        .as_nanos();
    let mut temporary = None;
    for attempt in 0..16 {
        let candidate = parent.join(format!(
            ".{}.{}-{attempt}.tmp",
            destination
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("evidence"),
            nonce
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&candidate);
                    return Err(TypeTuneError::new(format!(
                        "Could not stage {label}: {error}"
                    )));
                }
                temporary = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(TypeTuneError::new(format!(
                    "Could not create temporary file for {label}: {error}"
                )));
            }
        }
    }
    let temporary = temporary.ok_or_else(|| {
        TypeTuneError::new(format!(
            "Could not allocate a temporary file for {label} under {}",
            parent.display()
        ))
    })?;

    // Re-validate destination identity immediately before replacing.
    if let Err(error) = reject_unsafe_destination(root, destination, label) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    let replace = || {
        #[cfg(windows)]
        {
            if destination.exists() {
                fs::remove_file(destination)?;
            }
        }
        fs::rename(&temporary, destination)
    };
    if let Err(error) = replace() {
        let _ = fs::remove_file(&temporary);
        return Err(TypeTuneError::new(format!(
            "Could not install {label} at {}: {error}",
            destination.display()
        )));
    }
    // Confirm we did not land on a symlink alias.
    let metadata = fs::symlink_metadata(destination).map_err(|error| {
        TypeTuneError::new(format!("Could not revalidate installed {label}: {error}"))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        let _ = fs::remove_file(destination);
        return Err(TypeTuneError::new(format!(
            "Installed {label} at {} is not a regular file",
            destination.display()
        )));
    }
    let canonical = fs::canonicalize(destination).map_err(|error| {
        TypeTuneError::new(format!("Could not resolve installed {label}: {error}"))
    })?;
    if !canonical.starts_with(root) {
        let _ = fs::remove_file(destination);
        return Err(TypeTuneError::new(format!(
            "Installed {label} escapes project root"
        )));
    }
    Ok(())
}

pub(super) fn read_evidence_document(root: &Path) -> Result<VueCompilerEvidence> {
    let path = root.join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    if !path_exists_as_regular_file(&path) {
        return Err(TypeTuneError::new(format!(
            "Vue compiler evidence {} is missing or not a regular file",
            path.display()
        )));
    }
    let text = fs::read_to_string(&path).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read Vue compiler evidence {}: {error}",
            path.display()
        ))
    })?;
    serde_json::from_str(&text).map_err(|error| {
        TypeTuneError::new(format!(
            "Malformed Vue compiler evidence {}: {error}",
            path.display()
        ))
    })
}

pub(super) fn write_evidence_document(root: &Path, evidence: &VueCompilerEvidence) -> Result<()> {
    let path = root.join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    let text = serde_json::to_string_pretty(evidence).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not serialize Vue compiler evidence: {error}"
        ))
    })?;
    atomic_replace_file(
        root,
        &path,
        format!("{text}\n").as_bytes(),
        "Vue compiler evidence document",
    )
}
