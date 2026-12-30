//! Analysis-profile evaluation, controlled-integration evaluation, and persisted evidence validation.

use std::path::Path;

use super::{
    CONTROLLED_COMPILER_INTEGRATION_ID, CONTROLLED_INVOCATION_NOT_BUILD_CONSUMPTION,
    EVIDENCE_SCHEMA_VERSION, INTEGRATION_ID, MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR,
    VueCompilerEvidence, VueCompilerInvocation,
    compiler::{artifact_digest, driver_digest, embedded_driver_digest},
    integration::{compile_controlled_templates, pinned_driver_matches},
    inventory::{configuration_input_digest, find_forbidden_configuration, inventory_vue_sfcs},
    persist::{is_path_inside_root, path_exists_as_regular_file, project_relative},
    pinned_compiler_relative_path, pinned_driver_relative_path,
};
use crate::{
    Result,
    hash::sha256,
    vue_compiler_profile::{
        ARTIFACT_HASH, COMPILER_IDENTITY, COMPILER_VERSION, PROFILE_DELIMITERS, PROFILE_ID,
        verify_vue_compiler_profile,
    },
};

pub(super) fn evaluate_new_evidence(
    root: &Path,
    compiler_artifact: &Path,
) -> Result<VueCompilerEvidence> {
    evaluate_evidence(root, Some(compiler_artifact), None, INTEGRATION_ID)
}

pub(super) fn evaluate_new_integration(
    root: &Path,
    compiler_artifact: &Path,
) -> Result<VueCompilerEvidence> {
    evaluate_evidence(
        root,
        Some(compiler_artifact),
        None,
        CONTROLLED_COMPILER_INTEGRATION_ID,
    )
}

pub(super) fn evaluate_persisted_evidence(
    root: &Path,
    compiler_artifact: Option<&Path>,
    stored: &VueCompilerEvidence,
) -> Result<VueCompilerEvidence> {
    evaluate_evidence(
        root,
        compiler_artifact,
        Some(stored),
        stored.integration.as_str(),
    )
}

fn reject_unusable_stored_evidence(stored: &VueCompilerEvidence) -> Option<VueCompilerEvidence> {
    if stored.schema_version != EVIDENCE_SCHEMA_VERSION {
        return Some(skeleton(
            "unverified",
            "vue compiler evidence schema version is unsupported or missing",
        ));
    }
    if stored.integration != INTEGRATION_ID
        && stored.integration != CONTROLLED_COMPILER_INTEGRATION_ID
    {
        return Some(skeleton(
            "unsupported",
            "vue compiler evidence integration identity is not a supported Type Tune profile",
        ));
    }
    if stored.delimiters[0] != PROFILE_DELIMITERS[0]
        || stored.delimiters[1] != PROFILE_DELIMITERS[1]
        || stored.custom_transforms
        || stored.preprocessor != "none"
        || stored.profile != PROFILE_ID
        || stored.version != COMPILER_VERSION
        || stored.artifact_sha256 != ARTIFACT_HASH
    {
        return Some(skeleton(
            "unsupported",
            "vue compiler evidence declares options outside the supported Type Tune profile",
        ));
    }
    // Stored documents cannot authorize a stronger claim than independently recomputed evidence.
    if stored.effective_project_semantics == "verified" {
        return Some(skeleton(
            "unverified",
            "vue compiler evidence claims verified effective project semantics; Type Tune has not established that the project's build consumes controlled compiler output",
        ));
    }
    if stored.integration == INTEGRATION_ID && stored.controlled_compiler_invocation == "verified" {
        return Some(skeleton(
            "unverified",
            "vue compiler evidence claims a verified controlled compiler invocation on an analysis-profile document",
        ));
    }
    if stored.integration == CONTROLLED_COMPILER_INTEGRATION_ID
        && (stored.controlled_compiler_invocation != "verified"
            || stored.compiler_invocation.is_none()
            || stored.compile_receipts.is_empty())
    {
        return Some(skeleton(
            "unverified",
            "vue compiler evidence is incomplete: controlled compiler invocation receipts are missing",
        ));
    }
    None
}

fn evaluate_evidence(
    root: &Path,
    compiler_artifact: Option<&Path>,
    stored: Option<&VueCompilerEvidence>,
    integration: &str,
) -> Result<VueCompilerEvidence> {
    let mut base = skeleton(
        "unverified",
        "effective Vue compiler evidence is incomplete",
    );
    if integration != INTEGRATION_ID && integration != CONTROLLED_COMPILER_INTEGRATION_ID {
        return Ok(skeleton(
            "unsupported",
            "vue compiler evidence integration identity is not a supported Type Tune profile",
        ));
    }
    if let Some(forbidden) = find_forbidden_configuration(root)? {
        return Ok(skeleton(
            "unsupported",
            &format!(
                "project contains executable framework configuration {forbidden} that can change Vue template semantics; Type Tune does not execute it"
            ),
        ));
    }
    if let Some(stored) = stored {
        if let Some(rejected) = reject_unusable_stored_evidence(stored) {
            return Ok(rejected);
        }
    } else if compiler_artifact.is_none() {
        return Ok(skeleton(
            "unverified",
            "Type Tune Vue compiler evidence is missing; run type-tune establish-vue-compiler-evidence",
        ));
    }

    let inventory = match inventory_vue_sfcs(root) {
        Ok(inventory) => inventory,
        Err(reason) => return Ok(skeleton("unverified", &reason)),
    };
    if inventory.is_empty() {
        return Ok(skeleton(
            "unverified",
            "project contains no Vue single-file components to bind to compiler evidence",
        ));
    }

    let Some(compiler_artifact) = compiler_artifact else {
        return Ok(skeleton(
            "unverified",
            "pinned Vue compiler artifact is missing; run type-tune establish-vue-compiler-evidence",
        ));
    };
    if !is_path_inside_root(root, compiler_artifact)? {
        return Ok(skeleton(
            "unverified",
            "Vue compiler artifact path escapes the project root",
        ));
    }
    if !path_exists_as_regular_file(compiler_artifact) {
        return Ok(skeleton(
            "unverified",
            "pinned Vue compiler artifact is missing, a symlink, or not a regular file",
        ));
    }

    // Establish runs the behavioral Node probe once. Later validation proves the pinned bytes are
    // unchanged via digest, then recomputes inventory and configuration inputs. Identical bytes
    // keep the probed analysis-profile semantics; a digest is integrity, not authorization of an
    // unobserved project build. The controlled integration additionally recompiles templates.
    if stored.is_some() {
        match artifact_digest(compiler_artifact) {
            Ok(digest) if digest == ARTIFACT_HASH => {}
            Ok(_) => {
                return Ok(skeleton(
                    "unsupported",
                    "compiler artifact identity or version does not match the pinned profile",
                ));
            }
            Err(_) => {
                return Ok(skeleton(
                    "unverified",
                    "compiler artifact could not be read",
                ));
            }
        }
    } else {
        let profile = verify_vue_compiler_profile(compiler_artifact);
        match profile.status {
            "verified" => {}
            "unsupported" => {
                return Ok(skeleton(
                    "unsupported",
                    profile
                        .reasons
                        .first()
                        .copied()
                        .unwrap_or("compiler artifact is unsupported"),
                ));
            }
            _ => {
                return Ok(skeleton(
                    "unverified",
                    profile
                        .reasons
                        .first()
                        .copied()
                        .unwrap_or("compiler artifact could not be verified"),
                ));
            }
        }
    }

    let configuration_digest = configuration_input_digest(root)?;
    let compiler_artifact_path = project_relative(root, compiler_artifact)?;
    base.schema_version = EVIDENCE_SCHEMA_VERSION;
    base.status = "verified".into();
    base.compiler = COMPILER_IDENTITY.into();
    base.version = COMPILER_VERSION.into();
    base.artifact_sha256 = ARTIFACT_HASH.into();
    base.profile = PROFILE_ID.into();
    base.delimiters = [PROFILE_DELIMITERS[0].into(), PROFILE_DELIMITERS[1].into()];
    base.expression_plugins = vec!["typescript".into()];
    base.mode = "function".into();
    base.custom_transforms = false;
    base.preprocessor = "none".into();
    base.integration = integration.into();
    base.compiler_artifact_path = compiler_artifact_path;
    base.configuration_digest = configuration_digest;
    base.sfc_inventory = inventory;

    if integration == CONTROLLED_COMPILER_INTEGRATION_ID {
        if let Some(rejected) =
            apply_controlled_integration(root, compiler_artifact, stored, &mut base)?
        {
            return Ok(rejected);
        }
    } else {
        base.provenance = "type-tune establish-vue-compiler-evidence; pinned artifact probe; rejected executable vite/vue/nuxt configuration; analysis profile only — effective project build semantics not observed".into();
        base.effective_project_semantics = "unverified".into();
        base.controlled_compiler_invocation = "unverified".into();
        base.reasons = vec![format!(
            "analysis profile verified for the pinned compiler and SFC inventory, but effective project build semantics remain unverified: {MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR}"
        )];
    }

    base.evidence_fingerprint = evidence_fingerprint_payload(&base);
    if let Some(stored) = stored {
        // Stored documents are never authoritative; require an exact recomputed fingerprint match.
        if stored.evidence_fingerprint != base.evidence_fingerprint
            || stored.sfc_inventory != base.sfc_inventory
            || stored.configuration_digest != base.configuration_digest
            || stored.compiler_artifact_path != base.compiler_artifact_path
            || stored.status != base.status
            || stored.effective_project_semantics != base.effective_project_semantics
            || stored.controlled_compiler_invocation != base.controlled_compiler_invocation
            || stored.integration != base.integration
            || stored.compiler_driver_sha256 != base.compiler_driver_sha256
            || stored.compile_receipts != base.compile_receipts
            || stored.compiler_invocation != base.compiler_invocation
        {
            return Ok(skeleton(
                "unverified",
                "vue compiler evidence is stale or inconsistent with current project inputs",
            ));
        }
    }
    Ok(base)
}

fn apply_controlled_integration(
    root: &Path,
    compiler_artifact: &Path,
    stored: Option<&VueCompilerEvidence>,
    base: &mut VueCompilerEvidence,
) -> Result<Option<VueCompilerEvidence>> {
    let driver_path = root.join(pinned_driver_relative_path());
    if stored.is_some() {
        if !path_exists_as_regular_file(&driver_path) || !pinned_driver_matches(&driver_path) {
            return Ok(Some(skeleton(
                "unverified",
                "pinned Vue compiler driver is missing, modified, or not the Type Tune-owned integration driver",
            )));
        }
        match driver_digest(&driver_path) {
            Ok(digest) if digest == embedded_driver_digest() => {}
            Ok(_) => {
                return Ok(Some(skeleton(
                    "unverified",
                    "pinned Vue compiler driver digest does not match the Type Tune-owned integration driver",
                )));
            }
            Err(_) => {
                return Ok(Some(skeleton(
                    "unverified",
                    "pinned Vue compiler driver could not be read",
                )));
            }
        }
    }

    match compile_controlled_templates(root, compiler_artifact) {
        Ok(compilation) => {
            base.compiler_driver = compilation.driver_id.into();
            base.compiler_driver_sha256 = compilation.driver_sha256;
            base.compiler_driver_path = pinned_driver_relative_path();
            base.compiler_invocation = Some(compilation.invocation);
            base.compile_receipts = compilation.receipts;
            base.provenance = format!(
                "type-tune establish-vue-compiler-integration; pinned artifact; Type Tune-owned compiler driver; recorded compiler invocation; {CONTROLLED_INVOCATION_NOT_BUILD_CONSUMPTION}"
            );
            base.controlled_compiler_invocation = "verified".into();
            base.effective_project_semantics = "unverified".into();
            base.reasons = vec![format!(
                "controlled compiler invocation verified for inventoried SFC templates, but effective project build semantics remain unverified: {MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR}"
            )];
            Ok(None)
        }
        Err((status, reason)) => Ok(Some(skeleton(&status, &reason))),
    }
}

pub(super) fn skeleton(status: &str, reason: &str) -> VueCompilerEvidence {
    VueCompilerEvidence {
        schema_version: EVIDENCE_SCHEMA_VERSION,
        status: status.into(),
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
        provenance: "type-tune vue compiler evidence evaluation".into(),
        // Fail-closed results never claim verified effective semantics or a verified invocation.
        effective_project_semantics: "unverified".into(),
        controlled_compiler_invocation: "unverified".into(),
        compiler_artifact_path: pinned_compiler_relative_path(),
        configuration_digest: String::new(),
        sfc_inventory: Vec::new(),
        compiler_driver: String::new(),
        compiler_driver_sha256: String::new(),
        compiler_driver_path: String::new(),
        compiler_invocation: None,
        compile_receipts: Vec::new(),
        template_analysis: Vec::new(),
        evidence_fingerprint: String::new(),
        reasons: vec![reason.into()],
    }
}

fn evidence_fingerprint_payload(evidence: &VueCompilerEvidence) -> String {
    let mut inventory = String::new();
    for entry in &evidence.sfc_inventory {
        inventory.push_str(&entry.path);
        inventory.push('\n');
        inventory.push_str(&entry.sha256);
        inventory.push('\n');
    }
    let mut receipts = String::new();
    for receipt in &evidence.compile_receipts {
        receipts.push_str(&receipt.path);
        receipts.push('\n');
        receipts.push_str(&receipt.template_sha256);
        receipts.push('\n');
        receipts.push_str(&receipt.output_sha256);
        receipts.push('\n');
    }
    let invocation = evidence
        .compiler_invocation
        .as_ref()
        .map(invocation_payload)
        .unwrap_or_default();
    sha256(&format!(
        "type-tune.vue-compiler-evidence.v{EVIDENCE_SCHEMA_VERSION}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{invocation}\n{inventory}{receipts}",
        evidence.integration,
        evidence.compiler,
        evidence.version,
        evidence.artifact_sha256,
        evidence.profile,
        evidence.delimiters.join("\0"),
        evidence.mode,
        evidence.preprocessor,
        evidence.configuration_digest,
        evidence.effective_project_semantics,
        evidence.controlled_compiler_invocation,
        evidence.compiler_driver_sha256,
        evidence.compiler_driver_path,
    ))
}

fn invocation_payload(invocation: &VueCompilerInvocation) -> String {
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        invocation.mode,
        invocation.delimiters.join("\0"),
        invocation.expression_plugins.join(","),
        invocation.custom_node_transforms,
        invocation.custom_directive_transforms,
        invocation.preprocessor,
    )
}
