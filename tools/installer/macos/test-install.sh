#!/bin/bash
# Installs the macOS .pkg on this Mac, checks it, and removes it again (for the release
# workflow's macos runner; it writes to /Applications, /usr/local/bin and /Library: run it on a
# throwaway machine, with sudo available without a password):
#
#   tools/installer/macos/test-install.sh <BreakTest-...pkg>
#
#   1. the package expanded: its choices (identifiers app, browser, browser-full, with their
#      defaults), the app's payload, universal binaries when the package is universal;
#   2. installed with `installer -applyChoiceChangesXML`: the app and Browser support (the
#      headless shell), not full Chromium;
#   3. /usr/local/bin/bt, bt browser status (starts a headless browser), and a headless browser
#      validation of tools/installer/linux/test-project against the local test site
#      (tools/playwright-client/site.js, run with the installed Node), as the runner's user;
#   4. uninstall.sh --remove-browsers: nothing left.
#
# Exit status 0 when every check passed.
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
[ $# -eq 1 ] || { echo "usage: test-install.sh <pkg>" >&2; exit 2; }
PKG="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
APP="/Applications/BreakTest Studio.app"
SUPPORT="/Library/Application Support/BreakTest"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/bt-pkg-test.XXXXXX")"
FAILED=()
section() { echo; echo "=================== $*"; }
pass() { echo "PASS: $*"; }
failed() { echo "FAIL: $*"; FAILED+=("$*"); }
check() {
  local what="$1"
  shift
  if "$@"; then pass "$what"; else failed "$what"; fi
}

section "The package: $(basename "$PKG") ($(du -h "$PKG" | cut -f1))"
pkgutil --check-signature "$PKG" || echo "(unsigned, as expected until signing is set up)"
check "pkgutil --expand-full" pkgutil --expand-full "$PKG" "$WORK/expanded"
ls "$WORK/expanded"
check "three component packages" test -d "$WORK/expanded/app.pkg" -a -d "$WORK/expanded/browser.pkg" -a -d "$WORK/expanded/browser-full.pkg"
PAYLOAD="$WORK/expanded/app.pkg/Payload/BreakTest Studio.app"
for file in Contents/MacOS/bt Contents/Resources/runtime/node/bin/node \
  Contents/Resources/runtime/playwright-core/package.json Contents/Resources/uninstall.sh \
  Contents/Resources/licenses/node/LICENSE; do
  check "payload: $file" test -e "$PAYLOAD/$file"
done
if [[ "$(basename "$PKG")" == *universal* ]]; then
  for file in Contents/MacOS/bt Contents/Resources/runtime/node/bin/node; do
    archs="$(lipo -archs "$PAYLOAD/$file")"
    check "$file is universal ($archs)" sh -c "echo '$archs' | grep -q x86_64 && echo '$archs' | grep -q arm64"
  done
  studio="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$PAYLOAD/Contents/Info.plist")"
  archs="$(lipo -archs "$PAYLOAD/Contents/MacOS/$studio")"
  check "Studio ($studio) is universal ($archs)" sh -c "echo '$archs' | grep -q x86_64 && echo '$archs' | grep -q arm64"
fi
check "the app's signature verifies" codesign --verify --strict "$PAYLOAD"
installer -pkg "$PKG" -showChoicesXML -target / >"$WORK/choices.plist" 2>/dev/null
# The choices as the installer's Installation Type step lists them, "<id> <selected> <enabled>":
# the app always, browser support on, full Chromium off but selectable.
choices="$(for i in 0 1 2; do
  for key in choiceIdentifier choiceIsSelected choiceIsEnabled; do
    plutil -extract "0.childItems.$i.$key" raw "$WORK/choices.plist" 2>/dev/null || echo "?"
  done | paste -sd' ' -
done)"
echo "$choices"
check "the choices and their defaults" test "$choices" = "$(printf 'app 1 false\nbrowser 1 true\nbrowser-full 0 true')"

section "Install: the app and Browser support (headless), not full Chromium"
cat >"$WORK/changes.xml" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
  <dict>
    <key>choiceIdentifier</key><string>browser</string>
    <key>choiceAttribute</key><string>selected</string>
    <key>attributeSetting</key><integer>1</integer>
  </dict>
  <dict>
    <key>choiceIdentifier</key><string>browser-full</string>
    <key>choiceAttribute</key><string>selected</string>
    <key>attributeSetting</key><integer>0</integer>
  </dict>
</array>
</plist>
EOF
check "installer -pkg ... -applyChoiceChangesXML" sudo installer -pkg "$PKG" -target / -applyChoiceChangesXML "$WORK/changes.xml" -verboseR
echo "--- $SUPPORT/installer.log"
sed 's/^/    /' "$SUPPORT/installer.log" 2>/dev/null | tail -40
check "the app is in /Applications" test -x "$APP/Contents/MacOS/bt"
check "/usr/local/bin/bt links to the app's bt" sh -c '[ "$(readlink /usr/local/bin/bt)" = "/Applications/BreakTest Studio.app/Contents/MacOS/bt" ]'
check "the receipt io.breaktest.studio.pkg.app" pkgutil --pkg-info io.breaktest.studio.pkg.app

section "bt and its browsers (as $(id -un))"
check "bt --version" /usr/local/bin/bt --version
check "bt browser status (starts a headless browser)" /usr/local/bin/bt browser status
/usr/local/bin/bt browser status --no-probe --format json >"$WORK/status.json"
check "the status names the bundled Node and package" \
  sh -c "[ \"\$(grep -o '\"source\":\"bundled\"' '$WORK/status.json' | wc -l)\" -ge 2 ]"
check "the headless shell is in $SUPPORT/browser" sh -c "ls -d '$SUPPORT/browser/ms-playwright/'chromium_headless_shell-* >/dev/null"
check "full Chromium is not installed" sh -c "! ls -d '$SUPPORT/browser/ms-playwright/'chromium-* >/dev/null 2>&1"

section "Headless validation"
"$APP/Contents/Resources/runtime/node/bin/node" "$REPO/tools/playwright-client/site.js" 8080 >"$WORK/site.log" 2>&1 &
SITE=$!
for _ in $(seq 50); do
  nc -z 127.0.0.1 8080 2>/dev/null && break
  sleep 0.2
done
cp -R "$REPO/tools/installer/linux/test-project" "$WORK/project"
check "bt validate (headless browser flow)" \
  /usr/local/bin/bt validate "$WORK/project" --param BASE_URL=http://127.0.0.1:8080
kill "$SITE" 2>/dev/null

section "Uninstall (uninstall.sh --remove-browsers)"
check "uninstall.sh" sudo "$APP/Contents/Resources/uninstall.sh" --remove-browsers
check "the app is gone" test ! -e "$APP"
check "/usr/local/bin/bt is gone" test ! -e /usr/local/bin/bt -a ! -L /usr/local/bin/bt
check "$SUPPORT is gone" test ! -e "$SUPPORT"
check "no receipt is left" sh -c '! pkgutil --pkgs | grep -q "^io\.breaktest\."'

rm -rf "$WORK"
section "Result"
if [ ${#FAILED[@]} -eq 0 ]; then
  echo "ALL CHECKS PASSED"
  exit 0
fi
printf 'FAILED: %s\n' "${FAILED[@]}"
exit 1
