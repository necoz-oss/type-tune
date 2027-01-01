//! Revalidation of receipts emitted by the opt-in pinned Vite Vue adapter.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{
    EVIDENCE_DIR, VueCompileReceipt, VueCompilerEvidence, VueCompilerInvocation, VueSfcDigest,
    VueTemplateAnalysis, VueTemplateExpression, evaluate::skeleton, inventory::inventory_vue_sfcs,
};
use crate::{Result, hash::sha256};

pub(super) const ADAPTER_ID: &str = "type-tune-vite-vue-public-compiler-v1";
const ADAPTER_SOURCE_SHA256: &str =
    "6b6af269576236a0882a9ddd57962c38d9944ee7634619ededfb97f5b76b4930";
const SUPPORTED_PLUGINS: [&str; 36] = [
    "vite:build-metadata",
    "vite:watch-package-data",
    "alias",
    "vite:modulepreload-polyfill",
    "vite:resolve",
    "vite:html-inline-proxy",
    "vite:css",
    "vite:esbuild",
    "vite:json",
    "vite:wasm-helper",
    "vite:worker",
    "vite:asset",
    "vite:vue",
    "vite:wasm-fallback",
    "vite:define",
    "vite:css-post",
    "vite:build-html",
    "vite:worker-import-meta-url",
    "vite:asset-import-meta-url",
    "vite:force-amd-wrap-require",
    "vite:force-systemjs-wrap-complete",
    "vite:prepare-out-dir",
    "commonjs",
    "vite:data-uri",
    "vite:rollup-options-plugins",
    "vite:dynamic-import-vars",
    "vite:import-glob",
    ADAPTER_ID,
    "vite:build-import-analysis",
    "vite:esbuild-transpile",
    "vite:terser",
    "vite:license",
    "vite:manifest",
    "vite:ssr-manifest",
    "vite:reporter",
    "vite:load-fallback",
];
const LEGACY_VITE_6_PLUGINS: [&str; 33] = [
    "vite:build-metadata",
    "vite:watch-package-data",
    "alias",
    "vite:modulepreload-polyfill",
    "vite:resolve",
    "vite:html-inline-proxy",
    "vite:css",
    "vite:esbuild",
    "vite:json",
    "vite:wasm-helper",
    "vite:worker",
    "vite:asset",
    "vite:vue",
    "vite:wasm-fallback",
    "vite:define",
    "vite:css-post",
    "vite:build-html",
    "vite:worker-import-meta-url",
    "vite:asset-import-meta-url",
    "vite:force-systemjs-wrap-complete",
    "commonjs",
    "vite:data-uri",
    "vite:rollup-options-plugins",
    "vite:dynamic-import-vars",
    "vite:import-glob",
    ADAPTER_ID,
    "vite:build-import-analysis",
    "vite:esbuild-transpile",
    "vite:terser",
    "vite:manifest",
    "vite:ssr-manifest",
    "vite:reporter",
    "vite:load-fallback",
];
pub(super) const BUILD_EVIDENCE_FILE: &str = "vue-vite-build-evidence.json";
const SCHEMA_VERSION: u32 = 1;
const MAX_EVIDENCE_BYTES: u64 = 8_000_000;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Artifact {
    schema_version: u32,
    adapter: String,
    adapter_source_sha256: String,
    versions: Versions,
    project_root: String,
    output_dir: String,
    plugins: Vec<String>,
    config_dependencies: Vec<String>,
    project_inputs: Vec<ProjectInput>,
    sfc: Vec<Sfc>,
    chunks: Vec<Chunk>,
    assertion: String,
    verified_by_adapter: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Versions {
    vite: String,
    #[serde(rename = "pluginVue")]
    plugin_vue: String,
    vue: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProjectInput {
    file: String,
    #[serde(deserialize_with = "required_nullable_string")]
    sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sfc {
    file: String,
    source_sha256: String,
    template_analysis: TemplateAnalysis,
    calls: Vec<CompilerCall>,
    vite_transforms: Vec<Transform>,
    bundle_file: String,
    bundle_sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TemplateAnalysis {
    template_start_byte: Option<usize>,
    template_length_bytes: Option<usize>,
    template_sha256: Option<String>,
    complete: bool,
    expression_count: usize,
    expressions: Vec<TemplateExpression>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TemplateExpression {
    start_byte: usize,
    end_byte: usize,
    source: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CompilerCall {
    call_id: String,
    path: String,
    kind: String,
    source_sha256: String,
    #[serde(deserialize_with = "required_nullable_string")]
    template_sha256: Option<String>,
    options: serde_json::Value,
    output_sha256: String,
}

fn required_nullable_string<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Transform {
    module_id: String,
    vite_transform_sha256: String,
    compiler_call_ids: Vec<String>,
    compiler_output_sha256s: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Chunk {
    file: String,
    sha256: String,
    modules: Vec<String>,
}

pub(super) fn validate(root: &Path) -> Result<VueCompilerEvidence> {
    let evidence_path = root.join(EVIDENCE_DIR).join(BUILD_EVIDENCE_FILE);
    let fail = |reason: &str| skeleton("unverified", reason);
    if !path_is_symlink_free(
        root,
        Path::new(EVIDENCE_DIR).join(BUILD_EVIDENCE_FILE).as_path(),
    ) {
        return Ok(fail("Vue Vite build evidence path crosses a symlink"));
    }
    let bytes = match read_regular_file(&evidence_path) {
        Ok(bytes) if bytes.len() as u64 <= MAX_EVIDENCE_BYTES => bytes,
        Ok(_) => {
            return Ok(fail(
                "Vue Vite build evidence exceeds the supported size limit",
            ));
        }
        Err(_) => return Ok(fail("Vue Vite build evidence is missing or unreadable")),
    };
    let artifact: Artifact = match serde_json::from_slice(&bytes) {
        Ok(artifact) => artifact,
        Err(error) => {
            return Ok(fail(&format!(
                "Vue Vite build evidence is malformed or contains unsupported fields: {error}"
            )));
        }
    };
    if artifact.schema_version != SCHEMA_VERSION
        || artifact.adapter != ADAPTER_ID
        || artifact.adapter_source_sha256 != ADAPTER_SOURCE_SHA256
        || artifact.project_root != "."
        || !artifact.verified_by_adapter
        || artifact.assertion
            != "Public compiler calls and Vite outputs were observed by the adapter during this build."
    {
        return Ok(fail(
            "Vue Vite build evidence has an unsupported schema or adapter identity",
        ));
    }
    let plugins = artifact
        .plugins
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let profile = match (
        artifact.versions.vite.as_str(),
        artifact.versions.plugin_vue.as_str(),
        artifact.versions.vue.as_str(),
    ) {
        ("7.2.2", "6.0.2", "3.5.45") if plugins == SUPPORTED_PLUGINS => {
            "vue-sfc-3.5.45-vite-7.2.2-plugin-vue-6.0.2-v1"
        }
        ("6.4.6", "5.2.4", "3.5.45") if plugins == LEGACY_VITE_6_PLUGINS => {
            "vue-sfc-3.5.45-vite-6.4.6-plugin-vue-5.2.4-v1"
        }
        _ => {
            return Ok(skeleton(
                "unsupported",
                "Vue Vite build evidence uses unsupported compiler versions or plugin inventory",
            ));
        }
    };

    let inventory = match inventory_vue_sfcs(root) {
        Ok(inventory) if !inventory.is_empty() => inventory,
        Ok(_) => {
            return Ok(fail(
                "project contains no Vue SFCs covered by Vite build evidence",
            ));
        }
        Err(reason) => return Ok(fail(&reason)),
    };
    if let Some(reason) = validate_project_inputs(
        root,
        &artifact.project_inputs,
        &artifact.config_dependencies,
    ) {
        return Ok(fail(&reason));
    }
    if let Some(reason) = validate_chunks(root, &artifact) {
        return Ok(fail(&reason));
    }
    if let Some(reason) = validate_sfc_receipts(root, &inventory, &artifact) {
        return Ok(fail(&reason));
    }

    let receipts = artifact
        .sfc
        .iter()
        .flat_map(|sfc| {
            sfc.calls.iter().map(move |call| VueCompileReceipt {
                path: call.path.clone(),
                template_sha256: call
                    .template_sha256
                    .clone()
                    .unwrap_or_else(|| sfc.source_sha256.clone()),
                output_sha256: call.output_sha256.clone(),
            })
        })
        .collect::<Vec<_>>();
    let input_payload = artifact
        .project_inputs
        .iter()
        .map(|input| {
            format!(
                "{}\n{}",
                input.file,
                input.sha256.as_deref().unwrap_or("absent")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut evidence = skeleton(
        "verified",
        "verified against the pinned Vite Vue build adapter and current project/build outputs",
    );
    evidence.schema_version = super::EVIDENCE_SCHEMA_VERSION;
    evidence.status = "verified".into();
    evidence.compiler = "vue/compiler-sfc".into();
    evidence.version = artifact.versions.vue;
    evidence.artifact_sha256 = String::new();
    evidence.profile = profile.into();
    evidence.integration = ADAPTER_ID.into();
    evidence.provenance = "adapter assertions for public compiler calls; Type Tune independently checked current SFC inventory, project input fingerprints, transform-to-chunk membership, and emitted chunk bytes".into();
    evidence.effective_project_semantics = "verified".into();
    evidence.controlled_compiler_invocation = "verified".into();
    evidence.compiler_artifact_path.clear();
    evidence.configuration_digest = sha256(&input_payload);
    evidence.sfc_inventory = inventory;
    evidence.compiler_invocation = Some(VueCompilerInvocation {
        mode: "function".into(),
        delimiters: ["{{".into(), "}}".into()],
        expression_plugins: vec!["typescript".into()],
        custom_node_transforms: false,
        custom_directive_transforms: false,
        preprocessor: "none".into(),
    });
    evidence.compile_receipts = receipts;
    evidence.template_analysis = artifact
        .sfc
        .iter()
        .map(|sfc| VueTemplateAnalysis {
            path: sfc.file.clone(),
            template_start: sfc
                .template_analysis
                .template_start_byte
                .unwrap_or_default(),
            template_length: sfc
                .template_analysis
                .template_length_bytes
                .unwrap_or_default(),
            template_sha256: sfc
                .template_analysis
                .template_sha256
                .clone()
                .unwrap_or_default(),
            complete: sfc.template_analysis.complete,
            expression_count: sfc.template_analysis.expression_count,
            expressions: sfc
                .template_analysis
                .expressions
                .iter()
                .map(|expression| VueTemplateExpression {
                    start: expression.start_byte,
                    end: expression.end_byte,
                    source: expression.source.clone(),
                })
                .collect(),
        })
        .collect();
    evidence.evidence_fingerprint = sha256_bytes(&bytes);
    evidence.reasons.clear();
    Ok(evidence)
}

fn validate_project_inputs(
    root: &Path,
    inputs: &[ProjectInput],
    config_dependencies: &[String],
) -> Option<String> {
    let mut actual = BTreeMap::new();
    for input in inputs {
        if !safe_relative(&input.file) || actual.contains_key(input.file.as_str()) {
            return Some(
                "Vue Vite evidence contains an unsafe or duplicate project input path".into(),
            );
        }
        if !path_is_symlink_free(root, Path::new(&input.file)) {
            return Some(format!(
                "Vue Vite evidence project input {} crosses a symlink",
                input.file
            ));
        }
        let path = root.join(&input.file);
        let digest = match read_regular_file(&path) {
            Ok(bytes) => Some(sha256_bytes(&bytes)),
            Err(_) => None,
        };
        if digest != input.sha256 {
            return Some(format!(
                "Vue Vite evidence project input {} is missing or changed",
                input.file
            ));
        }
        actual.insert(input.file.as_str(), input.sha256.as_deref());
    }
    if !actual.get("package.json").is_some_and(Option::is_some)
        || !actual
            .iter()
            .any(|(name, digest)| name.starts_with("vite.config.") && digest.is_some())
        || !["pnpm-lock.yaml", "package-lock.json", "yarn.lock"]
            .iter()
            .any(|name| actual.get(name).is_some_and(Option::is_some))
    {
        return Some(
            "Vue Vite evidence is missing package, lockfile, or Vite configuration fingerprints"
                .into(),
        );
    }
    let expected = [
        "package.json",
        "pnpm-lock.yaml",
        "package-lock.json",
        "yarn.lock",
    ];
    if expected.iter().any(|name| !actual.contains_key(name)) {
        return Some("Vue Vite evidence does not record the complete dependency input set".into());
    }
    let mut dependencies = BTreeSet::new();
    if config_dependencies.iter().any(|dependency| {
        !safe_relative(dependency)
            || !dependencies.insert(dependency)
            || !actual.get(dependency.as_str()).is_some_and(Option::is_some)
    }) {
        return Some(
            "Vue Vite evidence has a missing, duplicated, or unfingerprinted config dependency"
                .into(),
        );
    }
    None
}

fn validate_chunks(root: &Path, artifact: &Artifact) -> Option<String> {
    if artifact.output_dir != "dist" || artifact.chunks.is_empty() {
        return Some("Vue Vite evidence has no safe emitted output directory or chunks".into());
    }
    let mut seen = BTreeSet::new();
    let output_path = Path::new(&artifact.output_dir);
    if !path_is_symlink_free(root, output_path) {
        return Some("Vue Vite output directory crosses a symlink".into());
    }
    for chunk in &artifact.chunks {
        if !safe_relative(&chunk.file)
            || !chunk.file.starts_with("assets/")
            || !valid_digest(&chunk.sha256)
            || !seen.insert(&chunk.file)
        {
            return Some(
                "Vue Vite evidence contains an unsafe, malformed, or duplicate chunk receipt"
                    .into(),
            );
        }
        let relative = output_path.join(&chunk.file);
        if !path_is_symlink_free(root, &relative) {
            return Some(format!(
                "Vue Vite emitted chunk {} crosses a symlink",
                chunk.file
            ));
        }
        let path = root.join(relative);
        let bytes = match read_regular_file(&path) {
            Ok(bytes) => bytes,
            Err(_) => {
                return Some(format!(
                    "Vue Vite emitted chunk {} is missing or unsafe",
                    chunk.file
                ));
            }
        };
        if sha256_bytes(&bytes) != chunk.sha256 {
            return Some(format!(
                "Vue Vite emitted chunk {} changed after evidence was recorded",
                chunk.file
            ));
        }
    }
    let asset_root = root.join(&artifact.output_dir).join("assets");
    let mut actual_chunks = Vec::new();
    if collect_javascript_chunks(&asset_root, &asset_root, &mut actual_chunks).is_err() {
        return Some("Vue Vite emitted chunk directory is missing or unsafe".into());
    }
    actual_chunks.sort();
    let mut evidenced_chunks = artifact
        .chunks
        .iter()
        .map(|chunk| chunk.file.clone())
        .collect::<Vec<_>>();
    evidenced_chunks.sort();
    if actual_chunks != evidenced_chunks {
        return Some(
            "Vue Vite evidence does not list the complete emitted JavaScript chunk set".into(),
        );
    }
    None
}

fn collect_javascript_chunks(
    root: &Path,
    directory: &Path,
    chunks: &mut Vec<String>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            return Err(std::io::Error::other("Vite output contains a symlink"));
        }
        if metadata.is_dir() {
            collect_javascript_chunks(root, &path, chunks)?;
        } else if metadata.is_file()
            && matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("js" | "mjs")
            )
        {
            let relative = path
                .strip_prefix(root)
                .map_err(std::io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            chunks.push(format!("assets/{relative}"));
        }
    }
    Ok(())
}

fn validate_sfc_receipts(
    root: &Path,
    inventory: &[VueSfcDigest],
    artifact: &Artifact,
) -> Option<String> {
    let expected = inventory
        .iter()
        .map(|entry| entry.path.as_str())
        .collect::<BTreeSet<_>>();
    let actual = artifact
        .sfc
        .iter()
        .map(|entry| entry.file.as_str())
        .collect::<BTreeSet<_>>();
    if expected != actual || actual.len() != artifact.sfc.len() {
        return Some(
            "Vue Vite build evidence does not completely cover the current SFC inventory".into(),
        );
    }
    let chunks = artifact
        .chunks
        .iter()
        .map(|chunk| (chunk.file.as_str(), chunk))
        .collect::<BTreeMap<_, _>>();
    let mut all_call_ids = BTreeSet::new();
    let mut consumed_call_ids = BTreeSet::new();
    for (sfc, digest) in artifact.sfc.iter().zip(inventory) {
        if sfc.file != digest.path
            || sfc.source_sha256 != digest.sha256
            || !valid_digest(&sfc.source_sha256)
        {
            return Some(format!(
                "Vue SFC {} changed after its Vite build evidence was recorded",
                sfc.file
            ));
        }
        let source = match read_regular_file(&root.join(&sfc.file))
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
        {
            Some(source) => source,
            None => return Some(format!("Vue SFC {} is not valid UTF-8", sfc.file)),
        };
        if let Some(reason) = validate_template_analysis(&sfc.file, &source, &sfc.template_analysis)
        {
            return Some(reason);
        }
        if sfc.calls.is_empty() || sfc.vite_transforms.is_empty() {
            return Some(format!(
                "Vue SFC {} has incomplete compiler or Vite transform evidence",
                sfc.file
            ));
        }
        let inline_calls = sfc
            .calls
            .iter()
            .filter(|call| call.kind == "inline")
            .count();
        let separate_calls = sfc
            .calls
            .iter()
            .filter(|call| call.kind == "separate")
            .count();
        let script_calls = sfc
            .calls
            .iter()
            .filter(|call| call.kind == "script")
            .count();
        let valid_template_boundary =
            (inline_calls == 1 && separate_calls == 0 && script_calls == 0)
                || (inline_calls == 0 && separate_calls == 1 && script_calls <= 1);
        let calls_supported = sfc.calls.iter().all(|call| match call.kind.as_str() {
            "inline" => {
                call.options["inlineTemplate"] == true
                    && call.template_sha256.is_none()
                    && supported_script_options(&call.options)
                    && call.options["propsDestructure"] == false
                    && call.options["hoistStatic"] == true
                    && supported_compiler_options(&call.options["templateOptions"])
            }
            "script" => {
                call.options["inlineTemplate"] == false
                    && call.template_sha256.is_none()
                    && supported_script_options(&call.options)
                    && call.options["propsDestructure"] == false
                    && call.options["hoistStatic"] == true
                    && supported_compiler_options(&call.options["templateOptions"])
            }
            "separate" => {
                call.template_sha256.as_deref().is_some_and(valid_digest)
                    && supported_template_options(&call.options)
            }
            _ => false,
        });
        if !valid_template_boundary
            || sfc.calls.iter().any(|call| {
                !valid_digest(&call.call_id)
                    || !all_call_ids.insert(call.call_id.as_str())
                    || !valid_digest(&call.output_sha256)
                    || call.path != sfc.file
                    || call.source_sha256 != sfc.source_sha256
            })
            || !calls_supported
        {
            return Some(format!(
                "Vue SFC {} compiler invocation evidence is incomplete or unsupported",
                sfc.file
            ));
        }
        let calls = sfc
            .calls
            .iter()
            .map(|call| (call.call_id.as_str(), call))
            .collect::<BTreeMap<_, _>>();
        let mut transform_modules = BTreeSet::new();
        let Some(bundle) = chunks.get(sfc.bundle_file.as_str()) else {
            return Some(format!(
                "Vue SFC {} references a missing or inconsistent emitted chunk",
                sfc.file
            ));
        };
        if !valid_digest(&sfc.bundle_sha256) || bundle.sha256 != sfc.bundle_sha256 {
            return Some(format!(
                "Vue SFC {} references a missing or inconsistent emitted chunk",
                sfc.file
            ));
        }
        let transform_receipts_valid = sfc.vite_transforms.iter().all(|transform| {
            if !valid_digest(&transform.vite_transform_sha256)
                || transform.module_id.contains('\\')
                || !transform_modules.insert(transform.module_id.as_str())
                || transform.compiler_call_ids.is_empty()
                || transform.compiler_call_ids.len() != transform.compiler_output_sha256s.len()
                || !bundle
                    .modules
                    .iter()
                    .any(|module| module == &transform.module_id)
            {
                return false;
            }
            let separate_template_transform = !transform.module_id.contains('?');
            let script_transform = transform.module_id.contains("?vue&type=script&");
            if !separate_template_transform && !script_transform {
                return false;
            }
            transform
                .compiler_call_ids
                .iter()
                .zip(&transform.compiler_output_sha256s)
                .all(|(call_id, output_sha256)| {
                    let Some(call) = calls.get(call_id.as_str()) else {
                        return false;
                    };
                    let expected_separate_template_transform = call.kind == "separate";
                    call.output_sha256 == *output_sha256
                        && expected_separate_template_transform == separate_template_transform
                        && consumed_call_ids.insert(call_id.as_str())
                })
        });
        if !transform_receipts_valid
            || sfc
                .calls
                .iter()
                .any(|call| !consumed_call_ids.contains(call.call_id.as_str()))
        {
            return Some(format!(
                "Vue SFC {} transform receipts do not map to the recorded emitted chunk",
                sfc.file
            ));
        }
        let expected_module = root.join(&sfc.file).to_string_lossy().replace('\\', "/");
        if sfc.vite_transforms.iter().any(|transform| {
            transform.module_id.split('?').next().is_none_or(|module| {
                !same_existing_path(Path::new(module), Path::new(&expected_module))
            })
        }) {
            return Some(format!(
                "Vue SFC {} transform receipt points at a different source module",
                sfc.file
            ));
        }
    }
    (all_call_ids == consumed_call_ids)
        .then_some(())
        .map_or_else(
            || Some("Vue Vite evidence has missing or duplicated compiler call receipts".into()),
            |_| None,
        )
}

fn validate_template_analysis(
    path: &str,
    source: &str,
    analysis: &TemplateAnalysis,
) -> Option<String> {
    let crate::vue::ControlledCompilerSfc::Compilable {
        template,
        template_start,
    } = crate::vue::extract_controlled_compiler_sfc(path, source)
    else {
        return Some(format!(
            "Vue SFC {path} cannot be mapped to its compiler template"
        ));
    };
    let Some(template_start) = template_start else {
        return (analysis.complete
            || analysis.template_start_byte.is_some()
            || analysis.template_length_bytes.is_some()
            || analysis.template_sha256.is_some()
            || !analysis.expressions.is_empty())
        .then(|| format!("Vue SFC {path} has inconsistent evidence for a missing template"));
    };
    let template_length = template.len();
    let template_end = template_start.checked_add(template_length)?;
    if analysis.template_start_byte != Some(template_start)
        || analysis.template_length_bytes != Some(template_length)
        || analysis.template_sha256.as_deref() != Some(sha256(&template).as_str())
        || source.get(template_start..template_end) != Some(template.as_str())
    {
        return Some(format!(
            "Vue SFC {path} template compiler source mapping is stale or incorrect"
        ));
    }
    if analysis.complete && analysis.expression_count != analysis.expressions.len() {
        return Some(format!(
            "Vue SFC {path} template AST expression receipts are incomplete"
        ));
    }
    let mut previous_end = template_start;
    for expression in &analysis.expressions {
        if expression.start_byte < template_start
            || expression.end_byte <= expression.start_byte
            || expression.end_byte > template_end
            || expression.start_byte < previous_end
            || source.get(expression.start_byte..expression.end_byte)
                != Some(expression.source.as_str())
        {
            return Some(format!(
                "Vue SFC {path} template expression has an incorrect source mapping"
            ));
        }
        previous_end = expression.end_byte;
    }
    if !analysis.complete && (!analysis.expressions.is_empty() || analysis.expression_count != 0) {
        return Some(format!(
            "Vue SFC {path} has receipts for an incomplete template AST"
        ));
    }
    if analysis.complete && analysis.expressions.is_empty() && template.contains("{{") {
        return Some(format!(
            "Vue SFC {path} template AST omitted an interpolation"
        ));
    }
    None
}

fn same_existing_path(left: &Path, right: &Path) -> bool {
    let (Ok(left), Ok(right)) = (fs::canonicalize(left), fs::canonicalize(right)) else {
        return false;
    };
    let left = left.to_string_lossy().replace('\\', "/");
    let right = right.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    {
        left.eq_ignore_ascii_case(&right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn supported_compiler_options(options: &serde_json::Value) -> bool {
    options["optionKeys"]
        == serde_json::json!([
            "bindingMetadata",
            "expressionPlugins",
            "scopeId",
            "sourceMap"
        ])
        && options["scopeId"].is_null()
        && options["sourceMap"] == false
        && (options["bindingMetadataSha256"].is_null()
            || options["bindingMetadataSha256"]
                .as_str()
                .is_some_and(valid_digest))
        && template_options_common(options)
}

fn supported_template_options(options: &serde_json::Value) -> bool {
    supported_compiler_options(options)
        && options["idSha256"].as_str().is_some_and(valid_digest)
        && options["isProd"] == true
        && options["scoped"] == false
        && options["ssr"] == false
        && options["slotted"] == false
        && options
            .get("preprocessLang")
            .is_some_and(serde_json::Value::is_null)
}

fn supported_script_options(options: &serde_json::Value) -> bool {
    options["optionKeys"]
        == serde_json::json!([
            "customElement",
            "genDefaultAs",
            "id",
            "inlineTemplate",
            "isProd",
            "propsDestructure",
            "sourceMap",
            "templateOptions"
        ])
        && options["isProd"] == true
        && options["idSha256"].as_str().is_some_and(valid_digest)
        && options["sourceMap"] == false
        && options["customElement"] == false
        && options["genDefaultAs"].is_null()
}

fn template_options_common(options: &serde_json::Value) -> bool {
    options["mode"] == "function"
        && options["delimiters"] == serde_json::json!(["{{", "}}"])
        && options["expressionPlugins"] == serde_json::json!(["typescript"])
        && options["transforms"] == 0
        && options["directives"] == serde_json::json!([])
}

fn safe_relative(value: &str) -> bool {
    let path = Path::new(value);
    !value.is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sha256_bytes(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

fn read_regular_file(path: &Path) -> std::io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    fs::read(path)
}

fn path_is_symlink_free(root: &Path, relative: &Path) -> bool {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return false;
        };
        current.push(name);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        };
        if metadata.file_type().is_symlink() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{ADAPTER_ID, BUILD_EVIDENCE_FILE, LEGACY_VITE_6_PLUGINS, SUPPORTED_PLUGINS};
    use std::{fs, path::Path, process::Command};

    use tempfile::tempdir;

    use crate::vue_compiler_evidence::{
        EVIDENCE_DIR, VueCompilerEvidence, validate_vue_compiler_evidence,
    };

    fn run_pinned_vite_build(root: &Path) {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let script = repo.join("packages/vue-vite-evidence-adapter/test/build.mjs");
        let output = Command::new("node")
            .arg(script)
            .current_dir(&repo)
            .env("TYPE_TUNE_VUE_BUILD_ROOT", root)
            .output()
            .expect("start pinned Vite fixture build");
        assert!(
            output.status.success(),
            "Vite fixture failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn evidence(root: &Path) -> VueCompilerEvidence {
        validate_vue_compiler_evidence(root).expect("validate Vue compiler evidence")
    }

    #[test]
    fn real_pinned_vite_build_verifies_inline_and_separate_compiler_paths() {
        let project = tempdir().unwrap();
        run_pinned_vite_build(project.path());
        let valid = evidence(project.path());
        assert_eq!(valid.status, "verified", "{:?}", valid.reasons);
        assert_eq!(valid.effective_project_semantics, "verified");
        assert_eq!(
            valid.profile,
            "vue-sfc-3.5.45-vite-7.2.2-plugin-vue-6.0.2-v1"
        );
        assert_eq!(valid.integration, ADAPTER_ID);
        assert_eq!(valid.sfc_inventory.len(), 2);
        assert!(
            valid
                .compile_receipts
                .iter()
                .any(|receipt| receipt.path == "src/Inline.vue")
        );
        assert!(
            valid
                .compile_receipts
                .iter()
                .any(|receipt| receipt.path == "src/Separate.vue")
        );

        let evidence_path = project.path().join(EVIDENCE_DIR).join(BUILD_EVIDENCE_FILE);
        let saved_evidence = fs::read(&evidence_path).unwrap();
        let artifact: serde_json::Value = serde_json::from_slice(&saved_evidence).unwrap();
        assert_eq!(
            artifact["sfc"][0]["templateAnalysis"]["expressions"][0]["source"],
            "person.name"
        );
        for plugins in [
            LEGACY_VITE_6_PLUGINS
                .iter()
                .map(|p| (*p).to_owned())
                .collect::<Vec<_>>(),
            SUPPORTED_PLUGINS[1..]
                .iter()
                .map(|p| (*p).to_owned())
                .collect(),
            SUPPORTED_PLUGINS
                .iter()
                .chain(["unexpected"].iter())
                .map(|p| (*p).to_owned())
                .collect(),
            {
                let mut p = SUPPORTED_PLUGINS.to_vec();
                p.swap(0, 1);
                p.iter().map(|p| (*p).to_owned()).collect()
            },
        ] {
            let mut changed = artifact.clone();
            changed["plugins"] = serde_json::json!(plugins);
            fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
            assert_ne!(
                evidence(project.path()).effective_project_semantics,
                "verified"
            );
        }
        fs::write(&evidence_path, &saved_evidence).unwrap();
        let output_dir = artifact["outputDir"].as_str().unwrap();
        let chunk = artifact["chunks"][0]["file"].as_str().unwrap();
        let chunk_path = project.path().join(output_dir).join(chunk);
        let saved_chunk = fs::read(&chunk_path).unwrap();

        fs::remove_file(&evidence_path).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        fs::write(&evidence_path, b"{").unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        fs::write(&evidence_path, &saved_evidence).unwrap();

        let mut changed = artifact.clone();
        changed["sfc"][0]["templateAnalysis"]["expressions"][0]["startByte"] = (artifact["sfc"][0]
            ["templateAnalysis"]["expressions"][0]["startByte"]
            .as_u64()
            .unwrap()
            + 1)
        .into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let mapping_error = evidence(project.path());
        assert_ne!(mapping_error.effective_project_semantics, "verified");
        assert!(
            mapping_error
                .reasons
                .iter()
                .any(|reason| reason.contains("incorrect source mapping"))
        );
        fs::write(&evidence_path, &saved_evidence).unwrap();

        let mut changed = artifact.clone();
        changed["sfc"][0]["templateAnalysis"]["expressions"]
            .as_array_mut()
            .unwrap()
            .pop();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let missing_receipt = evidence(project.path());
        assert_ne!(missing_receipt.effective_project_semantics, "verified");
        assert!(
            missing_receipt
                .reasons
                .iter()
                .any(|reason| reason.contains("receipts are incomplete"))
        );
        fs::write(&evidence_path, &saved_evidence).unwrap();

        let mut changed = artifact.clone();
        let expressions = changed["sfc"][0]["templateAnalysis"]["expressions"]
            .as_array_mut()
            .unwrap();
        expressions.swap(0, 1);
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let ordered_receipts = evidence(project.path());
        assert_ne!(ordered_receipts.effective_project_semantics, "verified");
        assert!(
            ordered_receipts
                .reasons
                .iter()
                .any(|reason| reason.contains("incorrect source mapping"))
        );
        fs::write(&evidence_path, &saved_evidence).unwrap();

        let mut changed = artifact.clone();
        let expressions = changed["sfc"][0]["templateAnalysis"]["expressions"]
            .as_array_mut()
            .unwrap();
        expressions[1] = expressions[0].clone();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let duplicate_receipt = evidence(project.path());
        assert_ne!(duplicate_receipt.effective_project_semantics, "verified");
        assert!(
            duplicate_receipt
                .reasons
                .iter()
                .any(|reason| reason.contains("incorrect source mapping"))
        );
        fs::write(&evidence_path, &saved_evidence).unwrap();

        let mut changed = artifact.clone();
        let expressions = changed["sfc"][0]["templateAnalysis"]["expressions"]
            .as_array_mut()
            .unwrap();
        let first = expressions[0].clone();
        let first_start = first["startByte"].as_u64().unwrap() as usize;
        let first_end = first["endByte"].as_u64().unwrap() as usize;
        let first_source = first["source"].as_str().unwrap();
        expressions[1]["startByte"] = (first_start + 1).into();
        expressions[1]["endByte"] = first_end.into();
        expressions[1]["source"] = first_source[1..].into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let overlapping_receipt = evidence(project.path());
        assert_ne!(overlapping_receipt.effective_project_semantics, "verified");
        assert!(
            overlapping_receipt
                .reasons
                .iter()
                .any(|reason| reason.contains("incorrect source mapping"))
        );
        fs::write(&evidence_path, &saved_evidence).unwrap();

        let mut changed = artifact.clone();
        changed["projectInputs"][0]
            .as_object_mut()
            .unwrap()
            .remove("sha256");
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        let mut changed = artifact.clone();
        changed["sfc"][0]["calls"][0]
            .as_object_mut()
            .unwrap()
            .remove("templateSha256");
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );

        let mut changed = artifact.clone();
        changed["adapterSourceSha256"] = "0".repeat(64).into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        let mut changed = artifact.clone();
        changed["versions"]["vue"] = "3.5.44".into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        let mut changed = artifact.clone();
        changed["versions"]["vite"] = "6.4.6".into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "Vite 6 must not combine with the Vite 7 plugin-vue version"
        );
        let mut changed = artifact.clone();
        changed["versions"]["pluginVue"] = "5.2.4".into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "plugin-vue 5 must not combine with the Vite 7 version"
        );
        let mut changed = artifact.clone();
        changed["sfc"][1]["calls"][1]["options"]["delimiters"] = serde_json::json!(["[[", "]]"]);
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        let mut changed = artifact.clone();
        changed["sfc"][0]["calls"][0]["options"]["templateOptions"]["transforms"] = 1.into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        let mut changed = artifact.clone();
        changed["sfc"][0]["viteTransforms"] = serde_json::json!([]);
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        let mut changed = artifact.clone();
        changed["sfc"][0]["calls"][0]["outputSha256"] = "0".repeat(64).into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        let mut changed = artifact.clone();
        changed["sfc"].as_array_mut().unwrap().pop();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        fs::write(&evidence_path, &saved_evidence).unwrap();

        let config_dependency = artifact["configDependencies"][0].as_str().unwrap();
        let mut changed = artifact.clone();
        changed["projectInputs"]
            .as_array_mut()
            .unwrap()
            .retain(|input| input["file"] != config_dependency);
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "removing a listed config dependency from projectInputs must fail closed"
        );

        let mut changed = artifact.clone();
        changed["projectInputs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|input| input["file"] == "src/types.d.ts")
            .unwrap()["sha256"] = serde_json::Value::Null;
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "an imported declaration with a null fingerprint must fail closed"
        );

        let mut changed = artifact.clone();
        changed["sfc"][0]["viteTransforms"][0]["compilerCallIds"] = serde_json::json!([]);
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "a missing compiler call receipt must fail closed"
        );

        let mut changed = artifact.clone();
        changed["sfc"][0]["viteTransforms"][0]["compilerCallIds"] = serde_json::json!([
            artifact["sfc"][0]["calls"][0]["callId"],
            artifact["sfc"][0]["calls"][0]["callId"]
        ]);
        changed["sfc"][0]["viteTransforms"][0]["compilerOutputSha256s"] = serde_json::json!([
            artifact["sfc"][0]["calls"][0]["outputSha256"],
            artifact["sfc"][0]["calls"][0]["outputSha256"]
        ]);
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "duplicating a compiler call receipt must fail closed"
        );

        let mut changed = artifact.clone();
        let transform = changed["sfc"][0]["viteTransforms"][0].clone();
        changed["sfc"][0]["viteTransforms"] = serde_json::json!([transform.clone(), transform]);
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "duplicating a Vite transform receipt must fail closed"
        );

        let mut changed = artifact.clone();
        changed["sfc"][0]["calls"][0]["options"]["inlineTemplate"] = false.into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "compiler call kinds inconsistent with invocation options must fail closed"
        );

        let mut changed = artifact.clone();
        changed["sfc"][0]["viteTransforms"][0]["moduleId"] =
            changed["sfc"][1]["viteTransforms"][0]["moduleId"].clone();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "a transform attributed to another SFC must fail closed"
        );

        let mut changed = artifact.clone();
        changed["sfc"][0]["viteTransforms"][0]["moduleId"] = format!(
            "{}?unexpected=script",
            changed["sfc"][0]["file"].as_str().unwrap()
        )
        .into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "a compiler receipt on an unsupported Vite module identity must fail closed"
        );

        let mut changed = artifact.clone();
        changed["sfc"][0]["bundleFile"] = "assets/missing.js".into();
        fs::write(&evidence_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "a replaced bundle reference must fail closed"
        );

        fs::write(&evidence_path, &saved_evidence).unwrap();
        let config_dependency_path = project.path().join(config_dependency);
        let dependency = fs::read(&config_dependency_path).unwrap();
        fs::write(
            &config_dependency_path,
            [dependency.as_slice(), b"\n// changed"].concat(),
        )
        .unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "changes to imported configuration dependencies must fail closed"
        );
        fs::write(&config_dependency_path, dependency).unwrap();
        fs::remove_file(&config_dependency_path).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "missing imported configuration dependencies must fail closed"
        );
        fs::write(
            &config_dependency_path,
            b"export const evidenceDefine = 'pinned-input';\n",
        )
        .unwrap();

        let declarations_path = project.path().join("src/types.d.ts");
        let declarations = fs::read(&declarations_path).unwrap();
        fs::write(
            &declarations_path,
            [declarations.as_slice(), b"// changed\n"].concat(),
        )
        .unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified",
            "changes to imported compiler declarations must fail closed"
        );
        fs::write(&declarations_path, declarations).unwrap();

        let config_path = project.path().join("vite.config.mjs");
        let config = fs::read(&config_path).unwrap();
        fs::write(&config_path, [config.as_slice(), b"\n// changed"].concat()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        fs::write(&config_path, config).unwrap();

        let package_path = project.path().join("package.json");
        let package = fs::read(&package_path).unwrap();
        fs::write(&package_path, [package.as_slice(), b"\n "].concat()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        fs::write(&package_path, package).unwrap();

        fs::write(&chunk_path, [saved_chunk.as_slice(), b"tampered"].concat()).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
        fs::write(&chunk_path, saved_chunk).unwrap();
        fs::remove_file(&chunk_path).unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );

        let source_path = project.path().join("src/Inline.vue");
        let source = fs::read(&source_path).unwrap();
        fs::write(
            &source_path,
            [source.as_slice(), b"\n<!-- changed -->"].concat(),
        )
        .unwrap();
        assert_ne!(
            evidence(project.path()).effective_project_semantics,
            "verified"
        );
    }
}
