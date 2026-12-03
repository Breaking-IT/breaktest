#!/bin/bash
# Packs the standalone bt archive (bt without Studio) from an already staged bt and runtime:
#
#   tools/installer/cli-archive.sh <bt> <runtime-dir> <licenses-dir> <os> <arch> <version> <out>
#
#   <bt>            the staged bt (on macOS the app's Contents/MacOS/bt, signed)
#   <runtime-dir>   the staged runtime/ (node/, playwright-core/), as fetch-runtime.sh makes it
#   <licenses-dir>  the staged licenses/ (node/, playwright/, breaktest/)
#   <os>            linux or macos
#   <arch>          x86_64 or arm64
#   <version>       SemVer; the file name carries it without build metadata (version_file)
#   <out>           where the archive goes (created when missing)
#
# Output: <out>/bt-<version>-<os>-<arch>.tar.gz with one top folder of the same name:
#
#   bt-<version>-<os>-<arch>/bt
#   bt-<version>-<os>-<arch>/runtime/{node,playwright-core}
#   bt-<version>-<os>-<arch>/licenses/
#   bt-<version>-<os>-<arch>/LICENSE.txt       the repository's LICENSE
#
# bt finds runtime/ beside its real path (`Runtime` in crates/bt-cli/src/commands/browser/
# install.rs), so the folder works from anywhere, also through a link such as ~/.local/bin/bt.
#
# On macOS a universal bt or Node (a universal build) is thinned to <arch> with lipo; each
# slice keeps its own signature (checked with codesign). Works with GNU tar and bsdtar; the
# entries are in a fixed order, owned by 0:0, without extended attributes or AppleDouble files.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
# shellcheck source=version.sh
. "$HERE/version.sh"

fail() {
  echo "error: $*" >&2
  exit 1
}

[ $# -eq 7 ] || fail "usage: cli-archive.sh <bt> <runtime-dir> <licenses-dir> <linux|macos> <x86_64|arm64> <version> <out>"
BT="$1"
RUNTIME="$2"
LICENSES="$3"
OS="$4"
ARCH="$5"
VERSION="$6"
OUT="$7"
case "$OS" in linux | macos) ;; *) fail "<os> is linux or macos, not $OS" ;; esac
case "$ARCH" in x86_64 | arm64) ;; *) fail "<arch> is x86_64 or arm64, not $ARCH" ;; esac
version_check "$VERSION" || exit 1
[ -f "$BT" ] && [ -x "$BT" ] || fail "$BT is not an executable file"
[ -x "$RUNTIME/node/bin/node" ] || fail "$RUNTIME has no node/bin/node"
[ -d "$RUNTIME/playwright-core" ] || fail "$RUNTIME has no playwright-core/"
[ -d "$LICENSES" ] || fail "$LICENSES is not a folder"

NAME="bt-$(version_file "$VERSION")-$OS-$ARCH"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
ARCHIVE="$OUT/$NAME.tar.gz"
WORK="$(mktemp -d "$OUT/.$NAME.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
DIR="$WORK/$NAME"
mkdir "$DIR"

# cp -R copies links as links (GNU and BSD cp alike).
cp -p "$BT" "$DIR/bt"
cp -pR "$RUNTIME" "$DIR/runtime"
cp -pR "$LICENSES" "$DIR/licenses"
cp "$REPO/LICENSE" "$DIR/LICENSE.txt"
chmod -R u=rwX,go=rX "$DIR"
chmod 755 "$DIR/bt" "$DIR/runtime/node/bin/node"

if [ "$OS" = macos ]; then
  command -v lipo >/dev/null || fail "lipo is needed for a macOS archive"
  for f in "$DIR/bt" "$DIR/runtime/node/bin/node"; do
    archs="$(lipo -archs "$f")" || fail "lipo cannot read $f"
    case " $archs " in *" $ARCH "*) ;; *) fail "$f has no $ARCH slice (it has: $archs)" ;; esac
    if [ "$archs" != "$ARCH" ]; then
      lipo -thin "$ARCH" "$f" -output "$f.thin"
      mv "$f.thin" "$f"
      chmod 755 "$f"
    fi
    codesign --verify --strict "$f" || fail "the signature of $f does not verify"
  done
  # Provenance and quarantine attributes stay out of the archive.
  xattr -cr "$DIR" 2>/dev/null || true
fi

# A quick check when the archive's bt can run here.
host_arch="$(uname -m)"
case "$host_arch" in aarch64) host_arch=arm64 ;; amd64) host_arch=x86_64 ;; esac
case "$(uname -s)" in Linux) host_os=linux ;; Darwin) host_os=macos ;; *) host_os=other ;; esac
if [ "$host_os" = "$OS" ] && [ "$host_arch" = "$ARCH" ]; then
  "$DIR/bt" --version >/dev/null || fail "the archive's bt does not run"
fi

# A fixed order (a sorted list, no recursion) and owner 0:0, with GNU tar and bsdtar alike;
# gzip -n leaves the name and time out of the gzip header.
(cd "$WORK" && find "$NAME" | LC_ALL=C sort >"$WORK/list")
if tar --version 2>/dev/null | grep -q 'GNU tar'; then
  TAR_OPTS=(--owner=0 --group=0 --numeric-owner --format=gnu)
else
  TAR_OPTS=(--uid 0 --gid 0 --uname root --gname root --no-xattrs --no-mac-metadata)
fi
rm -f "$ARCHIVE"
(cd "$WORK" && COPYFILE_DISABLE=1 tar -cf - "${TAR_OPTS[@]}" --no-recursion -T list) | gzip -n >"$WORK/archive.tar.gz"
mv "$WORK/archive.tar.gz" "$ARCHIVE"
echo "  $ARCHIVE ($(du -h "$ARCHIVE" | cut -f1))" >&2
