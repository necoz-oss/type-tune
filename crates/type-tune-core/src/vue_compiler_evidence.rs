//! Vue compiler evidence for a narrowly supported Type Tune analysis profile and a controlled
//! compiler integration.
//!
//! Distinct claims are tracked and must not be conflated:
//!
//! 1. **Verified compiler artifact** — pinned `@vue/compiler-dom` bytes match the controlled probe.
//! 2. **Verified Type Tune analysis profile** — artifact, default delimiters, SFC inventory, and
//!    absence of executable Vite/Vue CLI/Nuxt configuration under the project root.
//! 3. **Verified controlled compiler invocation** — Type Tune compiled inventoried SFC templates
//!    with recorded options through a Type Tune-owned driver and later replayed that invocation.
//! 4. **Verified effective project build semantics** — proof that the project's actual build
//!    consumes those compilation results.
//! 5. **Verified template dependency completeness** — proof that templates introduce no untracked
//!    type dependencies. This remains Issue #52.
//!
//! This module can establish (1) and (2) with [`establish_vue_compiler_evidence`]. That path never
//! sets `effectiveProjectSemantics` to `verified`. Absence of `vite.config.*` / `vue.config.*` /
//! `nuxt.config.*`, a pinned artifact, and a Type Tune-authored JSON document are insufficient to
//! prove effective build semantics.
//!
//! [`establish_vue_compiler_integration`] can establish (3) for the Type Tune-controlled compiler
//! integration. It compiles inventoried SFC templates, pins the compiler and driver, and binds
//! receipts to the same input snapshot. That invocation does **not** prove (4): Type Tune does not
//! observe or control the project's build entry, and compilation receipts are not consumed by a
//! supported project build. `effectiveProjectSemantics` therefore remains `unverified`, and
//! `vueEvidenceFingerprint` is not authorized from controlled invocation alone.
//!
//! Trust assumptions: the Type Tune binary, the operating system, and Node.js on PATH during
//! establishment and during validation of the controlled integration. Project configuration,
//! plugins, and user-authored evidence claims are untrusted. Compiler-reference and package-name
//! checks are conservative rejection heuristics; their absence is not positive proof of build
//! behavior.
//!
//! Filesystem writes under `.type-tune/` reject destination symlinks and path escapes, stage through
//! temporary files created with `create_new`, and replace with `rename`. That is best-effort atomic
//! replacement for a single file; it is not a claim of complete TOCTOU race resistance. On failure
//! mid-install, validation fail-closes rather than treating partial output as verified evidence.

mod compiler;
mod evaluate;
mod integration;
mod inventory;
mod persist;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use std::path::Path;

use serde::{Deserialize, Serialize};

use evaluate::{evaluate_new_evidence, evaluate_persisted_evidence, skeleton};
use inventory::{find_forbidden_configuration, inventory_vue_sfcs};
use persist::{
    canonicalize_root, install_controlled_driver, install_pinned_compiler,
    path_exists_as_regular_file, prepare_evidence_directory, read_evidence_document,
    write_evidence_document,
};

use crate::{
    Result,
    model::{ANALYSIS_LIMITATION_UNRESOLVED_VUE, AnalysisLimitation},
    vue_compiler_profile::verify_vue_compiler_profile,
};

/// Directory under the project root that holds Type Tune-authored Vue evidence.
pub const EVIDENCE_DIR: &str = ".type-tune";
/// Evidence document written by [`establish_vue_compiler_evidence`] or
/// [`establish_vue_compiler_integration`].
pub const EVIDENCE_FILE: &str = "vue-compiler-evidence.json";
/// Pinned compiler copy stored beside the evidence document.
pub const PINNED_COMPILER_FILE: &str = "compiler-dom.global.prod.js";
/// Type Tune-owned compiler driver stored beside the evidence document.
pub const CONTROLLED_DRIVER_FILE: &str = "vue-controlled-compiler.mjs";
/// Trusted integration identity for the supported Vue 3 analysis profile.
pub const INTEGRATION_ID: &str = "type-tune-vue-verified-profile-v1";
/// Trusted integration identity for Type Tune-controlled Vue template compilation.
pub const CONTROLLED_COMPILER_INTEGRATION_ID: &str = "type-tune-vue-controlled-compiler-v1";
/// Evidence schema version.
pub const EVIDENCE_SCHEMA_VERSION: u32 = 3;

/// Documented missing trust anchor for effective project build semantics.
pub const MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR: &str = "Type Tune does not control or observe the project's build entry point, and a verified controlled compiler invocation does not prove that the project's actual build consumes those compilation results";
/// Documented remaining blocker after a verified controlled compiler invocation.
pub const CONTROLLED_INVOCATION_NOT_BUILD_CONSUMPTION: &str = "controlled compiler receipts record a Type Tune invocation; they do not establish that any project build path consumed that output";

const FORBIDDEN_CONFIG_PREFIXES: [&str; 3] = ["vite.config.", "vue.config.", "nuxt.config."];
const FORBIDDEN_DIR_NAMES: [&str; 2] = [".nuxt", ".output"];

/// Outcome of establishing or revalidating Vue compiler evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VueCompilerEvidence {
    /// Evidence document schema version.
    pub schema_version: u32,
    /// Analysis profile status: `verified`, `unsupported`, or `unverified`.
    pub status: String,
    /// Pinned compiler identity.
    pub compiler: String,
    /// Version associated with the pinned artifact digest.
    pub version: String,
    /// SHA-256 of the pinned compiler artifact.
    pub artifact_sha256: String,
    /// Supported analysis profile identifier.
    pub profile: String,
    /// Effective template delimiters for the supported profile.
    pub delimiters: [String; 2],
    /// Expression plugins required by the profile.
    pub expression_plugins: Vec<String>,
    /// Compiler output mode required by the profile.
    pub mode: String,
    /// Whether custom node or directive transforms are present.
    pub custom_transforms: bool,
    /// Template preprocessing language; only `none` is supported.
    pub preprocessor: String,
    /// Trusted integration identity.
    pub integration: String,
    /// Provenance describing how the evidence was produced.
    pub provenance: String,
    /// Effective project build semantics: never inferred from profile or invocation verification.
    pub effective_project_semantics: String,
    /// Controlled compiler invocation: `verified` only after Type Tune compiled inventoried
    /// templates with recorded options. This is not effective project build semantics.
    #[serde(default)]
    pub controlled_compiler_invocation: String,
    /// Project-relative path of the pinned compiler copy.
    pub compiler_artifact_path: String,
    /// Deterministic digest of configuration inputs that affect compilation.
    pub configuration_digest: String,
    /// Sorted project-relative Vue SFC paths and content digests.
    pub sfc_inventory: Vec<VueSfcDigest>,
    /// Type Tune-owned compiler driver identity; empty when only the analysis profile ran.
    #[serde(default)]
    pub compiler_driver: String,
    /// SHA-256 of the Type Tune-owned compiler driver; empty when only the analysis profile ran.
    #[serde(default)]
    pub compiler_driver_sha256: String,
    /// Project-relative path of the pinned compiler driver copy.
    #[serde(default)]
    pub compiler_driver_path: String,
    /// Options recorded from the controlled compiler invocation.
    #[serde(default)]
    pub compiler_invocation: Option<VueCompilerInvocation>,
    /// Per-SFC compilation receipts bound to current template bytes.
    #[serde(default)]
    pub compile_receipts: Vec<VueCompileReceipt>,
    /// Digest binding compiler, options, inventory, invocation, and configuration inputs.
    pub evidence_fingerprint: String,
    /// Deterministic reasons for the current status.
    pub reasons: Vec<String>,
}

/// Options actually passed to the controlled Vue compiler invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VueCompilerInvocation {
    /// Compiler output mode.
    pub mode: String,
    /// Interpolation delimiters passed to the compiler.
    pub delimiters: [String; 2],
    /// Expression plugins passed to the compiler.
    pub expression_plugins: Vec<String>,
    /// Whether custom node transforms were installed.
    pub custom_node_transforms: bool,
    /// Whether custom directive transforms were installed.
    pub custom_directive_transforms: bool,
    /// Template preprocessing language; only `none` is supported.
    pub preprocessor: String,
}

/// One SFC compiled by the controlled integration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VueCompileReceipt {
    /// Normalized project-relative POSIX path.
    pub path: String,
    /// SHA-256 of the extracted template source.
    pub template_sha256: String,
    /// SHA-256 of the compiler output for that template.
    pub output_sha256: String,
}

/// One Vue SFC covered by compiler evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VueSfcDigest {
    /// Normalized project-relative POSIX path.
    pub path: String,
    /// SHA-256 of the file bytes.
    pub sha256: String,
}

/// Project-relative location of the evidence document.
#[must_use]
pub fn evidence_relative_path() -> String {
    format!("{EVIDENCE_DIR}/{EVIDENCE_FILE}")
}

/// Project-relative location of the pinned compiler copy.
#[must_use]
pub fn pinned_compiler_relative_path() -> String {
    format!("{EVIDENCE_DIR}/{PINNED_COMPILER_FILE}")
}

/// Project-relative location of the pinned controlled compiler driver.
#[must_use]
pub fn pinned_driver_relative_path() -> String {
    format!("{EVIDENCE_DIR}/{CONTROLLED_DRIVER_FILE}")
}

/// Returns whether `name` is a forbidden executable framework configuration file.
#[must_use]
pub fn is_forbidden_config_name(name: &str) -> bool {
    FORBIDDEN_CONFIG_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || FORBIDDEN_DIR_NAMES.contains(&name)
}

/// Establish Type Tune-authored analysis-profile evidence for the supported Vue compiler.
///
/// Copies the verified compiler artifact under `.type-tune/`, inventories Vue SFCs, and rejects
/// projects that contain executable Vite, Vue CLI, or Nuxt configuration. Successful establishment
/// marks the analysis profile `verified` but leaves `effectiveProjectSemantics` `unverified`.
///
/// # Errors
///
/// Returns an error when the project root cannot be resolved, destination paths are unsafe, or
/// evidence cannot be written after a verified profile establishment.
pub fn establish_vue_compiler_evidence(
    project_root: &Path,
    compiler_artifact: &Path,
) -> Result<VueCompilerEvidence> {
    let root = canonicalize_root(project_root)?;
    let profile = verify_vue_compiler_profile(compiler_artifact);
    if profile.status != "verified" {
        return Ok(skeleton(
            profile.status,
            profile
                .reasons
                .first()
                .copied()
                .unwrap_or("compiler artifact could not be verified"),
        ));
    }
    if let Some(forbidden) = find_forbidden_configuration(&root)? {
        return Ok(skeleton(
            "unsupported",
            &format!(
                "project contains executable framework configuration {forbidden} that can change Vue template semantics; Type Tune does not execute it"
            ),
        ));
    }
    match inventory_vue_sfcs(&root) {
        Ok(inventory) if !inventory.is_empty() => {}
        Ok(_) => {
            return Ok(skeleton(
                "unverified",
                "project contains no Vue single-file components to bind to compiler evidence",
            ));
        }
        Err(reason) => return Ok(skeleton("unverified", &reason)),
    }

    let evidence_dir = prepare_evidence_directory(&root)?;
    let pinned = evidence_dir.join(PINNED_COMPILER_FILE);
    install_pinned_compiler(&root, compiler_artifact, &pinned)?;

    // Recompute against the pinned in-project copy so later validation never loads an external path.
    let evidence = evaluate_new_evidence(&root, &pinned)?;
    if evidence.status != "verified" {
        return Ok(evidence);
    }
    write_evidence_document(&root, &evidence)?;
    Ok(evidence)
}

/// Establish evidence for the Type Tune-controlled Vue compiler integration.
///
/// After the analysis profile checks succeed, Type Tune pins its compiler driver, compiles every
/// inventoried SFC template with recorded options, and writes receipts bound to current inputs.
/// A successful invocation sets `controlledCompilerInvocation` to `verified`.
/// `effectiveProjectSemantics` remains `unverified` because Type Tune does not observe the
/// project's build consuming those compilation results.
///
/// # Errors
///
/// Returns an error when the project root cannot be resolved, destination paths are unsafe, or
/// evidence cannot be written after a verified integration establishment.
pub fn establish_vue_compiler_integration(
    project_root: &Path,
    compiler_artifact: &Path,
) -> Result<VueCompilerEvidence> {
    let root = canonicalize_root(project_root)?;
    let profile = verify_vue_compiler_profile(compiler_artifact);
    if profile.status != "verified" {
        return Ok(skeleton(
            profile.status,
            profile
                .reasons
                .first()
                .copied()
                .unwrap_or("compiler artifact could not be verified"),
        ));
    }
    if let Some(forbidden) = find_forbidden_configuration(&root)? {
        return Ok(skeleton(
            "unsupported",
            &format!(
                "project contains executable framework configuration {forbidden} that can change Vue template semantics; Type Tune does not execute it"
            ),
        ));
    }
    match inventory_vue_sfcs(&root) {
        Ok(inventory) if !inventory.is_empty() => {}
        Ok(_) => {
            return Ok(skeleton(
                "unverified",
                "project contains no Vue single-file components to bind to compiler evidence",
            ));
        }
        Err(reason) => return Ok(skeleton("unverified", &reason)),
    }

    let evidence_dir = prepare_evidence_directory(&root)?;
    let pinned = evidence_dir.join(PINNED_COMPILER_FILE);
    install_pinned_compiler(&root, compiler_artifact, &pinned)?;
    let driver = evidence_dir.join(CONTROLLED_DRIVER_FILE);
    install_controlled_driver(&root, &driver)?;

    let evidence = evaluate::evaluate_new_integration(&root, &pinned)?;
    if evidence.status != "verified" || evidence.controlled_compiler_invocation != "verified" {
        return Ok(evidence);
    }
    write_evidence_document(&root, &evidence)?;
    Ok(evidence)
}

/// Revalidate previously established and persisted evidence for `project_root`.
///
/// Validation never establishes new evidence, never treats a pinned compiler artifact as sufficient
/// on its own, and never creates or rewrites evidence documents. Missing persisted evidence is
/// always `unverified`, even when a valid pinned compiler copy is present.
///
/// # Errors
///
/// Returns an error when the project root cannot be resolved.
pub fn validate_vue_compiler_evidence(project_root: &Path) -> Result<VueCompilerEvidence> {
    let root = canonicalize_root(project_root)?;
    let evidence_path = root.join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    if !path_exists_as_regular_file(&evidence_path) {
        return Ok(skeleton(
            "unverified",
            "Type Tune Vue compiler evidence is missing; run type-tune establish-vue-compiler-evidence",
        ));
    }
    let stored = match read_evidence_document(&root) {
        Ok(document) => document,
        Err(_) => {
            return Ok(skeleton(
                "unverified",
                "vue compiler evidence document is missing, malformed, or unreadable",
            ));
        }
    };
    let pinned = root.join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE);
    let compiler = path_exists_as_regular_file(&pinned).then_some(pinned.as_path());
    evaluate_persisted_evidence(&root, compiler, &stored)
}

/// Returns the evidence fingerprint only when effective project semantics are independently verified.
///
/// Profile verification alone is never sufficient.
#[must_use]
pub fn verified_evidence_fingerprint(evidence: &VueCompilerEvidence) -> Option<&str> {
    (evidence.status == "verified"
        && evidence.effective_project_semantics == "verified"
        && !evidence.evidence_fingerprint.is_empty())
    .then_some(evidence.evidence_fingerprint.as_str())
}

/// Builds an `unresolvedVueSfc` limitation describing missing or incompatible evidence.
#[must_use]
pub fn evidence_limitation(
    anchor_path: &str,
    evidence: &VueCompilerEvidence,
) -> AnalysisLimitation {
    let detail = evidence
        .reasons
        .first()
        .map(String::as_str)
        .unwrap_or("effective Vue compiler semantics could not be established");
    AnalysisLimitation {
        path: anchor_path.to_owned(),
        reason: ANALYSIS_LIMITATION_UNRESOLVED_VUE.to_owned(),
        message: format!(
            "{anchor_path} could not be analyzed: {detail}. Effective Vue compiler semantics are {}; Type Tune does not assume default delimiters or project-declared compiler options. Establish a verified analysis profile with `type-tune establish-vue-compiler-evidence`, or record a controlled compiler invocation with `type-tune establish-vue-compiler-integration`. A verified controlled invocation still does not prove effective project build semantics or template dependency completeness. Exclude Vue components and regenerate the plan when evidence cannot be established. Missing trust anchor: {MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR}.",
            evidence.effective_project_semantics
        ),
    }
}
