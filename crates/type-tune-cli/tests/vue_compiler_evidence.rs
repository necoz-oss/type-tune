//! Effective Vue compiler evidence for scan, plan, and reviewed apply.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Fixture {
    root: PathBuf,
    compiler: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn verified() -> Self {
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
        let root = std::env::temp_dir().join(format!(
            "type-tune-vue-evidence-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        let fixture = Self { root, compiler };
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

    fn write(&self, path: &str, content: &str) {
        let file = self.root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_type-tune"))
            .current_dir(&self.root)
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
        assert_eq!(evidence["effectiveProjectSemantics"], "verified");
        evidence
    }
}

fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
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

#[test]
fn verified_project_scan_is_deterministic_and_binds_plan_fingerprint() {
    let fixture = Fixture::verified();
    let first_evidence = fixture.establish();
    let second_evidence = fixture.establish();
    assert_eq!(
        first_evidence["evidenceFingerprint"],
        second_evidence["evidenceFingerprint"]
    );

    let args = [
        "scan",
        "--project",
        "tsconfig.json",
        "--format",
        "json",
        "--min-referrers",
        "2",
    ];
    let first = fixture.run(&args);
    let second = fixture.run(&args);
    assert!(first.status.success(), "{}", output_text(&first));
    assert_eq!(first.stdout, second.stdout);
    let scan: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    assert!(scan.get("analysisLimitations").is_none());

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
        serde_json::from_slice(&fs::read(fixture.root.join("plan.json")).unwrap()).unwrap();
    assert_eq!(plan_json["resolution"]["mode"], "native");
    assert_eq!(
        plan_json["resolution"]["vueEvidenceFingerprint"],
        first_evidence["evidenceFingerprint"]
    );
}

#[test]
fn missing_evidence_and_custom_delimiter_cases_stay_unresolved() {
    let fixture = Fixture::verified();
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

    let with_vite = Fixture::verified();
    with_vite.write(
        "src/Card.vue",
        "<script setup lang=\"ts\">\nimport type { Person } from './model';\ndefineProps<{ person: Person }>();\n</script>\n<template><p v-pre>Person</p></template>\n",
    );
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
    let fixture = Fixture::verified();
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
    fixture.write(
        "src/Card.vue",
        "<script setup lang=\"ts\">\nimport type { Person } from './model';\ndefineProps<{ person: Person }>();\n</script>\n<template><p v-pre>Changed</p></template>\n",
    );
    let before = snapshot(&fixture.root);
    for dry_run in [false, true] {
        let mut args = vec!["apply", "--plan", "plan.json", "--accept-unreviewed"];
        if dry_run {
            args.push("--dry-run");
        }
        let apply = fixture.run(&args);
        assert!(!apply.status.success(), "{}", output_text(&apply));
        assert!(
            output_text(&apply).contains("Stale Vue compiler evidence"),
            "{}",
            output_text(&apply)
        );
        assert_eq!(snapshot(&fixture.root), before);
    }
}

#[test]
fn typescript_only_projects_do_not_require_vue_evidence() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"noEmit":true},"include":["src"]}"#,
    )
    .unwrap();
    fs::create_dir_all(root.path().join("src")).unwrap();
    fs::write(
        root.path().join("src/model.ts"),
        "export type Person = { name: string }\n",
    )
    .unwrap();
    fs::write(
        root.path().join("src/one.ts"),
        "import type { Person } from './model';\nexport type One = Person;\n",
    )
    .unwrap();
    fs::write(
        root.path().join("src/two.ts"),
        "import type { Person } from './model';\nexport type Two = Person;\n",
    )
    .unwrap();
    let scan = Command::new(env!("CARGO_BIN_EXE_type-tune"))
        .current_dir(root.path())
        .args([
            "scan",
            "--project",
            "tsconfig.json",
            "--format",
            "json",
            "--min-referrers",
            "2",
        ])
        .output()
        .unwrap();
    assert!(scan.status.success(), "{}", output_text(&scan));
    let json: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    assert!(json.get("analysisLimitations").is_none());
    assert_eq!(json["candidates"].as_array().unwrap().len(), 1);
}
