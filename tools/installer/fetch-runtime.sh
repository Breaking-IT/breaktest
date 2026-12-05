#!/bin/bash
# Stages the runtime the installers ship beside bt: the pinned Node (pins.sh) and the pinned
# playwright-core (crates/bt-engine/src/browser/version.rs), both checksum verified, in the
# layout bt looks for (see `Runtime` in crates/bt-cli/src/commands/browser/install.rs):
#
#   tools/installer/fetch-runtime.sh <platform> <dir>
#
#   <dir>/runtime/node/              the official Node distribution, without npm, corepack,
#                                    headers and docs (bin/node, or node.exe on Windows)
#   <dir>/runtime/playwright-core/   the npm package's contents (package.json, cli.js, ...)
#   <dir>/licenses/                  Node's (with its third-party notices), Playwright's, bt's
#
# <platform> is darwin-arm64, darwin-x64, darwin-universal (both Node builds joined into one
# universal binary with lipo), linux-x64, linux-arm64 or win-x64.
#
# Downloads are kept in BT_INSTALLER_CACHE (default: target/installer-cache, git-ignored) and
# verified again on every use: a cached file that does not match its pin is an error, never
# replaced silently. Delete it to download it again.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
# shellcheck source=pins.sh
. "$HERE/pins.sh"

usage() {
  echo "usage: fetch-runtime.sh <darwin-arm64|darwin-x64|darwin-universal|linux-x64|linux-arm64|win-x64> <dir>" >&2
  exit 2
}
[ $# -eq 2 ] || usage
PLATFORM="$1"
DEST="$2"
case "$PLATFORM" in
  darwin-universal) PARTS="darwin-arm64 darwin-x64" ;;
  darwin-arm64 | darwin-x64 | linux-x64 | linux-arm64 | win-x64) PARTS="$PLATFORM" ;;
  *) usage ;;
esac
CACHE="${BT_INSTALLER_CACHE:-$REPO/target/installer-cache}"
mkdir -p "$CACHE" "$DEST"
DEST="$(cd "$DEST" && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/bt-fetch-runtime.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

fail() {
  echo "error: $*" >&2
  exit 1
}
sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}
sha512_base64() {
  openssl dgst -sha512 -binary "$1" | openssl base64 -A
}
# Size of a folder in kB.
size_kb() {
  du -sk "$1" | cut -f1
}
mb() {
  echo "$(( ($1 + 512) / 1024 )) MB"
}

# fetch <url> <cache name> <check command...>: the cached file, downloaded first if missing.
# The check gets the file as its last argument and fails when it does not match the pin.
fetch() {
  local url="$1" name="$2"
  shift 2
  local file="$CACHE/$name"
  if [ -f "$file" ]; then
    echo "  $name: cached in $CACHE" >&2
    "$@" "$file" || fail "the cached $file does not match its pin (see above): it was changed or damaged. Delete it to download it again"
  else
    echo "  $name: downloading $url" >&2
    local partial
    partial="$(mktemp -d "$WORK/download.XXXXXX")"
    curl --fail --location --silent --show-error --retry 3 --output "$partial/$name" "$url" ||
      fail "cannot download $url"
    "$@" "$partial/$name" || fail "the download of $url does not match its pin (see above): nothing was staged"
    mv "$partial/$name" "$file"
  fi
  echo "$file"
}

check_sha256() {
  local expected="$1" file="$2" actual
  actual="$(sha256 "$file")"
  if [ "$actual" != "$expected" ]; then
    echo "  $(basename "$file"): SHA-256 $actual, expected $expected" >&2
    return 1
  fi
}

check_integrity() {
  local expected="$1" file="$2" actual
  actual="sha512-$(sha512_base64 "$file")"
  if [ "$actual" != "$expected" ]; then
    echo "  $(basename "$file"): integrity $actual, expected $expected" >&2
    return 1
  fi
}

# Unpacks the archive $1 into a new empty folder and prints the single folder inside it.
unpack() {
  local archive="$1" into
  into="$(mktemp -d "$WORK/unpack.XXXXXX")"
  case "$archive" in
    *.zip)
      # GNU tar (the tar of Git Bash on Windows) cannot read a zip. Windows' own tar.exe is
      # bsdtar, which can, but takes Windows paths; unzip and Python are the fallbacks.
      local wintar="${SYSTEMROOT:-${SystemRoot:-}}/System32/tar.exe"
      if tar --version 2>/dev/null | grep -q bsdtar; then
        tar -xf "$archive" -C "$into"
      elif command -v unzip >/dev/null; then
        unzip -q "$archive" -d "$into"
      elif [ -n "${SYSTEMROOT:-${SystemRoot:-}}" ] && command -v cygpath >/dev/null &&
        [ -f "$(cygpath -u "$wintar")" ]; then
        MSYS_NO_PATHCONV=1 "$(cygpath -u "$wintar")" -xf "$(cygpath -w "$archive")" -C "$(cygpath -w "$into")"
      elif command -v python3 >/dev/null; then
        python3 -I -m zipfile -e "$archive" "$into"
      else
        fail "cannot unpack $archive: no bsdtar, unzip or python3"
      fi
      ;;
    *)
      # GNU tar interprets the colon in a Windows drive path as a remote host.
      (cd "$(dirname "$archive")" && tar -xf "./$(basename "$archive")" -C "$into") || fail "cannot unpack $archive"
      ;;
  esac
  local top
  top="$(find "$into" -mindepth 1 -maxdepth 1)"
  [ "$(echo "$top" | wc -l | tr -d ' ')" = 1 ] && [ -d "$top" ] || fail "$archive does not hold one folder"
  echo "$top"
}

# Removes from an unpacked Node what running a script does not need: npm and corepack (and
# their launchers), C headers, man pages and docs. bin/node (node.exe) and LICENSE stay.
strip_node() {
  local node="$1"
  rm -rf "$node/lib/node_modules" "$node/include" "$node/share" \
    "$node/bin/npm" "$node/bin/npx" "$node/bin/corepack" \
    "$node/node_modules" "$node/npm" "$node/npm.cmd" "$node/npm.ps1" \
    "$node/npx" "$node/npx.cmd" "$node/npx.ps1" \
    "$node/corepack" "$node/corepack.cmd" "$node/install_tools.bat" "$node/nodevars.bat" \
    "$node/CHANGELOG.md" "$node/README.md"
  # Folders left empty (lib/ on macOS and Linux).
  find "$node" -mindepth 1 -type d -empty -delete
}

echo "Staging the runtime for $PLATFORM in $DEST:" >&2
# Staged in the work folder and moved into <dir> at the end: a failure leaves <dir> as it was.
STAGE="$WORK/stage"
mkdir -p "$STAGE/runtime" "$STAGE/licenses/node" "$STAGE/licenses/playwright" "$STAGE/licenses/breaktest"

# Node.
NODE_DIRS=""
for part in $PARTS; do
  read -r archive sum <<<"$(node_archive "$part")" || fail "no Node archive pinned for $part"
  file="$(fetch "https://nodejs.org/dist/v$NODE_VERSION/$archive" "$archive" check_sha256 "$sum")"
  NODE_DIRS="$NODE_DIRS $(unpack "$file")"
done
set -- $NODE_DIRS
NODE="$1"
before="$(size_kb "$NODE")"
strip_node "$NODE"
if [ "$PLATFORM" = darwin-universal ]; then
  strip_node "$2"
  lipo -create "$NODE/bin/node" "$2/bin/node" -output "$WORK/node-universal"
  mv "$WORK/node-universal" "$NODE/bin/node"
  chmod 755 "$NODE/bin/node"
fi
after="$(size_kb "$NODE")"
[ -f "$NODE/LICENSE" ] || fail "the Node distribution has no LICENSE"
# Where bt looks for it (`Runtime::node`): node.exe at the top on Windows, bin/node elsewhere.
case "$PLATFORM" in
  win-*) [ -f "$NODE/node.exe" ] || fail "the Node distribution has no node.exe at its top" ;;
  *) [ -x "$NODE/bin/node" ] || fail "the Node distribution has no bin/node" ;;
esac
echo "  Node $NODE_VERSION staged: $(cd "$NODE" && find . -mindepth 1 -maxdepth 1 | sed 's:^\./::' | sort | tr '\n' ' ')" >&2
mv "$NODE" "$STAGE/runtime/node"
cp "$STAGE/runtime/node/LICENSE" "$STAGE/licenses/node/LICENSE"
echo "  Node $NODE_VERSION: $(mb "$before") unpacked, $(mb "$after") staged (npm, corepack, headers and docs removed)" >&2

# playwright-core, as bt pins it.
pin() {
  sed -n "s/^pub const $1: &str *=[[:space:]]*\"\\(.*\\)\";/\\1/p;/^pub const $1: &str =\$/{n;s/^ *\"\\(.*\\)\";/\\1/p;}" "$REPO/$PLAYWRIGHT_PINS"
}
PW_VERSION="$(pin PLAYWRIGHT)"
PW_TARBALL="$(pin PLAYWRIGHT_TARBALL)"
PW_INTEGRITY="$(pin PLAYWRIGHT_INTEGRITY)"
[ -n "$PW_VERSION" ] && [ -n "$PW_TARBALL" ] && [ -n "$PW_INTEGRITY" ] ||
  fail "cannot read the Playwright pins from $PLAYWRIGHT_PINS"
file="$(fetch "$PW_TARBALL" "playwright-core-$PW_VERSION.tgz" check_integrity "$PW_INTEGRITY")"
package="$(unpack "$file")"
grep -q "\"version\": \"$PW_VERSION\"" "$package/package.json" ||
  fail "the playwright-core tarball is not version $PW_VERSION"
for name in package.json cli.js browsers.json; do
  [ -f "$package/$name" ] || fail "playwright-core has no $name"
done
mv "$package" "$STAGE/runtime/playwright-core"
echo "  playwright-core $PW_VERSION: $(mb "$(size_kb "$STAGE/runtime/playwright-core")")" >&2

# Licences.
cp "$HERE/../playwright-client/LICENSE" "$HERE/../playwright-client/NOTICE" "$STAGE/licenses/playwright/"
cp "$STAGE/runtime/playwright-core/ThirdPartyNotices.txt" "$STAGE/licenses/playwright/"
cp "$REPO/LICENSE" "$STAGE/licenses/breaktest/LICENSE"

# The staged files are read by every user of the machine.
chmod -R a+rX "$STAGE/runtime" "$STAGE/licenses"

rm -rf "$DEST/runtime" "$DEST/licenses"
mv "$STAGE/runtime" "$STAGE/licenses" "$DEST/"
echo "  runtime: $(mb "$(size_kb "$DEST/runtime")") in $DEST/runtime" >&2
