//! Versioned compiler evidence. Source authorization and rewrite decisions belong to Rust.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{Result, TypeTuneError, hash::sha256};

const PROTOCOL: &str = "type-tune.compiler-resolution.v2";
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;
const MAX_SOURCES: usize = 20_000;
const MAX_EDGES: usize = 100_000;
const TIMEOUT: Duration = Duration::from_secs(120);

/// Resolution contract shared by the CLI and reviewable plans.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResolutionMode {
    /// Resolve and analyze with the Rust pipeline.
    #[default]
    Native,
    /// Require and reconcile evidence from the project-local TypeScript program.
    CompilerBridge,
}

impl ResolutionMode {
    /// Returns the spelling used by the CLI and plan format.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::CompilerBridge => "compiler-bridge",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    protocol: &'static str,
    root: &'a Path,
    project: &'a Path,
    compiler: &'a Path,
    include_generated: bool,
    validate: bool,
    include_duplicates: bool,
    max_sources: usize,
    max_edges: usize,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum Response {
    Complete(Evidence),
    Rejected { protocol: String, message: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Evidence {
    protocol: String,
    compiler_version: String,
    mode: u8,
    sources: Vec<Source>,
    pub edges: Vec<Edge>,
    metadata: Vec<(PathBuf, String)>,
    timings: Timings,
    peak_rss_ki_b: u64,
    #[serde(default)]
    pub duplicate_groups: Vec<crate::model::StructuralDuplicateGroup>,
    #[serde(default)]
    pub duplicate_function_groups: Vec<crate::model::DuplicateFunctionGroup>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    logical: PathBuf,
    canonical: PathBuf,
    role: Role,
    hash: String,
    outgoing: usize,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Role {
    Declaration,
    Implementation,
}

#[derive(Deserialize, Serialize, PartialOrd, Ord, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edge {
    pub from: PathBuf,
    pub specifier: String,
    pub kind: EdgeKind,
    pub to: PathBuf,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum EdgeKind {
    Import,
    Export,
    ImportType,
    Reference,
    TypeReference,
    LibReference,
    Unsupported,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Timings {
    startup: u64,
    compiler_load: u64,
    config: u64,
    program: u64,
    graph: u64,
    #[serde(default)]
    duplicate_analysis: u64,
    #[serde(default)]
    duplicate_function_analysis: u64,
    #[serde(default)]
    duplicate_function_heap_delta_bytes: i64,
}

pub(crate) fn reject(message: impl std::fmt::Display) -> TypeTuneError {
    TypeTuneError::new(format!("Compiler resolution bridge: {message}"))
}

pub(crate) fn project_path(project: &Path) -> Result<PathBuf> {
    let path = dunce_path(project.canonicalize().map_err(reject)?);
    if project.extension().and_then(|value| value.to_str()) != Some("json")
        || path.extension().and_then(|value| value.to_str()) != Some("json")
    {
        return Err(reject("the project configuration must be a JSON file."));
    }
    // serde_json must not silently replace unrepresentable source identities.
    if path.to_str().is_none() {
        return Err(reject("the project configuration path must be UTF-8."));
    }
    Ok(path)
}

pub(crate) fn run(
    project: &Path,
    include_generated: bool,
    validate: bool,
    include_duplicates: bool,
) -> Result<Evidence> {
    let root = project
        .parent()
        .ok_or_else(|| reject("missing project directory"))?;
    let compiler = root
        .ancestors()
        .map(|dir| dir.join("node_modules/typescript/lib/typescript.js"))
        .find(|path| path.is_file())
        .ok_or_else(|| reject("install TypeScript 4.9, 5.5, 5.8, or 6.0 in the project (npm install -D typescript)."))?;
    let directory = tempfile::tempdir().map_err(reject)?;
    let script = directory.path().join("compiler-resolution.mjs");
    fs::write(&script, include_str!("../bridge/compiler-resolution.mjs")).map_err(reject)?;
    let request = serde_json::to_vec(&Request {
        protocol: PROTOCOL,
        root,
        project,
        compiler: &compiler,
        include_generated,
        validate,
        include_duplicates,
        max_sources: MAX_SOURCES,
        max_edges: MAX_EDGES,
    })
    .map_err(reject)?;
    let node = std::env::var_os("TYPE_TUNE_NODE").unwrap_or_else(|| "node".into());
    let mut child = Command::new(&node)
        .arg(&script)
        .current_dir(root)
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            reject(format!(
                "install Node.js or set TYPE_TUNE_NODE to its executable: {error}"
            ))
        })?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let input = thread::spawn(move || stdin.write_all(&request));
    let out = thread::spawn(move || read_bounded(stdout));
    let err = thread::spawn(move || read_bounded(stderr));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(5)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(reject(match result {
                    Err(error) => error.to_string(),
                    _ => "compiler process timed out.".into(),
                }));
            }
        }
    };
    while !(input.is_finished() && out.is_finished() && err.is_finished()) {
        if started.elapsed() >= TIMEOUT {
            return Err(reject("compiler protocol streams did not close."));
        }
        thread::sleep(Duration::from_millis(5));
    }
    let stdout = collect(out)?;
    let stderr = collect(err)?;
    if !status.success() {
        return Err(reject(format!(
            "Node.js exited with {status}: {}",
            String::from_utf8_lossy(&stderr[..stderr.len().min(8192)])
        )));
    }
    // Decode the protocol before checking stdin so malformed replacement processes get a
    // useful diagnostic even when they exit without consuming the request.
    let response: Response = serde_json::from_slice(&stdout).map_err(|error| {
        reject(format!(
            "malformed or incomplete compiler response: {error}"
        ))
    })?;
    input
        .join()
        .map_err(|_| reject("input writer stopped"))?
        .map_err(reject)?;
    match response {
        Response::Complete(evidence) if evidence.protocol == PROTOCOL => {
            evidence.check_limits()?;
            if std::env::var_os("TYPE_TUNE_BRIDGE_TIMINGS").is_some() {
                eprintln!(
                    "type-tune bridge process_ms={} phases_ms={} peak_rss_kib={}",
                    started.elapsed().as_millis(),
                    serde_json::to_string(&evidence.timings).expect("serializable timings"),
                    evidence.peak_rss_ki_b,
                );
            }
            Ok(evidence)
        }
        Response::Rejected { protocol, message } if protocol == PROTOCOL => Err(reject(message)),
        _ => Err(reject("unexpected protocol version.")),
    }
}

fn read_bounded(stream: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream.take(MAX_OUTPUT + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn collect(reader: thread::JoinHandle<std::io::Result<Vec<u8>>>) -> Result<Vec<u8>> {
    let bytes = reader
        .join()
        .map_err(|_| reject("output reader stopped"))?
        .map_err(reject)?;
    if bytes.len() as u64 > MAX_OUTPUT {
        return Err(reject("compiler response exceeded the output limit."));
    }
    Ok(bytes)
}

impl Evidence {
    fn check_limits(&self) -> Result<()> {
        let version = self.compiler_version.split('.').collect::<Vec<_>>();
        let supported = matches!(
            version.as_slice(),
            ["4", "9", _] | ["5", "5" | "8", _] | ["6", "0", _]
        ) && version[2].parse::<u32>().is_ok();
        if !supported
            || !matches!(self.mode, 1 | 2 | 3 | 99 | 100)
            || (self.mode == 100 && version[0] == "4")
        {
            return Err(reject(
                "unsupported compiler version or module resolution mode.",
            ));
        }
        if self.sources.is_empty()
            || self.sources.len() > MAX_SOURCES
            || self.metadata.len() > MAX_SOURCES * 2
            || self.edges.len() > MAX_EDGES
        {
            return Err(reject("invalid compiler graph size."));
        }
        Ok(())
    }

    pub(crate) fn implementation_sources(
        &self,
        root: &Path,
        include_generated: bool,
    ) -> Result<BTreeMap<PathBuf, (String, String)>> {
        let mut members = BTreeSet::new();
        let mut outgoing = BTreeMap::new();
        for edge in &self.edges {
            *outgoing.entry(&edge.from).or_insert(0) += 1;
        }
        let mut files = BTreeMap::new();
        for source in &self.sources {
            let path = &source.logical;
            if outgoing.get(path).copied().unwrap_or_default() != source.outgoing {
                return Err(reject(format!(
                    "incomplete compiler edge inventory for {}.",
                    path.display()
                )));
            }
            if !path.is_absolute() || !members.insert(path) || !valid_digest(&source.hash) {
                return Err(reject("invalid or duplicate compiler source identity."));
            }
            let canonical = dunce_path(path.canonicalize().map_err(reject)?);
            if canonical != source.canonical || !canonical.is_file() {
                return Err(reject(format!(
                    "source identity changed: {}",
                    path.display()
                )));
            }
            let is_declaration = |path: &Path| {
                path.to_str().is_some_and(|path| {
                    [".d.ts", ".d.mts", ".d.cts"]
                        .iter()
                        .any(|suffix| path.ends_with(suffix))
                })
            };
            if source.role == Role::Declaration {
                if !is_declaration(path) || !is_declaration(&canonical) {
                    return Err(reject(format!(
                        "invalid declaration identity: {}",
                        path.display()
                    )));
                }
                continue;
            }
            let relative = authorize_implementation(root, path, include_generated)?;
            if is_declaration(path) || canonical != *path {
                return Err(reject(format!(
                    "unsupported implementation identity: {}",
                    path.display()
                )));
            }
            let buffer = fs::read_to_string(path).map_err(reject)?;
            let source_text = buffer.strip_prefix('\u{feff}').unwrap_or(&buffer);
            if sha256(source_text) != source.hash {
                return Err(reject(format!(
                    "source changed during resolution: {relative}"
                )));
            }
            files.insert(path.clone(), (relative, buffer));
        }
        if files.is_empty()
            || self.edges.iter().any(|edge| {
                !members.contains(&edge.from)
                    || !members.contains(&edge.to)
                    || edge.specifier.is_empty()
            })
        {
            return Err(reject(
                "incomplete compiler source inventory or edge endpoints.",
            ));
        }
        Ok(files)
    }

    pub(crate) fn fingerprint(&mut self, root: &Path, project: &Path) -> Result<String> {
        self.sources
            .sort_by(|left, right| left.logical.cmp(&right.logical));
        self.edges.sort();
        self.metadata.sort();
        if self
            .metadata
            .windows(2)
            .any(|window| window[0].0 == window[1].0)
            || self.metadata.iter().any(|(path, hash)| {
                !path.is_absolute()
                    || path.extension().and_then(|extension| extension.to_str()) != Some("json")
                    || !valid_digest(hash)
            })
        {
            return Err(reject("invalid compiler configuration inputs."));
        }
        if !self.metadata.iter().any(|(path, _)| path == project) {
            return Err(reject(
                "compiler omitted the selected configuration from its input inventory.",
            ));
        }
        // Keep project-local evidence relative while distinguishing external declarations.
        let identity = |path: &Path| match path.strip_prefix(root) {
            Ok(relative) => ("project", relative.to_string_lossy().replace('\\', "/")),
            Err(_) => ("external", path.to_string_lossy().replace('\\', "/")),
        };
        let sources = self
            .sources
            .iter()
            .map(|source| {
                (
                    identity(&source.logical),
                    identity(&source.canonical),
                    &source.role,
                    &source.hash,
                )
            })
            .collect::<Vec<_>>();
        let edges = self
            .edges
            .iter()
            .map(|edge| {
                (
                    identity(&edge.from),
                    identity(&edge.to),
                    edge.kind,
                    &edge.specifier,
                )
            })
            .collect::<Vec<_>>();
        let metadata = self
            .metadata
            .iter()
            .map(|(path, hash)| (identity(path), hash))
            .collect::<Vec<_>>();
        serde_json::to_string(&(
            PROTOCOL,
            &self.compiler_version,
            self.mode,
            sources,
            edges,
            metadata,
        ))
        .map(|json| sha256(&json))
        .map_err(reject)
    }
}

pub(crate) fn authorize_implementation(
    root: &Path,
    path: &Path,
    include_generated: bool,
) -> Result<String> {
    let relative = path
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .map(|path| path.replace('\\', "/"))
        .ok_or_else(|| {
            reject(format!(
                "implementation source is outside the project boundary: {}",
                path.display()
            ))
        })?;
    #[cfg(unix)]
    if path.to_str().is_some_and(|path| path.contains('\\')) {
        return Err(reject(
            "implementation paths containing literal backslashes are unsupported.",
        ));
    }
    let normalized = crate::path::normalize_project_path(&relative)?;
    if normalized != relative
        || relative.contains(['?', '#', ':'])
        || relative.chars().any(char::is_control)
        || !(relative.ends_with(".ts") || relative.ends_with(".tsx"))
        || relative.ends_with(".d.ts")
        || path.components().any(|part| {
            ["node_modules", ".git", "bower_components", "jspm_packages"]
                .iter()
                .any(|segment| {
                    part.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(segment)
                })
        })
        || (!include_generated
            && (relative
                .split('/')
                .any(|part| matches!(part, "generated" | "__generated__"))
                || relative.ends_with(".generated.ts")
                || relative.ends_with(".generated.tsx")))
    {
        return Err(reject(format!(
            "unauthorized or unsupported implementation source: {relative}"
        )));
    }
    Ok(relative)
}

pub(crate) fn valid_digest(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

// Node and the compiler use ordinary Win32 paths; Rust canonicalization returns verbatim paths.
pub(crate) fn dunce_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(value) = path.to_str() {
        if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(disk) = value.strip_prefix(r"\\?\") {
            return PathBuf::from(disk);
        }
    }
    path
}
