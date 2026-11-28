#!/bin/bash
# Builds the .deb and the .rpm from the staged installation (build-in-container.sh):
#
#   package.sh <stage> <repo> <out> <version>
#
#   <version>          SemVer; ../version.sh gives the deb and rpm Version (0.1.0-rc.1 ->
#                      0.1.0~rc.1) and the file names (SemVer without build metadata)
#
#   <stage>/root/      the installation as it lands under /
#   <stage>/licenses/  node/, playwright/, breaktest/ (fetch-runtime.sh)
#   <stage>/info       STUDIO_BIN and GLIBC_NEEDED
#
# Both are made with the distributions' own tools (dpkg-deb, rpmbuild) from that one tree,
# which the Arch Linux package (arch/PKGBUILD) is made from too. Tauri's deb bundler builds
# Studio's part of the tree (its executable, desktop entry and icons); its deb and rpm
# bundlers are not used for the packages themselves: Tauri has no Arch format, so the tree is
# needed anyway; its `files` option copies files, so /usr/bin/bt as a link the package owns
# would need a maintainer script instead; and the dependencies below are computed per format
# (dpkg-shlibdeps, sonames), which a static list in a Tauri config cannot express.
#
# The package metadata can be set with BT_PACKAGE_MAINTAINER and BT_PACKAGE_HOMEPAGE.
set -euo pipefail

STAGE="$1"
REPO="$2"
OUT="$3"
VERSION="$4"
HERE="$REPO/tools/installer/linux"
ROOT="$STAGE/root"
. "$STAGE/info"
# shellcheck source=../version.sh
. "$REPO/tools/installer/version.sh"
version_check "$VERSION" || exit 1
DEB_VERSION="$(version_deb "$VERSION")"
RPM_VERSION="$(version_rpm "$VERSION")"
FILE_VERSION="$(version_file "$VERSION")"

fail() {
  echo "error: $*" >&2
  exit 1
}
step() {
  echo "==> $*" >&2
}

MAINTAINER="${BT_PACKAGE_MAINTAINER:-Breaking IT}"
HOMEPAGE="${BT_PACKAGE_HOMEPAGE:-https://github.com/Breaking-IT/breaktest-rs}"
SUMMARY="Load and browser test tool: BreakTest Studio and the bt command line"
DESCRIPTION="BreakTest runs load tests and browser flows. This package installs
BreakTest Studio (the desktop app), the bt command-line tool, and the Node.js
runtime and Playwright package bt runs browsers with. The browsers themselves
are installed afterwards with 'sudo bt browser install --system' (add
--headless-only for the headless shell alone) or from Studio."
NODE="$ROOT/usr/lib/breaktest/runtime/node/bin/node"
PLAYWRIGHT_CORE="$ROOT/usr/lib/breaktest/runtime/playwright-core"
pw_deps() {
  "$NODE" "$HERE/playwright-deps.js" "$PLAYWRIGHT_CORE" "$1"
}

case "$(uname -m)" in
  aarch64) DEB_ARCH=arm64 RPM_ARCH=aarch64 ;;
  x86_64) DEB_ARCH=amd64 RPM_ARCH=x86_64 ;;
  *) fail "unsupported architecture $(uname -m)" ;;
esac
ELF_FILES=("$ROOT/usr/lib/breaktest/bt" "$ROOT$STUDIO_BIN" "$NODE")

# ---------- .deb ----------
step "Building the .deb"
DEB_ROOT="$STAGE/deb"
rm -rf "$DEB_ROOT"
cp -a "$ROOT" "$DEB_ROOT"
DOC="$DEB_ROOT/usr/share/doc/breaktest"
mkdir -p "$DOC" "$DEB_ROOT/DEBIAN"
cp -a "$STAGE/licenses" "$DOC/licenses"
{
  echo "BreakTest (BreakTest Studio and bt) is proprietary software of Breaking IT,"
  echo "licensed under the BreakTest Beta License that follows. The Node.js runtime and the"
  echo "Playwright package in /usr/lib/breaktest/runtime have their own licences, in"
  echo "/usr/share/doc/breaktest/licenses/node and /usr/share/doc/breaktest/licenses/playwright."
  echo
  cat "$STAGE/licenses/breaktest/LICENSE"
} >"$DOC/copyright"

# The libraries bt, Studio and Node link to, by dpkg-shlibdeps (with the versions this
# Ubuntu 22.04 build needs), and what Playwright's Chromium needs (playwright-deps.js).
shlib_dir="$(mktemp -d)"
mkdir -p "$shlib_dir/debian"
printf 'Source: breaktest\n\nPackage: breaktest\nArchitecture: any\n' >"$shlib_dir/debian/control"
SHLIBS="$(cd "$shlib_dir" && dpkg-shlibdeps -O "${ELF_FILES[@]/#/-e}" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')"
rm -rf "$shlib_dir"
[ -n "$SHLIBS" ] || fail "dpkg-shlibdeps found no dependencies"
# Playwright's entries that dpkg-shlibdeps already listed (with a version) are left out.
DEB_DEPENDS="$SHLIBS"
IFS=, read -ra pw_entries <<<"$(pw_deps deb-depends)"
for entry in "${pw_entries[@]}"; do
  entry="${entry# }"
  case ", $SHLIBS," in
    *", $entry ("* | *", $entry,"*) ;;
    *) DEB_DEPENDS="$DEB_DEPENDS, $entry" ;;
  esac
done
DEB_RECOMMENDS="$(pw_deps deb-recommends)"
DEB_SUGGESTS="$(pw_deps deb-suggests)"
cat >"$DEB_ROOT/DEBIAN/control" <<EOF
Package: breaktest
Version: $DEB_VERSION
Architecture: $DEB_ARCH
Maintainer: $MAINTAINER
Installed-Size: $(du -sk --exclude=DEBIAN "$DEB_ROOT" | cut -f1)
Depends: $DEB_DEPENDS
Recommends: $DEB_RECOMMENDS
Suggests: $DEB_SUGGESTS
Section: devel
Priority: optional
Homepage: $HOMEPAGE
Description: $SUMMARY
$(echo "$DESCRIPTION" | sed 's/^/ /')
EOF
for script in postinst postrm; do
  install -m 755 "$HERE/deb/$script" "$DEB_ROOT/DEBIAN/$script"
done
DEB="$OUT/breaktest_${FILE_VERSION}_$DEB_ARCH.deb"
rm -f "$DEB"
# SIGNING GOES HERE (deb): Debian packages are not signed one by one; an apt repository signs
# its Release file. For a single .deb, debsigs --sign=origin, or ship a detached signature
# (gpg --detach-sign) beside it.
dpkg-deb --root-owner-group -Zxz --build "$DEB_ROOT" "$DEB" >/dev/null
echo "  $DEB" >&2

# ---------- .rpm ----------
step "Building the .rpm"
TOP="$STAGE/rpmbuild"
rm -rf "$TOP"
mkdir -p "$TOP/SPECS" "$TOP/RPMS"
# The libraries of Playwright's Chromium by soname, as rpm's own requirements of ELF files are
# written: any rpm distribution resolves them to its package names.
RPM_REQUIRES="$(pw_deps sonames | sed 's/$/()(64bit)/' | sed 's/^/Requires: /')"
# Every file and link outside /usr/lib/breaktest one by one (the folders they are in, such as
# /usr/share/icons/hicolor/*, belong to the system), /usr/lib/breaktest as a whole.
FILES="$(cd "$ROOT" && find . \( -type f -o -type l \) -not -path './usr/lib/breaktest/*' | sed 's/^\.//' | sort | sed 's/^/"/;s/$/"/')"
cat >"$TOP/SPECS/breaktest.spec" <<EOF
# Generated by tools/installer/linux/package.sh: packs an already staged tree.
%global debug_package %{nil}
%global __os_install_post %{nil}
%define _build_id_links none
%global _binary_payload w6.xzdio
# rpm finds the libraries bt, Studio and Node need by itself. Playwright's package holds
# scripts and binaries for other systems that are never run from here: not scanned.
%global __requires_exclude_from ^/usr/lib/breaktest/runtime/playwright-core/.*$
%global __provides_exclude_from ^/usr/lib/breaktest/.*$

Name: breaktest
Version: $RPM_VERSION
Release: 1
Summary: $SUMMARY
License: LicenseRef-BreakTest-Beta
URL: $HOMEPAGE
Packager: $MAINTAINER
BuildArch: $RPM_ARCH
$RPM_REQUIRES
# Fonts (Playwright's own list for Debian has the counterparts) and Xvfb for headed runs
# without a display: weak, so a minimal server stays minimal.
Recommends: liberation-fonts
Recommends: google-noto-color-emoji-fonts
Suggests: xorg-x11-server-Xvfb

%description
$DESCRIPTION

%install
cp -a "$ROOT/." %{buildroot}/
mkdir -p %{buildroot}/usr/share/licenses/breaktest
cp -a "$STAGE/licenses/." %{buildroot}/usr/share/licenses/breaktest/

%files
/usr/lib/breaktest
$FILES
%license /usr/share/licenses/breaktest

%post
$(sed -n '/^# BEGIN post/,/^# END post/p' "$HERE/rpm/scripts.sh" | sed '1d;$d')

%postun
$(sed -n '/^# BEGIN postun/,/^# END postun/p' "$HERE/rpm/scripts.sh" | sed '1d;$d')
EOF
rpmbuild --quiet --define "_topdir $TOP" -bb "$TOP/SPECS/breaktest.spec" >/dev/null
RPM="$OUT/breaktest-$FILE_VERSION-1.$RPM_ARCH.rpm"
rm -f "$RPM"
# rpmbuild names it after the rpm Version (breaktest-0.1.0~rc.1-1.x86_64.rpm).
mv "$TOP/RPMS/$RPM_ARCH/breaktest-$RPM_VERSION-1.$RPM_ARCH.rpm" "$RPM"
# SIGNING GOES HERE (rpm): rpmsign --addsign --key-id <key> "$RPM" (or rpm --addsign), with
# the public key published for rpm --import.
echo "  $RPM" >&2

# What the packages declare, for the build log and README.md.
{
  echo "glibc: $GLIBC_NEEDED"
  echo "deb Depends: $DEB_DEPENDS"
  echo "deb Recommends: $DEB_RECOMMENDS"
  echo "deb Suggests: $DEB_SUGGESTS"
  echo "rpm Requires:"
  rpm -qp --requires "$RPM" 2>/dev/null | sed 's/^/  /'
  echo "rpm weak:"
  rpm -qp --recommends --suggests "$RPM" 2>/dev/null | sed 's/^/  /'
} >"$OUT/dependencies-$DEB_ARCH.txt"
