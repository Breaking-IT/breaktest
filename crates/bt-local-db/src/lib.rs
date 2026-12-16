//! Shared run store for Studio and the CLI. Keep the product-facing API small.
#[cfg(windows)]
pub use breaktest_db::host_memory_bytes;
pub use breaktest_db::{Embedded, RequestTiming};
