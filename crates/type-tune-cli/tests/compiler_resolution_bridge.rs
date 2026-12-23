//! The pinned compiler matrix exercises the real bridge on Linux and Windows.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};
use tempfile::TempDir;

const BRIDGE: [&str; 2] = ["--resolution-mode", "compiler-bridge"];
const APPLY: [&str; 4] = ["apply", "--plan", "plan.json", "--accept-unreviewed"];

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn package(version: &str) -> PathBuf {
    if version == "60" {
        repo().join("node_modules/typescript")
    } else {
        repo().join(format!(
            "tests/compiler-versions/node_modules/typescript{version}"
        ))
    }
    .canonicalize()
    .expect("install the repository and pinned compiler dependencies")
}

#[cfg(windows)]
fn link_or_copy_directory(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            link_or_copy_directory(&entry.path(), &target);
        } else if fs::hard_link(entry.path(), &target).is_err() {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn install_compiler(root: &Path, version: &str) {
    let source = package(version);
    let modules = root.join("node_modules");
    let bin = modules.join(".bin");
    fs::create_dir_all(&bin).unwrap();
    let target = modules.join("typescript");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(source, target).unwrap();
        std::os::unix::fs::symlink("../typescript/bin/tsc", bin.join("tsc")).unwrap();
    }
    #[cfg(windows)]
    {
        link_or_copy_directory(&source.join("lib"), &target.join("lib"));
        link_or_copy_directory(&source.join("bin"), &target.join("bin"));
        fs::copy(source.join("package.json"), target.join("package.json")).unwrap();
        fs::write(
            bin.join("tsc.cmd"),
            "@node \"%~dp0..\\typescript\\bin\\tsc\" %*\r\n",
        )
        .unwrap();
    }
}

struct Fixture {
    _workspace: TempDir,
    project: PathBuf,
}

impl Fixture {
    fn new(version: Option<&str>) -> Self {
        let workspace = TempDir::new().unwrap();
        if let Some(version) = version {
            install_compiler(workspace.path(), version);
        }
        let project = workspace.path().join("project");
        fs::create_dir(&project).unwrap();
        let fixture = Self {
            _workspace: workspace,
            project,
        };
        fixture.config("ESNext", "bundler", json!({}));
        fixture.write("src/model.ts", "export interface User { name: string }\n");
        fixture.write(
            "src/a.ts",
            "import type { User } from './model.js'; export type A = User;\n",
        );
        fixture.write("src/b.ts", "export type B = import('./model.js').User;\n");
        fixture
    }

    fn path(&self) -> &Path {
        &self.project
    }

    fn config(&self, module: &str, mode: &str, extra: Value) {
        let mut options = json!({
            "target": "ES2020", "module": module, "moduleResolution": mode,
            "types": [], "strict": true
        });
        options
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        self.write_json(
            "tsconfig.json",
            &json!({ "compilerOptions": options, "include": ["src"] }),
        );
    }

    fn write(&self, name: &str, content: impl AsRef<[u8]>) {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn write_json(&self, name: &str, content: &Value) {
        self.write(name, serde_json::to_vec_pretty(content).unwrap());
    }

    fn read_json(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.path().join(name)).unwrap()).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_type-tune"));
        command
            .current_dir(self.path())
            .env_remove("TYPE_TUNE_NODE")
            .args(args);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn bridge(&self, args: &[&str]) -> Output {
        self.command(args).args(BRIDGE).output().unwrap()
    }

    fn plan(&self, bridge: bool) {
        let mut command = self.command(&[
            "plan",
            "--out",
            "plan.json",
            "--markdown",
            "plan.md",
            "--default-status",
            "apply",
        ]);
        if bridge {
            command.args(BRIDGE);
        }
        success(command.output().unwrap());
        let plan = self.read_json("plan.json");
        assert_eq!(plan["entries"].as_array().unwrap().len(), 1);
    }
}

fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Directory,
    File(Vec<u8>),
    Link(PathBuf),
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Entry> {
    fn visit(root: &Path, dir: &Path, result: &mut BTreeMap<PathBuf, Entry>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            let value = if kind.is_symlink() {
                Entry::Link(fs::read_link(&path).unwrap())
            } else if kind.is_dir() {
                visit(root, &path, result);
                Entry::Directory
            } else {
                Entry::File(fs::read(&path).unwrap())
            };
            result.insert(path.strip_prefix(root).unwrap().to_path_buf(), value);
        }
    }
    let mut entries = BTreeMap::new();
    visit(root, root, &mut entries);
    entries
}

fn rejected_unchanged(root: &Path, mut command: Command, diagnostic: &str) {
    let before = snapshot(root);
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        stderr
            .to_ascii_lowercase()
            .contains(&diagnostic.to_ascii_lowercase()),
        "expected {diagnostic:?} in {stderr:?}"
    );
    assert_eq!(before, snapshot(root));
}

fn bridge_command(fixture: &Fixture, args: &[&str]) -> Command {
    let mut command = fixture.command(args);
    command.args(BRIDGE);
    command
}

#[test]
#[ignore = "requires pinned TypeScript installations"]
fn exercised_compiler_and_module_resolution_matrix() {
    for version in ["49", "55", "58", "60"] {
        let fixture = Fixture::new(Some(version));
        let extra = if version == "60" {
            json!({"ignoreDeprecations": "6.0"})
        } else {
            json!({})
        };
        let mut modes = vec![
            ("ESNext", if version == "49" { "node" } else { "node10" }),
            ("Node16", "node16"),
            ("NodeNext", "nodenext"),
        ];
        modes.push(("ESNext", "classic"));
        if version != "49" {
            modes.push(("ESNext", "bundler"));
        }
        for (module, mode) in modes {
            fixture.config(module, mode, extra.clone());
            let native = success(fixture.run(&["scan", "--format", "json"]));
            let compiler = success(fixture.bridge(&["scan", "--format", "json"]));
            let native_json: Value = serde_json::from_slice(&native.stdout).unwrap();
            let json: Value = serde_json::from_slice(&compiler.stdout).unwrap();
            assert_eq!(native_json["candidates"], json["candidates"]);
            assert!(native_json.get("duplicateGroups").is_none());
            assert_eq!(json["duplicateGroups"].as_array().unwrap().len(), 1);
            assert_eq!(
                json["candidates"][0]["referrerPaths"],
                json!(["src/a.ts", "src/b.ts"])
            );
        }
        if version == "49" {
            fixture.config("ESNext", "bundler", extra);
            rejected_unchanged(
                fixture.path(),
                bridge_command(&fixture, &["scan"]),
                "moduleResolution",
            );
        }
    }
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn reports_only_exact_supported_structural_duplicates_deterministically() {
    let fixture = Fixture::new(Some("60"));
    fixture.write(
        "src/a.ts",
        r#"export type User = { readonly id: string; name?: string; nested: { code: 1 | 2 } };
export interface Branded { readonly __brand: unique symbol; value: string }
export type Generic<T> = { value: T };
export type Recursive = { next?: Recursive };
export type OptionalDifferent = { readonly id: string; name: string; nested: { code: 1 | 2 } };
export type ReadonlyDifferent = { id: string; name?: string; nested: { code: 1 | 2 } };
export type MappedReadonly = Readonly<{ value: string }>;
export type AnyValue = { value: any };
class NominalA { private marker!: void; value!: string }
export type NominalAliasA = NominalA;
"#,
    );
    fixture.write(
        "src/b.ts",
        r#"export interface Customer { nested: { code: 2 | 1 }; name?: string; readonly id: string }
export type OtherBrand = { readonly __brand: unique symbol; value: string };
export type DifferentLiteral = { nested: { code: 1 | 3 }; name?: string; readonly id: string };
export interface ExplicitReadonly { readonly value: string }
export type StringValue = { value: string };
class NominalB { private marker!: void; value!: string }
export type NominalAliasB = NominalB;
"#,
    );
    fixture.write(
        "src/ref-string.ts",
        "export interface Ref { value: string }\n",
    );
    fixture.write(
        "src/ref-number.ts",
        "export interface Ref { value: number }\n",
    );
    fixture.write(
        "src/use-string.ts",
        "export type RefString = { ref: import('./ref-string.js').Ref };\n",
    );
    fixture.write(
        "src/use-number.ts",
        "export type RefNumber = { ref: import('./ref-number.js').Ref };\n",
    );
    fixture.write("src/other/package.json", r#"{"name":"@fixture/other"}"#);
    fixture.write(
        "src/other/remote.ts",
        "export interface Remote { nested: { code: 1 | 2 }; readonly id: string; name?: string }\n",
    );
    fixture.write(
        "src/c.ts",
        "export type CrossPackage = { id: string; name?: string; readonly nested: { code: 1 | 2 } };\n",
    );
    let before = snapshot(fixture.path());
    let first_output = success(fixture.bridge(&["scan", "--format", "json"]));
    if std::env::var_os("TYPE_TUNE_BRIDGE_TIMINGS").is_some() {
        eprint!("{}", String::from_utf8_lossy(&first_output.stderr));
    }
    let first = serde_json::from_slice::<Value>(&first_output.stdout).unwrap();
    let second = serde_json::from_slice::<Value>(
        &success(fixture.bridge(&["scan", "--format", "json"])).stdout,
    )
    .unwrap();
    assert_eq!(first["duplicateGroups"], second["duplicateGroups"]);
    let groups = first["duplicateGroups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    let main_group = groups
        .iter()
        .find(|group| {
            group["declarations"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["name"] == "User"))
        })
        .unwrap();
    let declarations = main_group["declarations"].as_array().unwrap();
    assert_eq!(declarations.len(), 3);
    assert_eq!(declarations[0]["name"], "User");
    assert_eq!(declarations[1]["name"], "Customer");
    assert_eq!(declarations[2]["name"], "Remote");
    assert_eq!(declarations[2]["packageName"], "@fixture/other");
    let names = declarations
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    for excluded in [
        "Branded",
        "OtherBrand",
        "Generic",
        "Recursive",
        "OptionalDifferent",
        "ReadonlyDifferent",
        "DifferentLiteral",
        "RefString",
        "RefNumber",
        "NominalAliasA",
        "NominalAliasB",
        "AnyValue",
    ] {
        assert!(!names.contains(&excluded));
    }
    assert_eq!(main_group["propertyCount"], 3);
    assert!(
        main_group["matchingEvidence"]
            .as_str()
            .unwrap()
            .contains("exact")
    );
    for unsupported in ["MappedReadonly", "ExplicitReadonly"] {
        assert!(!groups.iter().any(|group| {
            group["declarations"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["name"] == unsupported))
        }));
    }
    let text = String::from_utf8(success(fixture.bridge(&["scan"])).stdout).unwrap();
    assert!(text.contains("Structural duplicate candidates (review only):"));
    assert!(text.contains("User (src/a.ts:"));
    assert!(text.contains("Remote (src/other/remote.ts:"));
    assert_eq!(before, snapshot(fixture.path()));
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn reports_only_exact_supported_function_duplicates_and_preserves_sources() {
    let fixture = Fixture::new(Some("60"));
    fixture.write("src/one/package.json", r#"{"name":"@fixture/one"}"#);
    fixture.write("src/two/package.json", r#"{"name":"@fixture/two"}"#);
    fixture.write("src/one/a.ts", "export function double(value: number): number { const result = value * 2; return result; }\n");
    fixture.write("src/two/b.ts", "// formatting and names differ\nexport function scale(input: number): number { const answer=input*2; return answer; }\n");
    fixture.write(
        "src/two/arrow.ts",
        "export const arrow = (n: number): number => n * 2;\n",
    );
    fixture.write(
        "src/one/arrow-copy.ts",
        "export const arrowCopy = (amount: number): number => amount * 2;\n",
    );
    fixture.write(
        "src/one/payload.ts",
        // Same checker display name, different module-scoped interface symbols.
        "export interface Payload { left: string }\nexport function echoLeft(value: Payload): Payload { return value; }\n",
    );
    fixture.write(
        "src/two/payload.ts",
        "export interface Payload { right: string }\nexport function echoRight(value: Payload): Payload { return value; }\n",
    );
    fixture.write("src/negative.ts", r#"
export function addOne(value: number): number { return value + 1; }
export function addTwo(other: number): number { return other + 2; }
export function divide(value: number): number { return value / 2; }
export function positiveZero(value: number): number { return value * 0; }
export function negativeZero(value: number): number { return value * -0; }
export function unaryPlus(value: number): number { return +value; }
export function unaryIdentity(value: number): number { return value; }
export function grouped(first: number, second: number): number { return (first + second) * 2; }
export function differentlyGrouped(first: number, second: number): number { return first + (second * 2); }
export function typed(value: string): string { return value; }
export function typedNumber(value: number): number { return value + 0; }
let external = 2;
export function captured(value: number): number { return value * external; }
export function unresolved(value: number): number { return value * missingFactor; }
export function called(value: number): number { return Math.abs(value); }
export async function asyncDouble(value: number): Promise<number> { return value * 2; }
export function* generated(value: number) { yield value * 2; }
export function generic<T extends number>(value: T): T { return value; }
export function overloaded(value: number): number;
export function overloaded(value: number): number { return value; }
export function mutating(value: { n: number }): number { return value.n++; }
export function subtract(first: number, second: number): number { return first - second; }
export function reversed(second: number, first: number): number { return first - second; }
export function optional(value: number, extra?: number): number { return value * 2; }
export function defaulted(value: number = 1): number { return value * 2; }
export function rest(...values: number[]): number { return values.length; }
export function shadowed(value: number, flag: boolean): number { if (flag) { const value2 = value * 2; return value2; } return value; }
export function bindingSource(value: number, flag: number): number { if (flag) { const result = value * 2; return result; } return value; }
export function shadowIdentity(input: number, value: number): number { if (value) { const answer = value * 2; return answer; } return input; }
"#);
    fixture.write(
        "src/generated/hidden.generated.ts",
        "export function hidden(value: number): number { return value * 2; }\n",
    );
    let before = snapshot(fixture.path());
    let output = success(fixture.bridge(&["scan", "--format", "json"]));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let groups = json["duplicateFunctionGroups"].as_array().unwrap();
    assert_eq!(groups.len(), 2, "{json:#}");
    assert!(!groups.iter().any(|group| {
        group["declarations"]
            .as_array()
            .is_some_and(|declarations| {
                declarations.iter().any(|declaration| {
                    declaration["name"] == "echoLeft" || declaration["name"] == "echoRight"
                })
            })
    }));
    let function_group = groups
        .iter()
        .find(|g| g["declarations"][0]["kind"] == "functionDeclaration")
        .unwrap();
    let declarations = function_group["declarations"].as_array().unwrap();
    assert_eq!(declarations.len(), 2);
    assert_eq!(declarations[0]["packageName"], "@fixture/one");
    assert_eq!(declarations[1]["packageName"], "@fixture/two");
    let arrow_group = groups
        .iter()
        .find(|g| g["declarations"][0]["kind"] == "arrowFunction")
        .unwrap();
    assert_eq!(arrow_group["declarations"].as_array().unwrap().len(), 2);
    assert_eq!(json["duplicateGroups"].as_array().unwrap().len(), 1);
    let second: Value =
        serde_json::from_slice(&success(fixture.bridge(&["scan", "--format", "json"])).stdout)
            .unwrap();
    assert_eq!(json, second);
    assert_eq!(snapshot(fixture.path()), before);
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn apply_graph_validation_skips_duplicate_extraction() {
    let fixture = Fixture::new(Some("60"));
    fixture.plan(true);
    let mut command = bridge_command(&fixture, &APPLY);
    command.env("TYPE_TUNE_BRIDGE_TIMINGS", "1");
    let output = success(command.output().unwrap());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("\"duplicateAnalysis\":0"), "{stderr}");
    assert!(
        stderr.contains("\"duplicateFunctionAnalysis\":0"),
        "{stderr}"
    );
}

#[test]
#[ignore = "manual Compiler Bridge duplicate-function performance measurement"]
fn measure_duplicate_function_analysis_on_representative_fixture() {
    let fixture = Fixture::new(Some("60"));
    let mut source = String::new();
    for index in 0..250 {
        source.push_str(&format!("export function first{index}(value: number): number {{ const result = value * 2 + {index}; return result; }}\n"));
        source.push_str(&format!("export function second{index}(input: number): number {{ const answer=input*2+{index}; return answer; }}\n"));
    }
    fixture.write("src/representative.ts", source);
    let mut command = fixture.command(&["scan", "--format", "json"]);
    command.args(BRIDGE).env("TYPE_TUNE_BRIDGE_TIMINGS", "1");
    let output = success(command.output().unwrap());
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        json["duplicateFunctionGroups"].as_array().unwrap().len(),
        250
    );
    eprintln!("{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn projects_without_supported_duplicates_keep_duplicate_groups_empty() {
    let fixture = Fixture::new(Some("60"));
    fixture.config(
        "ESNext",
        "bundler",
        json!({"exactOptionalPropertyTypes": true}),
    );
    fixture.write("src/model.ts", "export interface User { name?: string }\n");
    fixture.write("src/a.ts", "export type First = { name?: string };\n");
    fixture.write("src/b.ts", "export type Second = { id: number };\n");
    let output = success(fixture.bridge(&["scan", "--format", "json"]));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        json.get("duplicateGroups")
            .is_none_or(|groups| groups.as_array().is_some_and(Vec::is_empty))
    );
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn duplicate_groups_follow_generated_file_selection() {
    let fixture = Fixture::new(Some("60"));
    fixture.config("ESNext", "bundler", json!({}));
    fixture.write("src/model.ts", "export interface User { name: string }\nexport function visible(value: number): number { return value * 2; }\n");
    fixture.write("src/a.ts", "export type First = { id: string };\n");
    fixture.write("src/b.ts", "export type Second = { id: number };\n");
    fixture.write(
        "generated/Generated.ts",
        "export interface Generated { id: string }\nexport function generated(value: number): number { return value * 2; }\n",
    );
    fixture.write_json(
        "tsconfig.json",
        &json!({"compilerOptions":{"target":"ES2020","module":"ESNext","moduleResolution":"bundler","types":[],"strict":true},"include":["src","generated"]}),
    );

    let default = success(fixture.bridge(&["scan", "--format", "json"]));
    let default: Value = serde_json::from_slice(&default.stdout).unwrap();
    assert!(default.get("duplicateGroups").is_none());
    assert!(default.get("duplicateFunctionGroups").is_none());
    let included = success(fixture.bridge(&["scan", "--format", "json", "--include-generated"]));
    let included: Value = serde_json::from_slice(&included.stdout).unwrap();
    let declarations = included["duplicateGroups"][0]["declarations"]
        .as_array()
        .unwrap();
    assert_eq!(declarations.len(), 2);
    assert!(
        declarations
            .iter()
            .any(|entry| entry["sourcePath"] == "generated/Generated.ts")
    );
    assert_eq!(
        included["duplicateFunctionGroups"][0]["declarations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        included["duplicateFunctionGroups"][0]["declarations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["sourcePath"] == "generated/Generated.ts")
    );
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn reviewed_apply_extract_and_compiler_rollback() {
    let fixture = Fixture::new(Some("60"));
    fixture.config(
        "ESNext",
        "bundler",
        json!({"paths": {"@app/*": ["./src/*"]}}),
    );
    fixture.write(
        "src/a.ts",
        "import type { User } from '@app/model'; export type A = User;\n",
    );
    fixture.plan(true);
    let first = fixture.read_json("plan.json");
    fixture.plan(true);
    let second = fixture.read_json("plan.json");
    assert_eq!(first["entries"], second["entries"]);
    assert_eq!(first["resolution"], second["resolution"]);
    assert_eq!(first["resolution"]["mode"], "compiler-bridge");

    let reviewed = ["apply", "--plan", "plan.json", "--markdown", "plan.md"];
    let before = snapshot(fixture.path());
    success(
        fixture
            .command(&reviewed)
            .arg("--dry-run")
            .output()
            .unwrap(),
    );
    assert_eq!(before, snapshot(fixture.path()));
    success(fixture.run(&reviewed));
    assert!(fixture.path().join("src/types/src.ts").is_file());
    let read = |file: &str| fs::read_to_string(fixture.path().join(file)).unwrap();
    assert!(
        read("src/a.ts").contains("types/src"),
        "{}",
        read("src/a.ts")
    );
    assert!(
        read("src/model.ts").contains("types/src"),
        "{}",
        read("src/model.ts")
    );
    assert!(read("src/b.ts").contains("import('./model.js').User"));
    let tsc = package("60").join("bin/tsc");
    success(
        Command::new("node")
            .arg(tsc)
            .arg("--noEmit")
            .current_dir(fixture.path())
            .output()
            .unwrap(),
    );

    let fixture = Fixture::new(Some("60"));
    let extract = ["extract", "User", "--from", "src/model.ts"];
    success(fixture.bridge(&extract));
    assert!(fixture.path().join("src/types/src.ts").is_file());

    let fixture = Fixture::new(Some("60"));
    fixture.write("src/type-error.ts", "export const failure: string = 42;\n");
    fixture.plan(true);
    rejected_unchanged(
        fixture.path(),
        fixture.command(&APPLY),
        "rolled back file changes",
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &extract),
        "rolled back file changes",
    );
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn plan_resolver_contract_and_legacy_native_plans() {
    let fixture = Fixture::new(Some("60"));
    fixture.plan(true);
    let bridge = fixture.read_json("plan.json");
    rejected_unchanged(
        fixture.path(),
        {
            let mut command = fixture.command(&APPLY);
            command.args(["--resolution-mode", "native"]);
            command
        },
        "conflicts with the plan",
    );
    for (resolution, diagnostic) in [
        (json!({"mode": "unknown"}), "unknown variant"),
        (json!({"mode": "native"}), "Stale plan entry"),
        (
            json!({"mode": "compiler-bridge", "graphFingerprint": "0".repeat(64)}),
            "Stale compiler resolution graph",
        ),
        (Value::Null, "Could not parse plan JSON"),
    ] {
        let mut changed = bridge.clone();
        changed["resolution"] = resolution;
        fixture.write_json("plan.json", &changed);
        rejected_unchanged(fixture.path(), fixture.command(&APPLY), diagnostic);
    }
    let mut changed = bridge;
    changed["version"] = json!(1);
    changed.as_object_mut().unwrap().remove("resolution");
    fixture.write_json("plan.json", &changed);
    rejected_unchanged(fixture.path(), fixture.command(&APPLY), "Stale plan entry");

    fixture.plan(false);
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &APPLY),
        "conflicts with the plan",
    );
    let mut legacy = fixture.read_json("plan.json");
    legacy.as_object_mut().unwrap().remove("resolution");
    fixture.write_json("plan.json", &legacy);
    rejected_unchanged(fixture.path(), fixture.command(&APPLY), "ambiguous plan");

    legacy["version"] = json!(1);
    let entry = &mut legacy["entries"][0];
    let candidate = serde_json::from_value(entry["candidate"].clone()).unwrap();
    let source = fs::read_to_string(fixture.path().join("src/model.ts")).unwrap();
    entry["sourceFingerprint"] =
        json!(type_tune_core::plan::create_source_fingerprint(&candidate, &source).unwrap());
    fixture.write_json("plan.json", &legacy);
    success(fixture.run(&APPLY));
    assert!(fixture.path().join("src/types/src.ts").is_file());

    let fixture = Fixture::new(Some("60"));
    fixture.plan(false);
    success(fixture.run(&APPLY));
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn stale_source_and_changed_resolution_reject_before_write() {
    let fixture = Fixture::new(Some("60"));
    fixture.write("src/a.ts", "import type { User } from './model.js'; import type { Flavor } from 'flavor'; export type A = User & Flavor;\n");
    fixture.write(
        "node_modules/flavor/package.json",
        r#"{"types":"first.d.ts"}"#,
    );
    fixture.write(
        "node_modules/flavor/first.d.ts",
        "export type Flavor = { a: string };",
    );
    fixture.write(
        "node_modules/flavor/second.d.ts",
        "export type Flavor = { b: string };",
    );
    fixture.plan(true);
    fixture.write(
        "node_modules/flavor/package.json",
        r#"{"types":"second.d.ts"}"#,
    );
    rejected_unchanged(
        fixture.path(),
        fixture.command(&APPLY),
        "Stale compiler resolution graph",
    );
    fixture.plan(true);
    fixture.write(
        "src/model.ts",
        "export interface User { name: string; updated: boolean }\n",
    );
    rejected_unchanged(
        fixture.path(),
        fixture.command(&APPLY),
        "Stale compiler resolution graph",
    );
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn declaration_only_chains_are_accepted_but_implementation_chains_are_fail_closed() {
    let fixture = Fixture::new(Some("60"));
    fixture.write(
        "node_modules/declared/package.json",
        r#"{"exports": {".": {"types": "./index.d.ts"}}}"#,
    );
    fixture.write(
        "node_modules/declared/index.d.ts",
        "export type { External } from './next.js';",
    );
    fixture.write(
        "node_modules/declared/next.d.ts",
        "export interface External { value: string }",
    );
    fixture.write(
        "src/declaration-client.ts",
        "import type { External } from 'declared'; export type D = External;",
    );
    success(fixture.bridge(&["scan", "--format", "json"]));
    fixture.write(
        "node_modules/declared/index.d.ts",
        "export type { External } from '../../src/internal.js';",
    );
    fixture.write(
        "src/internal.ts",
        "export interface External { value: string };",
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["scan"]),
        "declaration-mediated implementation edge",
    );
}

#[test]
#[ignore = "requires TypeScript 6.0 and 4.9"]
fn external_and_package_implementation_sources_are_refused() {
    for (version, mode) in [("60", "bundler"), ("49", "node")] {
        let fixture = Fixture::new(Some(version));
        fixture.config("ESNext", mode, json!({}));
        let outside = fixture._workspace.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("hidden.ts"), "export type Hidden = string;").unwrap();
        let relative = "../../outside/hidden";
        let dependency =
            format!("import type {{ Hidden }} from {relative:?}; export type H = Hidden;");
        for (name, value) in [
            ("src/external.ts", dependency.clone()),
            (
                "src/external.ts",
                format!("export type H = import({relative:?}).Hidden;"),
            ),
            (
                "src/external.ts",
                format!(
                    "/// <reference path={:?} />\nexport type H = string;",
                    format!("{relative}.ts")
                ),
            ),
        ] {
            fixture.write(name, value);
            rejected_unchanged(
                fixture.path(),
                bridge_command(&fixture, &["plan", "--out", "plan.json"]),
                "before reading it",
            );
        }
        fixture.write(
            "src/external.ts",
            "import type { Hidden } from 'banned'; export type H = Hidden;",
        );
        let manifest = if version == "60" {
            r#"{"exports":{".":{"types":"./index.d.ts"}}}"#
        } else {
            r#"{"types":"fallback.d.ts","typesVersions":{"*":{"fallback.d.ts":["index.d.ts"]}}}"#
        };
        fixture.write("node_modules/banned/package.json", manifest);
        fixture.write(
            "node_modules/banned/index.d.ts",
            "export type { Hidden } from '../../../outside/hidden';",
        );
        rejected_unchanged(
            fixture._workspace.path(),
            bridge_command(&fixture, &["scan"]),
            "before reading it",
        );
        fixture.write(
            "node_modules/banned/index.d.ts",
            "export type { Hidden } from './internal.js';",
        );
        fixture.write(
            "node_modules/banned/internal.ts",
            "export type Hidden = boolean;",
        );
        rejected_unchanged(
            fixture._workspace.path(),
            bridge_command(&fixture, &["extract", "User", "--from", "src/model.ts"]),
            "before reading it",
        );
        fixture.write(
            "src/external.ts",
            "export type H = import('./middle.js').H;",
        );
        fixture.write("src/middle.ts", dependency);
        rejected_unchanged(
            fixture._workspace.path(),
            bridge_command(&fixture, &["scan"]),
            "before reading it",
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires TypeScript 5.8"]
fn resolves_peer_metadata_for_symlinked_packages_without_authorizing_implementations() {
    let fixture = Fixture::new(Some("58"));
    let store = "node_modules/.pnpm/declared@1.0.0_peer@1.0.0/node_modules";
    let manifest = format!("{store}/declared/package.json");
    let package = |types: &str| {
        json!({
            "name": "declared", "version": "1.0.0", "types": types,
            "peerDependencies": { "peer": "^1.0.0" }
        })
    };
    fixture.write_json(&manifest, &package("index.d.ts"));
    fixture.write_json(
        &format!("{store}/peer/package.json"),
        &json!({ "name": "peer", "version": "1.0.0" }),
    );
    fixture.write(
        &format!("{store}/declared/index.d.ts"),
        "export interface External { value: string }",
    );
    std::os::unix::fs::symlink(
        fixture.path().join(store).join("declared"),
        fixture.path().join("node_modules/declared"),
    )
    .unwrap();
    fixture.write(
        "src/declaration-client.ts",
        "import type { External } from 'declared'; export type D = External;",
    );
    let args = ["scan", "--format", "json"];
    let bridge: Value = serde_json::from_slice(&success(fixture.bridge(&args)).stdout).unwrap();
    let native: Value = serde_json::from_slice(&success(fixture.run(&args)).stdout).unwrap();
    assert_eq!(bridge["candidates"], native["candidates"]);

    fixture.write_json(&manifest, &package("implementation.ts"));
    fixture.write(
        &format!("{store}/declared/implementation.ts"),
        "export interface External { value: string }",
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &args),
        "before reading it",
    );
}

#[cfg(unix)]
#[test]
#[ignore = "requires TypeScript 6.0"]
fn package_boundary_lookup_stays_inside_root_when_nested_manifest_is_a_symlink() {
    let fixture = Fixture::new(Some("60"));
    let outside = fixture._workspace.path().join("project-sibling");
    fs::create_dir_all(&outside).unwrap();
    let outside_manifest = outside.join("package.json");
    fs::write(&outside_manifest, r#"{"name":"@outside"}"#).unwrap();
    fixture.write("package.json", r#"{"name":"@inside"}"#);
    fs::create_dir_all(fixture.path().join("src/other")).unwrap();
    std::os::unix::fs::symlink(
        &outside_manifest,
        fixture.path().join("src/other/package.json"),
    )
    .unwrap();
    fixture.write("src/a.ts", "export type Local = { value: string };\n");
    fixture.write(
        "src/other/b.ts",
        "export interface Nested { value: string }\n",
    );

    let output = success(fixture.bridge(&["scan", "--format", "json"]));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let declarations = json["duplicateGroups"][0]["declarations"]
        .as_array()
        .unwrap();
    assert_eq!(declarations.len(), 2);
    assert_eq!(declarations[0]["packageName"], "@inside");
    assert_eq!(declarations[1]["packageName"], "@inside");
}

#[cfg(unix)]
#[test]
#[ignore = "requires TypeScript 6.0"]
fn symlinked_packages_internal_aliases_and_disguised_sources_are_refused() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new(Some("60"));
    let package = TempDir::new().unwrap();
    fs::write(
        package.path().join("package.json"),
        r#"{"types":"index.d.ts"}"#,
    )
    .unwrap();
    fs::write(
        package.path().join("index.d.ts"),
        "export type { Hidden } from './hidden';",
    )
    .unwrap();
    fs::write(
        package.path().join("hidden.ts"),
        "export type Hidden = string;",
    )
    .unwrap();
    fs::create_dir(fixture.path().join("node_modules")).unwrap();
    symlink(package.path(), fixture.path().join("node_modules/linked")).unwrap();
    fixture.write(
        "src/external.ts",
        "import type { Hidden } from 'linked'; export type H = Hidden;",
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["scan"]),
        "before reading it",
    );

    fixture.write(
        "src/external.ts",
        "export type H = import('../alias').User;",
    );
    symlink("src/model.ts", fixture.path().join("alias.ts")).unwrap();
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["scan"]),
        "implementation symlink or alias",
    );

    fixture.write(
        "src/external.ts",
        "export type H = import('../disguised').Hidden;",
    );
    symlink(
        package.path().join("hidden.ts"),
        fixture.path().join("disguised.d.ts"),
    )
    .unwrap();
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["scan"]),
        "before reading it",
    );
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn unsupported_framework_graphs_and_unresolved_modules_are_refused() {
    let fixture = Fixture::new(Some("60"));
    fixture.write("src/App.vue", "<template>{{ value }}</template>");
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["plan"]),
        "Vue source",
    );
    fs::remove_file(fixture.path().join("src/App.vue")).unwrap();
    fixture.write("nuxt.config.ts", "export default {};");
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["scan"]),
        "Nuxt configuration",
    );
    fs::remove_file(fixture.path().join("nuxt.config.ts")).unwrap();
    fixture.write_json(
        "tsconfig.json",
        &json!({"references": [{"path":"./.nuxt"}], "include":["src"]}),
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["scan"]),
        "unsupported project references",
    );
    fixture.config("ESNext", "bundler", json!({}));
    fixture.write(
        "src/missing.ts",
        "export type Missing = import('missing-package').Missing;",
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["scan"]),
        "Incomplete compiler graph",
    );
}

#[test]
fn missing_typescript_is_actionable_without_a_native_fallback() {
    let fixture = Fixture::new(None);
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["plan"]),
        "install TypeScript",
    );
    success(fixture.run(&["scan"]));
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn missing_node_and_invalid_responses_reject_before_write() {
    let fixture = Fixture::new(Some("60"));
    fixture.plan(true);
    let mut command = fixture.command(&APPLY);
    command.env("TYPE_TUNE_NODE", fixture.path().join("missing-node"));
    rejected_unchanged(fixture.path(), command, "install Node.js");

    // Small native executables make malformed and partial output tests portable without a shell.
    let fake = fixture
        .path()
        .join(format!("fake-node{}", std::env::consts::EXE_SUFFIX));
    fixture.write(
        "fake.rs",
        r#"fn main() {
        use std::io::Read;
        std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
        print!("{}", std::env::var("BRIDGE_TEST_OUTPUT").unwrap());
    }"#,
    );
    success(
        Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| OsStr::new("rustc").to_owned()))
            .arg(fixture.path().join("fake.rs"))
            .arg("-o")
            .arg(&fake)
            .output()
            .unwrap(),
    );
    let normalized = |file: &str| {
        let path = fixture.path().join(file).canonicalize().unwrap();
        let identity = path.to_str().unwrap();
        identity
            .strip_prefix(r"\\?\")
            .unwrap_or(identity)
            .to_owned()
    };
    let sources = ["src/model.ts", "src/a.ts", "src/b.ts"].map(|file| {
        let path = normalized(file);
        let text = fs::read_to_string(&path).unwrap();
        json!({
            "logical": path, "canonical": path, "role": "implementation",
            "hash": type_tune_core::hash::sha256(&text), "outgoing": 0
        })
    });
    let incomplete = json!({
        "protocol": "type-tune.compiler-resolution.v2", "status": "complete",
        "compilerVersion": "6.0.3", "mode": 100, "sources": sources, "edges": [],
        "metadata": [], "timings": {"startup": 0, "compilerLoad": 0, "config": 0, "program": 0, "graph": 0},
        "peakRssKiB": 0,
    });
    for (payload, diagnostic) in [
        ("this is not JSON".into(), "malformed or incomplete compiler response"),
        (incomplete.to_string(), "incomplete compiler graph"),
        (json!({"protocol":"type-tune.compiler-resolution.v2","status":"complete","compilerVersion":"6.0.3","mode":100,"sources":[],"edges":[],"metadata":[],"timings":{"startup":0,"compilerLoad":0,"config":0,"program":0,"graph":0},"peakRssKiB":0}).to_string(), "invalid compiler graph size"),
    ] {
        let mut command = fixture.command(&APPLY);
        command.env("TYPE_TUNE_NODE", &fake).env("BRIDGE_TEST_OUTPUT", payload);
        rejected_unchanged(fixture.path(), command, diagnostic);
    }
}

#[test]
#[ignore = "requires Node"]
fn unsupported_typescript_version_is_rejected() {
    let fixture = Fixture::new(None);
    fixture.write(
        "node_modules/typescript/lib/typescript.js",
        "module.exports = { version: '5.1.6' };",
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["plan"]),
        "Unsupported TypeScript 5.1.6",
    );
}

#[test]
#[ignore = "requires TypeScript 6.0"]
fn guarded_host_never_opens_external_implementation_contents() {
    let fixture = Fixture::new(None);
    let external = TempDir::new().unwrap();
    let source = external.path().join("hidden.ts");
    fs::write(&source, "export interface Hidden { value: string }").unwrap();
    let compiler = package("60").join("lib/typescript.js");
    let js_string = |path: &Path| serde_json::to_string(path.to_str().unwrap()).unwrap();
    fixture.write(
        "node_modules/typescript/lib/typescript.js",
        format!(
            r#"
const fs = require("node:fs");
const path = require("node:path");
const original = fs.readFileSync;
const watched = fs.realpathSync.native({source});
fs.readFileSync = function (file, ...args) {{
  if (typeof file === "string" && path.basename(file) === "hidden.ts" &&
      fs.realpathSync.native(file) === watched) {{
    fs.writeFileSync("unexpected-source-read", file);
  }}
  return original.call(this, file, ...args);
}};
module.exports = require({compiler});
"#,
            source = js_string(&source),
            compiler = js_string(&compiler)
        ),
    );
    fixture.write(
        "node_modules/declared/package.json",
        r#"{"exports":{".":{"types":"./index.d.ts"}}}"#,
    );
    fixture.write(
        "node_modules/declared/index.d.ts",
        format!(
            "export type {{ Hidden }} from {:?};",
            source
                .with_extension("")
                .to_string_lossy()
                .replace('\\', "/")
        ),
    );
    fixture.write(
        "src/client.ts",
        "import type { Hidden } from 'declared'; export type Client = Hidden;",
    );
    rejected_unchanged(
        fixture.path(),
        bridge_command(&fixture, &["plan"]),
        "before reading it",
    );
    assert!(!fixture.path().join("unexpected-source-read").exists());
}
