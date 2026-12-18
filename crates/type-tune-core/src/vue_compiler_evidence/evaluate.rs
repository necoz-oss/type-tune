//! Analysis-profile evaluation and persisted evidence validation.

use std::path::Path;

use super::{
    EVIDENCE_SCHEMA_VERSION, INTEGRATION_ID, MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR,
    VueCompilerEvidence,
    compiler::artifact_digest,
    inventory::{configuration_input_digest, find_forbidden_configuration, inventory_vue_sfcs},
    persist::{is_path_inside_root, path_exists_as_regular_file, project_relative},
    pinned_compiler_relative_path,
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
    evaluate_evidence(root, Some(compiler_artifact), None)
}

pub(super) fn evaluate_persisted_evidence(
    root: &Path,
    compiler_artifact: Option<&Path>,
    stored: &VueCompilerEvidence,
) -> Result<VueCompilerEvidence> {
    evaluate_evidence(root, compiler_artifact, Some(stored))
}

fn reject_unusable_stored_evidence(stored: &VueCompilerEvidence) -> Option<VueCompilerEvidence> {
    if stored.schema_version != EVIDENCE_SCHEMA_VERSION {
        return Some(skeleton(
            "unverified",
            "vue compiler evidence schema version is unsupported or missing",
        ));
    }
    if stored.integration != INTEGRATION_ID {
        return Some(skeleton(
            "unsupported",
            "vue compiler evidence integration identity is not the supported Type Tune profile",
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
    // Never honor a stored claim that effective project semantics are verified.
    if stored.effective_project_semantics == "verified" {
        return Some(skeleton(
            "unverified",
            "vue compiler evidence claims verified effective project semantics without a trusted build integration; Type Tune rejects that claim",
        ));
    }
    None
}

fn evaluate_evidence(
    root: &Path,
    compiler_artifact: Option<&Path>,
    stored: Option<&VueCompilerEvidence>,
) -> Result<VueCompilerEvidence> {
    let mut base = skeleton(
        "unverified",
        "effective Vue compiler evidence is incomplete",
    );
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
    // keep the probed analysis-profile semantics; a digest is integrity, not authorization of the
    // project's build entry.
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
    // Analysis profile verified; effective project build semantics remain unverified.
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
    base.integration = INTEGRATION_ID.into();
    base.provenance = "type-tune establish-vue-compiler-evidence; pinned artifact probe; rejected executable vite/vue/nuxt configuration; analysis profile only — effective project build semantics not observed".into();
    base.effective_project_semantics = "unverified".into();
    base.compiler_artifact_path = compiler_artifact_path;
    base.configuration_digest = configuration_digest;
    base.sfc_inventory = inventory;
    base.reasons = vec![format!(
        "analysis profile verified for the pinned compiler and SFC inventory, but effective project build semantics remain unverified: {MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR}"
    )];
    base.evidence_fingerprint = evidence_fingerprint_payload(&base);
    if let Some(stored) = stored {
        // Stored documents are never authoritative; require an exact recomputed fingerprint match.
        // Stored effectiveProjectSemantics:"verified" was already rejected above.
        if stored.evidence_fingerprint != base.evidence_fingerprint
            || stored.sfc_inventory != base.sfc_inventory
            || stored.configuration_digest != base.configuration_digest
            || stored.compiler_artifact_path != base.compiler_artifact_path
            || stored.status != base.status
            || stored.effective_project_semantics != base.effective_project_semantics
        {
            return Ok(skeleton(
                "unverified",
                "vue compiler evidence is stale or inconsistent with current project inputs",
            ));
        }
    }
    Ok(base)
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
        // Effective project build semantics are never independently established in this milestone.
        effective_project_semantics: "unverified".into(),
        compiler_artifact_path: pinned_compiler_relative_path(),
        configuration_digest: String::new(),
        sfc_inventory: Vec::new(),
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
    sha256(&format!(
        "type-tune.vue-compiler-evidence.v{EVIDENCE_SCHEMA_VERSION}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{inventory}",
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
    ))
}
