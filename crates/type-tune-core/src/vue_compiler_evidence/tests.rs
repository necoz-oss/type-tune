//! Vue compiler evidence unit tests.

use std::fs;

use super::{
    CONTROLLED_COMPILER_INTEGRATION_ID, CONTROLLED_DRIVER_FILE, EVIDENCE_DIR, EVIDENCE_FILE,
    EVIDENCE_SCHEMA_VERSION, INTEGRATION_ID, PINNED_COMPILER_FILE, VueCompilerEvidence,
    establish_vue_compiler_evidence, establish_vue_compiler_integration, evaluate::skeleton,
    inventory::inject, pinned_compiler_relative_path, test_support::*,
    validate_vue_compiler_evidence, verified_evidence_fingerprint,
};
use crate::vue_compiler_profile::{
    ARTIFACT_HASH, COMPILER_IDENTITY, COMPILER_VERSION, PROFILE_DELIMITERS, PROFILE_ID,
};

#[test]
fn missing_evidence_and_forbidden_config_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    let missing = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&missing, "unverified");
    assert!(missing.evidence_fingerprint.is_empty());

    let artifact = pinned_compiler();
    assert!(artifact.is_file(), "pinned Vue compiler is required");
    establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    fs::write(
        root.path().join("vite.config.ts"),
        "export default { plugins: [] }",
    )
    .unwrap();
    let unsupported = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&unsupported, "unsupported");
    assert!(
        unsupported
            .reasons
            .iter()
            .any(|reason| reason.contains("vite.config.ts"))
    );
}

#[test]
fn missing_evidence_document_with_valid_compiler_stays_unverified() {
    let artifact = pinned_compiler();
    assert!(artifact.is_file(), "pinned Vue compiler is required");
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
    fs::copy(
        &artifact,
        root.path().join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE),
    )
    .unwrap();
    assert!(!root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE).exists());
    let before = snapshot_project(root.path());
    let result = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&result, "unverified");
    assert!(
        result
            .reasons
            .iter()
            .any(|reason| reason.contains("evidence is missing")),
        "{:?}",
        result.reasons
    );
    assert_eq!(snapshot_project(root.path()), before);
    assert!(!root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE).exists());
}

#[test]
fn missing_evidence_document_and_missing_compiler_stay_unverified() {
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    let before = snapshot_project(root.path());
    let result = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&result, "unverified");
    assert!(result.evidence_fingerprint.is_empty());
    assert_eq!(snapshot_project(root.path()), before);
    assert!(!root.path().join(EVIDENCE_DIR).exists());
}

#[test]
fn valid_persisted_evidence_revalidates_without_rewriting() {
    let artifact = pinned_compiler();
    assert!(artifact.is_file(), "pinned Vue compiler is required");
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    let established = establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    assert_eq!(established.status, "verified", "{:?}", established.reasons);
    assert_eq!(established.effective_project_semantics, "unverified");
    let before = snapshot_project(root.path());
    let first = validate_vue_compiler_evidence(root.path()).unwrap();
    let second = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_eq!(first, established);
    assert_eq!(second, first);
    assert_eq!(first.status, "verified");
    assert_eq!(first.effective_project_semantics, "unverified");
    assert!(verified_evidence_fingerprint(&first).is_none());
    assert_eq!(snapshot_project(root.path()), before);
}

#[test]
fn stale_or_modified_persisted_evidence_is_rejected() {
    let artifact = pinned_compiler();
    assert!(artifact.is_file(), "pinned Vue compiler is required");
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    fs::write(
        root.path().join("Card.vue"),
        "<template><p v-pre>changed</p></template>",
    )
    .unwrap();
    let before = snapshot_project(root.path());
    let stale = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&stale, "unverified");
    assert!(
        stale
            .reasons
            .iter()
            .any(|reason| reason.contains("stale or inconsistent")),
        "{:?}",
        stale.reasons
    );
    assert_eq!(snapshot_project(root.path()), before);

    write_vue_project(root.path());
    establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    let evidence_path = root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    let original = fs::read_to_string(&evidence_path).unwrap();
    fs::write(
        &evidence_path,
        original.replace("\"verified\"", "\"forged\""),
    )
    .unwrap();
    let after_mutation = snapshot_project(root.path());
    let modified = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&modified, "unverified");
    assert_eq!(snapshot_project(root.path()), after_mutation);
}

#[test]
fn forged_evidence_document_is_not_trusted() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
    write_vue_project(root.path());
    fs::write(
        root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE),
        r#"{"schemaVersion":1,"status":"verified","compiler":"@vue/compiler-dom/dist/compiler-dom.global.prod.js","version":"3.5.45","artifactSha256":"658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6","profile":"vue-dom-3.5.45-function-typescript-v1","delimiters":["{{","}}"],"expressionPlugins":["typescript"],"mode":"function","customTransforms":false,"preprocessor":"none","integration":"type-tune-vue-verified-profile-v1","provenance":"forged","effectiveProjectSemantics":"verified","compilerArtifactPath":".type-tune/compiler-dom.global.prod.js","configurationDigest":"0","sfcInventory":[],"evidenceFingerprint":"0","reasons":["forged"]}"#,
    )
    .unwrap();
    let result = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_ne!(result.status, "verified");
    assert_eq!(result.effective_project_semantics, "unverified");
    assert!(verified_evidence_fingerprint(&result).is_none());
}

#[test]
fn early_return_paths_keep_effective_semantics_unverified() {
    for status in ["verified", "unsupported", "unverified"] {
        let evidence = skeleton(status, "early return");
        assert_eq!(evidence.status, status);
        assert_eq!(evidence.effective_project_semantics, "unverified");
        assert!(verified_evidence_fingerprint(&evidence).is_none());
    }

    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    let artifact = pinned_compiler();
    assert!(artifact.is_file(), "pinned Vue compiler is required");
    let unsupported_compiler = root.path().join("not-the-compiler.js");
    fs::write(&unsupported_compiler, "module.exports = {};").unwrap();
    let rejected = establish_vue_compiler_evidence(root.path(), &unsupported_compiler).unwrap();
    assert_ne!(rejected.status, "verified");
    assert_eq!(rejected.effective_project_semantics, "unverified");
    assert!(verified_evidence_fingerprint(&rejected).is_none());

    fs::write(root.path().join("vite.config.ts"), "export default {}\n").unwrap();
    let establish_unsupported = establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    assert_fail_closed(&establish_unsupported, "unsupported");

    fs::remove_file(root.path().join("vite.config.ts")).unwrap();
    fs::remove_file(root.path().join("Card.vue")).unwrap();
    let empty_inventory = establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    assert_fail_closed(&empty_inventory, "unverified");
    write_vue_project(root.path());

    fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
    fs::write(
        root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE),
        "{not-json",
    )
    .unwrap();
    let malformed = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&malformed, "unverified");

    fs::remove_file(root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE)).unwrap();
    let established = establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    assert_eq!(established.status, "verified", "{:?}", established.reasons);
    assert_eq!(established.effective_project_semantics, "unverified");

    fs::remove_file(root.path().join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE)).unwrap();
    let missing_compiler = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&missing_compiler, "unverified");

    establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    fs::write(
        root.path().join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE),
        "mutated-compiler-bytes",
    )
    .unwrap();
    let mutated_compiler = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&mutated_compiler, "unsupported");

    establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
    let mut stored: VueCompilerEvidence = serde_json::from_str(
        &fs::read_to_string(root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE)).unwrap(),
    )
    .unwrap();
    stored.schema_version = 99;
    fs::write(
        root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE),
        serde_json::to_string(&stored).unwrap(),
    )
    .unwrap();
    let bad_schema = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&bad_schema, "unverified");

    stored.schema_version = EVIDENCE_SCHEMA_VERSION;
    stored.integration = "not-the-supported-profile".into();
    fs::write(
        root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE),
        serde_json::to_string(&stored).unwrap(),
    )
    .unwrap();
    let bad_integration = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&bad_integration, "unsupported");
}

#[test]
fn profile_verification_does_not_authorize_effective_semantics() {
    assert!(
        verified_evidence_fingerprint(&VueCompilerEvidence {
            schema_version: EVIDENCE_SCHEMA_VERSION,
            status: "verified".into(),
            compiler: COMPILER_IDENTITY.into(),
            version: COMPILER_VERSION.into(),
            artifact_sha256: ARTIFACT_HASH.into(),
            profile: PROFILE_ID.into(),
            delimiters: [PROFILE_DELIMITERS[0].into(), PROFILE_DELIMITERS[1].into()],
            expression_plugins: vec!["typescript".into()],
            mode: "function".into(),
            custom_transforms: false,
            preprocessor: "none".into(),
            integration: INTEGRATION_ID.into(),
            provenance: "test".into(),
            effective_project_semantics: "unverified".into(),
            controlled_compiler_invocation: "unverified".into(),
            compiler_artifact_path: pinned_compiler_relative_path(),
            configuration_digest: "abc".into(),
            sfc_inventory: Vec::new(),
            compiler_driver: String::new(),
            compiler_driver_sha256: String::new(),
            compiler_driver_path: String::new(),
            compiler_invocation: None,
            compile_receipts: Vec::new(),
            template_analysis: Vec::new(),
            evidence_fingerprint: "fingerprint".into(),
            reasons: vec!["profile only".into()],
        })
        .is_none()
    );
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_evidence_directory() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("Card.vue"),
        "<template><p v-pre>x</p></template>",
    )
    .unwrap();
    symlink(outside.path(), root.path().join(EVIDENCE_DIR)).unwrap();
    let artifact = pinned_compiler();
    let error = establish_vue_compiler_evidence(root.path(), &artifact).unwrap_err();
    assert!(error.to_string().contains("symlink"), "{}", error);
    assert!(!outside.path().join(PINNED_COMPILER_FILE).exists());
    assert!(!outside.path().join(EVIDENCE_FILE).exists());
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_compiler_destination() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("Card.vue"),
        "<template><p v-pre>x</p></template>",
    )
    .unwrap();
    fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
    let escape_target = outside.path().join("escaped-compiler.js");
    fs::write(&escape_target, "not-the-compiler").unwrap();
    symlink(
        &escape_target,
        root.path().join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE),
    )
    .unwrap();
    let artifact = pinned_compiler();
    let error = establish_vue_compiler_evidence(root.path(), &artifact).unwrap_err();
    assert!(error.to_string().contains("symlink"), "{}", error);
    assert_eq!(
        fs::read_to_string(&escape_target).unwrap(),
        "not-the-compiler"
    );
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_evidence_json_destination() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("Card.vue"),
        "<template><p v-pre>x</p></template>",
    )
    .unwrap();
    fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
    let escape_target = outside.path().join("escaped-evidence.json");
    fs::write(&escape_target, "{\"forged\":true}\n").unwrap();
    symlink(
        &escape_target,
        root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE),
    )
    .unwrap();
    let artifact = pinned_compiler();
    // Pin may succeed; JSON install must refuse the symlink without clobbering the escape target.
    let result = establish_vue_compiler_evidence(root.path(), &artifact);
    assert!(result.is_err(), "{result:?}");
    assert_eq!(
        fs::read_to_string(&escape_target).unwrap(),
        "{\"forged\":true}\n"
    );
}

#[cfg(unix)]
#[test]
fn rejects_evidence_directory_that_is_a_regular_file() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("Card.vue"),
        "<template><p v-pre>x</p></template>",
    )
    .unwrap();
    fs::write(root.path().join(EVIDENCE_DIR), "not-a-directory").unwrap();
    let artifact = pinned_compiler();
    let error = establish_vue_compiler_evidence(root.path(), &artifact).unwrap_err();
    assert!(error.to_string().contains("regular file"), "{}", error);
}

#[test]
fn controlled_integration_verifies_invocation_without_claiming_effective_semantics() {
    let artifact = pinned_compiler();
    assert!(artifact.is_file(), "pinned Vue compiler is required");
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    let established = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_eq!(established.status, "verified", "{:?}", established.reasons);
    assert_eq!(established.controlled_compiler_invocation, "verified");
    assert_eq!(established.effective_project_semantics, "unverified");
    assert_eq!(established.integration, CONTROLLED_COMPILER_INTEGRATION_ID);
    assert!(established.compiler_invocation.is_some());
    assert_eq!(established.compile_receipts.len(), 1);
    assert!(verified_evidence_fingerprint(&established).is_none());

    let before = snapshot_project(root.path());
    let first = validate_vue_compiler_evidence(root.path()).unwrap();
    let second = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_eq!(first, established);
    assert_eq!(second, first);
    assert_eq!(first.effective_project_semantics, "unverified");
    assert!(verified_evidence_fingerprint(&first).is_none());
    assert_eq!(snapshot_project(root.path()), before);
}

#[test]
fn controlled_integration_rejects_unsupported_inputs_and_stale_artifacts() {
    let artifact = pinned_compiler();
    assert!(artifact.is_file(), "pinned Vue compiler is required");
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    fs::write(
        root.path().join("Card.vue"),
        "<template lang=\"pug\">p hi</template>",
    )
    .unwrap();
    let preprocessed = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&preprocessed, "unsupported");

    write_vue_project(root.path());
    fs::write(
        root.path().join("compile.ts"),
        "import '@vue/compiler-dom';\n",
    )
    .unwrap();
    let direct_compiler = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&direct_compiler, "unsupported");
    fs::remove_file(root.path().join("compile.ts")).unwrap();

    fs::write(
        root.path().join("package.json"),
        r#"{"devDependencies":{"vite":"6.4.6"}}"#,
    )
    .unwrap();
    let vite_dependency = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&vite_dependency, "unsupported");
    fs::remove_file(root.path().join("package.json")).unwrap();

    let established = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_eq!(established.controlled_compiler_invocation, "verified");
    assert_eq!(established.effective_project_semantics, "unverified");

    fs::write(
        root.path().join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE),
        "mutated-compiler-bytes",
    )
    .unwrap();
    let mutated_compiler = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&mutated_compiler, "unsupported");

    establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    fs::write(
        root.path().join(EVIDENCE_DIR).join(CONTROLLED_DRIVER_FILE),
        "console.log('forged driver')\n",
    )
    .unwrap();
    let mutated_driver = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&mutated_driver, "unverified");

    establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    fs::write(
        root.path().join("Card.vue"),
        "<template><p v-pre>changed</p></template>",
    )
    .unwrap();
    let stale = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&stale, "unverified");
}

#[test]
fn forged_controlled_integration_claim_is_rejected() {
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
    fs::copy(
        &artifact,
        root.path().join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE),
    )
    .unwrap();
    fs::write(
        root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE),
        r#"{"schemaVersion":3,"status":"verified","compiler":"@vue/compiler-dom/dist/compiler-dom.global.prod.js","version":"3.5.45","artifactSha256":"658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6","profile":"vue-dom-3.5.45-function-typescript-v1","delimiters":["{{","}}"],"expressionPlugins":["typescript"],"mode":"function","customTransforms":false,"preprocessor":"none","integration":"type-tune-vue-controlled-compiler-v1","provenance":"forged","effectiveProjectSemantics":"verified","controlledCompilerInvocation":"verified","compilerArtifactPath":".type-tune/compiler-dom.global.prod.js","configurationDigest":"0","sfcInventory":[],"compilerDriver":"type-tune-vue-controlled-compiler-v1","compilerDriverSha256":"0","compilerDriverPath":".type-tune/vue-controlled-compiler.mjs","compilerInvocation":{"mode":"function","delimiters":["{{","}}"],"expressionPlugins":["typescript"],"customNodeTransforms":false,"customDirectiveTransforms":false,"preprocessor":"none"},"compileReceipts":[{"path":"Card.vue","templateSha256":"0","outputSha256":"0"}],"evidenceFingerprint":"0","reasons":["forged"]}"#,
    )
    .unwrap();
    let result = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_ne!(result.effective_project_semantics, "verified");
    assert!(verified_evidence_fingerprint(&result).is_none());
}

#[cfg(unix)]
#[test]
fn integration_establishment_rejects_symlinked_driver_destination() {
    use std::os::unix::fs::symlink;
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let escape_target = outside.path().join("escaped-driver.mjs");
    fs::write(&escape_target, "not-the-driver").unwrap();
    symlink(
        &escape_target,
        root.path().join(EVIDENCE_DIR).join(CONTROLLED_DRIVER_FILE),
    )
    .unwrap();
    let error = establish_vue_compiler_integration(root.path(), &artifact).unwrap_err();
    assert!(error.to_string().contains("symlink"), "{}", error);
    assert_eq!(
        fs::read_to_string(&escape_target).unwrap(),
        "not-the-driver"
    );
}

#[test]
fn schema_two_evidence_does_not_authorize_effective_semantics() {
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    let evidence_path = root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    let mut stored: VueCompilerEvidence =
        serde_json::from_str(&fs::read_to_string(&evidence_path).unwrap()).unwrap();
    stored.schema_version = 2;
    stored.effective_project_semantics = "verified".into();
    fs::write(&evidence_path, serde_json::to_string(&stored).unwrap()).unwrap();
    let result = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&result, "unverified");
    assert!(
        result
            .reasons
            .iter()
            .any(|reason| reason.contains("schema version")),
        "{:?}",
        result.reasons
    );
}

#[test]
fn inspection_errors_cannot_verify_controlled_invocation_or_effective_semantics() {
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    fs::write(
        root.path().join("compile.ts"),
        "export const ready = true;\n",
    )
    .unwrap();

    {
        let _guard = inject::fail_reads_of("Card.vue");
        let unreadable_sfc = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
        assert_fail_closed(&unreadable_sfc, "unverified");
        assert_eq!(unreadable_sfc.controlled_compiler_invocation, "unverified");
        assert!(
            unreadable_sfc
                .reasons
                .iter()
                .any(|reason| reason.contains("Card.vue")),
            "{:?}",
            unreadable_sfc.reasons
        );
    }

    {
        let _guard = inject::fail_reads_of("compile.ts");
        let unreadable = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
        assert_fail_closed(&unreadable, "unverified");
        assert_eq!(unreadable.controlled_compiler_invocation, "unverified");
        assert!(
            unreadable
                .reasons
                .iter()
                .any(|reason| reason.contains("compile.ts")),
            "{:?}",
            unreadable.reasons
        );
    }

    {
        let _guard = inject::fail_directory_walk();
        match establish_vue_compiler_integration(root.path(), &artifact) {
            Err(error) => {
                assert!(
                    error
                        .to_string()
                        .contains("injected directory inspection failure"),
                    "{error}"
                );
            }
            Ok(incomplete) => {
                assert_fail_closed(&incomplete, "unverified");
                assert_eq!(incomplete.controlled_compiler_invocation, "unverified");
            }
        }
    }
}

#[test]
fn invalid_utf8_and_malformed_manifests_fail_closed() {
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    fs::write(root.path().join("compile.ts"), [0xff, 0xfe, 0xfd]).unwrap();
    let invalid_utf8 = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&invalid_utf8, "unverified");
    assert!(
        invalid_utf8
            .reasons
            .iter()
            .any(|reason| reason.contains("compile.ts") && reason.contains("UTF-8")),
        "{:?}",
        invalid_utf8.reasons
    );
    fs::remove_file(root.path().join("compile.ts")).unwrap();

    fs::write(root.path().join("Card.vue"), [0xff, 0xfe, b'<']).unwrap();
    let invalid_sfc = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&invalid_sfc, "unverified");
    write_vue_project(root.path());

    fs::write(root.path().join("package.json"), "{not-json").unwrap();
    let malformed = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&malformed, "unsupported");
    fs::write(root.path().join("package.json"), "[]").unwrap();
    let structural = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&structural, "unsupported");
    fs::write(
        root.path().join("package.json"),
        r#"{"dependencies":["vite"]}"#,
    )
    .unwrap();
    let bad_deps = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    assert_fail_closed(&bad_deps, "unsupported");
}

#[test]
fn indirect_compiler_references_cannot_establish_effective_semantics() {
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    fs::write(
        root.path().join("compile.ts"),
        "const spec = ['@vue/', 'compiler-dom'].join('');\nexport async function load() { return import(spec); }\n",
    )
    .unwrap();
    let established = establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    // The substring heuristic cannot see a dynamically constructed specifier. Absence of a match
    // still cannot authorize effective project build semantics.
    assert_eq!(established.status, "verified", "{:?}", established.reasons);
    assert_eq!(established.controlled_compiler_invocation, "verified");
    assert_eq!(established.effective_project_semantics, "unverified");
    assert!(verified_evidence_fingerprint(&established).is_none());
}

#[test]
fn stored_effective_verified_claim_is_rejected_after_controlled_invocation() {
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    let evidence_path = root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    let mut stored: VueCompilerEvidence =
        serde_json::from_str(&fs::read_to_string(&evidence_path).unwrap()).unwrap();
    stored.effective_project_semantics = "verified".into();
    fs::write(&evidence_path, serde_json::to_string(&stored).unwrap()).unwrap();
    let before = snapshot_project(root.path());
    let result = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&result, "unverified");
    assert_eq!(snapshot_project(root.path()), before);
}

#[test]
fn validation_inspection_errors_stay_read_only_and_unverified() {
    let artifact = pinned_compiler();
    let root = tempfile::tempdir().unwrap();
    write_vue_project(root.path());
    establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    fs::write(
        root.path().join("compile.ts"),
        "export const ready = true;\n",
    )
    .unwrap();
    // Re-establish after adding the extra source so validation starts from persisted evidence.
    establish_vue_compiler_integration(root.path(), &artifact).unwrap();
    let before = snapshot_project(root.path());
    let _guard = inject::fail_reads_of("compile.ts");
    let result = validate_vue_compiler_evidence(root.path()).unwrap();
    assert_fail_closed(&result, "unverified");
    assert_eq!(result.controlled_compiler_invocation, "unverified");
    assert_eq!(snapshot_project(root.path()), before);
}
