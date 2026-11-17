//! Sibling git status reads stay clean while another process in the
//! same test run poisons its own `PATH` with a failing git wrapper.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Barrier};
use std::thread;

use kanban_app::WorkspaceGitObserver;
use kanban_service::git_observer::LocalWorkspaceGitObserver;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "init.defaultBranch")
        .env("GIT_CONFIG_VALUE_0", "master")
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {:?} in {}", args, dir.display());
}

fn init_repo(dir: &Path) -> String {
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "Test"]);
    fs::write(dir.join("README.md"), "seed\n").expect("the seed file is written");
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "initial"]);
    dir.to_str().expect("the path is UTF-8").to_owned()
}

#[test]
fn sibling_git_status_reads_survive_concurrent_path_poisoning() {
    let barrier = Arc::new(Barrier::new(2));
    // Cargo hands every integration test the absolute path of each
    // binary target it may spawn, whatever the build layout, so the
    // probe is never found by scanning a directory.
    let probe = env!("CARGO_BIN_EXE_git_observer_failed_status");

    let poisoner = thread::spawn({
        let barrier = barrier.clone();
        let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
        move || {
            barrier.wait();
            let status = Command::new(probe)
                .arg(dir.path())
                .status()
                .expect("the failure-mode probe runs");
            assert!(
                status.success(),
                "the failure-mode probe must pass in its own process"
            );
        }
    });

    let sibling = thread::spawn({
        let barrier = barrier.clone();
        move || {
            barrier.wait();
            let dir = kanban_scratch::tempdir().expect("a scratch directory is available");
            let repository = init_repo(dir.path());
            let snapshot = LocalWorkspaceGitObserver.observe(&repository, &repository);
            assert!(snapshot.present);
            assert_eq!(
                snapshot.working_tree_clean,
                Some(true),
                "sibling git status reads must stay clean when PATH is not theirs to poison"
            );
        }
    });

    poisoner
        .join()
        .expect("the failure-mode probe thread completes");
    sibling.join().expect("the sibling git thread completes");
}
