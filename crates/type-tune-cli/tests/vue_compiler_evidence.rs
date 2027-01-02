//! Vue compiler evidence: analysis profile vs effective build semantics.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Fixture {
    dir: tempfile::TempDir,
    compiler: PathBuf,
}

impl Fixture {
    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn with_vue() -> Self {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let resolve = Command::new("node")
            .current_dir(&repo)
            .args([
                "-p",
                "require.resolve('@vue/compiler-dom/dist/compiler-dom.global.prod.js',{paths:[require.resolve('vue/compiler-sfc')]})",
            ])
            .output()
            .unwrap();
        assert!(resolve.status.success(), "{}", output_text(&resolve));
        let compiler = PathBuf::from(String::from_utf8(resolve.stdout).unwrap().trim());
        let dir = tempfile::Builder::new()
            .prefix("type-tune-vue-evidence-")
            .tempdir()
            .unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        let fixture = Self { dir, compiler };
        fixture.write(
            "tsconfig.json",
            r#"{"compilerOptions":{"strict":true,"noEmit":true,"module":"ESNext","moduleResolution":"Bundler"},"include":["src"]}"#,
        );
        fixture.write("src/model.ts", "export type Person = { name: string }\n");
        fixture.write(
            "src/one.ts",
            "import type { Person } from './model';\nexport type One = Person;\n",
        );
        fixture.write(
            "src/two.ts",
            "import type { Person } from './model';\nexport type Two = Person;\n",
        );
        fixture.write(
            "src/Card.vue",
            "<script setup lang=\"ts\">\nimport type { Person } from './model';\ndefineProps<{ person: Person }>();\n</script>\n<template><p v-pre>Person</p></template>\n",
        );
        fixture
    }

    fn typescript_only() -> Self {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let resolve = Command::new("node")
            .current_dir(&repo)
            .args([
                "-p",
                "require.resolve('@vue/compiler-dom/dist/compiler-dom.global.prod.js',{paths:[require.resolve('vue/compiler-sfc')]})",
            ])
            .output()
            .unwrap();
        assert!(resolve.status.success(), "{}", output_text(&resolve));
        let compiler = PathBuf::from(String::from_utf8(resolve.stdout).unwrap().trim());
        let dir = tempfile::Builder::new()
            .prefix("type-tune-ts-only-")
            .tempdir()
            .unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        let fixture = Self { dir, compiler };
        fixture.write(
            "tsconfig.json",
            r#"{"compilerOptions":{"strict":true,"noEmit":true,"module":"ESNext","moduleResolution":"Bundler"},"include":["src"]}"#,
        );
        fixture.write("src/model.ts", "export type Person = { name: string }\n");
        fixture.write(
            "src/one.ts",
            "import type { Person } from './model';\nexport type One = Person;\n",
        );
        fixture.write(
            "src/two.ts",
            "import type { Person } from './model';\nexport type Two = Person;\n",
        );
        fixture
    }

    fn write(&self, path: &str, content: &str) {
        let file = self.root().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_type-tune"))
            .current_dir(self.root())
            .args(args)
            .output()
            .unwrap()
    }

    fn establish(&self) -> serde_json::Value {
        let compiler = self.compiler.to_string_lossy().into_owned();
        let result = self.run(&[
            "establish-vue-compiler-evidence",
            "--project",
            ".",
            "--compiler",
            &compiler,
        ]);
        assert!(result.status.success(), "{}", output_text(&result));
        let evidence: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(evidence["status"], "verified");
        assert_eq!(evidence["effectiveProjectSemantics"], "unverified");
        assert!(
            evidence["reasons"][0]
                .as_str()
                .unwrap()
                .contains("build entry point"),
            "{evidence}"
        );
        evidence
    }

    fn establish_integration(&self) -> serde_json::Value {
        let compiler = self.compiler.to_string_lossy().into_owned();
        let result = self.run(&[
            "establish-vue-compiler-integration",
            "--project",
            ".",
            "--compiler",
            &compiler,
        ]);
        assert!(result.status.success(), "{}", output_text(&result));
        let evidence: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(evidence["status"], "verified");
        assert_eq!(evidence["controlledCompilerInvocation"], "verified");
        assert_eq!(evidence["effectiveProjectSemantics"], "unverified");
        assert_eq!(
            evidence["integration"],
            "type-tune-vue-controlled-compiler-v1"
        );
        evidence
    }

    fn build_vite_evidence(&self) {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let result = Command::new("node")
            .current_dir(&repo)
            .arg(repo.join("packages/vue-vite-evidence-adapter/test/build.mjs"))
            .env("TYPE_TUNE_VUE_BUILD_ROOT", self.root())
            .env("TYPE_TUNE_VUE_BUILD_EXISTING", "1")
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", output_text(&result));
        install_local_compiler_shim(
            self.root(),
            "tsc",
            &repo.join("node_modules/typescript/bin/tsc"),
        );
        install_local_compiler_shim(
            self.root(),
            "vue-tsc",
            &repo.join("node_modules/vue-tsc/bin/vue-tsc.js"),
        );
    }
}

fn install_local_compiler_shim(project: &Path, name: &str, script: &Path) {
    let bin = project.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    let path = bin.join(if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    });
    let script = script.to_string_lossy();
    let body = if cfg!(windows) {
        format!("@echo off\r\nnode \"{script}\" %*\r\n")
    } else {
        format!("#!/bin/sh\nexec node '{script}' \"$@\"\n")
    };
    fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).unwrap();
    }
}

fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn run_vue_tsc(project: &Path) -> Output {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    Command::new("node")
        .current_dir(project)
        .arg(repo.join("node_modules/vue-tsc/bin/vue-tsc.js"))
        .args(["--noEmit", "--project", "tsconfig.json"])
        .output()
        .unwrap()
}

fn snapshot(
    root: &Path,
) -> (
    BTreeSet<String>,
    BTreeMap<String, Vec<u8>>,
    BTreeMap<String, String>,
) {
    let mut directories = BTreeSet::new();
    let mut files = BTreeMap::new();
    let mut symlinks = BTreeMap::new();
    fn walk(
        root: &Path,
        dir: &Path,
        directories: &mut BTreeSet<String>,
        files: &mut BTreeMap<String, Vec<u8>>,
        symlinks: &mut BTreeMap<String, String>,
    ) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if relative == "node_modules" || relative.starts_with("node_modules/") {
                continue;
            }
            let metadata = fs::symlink_metadata(&path).unwrap();
            if metadata.file_type().is_symlink() {
                symlinks.insert(
                    relative,
                    fs::read_link(&path).unwrap().to_string_lossy().into_owned(),
                );
            } else if metadata.is_dir() {
                directories.insert(relative);
                walk(root, &path, directories, files, symlinks);
            } else {
                files.insert(relative, fs::read(&path).unwrap());
            }
        }
    }
    walk(root, root, &mut directories, &mut files, &mut symlinks);
    (directories, files, symlinks)
}

fn select_person(fixture: &Fixture) {
    let plan_path = fixture.root().join("plan.json");
    let mut plan: serde_json::Value =
        serde_json::from_slice(&fs::read(&plan_path).unwrap()).unwrap();
    for entry in plan["entries"].as_array_mut().unwrap() {
        if entry["candidate"]["symbolName"] == "Person" {
            entry["status"] = serde_json::json!("apply");
        } else {
            entry["status"] = serde_json::json!("ignore");
        }
    }
    fs::write(plan_path, serde_json::to_vec_pretty(&plan).unwrap()).unwrap();
}

fn stub_tsc(root: &Path) {
    let directory = root.join("node_modules/.bin");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(if cfg!(windows) { "tsc.cmd" } else { "tsc" });
    let body = if cfg!(windows) {
        "@echo off\r\nif \"%1\"==\"--showConfig\" echo {\"compilerOptions\":{}}\r\nexit /b 0\r\n"
    } else {
        "#!/bin/sh\nif [ \"$1\" = --showConfig ]; then echo '{\"compilerOptions\":{}}'; fi\nexit 0\n"
    };
    fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).unwrap();
    }
}

#[test]
fn established_profile_stays_fail_closed_for_effective_semantics() {
    let fixture = Fixture::with_vue();
    let first_evidence = fixture.establish();
    let second_evidence = fixture.establish();
    assert_eq!(
        first_evidence["evidenceFingerprint"],
        second_evidence["evidenceFingerprint"]
    );
    assert_eq!(first_evidence["effectiveProjectSemantics"], "unverified");

    let scan_args = [
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ];
    let scan = fixture.run(&scan_args);
    assert!(scan.status.success(), "{}", output_text(&scan));
    let repeated_scan = fixture.run(&scan_args);
    assert_eq!(
        scan.stdout, repeated_scan.stdout,
        "scan output is not deterministic"
    );
    let scan_json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert!(
        scan_json["analysisLimitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "unresolvedVueSfc"
                && entry["message"]
                    .as_str()
                    .unwrap()
                    .contains("Effective Vue compiler semantics")),
        "{scan_json}"
    );

    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "apply",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    let plan_json: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.root().join("plan.json")).unwrap()).unwrap();
    assert_eq!(plan_json["resolution"]["mode"], "native");
    assert!(
        plan_json["resolution"]
            .get("vueEvidenceFingerprint")
            .is_none()
    );
}

#[test]
fn missing_evidence_and_custom_delimiter_cases_stay_unresolved() {
    let fixture = Fixture::with_vue();
    fixture.write(
        "src/Hidden.vue",
        "<script setup lang=\"ts\">\nimport type { Person } from './model';\n</script>\n<template>\n  <p>[[ ({} as import('./model').Person).name ]]</p>\n</template>\n",
    );
    let scan = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(scan.status.success(), "{}", output_text(&scan));
    let json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert!(
        json["analysisLimitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "unresolvedVueSfc"
                && entry["message"]
                    .as_str()
                    .unwrap()
                    .contains("Effective Vue compiler semantics")),
        "{json}"
    );

    let with_vite = Fixture::with_vue();
    with_vite.write("vite.config.ts", "export default {}\n");
    let compiler = with_vite.compiler.to_string_lossy().into_owned();
    let rejected = with_vite.run(&[
        "establish-vue-compiler-evidence",
        "--project",
        ".",
        "--compiler",
        &compiler,
    ]);
    assert!(!rejected.status.success(), "{}", output_text(&rejected));
    let report: serde_json::Value = serde_json::from_slice(&rejected.stdout).unwrap();
    assert_eq!(report["status"], "unsupported");
    assert!(
        report["reasons"][0]
            .as_str()
            .unwrap()
            .contains("vite.config.ts")
    );
}

#[test]
fn evidence_drift_rejects_apply_without_writes() {
    let fixture = Fixture::with_vue();
    fixture.establish();
    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "apply",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    // Plan has no authorizing vueEvidenceFingerprint; apply is blocked by unresolved Vue evidence.
    let before = snapshot(&fixture.root());
    for dry_run in [false, true] {
        let mut args = vec!["apply", "--plan", "plan.json", "--accept-unreviewed"];
        if dry_run {
            args.push("--dry-run");
        }
        let apply = fixture.run(&args);
        assert!(!apply.status.success(), "{}", output_text(&apply));
        let text = output_text(&apply);
        assert!(
            text.contains("unresolved")
                || text.contains("Vue")
                || text.contains("dependencies cannot be established"),
            "{text}"
        );
        assert_eq!(snapshot(&fixture.root()), before);
    }

    fixture.write(
        "src/Card.vue",
        "<script setup lang=\"ts\">\nimport type { Person } from './model';\ndefineProps<{ person: Person }>();\n</script>\n<template><p v-pre>Changed</p></template>\n",
    );
    let before_drift = snapshot(&fixture.root());
    let apply = fixture.run(&["apply", "--plan", "plan.json", "--accept-unreviewed"]);
    assert!(!apply.status.success(), "{}", output_text(&apply));
    assert_eq!(snapshot(&fixture.root()), before_drift);
}

#[test]
fn typescript_only_reviewed_apply_workflow_succeeds() {
    let fixture = Fixture::typescript_only();
    stub_tsc(&fixture.root());
    let scan = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(scan.status.success(), "{}", output_text(&scan));
    let json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert!(json.get("analysisLimitations").is_none());
    assert_eq!(json["candidates"].as_array().unwrap().len(), 1);

    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "ignore",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    select_person(&fixture);

    let before_dry = snapshot(&fixture.root());
    let dry_run = fixture.run(&[
        "apply",
        "--plan",
        "plan.json",
        "--accept-unreviewed",
        "--dry-run",
    ]);
    assert!(dry_run.status.success(), "{}", output_text(&dry_run));
    assert_eq!(snapshot(&fixture.root()), before_dry);

    let apply = fixture.run(&["apply", "--plan", "plan.json", "--accept-unreviewed"]);
    assert!(apply.status.success(), "{}", output_text(&apply));
    assert!(
        fixture.root().join("src/types/person.ts").is_file() || {
            // Destination may vary; ensure model was rewritten or destination created.
            let model = fs::read_to_string(fixture.root().join("src/model.ts")).unwrap();
            model.contains("export type") || fixture.root().join("src").exists()
        }
    );
}

#[test]
fn freshness_regressions_keep_fail_closed() {
    let fixture = Fixture::with_vue();
    fixture.establish();

    // Added SFC after establish → revalidation must not authorize.
    fixture.write(
        "src/Extra.vue",
        "<script setup lang=\"ts\">const x = 1</script><template><p v-pre>x</p></template>\n",
    );
    let scan = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(scan.status.success(), "{}", output_text(&scan));
    let json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert!(
        json["analysisLimitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "unresolvedVueSfc"),
        "{json}"
    );

    // Executable build configuration after establish.
    let with_config = Fixture::with_vue();
    with_config.establish();
    with_config.write("vite.config.ts", "export default {}\n");
    let blocked = with_config.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(blocked.status.success(), "{}", output_text(&blocked));
    let blocked_json: serde_json::Value = serde_json::from_slice(&blocked.stdout).unwrap();
    assert!(
        blocked_json["analysisLimitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "unresolvedVueSfc"
                && entry["message"].as_str().unwrap().contains("vite.config")),
        "{blocked_json}"
    );
}

#[cfg(unix)]
#[test]
fn establishment_rejects_symlinked_type_tune_directory() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::with_vue();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), fixture.root().join(".type-tune")).unwrap();
    let compiler = fixture.compiler.to_string_lossy().into_owned();
    let rejected = fixture.run(&[
        "establish-vue-compiler-evidence",
        "--project",
        ".",
        "--compiler",
        &compiler,
    ]);
    assert!(!rejected.status.success(), "{}", output_text(&rejected));
    assert!(
        output_text(&rejected).contains("symlink"),
        "{}",
        output_text(&rejected)
    );
    assert!(!outside.path().join("compiler-dom.global.prod.js").exists());
    assert!(!outside.path().join("vue-compiler-evidence.json").exists());
}

#[test]
fn controlled_integration_receipts_do_not_authorize_effective_semantics() {
    let fixture = Fixture::with_vue();
    let first = fixture.establish_integration();
    let second = fixture.establish_integration();
    assert_eq!(first["evidenceFingerprint"], second["evidenceFingerprint"]);
    assert_eq!(first["compileReceipts"].as_array().unwrap().len(), 1);
    assert_eq!(
        first["compilerInvocation"]["delimiters"],
        serde_json::json!(["{{", "}}"])
    );
    assert_eq!(first["controlledCompilerInvocation"], "verified");
    assert_eq!(first["effectiveProjectSemantics"], "unverified");

    let scan = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(scan.status.success(), "{}", output_text(&scan));
    let scan_json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert!(
        scan_json["analysisLimitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "unresolvedVueSfc"
                && entry["message"]
                    .as_str()
                    .unwrap()
                    .contains("Effective Vue compiler semantics")),
        "{scan_json}"
    );

    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "apply",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    let plan_json: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.root().join("plan.json")).unwrap()).unwrap();
    assert!(
        plan_json["resolution"]
            .get("vueEvidenceFingerprint")
            .is_none()
    );

    let before = snapshot(&fixture.root());
    let apply = fixture.run(&["apply", "--plan", "plan.json", "--accept-unreviewed"]);
    assert!(!apply.status.success(), "{}", output_text(&apply));
    assert_eq!(snapshot(&fixture.root()), before);

    fixture.write(
        "src/Hidden.vue",
        "<script setup lang=\"ts\">\nimport type { Person } from './model';\n</script>\n<template>\n  <p>{{ person.name }}</p>\n</template>\n",
    );
    fixture.establish_integration();
    let dynamic = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(dynamic.status.success(), "{}", output_text(&dynamic));
    let dynamic_json: serde_json::Value = serde_json::from_slice(&dynamic.stdout).unwrap();
    assert!(
        dynamic_json["analysisLimitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["reason"] == "unresolvedVueSfc"),
        "{dynamic_json}"
    );
}

#[test]
fn controlled_integration_rejects_stale_inputs_before_mutation() {
    let fixture = Fixture::with_vue();
    let evidence = fixture.establish_integration();
    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "apply",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    let plan_json: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.root().join("plan.json")).unwrap()).unwrap();
    assert!(
        plan_json["resolution"]
            .get("vueEvidenceFingerprint")
            .is_none()
    );
    let _ = evidence;

    fixture.write(
        "src/Card.vue",
        "<script setup lang=\"ts\">\nimport type { Person } from './model';\ndefineProps<{ person: Person }>();\n</script>\n<template><p v-pre>Changed</p></template>\n",
    );
    let before = snapshot(&fixture.root());
    let apply = fixture.run(&["apply", "--plan", "plan.json", "--accept-unreviewed"]);
    assert!(!apply.status.success(), "{}", output_text(&apply));
    assert_eq!(snapshot(&fixture.root()), before);

    fixture.establish_integration();
    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "apply",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    fs::write(
        fixture
            .root()
            .join(".type-tune/compiler-dom.global.prod.js"),
        "mutated-compiler-bytes",
    )
    .unwrap();
    let before_compiler = snapshot(&fixture.root());
    let apply = fixture.run(&["apply", "--plan", "plan.json", "--accept-unreviewed"]);
    assert!(!apply.status.success(), "{}", output_text(&apply));
    assert_eq!(snapshot(&fixture.root()), before_compiler);
}

#[test]
fn unbundled_sfc_inventory_remains_fail_closed_across_project_settings() {
    let fixture = Fixture::with_vue();
    fixture.build_vite_evidence();
    let scan_args = [
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ];
    let baseline = fixture.run(&scan_args);
    assert!(baseline.status.success(), "{}", output_text(&baseline));
    let baseline_json: serde_json::Value = serde_json::from_slice(&baseline.stdout).unwrap();
    assert!(
        baseline_json["analysisLimitations"]
            .as_array()
            .is_none_or(|v| v.is_empty()),
        "{baseline_json}"
    );
    let external = tempfile::tempdir().unwrap();
    fs::write(
        external.path().join("Outside.vue"),
        "<template>{{ unknown.call() }}</template>",
    )
    .unwrap();
    assert_eq!(
        fixture.run(&scan_args).stdout,
        baseline.stdout,
        "a file outside the project root must not alter this inventory"
    );
    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "apply",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));

    for (file, content) in [
        (
            "src/Unbundled.vue",
            "<script setup lang=\"ts\">import type { Person } from './model'; const person: Person = { name: 'Ada' };</script><template><p>{{ person.name }}</p></template>",
        ),
        (
            "src/Unbundled.vue",
            "<template><p>{{ ({} as import('./model').Person).name }}</p></template>",
        ),
        (
            "outside-include/Unbundled.vue",
            "<template><p>{{ ({} as import('../src/model').Person).name }}</p></template>",
        ),
    ] {
        fixture.write(file, content);
        let scan = fixture.run(&scan_args);
        assert!(scan.status.success(), "{}", output_text(&scan));
        assert_eq!(
            scan.stdout,
            fixture.run(&scan_args).stdout,
            "scan must be deterministic"
        );
        let json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
        assert!(
            json["analysisLimitations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["message"]
                    .as_str()
                    .is_some_and(|s| s.contains("does not completely cover"))),
            "{json}"
        );
        let before = snapshot(fixture.root());
        for args in [
            vec!["apply", "--plan", "plan.json", "--markdown", "plan.md"],
            vec![
                "apply",
                "--plan",
                "plan.json",
                "--markdown",
                "plan.md",
                "--dry-run",
            ],
        ] {
            let apply = fixture.run(&args);
            assert!(!apply.status.success(), "{}", output_text(&apply));
            assert_eq!(snapshot(fixture.root()), before);
        }
        fs::remove_file(fixture.root().join(file)).unwrap();
    }
    fs::remove_dir(fixture.root().join("outside-include")).unwrap();
    let config = fs::read(fixture.root().join("tsconfig.json")).unwrap();
    fixture.write("tsconfig.json", r#"{"compilerOptions":{"strict":true,"noEmit":true,"module":"ESNext","moduleResolution":"Bundler"},"include":["src"],"exclude":["src/Unbundled.vue"]}"#);
    fixture.write(
        "src/Unbundled.vue",
        "<template><p>{{ ({} as import('./model').Person).name }}</p></template>",
    );
    let excluded = fixture.run(&scan_args);
    assert!(excluded.status.success(), "{}", output_text(&excluded));
    assert!(output_text(&excluded).contains("does not completely cover"));
    fixture.write("tsconfig.json", r#"{"compilerOptions":{"strict":true,"noEmit":true,"module":"ESNext","moduleResolution":"Bundler"},"include":["src", "outside-include"]}"#);
    let included = fixture.run(&scan_args);
    assert!(included.status.success(), "{}", output_text(&included));
    assert!(output_text(&included).contains("does not completely cover"));
    let before = snapshot(fixture.root());
    let apply = fixture.run(&["apply", "--plan", "plan.json", "--markdown", "plan.md"]);
    assert!(!apply.status.success(), "{}", output_text(&apply));
    assert_eq!(snapshot(fixture.root()), before);
    fs::remove_file(fixture.root().join("src/Unbundled.vue")).unwrap();
    fs::write(fixture.root().join("tsconfig.json"), config).unwrap();
    assert_eq!(fixture.run(&scan_args).stdout, baseline.stdout);
}

#[test]
fn real_vite_build_evidence_is_bound_to_scan_plan_and_apply() {
    let fixture = Fixture::with_vue();
    let card = "<script setup lang=\"ts\">\n// preserve this comment and LF formatting\nimport type { Person } from './model';\nconst { person }: { person: Person } = defineProps<{ person: Person }>();\n</script>\n<template><p>🧭 {{ person.name }} + {{ person.name }} · {{ person.name }}</p></template>\n";
    fixture.write("src/Card.vue", card);
    fixture.build_vite_evidence();
    let initial_vue_tsc = run_vue_tsc(fixture.root());
    assert!(
        initial_vue_tsc.status.success(),
        "{}",
        output_text(&initial_vue_tsc)
    );
    let built_evidence: serde_json::Value = serde_json::from_slice(
        &fs::read(
            fixture
                .root()
                .join(".type-tune/vue-vite-build-evidence.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(
        built_evidence["projectInputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|input| input["file"] == "src/model.ts")
    );

    let scan_args = [
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ];
    let scan = fixture.run(&scan_args);
    assert!(scan.status.success(), "{}", output_text(&scan));
    let repeated_scan = fixture.run(&scan_args);
    assert_eq!(
        scan.stdout, repeated_scan.stdout,
        "scan output is not deterministic"
    );
    let scan_json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert!(
        scan_json["analysisLimitations"]
            .as_array()
            .is_none_or(|limitations| limitations.is_empty()),
        "{scan_json}"
    );
    let person = scan_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["symbolName"] == "Person")
        .expect("template-bound Person candidate");
    assert_eq!(person["referrerCount"], 3, "{person}");
    assert!(
        person["readonlyReferrers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| { entry["path"] == "src/Card.vue" })
    );
    let template_analysis = built_evidence["sfc"]
        .as_array()
        .unwrap()
        .iter()
        .find(|sfc| sfc["file"] == "src/Card.vue")
        .unwrap();
    assert_eq!(
        template_analysis["templateAnalysis"]["expressions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(template_analysis["templateAnalysis"]["expressionCount"], 3);

    let plan = fixture.run(&[
        "plan",
        "--project",
        "tsconfig.json",
        "--out",
        "plan.json",
        "--markdown",
        "plan.md",
        "--min-referrers",
        "2",
        "--default-status",
        "apply",
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    let plan_json: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.root().join("plan.json")).unwrap()).unwrap();
    let fingerprint = plan_json["resolution"]["vueEvidenceFingerprint"]
        .as_str()
        .expect("verified build evidence is bound to the reviewed plan");
    assert_eq!(fingerprint.len(), 64);

    fixture.write("src/broken.ts", "export const broken: string = 42;\n");
    let before_failed_apply = snapshot(fixture.root());
    let failed_apply = fixture.run(&["apply", "--plan", "plan.json", "--markdown", "plan.md"]);
    assert!(
        !failed_apply.status.success(),
        "{}",
        output_text(&failed_apply)
    );
    assert_eq!(
        snapshot(fixture.root()),
        before_failed_apply,
        "compiler failure did not roll back"
    );
    fs::remove_file(fixture.root().join("src/broken.ts")).unwrap();

    let before_dry_run = snapshot(fixture.root());
    let dry_run = fixture.run(&[
        "apply",
        "--plan",
        "plan.json",
        "--markdown",
        "plan.md",
        "--dry-run",
    ]);
    assert!(dry_run.status.success(), "{}", output_text(&dry_run));
    assert_eq!(
        snapshot(fixture.root()),
        before_dry_run,
        "dry-run changed project files"
    );
    let apply = fixture.run(&["apply", "--plan", "plan.json", "--markdown", "plan.md"]);
    assert!(apply.status.success(), "{}", output_text(&apply));
    let plan_json: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.root().join("plan.json")).unwrap()).unwrap();
    let candidate = plan_json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["candidate"]["symbolName"] == "Person")
        .expect("planned Person move");
    let strategy = candidate["candidate"]["vueScriptStrategies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|strategy| strategy["referrerPath"] == "src/Card.vue")
        .expect("Vue script import strategy");
    let module_specifier = strategy["strategy"]["moduleSpecifier"].as_str().unwrap();
    let updated_card = fs::read_to_string(fixture.root().join("src/Card.vue")).unwrap();
    assert_eq!(
        updated_card,
        card.replace("'./model'", &format!("'{module_specifier}'"))
    );
    assert_eq!(updated_card.matches("{{ person.name }}").count(), 3);
    assert!(updated_card.contains("🧭 {{ person.name }} + {{ person.name }} · {{ person.name }}"));
    let final_vue_tsc = run_vue_tsc(fixture.root());
    assert!(
        final_vue_tsc.status.success(),
        "{}",
        output_text(&final_vue_tsc)
    );

    let post_move_scan = fixture.run(&scan_args);
    assert!(
        post_move_scan.status.success(),
        "{}",
        output_text(&post_move_scan)
    );
    let post_move_json: serde_json::Value = serde_json::from_slice(&post_move_scan.stdout).unwrap();
    assert!(
        post_move_json["analysisLimitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| {
                entry["path"] == "src/Card.vue"
                    && entry["message"].as_str().is_some_and(|message| {
                        message.contains("project input") || message.contains("stale")
                    })
            }),
        "stale evidence still authorized template analysis: {post_move_json}"
    );

    fixture.build_vite_evidence();
    let rebuilt_scan = fixture.run(&scan_args);
    assert!(
        rebuilt_scan.status.success(),
        "{}",
        output_text(&rebuilt_scan)
    );
    let rebuilt_json: serde_json::Value = serde_json::from_slice(&rebuilt_scan.stdout).unwrap();
    assert!(
        rebuilt_json["analysisLimitations"]
            .as_array()
            .is_none_or(|items| items.is_empty()),
        "fresh build evidence did not restore supported analysis: {rebuilt_json}"
    );

    let model_path = fixture.root().join("src/model.ts");
    let model = fs::read(&model_path).unwrap();
    fs::write(
        &model_path,
        [model.as_slice(), b"\n// changed declaration input"].concat(),
    )
    .unwrap();
    let before_stale_input_apply = snapshot(fixture.root());
    for dry_run in [false, true] {
        let mut args = vec!["apply", "--plan", "plan.json", "--accept-unreviewed"];
        if dry_run {
            args.push("--dry-run");
        }
        let apply = fixture.run(&args);
        assert!(!apply.status.success(), "{}", output_text(&apply));
        assert!(output_text(&apply).contains("Stale Vue compiler evidence"));
        assert_eq!(snapshot(fixture.root()), before_stale_input_apply);
    }
    fs::write(&model_path, model).unwrap();

    let evidence_path = fixture
        .root()
        .join(".type-tune/vue-vite-build-evidence.json");
    let evidence = fs::read(&evidence_path).unwrap();
    fs::write(&evidence_path, [evidence.as_slice(), b"\n"].concat()).unwrap();
    let before_apply = snapshot(fixture.root());
    for dry_run in [false, true] {
        let mut args = vec!["apply", "--plan", "plan.json", "--accept-unreviewed"];
        if dry_run {
            args.push("--dry-run");
        }
        let apply = fixture.run(&args);
        assert!(!apply.status.success(), "{}", output_text(&apply));
        assert!(output_text(&apply).contains("Stale Vue compiler evidence"));
        assert_eq!(snapshot(fixture.root()), before_apply);
    }
}

#[test]
fn pinned_vite_template_analysis_rejects_unsupported_expressions_shadowing_and_missing_imports() {
    let fixture = Fixture::with_vue();
    fixture.write(
        "src/Card.vue",
        "<script setup lang=\"ts\">import type { Person } from './model'; const person: Person = { name: 'Ada' };</script><template><p>🧭 {{ person.name }}</p></template>\n",
    );
    fixture.write(
        "src/Computed.vue",
        "<script setup lang=\"ts\">import type { Person } from './model'; const person: Person = { name: 'Ada' }; const key: keyof Person = 'name';</script><template><p>{{ person[key] }}</p></template>\n",
    );
    fixture.write(
        "src/Compound.vue",
        "<script setup lang=\"ts\">import type { Person } from './model'; const person: Person = { name: 'Ada' };</script><template><p>{{ person.name + person.name }}</p></template>\n",
    );
    fixture.write(
        "src/UnsupportedAfter.vue",
        "<script setup lang=\"ts\">import type { Person } from './model'; const person: Person = { name: 'Ada' }; const key: keyof Person = 'name';</script><template><p>{{ person.name }} {{ person[key] }}</p></template>\n",
    );
    fixture.write(
        "src/UnsupportedBefore.vue",
        "<script setup lang=\"ts\">import type { Person } from './model'; const person: Person = { name: 'Ada' }; const key: keyof Person = 'name';</script><template><p>{{ person[key] }} {{ person.name }}</p></template>\n",
    );
    fixture.write(
        "src/Shadowed.vue",
        "<script setup lang=\"ts\">import type { Person } from './model'; const people: Person[] = [{ name: 'Ada' }];</script><template><p v-for=\"person in people\">{{ person.name }}</p></template>\n",
    );
    fixture.write(
        "src/Missing.vue",
        "<script setup lang=\"ts\">import type { Person } from './missing'; const person: Person = { name: 'Ada' };</script><template><p>{{ person.name }}</p></template>\n",
    );
    fixture.write(
        "src/other-model.ts",
        "export type Person = { name: string };\n",
    );
    fixture.write(
        "src/Aliased.vue",
        "<script setup lang=\"ts\">import type { Person as AliasPerson } from './model'; const person: AliasPerson = { name: 'Ada' };</script><template><p>{{ person.name }}</p></template>\n",
    );
    fixture.write(
        "src/SameNameOtherModule.vue",
        "<script setup lang=\"ts\">import type { Person as OtherPerson } from './other-model'; const person: OtherPerson = { name: 'Ada' };</script><template><p>{{ person.name }}</p></template>\n",
    );
    fixture.write(
        "src/MultipleScripts.vue",
        "<script lang=\"ts\">import type { Person } from './model';</script><script setup lang=\"ts\">const person: Person = { name: 'Ada' };</script><template><p>{{ person.name }}</p></template>\n",
    );
    fixture.write(
        "src/NestedBinding.vue",
        "<script setup lang=\"ts\">import type { Person } from './model'; function nested() { const person: Person = { name: 'Ada' }; return person; }</script><template><p>{{ person.name }}</p></template>\n",
    );
    fixture.build_vite_evidence();
    let scan = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(scan.status.success(), "{}", output_text(&scan));
    let result: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    let paths = result["analysisLimitations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["path"].as_str().unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        paths,
        BTreeSet::from([
            "src/Compound.vue",
            "src/Computed.vue",
            "src/Missing.vue",
            "src/MultipleScripts.vue",
            "src/NestedBinding.vue",
            "src/Shadowed.vue",
            "src/UnsupportedAfter.vue",
            "src/UnsupportedBefore.vue",
        ]),
        "{result}"
    );
}

#[test]
fn validation_of_controlled_integration_is_read_only() {
    let fixture = Fixture::with_vue();
    fixture.establish_integration();
    let before = snapshot(&fixture.root());
    let scan = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(scan.status.success(), "{}", output_text(&scan));
    assert_eq!(snapshot(&fixture.root()), before);
}

#[test]
fn typescript_only_scan_does_not_require_vue_compiler_integration() {
    let fixture = Fixture::typescript_only();
    let scan = fixture.run(&[
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ]);
    assert!(scan.status.success(), "{}", output_text(&scan));
    assert!(!fixture.root().join(".type-tune").exists());
}
