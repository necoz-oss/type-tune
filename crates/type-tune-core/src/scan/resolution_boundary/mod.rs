//! Metadata-only implementation probes for imports that Native can identify.
//!
//! Responsibilities are split across:
//! - `mod` / traversal: dependency graph walk, source authorization, limits
//! - `package`: package metadata targets
//! - `probe`: filesystem probing and diagnostics
//! - `references`: triple-slash directive classification
//! - `identity`: path identity helpers

mod identity;
mod package;
mod probe;
mod references;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use identity::{is_declaration, is_javascript, is_json_module, is_source, lexical};
use package::package_specifier;
use probe::{Probe, ProbeMetadata};
use references::declaration_has_unsupported_reference;

use crate::{
    Result, TypeTuneError,
    config::ProjectConfig,
    module_path::{
        apply_module_suffix, module_file_candidates, module_index_candidates, path_alias_bases,
        relative_module_base, scoped_package_aliases,
    },
    module_specifier::is_relative_module_specifier,
    parser::parse_source,
    source::validate_discovery_path,
    vue::AnalyzedSource,
};

/// Deterministic bounds for declaration-mediated traversal in one Native scan.
const MAX_DECLARATIONS: usize = 10_000;
const MAX_DECLARATION_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_DECLARATION_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum DeclarationLimit {
    Count,
    FileBytes,
    TotalBytes,
}

fn declaration_limit(
    declaration_count: usize,
    file_bytes: u64,
    total_bytes: u64,
) -> Option<DeclarationLimit> {
    if declaration_count >= MAX_DECLARATIONS {
        return Some(DeclarationLimit::Count);
    }
    if file_bytes > MAX_DECLARATION_BYTES {
        return Some(DeclarationLimit::FileBytes);
    }
    if total_bytes.saturating_add(file_bytes) > MAX_TOTAL_DECLARATION_BYTES {
        return Some(DeclarationLimit::TotalBytes);
    }
    None
}

pub(super) fn check_import_boundaries(
    files: &[(String, String)],
    analyzed: &[AnalyzedSource],
    config: &ProjectConfig,
    include_generated: bool,
) -> Result<()> {
    let mut boundary = Boundary {
        config,
        included: files.iter().map(|(path, _)| path.as_str()).collect(),
        include_generated,
        declarations: BTreeSet::new(),
        pending: Vec::new(),
        total_declaration_bytes: 0,
        metadata_cache: HashMap::new(),
    };
    for source in analyzed {
        boundary.check(
            &config.project_root.join(&source.path),
            source.parsed.dependency_specifiers(),
        )?;
    }
    while let Some(path) = boundary.pending.pop() {
        let text = boundary.read_declaration(&path)?;
        if declaration_has_unsupported_reference(&text) {
            return Err(TypeTuneError::new(format!(
                "Native resolution cannot verify reference directives in declaration {}. For compiler resolution, run type-tune scan --project {} --resolution-mode compiler-bridge.",
                path.display(),
                boundary.config.project_path,
            )));
        }
        boundary.check(&path, parse_source(&text)?.dependency_specifiers())?;
    }
    Ok(())
}

struct Boundary<'a> {
    config: &'a ProjectConfig,
    included: HashSet<&'a str>,
    include_generated: bool,
    declarations: BTreeSet<PathBuf>,
    pending: Vec<PathBuf>,
    total_declaration_bytes: u64,
    metadata_cache: HashMap<PathBuf, Option<ProbeMetadata>>,
}

impl Boundary<'_> {
    fn read_declaration(&mut self, path: &Path) -> Result<String> {
        let metadata = fs::metadata(path).map_err(|error| {
            TypeTuneError::new(format!(
                "Could not read declaration {}: {error}",
                path.display()
            ))
        })?;
        let len = metadata.len();
        match declaration_limit(0, len, self.total_declaration_bytes) {
            Some(DeclarationLimit::FileBytes) => {
                return Err(TypeTuneError::new(format!(
                    "Native resolution refused declaration {}: file exceeds the {MAX_DECLARATION_BYTES}-byte limit. For compiler resolution, run type-tune scan --project {} --resolution-mode compiler-bridge.",
                    path.display(),
                    self.config.project_path,
                )));
            }
            Some(DeclarationLimit::TotalBytes) => {
                return Err(TypeTuneError::new(format!(
                    "Native resolution refused further declaration reads: total declaration bytes would exceed {MAX_TOTAL_DECLARATION_BYTES}. For compiler resolution, run type-tune scan --project {} --resolution-mode compiler-bridge.",
                    self.config.project_path,
                )));
            }
            Some(DeclarationLimit::Count) | None => {}
        }
        let text = fs::read_to_string(path).map_err(|error| {
            TypeTuneError::new(format!(
                "Could not read declaration {}: {error}",
                path.display()
            ))
        })?;
        self.total_declaration_bytes = self.total_declaration_bytes.saturating_add(len);
        Ok(text)
    }

    fn check<'a>(
        &mut self,
        importer: &Path,
        specifiers: impl Iterator<Item = &'a str>,
    ) -> Result<()> {
        let display = importer
            .strip_prefix(&self.config.project_root)
            .unwrap_or(importer);
        let display = display.to_string_lossy().replace('\\', "/");
        let project_path = self.config.project_path.clone();
        let declaration = is_declaration(importer);
        let parent = importer.parent().expect("importer has a parent");
        for specifier in specifiers.collect::<BTreeSet<_>>() {
            let probe = Probe {
                importer: &display,
                specifier,
                project_path: &project_path,
            };
            if specifier.contains('\\') {
                return Err(probe.error(
                    "escaped module specifier requires compiler resolution",
                    importer,
                ));
            }
            let bases = self.module_bases(importer, specifier);
            let mut found = false;
            // TypeScript path mappings and relative rootDirs alternatives are tried in order.
            // The first successfully resolved candidate is authoritative for the supported
            // subset; later alternatives are not fallbacks after a successful opaque or
            // authorized hit.
            for base in &bases {
                if self.check_base(base, declaration, probe)? {
                    found = true;
                    break;
                }
            }
            if !found && let Some((package, subpath)) = package_specifier(specifier) {
                found = self.check_package(parent, package, subpath, declaration, probe)?;
                if !found && !package.starts_with("@types/") {
                    let types_package = format!(
                        "@types/{}",
                        package.trim_start_matches('@').replace('/', "__")
                    );
                    found =
                        self.check_package(parent, &types_package, subpath, declaration, probe)?;
                }
            }
            if !found && !specifier.starts_with("node:") {
                let outside_base = bases
                    .iter()
                    .find(|base| !base.starts_with(&self.config.project_root));
                if declaration || outside_base.is_some() || specifier.starts_with('#') {
                    return Err(probe.error(
                        "could not verify the dependency target",
                        outside_base.map_or(importer, PathBuf::as_path),
                    ));
                }
            }
        }
        Ok(())
    }

    fn module_bases(&self, importer: &Path, specifier: &str) -> Vec<PathBuf> {
        let config = self.config;
        let root = &config.project_root;
        let mut bases = Vec::new();
        let relative = importer
            .strip_prefix(root)
            .ok()
            .map(|path| path.to_string_lossy().replace('\\', "/"));
        if is_relative_module_specifier(specifier) || Path::new(specifier).is_absolute() {
            bases.push(lexical(
                &importer
                    .parent()
                    .expect("importer has a parent")
                    .join(specifier),
            ));
            if let Some(relative) = &relative {
                for source_root in &config.root_dirs {
                    let inside = if source_root.is_empty() {
                        Some(relative.as_str())
                    } else {
                        relative
                            .strip_prefix(source_root)
                            .and_then(|path| path.strip_prefix('/'))
                    };
                    if let Some(base) =
                        inside.and_then(|path| relative_module_base(path, specifier))
                    {
                        bases.extend(
                            config
                                .root_dirs
                                .iter()
                                .map(|target| root.join(target).join(&base)),
                        );
                    }
                }
            }
        } else {
            let base_url = root.join(config.base_url.as_deref().unwrap_or_default());
            bases.extend(
                path_alias_bases(specifier, &config.explicit_paths)
                    .iter()
                    .map(|path| lexical(&base_url.join(path))),
            );
            if config.base_url.is_some() {
                bases.push(lexical(&base_url.join(specifier)));
            }
            if let Some(aliases) = relative
                .as_deref()
                .and_then(|path| scoped_package_aliases(path, &config.package_aliases))
            {
                bases.extend(
                    path_alias_bases(specifier, aliases)
                        .iter()
                        .map(|path| lexical(&base_url.join(path))),
                );
            }
        }
        bases
    }

    fn check_base(&mut self, base: &Path, declaration: bool, probe: Probe<'_>) -> Result<bool> {
        // TypeScript tries a directory's entry metadata before falling back to index.
        if self.check_candidates(base, module_file_candidates, probe)? {
            return Ok(true);
        }
        let Some(metadata) = self.metadata(base, probe)? else {
            return Ok(false);
        };
        if metadata.is_dir {
            if let Some(metadata) = self.package_metadata(base, probe)? {
                return self.check_manifest(base, "", &metadata, declaration, probe);
            }
            return self.check_candidates(base, module_index_candidates, probe);
        }
        self.accept_existing_file(base, metadata, declaration, probe)
    }

    /// Decide whether an on-disk non-directory that missed source candidate probes is safe.
    ///
    /// JavaScript and JSON can be TypeScript program members under `allowJs` /
    /// `resolveJsonModule`. When those flags are off, existing non-source files stay opaque for
    /// application importers. Package entry opacity is handled separately in `check_entry_target`.
    fn accept_existing_file(
        &mut self,
        path: &Path,
        metadata: ProbeMetadata,
        declaration: bool,
        probe: Probe<'_>,
    ) -> Result<bool> {
        if !metadata.is_file {
            return Ok(false);
        }
        if is_javascript(path) {
            if self.config.allow_js {
                self.check_source(path, metadata, probe)?;
                return Ok(true);
            }
            return Ok(!declaration);
        }
        if is_json_module(path) {
            if self.config.resolve_json_module {
                let real = path
                    .canonicalize()
                    .map_err(|error| probe.error(error, path))?;
                let root = &self.config.project_root;
                if !real.starts_with(root) || !path.starts_with(root) {
                    return Err(
                        probe.error("JSON module resolves outside the project boundary", &real)
                    );
                }
                return Err(
                    probe.error("JSON module dependency requires compiler resolution", &real)
                );
            }
            return Ok(!declaration);
        }
        Ok(!declaration)
    }

    fn check_candidates(
        &mut self,
        base: &Path,
        candidates: fn(&str) -> Vec<String>,
        probe: Probe<'_>,
    ) -> Result<bool> {
        let Some((parent, name)) = base
            .parent()
            .zip(base.file_name().and_then(|name| name.to_str()))
        else {
            return Ok(false);
        };
        let suffixes = &self.config.module_suffixes;
        let suffixes = if suffixes.is_empty() {
            &["".to_owned()][..]
        } else {
            suffixes.as_slice()
        };
        for candidate in candidates(name) {
            for suffix in suffixes {
                let path = parent.join(apply_module_suffix(&candidate, suffix));
                if is_source(&path)
                    && let Some(metadata) = self.metadata(&path, probe)?
                    && !metadata.is_dir
                {
                    self.check_source(&path, metadata, probe)?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn check_source(
        &mut self,
        path: &Path,
        metadata: ProbeMetadata,
        probe: Probe<'_>,
    ) -> Result<()> {
        let real = path
            .canonicalize()
            .map_err(|error| probe.error(error, path))?;
        if is_declaration(path) && is_declaration(&real) && metadata.is_file {
            self.enqueue_declaration(path, &real, probe)?;
            return Ok(());
        }
        let root = &self.config.project_root;
        if !real.starts_with(root) || !path.starts_with(root) {
            return Err(probe.error(
                "implementation source resolves outside the project boundary",
                &real,
            ));
        }
        if is_declaration(path) || !metadata.is_file {
            return Err(probe.error("unsupported source file identity", &real));
        }
        validate_discovery_path(root, path).map_err(|error| probe.error(error, &real))?;
        let relative = path.strip_prefix(root).expect("checked containment");
        let normalized = relative.to_string_lossy().replace('\\', "/");
        if !self.included.contains(normalized.as_str()) {
            if is_javascript(path) {
                return Err(probe.error(
                    "JavaScript implementation requires compiler resolution",
                    &real,
                ));
            }
            if !self.include_generated && crate::source::is_generated_path(relative) {
                return Err(probe.error(
                    "generated implementation requires --include-generated",
                    &real,
                ));
            }
            return Err(probe.error(
                "implementation source is outside the Native analysis set",
                &real,
            ));
        }
        Ok(())
    }

    fn enqueue_declaration(
        &mut self,
        requested: &Path,
        real: &Path,
        probe: Probe<'_>,
    ) -> Result<()> {
        if self.declarations.contains(real) {
            return Ok(());
        }
        let len = fs::metadata(real)
            .map_err(|error| probe.error(error, real))?
            .len();
        match declaration_limit(self.declarations.len(), len, self.total_declaration_bytes) {
            Some(DeclarationLimit::Count) => {
                return Err(probe.error(
                    format_args!(
                        "declaration traversal exceeds the {MAX_DECLARATIONS}-declaration limit"
                    ),
                    requested,
                ));
            }
            Some(DeclarationLimit::FileBytes) => {
                return Err(probe.error(
                    format_args!("declaration exceeds the {MAX_DECLARATION_BYTES}-byte limit"),
                    real,
                ));
            }
            Some(DeclarationLimit::TotalBytes) => {
                return Err(probe.error(
                    format_args!(
                        "declaration traversal exceeds the {MAX_TOTAL_DECLARATION_BYTES}-byte total limit"
                    ),
                    real,
                ));
            }
            None => {}
        }
        self.declarations.insert(real.to_path_buf());
        self.pending.push(real.to_path_buf());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DeclarationLimit, MAX_DECLARATION_BYTES, MAX_DECLARATIONS, MAX_TOTAL_DECLARATION_BYTES,
        declaration_limit,
    };

    #[test]
    fn declaration_limits_are_fail_closed_and_ordered() {
        assert_eq!(
            declaration_limit(MAX_DECLARATIONS, 1, 0),
            Some(DeclarationLimit::Count)
        );
        assert_eq!(
            declaration_limit(0, MAX_DECLARATION_BYTES + 1, 0),
            Some(DeclarationLimit::FileBytes)
        );
        assert_eq!(
            declaration_limit(0, 1, MAX_TOTAL_DECLARATION_BYTES),
            Some(DeclarationLimit::TotalBytes)
        );
        assert_eq!(declaration_limit(0, MAX_DECLARATION_BYTES, 0), None);
    }
}
