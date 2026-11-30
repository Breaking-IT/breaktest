#!/bin/bash
# Checks the version translation of version.sh (and windows/version.ps1 when pwsh is
# installed) against a fixed table. Offline, no containers:
#
#   tools/installer/test-version.sh
#
# Exits non-zero on the first table that does not match. The orderings the table relies on
# were checked once with the real tools (dpkg --compare-versions, rpm.vercmp, pacman's
# vercmp); see version.sh.
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=version.sh
. "$HERE/version.sh"

failures=0
expect() {
  local fn="$1" input="$2" want="$3" got
  got="$("$fn" "$input" 2>/dev/null)"
  if [ "$got" != "$want" ]; then
    echo "FAIL $fn '$input': got '$got', want '$want'" >&2
    failures=$((failures + 1))
  fi
}
refuse() {
  local fn="$1" input="$2" got
  if got="$("$fn" "$input" 2>/dev/null)"; then
    echo "FAIL $fn '$input': accepted as '$got', want an error" >&2
    failures=$((failures + 1))
  fi
}

# input | file | deb | rpm | pacman | macos | windows
TABLE='0.1.0|0.1.0|0.1.0|0.1.0|0.1.0|0.1.0|0.1.0.0
0.1.0-rc.1|0.1.0-rc.1|0.1.0~rc.1|0.1.0~rc.1|0.1.0rc.1|0.1.0|0.1.0.0
0.1.0-beta.2|0.1.0-beta.2|0.1.0~beta.2|0.1.0~beta.2|0.1.0beta.2|0.1.0|0.1.0.0
0.1.0-test|0.1.0-test|0.1.0~test|0.1.0~test|0.1.0test|0.1.0|0.1.0.0
0.1.0+abc|0.1.0|0.1.0|0.1.0|0.1.0|0.1.0|0.1.0.0
0.1.0-rc.1+abc|0.1.0-rc.1|0.1.0~rc.1|0.1.0~rc.1|0.1.0rc.1|0.1.0|0.1.0.0
1.20.300-RC.1.2+build.7-x|1.20.300-RC.1.2|1.20.300~RC.1.2|1.20.300~RC.1.2|1.20.300RC.1.2|1.20.300|1.20.300.0
65535.0.0|65535.0.0|65535.0.0|65535.0.0|65535.0.0|65535.0.0|65535.0.0.0'
while IFS='|' read -r input file deb rpm pacman macos windows; do
  expect version_file "$input" "$file"
  expect version_deb "$input" "$deb"
  expect version_rpm "$input" "$rpm"
  expect version_pacman "$input" "$pacman"
  expect version_macos "$input" "$macos"
  expect version_windows "$input" "$windows"
done <<<"$TABLE"

INVALID=(
  "" v0.1.0 V0.1.0 0.1 0.1.0.0 01.1.0 0.01.0 " 0.1.0" "0.1.0 " 0.1.0- 0.1.0-1 0.1.0-rc1
  0.1.0-rc-1 0.1.0-rc.01 0.1.0-alpha.beta 0.1.0-rc. 0.1.0-.rc 0.1.0+ 0.1.0+a..b 0.1.0-rc_1
  0.1.0~rc.1 "0.1.0-rc.1
0.1.0"
)
for input in "${INVALID[@]}"; do
  for fn in version_check version_file version_deb version_rpm version_pacman version_macos version_windows; do
    refuse "$fn" "$input"
  done
done
# Valid everywhere but on Windows (16-bit parts).
expect version_deb 65536.0.0 65536.0.0
refuse version_windows 65536.0.0
refuse version_windows 0.0.100000

if command -v pwsh >/dev/null; then
  while IFS='|' read -r input file _ _ _ _ windows; do
    got="$(pwsh -NoProfile -NonInteractive -Command ". '$HERE/windows/version.ps1'; Get-BtFileVersion '$input'; Get-BtWindowsVersion '$input'" 2>/dev/null | tr '\n' ' ')"
    if [ "$got" != "$file $windows " ]; then
      echo "FAIL windows/version.ps1 '$input': got '$got', want '$file $windows '" >&2
      failures=$((failures + 1))
    fi
  done <<<"$TABLE"
  for input in v0.1.0 0.1.0-rc1 0.1.0-alpha.beta 65536.0.0; do
    if pwsh -NoProfile -NonInteractive -Command ". '$HERE/windows/version.ps1'; Get-BtWindowsVersion '$input'" >/dev/null 2>&1; then
      echo "FAIL windows/version.ps1 '$input': accepted, want an error" >&2
      failures=$((failures + 1))
    fi
  done
else
  echo "note: pwsh is not installed; windows/version.ps1 not checked" >&2
fi

if [ "$failures" -gt 0 ]; then
  echo "$failures failure(s)" >&2
  exit 1
fi
echo "version translation: all checks passed" >&2
