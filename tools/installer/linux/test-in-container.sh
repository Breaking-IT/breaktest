#!/bin/bash
# The checks of test-install.sh, run as root in the clean container. $1 is the package.
set -uo pipefail

PKG="$1"
FAILED=()
section() {
  echo
  echo "=================== $*"
}
pass() {
  echo "PASS: $*"
}
failed() {
  echo "FAIL: $*"
  FAILED+=("$*")
}
# check <description> <command...>: runs it, output shown.
check() {
  local what="$1"
  shift
  if "$@"; then pass "$what"; else failed "$what"; fi
}

if command -v apt-get >/dev/null; then
  FAMILY=deb
elif command -v dnf >/dev/null; then
  FAMILY=rpm
elif command -v pacman >/dev/null; then
  FAMILY=pacman
else
  echo "no apt-get, dnf or pacman in this image" >&2
  exit 2
fi
. /etc/os-release
section "$PRETTY_NAME ($(uname -m)), glibc $(ldd --version 2>&1 | head -1 | grep -o '[0-9.]*$'), $(basename "$PKG")"

install_package() {
  case "$FAMILY" in
    deb) apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y "$PKG" ;;
    rpm) dnf install -y "$PKG" ;;
    # pacman 7's download sandbox fails in containers ("error restricting syscalls via
    # seccomp"); a real system does not need this.
    pacman) grep -qx 'DisableSandbox' /etc/pacman.conf || sed -i '/^\[options\]/a DisableSandbox' /etc/pacman.conf
      pacman -Sy --noconfirm && pacman -U --noconfirm "$PKG" ;;
  esac
}
package_files() {
  case "$FAMILY" in
    deb) dpkg -L breaktest ;;
    rpm) rpm -ql breaktest ;;
    pacman) pacman -Qlq breaktest ;;
  esac
}

section "Install"
if ! install_package; then
  failed "installing the package and its dependencies"
  echo "FAILED: ${FAILED[*]}"
  exit 1
fi
pass "installed with its dependencies from the distribution's repositories"
package_files | sed 's:/$::' | grep -v '^/\.\{0,1\}$' | sort >/tmp/package-files
echo "$(wc -l </tmp/package-files) paths in the package"

section "bt and its runtime"
check "no node on the system" sh -c '! command -v node'
check "/usr/bin/bt links to /usr/lib/breaktest/bt" sh -c '[ "$(readlink -f /usr/bin/bt)" = /usr/lib/breaktest/bt ]'
check "bt --version" bt --version
# Exits non-zero while no browser is installed: shown, not checked.
bt browser status --no-probe
echo "(exit status $?: no browser installed yet)"
bt browser status --no-probe --format json >/tmp/status.json 2>&1
check "the status names the bundled Node and package" \
  sh -c 'grep -q "\"source\":\"bundled\"" /tmp/status.json && [ "$(grep -o "\"source\":\"bundled\"" /tmp/status.json | wc -l)" -ge 2 ]'

section "Libraries"
STUDIO="$(grep '^/usr/bin/' /tmp/package-files | grep -v '^/usr/bin/bt$' | head -1)"
echo "Studio: $STUDIO"
for file in /usr/lib/breaktest/bt /usr/lib/breaktest/runtime/node/bin/node "$STUDIO"; do
  missing="$(ldd "$file" 2>&1 | grep 'not found')"
  if [ -z "$missing" ]; then pass "ldd $file: nothing missing"; else failed "ldd $file: $missing"; fi
done
echo "Studio without a display:"
studio_out="$(env -u DISPLAY -u WAYLAND_DISPLAY timeout 20 "$STUDIO" --version 2>&1)"
studio_status=$?
echo "$studio_out" | tail -5 | sed 's/^/  /'
echo "  (exit status $studio_status)"
if echo "$studio_out" | grep -qiE 'display|cannot open|Failed to initialize gtk|gtk.*init'; then
  pass "Studio starts and stops only for lack of a display"
elif [ "$studio_status" -eq 0 ]; then
  pass "Studio ran"
else
  failed "Studio did not reach the display check"
fi

section "bt browser install --system --headless-only (root)"
check "browser install" bt browser install --system --headless-only
headless_shell() {
  find /opt/breaktest/browser -type f \( -name chrome-headless-shell -o -name headless_shell \) 2>/dev/null | head -1
}
SHELL_BIN="$(headless_shell)"
if [ -n "$SHELL_BIN" ]; then
  echo "headless shell: $SHELL_BIN"
  missing="$(ldd "$SHELL_BIN" 2>&1 | grep 'not found')"
  if [ -z "$missing" ]; then pass "ldd headless shell: nothing missing"; else failed "ldd headless shell: $missing"; fi
else
  failed "no headless shell under /opt/breaktest/browser"
fi

section "Headless validation as an unprivileged user"
# runuser (util-linux) is missing from Fedora's container image; a test tool, not a dependency.
command -v runuser >/dev/null || dnf install -y -q util-linux >/dev/null
useradd --create-home tester 2>/dev/null || useradd -m tester
cp -r /test/project /home/tester/project
cp /test/site.js /home/tester/site.js
chown -R tester: /home/tester
as_tester() {
  runuser -u tester -- env HOME=/home/tester PATH=/usr/local/bin:/usr/bin:/bin "$@"
}
as_tester /usr/lib/breaktest/runtime/node/bin/node /home/tester/site.js 8080 >/tmp/site.log 2>&1 &
SITE=$!
for _ in $(seq 50); do
  (exec 3<>/dev/tcp/127.0.0.1/8080) 2>/dev/null && break
  sleep 0.2
done
check "bt browser status (starts the browser) as tester" as_tester bt browser status
check "bt validate (headless browser flow) as tester" \
  as_tester bt validate /home/tester/project --param BASE_URL=http://127.0.0.1:8080
kill "$SITE" 2>/dev/null

section "Installed again over itself (the upgrade path)"
case "$FAMILY" in
  deb) dpkg -i "$PKG" ;;
  rpm) rpm -Uvh --replacepkgs "$PKG" ;;
  pacman) pacman -U --noconfirm "$PKG" ;;
esac
check "the browsers are kept" test -n "$(headless_shell)"

if [ "${LINT:-false}" = true ]; then
  section "Lint"
  case "$FAMILY" in
    deb) DEBIAN_FRONTEND=noninteractive apt-get install -y -qq lintian >/dev/null && lintian --no-tag-display-limit "$PKG" ;;
    rpm) dnf install -y -q rpmlint >/dev/null && rpmlint "$PKG" ;;
    pacman) pacman -S --noconfirm --needed namcap >/dev/null && namcap "$PKG" ;;
  esac
  echo "(lint exit status $?)"
fi

section "Remove"
case "$FAMILY" in
  deb) apt-get remove -y breaktest ;;
  rpm) dnf remove -y breaktest ;;
  pacman) pacman -R --noconfirm breaktest ;;
esac
left="$(while read -r path; do [ -e "$path" ] || [ -L "$path" ] && echo "$path"; done </tmp/package-files |
  grep -vE '^/(usr|usr/bin|usr/lib|usr/share|usr/share/applications|usr/share/doc|usr/share/icons(/hicolor(/[^/]+(/apps)?)?)?|usr/share/licenses|opt)$')"
if [ -z "$left" ]; then pass "every file of the package is gone"; else failed "left after removal: $left"; fi
echo "Left in /opt/breaktest:"
find /opt/breaktest -maxdepth 2 2>/dev/null | sed 's/^/  /'
if [ "$FAMILY" = deb ]; then
  apt-get purge -y breaktest
  check "purge removes /opt/breaktest" test ! -e /opt/breaktest
fi

section "Result"
if [ ${#FAILED[@]} -eq 0 ]; then
  echo "ALL CHECKS PASSED"
  exit 0
fi
printf 'FAILED: %s\n' "${FAILED[@]}"
exit 1
