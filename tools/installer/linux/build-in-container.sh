#!/bin/bash
# The part of build-linux.sh that runs inside the build container (Dockerfile.build). Not meant
# to be run by hand. Expects:
#
#   /repo    the repository, read-only
#   /work    a volume of its own per architecture: the copied sources, Cargo's target folder,
#            the pnpm store and the build's Node (kept, so a rebuild downloads nothing)
#   /cache   BT_INSTALLER_CACHE: the pinned Node and playwright-core (fetch-runtime.sh)
#   /out     where the staged tree and the packages go
#   /out-cli where the standalone bt archive goes (cli-archive.sh)
#   VERSION, NO_BUILD (true/false), HOST_UID, HOST_GID (owner of what lands in /out)
set -euo pipefail

fail() {
  echo "error: $*" >&2
  exit 1
}
step() {
  echo "==> $*" >&2
}

SRC=/work/src
export CARGO_TARGET_DIR=/work/target
# The checkout's .cargo/config.toml (a local compiler wrapper) is not copied; nothing else
# may wrap rustc either.
export RUSTC_WRAPPER= CARGO_BUILD_RUSTC_WRAPPER=
export BT_INSTALLER_CACHE=/cache
# bt and Studio state and compare this version (bt --version, Studio's updater): bt_plan::VERSION
# takes it instead of the workspace's.
export BT_RELEASE_VERSION="$VERSION"
. /repo/tools/installer/pins.sh

case "$(uname -m)" in
  aarch64) NODE_PLATFORM=linux-arm64 CLI_ARCH=arm64 ;;
  x86_64) NODE_PLATFORM=linux-x64 CLI_ARCH=x86_64 ;;
  *) fail "unsupported architecture $(uname -m)" ;;
esac

step "Copying the sources to $SRC"
# Without what is built or local to the checkout: targets, node_modules, the frontend's
# output, git and agent folders, and .cargo (its config names a wrapper on the host).
mkdir -p "$SRC"
rsync -a --delete \
  --exclude /.git --exclude /target --exclude '/target-*' --exclude /.cargo --exclude /.claude \
  --exclude /.bt --exclude node_modules --exclude /apps/studio/dist \
  --exclude /apps/studio/src-tauri/gen/schemas \
  /repo/ "$SRC/"

# The runtime first: it also downloads the Node the frontend build runs with.
STAGE=/work/stage
ROOT="$STAGE/root"
LIB="$ROOT/usr/lib/breaktest"
rm -rf "$STAGE"
mkdir -p "$LIB"
"$SRC/tools/installer/fetch-runtime.sh" "$NODE_PLATFORM" "$STAGE/runtime-staging"

if [ "$NO_BUILD" != true ]; then
  step "Preparing Node $NODE_VERSION and pnpm for the frontend build"
  read -r archive _ <<<"$(node_archive "$NODE_PLATFORM")"
  if [ ! -x "/work/node/bin/node" ] || ! /work/node/bin/node --version | grep -qx "v$NODE_VERSION"; then
    rm -rf /work/node
    mkdir -p /work/node
    tar -xJf "/cache/$archive" -C /work/node --strip-components 1
  fi
  export PATH="/work/node/bin:/work/tools/bin:$PATH"
  # pnpm 10, as CI uses.
  [ -x /work/tools/bin/pnpm ] || npm install --global --prefix /work/tools --no-fund --no-audit pnpm@10
  pnpm config set store-dir /work/pnpm-store >/dev/null

  step "Installing the frontend's packages"
  (cd "$SRC/apps/studio" && pnpm install --frozen-lockfile)

  step "Building bt"
  (cd "$SRC" && cargo build --release --locked -p bt-cli --bin bt)

  step "Building BreakTest Studio (Tauri, deb bundle: the app's files, desktop entry, icons)"
  rm -rf "$CARGO_TARGET_DIR/release/bundle/deb"
  (cd "$SRC/apps/studio" && ./node_modules/.bin/tauri build --bundles deb)
fi

BT_BIN="$CARGO_TARGET_DIR/release/bt"
[ -x "$BT_BIN" ] || fail "$BT_BIN is missing (build it, or drop --no-build)"
TAURI_DATA="$(find "$CARGO_TARGET_DIR/release/bundle/deb" -mindepth 2 -maxdepth 2 -type d -name data | head -1)"
[ -n "$TAURI_DATA" ] || fail "no Tauri deb bundle under $CARGO_TARGET_DIR/release/bundle/deb (build it, or drop --no-build)"

step "Staging the installation in $ROOT"
# Studio's executable, desktop entry and icons, as Tauri lays them out (/usr/bin, /usr/share).
cp -a "$TAURI_DATA/." "$ROOT/"
# Tauri leaves Categories empty without bundle.category (not set in the shared tauri.conf.json):
# menus then file Studio under "Other". Development, as freedesktop.org's main categories have it.
sed -i 's/^Categories=$/Categories=Development;/' "$ROOT"/usr/share/applications/*.desktop
STUDIO="$(find "$ROOT/usr/bin" -maxdepth 1 -type f | head -1)"
[ -n "$STUDIO" ] || fail "the Tauri bundle has no executable in /usr/bin"
# bt and its runtime in the layout bt looks for (`Runtime` in crates/bt-cli/src/commands/
# browser/install.rs): /usr/lib/breaktest/{bt,runtime}, /usr/bin/bt a link to it. Studio,
# in /usr/bin, finds bt beside itself through that link (apps/studio/src-tauri/src/engine.rs).
install -m 755 "$BT_BIN" "$LIB/bt"
mv "$STAGE/runtime-staging/runtime" "$LIB/runtime"
ln -s ../lib/breaktest/bt "$ROOT/usr/bin/bt"
# The licences, placed per package format by the steps below.
mv "$STAGE/runtime-staging/licenses" "$STAGE/licenses"
rmdir "$STAGE/runtime-staging"
chmod -R u=rwX,go=rX "$ROOT"
chmod 755 "$LIB/bt" "$LIB/runtime/node/bin/node" "$STUDIO"

said="$("$ROOT/usr/bin/bt" --version)" || fail "the staged bt does not run"
[ "$said" = "bt $VERSION" ] || fail "the staged bt says '$said', not 'bt $VERSION' (built without BT_RELEASE_VERSION? rebuild, or drop --no-build)"
GLIBC_NEEDED="$(for f in "$LIB/bt" "$STUDIO" "$LIB/runtime/node/bin/node"; do
  objdump -T "$f" | grep -o 'GLIBC_[0-9.]*' ; done | sort -t. -k2,2n -k3,3n -u | tail -1)"
echo "  newest glibc symbol needed: $GLIBC_NEEDED (this build runs on glibc $(ldd --version | head -1 | grep -o '[0-9.]*$'))" >&2

# What the builders below read.
cat >"$STAGE/info" <<EOF
STUDIO_BIN=${STUDIO#$ROOT}
GLIBC_NEEDED=$GLIBC_NEEDED
EOF

"$SRC/tools/installer/linux/package.sh" "$STAGE" "$SRC" /out "$VERSION"

step "Packing the standalone bt archive"
# The same bt, runtime and licences the packages got, without Studio.
"$SRC/tools/installer/cli-archive.sh" "$LIB/bt" "$LIB/runtime" "$STAGE/licenses" linux "$CLI_ARCH" \
  "$VERSION" /out-cli
chown -R "$HOST_UID:$HOST_GID" /out /out-cli
