//! Metadata-only implementation probes for imports that Native can identify.

use std::{
    collections::{BTreeSet, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

use serde_json::Value;

use crate::{
    Result, TypeTuneError,
    config::{ProjectConfig, read_package_json},
    module_path::{
        apply_module_suffix, module_file_candidates, module_index_candidates, path_alias_bases,
        relative_module_base, scoped_package_aliases,
    },
    module_specifier::is_relative_module_specifier,
    parser::parse_source,
    source::validate_discovery_path,
    vue::AnalyzedSource,
};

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
    };
    for source in analyzed {
        boundary.check(
            &config.project_root.join(&source.path),
            source.parsed.dependency_specifiers(),
        )?;
    }
    while let Some(path) = boundary.pending.pop() {
        let text = fs::read_to_string(&path).map_err(|error| {
            TypeTuneError::new(format!(
                "Could not read declaration {}: {error}",
                path.display()
            ))
        })?;
        if text.lines().any(|line| {
            line.trim_start()
                .strip_prefix("///")
                .is_some_and(|comment| {
                    let comment = comment.trim_start();
                    comment
                        .strip_prefix("<reference")
                        .is_some_and(|attributes| {
                            !attributes.split_once('=').is_some_and(|(name, _)| {
                                matches!(name.trim(), "lib" | "no-default-lib")
                                    && !attributes.contains("path")
                                    && !attributes.contains("types")
                            })
                        })
                })
        }) {
            return Err(TypeTuneError::new(format!(
                "Native resolution cannot verify reference directives in declaration {}. {BRIDGE_GUIDANCE}",
                path.display(),
            )));
        }
        boundary.check(&path, parse_source(&text)?.dependency_specifiers())?;
    }
    Ok(())
}

const BRIDGE_GUIDANCE: &str = "For compiler resolution, run type-tune scan --project tsconfig.json --resolution-mode compiler-bridge.";

struct Boundary<'a> {
    config: &'a ProjectConfig,
    included: HashSet<&'a str>,
    include_generated: bool,
    declarations: BTreeSet<PathBuf>,
    pending: Vec<PathBuf>,
}

impl Boundary<'_> {
    fn check<'a>(
        &mut self,
        importer: &Path,
        specifiers: impl Iterator<Item = &'a str>,
    ) -> Result<()> {
        let display = importer
            .strip_prefix(&self.config.project_root)
            .unwrap_or(importer);
        let display = display.to_string_lossy().replace('\\', "/");
        let declaration = is_declaration(importer);
        let parent = importer.parent().expect("importer has a parent");
        for specifier in specifiers.collect::<BTreeSet<_>>() {
            let probe = Probe {
                importer: &display,
                specifier,
            };
            if specifier.contains('\\') {
                return Err(probe.error(
                    "escaped module specifier requires compiler resolution",
                    importer,
                ));
            }
            let bases = self.module_bases(importer, specifier);
            let mut found = false;
            for base in &bases {
                if self.check_base(base, declaration, &probe)? {
                    found = true;
                    break;
                }
            }
            if !found && let Some((package, subpath)) = package_specifier(specifier) {
                found = self.check_package(parent, package, subpath, declaration, &probe)?;
                if !found && !package.starts_with("@types/") {
                    let types_package = format!(
                        "@types/{}",
                        package.trim_start_matches('@').replace('/', "__")
                    );
                    found =
                        self.check_package(parent, &types_package, subpath, declaration, &probe)?;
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

    fn check_base(&mut self, base: &Path, declaration: bool, probe: &Probe<'_>) -> Result<bool> {
        // TypeScript tries a directory's entry metadata before falling back to index.
        if self.check_candidates(base, module_file_candidates, probe)? {
            return Ok(true);
        }
        let Some(metadata) = probe.metadata(base)? else {
            return Ok(false);
        };
        if metadata.is_dir() {
            if let Some(metadata) = probe.package_metadata(base)? {
                return self.check_manifest(base, "", &metadata, declaration, probe);
            }
            return self.check_candidates(base, module_index_candidates, probe);
        }
        Ok(!declaration)
    }

    fn check_candidates(
        &mut self,
        base: &Path,
        candidates: fn(&str) -> Vec<String>,
        probe: &Probe<'_>,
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
                    && let Some(metadata) = probe.metadata(&path)?
                    && !metadata.is_dir()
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
        metadata: fs::Metadata,
        probe: &Probe<'_>,
    ) -> Result<()> {
        let real = path
            .canonicalize()
            .map_err(|error| probe.error(error, path))?;
        if is_declaration(path) && is_declaration(&real) && metadata.is_file() {
            if self.declarations.insert(real.clone()) {
                self.pending.push(real);
            }
            return Ok(());
        }
        let root = &self.config.project_root;
        if !real.starts_with(root) || !path.starts_with(root) {
            return Err(probe.error(
                "implementation source resolves outside the project boundary",
                &real,
            ));
        }
        if is_declaration(path) || !metadata.is_file() {
            return Err(probe.error("unsupported source file identity", &real));
        }
        validate_discovery_path(root, path).map_err(|error| probe.error(error, &real))?;
        let relative = path.strip_prefix(root).expect("checked containment");
        let normalized = relative.to_string_lossy().replace('\\', "/");
        if !self.included.contains(normalized.as_str()) {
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

    fn check_package(
        &mut self,
        parent: &Path,
        package: &str,
        subpath: &str,
        declaration: bool,
        probe: &Probe<'_>,
    ) -> Result<bool> {
        for directory in parent
            .ancestors()
            .filter(|directory| !directory.ends_with("node_modules"))
        {
            let package = directory.join("node_modules").join(package);
            let base = if subpath.is_empty() {
                package.clone()
            } else {
                package.join(subpath)
            };
            let file = self.check_candidates(&base, module_file_candidates, probe)?;
            if !probe
                .metadata(&package)?
                .is_some_and(|metadata| metadata.is_dir())
            {
                if file {
                    return Ok(true);
                }
                continue;
            }
            let found = if let Some(metadata) = probe.package_metadata(&package)? {
                self.check_manifest(&package, subpath, &metadata, declaration, probe)?
            } else if subpath.is_empty() {
                self.check_candidates(&base, module_index_candidates, probe)?
            } else {
                self.check_base(&base, declaration, probe)?
            };
            if file || found {
                return Ok(true);
            }
            return Err(probe.error("could not verify the installed package entry", &package));
        }
        Ok(false)
    }

    fn check_manifest(
        &mut self,
        directory: &Path,
        subpath: &str,
        metadata: &Value,
        declaration: bool,
        probe: &Probe<'_>,
    ) -> Result<bool> {
        let manifest = directory.join("package.json");
        let types = metadata.get("types").or_else(|| metadata.get("typings"));
        let version_key = if subpath.is_empty() {
            types.and_then(Value::as_str).unwrap_or("index.d.ts")
        } else {
            subpath
        };
        let mut found =
            self.check_versioned_declarations(directory, metadata, version_key, probe)?;
        if let Some(exports) = metadata.get("exports") {
            let key = if subpath.is_empty() {
                ".".to_owned()
            } else {
                format!("./{subpath}")
            };
            let has_subpaths = exports
                .as_object()
                .is_some_and(|entries| entries.keys().any(|key| key.starts_with('.')));
            let entry = if has_subpaths {
                exports.get(&key)
            } else {
                subpath.is_empty().then_some(exports)
            };
            let mut targets = Vec::new();
            if !entry.is_some_and(|entry| exact_export_targets(entry, &mut targets))
                || targets.is_empty()
            {
                return Err(probe.error("package exports are ambiguous or unsupported", &manifest));
            }
            // Audit every exact condition target without selecting a compiler condition.
            for target in targets {
                found |= self.check_entry_target(directory, target, declaration, probe)?;
            }
        }
        if !subpath.is_empty() {
            return if metadata.get("exports").is_some() {
                Ok(found)
            } else {
                Ok(self.check_base(&directory.join(subpath), declaration, probe)? || found)
            };
        }
        if let Some(types) = types {
            let types = types
                .as_str()
                .ok_or_else(|| probe.error("invalid package types entry", &manifest))?;
            return Ok(self.check_entry_target(directory, types, declaration, probe)? || found);
        }
        if let Some(main) = metadata.get("main").and_then(Value::as_str)
            && self.check_entry_target(directory, main, declaration, probe)?
        {
            return Ok(true);
        }
        Ok(self.check_candidates(directory, module_index_candidates, probe)? || found)
    }

    fn check_versioned_declarations(
        &mut self,
        directory: &Path,
        metadata: &Value,
        entry: &str,
        probe: &Probe<'_>,
    ) -> Result<bool> {
        let Some(versions) = metadata.get("typesVersions") else {
            return Ok(false);
        };
        let unsupported = || {
            probe.error(
                "package typesVersions requires compiler resolution",
                &directory.join("package.json"),
            )
        };
        let mut found = false;
        // Inspect exact declaration redirects for every version without interpreting semver.
        // A wildcard or a redirect to any other kind of entry needs compiler evidence.
        for mappings in versions.as_object().ok_or_else(unsupported)?.values() {
            for (pattern, targets) in mappings.as_object().ok_or_else(unsupported)? {
                if pattern.contains('*') {
                    return Err(unsupported());
                }
                if pattern.trim_start_matches("./") != entry.trim_start_matches("./") {
                    continue;
                }
                for target in targets.as_array().ok_or_else(unsupported)? {
                    let target = target.as_str().ok_or_else(unsupported)?;
                    if !self.check_entry_target(directory, target, true, probe)?
                        || !is_declaration(Path::new(target))
                    {
                        return Err(unsupported());
                    }
                    found = true;
                }
            }
        }
        Ok(found)
    }

    fn check_entry_target(
        &mut self,
        directory: &Path,
        target: &str,
        declaration: bool,
        probe: &Probe<'_>,
    ) -> Result<bool> {
        if target.is_empty() || target.contains(['*', '\\', ':']) || Path::new(target).has_root() {
            return Err(probe.error(
                "unsupported package entry target",
                &directory.join("package.json"),
            ));
        }
        let path = lexical(&directory.join(target));
        if self.check_candidates(&path, module_file_candidates, probe)? {
            return Ok(true);
        }
        // Package metadata is inspected one entry deep. Avoid recursively interpreting a
        // directory target as another package or treating JavaScript as a declaration.
        let Some(metadata) = probe.metadata(&path)? else {
            return Ok(false);
        };
        if metadata.is_dir() {
            if path != directory && probe.metadata(&path.join("package.json"))?.is_some() {
                return Err(probe.error("nested package entry requires compiler resolution", &path));
            }
            return self.check_candidates(&path, module_index_candidates, probe);
        }
        Ok(!declaration && !is_source(&path) && metadata.is_file())
    }
}

struct Probe<'a> {
    importer: &'a str,
    specifier: &'a str,
}

impl Probe<'_> {
    fn error(&self, reason: impl std::fmt::Display, target: &Path) -> TypeTuneError {
        TypeTuneError::new(format!(
            "Native resolution rejected {:?} from {}: {reason} (target {}). {BRIDGE_GUIDANCE}",
            self.specifier,
            self.importer,
            target.to_string_lossy().replace('\\', "/"),
        ))
    }

    fn metadata(&self, path: &Path) -> Result<Option<fs::Metadata>> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(Some(metadata)),
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // A missing candidate is normal. A broken link on its path is not equivalent to
                // a missing candidate and must not disappear during fallback.
                for ancestor in path.ancestors() {
                    match fs::symlink_metadata(ancestor) {
                        Ok(metadata) => {
                            if metadata.file_type().is_symlink() {
                                ancestor.canonicalize().map_err(|error| {
                                    self.error(
                                        format_args!("cannot resolve relevant symlink: {error}"),
                                        ancestor,
                                    )
                                })?;
                            }
                            break;
                        }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(error) if error.kind() == io::ErrorKind::NotADirectory => break,
                        Err(error) => return Err(self.error(error, ancestor)),
                    }
                }
                Ok(None)
            }
            Err(error) => Err(self.error(error, path)),
        }
    }

    fn package_metadata(&self, directory: &Path) -> Result<Option<Value>> {
        let path = directory.join("package.json");
        if self.metadata(&path)?.is_none() {
            return Ok(None);
        }
        let content = read_package_json(&path, true).map_err(|error| self.error(error, &path))?;
        serde_json::from_str(content.trim_start_matches('\u{feff}'))
            .map(Some)
            .map_err(|error| self.error(error, &path))
    }
}

fn package_specifier(specifier: &str) -> Option<(&str, &str)> {
    if specifier.starts_with(['.', '/', '#'])
        || specifier.contains(':')
        || specifier
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    let mut slashes = specifier.match_indices('/');
    if specifier.starts_with('@') {
        slashes.next()?;
    }
    Some(slashes.next().map_or((specifier, ""), |(index, _)| {
        (&specifier[..index], &specifier[index + 1..])
    }))
}

fn exact_export_targets<'a>(entry: &'a Value, targets: &mut Vec<&'a str>) -> bool {
    match entry {
        Value::String(target) if target.starts_with("./") => {
            targets.push(target);
            true
        }
        Value::Object(conditions) => conditions
            .values()
            .all(|value| exact_export_targets(value, targets)),
        Value::Null => true,
        _ => false,
    }
}

fn is_declaration(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            [".d.ts", ".d.mts", ".d.cts"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        })
}

fn is_source(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("ts" | "tsx" | "mts" | "cts" | "vue")
    )
}

fn lexical(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            component => result.push(component),
        }
    }
    result
}
