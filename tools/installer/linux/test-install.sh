#!/bin/bash
# Installs a Linux package in a clean container and checks it works, then removes it:
#
#   tools/installer/linux/test-install.sh [--lint] [--keep] <package> <image>
#
#   tools/installer/linux/test-install.sh target/installer/linux/breaktest_0.0.0_arm64.deb debian:trixie
#   tools/installer/linux/test-install.sh target/installer/linux/breaktest-0.0.0-1.aarch64.rpm fedora:43
#   tools/installer/linux/test-install.sh target/installer/linux/breaktest-0.0.0-1-x86_64.pkg.tar.zst archlinux:latest
#
# The image's own package tool installs the file (apt, dnf or pacman), so its dependencies come
# from the distribution's standard repositories. Then, with no Node on the system:
#   - bt --version, bt browser status --no-probe (the bundled Node and Playwright package);
#   - ldd of bt, Node and Studio's executable: no library missing; Studio started without a
#     display (it can only fail for lack of one);
#   - as root: bt browser install --system --headless-only (one download of the headless
#     shell), and ldd of the shell;
#   - as an unprivileged user: a headless browser validation of test-project/ against the
#     local test site (tools/playwright-client/site.js, run with the bundled Node);
#   - the package installed again over itself (the upgrade path): the browsers stay;
#   - removal, then what is left on the system; for a .deb also purge.
# --lint also runs lintian (deb, in the same image), rpmlint (rpm) or namcap (pacman),
# installed in the container. --keep leaves the container (bt-installer-test-*) for a look.
#
# The container runs with the package's architecture (linux/arm64 or linux/amd64; emulated
# when it is not the host's). Exit status 0 when every check passed.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"

LINT=false
KEEP=false
while [ $# -gt 0 ]; do
  case "$1" in
    --lint) LINT=true; shift ;;
    --keep) KEEP=true; shift ;;
    -h | --help) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" | sed '$d'; exit 0 ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) break ;;
  esac
done
[ $# -eq 2 ] || { echo "usage: test-install.sh [--lint] [--keep] <package> <image>" >&2; exit 2; }
PKG="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
IMAGE="$2"
[ -f "$PKG" ] || { echo "no package $PKG" >&2; exit 2; }
case "$(basename "$PKG")" in
  *_arm64.deb | *.aarch64.rpm | *-aarch64.pkg.tar.zst) PLATFORM=linux/arm64 ;;
  *_amd64.deb | *.x86_64.rpm | *-x86_64.pkg.tar.zst) PLATFORM=linux/amd64 ;;
  *) echo "cannot tell the architecture of $PKG from its name" >&2; exit 2 ;;
esac

NAME="bt-installer-test-$(echo "$IMAGE" | tr -c 'a-zA-Z0-9\n' '-')-$(date +%s)"
RM=(--rm)
[ "$KEEP" = true ] && RM=()
echo "==> Testing $(basename "$PKG") in $IMAGE ($PLATFORM) as $NAME" >&2
docker run ${RM[@]+"${RM[@]}"} --name "$NAME" --platform "$PLATFORM" \
  -v "$PKG:/pkg/$(basename "$PKG"):ro" \
  -v "$HERE/test-in-container.sh:/test/test-in-container.sh:ro" \
  -v "$HERE/test-project:/test/project:ro" \
  -v "$REPO/tools/playwright-client/site.js:/test/site.js:ro" \
  -e LINT="$LINT" \
  "$IMAGE" /bin/bash /test/test-in-container.sh "/pkg/$(basename "$PKG")"
