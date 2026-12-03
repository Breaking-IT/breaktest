#!/bin/bash
# Builds the Linux packages of BreakTest Studio and bt, in containers (Docker):
#
#   tools/installer/build-linux.sh [--version <v>] [--arch arm64|x86_64] [--out <dir>]
#                                  [--cli-out <dir>] [--no-build] [--no-pacman]
#
#   --version    default: the workspace version in Cargo.toml. SemVer, translated per format
#                by version.sh (0.1.0-rc.1: deb and rpm 0.1.0~rc.1, pacman 0.1.0rc.1)
#   --arch       default: the architecture of the Docker host. The other one runs emulated
#                (on Apple silicon Docker Desktop's Rosetta makes x86_64 practical; QEMU is
#                much slower)
#   --out        default: target/installer/linux
#   --cli-out    where the standalone bt archive goes; default: target/installer/cli
#   --no-build   reuse the bt and Studio last built in this architecture's work volume
#   --no-pacman  skip the Arch Linux package (built for x86_64 only: the official archlinux
#                image is x86_64 only)
#
# Output in <out>, <version> being the SemVer without build metadata (version_file in
# version.sh; the packages inside carry the translated versions):
#   breaktest_<version>_<amd64|arm64>.deb         Debian 12+, Ubuntu 22.04+
#   breaktest-<version>-1.<x86_64|aarch64>.rpm    Fedora 36+ and other glibc 2.35+ rpm systems
#   breaktest-<version>-1-x86_64.pkg.tar.zst      Arch Linux (and Arch-based: Omarchy, ...)
# and in <cli-out> (cli-archive.sh, from the same staged bt and runtime):
#   bt-<version>-linux-<x86_64|arm64>.tar.gz      bt alone, no Studio, for any glibc 2.34+ system
#
# Containers, images and volumes are named bt-installer-*: the build image
# bt-installer-build:<arch>, the volume bt-installer-work-<arch> (sources, Cargo's target
# folder, the pnpm store: a rebuild downloads nothing), bt-installer-arch:x86_64 for makepkg.
# Downloads go to BT_INSTALLER_CACHE (default target/installer-cache) as for macOS.
# Unsigned: see "SIGNING GOES HERE" in linux/package.sh.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
LINUX="$HERE/linux"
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
OUT="$REPO/target/installer/linux"
CLI_OUT="$REPO/target/installer/cli"
NO_BUILD=false
PACMAN=true
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
    --arch) ARCH="${2:?--arch needs a value}"; shift 2 ;;
    --out) OUT="${2:?--out needs a value}"; shift 2 ;;
    --cli-out) CLI_OUT="${2:?--cli-out needs a value}"; shift 2 ;;
    --no-build) NO_BUILD=true; shift ;;
    --no-pacman) PACMAN=false; shift ;;
    -h | --help) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" | sed '$d'; exit 0 ;;
    *) fail "unknown argument $1 (see --help)" ;;
  esac
done
command -v docker >/dev/null || fail "docker is needed"
if [ -z "$VERSION" ]; then
  VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$REPO/Cargo.toml")"
  [ -n "$VERSION" ] || fail "cannot read the workspace version from Cargo.toml"
fi
version_check "$VERSION" || exit 1
step "Version $VERSION: deb and rpm $(version_deb "$VERSION"), pacman $(version_pacman "$VERSION"), files $(version_file "$VERSION")"
if [ -z "$ARCH" ]; then
  case "$(docker info --format '{{.Architecture}}')" in
    aarch64 | arm64) ARCH=arm64 ;;
    x86_64 | amd64) ARCH=x86_64 ;;
    *) fail "unknown Docker host architecture; pass --arch" ;;
  esac
fi
case "$ARCH" in
  arm64) PLATFORM=linux/arm64 ;;
  x86_64) PLATFORM=linux/amd64 ;;
  *) fail "--arch is arm64 or x86_64, not $ARCH" ;;
esac
RUST_VERSION="$(sed -n 's/^rust-version = "\(.*\)"/\1/p' "$REPO/Cargo.toml")"
[ -n "$RUST_VERSION" ] || fail "cannot read rust-version from Cargo.toml"
CACHE="${BT_INSTALLER_CACHE:-$REPO/target/installer-cache}"
mkdir -p "$CACHE" "$OUT" "$CLI_OUT"
OUT="$(cd "$OUT" && pwd)"
CLI_OUT="$(cd "$CLI_OUT" && pwd)"

IMAGE="bt-installer-build:$ARCH"
step "Preparing the build image $IMAGE ($PLATFORM, Ubuntu 22.04, Rust $RUST_VERSION)"
docker build --quiet --platform "$PLATFORM" --build-arg "RUST_IMAGE=rust:$RUST_VERSION-slim-trixie" \
  -f "$LINUX/Dockerfile.build" -t "$IMAGE" "$LINUX" >/dev/null

step "Building in the container bt-installer-build-$ARCH"
docker run --rm --name "bt-installer-build-$ARCH" --platform "$PLATFORM" \
  -v "$REPO:/repo:ro" -v "bt-installer-work-$ARCH:/work" -v "$CACHE:/cache" -v "$OUT:/out" \
  -v "$CLI_OUT:/out-cli" \
  -e VERSION="$VERSION" -e NO_BUILD="$NO_BUILD" -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
  "$IMAGE" /repo/tools/installer/linux/build-in-container.sh

if [ "$PACMAN" = true ]; then
  if [ "$ARCH" = x86_64 ]; then
    step "Building the Arch Linux package (makepkg in bt-installer-arch:x86_64)"
    docker build --quiet --platform linux/amd64 -f "$LINUX/arch/Dockerfile" -t bt-installer-arch:x86_64 \
      "$LINUX/arch" >/dev/null
    docker run --rm --name bt-installer-makepkg --platform linux/amd64 \
      -v "$REPO:/repo:ro" -v "bt-installer-work-$ARCH:/work:ro" -v "$OUT:/out" \
      -e VERSION="$VERSION" -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
      bt-installer-arch:x86_64 /repo/tools/installer/linux/arch/makepkg-in-container.sh
  else
    echo "note: no Arch Linux package for $ARCH (the official archlinux image is x86_64 only)" >&2
  fi
fi

echo >&2
echo "Built in $OUT (unsigned):" >&2
ls -l "$OUT" | grep -E '\.(deb|rpm|pkg\.tar\.zst)$' >&2 || true
ls -l "$CLI_OUT" | grep -E "bt-$(version_file "$VERSION")-linux-.*\\.tar\\.gz$" >&2 || true
