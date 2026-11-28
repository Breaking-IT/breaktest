# What the installers ship besides bt and Studio, pinned. Sourced by fetch-runtime.sh.
#
# Node.js: the official binary build from https://nodejs.org/dist/, checked against the SHA-256
# below (copied from that release's SHASUMS256.txt). The 24 line ("Krypton") is LTS until
# 2028-04-30 and is the newest line Playwright 1.58 was released and tested against; it
# satisfies playwright-core's `engines` (`node >=18`). Node 26 became LTS in October 2026:
# move to it together with a Playwright release that supports it. To bump, see README.md.
NODE_VERSION=24.22.3

# The oldest macOS this Node runs on (the minos of its binary's LC_BUILD_VERSION): the .pkg
# requires at least this and the app bundle's own minimum, whichever is newer.
NODE_MACOS_MIN=13.5

# The archive of each platform shipped, by fetch-runtime.sh's <platform>-<arch> names, and
# its SHA-256.
node_archive() {
  case "$1" in
    darwin-arm64) echo "node-v$NODE_VERSION-darwin-arm64.tar.xz 1d64136c8a43d648d1b3bad10797a4c995b1ca032d2bde8799de43b37f058fe5" ;;
    darwin-x64)   echo "node-v$NODE_VERSION-darwin-x64.tar.xz 4daeec962855c1a6e66cda398a25037319dc1bbd4a0939188b3547afbbfb6490" ;;
    linux-x64)    echo "node-v$NODE_VERSION-linux-x64.tar.xz 4f2b175a6d53a5c617a80dba2676238a0688cef28c6da4eba35c7d844e66fcfb" ;;
    linux-arm64)  echo "node-v$NODE_VERSION-linux-arm64.tar.xz 6e51a2ada00f0011cc266f65d98922b403d7ad88f809ca2aa615a5fe1ce6e86c" ;;
    win-x64)      echo "node-v$NODE_VERSION-win-x64.zip e612af99f626ab415ea225af6bce5c971feb448cb5cae250bb1c3fa50c5f7d9f" ;;
    *) return 1 ;;
  esac
}

# Playwright is not pinned here. Its version, npm tarball and integrity (SHA-512) are the ones
# bt's embedded client is built from: PLAYWRIGHT, PLAYWRIGHT_TARBALL and PLAYWRIGHT_INTEGRITY
# in this file, which fetch-runtime.sh reads.
PLAYWRIGHT_PINS=crates/bt-engine/src/browser/version.rs
