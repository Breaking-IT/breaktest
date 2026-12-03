#!/bin/bash
# Builds the macOS installer: BreakTest Studio and bt in one .pkg, with browser support as a
# step of its own (the installer opens its Installation Type step on the choices).
#
#   tools/installer/build-macos.sh [--version <v>] [--arch arm64|x86_64|universal] [--out <dir>]
#                                  [--cli-out <dir>] [--no-build]
#
#   --version   default: the workspace version in Cargo.toml. SemVer: the installer's title
#               shows it; pkgbuild, the pkg-refs and the app's CFBundleShortVersionString and
#               CFBundleVersion get MAJOR.MINOR.PATCH (version_macos in version.sh)
#   --arch      default: universal when the x86_64-apple-darwin Rust target is installed,
#               else this Mac's architecture
#   --out       default: target/installer/macos
#   --cli-out   where the standalone bt archives go; default: target/installer/cli
#   --no-build  reuse the release bt and Studio app already built for that architecture
#
# Output: <out>/BreakTest-<version>-macos-<arch>.pkg (<version> without build metadata), and
# <out>/work/ with the staged app and the component packages (kept for inspection), and
# <cli-out>/bt-<version>-macos-<arm64|x86_64>.tar.gz: bt alone, no Studio (cli-archive.sh, from
# the app's signed bt and runtime; a universal build gives both, thinned with lipo). Unsigned:
# see "Signing" below and README.md.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
MACOS="$HERE/macos"
# shellcheck source=pins.sh
. "$HERE/pins.sh"
# shellcheck source=version.sh
. "$HERE/version.sh"

fail() {
  echo "error: $*" >&2
  exit 1
}
step() {
  echo "==> $*" >&2
}

VERSION=""
ARCH=""
OUT="$REPO/target/installer/macos"
CLI_OUT="$REPO/target/installer/cli"
BUILD=true
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --arch) ARCH="${2:?--arch needs a value}"; shift 2 ;;
    --out) OUT="${2:?--out needs a value}"; shift 2 ;;
    --cli-out) CLI_OUT="${2:?--cli-out needs a value}"; shift 2 ;;
    --no-build) BUILD=false; shift ;;
    -h | --help) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" | sed '$d'; exit 0 ;;
    *) fail "unknown argument $1 (see --help)" ;;
  esac
done
[ "$(uname -s)" = Darwin ] || fail "the macOS installer is built on macOS"
if [ -z "$VERSION" ]; then
  VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$REPO/Cargo.toml")"
  [ -n "$VERSION" ] || fail "cannot read the workspace version from Cargo.toml"
fi
version_check "$VERSION" || exit 1
# Numeric: what Installer and the bundle keys take (a prerelease and its release share it).
PKG_VERSION="$(version_macos "$VERSION")"
FILE_VERSION="$(version_file "$VERSION")"
step "Version $VERSION: package and bundle $PKG_VERSION, file $FILE_VERSION"
# bt and Studio state and compare this version (bt --version, Studio's updater): bt_plan::VERSION
# takes it instead of the workspace's.
export BT_RELEASE_VERSION="$VERSION"
has_target() {
  [ -d "$(rustc --print sysroot)/lib/rustlib/$1" ]
}
HOST_ARCH="$(uname -m)"
if [ -z "$ARCH" ]; then
  if has_target aarch64-apple-darwin && has_target x86_64-apple-darwin; then
    ARCH=universal
  else
    ARCH="$HOST_ARCH"
    echo "note: building for $ARCH only; a universal installer needs the aarch64-apple-darwin and x86_64-apple-darwin Rust targets" >&2
  fi
fi
case "$ARCH" in
  arm64) TRIPLES=aarch64-apple-darwin; NODE_PLATFORM=darwin-arm64; HOST_ARCHITECTURES=arm64 ;;
  x86_64) TRIPLES=x86_64-apple-darwin; NODE_PLATFORM=darwin-x64; HOST_ARCHITECTURES=x86_64 ;;
  universal) TRIPLES="aarch64-apple-darwin x86_64-apple-darwin"; NODE_PLATFORM=darwin-universal; HOST_ARCHITECTURES=arm64,x86_64 ;;
  *) fail "--arch is arm64, x86_64 or universal, not $ARCH" ;;
esac
for triple in $TRIPLES; do
  has_target "$triple" || fail "the Rust target $triple is not installed (rustup target add $triple); bt's V8 for it is downloaded by the v8 crate's build on first use"
done

# Where cargo and Tauri put their output. A build for this Mac's own architecture uses the
# plain target/release, as other builds here do, so nothing is built twice.
host_triple="$(rustc -vV | sed -n 's/^host: //p')"
bt_of() {
  if [ "$1" = "$host_triple" ]; then echo "$REPO/target/release/bt"; else echo "$REPO/target/$1/release/bt"; fi
}
if [ "$ARCH" = universal ]; then
  APP_BUILT="$REPO/target/universal-apple-darwin/release/bundle/macos/BreakTest Studio.app"
  TAURI_TARGET=(--target universal-apple-darwin)
elif [ "$TRIPLES" = "$host_triple" ]; then
  APP_BUILT="$REPO/target/release/bundle/macos/BreakTest Studio.app"
  TAURI_TARGET=()
else
  APP_BUILT="$REPO/target/$TRIPLES/release/bundle/macos/BreakTest Studio.app"
  TAURI_TARGET=(--target "$TRIPLES")
fi

if [ "$BUILD" = true ]; then
  for triple in $TRIPLES; do
    step "Building bt for $triple"
    if [ "$triple" = "$host_triple" ]; then
      (cd "$REPO" && cargo build --release --locked -p bt-cli --bin bt)
    else
      (cd "$REPO" && cargo build --release --locked -p bt-cli --bin bt --target "$triple")
    fi
  done
  step "Building BreakTest Studio (Tauri, .app only)"
  tauri="$REPO/apps/studio/node_modules/.bin/tauri"
  [ -x "$tauri" ] || fail "$tauri is missing: run pnpm install in apps/studio"
  (cd "$REPO/apps/studio" && "$tauri" build --bundles app ${TAURI_TARGET[@]+"${TAURI_TARGET[@]}"})
fi
[ -d "$APP_BUILT" ] || fail "$APP_BUILT is missing (build it, or drop --no-build)"
for triple in $TRIPLES; do
  [ -x "$(bt_of "$triple")" ] || fail "$(bt_of "$triple") is missing (build it, or drop --no-build)"
done

WORK="$OUT/work"
ROOT="$WORK/root"
APP="$ROOT/BreakTest Studio.app"
rm -rf "$WORK"
mkdir -p "$ROOT" "$WORK/pkgs" "$WORK/resources"

step "Staging the app in $APP"
# ditto keeps the bundle's modes, links and extended attributes as they are.
ditto --noextattr --noqtn "$APP_BUILT" "$APP"
# Tauri writes the version of tauri.conf.json (the workspace's); the app carries the
# installer's instead (MAJOR.MINOR.PATCH, also for a prerelease or another --version). Before
# signing: the signature seals Info.plist.
plutil -replace CFBundleShortVersionString -string "$PKG_VERSION" "$APP/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$PKG_VERSION" "$APP/Contents/Info.plist"
set -- $TRIPLES
if [ $# -eq 2 ]; then
  lipo -create "$(bt_of "$1")" "$(bt_of "$2")" -output "$APP/Contents/MacOS/bt"
else
  cp "$(bt_of "$1")" "$APP/Contents/MacOS/bt"
fi
chmod 755 "$APP/Contents/MacOS/bt"
# Node, playwright-core and the licences, in the layout bt looks for.
"$HERE/fetch-runtime.sh" "$NODE_PLATFORM" "$APP/Contents/Resources"
install -m 755 "$MACOS/uninstall.sh" "$APP/Contents/Resources/uninstall.sh"
if [ "$ARCH" = "$HOST_ARCH" ] || [ "$ARCH" = universal ]; then
  said="$("$APP/Contents/MacOS/bt" --version)" || fail "the staged bt does not run"
  [ "$said" = "bt $VERSION" ] || fail "the staged bt says '$said', not 'bt $VERSION' (built without BT_RELEASE_VERSION? rebuild, or drop --no-build)"
fi

# Signing, inside out, after every file is in place (anything added later breaks the seal):
# the Node binary, bt and Studio's executable, then the bundle. Until a Developer ID exists
# the bundle gets an ad-hoc signature, so its seal matches its contents; Node keeps the
# signature of the Node.js project.
#
# SIGNING GOES HERE: with a "Developer ID Application" identity, sign with the hardened
# runtime and a timestamp, in this order:
#   codesign --force --timestamp --options runtime --entitlements <node.entitlements> \
#     --sign "$IDENTITY" "$APP/Contents/Resources/runtime/node/bin/node"
#     (Node needs com.apple.security.cs.allow-jit and allow-unsigned-executable-memory)
#   codesign --force --timestamp --options runtime --sign "$IDENTITY" "$APP/Contents/MacOS/bt"
#     (bt embeds V8: the same JIT entitlements)
#   codesign --force --timestamp --options runtime --sign "$IDENTITY" "$APP"
step "Signing the app ad hoc (no Developer ID yet)"
# No extended attributes (provenance, quarantine): they would land in the payload as ._ files.
xattr -cr "$APP"
codesign --force --sign - "$APP/Contents/MacOS/bt"
codesign --force --sign - "$APP"
codesign --verify --strict "$APP" || fail "the staged app's signature does not verify"

step "Packing the standalone bt archive"
# bt, the runtime and the licences exactly as the signed app has them, without Studio. A
# universal build gives one archive per architecture: cli-archive.sh thins bt and Node with
# lipo (each slice keeps its signature).
if [ "$ARCH" = universal ]; then CLI_ARCHS="arm64 x86_64"; else CLI_ARCHS="$ARCH"; fi
for cli_arch in $CLI_ARCHS; do
  "$HERE/cli-archive.sh" "$APP/Contents/MacOS/bt" "$APP/Contents/Resources/runtime" \
    "$APP/Contents/Resources/licenses" macos "$cli_arch" "$VERSION" "$CLI_OUT"
done

app_min="$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$APP/Contents/Info.plist" 2>/dev/null || echo 10.13)"
MIN_MACOS="$(printf '%s\n%s\n' "$app_min" "$NODE_MACOS_MIN" | sort -t. -k1,1n -k2,2n -k3,3n | tail -1)"
PLAYWRIGHT_VERSION="$(sed -n 's/^pub const PLAYWRIGHT: &str = "\(.*\)";/\1/p' "$REPO/$PLAYWRIGHT_PINS")"

step "Building the component packages"
# The app: into /Applications, never relocated to another copy of the app the machine has
# (Installer would otherwise "upgrade" a copy it finds elsewhere, such as a build folder), and
# replaced also by an older version.
plist="$WORK/app-component.plist"
pkgbuild --analyze --root "$ROOT" "$plist" >/dev/null
plutil -replace 0.BundleIsRelocatable -bool NO "$plist"
plutil -replace 0.BundleIsVersionChecked -bool NO "$plist"
plutil -replace 0.BundleOverwriteAction -string upgrade "$plist"
scripts() {
  local dir="$WORK/scripts/$1"
  mkdir -p "$dir"
  install -m 755 "$MACOS/scripts/$1-postinstall" "$dir/postinstall"
  install -m 644 "$MACOS/scripts/common.sh" "$dir/common.sh"
  echo "$dir"
}
# The payload xz-compressed (pbzx), as Apple's own packages are: pkgbuild picks it with
# --compression latest for a --min-os-version that has it (10.10 and later). Without it the
# payload is gzip, about half as large again (85 MB instead of 56 MB for 0.0.9).
pkgbuild --quiet --root "$ROOT" --component-plist "$plist" --install-location /Applications \
  --scripts "$(scripts app)" --identifier io.breaktest.studio.pkg.app --version "$PKG_VERSION" \
  --compression latest --min-os-version "$MIN_MACOS" \
  --ownership recommended "$WORK/pkgs/app.pkg"
# The browser choices: scripts only, so they leave no receipt. Installer stops a script after
# its package's timeout, 600 seconds unless the package says otherwise: too short for 520 MB
# on a slow line, so theirs is an hour (pkgbuild has no option for it; the package is
# expanded, changed and flattened again). common.sh gives up a little earlier, so a slow
# download ends in its note rather than in a failed installation.
script_package() {
  local name="$1" expanded="$WORK/expanded-$1"
  pkgbuild --quiet --nopayload --scripts "$(scripts "$name")" \
    --identifier "io.breaktest.studio.pkg.$name" --version "$PKG_VERSION" "$WORK/$name.pkg"
  pkgutil --expand "$WORK/$name.pkg" "$expanded"
  sed -i '' 's/timeout="600"/timeout="3600"/' "$expanded/PackageInfo"
  grep -q 'timeout="3600"' "$expanded/PackageInfo" || fail "cannot set the script timeout of $name.pkg"
  pkgutil --flatten "$expanded" "$WORK/pkgs/$name.pkg"
  rm -rf "$expanded" "$WORK/$name.pkg"
}
script_package browser
script_package browser-full

step "Building the installer"
fill() {
  sed -e "s/@VERSION@/$VERSION/g" -e "s/@PKG_VERSION@/$PKG_VERSION/g" -e "s/@MIN_MACOS@/$MIN_MACOS/g" \
    -e "s/@HOST_ARCHITECTURES@/$HOST_ARCHITECTURES/g" -e "s/@NODE_VERSION@/$NODE_VERSION/g" \
    -e "s/@PLAYWRIGHT@/$PLAYWRIGHT_VERSION/g" "$1"
}
fill "$MACOS/distribution.xml" >"$WORK/distribution.xml"
for pane in welcome conclusion; do
  fill "$MACOS/resources/$pane.txt" >"$WORK/resources/$pane.txt"
done
cp "$REPO/LICENSE" "$WORK/resources/license.txt"
PKG="$OUT/BreakTest-$FILE_VERSION-macos-$ARCH.pkg"
rm -f "$PKG"
productbuild --quiet --distribution "$WORK/distribution.xml" --resources "$WORK/resources" \
  --package-path "$WORK/pkgs" "$PKG"

# SIGNING AND NOTARIZATION GO HERE: with a "Developer ID Installer" identity,
#   productsign --timestamp --sign "$INSTALLER_IDENTITY" "$PKG" "$PKG.signed" && mv "$PKG.signed" "$PKG"
#   xcrun notarytool submit "$PKG" --keychain-profile <profile> --wait
#   xcrun stapler staple "$PKG"
# Unsigned, macOS says the package is from an unidentified developer: open it with Control-click
# > Open, or allow it under System Settings > Privacy & Security.

size() {
  du -sh "$1" | cut -f1
}
echo >&2
echo "Built $PKG ($(size "$PKG"), unsigned, macOS $MIN_MACOS or later, $HOST_ARCHITECTURES)" >&2
echo "  app $(size "$APP"): bt $(size "$APP/Contents/MacOS/bt"), Node $NODE_VERSION $(size "$APP/Contents/Resources/runtime/node"), playwright-core $PLAYWRIGHT_VERSION $(size "$APP/Contents/Resources/runtime/playwright-core")" >&2
echo "$PKG"
