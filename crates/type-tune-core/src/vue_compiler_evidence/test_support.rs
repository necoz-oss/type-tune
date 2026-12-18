//! Shared helpers for Vue compiler evidence unit tests.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::{VueCompilerEvidence, verified_evidence_fingerprint};

pub(super) fn pinned_compiler() -> PathBuf {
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

pub(super) fn write_vue_project(root: &Path) {
    fs::write(root.join("Card.vue"), "<template><p v-pre>x</p></template>").unwrap();
}

pub(super) fn snapshot_project(root: &Path) -> BTreeMap<String, Vec<u8>> {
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

pub(super) fn assert_fail_closed(evidence: &VueCompilerEvidence, status: &str) {
    assert_eq!(evidence.status, status, "{:?}", evidence.reasons);
    assert_eq!(evidence.effective_project_semantics, "unverified");
    assert!(verified_evidence_fingerprint(evidence).is_none());
}
