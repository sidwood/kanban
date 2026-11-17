//! Every Rust test makes its scratch directories through this crate,
//! so every one carries the prefix the sweep looks for. A call that
//! reaches `tempfile` for a directory directly would leave directories
//! the sweep cannot recognise.

use std::fs;
use std::path::{Path, PathBuf};

/// Ways to make a directory without the shared prefix.
const UNPREFIXED: &[&str] = &[
    "tempfile::tempdir",
    "tempfile::TempDir",
    "TempDir::new",
    ".tempdir(",
    ".tempdir_in(",
];

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root exists")
}

fn rust_sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("a source directory is readable") {
        let path = entry.expect("a directory entry is readable").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if !matches!(name, "target" | "node_modules" | "kanban-scratch") {
                rust_sources(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn no_test_makes_a_directory_without_the_shared_prefix() {
    let root = repository_root();
    let mut sources = Vec::new();
    rust_sources(&root.join("crates"), &mut sources);
    rust_sources(&root.join("apps/desktop/src-tauri"), &mut sources);
    assert!(
        sources.len() > 100,
        "the scan found {} files",
        sources.len()
    );

    let mut offenders = Vec::new();
    for source in sources {
        let text = fs::read_to_string(&source).expect("a source file is UTF-8");
        for (index, line) in text.lines().enumerate() {
            if UNPREFIXED.iter().any(|pattern| line.contains(pattern)) {
                offenders.push(format!(
                    "{}:{}: {}",
                    source.strip_prefix(&root).unwrap().display(),
                    index + 1,
                    line.trim()
                ));
            }
        }
    }

    assert!(
        offenders.is_empty(),
        "use kanban_scratch::tempdir or tempdir_in instead:\n{}",
        offenders.join("\n")
    );
}
