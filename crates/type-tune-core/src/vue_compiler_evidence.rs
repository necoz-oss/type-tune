//! Effective Vue compiler evidence for a narrowly supported project integration.
//!
//! A verified pinned compiler artifact (see [`crate::vue_compiler_profile`]) is necessary but not
//! sufficient. This module establishes whether a project may be analyzed under that profile by a
//! Type Tune-authored evidence document that:
//!
//! - re-verifies the pinned compiler bytes on every check
//! - inventories project Vue SFCs with path and symlink checks
//! - rejects executable Vite, Vue CLI, and Nuxt configuration that could change template semantics
//! - never treats a user-authored JSON claim as proof by itself
//!
//! Trust assumptions: the Type Tune binary, the operating system, and Node.js on PATH. The
//! evidence digest is an integrity check over Type Tune-controlled inputs; it is not an
//! authorization token and does not prove a separate production bundler was unused.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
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
/// Trusted integration identity for the supported Vue 3 profile.
pub const INTEGRATION_ID: &str = "type-tune-vue-verified-profile-v1";
/// Evidence schema version.
pub const EVIDENCE_SCHEMA_VERSION: u32 = 1;

const FORBIDDEN_CONFIG_PREFIXES: [&str; 3] = ["vite.config.", "vue.config.", "nuxt.config."];
const FORBIDDEN_DIR_NAMES: [&str; 2] = [".nuxt", ".output"];
const MAX_SFC_BYTES: u64 = 2_000_000;

/// Outcome of establishing or revalidating effective Vue compiler semantics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VueCompilerEvidence {
    /// Evidence document schema version.
    pub schema_version: u32,
    /// `verified`, `unsupported`, or `unverified`.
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
    /// `verified`, `unsupported`, or `unverified` for effective project semantics.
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

/// Establish Type Tune-authored evidence for the supported Vue compiler profile.
///
/// Copies the verified compiler artifact under `.type-tune/`, inventories Vue SFCs, and rejects
/// projects that contain executable Vite, Vue CLI, or Nuxt configuration.
///
/// # Errors
///
/// Returns an error when the project root cannot be resolved or evidence cannot be written after a
/// verified establishment.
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
    let evidence_dir = root.join(EVIDENCE_DIR);
    fs::create_dir_all(&evidence_dir).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not create {}: {error}",
            evidence_dir.display()
        ))
    })?;
    let pinned = evidence_dir.join(PINNED_COMPILER_FILE);
    fs::copy(compiler_artifact, &pinned).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not pin Vue compiler artifact under .type-tune: {error}"
        ))
    })?;
    // Recompute against the pinned in-project copy so validation never loads an external path.
    let evidence = evaluate_evidence(&root, Some(&pinned), None)?;
    if evidence.status != "verified" {
        return Ok(evidence);
    }
    write_evidence_document(&root, &evidence)?;
    Ok(evidence)
}

/// Revalidate evidence for `project_root`, ignoring any status claim stored on disk.
///
/// # Errors
///
/// Returns an error when the project root cannot be resolved.
pub fn validate_vue_compiler_evidence(project_root: &Path) -> Result<VueCompilerEvidence> {
    let root = canonicalize_root(project_root)?;
    let evidence_path = root.join(EVIDENCE_DIR).join(EVIDENCE_FILE);
    let stored = if evidence_path.exists() {
        match read_evidence_document(&root) {
            Ok(document) => Some(document),
            Err(_) => {
                return Ok(skeleton(
                    "unverified",
                    "vue compiler evidence document is missing, malformed, or unreadable",
                ));
            }
        }
    } else {
        None
    };
    let pinned = root.join(EVIDENCE_DIR).join(PINNED_COMPILER_FILE);
    let compiler = pinned.exists().then_some(pinned.as_path());
    evaluate_evidence(&root, compiler, stored.as_ref())
}

/// Returns the evidence fingerprint when status is verified.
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
            "{anchor_path} could not be analyzed: {detail}. Effective Vue compiler semantics are {}; Type Tune does not assume default delimiters or project-declared compiler options. Establish evidence with `type-tune establish-vue-compiler-evidence`, or exclude Vue components and regenerate the plan.",
            evidence.effective_project_semantics
        ),
    }
}

fn canonicalize_root(project_root: &Path) -> Result<PathBuf> {
    fs::canonicalize(project_root).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not resolve project root {}: {error}",
            project_root.display()
        ))
    })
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
        if stored.schema_version != EVIDENCE_SCHEMA_VERSION {
            return Ok(skeleton(
                "unverified",
                "vue compiler evidence schema version is unsupported or missing",
            ));
        }
        if stored.integration != INTEGRATION_ID {
            return Ok(skeleton(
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
            return Ok(skeleton(
                "unsupported",
                "vue compiler evidence declares options outside the supported Type Tune profile",
            ));
        }
    } else if compiler_artifact.is_none() {
        // Validate path with no Type Tune-authored evidence. Establish supplies a compiler.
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

    // Establish runs the behavioral Node probe once. Later validation proves the pinned bytes are
    // unchanged via digest, then recomputes inventory and configuration inputs. Identical bytes
    // keep the probed semantics; a digest is integrity, not authorization.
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
    base.integration = INTEGRATION_ID.into();
    base.provenance = "type-tune establish-vue-compiler-evidence; pinned artifact probe; rejected executable vite/vue/nuxt configuration; operator-attested verified profile".into();
    base.effective_project_semantics = "verified".into();
    base.compiler_artifact_path = compiler_artifact_path;
    base.configuration_digest = configuration_digest;
    base.sfc_inventory = inventory;
    base.reasons = vec![
        "pinned compiler artifact passed the controlled probe and the project has no executable Vite, Vue CLI, or Nuxt configuration that Type Tune can observe changing template semantics".into(),
    ];
    base.evidence_fingerprint = evidence_fingerprint_payload(&base);
    if let Some(stored) = stored {
        // Stored documents are never authoritative; require an exact recomputed fingerprint match.
        if stored.evidence_fingerprint != base.evidence_fingerprint
            || stored.sfc_inventory != base.sfc_inventory
            || stored.configuration_digest != base.configuration_digest
            || stored.compiler_artifact_path != base.compiler_artifact_path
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
        effective_project_semantics: status.into(),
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
        "type-tune.vue-compiler-evidence.v{EVIDENCE_SCHEMA_VERSION}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{inventory}",
        evidence.integration,
        evidence.compiler,
        evidence.version,
        evidence.artifact_sha256,
        evidence.profile,
        evidence.delimiters.join("\0"),
        evidence.mode,
        evidence.preprocessor,
        evidence.configuration_digest,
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

fn read_evidence_document(root: &Path) -> Result<VueCompilerEvidence> {
    let path = root.join(EVIDENCE_DIR).join(EVIDENCE_FILE);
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
    fs::write(&path, format!("{text}\n")).map_err(|error| {
        TypeTuneError::new(format!(
            "Could not write Vue compiler evidence {}: {error}",
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_evidence_and_forbidden_config_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("src.vue"),
            "<template><p v-pre>x</p></template>",
        )
        .unwrap();
        let missing = validate_vue_compiler_evidence(root.path()).unwrap();
        assert_eq!(missing.status, "unverified");
        assert!(missing.evidence_fingerprint.is_empty());

        fs::write(
            root.path().join("vite.config.ts"),
            "export default { plugins: [] }",
        )
        .unwrap();
        let unsupported = validate_vue_compiler_evidence(root.path()).unwrap();
        assert_eq!(unsupported.status, "unsupported");
        assert!(
            unsupported
                .reasons
                .iter()
                .any(|reason| reason.contains("vite.config.ts"))
        );
    }

    #[test]
    fn forged_evidence_document_is_not_trusted() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(EVIDENCE_DIR)).unwrap();
        fs::write(
            root.path().join("Card.vue"),
            "<template><p v-pre>x</p></template>",
        )
        .unwrap();
        fs::write(
            root.path().join(EVIDENCE_DIR).join(EVIDENCE_FILE),
            r#"{"schemaVersion":1,"status":"verified","compiler":"@vue/compiler-dom/dist/compiler-dom.global.prod.js","version":"3.5.45","artifactSha256":"658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6","profile":"vue-dom-3.5.45-function-typescript-v1","delimiters":["{{","}}"],"expressionPlugins":["typescript"],"mode":"function","customTransforms":false,"preprocessor":"none","integration":"type-tune-vue-verified-profile-v1","provenance":"forged","effectiveProjectSemantics":"verified","compilerArtifactPath":".type-tune/compiler-dom.global.prod.js","configurationDigest":"0","sfcInventory":[],"evidenceFingerprint":"0","reasons":["forged"]}"#,
        )
        .unwrap();
        let result = validate_vue_compiler_evidence(root.path()).unwrap();
        assert_ne!(result.status, "verified");
        assert_ne!(result.effective_project_semantics, "verified");
    }
}
