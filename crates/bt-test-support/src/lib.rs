//! Helpers the tests of several crates share: a small recording HTTP/1.1 server, a forward
//! proxy and temporary folders. Used as a dev-dependency only.

mod dir;
mod http;
mod proxy;

pub use dir::TestDir;
pub use http::{HttpServer, Request, Response};
pub use proxy::ForwardProxy;

/// A TCP port that was free a moment ago on the loopback interface.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
