//! Release-profile probe: prints the data directory the shell would
//! hand its core, so integration tests can prove release builds ignore
//! the development override. It only resolves a path; it opens and
//! creates nothing.

use std::io::Write;

fn main() {
    let resolved = kanban_desktop_lib::managed_data_dir().unwrap_or_else(|failure| {
        eprintln!("{failure}");
        std::process::exit(1);
    });
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{}", resolved.display()).expect("the resolved path prints");
}
