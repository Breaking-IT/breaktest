//! Shared run store for Studio and the CLI. Keep the product-facing API small.
#[cfg(windows)]
pub use breaktest_db::host_memory_bytes;
pub use breaktest_db::{Embedded, RequestTiming};

/// Version of the embedded writer recorded on new runs. The DB crate doesn't
/// expose its package version through the embedded API.
pub const VERSION: &str = "0.5.2";

#[test]
fn recorded_version_matches_locked_database() {
    let lock = include_str!("../../../Cargo.lock");
    let mut lines = lock.lines();
    lines
        .find(|line| *line == "name = \"breaktest-db\"")
        .unwrap();
    assert_eq!(lines.next().unwrap(), format!("version = \"{VERSION}\""));
}
