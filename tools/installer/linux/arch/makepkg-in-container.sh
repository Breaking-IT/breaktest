#!/bin/bash
# The part of build-linux.sh that runs makepkg in bt-installer-arch:x86_64. Expects /repo
# (read-only), /work (the build's volume, with the staged tree in /work/stage) and /out;
# VERSION (SemVer: ../../version.sh makes it the pkgver, 0.1.0-rc.1 -> 0.1.0rc.1), HOST_UID and
# HOST_GID.
set -euo pipefail
# shellcheck source=../../version.sh
. /repo/tools/installer/version.sh
version_check "$VERSION" || exit 1
PKGVER="$(version_pacman "$VERSION")"

[ -d /work/stage/root/usr/lib/breaktest ] || { echo "error: nothing staged in /work/stage" >&2; exit 1; }
BUILD=/home/builder/build
rm -rf "$BUILD"
mkdir -p "$BUILD"
cp /repo/tools/installer/linux/arch/PKGBUILD /repo/tools/installer/linux/arch/breaktest.install "$BUILD/"
chown -R builder: "$BUILD"
# makepkg refuses to run as root. BT_STAGE is the tree package() copies.
su builder -c "cd $BUILD && BT_STAGE=/work/stage BT_VERSION=$PKGVER PKGDEST=$BUILD/out makepkg --nodeps --noconfirm --force" >&2
PKG="$BUILD/out/breaktest-$PKGVER-1-x86_64.pkg.tar.zst"
[ -f "$PKG" ] || { echo "error: makepkg made no $PKG" >&2; exit 1; }
# SIGNING GOES HERE (pacman): gpg --detach-sign "$PKG" (makepkg --sign does the same), with the
# key published for pacman-key --add / --lsign-key.
# Named after the SemVer, as the .deb and .rpm are (pacman reads the version from inside).
DEST="/out/breaktest-$(version_file "$VERSION")-1-x86_64.pkg.tar.zst"
install -m 644 -o "$HOST_UID" -g "$HOST_GID" "$PKG" "$DEST"
echo "  $DEST" >&2
