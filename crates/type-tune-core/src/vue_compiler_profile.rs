//! Verification of one isolated Vue compiler analysis profile, not project build semantics.

use std::{
    fs::File,
    io::{Read, Seek, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use sha2::{Digest, Sha256};

/// SHA-256 of the only supported `@vue/compiler-dom` 3.5.45 browser artifact.
pub const ARTIFACT_HASH: &str = "658d5b54498be5e13b6c4b59231834afe6458a52c7b64797bcaa60a85e00e4e6";
/// Package path of the pinned compiler artifact.
pub const COMPILER_IDENTITY: &str = "@vue/compiler-dom/dist/compiler-dom.global.prod.js";
/// Version associated with [`ARTIFACT_HASH`].
pub const COMPILER_VERSION: &str = "3.5.45";
/// Fixed analysis profile identifier.
pub const PROFILE_ID: &str = "vue-dom-3.5.45-function-typescript-v1";
/// Default delimiters required by the supported profile.
pub const PROFILE_DELIMITERS: [&str; 2] = ["{{", "}}"];
const MAX_ARTIFACT_BYTES: u64 = 100_000;
const EXPECTED_OUTPUT: &[u8] = b"type-tune-vue-profile-1\n";
const PROBE: &str = r#"
const fs = require('node:fs');
const vm = require('node:vm');
if (Number(process.versions.node.split('.')[0]) < 22) process.exit(22);
const compiler = {};
vm.runInNewContext(fs.readFileSync(0, 'utf8'), compiler, { timeout: 1000 });
const source = "<p>[[ ({} as import('./model').Person).name ]]</p>";
const compile = delimiters => compiler.VueCompilerDOM.compile(source, {
  mode: 'function', delimiters, expressionPlugins: ['typescript'],
  nodeTransforms: [], directiveTransforms: {}
}).code;
const standard = compile(['{{', '}}']);
const custom = compile(['[[', ']]']);
if (standard.includes('_toDisplayString(') ||
    !custom.includes("_toDisplayString(({} as import('./model').Person).name)")) process.exit(23);
process.stdout.write('type-tune-vue-profile-1\n');
"#;

/// A report about a single invocation. It is not a reusable attestation.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VueCompilerProfileReport {
    /// `verified`, `unsupported`, or `unverified`.
    pub status: &'static str,
    /// Identity of the only supported artifact.
    pub compiler: &'static str,
    /// Version associated with the pinned artifact digest.
    pub version: &'static str,
    /// SHA-256 of the supported artifact.
    pub artifact_sha256: &'static str,
    /// Fixed profile identifier; its options are defined by Type Tune.
    pub profile: &'static str,
    /// Delimiters explicitly passed to the primary probe.
    pub delimiters: [&'static str; 2],
    /// Expression plugin explicitly passed to the probe.
    pub expression_plugins: [&'static str; 1],
    /// Compiler output mode explicitly passed to the probe.
    pub mode: &'static str,
    /// No caller-provided node or directive transforms are installed.
    pub custom_transforms: bool,
    /// The probe supplies plain inline template text without preprocessing.
    pub preprocessor: &'static str,
    /// Source of the identity and options.
    pub provenance: &'static str,
    /// This verifier does not observe or authenticate a project's build.
    pub effective_project_semantics: &'static str,
    /// Deterministic explanation of the result.
    pub reasons: Vec<&'static str>,
}

fn report(status: &'static str, reason: &'static str) -> VueCompilerProfileReport {
    VueCompilerProfileReport {
        status,
        compiler: COMPILER_IDENTITY,
        version: COMPILER_VERSION,
        artifact_sha256: ARTIFACT_HASH,
        profile: PROFILE_ID,
        delimiters: PROFILE_DELIMITERS,
        expression_plugins: ["typescript"],
        mode: "function",
        custom_transforms: false,
        preprocessor: "none",
        provenance: "Type Tune pinned artifact digest and controlled compiler probe",
        effective_project_semantics: "unverified",
        reasons: vec![reason],
    }
}

/// Verify the pinned compiler bytes and probe them in a separate Node process.
///
/// Every call reads and hashes the artifact again; reports are never cached or accepted as input.
/// The caller must trust the operating system, Type Tune binary, and `node` on PATH.
#[must_use]
pub fn verify_vue_compiler_profile(artifact: &Path) -> VueCompilerProfileReport {
    verify_with_node(artifact, Path::new("node"), Duration::from_secs(10))
}

fn verify_with_node(artifact: &Path, node: &Path, timeout: Duration) -> VueCompilerProfileReport {
    let mut bytes = Vec::new();
    let Ok(file) = File::open(artifact) else {
        return report("unverified", "compiler artifact could not be read");
    };
    if file
        .take(MAX_ARTIFACT_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return report("unverified", "compiler artifact could not be read");
    }
    if bytes.len() as u64 > MAX_ARTIFACT_BYTES
        || format!("{:x}", Sha256::digest(&bytes)) != ARTIFACT_HASH
    {
        return report(
            "unsupported",
            "compiler artifact identity or version does not match the pinned profile",
        );
    }
    run_probe(&bytes, node, timeout)
}

fn run_probe(bytes: &[u8], node: &Path, timeout: Duration) -> VueCompilerProfileReport {
    let Ok(directory) = tempfile::tempdir() else {
        return report("unverified", "could not prepare isolated compiler probe");
    };
    let Ok(mut input) = tempfile::tempfile() else {
        return report("unverified", "could not prepare compiler input");
    };
    if input.write_all(bytes).is_err() || input.rewind().is_err() {
        return report("unverified", "could not prepare compiler input");
    }
    let Ok(mut output) = tempfile::tempfile() else {
        return report("unverified", "could not prepare compiler output");
    };
    let Ok(child_output) = output.try_clone() else {
        return report("unverified", "could not prepare compiler output");
    };
    let mut command = Command::new(node);
    command
        .args(["-e", PROBE])
        .current_dir(directory.path())
        .env_clear()
        .stdin(Stdio::from(input))
        .stdout(Stdio::from(child_output))
        .stderr(Stdio::null());
    if let Some(value) = std::env::var_os("PATH") {
        command.env("PATH", value);
    }
    // Windows requires SystemRoot to start many executables. No project environment is passed.
    if let Some(value) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", value);
    }
    let Ok(mut child) = command.spawn() else {
        return report("unverified", "Node.js could not be started");
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return report("unverified", "compiler probe timed out");
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return report("unverified", "compiler probe could not be monitored");
            }
        }
    };
    if status.code() == Some(22) {
        return report("unsupported", "Node.js version 22 or later is required");
    }
    if !status.success() {
        return report(
            "unverified",
            "compiler probe failed or reported unexpected behavior",
        );
    }
    let mut result = Vec::new();
    if output.rewind().is_err()
        || output.take(128).read_to_end(&mut result).is_err()
        || result != EXPECTED_OUTPUT
    {
        return report(
            "unverified",
            "compiler probe returned malformed or unexpected output",
        );
    }
    report(
        "verified",
        "pinned compiler artifact passed the controlled behavior probe; project semantics remain unknown",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_wrong_artifacts_never_verify() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            verify_vue_compiler_profile(&dir.path().join("missing")).status,
            "unverified"
        );
        let file = dir.path().join("compiler.js");
        std::fs::write(&file, "self-declared Vue 3.5.45").unwrap();
        let result = verify_vue_compiler_profile(&file);
        assert_eq!(result.status, "unsupported");
        assert_eq!(result.effective_project_semantics, "unverified");
    }

    #[cfg(unix)]
    #[test]
    fn failed_malformed_missing_and_timed_out_processes_fail_closed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("node");
        for (script, reason) in [
            (
                "#!/bin/sh\nexit 1\n",
                "compiler probe failed or reported unexpected behavior",
            ),
            (
                "#!/bin/sh\nexit 23\n",
                "compiler probe failed or reported unexpected behavior",
            ),
            (
                "#!/bin/sh\nprintf bad\n",
                "compiler probe returned malformed or unexpected output",
            ),
            ("#!/bin/sh\nexec sleep 2\n", "compiler probe timed out"),
        ] {
            std::fs::write(&executable, script).unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
            let result = run_probe(b"test", &executable, Duration::from_millis(100));
            assert_eq!(result.status, "unverified");
            assert_eq!(result.reasons, [reason]);
            assert_eq!(result.effective_project_semantics, "unverified");
        }
        let missing = run_probe(b"test", &dir.path().join("missing"), Duration::from_secs(1));
        assert_eq!(missing.status, "unverified");
        assert_eq!(missing.reasons, ["Node.js could not be started"]);
    }
}
