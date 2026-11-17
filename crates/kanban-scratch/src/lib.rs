//! Scratch directories for tests.
//!
//! Every database or data directory a test uses lives in a directory
//! the test made here, so every one carries the same name prefix. A
//! run that is killed skips its cleanup; the prefix is how [`sweep`]
//! finds what it left behind, and nothing without the prefix is ever
//! touched.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub use tempfile::TempDir;

/// The name every scratch directory starts with.
pub const PREFIX: &str = "kanban-test-";

/// How old a scratch directory must be before a sweep treats it as left
/// behind by a killed run. A live run never takes this long.
pub const STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// A short root for tests that bind a Unix socket. macOS's default
/// temporary directory is too long for a socket path to fit in.
pub const SHORT_ROOT: &str = "/tmp";

/// What a sweep did.
#[derive(Debug, Default)]
pub struct Swept {
    /// Directories the sweep removed.
    pub removed: Vec<PathBuf>,
    /// Directories it meant to remove and could not, with the reason.
    pub failed: Vec<(PathBuf, io::Error)>,
}

/// A fresh scratch directory in the system temporary directory,
/// removed when the value drops, on pass or fail.
pub fn tempdir() -> io::Result<TempDir> {
    tempdir_in(std::env::temp_dir())
}

/// A fresh scratch directory inside `parent`, removed when the value
/// drops.
pub fn tempdir_in(parent: impl AsRef<Path>) -> io::Result<TempDir> {
    tempfile::Builder::new().prefix(PREFIX).tempdir_in(parent)
}

/// The directories scratch directories are made in: the system
/// temporary directory, and [`SHORT_ROOT`] when that is another place.
pub fn scratch_roots() -> Vec<PathBuf> {
    let system = std::env::temp_dir();
    let short = PathBuf::from(SHORT_ROOT);
    let same = matches!(
        (system.canonicalize(), short.canonicalize()),
        (Ok(system), Ok(short)) if system == short
    );
    if same || !short.is_dir() {
        vec![system]
    } else {
        vec![system, short]
    }
}

/// Remove every directory directly inside `root` whose name starts
/// with [`PREFIX`] and whose last change is more than `stale_after`
/// before `now`. Files, links, and anything without the prefix are left
/// alone, however old. A directory that cannot be removed is reported
/// in the result, not treated as the end of the sweep.
pub fn sweep(root: &Path, stale_after: Duration, now: SystemTime) -> io::Result<Swept> {
    let mut swept = Swept::default();
    for entry in std::fs::read_dir(root)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(failure) => {
                swept.failed.push((root.to_owned(), failure));
                continue;
            }
        };
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(PREFIX))
        {
            continue;
        }
        let path = entry.path();
        // The entry's own metadata: a link to a directory is not one.
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(failure) if failure.kind() == io::ErrorKind::NotFound => continue,
            Err(failure) => {
                swept.failed.push((path, failure));
                continue;
            }
        };
        if !metadata.file_type().is_dir() {
            continue;
        }
        let stale = metadata
            .modified()
            .ok()
            .and_then(|changed| now.duration_since(changed).ok())
            .is_some_and(|age| age > stale_after);
        if !stale {
            continue;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => swept.removed.push(path),
            Err(failure) if failure.kind() == io::ErrorKind::NotFound => {}
            Err(failure) => swept.failed.push((path, failure)),
        }
    }
    Ok(swept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A sweep root the test owns, itself prefixed like every scratch directory.
    fn root() -> TempDir {
        tempfile::Builder::new()
            .prefix(PREFIX)
            .tempdir()
            .expect("a sweep root is available")
    }

    fn later_by(age: Duration) -> SystemTime {
        SystemTime::now() + age
    }

    #[test]
    fn a_scratch_directory_name_starts_with_the_prefix_in_the_system_temporary_directory() {
        let dir = tempdir().expect("a scratch directory is made");

        let name = dir.path().file_name().unwrap().to_str().unwrap().to_owned();
        assert!(name.starts_with("kanban-test-"), "{name}");
        assert_eq!(dir.path().parent().unwrap(), std::env::temp_dir());
    }

    #[test]
    fn a_scratch_directory_can_be_made_inside_a_chosen_parent() {
        let parent = root();

        let dir = tempdir_in(parent.path()).expect("a scratch directory is made");

        assert_eq!(dir.path().parent().unwrap(), parent.path());
        assert!(
            dir.path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(PREFIX)
        );
    }

    #[test]
    fn a_scratch_directory_is_removed_when_it_drops() {
        let dir = tempdir().expect("a scratch directory is made");
        let path = dir.path().to_owned();
        fs::write(path.join("kanban.sqlite"), b"data").unwrap();

        drop(dir);

        assert!(!path.exists());
    }

    #[test]
    fn a_scratch_directory_is_removed_when_its_test_panics() {
        let (sender, receiver) = std::sync::mpsc::channel();

        let outcome = std::panic::catch_unwind(move || {
            let dir = tempdir().expect("a scratch directory is made");
            sender.send(dir.path().to_owned()).unwrap();
            panic!("the test failed");
        });

        assert!(outcome.is_err());
        assert!(!receiver.recv().unwrap().exists());
    }

    #[test]
    fn a_stale_prefixed_directory_is_removed_with_its_contents() {
        let root = root();
        let stale = root.path().join("kanban-test-abc123");
        fs::create_dir_all(stale.join("nested")).unwrap();
        fs::write(stale.join("nested/kanban.sqlite"), b"data").unwrap();

        let swept = sweep(root.path(), STALE_AFTER, later_by(STALE_AFTER * 2)).unwrap();

        assert!(!stale.exists());
        assert_eq!(swept.removed, vec![stale]);
        assert!(swept.failed.is_empty());
    }

    #[test]
    fn a_prefixed_directory_younger_than_the_age_is_kept() {
        let root = root();
        let young = root.path().join("kanban-test-young");
        fs::create_dir(&young).unwrap();

        let just_inside = STALE_AFTER - Duration::from_secs(60);
        let swept = sweep(root.path(), STALE_AFTER, later_by(just_inside)).unwrap();

        assert!(young.is_dir());
        assert!(swept.removed.is_empty());
    }

    #[test]
    fn a_directory_without_the_prefix_is_kept_however_old() {
        let root = root();
        let others = [
            "kanban-prod",
            "kanban-tests-abc",
            "kanban-test",
            "other-kanban-test-abc",
            "Kanban-Test-abc",
            "tmp.kanban-test-abc",
            "kanban-installed-abc",
        ];
        for name in others {
            fs::create_dir(root.path().join(name)).unwrap();
        }

        let swept = sweep(root.path(), STALE_AFTER, later_by(STALE_AFTER * 100)).unwrap();

        for name in others {
            assert!(root.path().join(name).is_dir(), "{name} was removed");
        }
        assert!(swept.removed.is_empty());
    }

    #[test]
    fn a_prefixed_file_is_kept_because_only_directories_are_swept() {
        let root = root();
        let file = root.path().join("kanban-test-notes");
        fs::write(&file, b"keep").unwrap();

        sweep(root.path(), STALE_AFTER, later_by(STALE_AFTER * 2)).unwrap();

        assert_eq!(fs::read(&file).unwrap(), b"keep");
    }

    #[test]
    fn a_prefixed_link_is_never_followed_or_removed() {
        let root = root();
        let target = root.path().join("precious");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("file"), b"keep").unwrap();
        let link = root.path().join("kanban-test-link");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        sweep(root.path(), STALE_AFTER, later_by(STALE_AFTER * 2)).unwrap();

        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(fs::read(target.join("file")).unwrap(), b"keep");
    }

    #[test]
    fn the_scratch_roots_name_the_system_temporary_directory_and_the_short_root_once() {
        let roots = scratch_roots();

        assert_eq!(roots[0], std::env::temp_dir());
        let short = Path::new(SHORT_ROOT).canonicalize().unwrap();
        let naming_short = roots
            .iter()
            .filter(|root| root.canonicalize().is_ok_and(|root| root == short))
            .count();
        assert_eq!(naming_short, 1, "{roots:?}");
    }

    #[test]
    fn a_sweep_of_a_missing_root_is_an_error() {
        let root = root();

        let swept = sweep(&root.path().join("absent"), STALE_AFTER, SystemTime::now());

        assert!(swept.is_err());
    }
}
