//! The sweep command, run as `just check` runs it: a directory that
//! tests made and a killed run left behind is gone afterwards, and
//! nothing else is.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

const HOUR: Duration = Duration::from_secs(60 * 60);

/// A directory whose last change was `age` ago.
fn directory_aged(root: &Path, name: &str, age: Duration) -> std::path::PathBuf {
    let path = root.join(name);
    fs::create_dir(&path).unwrap();
    fs::write(path.join("kanban.sqlite"), b"data").unwrap();
    fs::File::open(&path)
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
    path
}

fn sweep_command(arguments: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sweep-scratch"))
        .args(arguments)
        .output()
        .expect("the sweep command runs")
}

#[test]
fn the_sweep_command_removes_only_stale_prefixed_directories() {
    let root = kanban_scratch::tempdir().unwrap();
    let stale = directory_aged(root.path(), "kanban-test-stale", 25 * HOUR);
    let young = directory_aged(root.path(), "kanban-test-young", 23 * HOUR);
    let other = directory_aged(root.path(), "some-other-run", 100 * 24 * HOUR);

    let output = sweep_command(&[root.path()]);

    assert!(output.status.success(), "{output:?}");
    assert!(!stale.exists(), "a day-old scratch directory is left");
    assert!(young.is_dir(), "a younger scratch directory was removed");
    assert!(other.is_dir(), "a directory without the prefix was removed");
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(report.contains("kanban-test-stale"), "{report}");
    assert!(!report.contains("kanban-test-young"), "{report}");
}

#[test]
fn the_sweep_command_succeeds_when_nothing_is_stale() {
    let root = kanban_scratch::tempdir().unwrap();
    let young = directory_aged(root.path(), "kanban-test-young", HOUR);

    let output = sweep_command(&[root.path()]);

    assert!(output.status.success(), "{output:?}");
    assert!(young.is_dir());
}

#[test]
fn the_sweep_command_fails_for_a_directory_it_cannot_read() {
    let root = kanban_scratch::tempdir().unwrap();

    let output = sweep_command(&[&root.path().join("absent")]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("absent"));
}
