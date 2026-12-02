//! The one Playwright version bt speaks: its embedded client is built from it, and a browser
//! server must run the same major and minor version.

/// The Playwright release of `playwright-client.js`. Changing it means rebuilding the bundle
/// with `tools/playwright-client/build.sh` and the flow types with `build-types.js` there.
pub const PLAYWRIGHT: &str = "1.65.1";

/// Where `bt browser install` downloads the pinned `playwright-core` from.
pub const PLAYWRIGHT_TARBALL: &str =
    "https://registry.npmjs.org/playwright-core/-/playwright-core-1.65.1.tgz";

/// The npm registry's `dist.integrity` of [`PLAYWRIGHT_TARBALL`]: the SHA-512 of the file,
/// in base64. The download is refused when it differs.
pub const PLAYWRIGHT_INTEGRITY: &str = "sha512-hqPpz7blSMPxWVdoeE1yiBSzXsKiVOd2k+kjCvmUywD2GPO2Dd9HfcWnq9NN0GHbNZDFgZ9JfBFr+X5/BLo0qw==";

/// The `User-Agent` of the WebSocket handshake. A Playwright server compares its version with
/// the one named here and refuses another major.minor with a message saying both.
pub fn user_agent() -> String {
    format!("Playwright/{PLAYWRIGHT} (breaktest)")
}
