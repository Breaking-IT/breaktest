#!/bin/sh
# Installs bt, the BreakTest command line, for the current user (no sudo):
#
#   curl -fsSL https://breaktest.io/install.sh | sh
#   curl -fsSL https://breaktest.io/install.sh | sh -s -- --version 0.1.0
#
# Linux (x86_64, arm64; glibc 2.34 or later) and macOS (Apple silicon, Intel). For Windows,
# and for BreakTest Studio, use the installers at https://breaktest.io/download.
#
# Downloads bt-<version>-<os>-<arch>.tar.gz and SHA256SUMS.txt from the release, checks the
# archive's SHA-256, unpacks it into $BT_INSTALL_DIR/versions/<version>/, points
# $BT_INSTALL_DIR/current at it and links $BT_BIN_DIR/bt to $BT_INSTALL_DIR/current/bt.
# Older versions stay in versions/ until removed.
#
#   --version <v>      the version (default: BT_VERSION, else the release's latest.txt)
#   BT_DOWNLOAD_URL    default https://breaktest.io/downloads
#   BT_INSTALL_DIR     default ~/.breaktest
#   BT_BIN_DIR         default ~/.local/bin
#
# Published as https://breaktest.io/install.sh by tools/release/publish.sh. Everything is in
# functions and main runs on the last line, so a download cut short runs nothing.

say() {
  printf '%s\n' "$*"
}

err() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
Installs bt, the BreakTest command line, for the current user.

  curl -fsSL https://breaktest.io/install.sh | sh
  curl -fsSL https://breaktest.io/install.sh | sh -s -- --version <version>

  --version <v>      the version to install (default: BT_VERSION, else the latest release)
  BT_DOWNLOAD_URL    where releases are (default https://breaktest.io/downloads)
  BT_INSTALL_DIR     where versions are kept (default ~/.breaktest)
  BT_BIN_DIR         where the bt link goes (default ~/.local/bin)
EOF
}

parse_args() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --version)
        [ $# -ge 2 ] || err "--version needs a value"
        version="$2"
        shift 2
        ;;
      --version=*)
        version="${1#--version=}"
        shift
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *) err "unknown argument: $1 (see --help)" ;;
    esac
  done
}

# Sets os (linux, macos) and arch (x86_64, arm64), or explains why this system is not covered.
detect_platform() {
  case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=macos ;;
    MINGW* | MSYS* | CYGWIN* | Windows_NT)
      err "this script installs bt on Linux and macOS; on Windows use the setup from https://breaktest.io/download" ;;
    *) err "unsupported system $(uname -s): bt is built for Linux and macOS (Windows: https://breaktest.io/download)" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=arm64 ;;
    *) err "unsupported processor $(uname -m): bt is built for x86_64 and arm64" ;;
  esac
  if [ "$os" = macos ] && [ "$arch" = x86_64 ]; then
    # A shell under Rosetta on Apple silicon reports x86_64; the native build is the one to use.
    if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
      arch=arm64
    fi
  fi
  if [ "$os" = linux ]; then
    check_glibc
  fi
}

# bt and its Node are built against glibc 2.34; musl (Alpine) cannot run them.
check_glibc() {
  is_musl=false
  for f in /lib/ld-musl-*.so.1; do
    [ -e "$f" ] && is_musl=true
  done
  if ldd --version 2>&1 | grep -qi musl; then
    is_musl=true
  fi
  if [ "$is_musl" = true ]; then
    err "this system uses musl (Alpine or similar); bt needs glibc 2.34 or later (Debian 12+, Ubuntu 22.04+, Fedora, Arch, ...)"
  fi
  glibc="$(getconf GNU_LIBC_VERSION 2>/dev/null | sed -n 's/^glibc \([0-9]*\.[0-9]*\).*/\1/p')"
  if [ -n "$glibc" ]; then
    major="${glibc%%.*}"
    minor="${glibc#*.}"
    if [ "$major" -lt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -lt 34 ]; }; then
      err "this system has glibc $glibc; bt needs glibc 2.34 or later (Debian 12+, Ubuntu 22.04+, Fedora, Arch, ...)"
    fi
  fi
}

# download <url> <file>
download() {
  if command -v curl >/dev/null 2>&1; then
    if [ -t 2 ] && [ "$3" = progress ]; then
      curl -fL --progress-bar -o "$2" "$1"
    else
      curl -fsSL -o "$2" "$1"
    fi
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    err "curl or wget is needed"
  fi
}

# Prints the SHA-256 of <file>.
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$1" | sed 's/^.*= *//'
  else
    err "sha256sum, shasum or openssl is needed to check the download"
  fi
}

resolve_version() {
  if [ -z "$version" ]; then
    download "$base/latest.txt" "$tmp/latest.txt" ||
      err "cannot read the latest version from $base/latest.txt"
    version="$(head -n 1 "$tmp/latest.txt" | tr -d '[:space:]')"
    [ -n "$version" ] || err "$base/latest.txt is empty"
  fi
  version="${version#v}"
  case "$version" in
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) err "'$version' is not a version (such as 0.1.0)" ;;
  esac
  case "$version" in
    *[!0-9A-Za-z.+-]*) err "'$version' is not a version (such as 0.1.0)" ;;
  esac
  # File names carry no build metadata.
  version="${version%%+*}"
}

fetch_and_verify() {
  name="bt-$version-$os-$arch"
  archive="$name.tar.gz"
  say "Installing bt $version ($os $arch) from $base/$version/"
  download "$base/$version/SHA256SUMS.txt" "$tmp/SHA256SUMS.txt" ||
    err "cannot download $base/$version/SHA256SUMS.txt: is $version a published release?"
  expected="$(awk -v n="$archive" '$2 == n || $2 == "*" n { print $1; exit }' "$tmp/SHA256SUMS.txt")"
  [ -n "$expected" ] ||
    err "there is no bt archive for $os $arch in release $version ($archive is not in its SHA256SUMS.txt)"
  download "$base/$version/$archive" "$tmp/$archive" progress ||
    err "cannot download $base/$version/$archive"
  actual="$(sha256_of "$tmp/$archive")"
  [ "$actual" = "$expected" ] ||
    err "$archive does not match its checksum (expected $expected, got $actual); nothing was installed"
}

# Before anything is downloaded: the two links this script replaces must be links (or absent).
check_targets() {
  current="$install_dir/current"
  link="$bin_dir/bt"
  if [ -e "$current" ] && [ ! -L "$current" ]; then
    err "$current exists and is not a link; move it away and run again"
  fi
  if [ -e "$link" ] && [ ! -L "$link" ]; then
    err "$link exists and is not a link (another bt?); remove it, or set BT_BIN_DIR to another folder"
  fi
}

install_files() {
  mkdir "$tmp/unpack" || err "cannot create $tmp/unpack"
  (cd "$tmp/unpack" && gzip -dc "../$archive" | tar -xf -) || err "cannot unpack $archive"
  [ -f "$tmp/unpack/$name/bt" ] && [ -x "$tmp/unpack/$name/bt" ] ||
    err "$archive has no $name/bt"
  mkdir -p "$install_dir/versions" || err "cannot create $install_dir/versions"
  target="$install_dir/versions/$version"
  if [ -e "$target" ]; then
    # A reinstall: the working copy goes aside, and stays there until the new one is fully in
    # place (current and the bin link set): finish() puts it back if anything fails before.
    # backup is set before the move: an interrupt right after the rename (the trap runs when
    # mv ends) must find the copy. A rename is all or nothing; finish() restores only when
    # the backup folder exists, so before the rename the target is left alone.
    backup="$tmp/previous"
    mv "$target" "$backup" || err "cannot move $target aside"
  fi
  mv "$tmp/unpack/$name" "$target" || err "cannot move the new version to $target"

  # current -> versions/<version>, relative, so the folder can move. Replaced by a rename where
  # mv can replace a link to a folder (GNU, busybox: -T; BSD, macOS: -h), else unlinked first.
  rm -f "$install_dir/.current.new"
  ln -s "versions/$version" "$install_dir/.current.new" || err "cannot create a link in $install_dir"
  mv -T "$install_dir/.current.new" "$current" 2>/dev/null ||
    mv -h "$install_dir/.current.new" "$current" 2>/dev/null || {
    rm -f "$install_dir/.current.new"
    ln -sfn "versions/$version" "$current"
  } || err "cannot point $current at versions/$version"

  mkdir -p "$bin_dir" || err "cannot create $bin_dir"
  if [ -L "$link" ]; then
    old="$(readlink "$link")"
    if [ "$old" != "$current/bt" ]; then
      say "Replacing $link (was a link to $old)"
    fi
  fi
  ln -sfn "$current/bt" "$link" || err "cannot link $link"
  # Fully in place: the set-aside copy is no longer needed (finish() deletes it with $tmp).
  backup=""
}

# Runs on every exit. When a reinstall failed after the working copy was set aside, puts it
# back (replacing what is at the target, a new copy that did not make it), so the user keeps a
# working bt; the temporary folder, with the backup in it, is only deleted when that worked.
finish() {
  status=$?
  trap - EXIT
  if [ -n "${backup:-}" ] && [ -d "$backup" ]; then
    rm -rf "$target"
    if mv "$backup" "$target"; then
      printf 'The installation failed; the bt %s that was installed is back in %s\n' "$version" "$target" >&2
    else
      printf 'error: the installation failed and the previous bt could not be put back; it is in %s (move it to %s)\n' "$backup" "$target" >&2
      exit "$status"
    fi
  fi
  [ -z "${tmp:-}" ] || rm -rf "$tmp"
  exit "$status"
}

report() {
  if installed="$("$link" --version 2>/dev/null)"; then
    say "Installed $installed: $target"
  else
    say "Installed bt $version in $target (but '$link --version' did not run; see above)"
  fi
  say "  $link -> $current/bt"

  case ":$PATH:" in
    *":$bin_dir:"*)
      found="$(command -v bt 2>/dev/null)"
      if [ -n "$found" ] && [ "$found" != "$link" ]; then
        say ""
        say "Note: 'bt' runs $found, which comes before $bin_dir in PATH."
      fi
      ;;
    *)
      case "$bin_dir" in
        "$HOME"/*) path_dir="\$HOME/${bin_dir#"$HOME"/}" ;;
        *) path_dir="$bin_dir" ;;
      esac
      case "${SHELL:-}" in
        */zsh) profile="~/.zshrc" ;;
        */bash) if [ "$os" = macos ]; then profile="~/.bash_profile"; else profile="~/.bashrc"; fi ;;
        */fish) profile="" ;;
        *) profile="~/.profile" ;;
      esac
      say ""
      say "$bin_dir is not in your PATH. Add it, then open a new terminal:"
      if [ -n "$profile" ]; then
        say "  echo 'export PATH=\"$path_dir:\$PATH\"' >> $profile"
      else
        say "  fish_add_path $path_dir"
      fi
      ;;
  esac

  others="$(ls "$install_dir/versions" 2>/dev/null | grep -vxF "$version" | tr '\n' ' ')"
  if [ -n "$others" ]; then
    say ""
    say "Other versions kept in $install_dir/versions: $others(rm -rf $install_dir/versions/<version> to remove one)"
  fi
  say ""
  say "Browser flows need a browser: run 'bt browser install' (add --headless-only for the headless shell alone)."
}

main() {
  tmp=""
  backup=""
  version="${BT_VERSION:-}"
  parse_args "$@"
  [ -n "${HOME:-}" ] || err "HOME is not set"
  base="${BT_DOWNLOAD_URL:-https://breaktest.io/downloads}"
  base="${base%/}"
  install_dir="${BT_INSTALL_DIR:-$HOME/.breaktest}"
  bin_dir="${BT_BIN_DIR:-$HOME/.local/bin}"
  case "$install_dir" in /*) ;; *) install_dir="$(pwd)/$install_dir" ;; esac
  case "$bin_dir" in /*) ;; *) bin_dir="$(pwd)/$bin_dir" ;; esac
  install_dir="${install_dir%/}"
  bin_dir="${bin_dir%/}"

  detect_platform
  check_targets
  # The download and the unpacked files stay inside the install folder until they are moved
  # into place: one file system, so the moves are renames.
  mkdir -p "$install_dir" || err "cannot create $install_dir"
  tmp="$(mktemp -d "$install_dir/.install.XXXXXX")" || err "cannot create a temporary folder in $install_dir"
  trap finish EXIT
  trap 'exit 130' INT TERM
  resolve_version
  fetch_and_verify
  install_files
  report
}

main "$@"
