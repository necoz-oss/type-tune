//! Type Tune-controlled Vue compiler invocation.
//!
//! This module compiles inventoried SFC templates with the pinned artifact and Type Tune-owned
//! driver. It does not execute project configuration, plugins, or build scripts.

use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    VueCompileReceipt, VueCompilerInvocation, VueSfcDigest,
    compiler::{embedded_driver_digest, embedded_driver_source},
    inventory::{find_unsupported_integration_input, inventory_vue_sfcs},
    persist::path_exists_as_regular_file,
};
use crate::{
    hash::sha256,
    vue::{ControlledCompilerSfc, extract_controlled_compiler_sfc},
    vue_compiler_profile::{ARTIFACT_HASH, PROFILE_DELIMITERS},
};

const PROTOCOL: &str = "type-tune.vue-controlled-compiler.v1";
const DRIVER_ID: &str = "type-tune-vue-controlled-compiler-v1";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    protocol: &'static str,
    compiler_path: &'a Path,
    templates: Vec<TemplateInput>,
}

#[derive(Serialize)]
struct TemplateInput {
    path: String,
    source: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Response {
    protocol: String,
    compiler_sha256: String,
    options: DriverOptions,
    results: Vec<DriverResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DriverOptions {
    mode: String,
    delimiters: [String; 2],
    expression_plugins: Vec<String>,
    node_transforms: Vec<serde_json::Value>,
    directive_transforms: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DriverResult {
    path: String,
    template_sha256: String,
    output_sha256: String,
}

pub(super) struct ControlledCompilation {
    pub driver_id: &'static str,
    pub driver_sha256: String,
    pub invocation: VueCompilerInvocation,
    pub receipts: Vec<VueCompileReceipt>,
}

pub(super) fn compile_controlled_templates(
    root: &Path,
    compiler_artifact: &Path,
) -> std::result::Result<ControlledCompilation, (String, String)> {
    match find_unsupported_integration_input(root) {
        Ok(None) => {}
        Ok(Some(unsupported)) => return Err(("unsupported".into(), unsupported)),
        Err(error) => {
            return Err((
                "unverified".into(),
                format!("controlled Vue compiler inspection failed: {error}"),
            ));
        }
    }
    if !path_exists_as_regular_file(compiler_artifact) {
        return Err((
            "unverified".into(),
            "pinned Vue compiler artifact is missing, a symlink, or not a regular file".into(),
        ));
    }
    let inventory = inventory_vue_sfcs(root).map_err(|reason| ("unverified".into(), reason))?;
    let templates = extract_templates(root, &inventory)?;
    let response = run_driver(compiler_artifact, &templates).map_err(|reason| {
        (
            "unverified".into(),
            format!("controlled Vue compiler invocation failed: {reason}"),
        )
    })?;
    if response.protocol != PROTOCOL || response.compiler_sha256 != ARTIFACT_HASH {
        return Err((
            "unverified".into(),
            "controlled Vue compiler returned an unexpected protocol or compiler digest".into(),
        ));
    }
    if response.options.mode != "function"
        || response.options.delimiters != [PROFILE_DELIMITERS[0], PROFILE_DELIMITERS[1]]
        || response.options.expression_plugins != ["typescript"]
        || !response.options.node_transforms.is_empty()
        || !response.options.directive_transforms.is_empty()
    {
        return Err((
            "unsupported".into(),
            "controlled Vue compiler reported options outside the supported integration".into(),
        ));
    }
    if response.results.len() != templates.len() {
        return Err((
            "unverified".into(),
            "controlled Vue compiler receipt count does not match the SFC inventory".into(),
        ));
    }
    let mut receipts = Vec::new();
    for (template, result) in templates.iter().zip(response.results.iter()) {
        let expected_template = sha256(&template.source);
        if result.path != template.path || result.template_sha256 != expected_template {
            return Err((
                "unverified".into(),
                "controlled Vue compiler receipts do not match current template inputs".into(),
            ));
        }
        receipts.push(VueCompileReceipt {
            path: result.path.clone(),
            template_sha256: result.template_sha256.clone(),
            output_sha256: result.output_sha256.clone(),
        });
    }
    receipts.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(ControlledCompilation {
        driver_id: DRIVER_ID,
        driver_sha256: embedded_driver_digest(),
        invocation: VueCompilerInvocation {
            mode: "function".into(),
            delimiters: [PROFILE_DELIMITERS[0].into(), PROFILE_DELIMITERS[1].into()],
            expression_plugins: vec!["typescript".into()],
            custom_node_transforms: false,
            custom_directive_transforms: false,
            preprocessor: "none".into(),
        },
        receipts,
    })
}

fn extract_templates(
    root: &Path,
    inventory: &[VueSfcDigest],
) -> std::result::Result<Vec<TemplateInput>, (String, String)> {
    let mut templates = Vec::new();
    for entry in inventory {
        let path = root.join(&entry.path);
        if !path_exists_as_regular_file(&path) {
            return Err((
                "unverified".into(),
                format!(
                    "Vue SFC {} is missing, a symlink, or not a regular file",
                    entry.path
                ),
            ));
        }
        let bytes = fs::read(&path).map_err(|error| {
            (
                "unverified".into(),
                format!("could not read Vue SFC {}: {error}", entry.path),
            )
        })?;
        if format!("{:x}", Sha256::digest(&bytes)) != entry.sha256 {
            return Err((
                "unverified".into(),
                format!(
                    "Vue SFC {} changed after inventory; compilation receipts must bind to the inventoried snapshot",
                    entry.path
                ),
            ));
        }
        let source = String::from_utf8(bytes).map_err(|_| {
            (
                "unverified".into(),
                format!("Vue SFC {} is not valid UTF-8", entry.path),
            )
        })?;
        match extract_controlled_compiler_sfc(&entry.path, &source) {
            ControlledCompilerSfc::Compilable { template, .. } => templates.push(TemplateInput {
                path: entry.path.clone(),
                source: template,
            }),
            ControlledCompilerSfc::Unsupported { reason } => {
                return Err(("unsupported".into(), reason));
            }
        }
    }
    templates.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(templates)
}

fn run_driver(
    compiler_artifact: &Path,
    templates: &[TemplateInput],
) -> std::result::Result<Response, String> {
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let script = directory.path().join("vue-controlled-compiler.mjs");
    fs::write(&script, embedded_driver_source()).map_err(|error| error.to_string())?;
    let request = serde_json::to_vec(&Request {
        protocol: PROTOCOL,
        compiler_path: compiler_artifact,
        templates: templates
            .iter()
            .map(|template| TemplateInput {
                path: template.path.clone(),
                source: template.source.clone(),
            })
            .collect(),
    })
    .map_err(|error| error.to_string())?;
    let mut input = tempfile::tempfile().map_err(|error| error.to_string())?;
    input
        .write_all(&request)
        .and_then(|()| input.rewind())
        .map_err(|error| error.to_string())?;
    let mut output = tempfile::tempfile().map_err(|error| error.to_string())?;
    let child_output = output.try_clone().map_err(|error| error.to_string())?;
    let mut command = Command::new("node");
    command
        .arg(&script)
        .current_dir(directory.path())
        .env_clear()
        .stdin(Stdio::from(input))
        .stdout(Stdio::from(child_output))
        .stderr(Stdio::null());
    if let Some(value) = std::env::var_os("PATH") {
        command.env("PATH", value);
    }
    if let Some(value) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", value);
    }
    let mut child = command
        .spawn()
        .map_err(|_| "Node.js could not be started".to_owned())?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("controlled compiler timed out".into());
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("controlled compiler could not be monitored".into());
            }
        }
    };
    if !status.success() {
        return Err("controlled compiler failed or reported unexpected behavior".into());
    }
    let mut result = Vec::new();
    output
        .rewind()
        .and_then(|()| output.take(1_000_001).read_to_end(&mut result))
        .map_err(|error| error.to_string())?;
    if result.len() > 1_000_000 {
        return Err("controlled compiler output exceeds the evidence size limit".into());
    }
    serde_json::from_slice(&result)
        .map_err(|_| "controlled compiler returned malformed output".into())
}

/// Confirms the pinned driver copy matches the Type Tune-owned driver bytes.
pub(super) fn pinned_driver_matches(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file.take(100_001).read_to_end(&mut bytes).is_err() || bytes.len() > 100_000 {
        return false;
    }
    bytes == embedded_driver_source().as_bytes()
}
