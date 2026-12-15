//! Package metadata inspection for Native boundary checks.

use std::path::Path;

use serde_json::Value;

use super::{
    Boundary,
    identity::{is_declaration, is_source, lexical},
    probe::{self, Probe},
};
use crate::Result;
use crate::module_path::{module_file_candidates, module_index_candidates};

impl Boundary<'_> {
    pub(super) fn check_package(
        &mut self,
        parent: &Path,
        package: &str,
        subpath: &str,
        from_declaration: bool,
        probe: Probe<'_>,
    ) -> Result<bool> {
        for directory in parent
            .ancestors()
            .filter(|directory| !directory.ends_with("node_modules"))
        {
            let package_dir = directory.join("node_modules").join(package);
            let base = if subpath.is_empty() {
                package_dir.clone()
            } else {
                package_dir.join(subpath)
            };
            let file_hit = self.check_candidates(&base, module_file_candidates, probe)?;
            if !self
                .metadata(&package_dir, probe)?
                .is_some_and(|metadata| metadata.is_dir)
            {
                if file_hit {
                    return Ok(true);
                }
                continue;
            }
            let package_hit = if let Some(metadata) = self.package_metadata(&package_dir, probe)? {
                self.check_manifest(&package_dir, subpath, &metadata, from_declaration, probe)?
            } else if subpath.is_empty() {
                self.check_candidates(&base, module_index_candidates, probe)?
            } else {
                self.check_base(&base, from_declaration, probe)?
            };
            if file_hit || package_hit {
                return Ok(true);
            }
            return Err(probe.error("could not verify the installed package entry", &package_dir));
        }
        Ok(false)
    }

    pub(super) fn check_manifest(
        &mut self,
        directory: &Path,
        subpath: &str,
        metadata: &Value,
        from_declaration: bool,
        probe: Probe<'_>,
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
            found |= self.check_exports(directory, subpath, exports, from_declaration, probe)?;
        }
        if !subpath.is_empty() {
            return if metadata.get("exports").is_some() {
                Ok(found)
            } else {
                Ok(self.check_base(&directory.join(subpath), from_declaration, probe)? || found)
            };
        }
        if let Some(types) = types {
            let types = types
                .as_str()
                .ok_or_else(|| probe.error("invalid package types entry", &manifest))?;
            return Ok(
                self.check_entry_target(directory, types, from_declaration, probe)? || found,
            );
        }
        if let Some(main) = metadata.get("main").and_then(Value::as_str)
            && self.check_entry_target(directory, main, from_declaration, probe)?
        {
            return Ok(true);
        }
        Ok(self.check_candidates(directory, module_index_candidates, probe)? || found)
    }

    fn check_exports(
        &mut self,
        directory: &Path,
        subpath: &str,
        exports: &Value,
        from_declaration: bool,
        probe: Probe<'_>,
    ) -> Result<bool> {
        let manifest = directory.join("package.json");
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
        let mut found = false;
        for target in targets {
            found |= self.check_entry_target(directory, target, from_declaration, probe)?;
        }
        Ok(found)
    }

    pub(super) fn check_versioned_declarations(
        &mut self,
        directory: &Path,
        metadata: &Value,
        entry: &str,
        probe: Probe<'_>,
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

    pub(super) fn check_entry_target(
        &mut self,
        directory: &Path,
        target: &str,
        from_declaration: bool,
        probe: Probe<'_>,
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
        // Inspect one entry deep. Do not recurse into nested packages.
        let Some(metadata) = self.metadata(&path, probe)? else {
            return Ok(false);
        };
        if metadata.is_dir {
            if path != directory && self.metadata(&path.join("package.json"), probe)?.is_some() {
                return Err(probe.error("nested package entry requires compiler resolution", &path));
            }
            return self.check_candidates(&path, module_index_candidates, probe);
        }
        // Non-source package entries stay opaque for application importers. TypeScript may
        // resolve them without making them program members Native must authorize.
        Ok(!from_declaration && !is_source(&path) && metadata.is_file)
    }

    pub(super) fn metadata(
        &mut self,
        path: &Path,
        probe: Probe<'_>,
    ) -> Result<Option<probe::ProbeMetadata>> {
        probe::metadata(path, probe, &mut self.metadata_cache)
    }

    pub(super) fn package_metadata(
        &mut self,
        directory: &Path,
        probe: Probe<'_>,
    ) -> Result<Option<Value>> {
        probe::package_metadata(directory, probe, &mut self.metadata_cache)
    }
}

pub(super) fn package_specifier(specifier: &str) -> Option<(&str, &str)> {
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
