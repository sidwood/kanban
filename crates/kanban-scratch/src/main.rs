//! Remove the scratch directories a killed test run left behind.
//!
//! With no arguments it sweeps the directories tests make scratch
//! directories in; with arguments it sweeps just those.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::SystemTime;

use kanban_scratch::{PREFIX, STALE_AFTER, scratch_roots, sweep};

fn main() -> ExitCode {
    let given: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let roots = if given.is_empty() {
        scratch_roots()
    } else {
        given
    };
    let mut ok = true;
    for root in roots {
        match sweep(&root, STALE_AFTER, SystemTime::now()) {
            Ok(swept) => {
                for path in &swept.removed {
                    println!("kanban-scratch: removed stale {}", path.display());
                }
                for (path, failure) in &swept.failed {
                    eprintln!(
                        "kanban-scratch: could not remove {}: {failure}",
                        path.display()
                    );
                }
                println!(
                    "kanban-scratch: {} stale {PREFIX}* director{} removed from {}",
                    swept.removed.len(),
                    if swept.removed.len() == 1 { "y" } else { "ies" },
                    root.display()
                );
            }
            Err(failure) => {
                eprintln!(
                    "kanban-scratch: could not read {}: {failure}",
                    root.display()
                );
                ok = false;
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
