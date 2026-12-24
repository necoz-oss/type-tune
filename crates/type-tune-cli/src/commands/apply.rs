//! Apply command support routines.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::ExitCode,
};

use type_tune_core::{
    ResolutionMode,
    plan::{PlanFile, PlanResolution},
    source::is_vue_sfc_path,
};

use super::cycle_validation::validate_cycle_overlay;
use crate::{
    commit::{RewriteValidation, commit_and_validate, report_commit_failure},
    help::print_apply_help,
    options::{
        APPLY_OPTIONS, has_flag, has_help_flag, option_value, parse_resolution_mode,
        validate_options,
    },
    output::read_text_file,
    preview::{classify_dry_run_paths, preview_changes},
    project::{
        add_source_package_aliases, analyze_project, compiler_project, plan_extraction_rewrite,
        read_rewrite_sources,
    },
};

/// Loads an apply plan and optionally merges reviewed Markdown selections.
pub(crate) fn read_apply_plan(
    plan_path: &str,
    markdown_path: Option<&str>,
) -> Result<type_tune_core::plan::PlanFile, String> {
    let content = read_text_file(Path::new(plan_path))?;
    let plan = type_tune_core::plan::read_plan_json(&content).map_err(|error| error.to_string())?;
    match markdown_path {
        Some(markdown_path) => {
            let markdown = read_text_file(Path::new(markdown_path))?;
            type_tune_core::plan::merge_plan_markdown_state(&plan, &markdown)
                .map_err(|error| error.to_string())
        }
        None => Ok(plan),
    }
}

/// Applies the eligibility options captured in the plan to current candidates.
fn filter_plan_candidates(
    plan: &PlanFile,
    config: &type_tune_core::config::ProjectConfig,
    candidates: Vec<type_tune_core::model::Candidate>,
) -> Vec<type_tune_core::model::Candidate> {
    let candidates = type_tune_core::scan::apply_placement_with_aliases(
        candidates,
        plan.options.placement_style,
        config.base_url.as_deref(),
        &config.paths,
    );
    let candidates = type_tune_core::scan::filter_kinds(candidates, &plan.options.include_kinds);
    let candidates = type_tune_core::scan::filter_existing_types(
        candidates,
        plan.options.include_existing_types,
    );
    let candidates = type_tune_core::scan::apply_referrer_count_exclusions(
        candidates,
        &plan.options.referrer_count_exclude_globs,
    );
    type_tune_core::scan::filter_min_referrers(candidates, plan.options.min_referrers)
}

/// Runs the apply command.
pub(crate) fn run_apply() -> ExitCode {
    let arguments = std::env::args().skip(2).collect::<Vec<_>>();
    if has_help_flag(&arguments) {
        print_apply_help();
        return ExitCode::SUCCESS;
    }
    if let Err(error) = validate_options(
        &arguments,
        APPLY_OPTIONS.value_options,
        APPLY_OPTIONS.flag_options,
    ) {
        eprintln!("{error}");
        return ExitCode::from(2);
    }
    let Some(plan_path) = option_value(&arguments, "--plan") else {
        eprintln!("apply requires --plan <path>");
        return ExitCode::from(2);
    };
    let dry_run = has_flag(&arguments, "--dry-run");
    let accept_unreviewed = has_flag(&arguments, "--accept-unreviewed");
    let markdown_path = option_value(&arguments, "--markdown");
    if markdown_path.is_none() && !accept_unreviewed {
        eprintln!("Apply requires --markdown <path> or explicit --accept-unreviewed.");
        return ExitCode::from(2);
    }
    let plan = match read_apply_plan(plan_path, markdown_path) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let mode = plan.resolution_mode();
    match parse_resolution_mode(&arguments) {
        Ok(Some(requested)) if requested != mode => {
            eprintln!(
                "Requested resolution mode {} conflicts with the plan's {} mode.",
                requested.as_str(),
                mode.as_str()
            );
            return ExitCode::from(2);
        }
        Ok(_) => {}
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    }
    let project_path = Path::new(&plan.project_path);
    let include_generated = plan.options.include_generated;
    let analysis = match analyze_project(project_path, include_generated, false, mode, false) {
        Ok(analysis) => analysis,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(PlanResolution::CompilerBridge { graph_fingerprint }) = &plan.resolution
        && analysis.bridge.as_ref().map(|bridge| &bridge.fingerprint) != Some(graph_fingerprint)
    {
        eprintln!(
            "Stale compiler resolution graph. Regenerate and review the plan before applying."
        );
        return ExitCode::FAILURE;
    }
    if let Some(PlanResolution::Native {
        vue_evidence_fingerprint: Some(expected),
    }) = &plan.resolution
    {
        match &analysis.scan.vue_evidence_fingerprint {
            Some(current) if current == expected => {}
            _ => {
                eprintln!(
                    "Stale Vue compiler evidence. Regenerate and review the plan before applying."
                );
                return ExitCode::FAILURE;
            }
        }
    }
    let mut config = analysis.config;
    let planned_candidates = plan
        .entries
        .iter()
        .map(|entry| entry.candidate.clone())
        .collect::<Vec<_>>();
    if let Err(error) = type_tune_core::plan::validate_plan_candidate_path_boundaries(
        &config.project_root,
        &planned_candidates,
    ) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    let current_candidates = filter_plan_candidates(&plan, &config, analysis.scan.candidates);
    if let Err(error) =
        type_tune_core::plan::validate_plan_candidate_metadata(&plan, &current_candidates)
    {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    let sources = if let Some(bridge) = analysis.bridge {
        bridge.sources
    } else {
        let sources = match read_rewrite_sources(project_path, &planned_candidates) {
            Ok(sources) => sources,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(error) = add_source_package_aliases(&mut config, &sources) {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
        sources
    };
    if let Err(error) = type_tune_core::plan::validate_plan_freshness(&plan, &sources) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    let apply_entries = plan
        .entries
        .into_iter()
        .filter(|entry| entry.status == "apply")
        .collect::<Vec<_>>();
    let mut apply_candidates = Vec::with_capacity(apply_entries.len());
    for entry in apply_entries {
        let candidate = if let Some(destination) = entry.reviewed_destination {
            type_tune_core::scan::override_candidate_destination(
                entry.candidate,
                destination,
                config.base_url.as_deref(),
                &config.paths,
            )
        } else {
            entry.candidate
        };
        if candidate.destination_path == candidate.source_path {
            eprintln!(
                "Destination path must differ from source path: {}.",
                candidate.source_path
            );
            return ExitCode::FAILURE;
        }
        apply_candidates.push(candidate);
    }
    if let Err(error) = type_tune_core::plan::validate_plan_candidate_path_boundaries(
        &config.project_root,
        &apply_candidates,
    ) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    for candidate in &apply_candidates {
        let path = config.project_root.join(&candidate.destination_path);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => {
                eprintln!(
                    "Destination already exists: {}.",
                    candidate.destination_path
                );
                return ExitCode::FAILURE;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!(
                    "Could not inspect destination {}: {error}",
                    candidate.destination_path
                );
                return ExitCode::FAILURE;
            }
        }
    }
    // Plan freshness already read every source, including ignored candidates. Rewrite planning
    // keeps that snapshot and drops Vue files that are not script targets of the approved entries.
    // `plan_rewrite` still rejects a Vue file outside those targets.
    let approved_vue_paths = apply_candidates
        .iter()
        .flat_map(|candidate| candidate.vue_script_strategies.iter())
        .map(|strategy| strategy.referrer_path.as_str())
        .collect::<BTreeSet<_>>();
    let rewrite_sources = sources
        .into_iter()
        .filter(|(path, _)| !is_vue_sfc_path(path) || approved_vue_paths.contains(path.as_str()))
        .collect::<BTreeMap<_, _>>();
    let changes = match plan_extraction_rewrite(
        &config,
        &apply_candidates,
        &rewrite_sources,
        type_tune_core::rewrite::CompatibilityReexportQuoteStyle::Apply,
    ) {
        Ok(changes) => changes,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = validate_cycle_overlay(&config, &rewrite_sources, &changes) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    if mode == ResolutionMode::CompilerBridge
        && let Err(error) = type_tune_core::scan::validate_compiler_targets(
            &config.project_root,
            changes.keys(),
            include_generated,
        )
    {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    let validation = RewriteValidation {
        mode,
        include_generated,
    };
    let ignored = planned_candidates
        .len()
        .saturating_sub(apply_candidates.len());
    let project_root = &config.project_root;
    let compiler_project = match compiler_project(project_path) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if dry_run {
        if let Err(error) = preview_changes(
            project_root,
            &compiler_project,
            &changes,
            "Compile validation failed during apply dry run; rolled back file changes.",
            validation,
        ) {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
        let (changed_paths, created_paths, deleted_paths) =
            classify_dry_run_paths(project_root, &changes);
        print!(
            "{}",
            type_tune_core::render::render_apply_dry_run(
                apply_candidates.len(),
                ignored,
                &apply_candidates,
                &changed_paths,
                &created_paths,
                &deleted_paths,
            )
        );
        return ExitCode::SUCCESS;
    }
    if changes.is_empty() {
        println!("Applied 0 candidates; {ignored} ignored. No file changes.");
        return ExitCode::SUCCESS;
    }
    if let Err(error) = commit_and_validate(project_root, &compiler_project, &changes, validation) {
        return report_commit_failure("apply", error);
    }
    println!(
        "Applied {} candidate{}; {ignored} ignored.",
        apply_candidates.len(),
        if apply_candidates.len() == 1 { "" } else { "s" }
    );
    ExitCode::SUCCESS
}
