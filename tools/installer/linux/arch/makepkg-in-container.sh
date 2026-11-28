#!/bin/bash
# The part of build-linux.sh that runs makepkg in bt-installer-arch:x86_64. Expects /repo
# (read-only), /work (the build's volume, with the staged tree in /work/stage) and /out;
# VERSION, HOST_UID and HOST_GID.
set -euo pipefail

[ -d /work/stage/root/usr/lib/breaktest ] || { echo "error: nothing staged in /work/stage" >&2; exit 1; }
BUILD=/home/builder/build
rm -rf "$BUILD"
mkdir -p "$BUILD"
cp /repo/tools/installer/linux/arch/PKGBUILD /repo/tools/installer/linux/arch/breaktest.install "$BUILD/"
chown -R builder: "$BUILD"
# makepkg refuses to run as root. BT_STAGE is the tree package() copies.
su builder -c "cd $BUILD && BT_STAGE=/work/stage BT_VERSION=$VERSION PKGDEST=$BUILD/out makepkg --nodeps --noconfirm --force" >&2
PKG="$(find "$BUILD/out" -name 'breaktest-*.pkg.tar.zst' | head -1)"
# SIGNING GOES HERE (pacman): gpg --detach-sign "$PKG" (makepkg --sign does the same), with the
# key published for pacman-key --add / --lsign-key.
install -m 644 -o "$HOST_UID" -g "$HOST_GID" "$PKG" /out/
echo "  /out/$(basename "$PKG")" >&2
