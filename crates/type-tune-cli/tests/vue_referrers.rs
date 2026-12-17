use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "type-tune-vue-referrers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        let fixture = Self(root);
        fixture.write(
            "tsconfig.json",
            r#"{"compilerOptions":{"strict":true,"noEmit":true},"include":["src"]}"#,
        );
        fixture.write("src/model.ts", "export interface User { id: string }\n");
        fixture.write(
            "src/one.ts",
            "import type { User } from './model';\nexport type One = User;\n",
        );
        fixture.write(
            "src/two.ts",
            "import type { User } from './model';\nexport type Two = User;\n",
        );
        fixture.write(
            "src/Card.vue",
            "<template><p v-pre>User</p></template>\n<script setup lang=\"ts\">\nimport type { User } from \"./model\";\ndefineProps<{ user: User }>();\n</script>\n",
        );
        fixture.establish_vue_evidence();
        fixture
    }

    fn typescript_only() -> Self {
        let root = std::env::temp_dir().join(format!(
            "type-tune-ts-referrers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        let fixture = Self(root);
        fixture.write(
            "tsconfig.json",
            r#"{"compilerOptions":{"strict":true,"noEmit":true},"include":["src"]}"#,
        );
        fixture.write("src/model.ts", "export interface User { id: string }\n");
        fixture.write(
            "src/one.ts",
            "import type { User } from './model';\nexport type One = User;\n",
        );
        fixture.write(
            "src/two.ts",
            "import type { User } from './model';\nexport type Two = User;\n",
        );
        fixture
    }

    fn write(&self, path: &str, content: &str) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    fn establish_vue_evidence(&self) {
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
        assert!(
            resolve.status.success(),
            "pinned Vue compiler required: {}",
            output_text(&resolve)
        );
        let artifact = String::from_utf8(resolve.stdout).unwrap().trim().to_owned();
        let established = self.run(&[
            "establish-vue-compiler-evidence",
            "--project",
            ".",
            "--compiler",
            &artifact,
        ]);
        assert!(
            established.status.success(),
            "{}",
            output_text(&established)
        );
        let evidence: serde_json::Value = serde_json::from_slice(&established.stdout).unwrap();
        assert_eq!(evidence["status"], "verified");
        assert_eq!(evidence["effectiveProjectSemantics"], "unverified");
    }

    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        for path in ["src/model.ts", "src/one.ts", "src/two.ts", "src/Card.vue"] {
            let file = self.0.join(path);
            if file.exists() {
                files.push((file.clone(), fs::read(&file).unwrap()));
            }
        }
        files
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with_path(args, None)
    }

    fn run_with_path(&self, args: &[&str], path: Option<&str>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_type-tune"));
        command.current_dir(&self.0).args(args);
        if let Some(path) = path {
            command.env("PATH", path);
        }
        command.output().unwrap()
    }
}

fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn write_compiler_stub(root: &std::path::Path, name: &str, body: &str) {
    let directory = root.join("node_modules/.bin");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join(name);
    let body = body.replacen(
        "#!/bin/sh\n",
        "#!/bin/sh\nif [ \"$1\" = --showConfig ]; then echo '{\"compilerOptions\":{}}'; exit 0; fi\n",
        1,
    );
    fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).unwrap();
    }
}

fn select_user(fixture: &Fixture, destination: &str) {
    let markdown = fs::read_to_string(fixture.0.join("plan.md")).unwrap();
    let plan_json: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.0.join("plan.json")).unwrap()).unwrap();
    let user = plan_json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["candidate"]["symbolName"] == "User")
        .unwrap();
    let id = user["candidate"]["id"].as_str().unwrap();
    let current = user["candidate"]["destinationPath"].as_str().unwrap();
    let mut reviewed = markdown.replace(
        &format!("- [ignore] {id} `User`"),
        &format!("- [apply] {id} `User`"),
    );
    reviewed = reviewed.replace(
        &format!("  - to: `{current}`"),
        &format!("  - to: `{destination}`"),
    );
    fixture.write("plan.md", &reviewed);
}

fn assert_no_transaction_artifacts(root: &std::path::Path) {
    let leftovers = walkdir_names(root)
        .into_iter()
        .filter(|path| path.contains(".type-tune-"))
        .collect::<Vec<_>>();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

fn walkdir_names(root: &std::path::Path) -> Vec<String> {
    let mut names = Vec::new();
    fn walk(root: &std::path::Path, dir: &std::path::Path, names: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            names.push(relative);
            if entry.file_type().unwrap().is_dir() {
                walk(root, &path, names);
            }
        }
    }
    walk(root, root, &mut names);
    names
}

#[test]
fn scan_reports_vue_referrers_but_evidence_blocks_apply() {
    let fixture = Fixture::new();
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
    let user = json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["symbolName"] == "User")
        .expect("user candidate");
    assert_eq!(user["referrerCount"], 3);
    assert_eq!(user["readonlyReferrers"][0]["path"], "src/Card.vue");
    assert_eq!(user["readonlyReferrers"][0]["reason"], "vueSfc");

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
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    select_user(&fixture, "src/domain/user.ts");
    write_compiler_stub(&fixture.0, "tsc", "#!/bin/sh\nexit 0\n");
    write_compiler_stub(&fixture.0, "vue-tsc", "#!/bin/sh\nexit 0\n");
    let before = fixture.snapshot();
    for args in [
        vec![
            "apply",
            "--plan",
            "plan.json",
            "--markdown",
            "plan.md",
            "--dry-run",
        ],
        vec!["apply", "--plan", "plan.json", "--markdown", "plan.md"],
    ] {
        let failed = fixture.run(&args);
        assert!(!failed.status.success(), "{}", output_text(&failed));
        let text = output_text(&failed);
        assert!(
            text.contains("Effective Vue compiler semantics") || text.contains("unresolved"),
            "{text}"
        );
        assert!(text.contains("before any files were changed"), "{text}");
        assert_eq!(fixture.snapshot(), before);
        assert!(!fixture.0.join("src/domain").exists());
        assert_no_transaction_artifacts(&fixture.0);
    }
}

#[test]
fn unresolved_vue_file_blocks_an_otherwise_safe_move_without_writing() {
    let fixture = Fixture::new();
    fixture.write(
        "src/Card.vue",
        "<script setup lang=\"ts\">\nconst label = \"unused\";\n</script>\n",
    );
    fixture.write(
        "src/Plain.vue",
        "<template><p>label</p></template>\n<script>\nimport { value } from './model';\nexport default { name: value }\n</script>\n",
    );
    fixture.establish_vue_evidence();
    let before = fixture.snapshot();
    let plain_before = fs::read(fixture.0.join("src/Plain.vue")).unwrap();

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
    let limitations = scan_json["analysisLimitations"].as_array().unwrap();
    assert!(
        limitations
            .iter()
            .any(|entry| entry["path"] == "src/Plain.vue"
                && entry["reason"] == "unresolvedVueSfc"
                && entry["message"]
                    .as_str()
                    .unwrap()
                    .contains("dependencies cannot be established safely")),
        "{scan_json}"
    );
    assert!(
        limitations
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
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    select_user(&fixture, "src/domain/user.ts");

    for args in [
        vec![
            "apply",
            "--plan",
            "plan.json",
            "--markdown",
            "plan.md",
            "--dry-run",
        ],
        vec!["apply", "--plan", "plan.json", "--markdown", "plan.md"],
    ] {
        let apply = fixture.run(&args);
        assert!(!apply.status.success(), "{}", output_text(&apply));
        let text = output_text(&apply);
        assert!(text.contains("before any files were changed"), "{text}");
        assert!(
            text.contains("src/Plain.vue") || text.contains("Effective Vue compiler semantics"),
            "{text}"
        );
        assert_eq!(fixture.snapshot(), before);
        assert_eq!(
            fs::read(fixture.0.join("src/Plain.vue")).unwrap(),
            plain_before
        );
        assert!(!fixture.0.join("src/domain").exists());
    }
}

#[test]
fn typescript_only_moves_do_not_need_vue_evidence_or_vue_tsc() {
    let fixture = Fixture::typescript_only();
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
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    select_user(&fixture, "src/domain/user.ts");
    write_compiler_stub(&fixture.0, "tsc", "#!/bin/sh\nexit 0\n");
    assert!(!fixture.0.join("node_modules/.bin/vue-tsc").exists());
    let dry_run = fixture.run_with_path(
        &[
            "apply",
            "--plan",
            "plan.json",
            "--markdown",
            "plan.md",
            "--dry-run",
        ],
        Some(""),
    );
    assert!(dry_run.status.success(), "{}", output_text(&dry_run));
    assert!(!fixture.0.join("src/domain").exists());
    let applied = fixture.run_with_path(
        &["apply", "--plan", "plan.json", "--markdown", "plan.md"],
        Some(""),
    );
    assert!(applied.status.success(), "{}", output_text(&applied));
    assert!(fixture.0.join("src/domain/user.ts").is_file());
}

#[test]
fn vue_project_rejects_apply_before_vue_tsc_when_effective_semantics_are_unverified() {
    let fixture = Fixture::new();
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
    ]);
    assert!(plan.status.success(), "{}", output_text(&plan));
    select_user(&fixture, "src/domain/user.ts");
    write_compiler_stub(&fixture.0, "tsc", "#!/bin/sh\nexit 0\n");
    write_compiler_stub(
        &fixture.0,
        "vue-tsc",
        "#!/bin/sh\necho 'should-not-run' >&2\nexit 1\n",
    );
    let before = fixture.snapshot();
    for dry_run in [true, false] {
        let mut args = vec!["apply", "--plan", "plan.json", "--markdown", "plan.md"];
        if dry_run {
            args.push("--dry-run");
        }
        let failed = fixture.run(&args);
        assert!(!failed.status.success(), "{}", output_text(&failed));
        let text = output_text(&failed);
        assert!(
            text.contains("Effective Vue compiler semantics") || text.contains("unresolved"),
            "{text}"
        );
        assert!(!text.contains("should-not-run"), "{text}");
        assert!(text.contains("before any files were changed"), "{text}");
        assert_eq!(fixture.snapshot(), before);
        assert!(!fixture.0.join("src/domain").exists());
        assert_no_transaction_artifacts(&fixture.0);
    }
}
