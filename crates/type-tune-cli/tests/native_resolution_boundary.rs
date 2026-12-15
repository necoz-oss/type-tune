use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const MAIN: &str =
    "import type { Outside } from \"../../outside\";\n\nexport type Local = Outside;\n";
const OUTSIDE: &str = "export interface Outside {\n  value: string;\n}\n";

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new() -> Self {
        let workspace = Self(tempfile::tempdir().unwrap());
        workspace.write("project/tsconfig.json", r#"{"files":["src/main.ts"]}"#);
        workspace
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn write(&self, path: &str, contents: &str) {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_type-tune"))
            .current_dir(self.root().join("project"))
            .env("PATH", "")
            .env("TYPE_TUNE_NODE", self.root().join("missing-node"))
            .args(args)
            .output()
            .unwrap()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    File(Vec<u8>),
    Directory,
    Symlink(PathBuf),
    Special,
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Entry> {
    fn walk(root: &Path, directory: &Path, entries: &mut BTreeMap<PathBuf, Entry>) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            let contents = if kind.is_symlink() {
                Entry::Symlink(fs::read_link(&path).unwrap())
            } else if kind.is_dir() {
                walk(root, &path, entries);
                Entry::Directory
            } else if kind.is_file() {
                Entry::File(fs::read(&path).unwrap())
            } else {
                Entry::Special
            };
            entries.insert(path.strip_prefix(root).unwrap().to_owned(), contents);
        }
    }
    let mut entries = BTreeMap::new();
    walk(root, root, &mut entries);
    entries
}

fn assert_rejected(workspace: &Workspace, args: &[&str], expected: &[&str]) {
    let before = snapshot(workspace.root());
    let result = workspace.run(args);
    let diagnostic = String::from_utf8_lossy(&result.stderr).replace('\\', "/");
    assert_eq!(
        result.status.code(),
        Some(1),
        "{args:?}\nstdout: {}\nstderr: {diagnostic}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(result.stdout.is_empty(), "{args:?}");
    for text in expected {
        assert!(diagnostic.contains(text), "{args:?}: {diagnostic}");
    }
    assert_eq!(snapshot(workspace.root()), before, "{args:?}");
}

#[test]
fn direct_external_type_import_is_rejected() {
    let workspace = Workspace::new();
    workspace.write("project/src/main.ts", MAIN);
    workspace.write("outside.ts", OUTSIDE);
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "\"../../outside\"",
            "/outside.ts",
            "outside the project boundary",
        ],
    );
}

const IMPORT_CASES: &[(&str, &str, &str, &str)] = &[
    ("", "import '../../outside';", "../../outside", "outside.ts"),
    (
        "",
        "export type { Outside } from '../../outside';",
        "../../outside",
        "outside.ts",
    ),
    (
        "",
        "export type Local = import('../../outside.js').Outside;",
        "../../outside.js",
        "outside.ts",
    ),
    (
        "",
        "type Local = typeof import('../../outside');",
        "../../outside",
        "outside.ts",
    ),
    (
        "",
        "export type Local = import('../../outside.jsx').Outside;",
        "../../outside.jsx",
        "outside.tsx",
    ),
    (
        "",
        "export type Local = import('../../outside.mjs').Outside;",
        "../../outside.mjs",
        "outside.mts",
    ),
    (
        "",
        "export type Local = import('../../outside.cjs').Outside;",
        "../../outside.cjs",
        "outside.cts",
    ),
    (
        "",
        "export type Local = import('../../outside').Outside;",
        "../../outside",
        "outside/index.ts",
    ),
    (
        r#""paths":{"@outside/*":["../shared/*","./src/*"]}"#,
        "export type Local = import('@outside/model').Outside;",
        "@outside/model",
        "shared/model.ts",
    ),
    (
        r#""moduleSuffixes":[".native",""]"#,
        "export type Local = import('../../outside.js').Outside;",
        "../../outside.js",
        "outside.native.ts",
    ),
];

fn import_case(options: &str, source: &str, target: &str) -> Workspace {
    let workspace = Workspace::new();
    workspace.write("project/src/main.ts", source);
    workspace.write(target, OUTSIDE);
    if !options.is_empty() || target.ends_with(".tsx") {
        let options = if target.ends_with(".tsx") {
            r#""jsx":"preserve""#
        } else {
            options
        };
        workspace.write(
            "project/tsconfig.json",
            &format!(r#"{{"files":["src/main.ts"],"compilerOptions":{{{options}}}}}"#),
        );
    }
    workspace
}

#[test]
fn static_imports_and_aliases_probe_past_the_project_boundary() {
    for (options, source, specifier, target) in IMPORT_CASES {
        let workspace = import_case(options, source, target);
        assert_rejected(
            &workspace,
            &["scan", "--format", "json"],
            &[
                "src/main.ts",
                specifier,
                target,
                "outside the project boundary",
            ],
        );
    }
}

fn transitive_case() -> Workspace {
    let workspace = import_case("", "import './middle';", "outside.ts");
    workspace.write(
        "project/src/middle.ts",
        "export { Outside } from '../../outside';",
    );
    workspace
}

#[test]
fn a_side_effect_import_can_reach_an_external_source_transitively() {
    let workspace = transitive_case();
    assert_rejected(
        &workspace,
        &["scan", "--explain"],
        &[
            "src/middle.ts",
            "../../outside",
            "/outside.ts",
            "outside the project boundary",
        ],
    );
}

fn declaration_case() -> Workspace {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts","src/second.ts"],"compilerOptions":{"paths":{"@model":["./src/barrel"]}}}"#,
    );
    workspace.write(
        "project/src/main.ts",
        "import type { Outside } from 'external-pkg';\nimport type { Shared } from '@model';\nexport type First = Shared & Outside;\n",
    );
    workspace.write(
        "project/src/second.ts",
        "import type { Shared } from './model.js'; export type Second = Shared;\n",
    );
    workspace.write(
        "project/src/barrel.ts",
        "export type { Shared } from './model';",
    );
    workspace.write(
        "project/src/model.ts",
        "export interface Shared { name: string }\n",
    );
    workspace.write(
        "node_modules/external-pkg/package.json",
        r#"{"types":"./index.d.ts"}"#,
    );
    workspace.write(
        "node_modules/external-pkg/index.d.ts",
        "export type { Outside } from './nested/index';",
    );
    workspace.write("node_modules/external-pkg/nested/index.d.ts", OUTSIDE);
    workspace
}

fn assert_success(result: &Output) {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn a_declaration_only_dependency_preserves_candidates_without_node() {
    let workspace = declaration_case();
    let before = snapshot(workspace.root());
    let result = workspace.run(&["scan", "--format", "json"]);
    assert_success(&result);
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let candidates = json["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["symbolName"], "Shared");
    assert_eq!(candidates[0]["sourcePath"], "src/model.ts");
    assert_eq!(candidates[0]["referrerCount"], 2);
    assert_eq!(
        candidates[0]["referrerPaths"],
        serde_json::json!(["src/main.ts", "src/second.ts"])
    );
    assert_eq!(snapshot(workspace.root()), before);
}

fn versioned_declaration_case() -> Workspace {
    let workspace = declaration_case();
    workspace.write(
        "node_modules/external-pkg/package.json",
        r#"{"types":"./index.d.ts","typesVersions":{">=4.1":{"index.d.ts":["alternate.d.ts"]}}}"#,
    );
    workspace.write("node_modules/external-pkg/alternate.d.ts", OUTSIDE);
    workspace
}

#[test]
fn exact_versioned_declarations_are_checked_even_if_the_base_entry_is_safe() {
    let workspace = versioned_declaration_case();
    assert_success(&workspace.run(&["scan"]));
    workspace.write(
        "node_modules/external-pkg/alternate.d.ts",
        "export type { Outside } from './hidden';",
    );
    workspace.write("node_modules/external-pkg/hidden.ts", OUTSIDE);
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "/external-pkg/alternate.d.ts",
            "./hidden",
            "/external-pkg/hidden.ts",
            "outside the project boundary",
        ],
    );
}

fn add_hidden_source(workspace: &Workspace) {
    workspace.write(
        "node_modules/external-pkg/nested/index.d.ts",
        "export type { Outside } from './hidden.js';",
    );
    workspace.write("node_modules/external-pkg/nested/hidden.ts", OUTSIDE);
}

#[test]
fn dependency_drift_rejects_all_workflows_and_preserves_existing_native_plans() {
    let workspace = declaration_case();
    assert_success(&workspace.run(&[
        "plan",
        "--out",
        "accepted.json",
        "--markdown",
        "accepted.md",
        "--default-status",
        "apply",
    ]));
    let plan_path = workspace.root().join("project/accepted.json");
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&fs::read(plan_path).unwrap()).unwrap();
    assert_eq!(legacy["version"], 2);
    assert_eq!(legacy["resolution"]["mode"], "native");
    assert_eq!(legacy["entries"].as_array().unwrap().len(), 1);
    legacy["version"] = 1.into();
    legacy.as_object_mut().unwrap().remove("resolution");
    workspace.write("project/legacy.json", &legacy.to_string());
    add_hidden_source(&workspace);
    for args in [
        vec!["scan", "--format", "json"],
        vec!["scan", "--explain"],
        vec![
            "plan",
            "--out",
            "rejected.json",
            "--markdown",
            "rejected.md",
        ],
        vec!["extract", "Shared", "--from", "src/model.ts"],
        vec!["extract", "Shared", "--from", "src/model.ts", "--dry-run"],
        vec![
            "apply",
            "--plan",
            "accepted.json",
            "--markdown",
            "accepted.md",
        ],
        vec![
            "apply",
            "--plan",
            "accepted.json",
            "--markdown",
            "accepted.md",
            "--dry-run",
        ],
        vec!["apply", "--plan", "legacy.json", "--accept-unreviewed"],
    ] {
        assert_rejected(
            &workspace,
            &args,
            &[
                "/external-pkg/nested/index.d.ts",
                "./hidden.js",
                "/external-pkg/nested/hidden.ts",
                "outside the project boundary",
            ],
        );
    }
}

fn package_case(path: &str, manifest: &str) -> Workspace {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"module":"esnext","moduleResolution":"bundler"}}"#,
    );
    workspace.write(
        "project/src/main.ts",
        &format!("import type {{ Outside }} from {path:?}; export type Local = Outside;"),
    );
    workspace.write("node_modules/external-pkg/package.json", manifest);
    workspace.write("node_modules/external-pkg/model.ts", OUTSIDE);
    workspace
}

#[test]
fn package_metadata_cannot_authorize_an_implementation_source() {
    for manifest in [
        r#"{"types":"./model.ts"}"#,
        r#"{"exports":{".":{"import":{"types":"./model.ts"}}}}"#,
    ] {
        let workspace = package_case("external-pkg", manifest);
        assert_rejected(
            &workspace,
            &["scan", "--format", "json"],
            &[
                "src/main.ts",
                "external-pkg",
                "/external-pkg/model.ts",
                "outside the project boundary",
            ],
        );
    }
    let workspace = declaration_case();
    workspace.write(
        "project/node_modules/external-pkg/package.json",
        r#"{"types":"./model.ts"}"#,
    );
    workspace.write("project/node_modules/external-pkg/model.ts", OUTSIDE);
    assert_rejected(
        &workspace,
        &["plan", "--out", "rejected.json"],
        &[
            "src/main.ts",
            "external-pkg",
            "/external-pkg/model.ts",
            "outside the Native analysis set",
        ],
    );
}

#[test]
fn a_bare_import_and_its_types_fallback_are_probed_without_package_metadata() {
    let workspace = import_case(
        "",
        "export type Local = import('external-pkg').Outside;",
        "node_modules/external-pkg.ts",
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "external-pkg",
            "/node_modules/external-pkg.ts",
            "outside the project boundary",
        ],
    );

    let workspace = import_case(
        "",
        "export type Local = import('external-pkg').Outside;",
        "node_modules/@types/external-pkg/index.d.ts",
    );
    assert_success(&workspace.run(&["scan"]));
    workspace.write(
        "node_modules/@types/external-pkg/index.d.ts",
        "export type { Outside } from './hidden';",
    );
    workspace.write("node_modules/@types/external-pkg/hidden.ts", OUTSIDE);
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "/@types/external-pkg/index.d.ts",
            "/@types/external-pkg/hidden.ts",
            "outside the project boundary",
        ],
    );
}

#[test]
fn unsupported_package_mappings_and_unresolved_declaration_edges_are_explicit_errors() {
    let workspace = package_case(
        "external-pkg/public-model",
        r#"{"exports":{"./public-*":{"types":"./*.ts"}}}"#,
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "external-pkg/public-model",
            "package exports are ambiguous or unsupported",
            "--resolution-mode compiler-bridge",
        ],
    );
    let workspace = package_case(
        "external-pkg",
        r#"{"types":"./model.ts","typesVersions":{"*":{"*":["./model.ts"]}}}"#,
    );
    assert_rejected(
        &workspace,
        &["scan"],
        &["typesVersions", "--resolution-mode compiler-bridge"],
    );
    let workspace = declaration_case();
    workspace.write(
        "node_modules/external-pkg/nested/index.d.ts",
        "export type { Outside } from 'missing-dependency';",
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "/external-pkg/nested/index.d.ts",
            "missing-dependency",
            "could not verify",
            "--resolution-mode compiler-bridge",
        ],
    );
    workspace.write(
        "node_modules/external-pkg/nested/index.d.ts",
        "/// <reference path=\"./hidden.ts\" />\nexport interface Outside {}\n",
    );
    workspace.write("node_modules/external-pkg/nested/hidden.ts", OUTSIDE);
    assert_rejected(
        &workspace,
        &["scan"],
        &[
            "/external-pkg/nested/index.d.ts",
            "reference directives",
            "--resolution-mode compiler-bridge",
        ],
    );
}

#[test]
fn allow_js_javascript_targets_require_authorization_or_compiler_evidence() {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"allowJs":true,"noEmit":true}}"#,
    );
    workspace.write(
        "project/src/main.ts",
        "import { Outside } from '../../outside.js';\nexport type Local = typeof Outside;\n",
    );
    workspace.write("outside.js", "export const Outside = { value: 'x' };\n");
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "\"../../outside.js\"",
            "/outside.js",
            "outside the project boundary",
        ],
    );

    workspace.write("project/src/helper.js", "export const helper = 1;\n");
    workspace.write(
        "project/src/main.ts",
        "import { helper } from './helper.js';\nexport type Local = typeof helper;\n",
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "\"./helper.js\"",
            "JavaScript implementation requires compiler resolution",
        ],
    );
}

#[test]
fn javascript_stays_opaque_without_allow_js_even_if_a_later_alias_is_external() {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"ignoreDeprecations":"6.0","baseUrl":".","paths":{"@mod":["./safe.js","../outside"]}}}"#,
    );
    workspace.write("project/safe.js", "export const value = 1;\n");
    workspace.write("outside.ts", OUTSIDE);
    workspace.write(
        "project/src/main.ts",
        "import type { Outside } from '@mod';\nexport type Local = Outside;\n",
    );
    let before = snapshot(workspace.root());
    let result = workspace.run(&["scan", "--format", "json"]);
    assert_success(&result);
    assert_eq!(snapshot(workspace.root()), before);
}

#[test]
fn path_alias_alternatives_follow_first_successful_resolution() {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts","src/safe.ts"],"compilerOptions":{"ignoreDeprecations":"6.0","baseUrl":".","paths":{"@mod":["./src/safe","../outside"]}}}"#,
    );
    workspace.write("project/src/safe.ts", OUTSIDE);
    workspace.write("outside.ts", OUTSIDE);
    workspace.write(
        "project/src/main.ts",
        "import type { Outside } from '@mod';\nexport type Local = Outside;\n",
    );
    assert_success(&workspace.run(&["scan", "--format", "json"]));

    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts","src/safe.ts"],"compilerOptions":{"ignoreDeprecations":"6.0","baseUrl":".","paths":{"@mod":["../outside","./src/safe"]}}}"#,
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "\"@mod\"",
            "/outside.ts",
            "outside the project boundary",
        ],
    );
}

#[test]
fn resolve_json_module_rejects_external_and_in_project_json_targets() {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"resolveJsonModule":true,"module":"esnext","moduleResolution":"bundler"}}"#,
    );
    workspace.write("outside.json", "{\"value\":1}\n");
    workspace.write(
        "project/src/main.ts",
        "import data from '../../outside.json';\nexport type Local = typeof data;\n",
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "\"../../outside.json\"",
            "/outside.json",
            "outside the project boundary",
        ],
    );

    workspace.write("project/src/data.json", "{\"value\":1}\n");
    workspace.write(
        "project/src/main.ts",
        "import data from './data.json';\nexport type Local = typeof data;\n",
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "\"./data.json\"",
            "JSON module dependency requires compiler resolution",
        ],
    );

    // Omitted resolveJsonModule under bundler still lists JSON in TypeScript 6.0.3.
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"module":"esnext","moduleResolution":"bundler"}}"#,
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "\"./data.json\"",
            "JSON module dependency requires compiler resolution",
        ],
    );

    // Explicit false leaves JSON opaque even under bundler.
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"resolveJsonModule":false,"module":"esnext","moduleResolution":"bundler"}}"#,
    );
    let before = snapshot(workspace.root());
    let result = workspace.run(&["scan", "--format", "json"]);
    assert_success(&result);
    assert_eq!(snapshot(workspace.root()), before);
}

fn package_js_entry_case(options: &str, manifest: &str, specifier: &str) -> Workspace {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        &format!(r#"{{"files":["src/main.ts"],"compilerOptions":{options}}}"#),
    );
    workspace.write(
        "project/src/main.ts",
        &format!("import {{ value }} from {specifier:?}; export type Local = typeof value;\n"),
    );
    workspace.write("node_modules/external-pkg/package.json", manifest);
    workspace.write(
        "node_modules/external-pkg/index.js",
        "export const value = 1;\n",
    );
    workspace.write(
        "node_modules/external-pkg/nested.js",
        "export const value = 2;\n",
    );
    workspace
}

fn package_json_entry_case(options: &str, manifest: &str, specifier: &str) -> Workspace {
    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        &format!(r#"{{"files":["src/main.ts"],"compilerOptions":{options}}}"#),
    );
    workspace.write(
        "project/src/main.ts",
        &format!("import data from {specifier:?}; export type Local = typeof data;\n"),
    );
    workspace.write("node_modules/external-pkg/package.json", manifest);
    workspace.write("node_modules/external-pkg/data.json", "{\"value\":1}\n");
    workspace.write("node_modules/external-pkg/nested.json", "{\"value\":2}\n");
    workspace
}

#[test]
fn package_js_entries_stay_opaque_without_node_modules_js_depth() {
    for (options, manifest, specifier) in [
        (
            r#"{"module":"esnext","moduleResolution":"bundler","allowJs":false,"noEmit":true}"#,
            r#"{"main":"./index.js"}"#,
            "external-pkg",
        ),
        (
            r#"{"module":"esnext","moduleResolution":"bundler","allowJs":true,"noEmit":true}"#,
            r#"{"main":"./index.js"}"#,
            "external-pkg",
        ),
        (
            r#"{"module":"esnext","moduleResolution":"bundler","allowJs":true,"noEmit":true}"#,
            r#"{"exports":{".":{"import":"./index.js"}}}"#,
            "external-pkg",
        ),
        (
            r#"{"module":"esnext","moduleResolution":"bundler","allowJs":true,"noEmit":true}"#,
            r#"{"exports":{"./nested":"./nested.js"}}"#,
            "external-pkg/nested",
        ),
    ] {
        let workspace = package_js_entry_case(options, manifest, specifier);
        let before = snapshot(workspace.root());
        let result = workspace.run(&["scan", "--format", "json"]);
        assert_success(&result);
        assert_eq!(snapshot(workspace.root()), before, "{options} {manifest}");
    }
}

#[test]
fn package_js_entries_require_authorization_when_node_modules_js_depth_allows_membership() {
    for (manifest, specifier, target) in [
        (
            r#"{"main":"./index.js"}"#,
            "external-pkg",
            "/external-pkg/index.js",
        ),
        (
            r#"{"exports":{".":{"import":"./index.js"}}}"#,
            "external-pkg",
            "/external-pkg/index.js",
        ),
        (
            r#"{"exports":{"./nested":"./nested.js"}}"#,
            "external-pkg/nested",
            "/external-pkg/nested.js",
        ),
    ] {
        let workspace = package_js_entry_case(
            r#"{"module":"esnext","moduleResolution":"bundler","allowJs":true,"maxNodeModuleJsDepth":1,"noEmit":true}"#,
            manifest,
            specifier,
        );
        assert_rejected(
            &workspace,
            &["scan", "--format", "json"],
            &[
                "src/main.ts",
                specifier,
                target,
                "outside the project boundary",
            ],
        );
    }

    let workspace = package_js_entry_case(
        r#"{"module":"esnext","moduleResolution":"bundler","allowJs":true,"maxNodeModuleJsDepth":1,"noEmit":true}"#,
        r#"{"main":"./index.js"}"#,
        "external-pkg",
    );
    workspace.write(
        "project/node_modules/external-pkg/package.json",
        r#"{"main":"./index.js"}"#,
    );
    workspace.write(
        "project/node_modules/external-pkg/index.js",
        "export const value = 1;\n",
    );
    // Prefer the project-local install once present.
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "external-pkg",
            "/node_modules/external-pkg/index.js",
            "JavaScript implementation requires compiler resolution",
        ],
    );
}

#[test]
fn package_json_entries_follow_resolve_json_module_membership() {
    for (manifest, specifier, target) in [
        (
            r#"{"main":"./data.json"}"#,
            "external-pkg",
            "/external-pkg/data.json",
        ),
        (
            r#"{"exports":{".":"./data.json"}}"#,
            "external-pkg",
            "/external-pkg/data.json",
        ),
        (
            r#"{"exports":{"./nested":"./nested.json"}}"#,
            "external-pkg/nested",
            "/external-pkg/nested.json",
        ),
    ] {
        let workspace = package_json_entry_case(
            r#"{"module":"esnext","moduleResolution":"bundler","resolveJsonModule":true,"noEmit":true}"#,
            manifest,
            specifier,
        );
        assert_rejected(
            &workspace,
            &["scan", "--format", "json"],
            &[
                "src/main.ts",
                specifier,
                target,
                "JSON module resolves outside the project boundary",
            ],
        );

        // Omitted resolveJsonModule under bundler still authorizes package JSON.
        let workspace = package_json_entry_case(
            r#"{"module":"esnext","moduleResolution":"bundler","noEmit":true}"#,
            manifest,
            specifier,
        );
        assert_rejected(
            &workspace,
            &["scan", "--format", "json"],
            &[
                "src/main.ts",
                specifier,
                target,
                "JSON module resolves outside the project boundary",
            ],
        );

        // Explicit false preserves opaque runtime JSON dependencies.
        let workspace = package_json_entry_case(
            r#"{"module":"esnext","moduleResolution":"bundler","resolveJsonModule":false,"noEmit":true}"#,
            manifest,
            specifier,
        );
        let before = snapshot(workspace.root());
        let result = workspace.run(&["scan", "--format", "json"]);
        assert_success(&result);
        assert_eq!(snapshot(workspace.root()), before);

        // node10 without resolveJsonModule also leaves package JSON opaque.
        let workspace = package_json_entry_case(
            r#"{"module":"commonjs","moduleResolution":"node10","ignoreDeprecations":"6.0","noEmit":true}"#,
            manifest,
            specifier,
        );
        let before = snapshot(workspace.root());
        let result = workspace.run(&["scan", "--format", "json"]);
        assert_success(&result);
        assert_eq!(snapshot(workspace.root()), before);
    }

    let workspace = package_json_entry_case(
        r#"{"module":"esnext","moduleResolution":"bundler","resolveJsonModule":true,"noEmit":true}"#,
        r#"{"main":"./data.json"}"#,
        "external-pkg",
    );
    workspace.write(
        "project/node_modules/external-pkg/package.json",
        r#"{"main":"./data.json"}"#,
    );
    workspace.write(
        "project/node_modules/external-pkg/data.json",
        "{\"value\":1}\n",
    );
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "src/main.ts",
            "external-pkg",
            "/node_modules/external-pkg/data.json",
            "JSON module dependency requires compiler resolution",
        ],
    );
}

#[test]
fn supported_reference_directives_do_not_block_declaration_traversal() {
    let workspace = declaration_case();
    workspace.write(
        "node_modules/external-pkg/nested/index.d.ts",
        "/// <reference lib=\"es2022\" />\n/// <reference no-default-lib=\"true\" />\nexport interface Outside { value: string }\n",
    );
    assert_success(&workspace.run(&["scan", "--format", "json"]));
}

#[test]
fn custom_project_path_appears_in_bridge_guidance() {
    let workspace = Workspace::new();
    workspace.write("project/tsconfig.app.json", r#"{"files":["src/main.ts"]}"#);
    workspace.write("project/src/main.ts", MAIN);
    workspace.write("outside.ts", OUTSIDE);
    assert_rejected(
        &workspace,
        &["scan", "--project", "tsconfig.app.json", "--format", "json"],
        &[
            "outside the project boundary",
            "--project tsconfig.app.json",
            "--resolution-mode compiler-bridge",
        ],
    );
}

#[test]
fn an_imported_generated_source_requires_explicit_inclusion() {
    let workspace = import_case(
        "",
        "import './generated/schema';",
        "project/src/generated/schema.ts",
    );
    assert_rejected(
        &workspace,
        &["scan"],
        &[
            "src/main.ts",
            "./generated/schema",
            "generated implementation requires --include-generated",
        ],
    );
    assert_success(&workspace.run(&["scan", "--include-generated"]));
}

#[cfg(unix)]
#[test]
fn import_probes_reject_source_links_even_if_initial_discovery_does_not_visit_them() {
    use std::os::unix::fs::symlink;
    for (specifier, alias, destination, expected) in [
        (
            "./linked",
            "linked.ts",
            "../../outside.ts",
            "outside the project boundary",
        ),
        (
            "./linked/outside",
            "linked",
            "../..",
            "outside the project boundary",
        ),
        (
            "./linked/outside",
            "linked",
            "../../absent",
            "cannot resolve relevant symlink",
        ),
        (
            "./linked",
            "linked.ts",
            "../../absent.ts",
            "cannot resolve relevant symlink",
        ),
        (
            "./linked",
            "linked.d.ts",
            "../../outside.ts",
            "outside the project boundary",
        ),
    ] {
        let workspace = import_case("", &format!("import {specifier:?};"), "outside.ts");
        workspace.write(
            "project/tsconfig.json",
            r#"{"files":["src/main.ts"],"exclude":["src/linked*","src/linked/**"]}"#,
        );
        symlink(
            destination,
            workspace.root().join("project/src").join(alias),
        )
        .unwrap();
        assert_rejected(
            &workspace,
            &["extract", "Local", "--from", "src/main.ts", "--dry-run"],
            &["src/main.ts", specifier, expected],
        );
    }
}

#[cfg(unix)]
#[test]
fn a_symlinked_package_can_expose_declarations_but_cannot_hide_implementations() {
    let workspace = import_case(
        "",
        "export type Local = import('external-pkg').Outside;",
        "dependency/index.d.ts",
    );
    workspace.write("dependency/package.json", r#"{"types":"./index.d.ts"}"#);
    let modules = workspace.root().join("project/node_modules");
    fs::create_dir(&modules).unwrap();
    std::os::unix::fs::symlink("../../dependency", modules.join("external-pkg")).unwrap();
    assert_success(&workspace.run(&["scan"]));
    workspace.write(
        "dependency/index.d.ts",
        "export type { Outside } from './hidden';",
    );
    workspace.write("dependency/hidden.ts", OUTSIDE);
    assert_rejected(
        &workspace,
        &["scan", "--format", "json"],
        &[
            "/dependency/index.d.ts",
            "./hidden",
            "/dependency/hidden.ts",
            "outside the project boundary",
        ],
    );
}

#[cfg(target_os = "linux")]
#[test]
fn direct_external_implementation_is_rejected_without_opening_it() {
    use std::{
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };
    let workspace = Workspace::new();
    workspace.write("project/src/main.ts", MAIN);
    assert!(
        Command::new("mkfifo")
            .arg(workspace.root().join("outside.ts"))
            .status()
            .unwrap()
            .success()
    );
    let before = snapshot(workspace.root());
    let mut child = Command::new(env!("CARGO_BIN_EXE_type-tune"))
        .current_dir(workspace.root().join("project"))
        .args(["scan", "--format", "json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("Native blocked opening the external implementation FIFO");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("outside the project boundary"));
    assert_eq!(snapshot(workspace.root()), before);
}

fn assert_tsc_members(workspace: &Workspace, paths: &[&str]) {
    let cli = Path::new(env!("CARGO_MANIFEST_DIR"));
    let compiler = cli.join("../../node_modules/typescript/bin/tsc");
    let result = Command::new("node")
        .current_dir(workspace.root())
        .arg(compiler)
        .args(["--project", "project/tsconfig.json", "--listFilesOnly"])
        .output()
        .expect("optional parity suite requires Node and the repository's pinned TypeScript");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let names = String::from_utf8_lossy(&result.stdout).replace('\\', "/");
    for path in paths {
        assert!(
            names
                .lines()
                .any(|name| name.ends_with(&format!("/{path}"))),
            "{path} absent from {names}"
        );
    }
}

#[test]
#[ignore = "requires Node and the repository's pinned TypeScript"]
fn typescript_lists_the_implementation_and_declaration_members_of_the_boundary_fixtures() {
    let workspace = import_case("", MAIN, "outside.ts");
    assert_tsc_members(&workspace, &["project/src/main.ts", "outside.ts"]);
    for (options, source, _, target) in IMPORT_CASES {
        let workspace = import_case(options, source, target);
        assert_tsc_members(&workspace, &["project/src/main.ts", target]);
    }
    let workspace = transitive_case();
    assert_tsc_members(
        &workspace,
        &["project/src/main.ts", "project/src/middle.ts", "outside.ts"],
    );
    let workspace = declaration_case();
    assert_tsc_members(
        &workspace,
        &[
            "project/src/main.ts",
            "project/src/barrel.ts",
            "project/src/model.ts",
            "project/src/second.ts",
            "node_modules/external-pkg/index.d.ts",
            "node_modules/external-pkg/nested/index.d.ts",
        ],
    );
    add_hidden_source(&workspace);
    assert_tsc_members(&workspace, &["node_modules/external-pkg/nested/hidden.ts"]);
    let workspace = versioned_declaration_case();
    assert_tsc_members(&workspace, &["node_modules/external-pkg/alternate.d.ts"]);
    for (package, metadata) in [
        ("external-pkg", r#"{"types":"./model.ts"}"#),
        (
            "external-pkg",
            r#"{"exports":{".":{"import":{"types":"./model.ts"}}}}"#,
        ),
        (
            "external-pkg/public-model",
            r#"{"exports":{"./public-*":{"types":"./*.ts"}}}"#,
        ),
    ] {
        let workspace = package_case(package, metadata);
        assert_tsc_members(&workspace, &["node_modules/external-pkg/model.ts"]);
    }
    let workspace = import_case(
        "",
        "export type Local = import('external-pkg').Outside;",
        "node_modules/external-pkg.ts",
    );
    assert_tsc_members(&workspace, &["node_modules/external-pkg.ts"]);
    let workspace = declaration_case();
    workspace.write(
        "node_modules/external-pkg/nested/index.d.ts",
        "/// <reference path=\"./hidden.ts\" />\nexport interface Outside {}\n",
    );
    workspace.write("node_modules/external-pkg/nested/hidden.ts", OUTSIDE);
    assert_tsc_members(&workspace, &["node_modules/external-pkg/nested/hidden.ts"]);

    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"allowJs":true,"noEmit":true}}"#,
    );
    workspace.write(
        "project/src/main.ts",
        "import { Outside } from '../../outside.js';\nexport type Local = typeof Outside;\n",
    );
    workspace.write("outside.js", "export const Outside = { value: 'x' };\n");
    assert_tsc_members(&workspace, &["project/src/main.ts", "outside.js"]);

    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"ignoreDeprecations":"6.0","baseUrl":".","paths":{"@mod":["./src/safe","../outside"]}}}"#,
    );
    workspace.write("project/src/safe.ts", OUTSIDE);
    workspace.write("outside.ts", OUTSIDE);
    workspace.write(
        "project/src/main.ts",
        "import type { Outside } from '@mod';\nexport type Local = Outside;\n",
    );
    assert_tsc_members(&workspace, &["project/src/main.ts", "project/src/safe.ts"]);
    let listed = Command::new("node")
        .current_dir(workspace.root())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args(["--project", "project/tsconfig.json", "--listFilesOnly"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    assert!(
        !String::from_utf8_lossy(&listed.stdout)
            .replace('\\', "/")
            .contains("/outside.ts"),
        "TypeScript must not fall through to the later external alternative"
    );

    let workspace = Workspace::new();
    workspace.write(
        "project/tsconfig.json",
        r#"{"files":["src/main.ts"],"compilerOptions":{"resolveJsonModule":true,"module":"esnext","moduleResolution":"bundler","noEmit":true}}"#,
    );
    workspace.write("outside.json", "{\"value\":1}\n");
    workspace.write(
        "project/src/main.ts",
        "import data from '../../outside.json';\nexport type Local = typeof data;\n",
    );
    assert_tsc_members(&workspace, &["project/src/main.ts", "outside.json"]);

    // Package JS becomes a member only with allowJs + maxNodeModuleJsDepth.
    let workspace = package_js_entry_case(
        r#"{"module":"esnext","moduleResolution":"bundler","allowJs":true,"maxNodeModuleJsDepth":1,"noEmit":true}"#,
        r#"{"main":"./index.js"}"#,
        "external-pkg",
    );
    assert_tsc_members(
        &workspace,
        &["project/src/main.ts", "node_modules/external-pkg/index.js"],
    );
    let workspace = package_js_entry_case(
        r#"{"module":"esnext","moduleResolution":"bundler","allowJs":true,"noEmit":true}"#,
        r#"{"exports":{".":{"import":"./index.js"}}}"#,
        "external-pkg",
    );
    let listed = Command::new("node")
        .current_dir(workspace.root())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args(["--project", "project/tsconfig.json", "--listFilesOnly"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    assert!(
        !String::from_utf8_lossy(&listed.stdout)
            .replace('\\', "/")
            .contains("/external-pkg/index.js"),
        "package JS must stay out of the program without maxNodeModuleJsDepth"
    );

    // Package JSON membership follows resolveJsonModule / omitted-under-bundler evidence.
    let workspace = package_json_entry_case(
        r#"{"module":"esnext","moduleResolution":"bundler","resolveJsonModule":true,"noEmit":true}"#,
        r#"{"exports":{"./nested":"./nested.json"}}"#,
        "external-pkg/nested",
    );
    assert_tsc_members(
        &workspace,
        &[
            "project/src/main.ts",
            "node_modules/external-pkg/nested.json",
        ],
    );
    let workspace = package_json_entry_case(
        r#"{"module":"esnext","moduleResolution":"bundler","noEmit":true}"#,
        r#"{"main":"./data.json"}"#,
        "external-pkg",
    );
    assert_tsc_members(
        &workspace,
        &["project/src/main.ts", "node_modules/external-pkg/data.json"],
    );
    let workspace = package_json_entry_case(
        r#"{"module":"esnext","moduleResolution":"bundler","resolveJsonModule":false,"noEmit":true}"#,
        r#"{"main":"./data.json"}"#,
        "external-pkg",
    );
    let listed = Command::new("node")
        .current_dir(workspace.root())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/typescript/bin/tsc"))
        .args(["--project", "project/tsconfig.json", "--listFilesOnly"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    assert!(
        !String::from_utf8_lossy(&listed.stdout)
            .replace('\\', "/")
            .contains("/external-pkg/data.json"),
        "explicit resolveJsonModule:false must leave package JSON out of the program"
    );
}
