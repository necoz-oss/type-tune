//! Metadata-only implementation probes for imports that Native can identify.
//!
//! ```text
//! resolution_boundary/
//!   mod.rs         entry point and Boundary state
//!   traversal.rs   dependency walk and source authorization
//!   package.rs     package metadata targets
//!   probe.rs       filesystem probes and diagnostics
//!   references.rs  triple-slash directive classification
//!   identity.rs    path identity helpers
//!   limits.rs      declaration traversal resource bounds
//! ```

mod identity;
mod limits;
mod package;
mod probe;
mod references;
mod traversal;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
};

use probe::{ProbeMetadata, bridge_guidance};
use references::declaration_has_unsupported_reference;

use crate::{
    Result, TypeTuneError, config::ProjectConfig, parser::parse_source, vue::AnalyzedSource,
};

pub(super) fn check_import_boundaries(
    files: &[(String, String)],
    analyzed: &[AnalyzedSource],
    config: &ProjectConfig,
    include_generated: bool,
) -> Result<()> {
    let mut boundary = Boundary {
        config,
        included: files.iter().map(|(path, _)| path.as_str()).collect(),
        include_generated,
        declarations: BTreeSet::new(),
        pending: Vec::new(),
        total_declaration_bytes: 0,
        metadata_cache: HashMap::new(),
    };

    for source in analyzed {
        boundary.check(
            &config.project_root.join(&source.path),
            source.parsed.dependency_specifiers(),
        )?;
    }

    while let Some(path) = boundary.pending.pop() {
        let text = boundary.read_declaration(&path)?;
        if declaration_has_unsupported_reference(&text) {
            return Err(TypeTuneError::new(format!(
                "Native resolution cannot verify reference directives in declaration {}. {}",
                path.display(),
                bridge_guidance(&boundary.config.project_path),
            )));
        }
        boundary.check(&path, parse_source(&text)?.dependency_specifiers())?;
    }
    Ok(())
}

struct Boundary<'a> {
    config: &'a ProjectConfig,
    included: HashSet<&'a str>,
    include_generated: bool,
    declarations: BTreeSet<PathBuf>,
    pending: Vec<PathBuf>,
    total_declaration_bytes: u64,
    metadata_cache: HashMap<PathBuf, Option<ProbeMetadata>>,
}
