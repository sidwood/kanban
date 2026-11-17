//! A real core binary for the on-demand start tests: it serves a
//! scratch data directory until a confirmed stop request, exactly like
//! the managed core.

fn main() {
    let data_dir = std::env::args()
        .nth(1)
        .expect("usage: fake-core <data-dir>");
    let core = kanban_service::serve(std::path::Path::new(&data_dir)).expect("the fake core boots");
    std::fs::write(
        std::path::Path::new(&data_dir).join("fake-core.pid"),
        std::process::id().to_string(),
    )
    .expect("the fake core reports its pid");
    core.wait_for_stop();
}
