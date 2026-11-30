# shellcheck shell=bash
# The installers' version: one SemVer string in, the form each package format needs out.
# Sourced by build-linux.sh, linux/package.sh, linux/arch/makepkg-in-container.sh,
# build-macos.sh and .github/workflows/release.yml; windows/version.ps1 is the same for
# build-windows.ps1. test-version.sh checks the table below (and the .ps1 where pwsh exists).
#
# Accepted: MAJOR.MINOR.PATCH, optionally -PRERELEASE and +BUILD, where PRERELEASE is one word
# of letters followed by numbers only (alpha, beta.2, rc.1, test, rc.1.2) and BUILD is SemVer
# build metadata. No leading v, no leading zeros. The prerelease is restricted so that dpkg,
# rpm and pacman order prereleases as SemVer does (checked with dpkg --compare-versions,
# rpm.vercmp and vercmp): a numeric identifier after the word (alpha.1 vs alpha.beta) and digits
# inside a word (rc2 vs rc10) are ordered differently by SemVer and by rpm and pacman, so both
# are refused. Write rc.1, not rc1 or rc-1.
#
#   input            file name     deb / rpm      pacman        macOS   Windows (numeric)
#   0.1.0            0.1.0         0.1.0          0.1.0         0.1.0   0.1.0.0
#   0.1.0-rc.1       0.1.0-rc.1    0.1.0~rc.1     0.1.0rc.1     0.1.0   0.1.0.0
#   0.1.0+abc        0.1.0         0.1.0          0.1.0         0.1.0   0.1.0.0
#   0.1.0-rc.1+abc   0.1.0-rc.1    0.1.0~rc.1     0.1.0rc.1     0.1.0   0.1.0.0
#
# Build metadata has no precedence in SemVer and is dropped everywhere except the text the
# macOS installer shows (its title and Welcome pane).
#
# Ordering guarantees:
# - deb (~), rpm (~) and pacman (letters glued to the patch number): a prerelease sorts below
#   its release and above the previous release, and prereleases of one release sort among
#   themselves as in SemVer. pacman needs the glued form: vercmp puts 0.1.0~rc.1, 0.1.0_rc.1
#   and 0.1.0.rc.1 above 0.1.0, and 0.1.0rc.1 below it.
# - macOS (pkgbuild --version, the pkg-refs, CFBundleShortVersionString and CFBundleVersion):
#   MAJOR.MINOR.PATCH only, so a prerelease and its release carry the same version; neither
#   is ordered before the other. That costs nothing here: the app package is not
#   version-checked (BundleIsVersionChecked NO), so any version replaces the installed app.
# - Windows: Tauri's `version` (the overlay) gets the file-name version (SemVer without build
#   metadata): the setup shows it, writes it as DisplayVersion and compares it with the
#   installed one as SemVer (nsis_tauri_utils::SemverCompare), so rc.1 < rc.2 < the release
#   there. The numeric VIProductVersion Tauri derives is MAJOR.MINOR.PATCH.0: equal for a
#   prerelease and its release, and each part must stay at or below 65535 (checked).

VERSION_SEMVER_RE='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[A-Za-z]+(\.(0|[1-9][0-9]*))*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$'

# version_check <v>: succeeds for an accepted version, else says why on stderr.
version_check() {
  case "$1" in
    "")
      echo "error: the version is empty" >&2
      return 1
      ;;
    [vV][0-9]*)
      echo "error: version '$1': drop the leading v (1.2.3, not v1.2.3)" >&2
      return 1
      ;;
  esac
  if ! [[ $1 =~ $VERSION_SEMVER_RE ]]; then
    echo "error: version '$1' is not MAJOR.MINOR.PATCH[-PRERELEASE][+BUILD] with a prerelease of one word and numbers (1.2.3, 1.2.3-rc.1, 1.2.3-beta.2+abc; not rc1, rc-1 or alpha.beta)" >&2
    return 1
  fi
}

# The parts of an accepted version.
_version_nobuild() { echo "${1%%+*}"; }
_version_core() {
  local v
  v="$(_version_nobuild "$1")"
  echo "${v%%-*}"
}
_version_pre() {
  local v
  v="$(_version_nobuild "$1")"
  case "$v" in *-*) echo "${v#*-}" ;; esac
}

# version_file <v>: the version in the installers' file names (and Tauri's on Windows).
version_file() {
  version_check "$1" || return 1
  _version_nobuild "$1"
}

# version_deb <v>: the Version of the .deb (an upstream version; no Debian revision).
version_deb() {
  version_check "$1" || return 1
  local pre
  pre="$(_version_pre "$1")"
  echo "$(_version_core "$1")${pre:+~$pre}"
}

# version_rpm <v>: the Version of the .rpm (Release is set apart, 1).
version_rpm() {
  version_deb "$1"
}

# version_pacman <v>: the pkgver of the Arch package (pkgrel is set apart, 1).
version_pacman() {
  version_check "$1" || return 1
  echo "$(_version_core "$1")$(_version_pre "$1")"
}

# version_macos <v>: pkgbuild --version, the pkg-refs, CFBundleShortVersionString, CFBundleVersion.
version_macos() {
  version_check "$1" || return 1
  _version_core "$1"
}

# version_windows <v>: the four numeric parts of the setup's VIProductVersion, as Tauri derives
# them from its `version`; fails when a part is above 65535.
version_windows() {
  version_check "$1" || return 1
  local core part
  core="$(_version_core "$1")"
  for part in ${core//./ }; do
    if [ "${#part}" -gt 5 ] || [ "$part" -gt 65535 ]; then
      echo "error: version '$1': Windows takes at most 65535 in each part" >&2
      return 1
    fi
  done
  echo "$core.0"
}
