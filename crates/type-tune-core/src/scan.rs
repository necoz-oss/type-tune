//! Native candidate scanning built on the TypeScript parser.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{
    Result, TypeTuneError,
    model::{AnalysisLimitation, Candidate, ImportStrategy, ReferrerStrategy, ScanDiagnostic},
    module_path::PackageAliasScopes,
    parser::parse_source,
    source::read_typescript_source_text,
    vue::{self, SourceParse},
};

mod barrels;
mod bridge;
mod declarations;
mod discovery;
mod filter;
mod placement;
mod referrers;
mod resolution_boundary;
use declarations::{scan_parsed_declarations, unsupported_dependency_diagnostics};
use discovery::{load_tsconfig_source_files, read_project_source_pair};
pub use filter::{
    ScanFilterOptions, apply_referrer_count_exclusions, filter_candidates_with_diagnostics,
    filter_existing_types, filter_ignored_candidates, filter_kinds, filter_min_referrers,
    filter_noop_destinations,
};
pub use placement::{
    apply_placement, apply_placement_with_aliases, override_candidate_destination,
};
use referrers::scan_parsed_project_files_with_aliases;

fn destination_index_path(strategies: &[ReferrerStrategy]) -> Option<String> {
    strategies
        .iter()
        .find_map(|referrer| match &referrer.strategy {
            ImportStrategy::Barrel {
                barrel_file_path, ..
            } => Some(barrel_file_path.clone()),
            ImportStrategy::Alias { .. } | ImportStrategy::Relative { .. } => None,
        })
}

/// Reads one TypeScript source file and scans its exported declarations.
///
/// # Errors
///
/// Returns an error when the file cannot be read or parsed.
pub fn scan_file(path: &Path, source_path: String) -> Result<Vec<Candidate>> {
    let Some(source) = read_typescript_source_text(path).map_err(|error| {
        TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
    })?
    else {
        return Ok(Vec::new());
    };
    scan_declarations([(source_path, source)])
}

/// Loads and scans every supported source file below a TypeScript project root.
///
/// # Errors
///
/// Returns an error when source discovery or reading fails.
pub fn scan_project_root(project_root: &Path) -> Result<Vec<Candidate>> {
    let root = std::fs::canonicalize(project_root)
        .map_err(|error| TypeTuneError::new(format!("Could not resolve project root: {error}")))?;
    let files = crate::source::discover_scoped_analysis_files(&root, false, None, None, &[])
        .map_err(|error| TypeTuneError::new(format!("Could not discover sources: {error}")))?
        .into_iter()
        .filter(|path| !crate::source::is_vue_sfc_path(&path.to_string_lossy()))
        .filter_map(|path| read_project_source_pair(&root, &path).transpose())
        .collect::<Result<Vec<_>>>()?;
    scan_project_files(files)
}

/// Loads a tsconfig and scans only the source paths included by it.
///
/// # Errors
///
/// Returns an error when the configuration, discovery, or source reading fails.
pub fn scan_tsconfig(tsconfig_path: &Path) -> Result<Vec<Candidate>> {
    scan_tsconfig_with_generated(tsconfig_path, false)
}

/// Loads a tsconfig and scans its sources, optionally including generated files.
///
/// # Errors
///
/// Returns an error when the configuration, discovery, or source reading fails.
pub fn scan_tsconfig_with_generated(
    tsconfig_path: &Path,
    include_generated: bool,
) -> Result<Vec<Candidate>> {
    Ok(scan_tsconfig_project(tsconfig_path, include_generated)?.candidates)
}

/// Candidates plus Vue files in the selected project that could not be analyzed.
///
/// # Errors
///
/// Returns an error when the configuration, discovery, or source reading fails.
pub fn scan_tsconfig_project(tsconfig_path: &Path, include_generated: bool) -> Result<ProjectScan> {
    let mut project = parse_native_project(tsconfig_path, include_generated)?;
    let (limitations, vue_evidence_fingerprint) = apply_vue_compiler_evidence(
        &project.config.project_root,
        &project.files,
        &project.config,
        &mut project.parsed.analyzed,
        project.parsed.limitations,
    )?;
    let candidates = scan_parsed_project_files_with_aliases(
        project.parsed.analyzed,
        project.config.base_url.as_deref(),
        &project.config.explicit_paths,
        &project.config.package_aliases,
        &project.config.root_dirs,
        &project.config.module_suffixes,
        false,
        project.config.preserve_path_aliases,
        node_module_specifier_extension(project.config.package_node_condition),
        &limitations,
    )?;
    Ok(ProjectScan {
        candidates,
        analysis_limitations: limitations,
        vue_evidence_fingerprint,
        duplicate_groups: Vec::new(),
        duplicate_function_groups: Vec::new(),
    })
}

/// Scan candidates together with Vue components that could not be analyzed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectScan {
    /// Declaration candidates, including read-only Vue referrers.
    pub candidates: Vec<Candidate>,
    /// Selected Vue files whose script blocks were not safe to count.
    pub analysis_limitations: Vec<AnalysisLimitation>,
    /// Fingerprint of verified Vue compiler evidence when present.
    pub vue_evidence_fingerprint: Option<String>,
    /// Structural duplicate groups. Populated only by an explicitly selected Compiler Bridge scan.
    pub duplicate_groups: Vec<crate::model::StructuralDuplicateGroup>,
    pub duplicate_function_groups: Vec<crate::model::DuplicateFunctionGroup>,
}

/// Loads a tsconfig for explain output, retaining candidates with unsupported dependencies.
///
/// Callers must remove candidates identified by the returned diagnostics after applying
/// command-level filters, preserving the documented diagnostic precedence.
///
/// # Errors
///
/// Returns an error when the configuration, discovery, source reading, or parsing fails.
pub fn scan_tsconfig_with_generated_and_diagnostics(
    tsconfig_path: &Path,
    include_generated: bool,
) -> Result<(Vec<Candidate>, Vec<ScanDiagnostic>, Option<String>)> {
    let mut project = parse_native_project(tsconfig_path, include_generated)?;
    let (limitations, vue_evidence_fingerprint) = apply_vue_compiler_evidence(
        &project.config.project_root,
        &project.files,
        &project.config,
        &mut project.parsed.analyzed,
        project.parsed.limitations,
    )?;
    let writable = writable_sources(&project.parsed.analyzed);
    let mut diagnostics = unsupported_dependency_diagnostics(&writable);
    diagnostics.extend(limitation_diagnostics(&limitations));
    let candidates = scan_parsed_project_files_with_aliases(
        project.parsed.analyzed,
        project.config.base_url.as_deref(),
        &project.config.explicit_paths,
        &project.config.package_aliases,
        &project.config.root_dirs,
        &project.config.module_suffixes,
        true,
        project.config.preserve_path_aliases,
        node_module_specifier_extension(project.config.package_node_condition),
        &limitations,
    )?;
    Ok((candidates, diagnostics, vue_evidence_fingerprint))
}

fn apply_vue_compiler_evidence(
    project_root: &Path,
    files: &[(String, String)],
    config: &crate::config::ProjectConfig,
    analyzed: &mut [vue::AnalyzedSource],
    mut limitations: Vec<AnalysisLimitation>,
) -> Result<(Vec<AnalysisLimitation>, Option<String>)> {
    let vue_paths = files
        .iter()
        .map(|(path, _)| path.as_str())
        .filter(|path| crate::source::is_vue_sfc_path(path))
        .collect::<Vec<_>>();
    if vue_paths.is_empty() {
        return Ok((limitations, None));
    }
    let evidence = crate::vue_compiler_evidence::validate_vue_compiler_evidence(project_root)?;
    if let Some(fingerprint) =
        crate::vue_compiler_evidence::verified_evidence_fingerprint(&evidence)
    {
        let sources = files
            .iter()
            .map(|(path, source)| (path, source))
            .collect::<BTreeMap<_, _>>();
        let known_paths = analyzed
            .iter()
            .map(|file| file.path.clone())
            .collect::<std::collections::HashSet<_>>();
        let exported_types = analyzed
            .iter()
            .map(|file| {
                (
                    file.path.clone(),
                    file.parsed
                        .declarations
                        .iter()
                        .filter(|declaration| declaration.is_exported)
                        .map(|declaration| declaration.symbol_name.clone())
                        .collect::<BTreeSet<_>>(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut resolved = BTreeSet::new();
        for file in analyzed.iter_mut().filter(|file| file.template_uncertain) {
            let Some(source) = sources.get(&file.path) else {
                continue;
            };
            let Some(template) = evidence
                .template_analysis
                .iter()
                .find(|template| template.path == file.path)
            else {
                continue;
            };
            let Some(dependencies) = vue::template_type_imports(file, source, template) else {
                continue;
            };
            if !template_type_dependencies_resolve(
                &file.path,
                &dependencies,
                &known_paths,
                &exported_types,
                config,
            ) {
                continue;
            }
            {
                file.template_uncertain = false;
                resolved.insert(file.path.clone());
            }
        }
        if !resolved.is_empty() {
            limitations.retain(|limitation| {
                !resolved.contains(&limitation.path)
                    || !limitation
                        .message
                        .contains("could not be analyzed: its template")
            });
            for file in analyzed
                .iter()
                .filter(|file| resolved.contains(&file.path) && file.style_uncertain)
            {
                limitations.push(vue::content_analysis_limitation(&file.path, false, true));
            }
            limitations.sort();
            limitations.dedup();
        }
        return Ok((limitations, Some(fingerprint.to_owned())));
    }
    let anchor = vue_paths[0];
    limitations.push(crate::vue_compiler_evidence::evidence_limitation(
        anchor, &evidence,
    ));
    limitations.sort();
    limitations.dedup();
    Ok((limitations, None))
}

fn template_type_dependencies_resolve(
    referrer_path: &str,
    dependencies: &[vue::TemplateTypeImport],
    known_paths: &std::collections::HashSet<String>,
    exported_types: &BTreeMap<String, BTreeSet<String>>,
    config: &crate::config::ProjectConfig,
) -> bool {
    dependencies.iter().all(|dependency| {
        let target_path = crate::module_path::resolve_relative_module_with_options(
            referrer_path,
            &dependency.module_specifier,
            known_paths,
            &config.root_dirs,
            &config.module_suffixes,
        )
        .or_else(|| {
            crate::module_path::resolve_scoped_path_alias_with_base_url_and_module_suffixes(
                referrer_path,
                &dependency.module_specifier,
                config.base_url.as_deref(),
                &config.explicit_paths,
                &config.package_aliases,
                known_paths,
                &config.module_suffixes,
            )
        });
        target_path.is_some_and(|target_path| {
            exported_types
                .get(&target_path)
                .is_some_and(|types| types.contains(&dependency.imported_name))
        })
    })
}

struct NativeProject {
    files: Vec<(String, String)>,
    parsed: ParsedProject,
    config: crate::config::ProjectConfig,
}

fn parse_native_project(tsconfig_path: &Path, include_generated: bool) -> Result<NativeProject> {
    let (files, config) = load_tsconfig_source_files(tsconfig_path, include_generated)?;
    let parsed = parse_project_files(&files)?;
    resolution_boundary::check_import_boundaries(
        &files,
        &parsed.analyzed,
        &config,
        include_generated,
    )?;
    Ok(NativeProject {
        files,
        parsed,
        config,
    })
}

/// A compiler-verified scan plus the exact implementation inputs for rewriting.
pub struct CompilerProjectScan {
    /// Rust project configuration reconciled against the compiler graph.
    pub config: crate::config::ProjectConfig,
    /// Rust candidates and analysis limitations.
    pub project: ProjectScan,
    /// Explain diagnostics, when requested.
    pub diagnostics: Vec<ScanDiagnostic>,
    /// Project-relative implementation files verified against compiler reads.
    pub sources: BTreeMap<String, String>,
    /// Fingerprint of the compiler graph and its inputs.
    pub fingerprint: String,
}

/// Scans a TypeScript-only project after checking compiler and Rust resolution agreement.
///
/// # Errors
///
/// Returns an error when the compiler graph, source identity, or Rust coverage cannot be verified.
pub fn scan_with_compiler(
    project: &Path,
    include_generated: bool,
    explain: bool,
    include_duplicates: bool,
) -> Result<CompilerProjectScan> {
    let verified = bridge::verify(project, include_generated, false, include_duplicates)?;
    let config = verified.config;
    let diagnostics = if explain {
        unsupported_dependency_diagnostics(&writable_sources(&verified.parsed.analyzed))
    } else {
        Vec::new()
    };
    let candidates = scan_parsed_project_files_with_aliases(
        verified.parsed.analyzed,
        config.base_url.as_deref(),
        &config.explicit_paths,
        &config.package_aliases,
        &config.root_dirs,
        &config.module_suffixes,
        explain,
        config.preserve_path_aliases,
        node_module_specifier_extension(config.package_node_condition),
        &[],
    )?;
    Ok(CompilerProjectScan {
        config,
        project: ProjectScan {
            candidates,
            analysis_limitations: Vec::new(),
            vue_evidence_fingerprint: None,
            duplicate_groups: verified.duplicate_groups,
            duplicate_function_groups: verified.duplicate_function_groups,
        },
        diagnostics,
        sources: verified.sources,
        fingerprint: verified.fingerprint,
    })
}

/// Validates compiler-bridge rewrites with the guarded compiler host and graph reconciliation.
///
/// # Errors
///
/// Returns an error for compiler diagnostics or an unverifiable rewritten graph.
pub fn validate_compiler_graph(project: &Path, include_generated: bool) -> Result<()> {
    bridge::verify(project, include_generated, true, false).map(|_| ())
}

/// Validates planned edit targets under the same source policy used for bridge inputs.
///
/// # Errors
///
/// Returns an error when a target would violate the implementation boundary.
pub fn validate_compiler_targets<'a>(
    root: &Path,
    paths: impl IntoIterator<Item = &'a String>,
    include_generated: bool,
) -> Result<()> {
    for path in paths {
        crate::compiler_bridge::authorize_implementation(
            root,
            &root.join(path),
            include_generated,
        )?;
    }
    Ok(())
}

/// Scans parsed source files for exported declaration candidates.
///
/// Referrer analysis is intentionally added separately; this stage establishes deterministic
/// declaration discovery and stable IDs for the native pipeline.
pub fn scan_declarations(
    files: impl IntoIterator<Item = (String, String)>,
) -> Result<Vec<Candidate>> {
    let parsed_files = files
        .into_iter()
        .map(|(source_path, source)| Ok((source_path, parse_source(&source)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(scan_parsed_declarations(&parsed_files))
}

/// Scans project sources and attaches unique files that import and use each declaration.
///
/// # Errors
///
/// Returns an error when a source file cannot be parsed.
pub fn scan_project_files(files: Vec<(String, String)>) -> Result<Vec<Candidate>> {
    scan_project_files_with_aliases(files, None, &BTreeMap::new())
}

/// Scans project sources with TypeScript path alias resolution.
///
/// # Errors
///
/// Returns an error when a source file cannot be parsed.
pub fn scan_project_files_with_aliases(
    files: Vec<(String, String)>,
    base_url: Option<&str>,
    path_aliases: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<Candidate>> {
    scan_project_files_with_aliases_and_root_dirs(files, base_url, path_aliases, &[])
}

/// Scans project sources with TypeScript path-alias and `rootDirs` resolution.
///
/// # Errors
///
/// Returns an error when a source file cannot be parsed.
pub fn scan_project_files_with_aliases_and_root_dirs(
    files: Vec<(String, String)>,
    base_url: Option<&str>,
    path_aliases: &BTreeMap<String, Vec<String>>,
    root_dirs: &[String],
) -> Result<Vec<Candidate>> {
    scan_project_files_with_aliases_and_resolution_options(
        files,
        base_url,
        path_aliases,
        root_dirs,
        &[],
    )
}

/// Scans project sources with TypeScript path aliases, `rootDirs`, and `moduleSuffixes`.
///
/// # Errors
///
/// Returns an error when a source file cannot be parsed.
pub fn scan_project_files_with_aliases_and_resolution_options(
    files: Vec<(String, String)>,
    base_url: Option<&str>,
    path_aliases: &BTreeMap<String, Vec<String>>,
    root_dirs: &[String],
    module_suffixes: &[String],
) -> Result<Vec<Candidate>> {
    scan_project_files_with_aliases_and_alias_output(
        files,
        base_url,
        path_aliases,
        root_dirs,
        module_suffixes,
        true,
    )
}

fn scan_project_files_with_aliases_and_alias_output(
    files: Vec<(String, String)>,
    base_url: Option<&str>,
    path_aliases: &BTreeMap<String, Vec<String>>,
    root_dirs: &[String],
    module_suffixes: &[String],
    preserve_path_aliases: bool,
) -> Result<Vec<Candidate>> {
    Ok(scan_project_files_with_aliases_and_package_aliases(
        files,
        base_url,
        path_aliases,
        &PackageAliasScopes::new(),
        root_dirs,
        module_suffixes,
        preserve_path_aliases,
        "",
    )?
    .0)
}

#[allow(clippy::too_many_arguments)]
fn scan_project_files_with_aliases_and_package_aliases(
    files: Vec<(String, String)>,
    base_url: Option<&str>,
    path_aliases: &BTreeMap<String, Vec<String>>,
    package_aliases: &PackageAliasScopes,
    root_dirs: &[String],
    module_suffixes: &[String],
    preserve_path_aliases: bool,
    default_module_specifier_extension: &str,
) -> Result<(Vec<Candidate>, Vec<AnalysisLimitation>)> {
    scan_project_files_with_aliases_inner(
        files,
        base_url,
        path_aliases,
        package_aliases,
        root_dirs,
        module_suffixes,
        false,
        preserve_path_aliases,
        default_module_specifier_extension,
    )
}

struct ParsedProject {
    analyzed: Vec<vue::AnalyzedSource>,
    limitations: Vec<AnalysisLimitation>,
}

fn parse_project_files(files: &[(String, String)]) -> Result<ParsedProject> {
    let mut analyzed = Vec::new();
    let mut limitations = Vec::new();
    for (path, source) in files {
        match vue::parse_analysis_source(path, source)? {
            SourceParse::Analyzed(file) => {
                if file.template_uncertain || file.style_uncertain {
                    limitations.push(vue::content_analysis_limitation(
                        &file.path,
                        file.template_uncertain,
                        file.style_uncertain,
                    ));
                }
                analyzed.push(file);
            }
            SourceParse::NoTypeScript => {}
            SourceParse::Unsupported(limitation) => limitations.push(limitation),
        }
    }
    limitations.sort();
    limitations.dedup();
    Ok(ParsedProject {
        analyzed,
        limitations,
    })
}

fn writable_sources(files: &[vue::AnalyzedSource]) -> Vec<(String, crate::parser::ParsedSource)> {
    files
        .iter()
        .filter(|file| file.role == crate::source_role::SourceRole::WritableTypeScript)
        .map(|file| (file.path.clone(), file.parsed.clone()))
        .collect()
}

fn limitation_diagnostics(limitations: &[AnalysisLimitation]) -> Vec<ScanDiagnostic> {
    limitations
        .iter()
        .map(|limitation| ScanDiagnostic {
            severity: "warning".into(),
            reason: limitation.reason.clone(),
            message: limitation.message.clone(),
            candidate_id: String::new(),
            symbol_name: "vue".into(),
            kind: "vueSfc".into(),
            source_path: limitation.path.clone(),
            referrer_count: None,
            min_referrers: None,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn scan_project_files_with_aliases_inner(
    files: Vec<(String, String)>,
    base_url: Option<&str>,
    path_aliases: &BTreeMap<String, Vec<String>>,
    package_aliases: &PackageAliasScopes,
    root_dirs: &[String],
    module_suffixes: &[String],
    include_unsupported: bool,
    preserve_path_aliases: bool,
    default_module_specifier_extension: &str,
) -> Result<(Vec<Candidate>, Vec<AnalysisLimitation>)> {
    let parsed = parse_project_files(&files)?;
    let limitations = parsed.limitations.clone();
    let candidates = scan_parsed_project_files_with_aliases(
        parsed.analyzed,
        base_url,
        path_aliases,
        package_aliases,
        root_dirs,
        module_suffixes,
        include_unsupported,
        preserve_path_aliases,
        default_module_specifier_extension,
        &limitations,
    )?;
    Ok((candidates, limitations))
}

fn node_module_specifier_extension(package_node_condition: bool) -> &'static str {
    if package_node_condition { ".js" } else { "" }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vue_tests;
