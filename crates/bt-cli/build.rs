//! Nothing binds to the symbols of `bt`, so on macOS it is linked without exporting them: the
//! export table alone was half a megabyte.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bins=-Wl,-no_exported_symbols");
    }
}
