//! Vue compiler evidence for a narrowly supported Type Tune analysis profile.
//!
//! Three distinct claims are tracked and must not be conflated:
//!
//! 1. **Verified compiler artifact** — pinned `@vue/compiler-dom` bytes match the controlled probe.
//! 2. **Verified Type Tune analysis profile** — artifact, default delimiters, SFC inventory, and
//!    absence of executable Vite/Vue CLI/Nuxt configuration under the project root.
//! 3. **Verified effective project compiler semantics** — proof of which compiler and options the
//!    project's real build entry actually uses.
//!
//! This module can establish (1) and (2). It does **not** establish (3): Type Tune neither controls
//! nor authoritatively observes the project's build. Absence of `vite.config.*` / `vue.config.*` /
//! `nuxt.config.*`, a pinned artifact, and a Type Tune-authored JSON document are insufficient to
//! prove effective build semantics (a project may call `@vue/compiler-dom` directly with custom
//! delimiters). Until a trusted build integration exists, `effectiveProjectSemantics` stays
//! `unverified` and profile verification alone does not authorize template completeness.
//!
//! Trust assumptions: the Type Tune binary, the operating system, and Node.js on PATH during
//! establishment. Project configuration, plugins, and user-authored evidence claims are untrusted.
//!
//! Filesystem writes under `.type-tune/` reject destination symlinks and path escapes, stage through
//! temporary files created with `create_new`, and replace with `rename`. That is best-effort atomic
//! replacement for a single file; it is not a claim of complete TOCTOU race resistance. On failure
//! mid-install, validation fail-closes rather than treating partial output as verified evidence.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Result, TypeTuneError,
    hash::sha256,
    model::{ANALYSIS_LIMITATION_UNRESOLVED_VUE, AnalysisLimitation},
    path::normalize_project_path,
    source::is_vue_sfc_path,
    vue_compiler_profile::{
        ARTIFACT_HASH, COMPILER_IDENTITY, COMPILER_VERSION, PROFILE_DELIMITERS, PROFILE_ID,
        verify_vue_compiler_profile,
    },
};

/// Directory under the project root that holds Type Tune-authored Vue evidence.
pub const EVIDENCE_DIR: &str = ".type-tune";
/// Evidence document written only by [`establish_vue_compiler_evidence`].
pub const EVIDENCE_FILE: &str = "vue-compiler-evidence.json";
/// Pinned compiler copy stored beside the evidence document.
pub const PINNED_COMPILER_FILE: &str = "compiler-dom.global.prod.js";
/// Trusted integration identity for the supported Vue 3 analysis profile.
pub const INTEGRATION_ID: &str = "type-tune-vue-verified-profile-v1";
/// Evidence schema version.
pub const EVIDENCE_SCHEMA_VERSION: u32 = 1;

/// Documented missing trust anchor for effective project build semantics.
pub const MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR: &str = "Type Tune does not control or observe the project's build entry point; a pinned compiler artifact, Type Tune-authored evidence JSON, and the absence of vite.config.*/vue.config.*/nuxt.config.* do not prove which compiler or options the project's actual build invokes";

const FORBIDDEN_CONFIG_PREFIXES: [&str; 3] = ["vite.config.", "vue.config.", "nuxt.config."];
const FORBIDDEN_DIR_NAMES: [&str; 2] = [".nuxt", ".output"];
const MAX_SFC_BYTES: u64 = 2_000_000;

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
    /// Effective project build semantics: never inferred from profile verification alone.
    pub effective_project_semantics: String,
    /// Project-relative path of the pinned compiler copy.
    pub compiler_artifact_path: String,
    /// Deterministic digest of configuration inputs that affect compilation.
    pub configuration_digest: String,
    /// Sorted project-relative Vue SFC paths and content digests.
    pub sfc_inventory: Vec<VueSfcDigest>,
    /// Digest binding compiler, options, inventory, and configuration inputs.
    pub evidence_fingerprint: String,
    /// Deterministic reasons for the current status.
    pub reasons: Vec<String>,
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
            "{anchor_path} could not be analyzed: {detail}. Effective Vue compiler semantics are {}; Type Tune does not assume default delimiters or project-declared compiler options. Establish evidence with `type-tune establish-vue-compiler-evidence` when a trusted build integration can prove effective semantics, or exclude Vue components and regenerate the plan. Missing trust anchor: {MISSING_EFFECTIVE_SEMANTICS_TRUST_ANCHOR}.",
            evidence.effective_project_semantics
        ),
    }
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

fn canonicalize_root(project_root: &Path) -> Result<PathBuf> {
    fs::canonicalize(project_root).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve project root {}: {error}",
            project_root.display()
        ))
    })
}

fn evaluate_new_evidence(root: &Path, compiler_artifact: &Path) -> Result<VueCompilerEvidence> {
    evaluate_evidence(root, Some(compiler_artifact), None)
}

fn evaluate_persisted_evidence(
    root: &Path,
    compiler_artifact: Option<&Path>,
    stored: &VueCompilerEvidence,
) -> Result<VueCompilerEvidence> {
    evaluate_evidence(root, compiler_artifact, Some(stored))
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

fn skeleton(status: &str, reason: &str) -> VueCompilerEvidence {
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

fn configuration_input_digest(root: &Path) -> Result<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read project root {}: {error}",
            root.display()
        ))
    })? {
        let entry = entry.map_err(|error| {
            TypeTuneError::new(format!("Could not read project root entry: {error}"))
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_forbidden_config_name(&name) {
            names.push(format!("present:{name}"));
        }
    }
    // Record the supported absence set so adding a config file changes the digest.
    for prefix in FORBIDDEN_CONFIG_PREFIXES {
        names.push(format!("absent-prefix:{prefix}"));
    }
    for name in FORBIDDEN_DIR_NAMES {
        names.push(format!("absent-dir:{name}"));
    }
    names.sort();
    names.dedup();
    Ok(sha256(&names.join("\n")))
}

fn find_forbidden_configuration(root: &Path) -> Result<Option<String>> {
    for entry in fs::read_dir(root).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read project root {}: {error}",
            root.display()
        ))
    })? {
        let entry = entry.map_err(|error| {
            TypeTuneError::new(format!("Could not read project root entry: {error}"))
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_forbidden_config_name(&name) {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

fn inventory_vue_sfcs(root: &Path) -> std::result::Result<Vec<VueSfcDigest>, String> {
    let mut inventory = BTreeMap::new();
    collect_vue_sfcs(root, root, &mut inventory)?;
    Ok(inventory.into_values().collect())
}

fn collect_vue_sfcs(
    root: &Path,
    directory: &Path,
    inventory: &mut BTreeMap<String, VueSfcDigest>,
) -> std::result::Result<(), String> {
    let entries = fs::read_dir(directory).map_err(|error| {
        format!(
            "could not read directory {} while inventorying Vue SFCs: {error}",
            directory.display()
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("could not read directory entry: {error}"))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // Skip dependency and VCS trees before symlink checks so a linked node_modules is ignored
        // without following it or treating it as a project Vue source.
        if name == "node_modules" || name == ".git" || name == EVIDENCE_DIR || name.starts_with('.')
        {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("could not stat {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "refusing symlink while inventorying Vue sources: {}",
                path.display()
            ));
        }
        if metadata.is_dir() {
            collect_vue_sfcs(root, &path, inventory)?;
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        let relative = project_relative(root, &path).map_err(|error| error.to_string())?;
        if !is_vue_sfc_path(&relative) {
            continue;
        }
        let digest = hash_file_limited(&path).map_err(|error| error.to_string())?;
        inventory.insert(
            relative.clone(),
            VueSfcDigest {
                path: relative,
                sha256: digest,
            },
        );
    }
    Ok(())
}

fn hash_file_limited(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|error| {
        TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_SFC_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
        })?;
    if bytes.len() as u64 > MAX_SFC_BYTES {
        return Err(TypeTuneError::new(format!(
            "Vue SFC {} exceeds the evidence size limit",
            path.display()
        )));
    }
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn artifact_digest(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|error| {
        TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
    })?;
    let mut bytes = Vec::new();
    file.take(100_001)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            TypeTuneError::new(format!("Could not read {}: {error}", path.display()))
        })?;
    if bytes.len() > 100_000 {
        return Err(TypeTuneError::new(format!(
            "Vue compiler artifact {} exceeds the evidence size limit",
            path.display()
        )));
    }
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

fn project_relative(root: &Path, path: &Path) -> Result<String> {
    let canonical = fs::canonicalize(path).map_err(|error| {
        TypeTuneError::new(format!("Could not resolve {}: {error}", path.display()))
    })?;
    let relative = canonical.strip_prefix(root).map_err(|_| {
        TypeTuneError::new(format!(
            "Path {} escapes project root {}",
            path.display(),
            root.display()
        ))
    })?;
    normalize_project_path(&relative.to_string_lossy().replace('\\', "/"))
}

fn is_path_inside_root(root: &Path, path: &Path) -> Result<bool> {
    let canonical = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) => return Ok(false),
    };
    Ok(canonical.starts_with(root))
}

fn path_exists_as_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

fn prepare_evidence_directory(root: &Path) -> Result<PathBuf> {
    let evidence_dir = root.join(EVIDENCE_DIR);
    match fs::symlink_metadata(&evidence_dir) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(TypeTuneError::new(format!(
                "Refusing to write Vue compiler evidence through symlink {}",
                evidence_dir.display()
            )));
        }
        Ok(metadata) if metadata.is_file() => {
            return Err(TypeTuneError::new(format!(
                "Refusing to use {} as evidence directory: path exists as a regular file",
                evidence_dir.display()
            )));
        }
        Ok(metadata) if metadata.is_dir() => {
            let canonical = fs::canonicalize(&evidence_dir).map_err(|error| {
                TypeTuneError::new(format!(
                    "Could not resolve evidence directory {}: {error}",
                    evidence_dir.display()
                ))
            })?;
            if !canonical.starts_with(root) {
                return Err(TypeTuneError::new(format!(
                    "Evidence directory {} escapes project root {}",
                    evidence_dir.display(),
                    root.display()
                )));
            }
            return Ok(canonical);
        }
        Ok(_) => {
            return Err(TypeTuneError::new(format!(
                "Refusing to use {} as evidence directory: unsupported file type",
                evidence_dir.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(TypeTuneError::new(format!(
                "Could not inspect {}: {error}",
                evidence_dir.display()
            )));
        }
    }

    fs::create_dir(&evidence_dir).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not create {}: {error}",
            evidence_dir.display()
        ))
    })?;
    let metadata = fs::symlink_metadata(&evidence_dir).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not revalidate {}: {error}",
            evidence_dir.display()
        ))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        let _ = fs::remove_dir(&evidence_dir);
        return Err(TypeTuneError::new(format!(
            "Evidence directory {} was replaced by an unsafe path during creation",
            evidence_dir.display()
        )));
    }
    let canonical = fs::canonicalize(&evidence_dir).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve evidence directory {}: {error}",
            evidence_dir.display()
        ))
    })?;
    if !canonical.starts_with(root) {
        let _ = fs::remove_dir(&evidence_dir);
        return Err(TypeTuneError::new(format!(
            "Evidence directory {} escapes project root {}",
            evidence_dir.display(),
            root.display()
        )));
    }
    Ok(canonical)
}

fn install_pinned_compiler(root: &Path, source: &Path, destination: &Path) -> Result<()> {
    reject_unsafe_destination(root, destination, "pinned Vue compiler artifact")?;
    let source_canonical = fs::canonicalize(source).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve compiler artifact {}: {error}",
            source.display()
        ))
    })?;
    if let Ok(dest_canonical) = fs::canonicalize(destination)
        && dest_canonical == source_canonical
    {
        // Source already is the pinned destination with verified bytes.
        return Ok(());
    }
    let bytes = fs::read(source).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read compiler artifact {}: {error}",
            source.display()
        ))
    })?;
    if format!("{:x}", Sha256::digest(&bytes)) != ARTIFACT_HASH {
        return Err(TypeTuneError::new(
            "Compiler artifact digest changed before it could be pinned under .type-tune",
        ));
    }
    atomic_replace_file(root, destination, &bytes, "pinned Vue compiler artifact")
}

fn reject_unsafe_destination(root: &Path, destination: &Path, label: &str) -> Result<()> {
    let parent = destination.parent().ok_or_else(|| {
        TypeTuneError::new(format!(
            "Could not determine parent for {label} {}",
            destination.display()
        ))
    })?;
    let parent_canonical = fs::canonicalize(parent).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve parent of {label} {}: {error}",
            destination.display()
        ))
    })?;
    if !parent_canonical.starts_with(root) {
        return Err(TypeTuneError::new(format!(
            "Refusing to write {label} outside project root: {}",
            destination.display()
        )));
    }
    match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(TypeTuneError::new(format!(
            "Refusing to write {label} through symlink {}",
            destination.display()
        ))),
        Ok(metadata) if metadata.is_dir() => Err(TypeTuneError::new(format!(
            "Refusing to write {label} over directory {}",
            destination.display()
        ))),
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(TypeTuneError::new(format!(
            "Refusing to write {label} over unsupported file type {}",
            destination.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Broken symlinks often report NotFound on some platforms via metadata; check read_link.
            if fs::read_link(destination).is_ok() {
                return Err(TypeTuneError::new(format!(
                    "Refusing to write {label} through broken symlink {}",
                    destination.display()
                )));
            }
            Ok(())
        }
        Err(error) => Err(TypeTuneError::new(format!(
            "Could not inspect {label} {}: {error}",
            destination.display()
        ))),
    }
}

fn atomic_replace_file(root: &Path, destination: &Path, bytes: &[u8], label: &str) -> Result<()> {
    reject_unsafe_destination(root, destination, label)?;
    let parent = destination.parent().expect("destination has parent");
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| TypeTuneError::new(format!("Could not read system clock: {error}")))?
        .as_nanos();
    let mut temporary = None;
    for attempt in 0..16 {
        let candidate = parent.join(format!(
            ".{}.{}-{attempt}.tmp",
            destination
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("evidence"),
            nonce
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&candidate);
                    return Err(TypeTuneError::new(format!(
                        "Could not stage {label}: {error}"
                    )));
                }
                temporary = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(TypeTuneError::new(format!(
                    "Could not create temporary file for {label}: {error}"
                )));
            }
        }
    }
    let temporary = temporary.ok_or_else(|| {
        TypeTuneError::new(format!(
            "Could not allocate a temporary file for {label} under {}",
            parent.display()
        ))
    })?;

    // Re-validate destination identity immediately before replacing.
    if let Err(error) = reject_unsafe_destination(root, destination, label) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    let replace = || {
        #[cfg(windows)]
        {
            if destination.exists() {
                fs::remove_file(destination)?;
            }
        }
        fs::rename(&temporary, destination)
    };
    if let Err(error) = replace() {
        let _ = fs::remove_file(&temporary);
        return Err(TypeTuneError::new(format!(
            "Could not install {label} at {}: {error}",
            destination.display()
        )));
    }
    // Confirm we did not land on a symlink alias.
    let metadata = fs::symlink_metadata(destination).map_err(|error| {
        TypeTuneError::new(format!("Could not revalidate installed {label}: {error}"))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        let _ = fs::remove_file(destination);
        return Err(TypeTuneError::new(format!(
            "Installed {label} at {} is not a regular file",
            destination.display()
        )));
    }
    let canonical = fs::canonicalize(destination).map_err(|error| {
        TypeTuneError::new(format!("Could not resolve installed {label}: {error}"))
    })?;
    if !canonical.starts_with(root) {
        let _ = fs::remove_file(destination);
        return Err(TypeTuneError::new(format!(
            "Installed {label} escapes project root"
        )));
    }
    Ok(())
}

fn read_evidence_document(root: &Path) -> Result<VueCompilerEvidence> {
    let path = root.join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    if !path_exists_as_regular_file(&path) {
        return Err(TypeTuneError::new(format!(
            "Vue compiler evidence {} is missing or not a regular file",
            path.display()
        )));
    }
    let text = fs::read_to_string(&path).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not read Vue compiler evidence {}: {error}",
            path.display()
        ))
    })?;
    serde_json::from_str(&text).map_err(|error| {
        TypeTuneError::new(format!(
            "Malformed Vue compiler evidence {}: {error}",
            path.display()
        ))
    })
}

fn write_evidence_document(root: &Path, evidence: &VueCompilerEvidence) -> Result<()> {
    let path = root.join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    let text = serde_json::to_string_pretty(evidence).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not serialize Vue compiler evidence: {error}"
        ))
    })?;
    atomic_replace_file(
        root,
        &path,
        format!("{text}\n").as_bytes(),
        "Vue compiler evidence document",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned_compiler() -> PathBuf {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repository root");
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
            "{}",
            String::from_utf8_lossy(&resolve.stderr)
        );
        PathBuf::from(String::from_utf8(resolve.stdout).unwrap().trim())
    }

    fn write_vue_project(root: &Path) {
        fs::write(root.join("Card.vue"), "<template><p v-pre>x</p></template>").unwrap();
    }

    fn snapshot_project(root: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let metadata = fs::symlink_metadata(&path).unwrap();
                if metadata.is_dir() {
                    walk(root, &path, files);
                } else if metadata.is_file() {
                    files.insert(relative, fs::read(&path).unwrap());
                }
            }
        }
        walk(root, root, &mut files);
        files
    }

    fn assert_fail_closed(evidence: &VueCompilerEvidence, status: &str) {
        assert_eq!(evidence.status, status, "{:?}", evidence.reasons);
        assert_eq!(evidence.effective_project_semantics, "unverified");
        assert!(verified_evidence_fingerprint(evidence).is_none());
    }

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
        let establish_unsupported =
            establish_vue_compiler_evidence(root.path(), &artifact).unwrap();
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
                compiler_artifact_path: pinned_compiler_relative_path(),
                configuration_digest: "abc".into(),
                sfc_inventory: Vec::new(),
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
}
