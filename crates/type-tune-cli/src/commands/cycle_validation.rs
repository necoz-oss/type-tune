//! Cycle diagnostics for the exact source overlay produced by rewrite planning.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use type_tune_core::{
    dependency_graph::{self, CycleChangeKind, DependencyEdge, DependencyKind},
    module_path::{
        resolve_relative_module_with_options,
        resolve_scoped_path_alias_with_base_url_and_module_suffixes,
    },
    parser::parse_source,
};

/// Compares resolved cycles before and after the planned source overlay.
pub(super) fn validate_cycle_overlay(
    config: &type_tune_core::config::ProjectConfig,
    sources: &BTreeMap<String, String>,
    changes: &BTreeMap<String, String>,
) -> Result<(), String> {
    let before = collect_edges(config, sources)?;
    let mut rewritten = sources.clone();
    for (path, source) in changes {
        rewritten.insert(path.clone(), source.clone());
    }
    let after = collect_edges(config, &rewritten)?;
    let comparison = dependency_graph::compare_cycles(&before, &after);
    for cycle in comparison.introduced {
        let label = match cycle.kind {
            CycleChangeKind::New => "new cycle",
            CycleChangeKind::ExpandedExisting => "expanded existing cycle",
            CycleChangeKind::AddedEdgeWithinExisting => "new cyclic edge inside existing SCC",
        };
        eprintln!(
            "Warning: {label} (runtime behavior is ambiguous from available evidence): {}",
            cycle.path.join(" -> ")
        );
        for edge in cycle.new_edges {
            let kind = match edge.kind {
                DependencyKind::TypeOnly => "type-only",
                DependencyKind::Ambiguous => "ambiguous type/runtime",
            };
            eprintln!(
                "  {} --[{}; {}]--> {}",
                edge.from, edge.specifier, kind, edge.to
            );
        }
    }
    Ok(())
}

fn collect_edges(
    config: &type_tune_core::config::ProjectConfig,
    sources: &BTreeMap<String, String>,
) -> Result<Vec<DependencyEdge>, String> {
    let known = sources.keys().cloned().collect::<HashSet<_>>();
    let mut edges = BTreeSet::new();
    for (path, source) in sources {
        let parsed = parse_source(source)
            .map_err(|error| format!("Could not parse dependency graph source {path}: {error}"))?;
        let mut imports = BTreeMap::<String, DependencyKind>::new();
        for import in &parsed.import_analysis.imports {
            let kind = if import.is_type_only {
                DependencyKind::TypeOnly
            } else {
                DependencyKind::Ambiguous
            };
            record_dependency(&mut imports, &import.module_specifier, kind);
        }
        for import in &parsed.import_analysis.inline_type_imports {
            record_dependency(
                &mut imports,
                &import.module_specifier,
                DependencyKind::TypeOnly,
            );
        }
        for export in &parsed.re_exports {
            let statement_is_type_only = source
                .get(export.statement_start..)
                .is_some_and(|text| text.trim_start().starts_with("export type "));
            let kind = if export.is_type_wildcard
                || export.is_inline_type_only
                || statement_is_type_only
            {
                DependencyKind::TypeOnly
            } else {
                DependencyKind::Ambiguous
            };
            record_dependency(&mut imports, &export.module_specifier, kind);
        }
        // Keep side-effect and dynamic import forms in the graph even when the import parser has
        // no binding to attach. Their runtime behavior is ambiguous to this validator.
        for specifier in &parsed.unbound_module_specifiers {
            record_dependency(&mut imports, specifier, DependencyKind::Ambiguous);
        }
        for (specifier, kind) in imports {
            let target = resolve_relative_module_with_options(
                path,
                &specifier,
                &known,
                &config.root_dirs,
                &config.module_suffixes,
            )
            .or_else(|| {
                resolve_scoped_path_alias_with_base_url_and_module_suffixes(
                    path,
                    &specifier,
                    config.base_url.as_deref(),
                    &config.paths,
                    &config.package_aliases,
                    &known,
                    &config.module_suffixes,
                )
            });
            if let Some(to) = target {
                edges.insert(DependencyEdge {
                    from: path.clone(),
                    to,
                    specifier,
                    kind,
                });
            } else if specifier.starts_with('.') || matches_configured_alias(&specifier, config) {
                return Err(format!(
                    "Dependency cycle validation cannot resolve {path} -> {specifier}; graph evidence is incomplete."
                ));
            }
        }
    }
    Ok(edges.into_iter().collect())
}

fn record_dependency(
    imports: &mut BTreeMap<String, DependencyKind>,
    specifier: &str,
    kind: DependencyKind,
) {
    imports
        .entry(specifier.to_owned())
        .and_modify(|current| *current = current.merge(kind))
        .or_insert(kind);
}

fn matches_configured_alias(
    specifier: &str,
    config: &type_tune_core::config::ProjectConfig,
) -> bool {
    config
        .paths
        .keys()
        .any(|pattern| match pattern.split_once('*') {
            Some((prefix, suffix)) => specifier.starts_with(prefix) && specifier.ends_with(suffix),
            None => specifier == pattern,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_config(
        base_url: Option<&str>,
        paths: BTreeMap<String, Vec<String>>,
    ) -> type_tune_core::config::ProjectConfig {
        type_tune_core::config::ProjectConfig {
            project_root: std::path::Path::new(".").to_path_buf(),
            files: None,
            include: None,
            exclude: vec![],
            base_url: base_url.map(str::to_owned),
            preserve_path_aliases: !paths.is_empty(),
            paths,
            explicit_paths: BTreeMap::new(),
            package_aliases: BTreeMap::new(),
            root_dirs: vec![],
            module_suffixes: vec![],
            custom_conditions: vec![],
            package_require_condition: false,
            package_node_condition: false,
            allow_js: false,
            resolve_json_module: None,
            module_resolution: None,
            max_node_module_js_depth: 0,
            project_path: "tsconfig.json".into(),
        }
    }

    #[test]
    fn resolves_relative_and_alias_dependencies_to_module_identity() {
        let config = fixture_config(
            Some("."),
            BTreeMap::from([("@/*".into(), vec!["src/*".into()])]),
        );
        let sources = BTreeMap::from([
            (
                "src/a.ts".into(),
                "import type { B } from './b'; type A = B;".into(),
            ),
            (
                "src/b.ts".into(),
                "import { A } from '@/a'; type B = A;".into(),
            ),
        ]);
        let edges = collect_edges(&config, &sources).expect("resolved graph");
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[0].to, "src/b.ts");
        assert_eq!(edges[1].to, "src/a.ts");
    }

    #[test]
    fn includes_barrel_and_compatibility_reexport_edges() {
        let config = fixture_config(None, BTreeMap::new());
        let sources = BTreeMap::from([
            (
                "src/destination.ts".into(),
                "import type { B } from './index'; export type A = B;".into(),
            ),
            (
                "src/index.ts".into(),
                "export type { A } from './original';".into(),
            ),
            (
                "src/original.ts".into(),
                "export type { A } from './destination';".into(),
            ),
        ]);
        let edges = collect_edges(&config, &sources).expect("resolved re-export graph");
        assert_eq!(edges.len(), 3);
        assert!(
            edges
                .iter()
                .all(|edge| edge.kind == DependencyKind::TypeOnly)
        );
        let comparison = dependency_graph::compare_cycles(&[], &edges);
        assert_eq!(comparison.introduced.len(), 1);
        assert!(
            comparison.introduced[0]
                .path
                .contains(&"src/index.ts".into())
        );
        assert!(
            comparison.introduced[0]
                .path
                .contains(&"src/original.ts".into())
        );
    }

    #[test]
    fn classifies_mixed_import_edges_as_ambiguous() {
        let config = fixture_config(None, BTreeMap::new());
        let sources = BTreeMap::from([
            (
                "src/a.ts".into(),
                "import { type B, value } from './b'; export type A = B; export { value };".into(),
            ),
            (
                "src/b.ts".into(),
                "export type B = string; export const value = 1;".into(),
            ),
        ]);
        let edges = collect_edges(&config, &sources).expect("resolved mixed import");
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].kind, DependencyKind::Ambiguous);
    }
}
