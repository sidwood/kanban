//! Where the shell's core keeps its data. A debug build, which is what
//! `just dev` runs, never opens the installed application's data
//! directory: it takes its own from `KANBAN_DEV_DATA_DIR`, an absolute
//! path, and refuses to start a core without one. A release build
//! ignores the variable completely. Nothing here starts a core or
//! touches a data directory: the shell only resolves a path.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::cargo_target_dir;

const VARIABLE: &str = "KANBAN_DEV_DATA_DIR";

/// The installed application's data directory under `home`, as the
/// shell derives it on this platform.
fn installed_data_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Kanban")
    } else {
        home.join(".local/share/Kanban")
    }
}

#[cfg(debug_assertions)]
mod debug_build {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use kanban_desktop_lib::managed_data_dir;

    use super::VARIABLE;

    /// Env-var tests share one lock: std::env::set_var races otherwise.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// What the shell resolves while the variable holds `value`, or is
    /// unset for `None`.
    fn resolved_with(value: Option<&str>) -> Result<PathBuf, String> {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Safety: the lock above serialises every env-writing test.
        unsafe {
            match value {
                Some(value) => std::env::set_var(VARIABLE, value),
                None => std::env::remove_var(VARIABLE),
            }
        }
        let resolved = managed_data_dir();
        // Safety: still under the lock.
        unsafe { std::env::remove_var(VARIABLE) };
        resolved
    }

    #[test]
    fn a_debug_build_serves_the_directory_the_variable_names() {
        let resolved = resolved_with(Some("/work/clone/temp/dev-data"));

        assert_eq!(resolved, Ok(PathBuf::from("/work/clone/temp/dev-data")));
    }

    #[test]
    fn a_debug_build_without_the_variable_refuses_and_names_it() {
        let refused = resolved_with(None).expect_err("no directory is chosen");

        assert!(refused.contains(VARIABLE), "{refused}");
    }

    #[test]
    fn a_debug_build_with_a_relative_path_refuses_and_names_the_variable() {
        for relative in ["temp/dev-data", "./dev-data", "dev-data", "~/dev-data", ""] {
            let refused =
                resolved_with(Some(relative)).expect_err("a relative path is not a data directory");

            assert!(refused.contains(VARIABLE), "{relative:?}: {refused}");
        }
    }

    #[test]
    fn a_refusal_never_offers_the_installed_directory() {
        let refused = resolved_with(None).expect_err("no directory is chosen");

        assert!(!refused.contains("Application Support"), "{refused}");
        assert!(!refused.contains(".local/share"), "{refused}");
    }
}

/// The probe is built in the release profile, outside the test crate
/// graph, so it carries `not(debug_assertions)`.
fn release_probe_exe() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let status = Command::new("cargo")
        .args([
            "build",
            "--release",
            "--example",
            "data-dir-probe",
            "--manifest-path",
        ])
        .arg(&manifest)
        .arg("-q")
        .status()
        .expect("the release probe builds");
    assert!(status.success(), "the release probe must compile");
    cargo_target_dir(&manifest).join("release/examples/data-dir-probe")
}

#[test]
fn a_release_build_ignores_the_variable_and_serves_the_installed_directory() {
    let probe = release_probe_exe();
    let home = kanban_scratch::tempdir().expect("a scratch home is available");
    let elsewhere = home.path().join("elsewhere");

    for value in [
        Some(elsewhere.to_str().unwrap()),
        Some("relative/dev-data"),
        Some(""),
        None,
    ] {
        let mut command = Command::new(&probe);
        command
            .env_clear()
            .env("HOME", home.path())
            .env("XDG_DATA_HOME", home.path().join(".local/share"));
        if let Some(value) = value {
            command.env(VARIABLE, value);
        }
        let output = command.output().expect("the release probe runs");

        assert!(
            output.status.success(),
            "{value:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            installed_data_dir(home.path()).display().to_string(),
            "a release build must ignore {VARIABLE}={value:?}"
        );
    }
}
