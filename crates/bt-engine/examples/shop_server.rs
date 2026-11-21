//! A tiny shop API to try plans against.
//!
//!     cargo run -p bt-engine --example shop_server            (listens on 127.0.0.1:8080)
//!
//! The engine tests start the same server on a free port (`tests/common/shop.rs`).

#[path = "../tests/common/shop.rs"]
mod shop;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080")
        .await
        .expect("port 8080 is in use");
    println!("shop server on http://127.0.0.1:8080");
    shop::serve(listener).await;
}
