//! Dependency graph walk and source authorization for Native boundary checks.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use super::{
    Boundary,
    identity::{is_declaration, is_javascript, is_json_module, is_source, lexical},
    limits::{DeclarationLimit, declaration_limit},
    package::package_specifier,
    probe::{Probe, ProbeMetadata, bridge_guidance},
};
use crate::{
    Result, TypeTuneError,
    module_path::{
        apply_module_suffix, module_file_candidates, module_index_candidates, path_alias_bases,
        relative_module_base, scoped_package_aliases,
    },
    module_specifier::is_relative_module_specifier,
    source::validate_discovery_path,
};

/// Application importers may leave unknown non-source targets opaque. Declaration importers
/// must verify every dependency.
fn opaque_application_hit(from_declaration: bool) -> bool {
    !from_declaration
}

impl Boundary<'_> {
    pub(super) fn read_declaration(&mut self, path: &Path) -> Result<String> {
        let len = fs::metadata(path)
            .map_err(|error| self.declaration_io_error(path, error))?
            .len();
        if let Some(limit) = declaration_limit(0, len, self.total_declaration_bytes) {
            return Err(self.declaration_limit_error(path, limit));
        }
        let text =
            fs::read_to_string(path).map_err(|error| self.declaration_io_error(path, error))?;
        self.total_declaration_bytes = self.total_declaration_bytes.saturating_add(len);
        Ok(text)
    }

    pub(super) fn check<'a>(
        &mut self,
        importer: &Path,
        specifiers: impl Iterator<Item = &'a str>,
    ) -> Result<()> {
        let display = importer
            .strip_prefix(&self.config.project_root)
            .unwrap_or(importer)
            .to_string_lossy()
            .replace('\\', "/");
        let project_path = self.config.project_path.clone();
        let from_declaration = is_declaration(importer);
        let parent = importer.parent().expect("importer has a parent");

        for specifier in specifiers.collect::<BTreeSet<_>>() {
            self.check_specifier(
                importer,
                parent,
                &display,
                &project_path,
                from_declaration,
                specifier,
            )?;
        }
        Ok(())
    }

    fn check_specifier(
        &mut self,
        importer: &Path,
        parent: &Path,
        display: &str,
        project_path: &str,
        from_declaration: bool,
        specifier: &str,
    ) -> Result<()> {
        let probe = Probe {
            importer: display,
            specifier,
            project_path,
        };
        if specifier.contains('\\') {
            return Err(probe.error(
                "escaped module specifier requires compiler resolution",
                importer,
            ));
        }

        let bases = self.module_bases(importer, specifier);
        if self.resolve_module_bases(&bases, from_declaration, probe)? {
            return Ok(());
        }
        if self.resolve_package(parent, specifier, from_declaration, probe)? {
            return Ok(());
        }
        self.reject_unverified_dependency(importer, specifier, &bases, from_declaration, probe)
    }

    /// TypeScript tries alternatives in order. The first successful hit is authoritative.
    fn resolve_module_bases(
        &mut self,
        bases: &[PathBuf],
        from_declaration: bool,
        probe: Probe<'_>,
    ) -> Result<bool> {
        for base in bases {
            if self.check_base(base, from_declaration, probe)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn resolve_package(
        &mut self,
        parent: &Path,
        specifier: &str,
        from_declaration: bool,
        probe: Probe<'_>,
    ) -> Result<bool> {
        let Some((package, subpath)) = package_specifier(specifier) else {
            return Ok(false);
        };
        if self.check_package(parent, package, subpath, from_declaration, probe)? {
            return Ok(true);
        }
        if package.starts_with("@types/") {
            return Ok(false);
        }
        let types_package = format!(
            "@types/{}",
            package.trim_start_matches('@').replace('/', "__")
        );
        self.check_package(parent, &types_package, subpath, from_declaration, probe)
    }

    fn reject_unverified_dependency(
        &self,
        importer: &Path,
        specifier: &str,
        bases: &[PathBuf],
        from_declaration: bool,
        probe: Probe<'_>,
    ) -> Result<()> {
        if specifier.starts_with("node:") {
            return Ok(());
        }
        let outside_base = bases
            .iter()
            .find(|base| !base.starts_with(&self.config.project_root));
        let must_verify = from_declaration || outside_base.is_some() || specifier.starts_with('#');
        if must_verify {
            return Err(probe.error(
                "could not verify the dependency target",
                outside_base.map_or(importer, PathBuf::as_path),
            ));
        }
        Ok(())
    }

    fn module_bases(&self, importer: &Path, specifier: &str) -> Vec<PathBuf> {
        let relative = importer
            .strip_prefix(&self.config.project_root)
            .ok()
            .map(|path| path.to_string_lossy().replace('\\', "/"));
        if is_relative_module_specifier(specifier) || Path::new(specifier).is_absolute() {
            self.relative_module_bases(importer, specifier, relative.as_deref())
        } else {
            self.bare_module_bases(specifier, relative.as_deref())
        }
    }

    fn relative_module_bases(
        &self,
        importer: &Path,
        specifier: &str,
        relative_importer: Option<&str>,
    ) -> Vec<PathBuf> {
        let root = &self.config.project_root;
        let mut bases = vec![lexical(
            &importer
                .parent()
                .expect("importer has a parent")
                .join(specifier),
        )];
        let Some(relative_importer) = relative_importer else {
            return bases;
        };
        for source_root in &self.config.root_dirs {
            let inside = if source_root.is_empty() {
                Some(relative_importer)
            } else {
                relative_importer
                    .strip_prefix(source_root)
                    .and_then(|path| path.strip_prefix('/'))
            };
            let Some(base) = inside.and_then(|path| relative_module_base(path, specifier)) else {
                continue;
            };
            bases.extend(
                self.config
                    .root_dirs
                    .iter()
                    .map(|target| root.join(target).join(&base)),
            );
        }
        bases
    }

    fn bare_module_bases(&self, specifier: &str, relative_importer: Option<&str>) -> Vec<PathBuf> {
        let root = &self.config.project_root;
        let base_url = root.join(self.config.base_url.as_deref().unwrap_or_default());
        let mut bases = path_alias_bases(specifier, &self.config.explicit_paths)
            .iter()
            .map(|path| lexical(&base_url.join(path)))
            .collect::<Vec<_>>();
        if self.config.base_url.is_some() {
            bases.push(lexical(&base_url.join(specifier)));
        }
        if let Some(aliases) = relative_importer
            .and_then(|path| scoped_package_aliases(path, &self.config.package_aliases))
        {
            bases.extend(
                path_alias_bases(specifier, aliases)
                    .iter()
                    .map(|path| lexical(&base_url.join(path))),
            );
        }
        bases
    }

    pub(super) fn check_base(
        &mut self,
        base: &Path,
        from_declaration: bool,
        probe: Probe<'_>,
    ) -> Result<bool> {
        // TypeScript tries file candidates before directory index fallback.
        if self.check_candidates(base, module_file_candidates, probe)? {
            return Ok(true);
        }
        let Some(metadata) = self.metadata(base, probe)? else {
            return Ok(false);
        };
        if metadata.is_dir {
            if let Some(package) = self.package_metadata(base, probe)? {
                return self.check_manifest(base, "", &package, from_declaration, probe);
            }
            return self.check_candidates(base, module_index_candidates, probe);
        }
        self.accept_existing_file(base, metadata, from_declaration, probe)
    }

    /// Decide whether an on-disk file that missed TypeScript source probes is safe.
    ///
    /// Used for both relative/alias probes and package entry targets.
    ///
    /// JavaScript and JSON use the same authorization policy as direct imports: potential program
    /// members must be authorized; otherwise application importers may leave them opaque.
    pub(super) fn accept_existing_file(
        &mut self,
        path: &Path,
        metadata: ProbeMetadata,
        from_declaration: bool,
        probe: Probe<'_>,
    ) -> Result<bool> {
        if !metadata.is_file {
            return Ok(false);
        }
        if is_javascript(path) {
            return if self.config.javascript_may_be_program_member(path) {
                self.check_source(path, metadata, probe)?;
                Ok(true)
            } else {
                Ok(opaque_application_hit(from_declaration))
            };
        }
        if is_json_module(path) {
            return if self.config.json_may_be_program_member() {
                self.reject_json_module(path, probe)
            } else {
                Ok(opaque_application_hit(from_declaration))
            };
        }
        Ok(opaque_application_hit(from_declaration))
    }

    fn reject_json_module(&self, path: &Path, probe: Probe<'_>) -> Result<bool> {
        let real = path
            .canonicalize()
            .map_err(|error| probe.error(error, path))?;
        let root = &self.config.project_root;
        if !real.starts_with(root) || !path.starts_with(root) {
            return Err(probe.error("JSON module resolves outside the project boundary", &real));
        }
        Err(probe.error("JSON module dependency requires compiler resolution", &real))
    }

    pub(super) fn check_candidates(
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
        let default_suffix = [String::new()];
        let suffixes = if self.config.module_suffixes.is_empty() {
            &default_suffix[..]
        } else {
            self.config.module_suffixes.as_slice()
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
            return self.enqueue_declaration(path, &real, probe);
        }
        self.authorize_implementation(path, &real, metadata, probe)
    }

    fn authorize_implementation(
        &self,
        path: &Path,
        real: &Path,
        metadata: ProbeMetadata,
        probe: Probe<'_>,
    ) -> Result<()> {
        let root = &self.config.project_root;
        if !real.starts_with(root) || !path.starts_with(root) {
            return Err(probe.error(
                "implementation source resolves outside the project boundary",
                real,
            ));
        }
        if is_declaration(path) || !metadata.is_file {
            return Err(probe.error("unsupported source file identity", real));
        }
        validate_discovery_path(root, path).map_err(|error| probe.error(error, real))?;
        let relative = path.strip_prefix(root).expect("checked containment");
        let normalized = relative.to_string_lossy().replace('\\', "/");
        if self.included.contains(normalized.as_str()) {
            return Ok(());
        }
        if is_javascript(path) {
            return Err(probe.error(
                "JavaScript implementation requires compiler resolution",
                real,
            ));
        }
        if !self.include_generated && crate::source::is_generated_path(relative) {
            return Err(probe.error(
                "generated implementation requires --include-generated",
                real,
            ));
        }
        Err(probe.error(
            "implementation source is outside the Native analysis set",
            real,
        ))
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
        if let Some(limit) =
            declaration_limit(self.declarations.len(), len, self.total_declaration_bytes)
        {
            let target = match limit {
                DeclarationLimit::FileBytes | DeclarationLimit::TotalBytes => real,
                DeclarationLimit::Count => requested,
            };
            return Err(probe.error(limit.message(), target));
        }
        self.declarations.insert(real.to_path_buf());
        self.pending.push(real.to_path_buf());
        Ok(())
    }

    fn declaration_io_error(&self, path: &Path, error: impl std::fmt::Display) -> TypeTuneError {
        TypeTuneError::new(format!(
            "Could not read declaration {}: {error}",
            path.display()
        ))
    }

    fn declaration_limit_error(&self, path: &Path, limit: DeclarationLimit) -> TypeTuneError {
        TypeTuneError::new(format!(
            "Native resolution refused declaration {}: {}. {}",
            path.display(),
            limit.message(),
            bridge_guidance(&self.config.project_path),
        ))
    }
}
