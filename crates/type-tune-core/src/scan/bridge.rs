//! Reconcile program evidence with the same resolver used by scan and rewrite.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
    time::Instant,
};

use crate::{
    Result,
    compiler_bridge::{self, EdgeKind, authorize_implementation, dunce_path, reject},
    config::{ProjectConfig, add_package_aliases, load_bridge_project_config},
    module_path::{
        resolve_relative_module_with_options,
        resolve_scoped_path_alias_with_base_url_and_module_suffixes,
    },
    source::{discover_scoped_analysis_files, is_vue_sfc_path},
};

use super::{ParsedProject, discovery::configured_source_paths, parse_project_files};

pub(super) struct VerifiedProject {
    pub config: ProjectConfig,
    pub sources: BTreeMap<String, String>,
    pub parsed: ParsedProject,
    pub fingerprint: String,
    pub duplicate_groups: Vec<crate::model::StructuralDuplicateGroup>,
    pub duplicate_function_groups: Vec<crate::model::DuplicateFunctionGroup>,
}

pub(super) fn verify(
    project: &Path,
    include_generated: bool,
    validate: bool,
    include_duplicates: bool,
) -> Result<VerifiedProject> {
    let preparation = Instant::now();
    let project = compiler_bridge::project_path(project)?;
    let root = project
        .parent()
        .ok_or_else(|| reject("missing project directory"))?;
    let mut config = load_bridge_project_config(&project)?;
    if dunce_path(config.project_root.clone()) != root {
        return Err(reject(
            "the Rust project boundary extends above the selected configuration directory.",
        ));
    }
    reject_framework_configuration(root)?;
    let discovered = discover_scoped_analysis_files(
        &config.project_root,
        include_generated,
        config.files.as_deref(),
        config.include.as_deref(),
        &config.exclude,
    )
    .map_err(reject)?;
    if discovered
        .iter()
        .any(|path| is_vue_sfc_path(&path.to_string_lossy()))
    {
        return Err(reject(
            "Vue source files and virtual Vue programs are unsupported.",
        ));
    }
    let selected = configured_source_paths(&config.project_root, &discovered, &config);
    if std::env::var_os("TYPE_TUNE_BRIDGE_TIMINGS").is_some() {
        eprintln!(
            "type-tune bridge preparation_ms={}",
            preparation.elapsed().as_millis()
        );
    }
    let mut evidence =
        compiler_bridge::run(&project, include_generated, validate, include_duplicates)?;
    let started = Instant::now();
    let files = evidence.implementation_sources(root, include_generated)?;
    for path in selected {
        let path = dunce_path(path);
        if !files.contains_key(&path) {
            return Err(reject(format!(
                "compiler program omitted a Rust project input: {}",
                path.display()
            )));
        }
    }
    let source_paths = files
        .values()
        .map(|(relative, _)| config.project_root.join(relative))
        .collect::<Vec<_>>();
    add_package_aliases(&mut config, &source_paths, true)?;
    let sources = files.into_values().collect::<Vec<_>>();
    let parsed = parse_project_files(&sources)?;
    if parsed.analyzed.len() != sources.len() || !parsed.limitations.is_empty() {
        return Err(reject(
            "Rust cannot represent the program's implementation sources.",
        ));
    }
    let paths = sources
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<HashSet<_>>();
    let resolve = |from: &str, specifier: &str| {
        resolve_relative_module_with_options(
            from,
            specifier,
            &paths,
            &config.root_dirs,
            &config.module_suffixes,
        )
        .or_else(|| {
            resolve_scoped_path_alias_with_base_url_and_module_suffixes(
                from,
                specifier,
                config.base_url.as_deref(),
                &config.explicit_paths,
                &config.package_aliases,
                &paths,
                &config.module_suffixes,
            )
        })
    };

    let mut native = BTreeMap::new();
    for file in &parsed.analyzed {
        let mut spans = BTreeSet::new();
        let imports = &file.parsed.import_analysis;
        for import in &imports.imports {
            spans.insert((
                import.module_specifier_start,
                EdgeKind::Import,
                &import.module_specifier,
            ));
        }
        for import in &imports.inline_type_imports {
            spans.insert((
                import.module_specifier_start,
                EdgeKind::ImportType,
                &import.module_specifier,
            ));
        }
        for export in &file.parsed.re_exports {
            spans.insert((
                export.module_specifier_start,
                EdgeKind::Export,
                &export.module_specifier,
            ));
        }
        for (_, kind, specifier) in spans {
            let item = (file.path.clone(), kind, specifier.clone());
            *native.entry(item).or_insert(0_u32) += 1;
        }
    }
    for edge in &evidence.edges {
        let from = relative_member(root, &edge.from, &paths);
        let to = relative_member(root, &edge.to, &paths);
        if let Some(from) = from {
            let item = (from.clone(), edge.kind, edge.specifier.clone());
            let count = native.get_mut(&item);
            if let Some(count) = count.filter(|count| **count > 0) {
                *count -= 1;
            } else if to.is_some() {
                return Err(reject(format!(
                    "unrepresentable compiler implementation edge in {from}: {:?}.",
                    edge.specifier
                )));
            }
            if resolve(&from, &edge.specifier) != to {
                return Err(reject(format!(
                    "compiler and Rust disagree about the implementation target of {:?} in {from}.",
                    edge.specifier
                )));
            }
        } else if to.is_some() {
            return Err(reject(format!(
                "declaration-mediated implementation edge cannot be represented: {} refers to {}.",
                edge.from.display(),
                edge.to.display()
            )));
        }
    }
    if let Some(((file, _, specifier), _)) = native.iter().find(|(_, count)| **count != 0) {
        return Err(reject(format!(
            "incomplete compiler graph for {specifier:?} in {file}."
        )));
    }
    let fingerprint = evidence.fingerprint(root, &project)?;
    if std::env::var_os("TYPE_TUNE_BRIDGE_TIMINGS").is_some() {
        eprintln!(
            "type-tune bridge reconciliation_ms={}",
            started.elapsed().as_millis()
        );
    }
    Ok(VerifiedProject {
        config,
        parsed,
        sources: sources.into_iter().collect(),
        fingerprint,
        duplicate_groups: evidence.duplicate_groups,
        duplicate_function_groups: evidence.duplicate_function_groups,
    })
}

fn relative_member(root: &Path, path: &Path, files: &HashSet<String>) -> Option<String> {
    authorize_implementation(root, path, true)
        .ok()
        .filter(|path| files.contains(path))
}

fn reject_framework_configuration(root: &Path) -> Result<()> {
    for entry in std::fs::read_dir(root).map_err(reject)? {
        let entry = entry.map_err(reject)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), ".nuxt" | ".output")
            || name.starts_with("nuxt.config.")
            || name.starts_with("vue.config.")
        {
            return Err(reject(format!(
                "Vue or Nuxt configuration {name} is unsupported."
            )));
        }
    }
    if root.components().any(|part| part.as_os_str() == ".nuxt") {
        return Err(reject("Nuxt-generated configurations are unsupported."));
    }
    Ok(())
}
