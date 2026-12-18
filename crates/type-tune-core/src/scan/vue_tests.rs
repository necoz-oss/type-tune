use std::{fs, path::Path};

use super::{
    filter_min_referrers, scan_project_files, scan_tsconfig, scan_tsconfig_project,
    scan_tsconfig_with_generated, scan_tsconfig_with_generated_and_diagnostics,
};
use crate::{
    model::{Candidate, READONLY_REFERRER_VUE_SFC},
    rewrite::plan_extraction_rewrite,
    source::read_typescript_source_text,
};

fn write_project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("creates project");
    for (path, content) in files {
        let file = root.path().join(path);
        fs::create_dir_all(file.parent().expect("parent")).expect("creates directories");
        fs::write(file, content).expect("writes file");
    }
    if files.iter().any(|(path, _)| path.ends_with(".vue")) {
        establish_verified_vue_evidence(root.path());
    }
    root
}

fn establish_verified_vue_evidence(project_root: &Path) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolves repository root");
    let resolve = std::process::Command::new("node")
        .current_dir(&repo)
        .args([
            "-p",
            "require.resolve('@vue/compiler-dom/dist/compiler-dom.global.prod.js',{paths:[require.resolve('vue/compiler-sfc')]})",
        ])
        .output()
        .expect("resolves pinned Vue compiler");
    assert!(
        resolve.status.success(),
        "pinned Vue compiler is required for Vue scan tests: {}",
        String::from_utf8_lossy(&resolve.stderr)
    );
    let artifact = String::from_utf8(resolve.stdout)
        .expect("compiler path utf8")
        .trim()
        .to_owned();
    let evidence = crate::vue_compiler_evidence::establish_vue_compiler_evidence(
        project_root,
        Path::new(&artifact),
    )
    .expect("establishes vue compiler evidence");
    assert_eq!(
        evidence.status, "verified",
        "vue evidence: {:?}",
        evidence.reasons
    );
    assert_eq!(
        evidence.effective_project_semantics, "unverified",
        "profile verification must not claim effective project build semantics"
    );
    assert!(
        crate::vue_compiler_evidence::verified_evidence_fingerprint(&evidence).is_none(),
        "effective semantics stay unauthorized"
    );
}

/// Clears only the evidence-boundary limitation so mechanical Vue rewrite coverage can run.
///
/// Scan remains fail-closed: real apply paths keep the limitation. These unit tests isolate the
/// specifier rewriter from the missing trusted build integration.
fn allow_mechanical_vue_rewrite(candidate: &mut Candidate) {
    candidate.analysis_limitations.retain(|limitation| {
        !limitation
            .message
            .contains("effective project build semantics remain unverified")
            && !limitation.message.contains("Missing trust anchor")
    });
}

fn assert_evidence_blocks_completeness(scan: &super::ProjectScan) {
    assert!(
        scan.vue_evidence_fingerprint.is_none(),
        "profile verification must not authorize a vue evidence fingerprint"
    );
    assert!(
        scan.analysis_limitations.iter().any(|limitation| {
            limitation.reason == "unresolvedVueSfc"
                && limitation
                    .message
                    .contains("Effective Vue compiler semantics")
        }),
        "expected evidence boundary limitation, got {:?}",
        scan.analysis_limitations
    );
}

fn user_type() -> &'static str {
    "export interface User { id: string }\nexport interface Other { id: string }\n"
}

#[test]
fn typescript_components_with_styles_block_moves_and_keep_script_referrers() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", user_type()),
        (
            "src/one.ts",
            "import type { User } from './types'; export type One = User;",
        ),
        (
            "src/Card.vue",
            "<script setup lang=\"ts\">import type { User } from './types'; defineProps<{user: User}>()</script><template><p v-pre>Card</p></template><style>p { color: v-bind(\"({} as import('./types').User).id\"); }</style>",
        ),
        (
            "src/External.vue",
            "<script setup lang=\"ts\">const x = 1</script><style src=\"./external.css\" />",
        ),
        (
            "src/Preprocessed.vue",
            "<script setup lang=\"ts\">const x = 1</script><style lang=\"scss\">$color: red;</style>",
        ),
    ]);
    let scan = scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap();
    assert_evidence_blocks_completeness(&scan);
    let style_paths: Vec<_> = scan
        .analysis_limitations
        .iter()
        .filter(|limitation| limitation.message.contains("style"))
        .map(|limitation| limitation.path.as_str())
        .collect();
    assert_eq!(
        style_paths,
        ["src/Card.vue", "src/External.vue", "src/Preprocessed.vue"]
    );
    let user = scan
        .candidates
        .iter()
        .find(|c| c.symbol_name == "User")
        .unwrap();
    assert!(
        user.readonly_referrers
            .iter()
            .any(|r| r.path == "src/Card.vue")
    );
    assert_eq!(user.analysis_limitations, scan.analysis_limitations);
    assert!(
        plan_extraction_rewrite(
            std::slice::from_ref(user),
            &std::collections::BTreeMap::new()
        )
        .is_err()
    );
    assert_eq!(
        scan,
        scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap()
    );
}

#[test]
fn typescript_components_with_uncertain_templates_block_moves() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}},"include":["src"]}"#,
        ),
        ("src/types.ts", user_type()),
        ("src/barrel.ts", "export type { User } from './types';"),
        (
            "src/one.ts",
            "import type { User } from './types'; export type One = User;",
        ),
        (
            "src/Relative.vue",
            "<script setup lang=\"ts\">const label = 1</script><template>{{ ({} as import('./types').User).id }}</template>",
        ),
        (
            "src/Alias.vue",
            "<script setup lang=\"ts\">const label = 1</script><template>{{ ({} as import('@/types').User).id }}</template>",
        ),
        (
            "src/Barrel.vue",
            "<script setup lang=\"ts\">const label = 1</script><template>{{ ({} as import('@/barrel').User).id }}</template>",
        ),
        (
            "src/Custom.vue",
            "<script setup lang=\"ts\">const label = 1</script><template><p>[[ ({} as import('./types').User).id ]]</p></template>",
        ),
        (
            "src/Script.vue",
            "<script setup lang=\"ts\">import type { User } from './types'; defineProps<{user: User}>()</script><template>{{ user.id }}</template>",
        ),
    ]);
    let scan = scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap();
    assert_evidence_blocks_completeness(&scan);
    let content_paths: Vec<_> = scan
        .analysis_limitations
        .iter()
        .filter(|limitation| {
            !limitation
                .message
                .contains("effective project build semantics remain unverified")
        })
        .map(|limitation| limitation.path.as_str())
        .collect();
    assert_eq!(
        content_paths,
        [
            "src/Alias.vue",
            "src/Barrel.vue",
            "src/Custom.vue",
            "src/Relative.vue",
            "src/Script.vue"
        ]
    );
    let user = scan
        .candidates
        .iter()
        .find(|c| c.symbol_name == "User")
        .unwrap();
    assert!(
        user.readonly_referrers
            .iter()
            .any(|r| r.path == "src/Script.vue")
    );
    assert_eq!(user.analysis_limitations, scan.analysis_limitations);
    assert!(
        plan_extraction_rewrite(
            std::slice::from_ref(user),
            &std::collections::BTreeMap::new()
        )
        .is_err()
    );
    assert_eq!(
        scan,
        scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap()
    );
}

fn referrers_for(root: &Path, symbol: &str) -> (Vec<String>, Vec<String>, usize) {
    let candidates = scan_tsconfig(&root.join("tsconfig.json")).expect("scans");
    let candidate = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == symbol)
        .unwrap_or_else(|| panic!("missing {symbol} in {candidates:?}"));
    (
        candidate.referrer_paths.clone(),
        candidate
            .readonly_referrers
            .iter()
            .map(|referrer| referrer.path.clone())
            .collect(),
        candidate.referrer_count,
    )
}

#[test]
fn static_javascript_does_not_hide_alias_or_barrel_vue_dependencies() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}},"include":["src"]}"#,
        ),
        ("src/types.ts", user_type()),
        ("src/barrel.ts", "export type { User } from './types';\n"),
        (
            "src/Alias.vue",
            "<script setup lang=\"ts\">import type { Other } from '@/types'; defineProps<{ item: Other }>();</script>",
        ),
        (
            "src/Barrel.vue",
            "<script setup lang=\"ts\">import type { User } from '@/barrel'; defineProps<{ item: User }>();</script>",
        ),
        (
            "src/Plain.vue",
            "<script>export default { name: 'Plain' }</script>",
        ),
    ]);
    let scan = scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap();
    assert_evidence_blocks_completeness(&scan);
    let user = scan
        .candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    let other = scan
        .candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "Other")
        .unwrap();
    assert_eq!(user.readonly_referrers[0].path, "src/Barrel.vue");
    assert!(!user.vue_rewrite_blockers.is_empty());
    assert_eq!(other.readonly_referrers[0].path, "src/Alias.vue");
    assert!(other.vue_rewrite_blockers.is_empty());

    fs::write(root.path().join("src/Plain.vue"), "<script>/** @typedef {import('@/barrel').User} User */ export default { name: 'Plain' }</script>").unwrap();
    establish_verified_vue_evidence(root.path());
    let blocked = scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap();
    assert!(
        blocked
            .analysis_limitations
            .iter()
            .any(|limitation| limitation.path == "src/Plain.vue"),
        "{:?}",
        blocked.analysis_limitations
    );
    for candidate in blocked
        .candidates
        .iter()
        .filter(|candidate| candidate.symbol_name == "User" || candidate.symbol_name == "Other")
    {
        assert_eq!(candidate.analysis_limitations, blocked.analysis_limitations);
        assert!(
            plan_extraction_rewrite(
                std::slice::from_ref(candidate),
                &std::collections::BTreeMap::new()
            )
            .is_err()
        );
    }
}

#[test]
fn javascript_component_template_type_import_blocks_the_project() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"allowJs":true,"checkJs":true},"include":["src"]}"#,
        ),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types'; export type App = User;",
        ),
        (
            "src/Card.vue",
            "<template>{{ (/** @type {import('./types').User} */ ({})).id }}</template><script>export default {}</script>",
        ),
    ]);
    let scan = scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap();
    assert_evidence_blocks_completeness(&scan);
    assert!(
        scan.analysis_limitations.iter().any(|limitation| {
            limitation.path == "src/Card.vue"
                && limitation
                    .message
                    .contains("template, style, or custom-block")
        }),
        "{:?}",
        scan.analysis_limitations
    );
    for candidate in scan
        .candidates
        .iter()
        .filter(|candidate| candidate.symbol_name == "User" || candidate.symbol_name == "Other")
    {
        assert_eq!(candidate.analysis_limitations, scan.analysis_limitations);
        let error = plan_extraction_rewrite(
            std::slice::from_ref(candidate),
            &std::collections::BTreeMap::new(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("src/Card.vue"));
    }
}

#[test]
fn counts_script_setup_define_props_and_define_emits_once_per_file() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", user_type()),
        (
            "src/Card.vue",
            r#"
<template><p v-pre>User</p></template>
<script setup lang="ts">
import type { User } from "./types";
defineProps<{ user: User }>();
defineEmits<{ save: [user: User] }>();
</script>
<style>.user { color: User; }</style>
"#,
        ),
    ]);
    let (writable, readonly, count) = referrers_for(root.path(), "User");
    assert!(writable.is_empty());
    assert_eq!(readonly, ["src/Card.vue"]);
    assert_eq!(count, 1);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert!(user.referrer_strategies.is_empty());
    assert_eq!(user.vue_script_strategies.len(), 1);
    assert!(user.vue_rewrite_blockers.is_empty());
    assert!(
        user.readonly_referrers
            .iter()
            .all(|referrer| referrer.reason == READONLY_REFERRER_VUE_SFC)
    );
}

#[test]
fn counts_standard_script_blocks_aliases_and_distinct_files_deterministically() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}},"include":["src"]}"#,
        ),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/b/List.vue",
            "<script lang=\"ts\">\nimport type { User as Person } from \"@/types\";\nexport default { props: {} as { user: Person } };\n</script>\n",
        ),
        (
            "src/a/Card.vue",
            "<script setup lang='tsx'>\nimport type { User } from \"../types\";\nconst View = (props: { user: User }) => <span>{props.user.id}</span>;\n</script>\n",
        ),
        (
            "src/Unused.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./types\";\nconst label = \"unused\";\n</script>\n",
        ),
    ]);
    let first = referrers_for(root.path(), "User");
    let second = referrers_for(root.path(), "User");
    assert_eq!(first, second);
    assert_eq!(first.0, ["src/app.ts"]);
    assert_eq!(first.1, ["src/a/Card.vue", "src/b/List.vue"]);
    assert_eq!(first.2, 3);
    let (other_writable, other_readonly, other_count) = referrers_for(root.path(), "Other");
    assert!(other_writable.is_empty());
    assert!(other_readonly.is_empty());
    assert_eq!(other_count, 0);
}

#[test]
fn respects_include_exclude_and_generated_vue_files() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"include":["src/**/*.ts","src/**/*.vue"],"exclude":["src/legacy"]}"#,
        ),
        ("src/types.ts", user_type()),
        (
            "src/Card.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "src/legacy/Old.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"../types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "src/generated/Hidden.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"../types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "src/Widget.generated.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "node_modules/pkg/Dep.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"../../src/types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
    ]);
    let (_, readonly, count) = referrers_for(root.path(), "User");
    assert_eq!(readonly, ["src/Card.vue"]);
    assert_eq!(count, 1);

    let generated = scan_tsconfig_with_generated(&root.path().join("tsconfig.json"), true).unwrap();
    let user = generated
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert_eq!(
        user.readonly_referrers
            .iter()
            .map(|referrer| referrer.path.as_str())
            .collect::<Vec<_>>(),
        [
            "src/Card.vue",
            "src/Widget.generated.vue",
            "src/generated/Hidden.vue"
        ]
    );
}

#[test]
fn explicit_typescript_includes_do_not_pull_in_vue_files() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src/**/*.ts"]}"#),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/Card.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
    ]);
    let (writable, readonly, count) = referrers_for(root.path(), "User");
    assert_eq!(writable, ["src/app.ts"]);
    assert!(readonly.is_empty());
    assert_eq!(count, 1);
}

#[test]
fn reports_malformed_vue_files_without_counting_partial_usage() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/Broken.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./types\";\ndefineProps<{ user: User }>();\n",
        ),
    ]);
    let scan = scan_tsconfig_project(&root.path().join("tsconfig.json"), false).unwrap();
    let user = scan
        .candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert_eq!(user.referrer_paths, ["src/app.ts"]);
    assert!(user.readonly_referrers.is_empty());
    assert_eq!(user.referrer_count, 1);
    assert!(
        scan.analysis_limitations
            .iter()
            .any(|limitation| limitation.path == "src/Broken.vue"
                && limitation.message.contains("unclosed"))
    );
    let (_, diagnostics, _) =
        scan_tsconfig_with_generated_and_diagnostics(&root.path().join("tsconfig.json"), false)
            .unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.reason == "unresolvedVueSfc"
                && diagnostic.source_path == "src/Broken.vue")
    );
}

#[test]
fn rewrites_vue_script_specifiers_without_touching_template() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/page.ts",
            "import type { User } from './types';\nexport type Page = User;\n",
        ),
        (
            "src/Card.vue",
            "<template><p v-pre>User</p></template>\n<script setup lang=\"ts\">\nimport type { User } from \"./types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
    ]);
    let before = fs::read(root.path().join("src/types.ts")).unwrap();
    let vue_before = fs::read(root.path().join("src/Card.vue")).unwrap();
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .into_iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert_eq!(user.referrer_count, 3);
    let eligible = filter_min_referrers(vec![user], 2);
    assert_eq!(eligible.len(), 1);
    let mut sources = std::collections::BTreeMap::new();
    for path in ["src/types.ts", "src/app.ts", "src/page.ts", "src/Card.vue"] {
        sources.insert(
            path.to_owned(),
            read_typescript_source_text(&root.path().join(path))
                .unwrap()
                .unwrap(),
        );
    }
    let mut user = eligible.into_iter().next().unwrap();
    assert!(
        !user.analysis_limitations.is_empty(),
        "evidence boundary must block completeness before mechanical rewrite coverage"
    );
    allow_mechanical_vue_rewrite(&mut user);
    let specifier = match &user.vue_script_strategies[0].strategy {
        crate::model::ImportStrategy::Relative { module_specifier }
        | crate::model::ImportStrategy::Alias { module_specifier } => module_specifier.clone(),
        crate::model::ImportStrategy::Barrel { .. } => panic!("vue barrel strategy"),
    };
    let changes = plan_extraction_rewrite(std::slice::from_ref(&user), &sources)
        .expect("rewrites vue specifier");
    let vue = changes.get("src/Card.vue").expect("vue edit");
    assert!(
        vue.contains("<template><p v-pre>User</p></template>\n"),
        "{vue}"
    );
    assert!(
        vue.contains(&format!("\"{specifier}\"")),
        "{vue} {specifier}"
    );
    assert!(!vue.contains("\"./types\""), "{vue}");
    assert_eq!(fs::read(root.path().join("src/types.ts")).unwrap(), before);
    assert_eq!(
        fs::read(root.path().join("src/Card.vue")).unwrap(),
        vue_before
    );
}

#[test]
fn rewrites_multiline_imports_in_both_script_blocks() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/page.ts",
            "import type { User } from './types';\nexport type Page = User;\n",
        ),
        (
            "src/Card.vue",
            "<script lang=\"ts\">\nimport type {\n  User,\n} from \"./types\";\n</script>\n<script setup lang=\"ts\">\ndefineProps<{ user: User }>();\n</script>\n<template><p v-pre>User</p></template>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let mut user = candidates
        .into_iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    allow_mechanical_vue_rewrite(&mut user);
    let mut sources = std::collections::BTreeMap::new();
    for path in ["src/types.ts", "src/app.ts", "src/page.ts", "src/Card.vue"] {
        sources.insert(
            path.to_owned(),
            read_typescript_source_text(&root.path().join(path))
                .unwrap()
                .unwrap(),
        );
    }
    let changes = plan_extraction_rewrite(std::slice::from_ref(&user), &sources).unwrap();
    let vue = changes.get("src/Card.vue").unwrap();
    assert!(
        vue.contains("<template><p v-pre>User</p></template>\n"),
        "{vue}"
    );
    assert!(vue.contains("import type {\n  User,\n} from "), "{vue}");
    assert!(!vue.contains("\"./types\""), "{vue}");
}

#[test]
fn rewrites_aliased_vue_imports() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}},"include":["src"]}"#,
        ),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/page.ts",
            "import type { User } from './types';\nexport type Page = User;\n",
        ),
        (
            "src/Card.vue",
            "<script lang=\"ts\">\nimport type { User as Person } from \"@/types\";\nexport default { props: {} as { user: Person } };\n</script>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let mut user = candidates
        .into_iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    allow_mechanical_vue_rewrite(&mut user);
    let specifier = match &user.vue_script_strategies[0].strategy {
        crate::model::ImportStrategy::Alias { module_specifier }
        | crate::model::ImportStrategy::Relative { module_specifier } => module_specifier.clone(),
        crate::model::ImportStrategy::Barrel { .. } => panic!("vue barrel strategy"),
    };
    assert!(
        specifier.starts_with('@') || specifier.starts_with('.'),
        "{specifier}"
    );
    let mut aliases = std::collections::BTreeMap::new();
    aliases.insert("@/*".into(), vec!["src/*".into()]);
    let mut sources = std::collections::BTreeMap::new();
    for path in ["src/types.ts", "src/app.ts", "src/page.ts", "src/Card.vue"] {
        sources.insert(
            path.to_owned(),
            read_typescript_source_text(&root.path().join(path))
                .unwrap()
                .unwrap(),
        );
    }
    let changes = crate::rewrite::plan_extraction_rewrite_with_aliases(
        std::slice::from_ref(&user),
        &sources,
        Some("."),
        &aliases,
        crate::rewrite::CompatibilityReexportQuoteStyle::Apply,
    )
    .unwrap();
    let vue = changes.get("src/Card.vue").unwrap();
    assert!(
        vue.contains(&format!("\"{specifier}\"")),
        "{vue} {specifier}"
    );
    assert!(vue.contains("User as Person"), "{vue}");
    assert!(!vue.contains("\"@/types\""), "{vue}");
}

#[test]
fn rejects_vue_imports_that_bind_an_unmoved_symbol() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", user_type()),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/page.ts",
            "import type { User } from './types';\nexport type Page = User;\n",
        ),
        (
            "src/Card.vue",
            "<script setup lang=\"ts\">\nimport type { User, Other } from \"./types\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
    ]);
    let before = fs::read(root.path().join("src/Card.vue")).unwrap();
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let mut user = candidates
        .into_iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    allow_mechanical_vue_rewrite(&mut user);
    let mut sources = std::collections::BTreeMap::new();
    for path in ["src/types.ts", "src/app.ts", "src/page.ts", "src/Card.vue"] {
        sources.insert(
            path.to_owned(),
            read_typescript_source_text(&root.path().join(path))
                .unwrap()
                .unwrap(),
        );
    }
    let error = plan_extraction_rewrite(std::slice::from_ref(&user), &sources)
        .expect_err("rejects mixed vue import");
    assert!(
        error.to_string().contains("not part of this move"),
        "{error}"
    );
    assert_eq!(fs::read(root.path().join("src/Card.vue")).unwrap(), before);
}

#[test]
fn rejects_vue_barrel_imports_before_editing() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", "export interface User { id: string }\n"),
        ("src/index.ts", "export type { User } from \"./types\";\n"),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/Card.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./index\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .into_iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert!(
        user.vue_rewrite_blockers
            .iter()
            .any(|blocker| blocker.path == "src/Card.vue" && blocker.message.contains("barrel"))
    );
    let error = plan_extraction_rewrite(
        std::slice::from_ref(&user),
        &std::collections::BTreeMap::new(),
    )
    .expect_err("rejects vue barrel");
    assert!(error.to_string().contains("src/Card.vue"), "{error}");
    assert!(
        error.to_string().contains("before any files were changed"),
        "{error}"
    );
}

#[test]
fn counts_direct_barrel_and_namespace_vue_imports_once_per_file() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/types.ts", user_type()),
        ("src/index.ts", "export type { User } from './types';\n"),
        (
            "src/direct/Card.vue",
            "<template><p>へへへ</p></template>\n<script lang=\"ts\">\nimport type { User } from \"../types\";\n</script>\n<script setup lang=\"ts\">\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "src/barrel/List.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"../index\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "src/namespace/Badge.vue",
            "<script setup lang=\"ts\">\nimport type * as Types from \"../types\";\ndefineProps<{ user: Types.User }>();\n</script>\n",
        ),
    ]);
    let before = fs::read(root.path().join("src/direct/Card.vue")).unwrap();
    let (writable, readonly, count) = referrers_for(root.path(), "User");
    assert!(writable.is_empty(), "{writable:?}");
    assert_eq!(
        readonly,
        [
            "src/barrel/List.vue",
            "src/direct/Card.vue",
            "src/namespace/Badge.vue"
        ]
    );
    assert_eq!(count, 3);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert!(user.referrer_strategies.is_empty());
    assert!(
        user.vue_script_strategies
            .iter()
            .any(|strategy| strategy.referrer_path == "src/direct/Card.vue")
    );
    assert!(
        !user
            .vue_script_strategies
            .iter()
            .any(|strategy| strategy.referrer_path == "src/namespace/Badge.vue")
    );
    assert!(
        user.vue_rewrite_blockers.iter().any(|blocker| {
            blocker.path == "src/namespace/Badge.vue"
                && blocker.message.contains("namespace or default import")
        }),
        "{:?}",
        user.vue_rewrite_blockers
    );
    assert!(
        user.vue_rewrite_blockers
            .iter()
            .any(|blocker| blocker.path == "src/barrel/List.vue"
                && blocker.message.contains("barrel"))
    );
    assert_eq!(
        fs::read(root.path().join("src/direct/Card.vue")).unwrap(),
        before
    );
}

#[test]
fn blocks_relative_and_alias_namespace_imports_without_dropping_the_referrer() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"~/*":["./src/*"]}},"include":["src"]}"#,
        ),
        (
            "src/models.ts",
            "export interface User { id: string }\nexport default class RuntimeModel {}\n",
        ),
        (
            "src/use.ts",
            "import type { User } from './models';\nexport type App = User;\n",
        ),
        (
            "src/Relative.vue",
            "<script setup lang=\"ts\">\nimport type * as Models from \"./models\";\ndefineProps<{ user: Models.User }>();\n</script>\n",
        ),
        (
            "src/Alias.vue",
            "<script setup lang=\"ts\">\nimport type * as Models from \"~/models\";\ndefineProps<{ user: Models.User }>();\n</script>\n",
        ),
        (
            "src/Default.vue",
            "<script setup lang=\"ts\">\nimport RuntimeModel, { type User } from \"./models\";\nconst model = new RuntimeModel();\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "src/Both.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./models\";\nimport type * as Models from \"./models\";\ndefineProps<{ user: User; other: Models.User }>();\n</script>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .expect("user");
    let readonly = user
        .readonly_referrers
        .iter()
        .map(|referrer| referrer.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        readonly,
        [
            "src/Alias.vue",
            "src/Both.vue",
            "src/Default.vue",
            "src/Relative.vue",
        ]
    );
    assert_eq!(user.referrer_count, 5);
    assert!(
        user.vue_script_strategies.is_empty(),
        "{:?}",
        user.vue_script_strategies
    );
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.symbol_name != "RuntimeModel")
    );
    for path in [
        "src/Alias.vue",
        "src/Both.vue",
        "src/Default.vue",
        "src/Relative.vue",
    ] {
        assert!(
            user.vue_rewrite_blockers
                .iter()
                .any(|blocker| blocker.path == path
                    && blocker.message.contains("namespace or default")),
            "{path}: {:?}",
            user.vue_rewrite_blockers
        );
    }
    let error = plan_extraction_rewrite(
        std::slice::from_ref(user),
        &std::collections::BTreeMap::new(),
    )
    .expect_err("namespace import blocks the move");
    assert!(
        error.to_string().contains("namespace or default import"),
        "{error}"
    );
    assert!(
        error.to_string().contains("before any files were changed"),
        "{error}"
    );
    assert!(root.path().join("src/Relative.vue").is_file());
}

#[test]
fn blocks_a_renamed_barrel_reexport_instead_of_planning_a_direct_strategy() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        ("src/models.ts", "export interface User { id: string }\n"),
        (
            "src/index.ts",
            "export type { User as PublicUser } from \"./models\";\n",
        ),
        (
            "src/use.ts",
            "import type { User } from './models';\nexport type App = User;\n",
        ),
        (
            "src/Card.vue",
            "<script setup lang=\"ts\">\nimport type { PublicUser } from \"./index\";\ndefineProps<{ user: PublicUser }>();\n</script>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .expect("user");
    assert!(
        user.readonly_referrers
            .iter()
            .any(|referrer| referrer.path == "src/Card.vue")
    );
    assert!(
        !user
            .vue_script_strategies
            .iter()
            .any(|strategy| strategy.referrer_path == "src/Card.vue"),
        "renamed barrel import was advertised as a supported strategy: {:?}",
        user.vue_script_strategies
    );
    assert!(
        user.vue_rewrite_blockers.iter().any(|blocker| {
            blocker.path == "src/Card.vue" && blocker.message.contains("barrel")
        }),
        "{:?}",
        user.vue_rewrite_blockers
    );
    let error = plan_extraction_rewrite(
        std::slice::from_ref(user),
        &std::collections::BTreeMap::new(),
    )
    .expect_err("renamed barrel blocks the move");
    assert!(error.to_string().contains("barrel"), "{error}");
    assert_eq!(
        fs::read_to_string(root.path().join("src/Card.vue")).unwrap(),
        "<script setup lang=\"ts\">\nimport type { PublicUser } from \"./index\";\ndefineProps<{ user: PublicUser }>();\n</script>\n"
    );
}

#[test]
fn blocks_alias_multilevel_and_mixed_barrel_vue_imports() {
    let root = write_project(&[
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"~/*":["./src/*"]}},"include":["src"]}"#,
        ),
        ("src/models.ts", "export interface User { id: string }\n"),
        (
            "src/index.ts",
            "export type { User as PublicUser } from \"./models\";\n",
        ),
        (
            "src/mid.ts",
            "export type { User as MidUser } from \"./models\";\n",
        ),
        (
            "src/outer.ts",
            "export type { MidUser as OuterUser } from \"./mid\";\n",
        ),
        (
            "src/namespace.ts",
            "export type * as Models from \"./models\";\n",
        ),
        (
            "src/use.ts",
            "import type { User } from './models';\nexport type App = User;\n",
        ),
        (
            "src/Alias.vue",
            "<script setup lang=\"ts\">\nimport type { PublicUser } from \"~/index\";\ndefineProps<{ user: PublicUser }>();\n</script>\n",
        ),
        (
            "src/Level.vue",
            "<script setup lang=\"ts\">\nimport type { OuterUser } from \"./outer\";\ndefineProps<{ user: OuterUser }>();\n</script>\n",
        ),
        (
            "src/Namespace.vue",
            "<script setup lang=\"ts\">\nimport type { Models } from \"./namespace\";\ndefineProps<{ user: Models.User }>();\n</script>\n",
        ),
        (
            "src/Both.vue",
            "<script setup lang=\"ts\">\nimport type { User } from \"./models\";\nimport type { PublicUser } from \"./index\";\ndefineProps<{ user: User; other: PublicUser }>();\n</script>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .expect("user");
    for path in [
        "src/Alias.vue",
        "src/Both.vue",
        "src/Level.vue",
        "src/Namespace.vue",
    ] {
        assert!(
            user.readonly_referrers
                .iter()
                .any(|referrer| referrer.path == path),
            "{path}"
        );
        assert!(
            user.vue_rewrite_blockers
                .iter()
                .any(|blocker| blocker.path == path),
            "{path}: {:?}",
            user.vue_rewrite_blockers
        );
        assert!(
            !user
                .vue_script_strategies
                .iter()
                .any(|strategy| strategy.referrer_path == path),
            "{path}: {:?}",
            user.vue_script_strategies
        );
    }
    assert_eq!(
        user.vue_rewrite_blockers.len(),
        4,
        "{:?}",
        user.vue_rewrite_blockers
    );
}

#[test]
fn keeps_a_separate_named_import_when_another_statement_uses_a_default() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        (
            "src/models.ts",
            "export interface User { id: string }\nexport default class RuntimeModel {}\n",
        ),
        (
            "src/forward.ts",
            "export type { User as default } from \"./models\";\n",
        ),
        (
            "src/use.ts",
            "import type { User } from './models';\nexport type App = User;\n",
        ),
        (
            "src/Separate.vue",
            "<script setup lang=\"ts\">\nimport RuntimeModel from \"./models\";\nimport type { User } from \"./models\";\nconst model = new RuntimeModel();\ndefineProps<{ user: User }>();\n</script>\n",
        ),
        (
            "src/Forward.vue",
            "<script setup lang=\"ts\">\nimport type User from \"./forward\";\ndefineProps<{ user: User }>();\n</script>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.symbol_name != "RuntimeModel")
    );
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .expect("user");
    assert!(
        user.vue_script_strategies
            .iter()
            .any(|strategy| strategy.referrer_path == "src/Separate.vue"),
        "{:?}",
        user.vue_script_strategies
    );
    assert!(
        !user
            .vue_rewrite_blockers
            .iter()
            .any(|blocker| blocker.path == "src/Separate.vue"),
        "{:?}",
        user.vue_rewrite_blockers
    );
    assert!(
        user.vue_rewrite_blockers.iter().any(|blocker| {
            blocker.path == "src/Forward.vue" && blocker.message.contains("namespace or default")
        }),
        "{:?}",
        user.vue_rewrite_blockers
    );
    assert!(
        !user
            .vue_script_strategies
            .iter()
            .any(|strategy| strategy.referrer_path == "src/Forward.vue")
    );
}

#[test]
fn keeps_typescript_namespace_imports_out_of_vue_blockers() {
    let candidates = scan_project_files(vec![
        (
            "src/models.ts".into(),
            "export interface User { id: string }\n".into(),
        ),
        (
            "src/one.ts".into(),
            "import type { User } from './models';\nexport type One = User;\n".into(),
        ),
        (
            "src/two.ts".into(),
            "import type * as Models from './models';\nexport type Two = Models.User;\n".into(),
        ),
    ])
    .unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert_eq!(user.referrer_paths, ["src/one.ts", "src/two.ts"]);
    assert!(user.vue_rewrite_blockers.is_empty());
    assert!(user.vue_script_strategies.is_empty());
    assert_eq!(user.referrer_strategies.len(), 2);
}

#[test]
fn rejects_unresolved_vue_files_and_forged_vue_strategies() {
    let root = write_project(&[
        ("tsconfig.json", r#"{"include":["src"]}"#),
        (
            "src/types.ts",
            "export interface User { id: string }\nexport interface Other { id: string }\n",
        ),
        (
            "src/app.ts",
            "import type { User } from './types';\nexport type App = User;\n",
        ),
        (
            "src/page.ts",
            "import type { User } from './types';\nexport type Page = User;\n",
        ),
        (
            "src/Plain.vue",
            "<script>\nexport default { name: getName() }\n</script>\n",
        ),
    ]);
    let candidates = scan_tsconfig(&root.path().join("tsconfig.json")).unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap()
        .clone();
    assert_eq!(user.referrer_count, 2);
    assert!(user.readonly_referrers.is_empty());
    assert!(
        !user
            .referrer_paths
            .iter()
            .any(|path| path.ends_with(".vue")),
        "{:?}",
        user.referrer_paths
    );
    let other = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "Other")
        .unwrap();
    assert_eq!(other.referrer_count, 0);
    for candidate in [&user, other] {
        assert!(
            candidate.analysis_limitations.iter().any(|limitation| {
                limitation.path == "src/Plain.vue"
                    && limitation.reason == "unresolvedVueSfc"
                    && limitation
                        .message
                        .contains("dependencies cannot be established safely")
            }),
            "{candidate:?}"
        );
    }
    let before_types = fs::read(root.path().join("src/types.ts")).unwrap();
    let before_plain = fs::read(root.path().join("src/Plain.vue")).unwrap();
    let error = plan_extraction_rewrite(
        std::slice::from_ref(&user),
        &std::collections::BTreeMap::new(),
    )
    .expect_err("rejects unresolved vue");
    assert!(
        error
            .to_string()
            .contains("dependencies cannot be established safely"),
        "{}",
        error
    );

    let mut forged = user.clone();
    forged.analysis_limitations.clear();
    forged.readonly_referrers.clear();
    forged.referrer_strategies[0].referrer_path = "src/Card.vue".into();
    let error = plan_extraction_rewrite(
        std::slice::from_ref(&forged),
        &std::collections::BTreeMap::new(),
    )
    .expect_err("rejects forged vue strategy");
    assert!(error.to_string().contains("src/Card.vue"), "{error}");
    assert_eq!(
        fs::read(root.path().join("src/types.ts")).unwrap(),
        before_types
    );
    assert_eq!(
        fs::read(root.path().join("src/Plain.vue")).unwrap(),
        before_plain
    );
    assert!(!root.path().join("src/domain").exists());
}

#[test]
fn leaves_typescript_and_tsx_referrers_unchanged() {
    let candidates = scan_project_files(vec![
        ("src/types.ts".into(), "export interface User { id: string }\n".into()),
        ("src/app.ts".into(), "import type { User } from './types';\nexport type App = User;\n".into()),
        ("src/view.tsx".into(), "import type { User } from './types';\nexport const View = (props: { user: User }) => props.user;\n".into()),
    ])
    .unwrap();
    let user = candidates
        .iter()
        .find(|candidate| candidate.symbol_name == "User")
        .unwrap();
    assert_eq!(user.referrer_paths, ["src/app.ts", "src/view.tsx"]);
    assert_eq!(user.referrer_count, 2);
    assert!(user.readonly_referrers.is_empty());
    assert!(user.analysis_limitations.is_empty());
    assert_eq!(user.referrer_strategies.len(), 2);
}
