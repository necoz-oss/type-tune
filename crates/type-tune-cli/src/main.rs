//! Native command-line entry point for type-tune.

use std::process::ExitCode;

mod commands;
pub(crate) mod commit;
pub(crate) mod help;
pub(crate) mod options;
pub(crate) mod output;
pub(crate) mod preview;
pub(crate) mod project;
pub(crate) mod review;
pub(crate) mod scan;

use help::print_help;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("{}", type_tune_core::version());
            ExitCode::SUCCESS
        }
        None | Some("--help" | "-h") => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("scan") => commands::run_scan(),
        Some("plan") => commands::run_plan(),
        Some("review") => review::run_review(),
        Some("apply") => commands::run_apply(),
        Some("extract") => commands::run_extract(),
        Some("verify-vue-compiler") => verify_vue_compiler(),
        Some("establish-vue-compiler-evidence") => establish_vue_compiler_evidence(),
        Some("establish-vue-compiler-integration") => establish_vue_compiler_integration(),
        Some(command) => {
            eprintln!("Unknown command: {command}");
            print_help();
            ExitCode::from(2)
        }
    }
}

fn verify_vue_compiler() -> ExitCode {
    let args = std::env::args().skip(2).collect::<Vec<_>>();
    if args.as_slice() == ["--help"] || args.as_slice() == ["-h"] {
        println!("Usage: type-tune verify-vue-compiler --compiler <compiler-dom.global.prod.js>");
        return ExitCode::SUCCESS;
    }
    if args.len() != 2 || args[0] != "--compiler" {
        eprintln!("Usage: type-tune verify-vue-compiler --compiler <compiler-dom.global.prod.js>");
        return ExitCode::from(2);
    }
    let report = type_tune_core::vue_compiler_profile::verify_vue_compiler_profile(
        std::path::Path::new(&args[1]),
    );
    println!(
        "{}",
        serde_json::to_string(&report).expect("serializes profile report")
    );
    if report.status == "verified" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn establish_vue_compiler_evidence() -> ExitCode {
    let args = std::env::args().skip(2).collect::<Vec<_>>();
    if args.as_slice() == ["--help"] || args.as_slice() == ["-h"] {
        println!(
            "Usage: type-tune establish-vue-compiler-evidence --project <dir> --compiler <compiler-dom.global.prod.js>\nEstablishes a Type Tune Vue analysis profile. Effective project build semantics stay unverified until a trusted build integration exists."
        );
        return ExitCode::SUCCESS;
    }
    let project = args
        .windows(2)
        .find_map(|window| (window[0] == "--project").then_some(window[1].as_str()));
    let compiler = args
        .windows(2)
        .find_map(|window| (window[0] == "--compiler").then_some(window[1].as_str()));
    let (Some(project), Some(compiler)) = (project, compiler) else {
        eprintln!(
            "Usage: type-tune establish-vue-compiler-evidence --project <dir> --compiler <compiler-dom.global.prod.js>"
        );
        return ExitCode::from(2);
    };
    let evidence = match type_tune_core::vue_compiler_evidence::establish_vue_compiler_evidence(
        std::path::Path::new(project),
        std::path::Path::new(compiler),
    ) {
        Ok(evidence) => evidence,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{}",
        serde_json::to_string(&evidence).expect("serializes vue compiler evidence")
    );
    if evidence.status == "verified" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn establish_vue_compiler_integration() -> ExitCode {
    let args = std::env::args().skip(2).collect::<Vec<_>>();
    if args.as_slice() == ["--help"] || args.as_slice() == ["-h"] {
        println!(
            "Usage: type-tune establish-vue-compiler-integration --project <dir> --compiler <compiler-dom.global.prod.js>\nRecords a Type Tune-controlled Vue compiler invocation. Effective project build semantics stay unverified because Type Tune does not observe the project's build consuming that output."
        );
        return ExitCode::SUCCESS;
    }
    let project = args
        .windows(2)
        .find_map(|window| (window[0] == "--project").then_some(window[1].as_str()));
    let compiler = args
        .windows(2)
        .find_map(|window| (window[0] == "--compiler").then_some(window[1].as_str()));
    let (Some(project), Some(compiler)) = (project, compiler) else {
        eprintln!(
            "Usage: type-tune establish-vue-compiler-integration --project <dir> --compiler <compiler-dom.global.prod.js>"
        );
        return ExitCode::from(2);
    };
    let evidence = match type_tune_core::vue_compiler_evidence::establish_vue_compiler_integration(
        std::path::Path::new(project),
        std::path::Path::new(compiler),
    ) {
        Ok(evidence) => evidence,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{}",
        serde_json::to_string(&evidence).expect("serializes vue compiler evidence")
    );
    if evidence.status == "verified" && evidence.controlled_compiler_invocation == "verified" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
