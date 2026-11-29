//! Helpers the tests of several crates share: a small recording HTTP/1.1 server, a forward
//! proxy and temporary folders. Used as a dev-dependency only.

mod dir;
mod http;
mod proxy;

pub use dir::TestDir;
pub use http::{HttpServer, Request, Response};
pub use proxy::ForwardProxy;

/// Writes the executable script `contents` at `path` through a shell, so this process never
/// has the file open for writing. A test on another thread that starts a process at that
/// moment would carry the open file into its child until the child starts its program, and
/// running the script meanwhile fails on Linux with "Text file busy".
#[cfg(unix)]
pub fn write_script(path: &std::path::Path, contents: &str) {
    use std::io::Write;
    let mut shell = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    shell
        .stdin
        .take()
        .unwrap()
        .write_all(contents.as_bytes())
        .unwrap();
    assert!(
        shell.wait().unwrap().success(),
        "cannot write {}",
        path.display()
    );
}

/// A TCP port that was free a moment ago on the loopback interface.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
