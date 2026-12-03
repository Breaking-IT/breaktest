#!/bin/bash
# Publishes a version's installers and bt archives to a website's release-files folder, or
# promotes a published version from one site to another on the same host:
#
#   tools/release/publish.sh <version> (--site acc|prod | --dest <dest>)
#                            [--latest | --no-latest] [--allow-missing] [--artifacts <dir>]
#                            [--dry-run]
#   tools/release/publish.sh <version> --promote (--site prod | --dest <dest>)
#                            [--from-site acc | --from <dest>] [--latest | --no-latest] [--dry-run]
#
#   <version>        SemVer, as the build scripts take it (tools/installer/version.sh); the
#                    published folder and the file names carry it without build metadata
#   --site acc       --dest jvangaalen@192.168.4.20:/home/jvangaalen/docker/breaktest-acceptance/release-files
#                    (https://acc.breaktest.io/downloads/)
#   --site prod      --dest jvangaalen@192.168.4.20:/home/jvangaalen/docker/breaktest.io/release-files
#                    (https://breaktest.io/downloads/)
#   --dest <dest>    user@host:/path (over ssh, -o BatchMode=yes) or a local folder; it must exist
#   --latest         also make a prerelease (a version with -) the latest
#   --no-latest      leave latest.json, latest.txt and install.sh as they are
#   --allow-missing  publish without the files not built (each one a warning, its key left out
#                    of release.json) instead of failing
#   --artifacts      where the built files are; default target/installer ({macos,linux,windows,cli}/)
#   --dry-run        stage and print everything, touch nothing at the destination
#   --promote        copy <from>/<version>/ to <dest>/<version>/ on the destination host itself
#                    (one ssh; nothing uploaded); with --site prod, <from> defaults to acc
#   --from <dest>, --from-site acc|prod
#                    where --promote copies from; must be on the same host as <dest> (or both local)
#
# Publishing collects the 13 files of the version (below), the repository's LICENSE as
# LICENSE.txt, SHA256SUMS.txt (`<sha256>  <name>` of every file but itself and release.json,
# which lists its checksum) and release.json, uploads them to <dest>/.publish-staging/<id>/ and
# renames that to <dest>/<version>/. A version already there is refused: published folders are
# never changed (Cloudflare caches .exe, .gz, .zst, ... for a long time), so a fix gets a new
# version. Then, unless --no-latest (default for prereleases), latest.json (release.json's
# copy), latest.txt (`<version>`) and install.sh (tools/release/install.sh) are written in
# <dest>/, each through a temporary name and a rename. Promoting copies the same three from
# <from>: latest.json from <from>/<version>/release.json and <from>/install.sh (the one tested
# there; the repository's when <from> has none).
#
# Files, by key of release.json (<v> without build metadata):
#   macos-arm64         macos/BreakTest-<v>-macos-arm64.pkg
#   macos-x86_64        macos/BreakTest-<v>-macos-x86_64.pkg
#   windows-x64         windows/BreakTest-<v>-windows-x64-setup.exe
#   linux-x86_64-deb    linux/breaktest_<v>_amd64.deb
#   linux-x86_64-rpm    linux/breaktest-<v>-1.x86_64.rpm
#   linux-x86_64-arch   linux/breaktest-<v>-1-x86_64.pkg.tar.zst
#   linux-arm64-deb     linux/breaktest_<v>_arm64.deb
#   linux-arm64-rpm     linux/breaktest-<v>-1.aarch64.rpm
#   cli-linux-x86_64    cli/bt-<v>-linux-x86_64.tar.gz
#   cli-linux-arm64     cli/bt-<v>-linux-arm64.tar.gz
#   cli-macos-arm64     cli/bt-<v>-macos-arm64.tar.gz
#   cli-macos-x86_64    cli/bt-<v>-macos-x86_64.tar.gz
#   checksums, license  SHA256SUMS.txt, LICENSE.txt (made here)
#
# Uses rsync when both ends have it, else tar over ssh. The ssh command is BT_PUBLISH_SSH
# (default ssh; split on spaces, e.g. "ssh -p 2222").
#
# One publish (or promote) at a time per destination: the run takes the lock folder
# <dest>/.publish.lock (mkdir, on the host where the files are) for its whole length and
# removes it on every way out. A second run fails at once, naming the lock and the command that
# clears it when no publish is running (a killed run, or a lost ssh connection, can leave one).
# Every run also stages in a folder of its own, <dest>/.publish-staging/<id>/ (on the
# destination's file system, so the final moves are renames). A run removes its own staging; the
# next run removes a killed run's leftovers, once it holds the lock. Nothing outside
# .publish-staging/ is ever deleted at the destination.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
# shellcheck source=../installer/version.sh
. "$REPO/tools/installer/version.sh"

ACC_DEST="jvangaalen@192.168.4.20:/home/jvangaalen/docker/breaktest-acceptance/release-files"
ACC_URL="https://acc.breaktest.io/downloads"
PROD_DEST="jvangaalen@192.168.4.20:/home/jvangaalen/docker/breaktest.io/release-files"
PROD_URL="https://breaktest.io/downloads"
SSH="${BT_PUBLISH_SSH:-ssh}"

fail() {
  echo "error: $*" >&2
  exit 1
}
step() {
  echo "==> $*" >&2
}
warn() {
  echo "warning: $*" >&2
}

VERSION_IN=""
DEST=""
DEST_URL=""
FROM=""
PROMOTE=false
LATEST=auto
ALLOW_MISSING=false
DRY_RUN=false
ARTIFACTS="$REPO/target/installer"
site_dest() {
  case "$1" in
    acc) echo "$ACC_DEST" ;;
    prod) echo "$PROD_DEST" ;;
    *) fail "--site and --from-site take acc or prod, not $1" ;;
  esac
}
site_url() {
  case "$1" in acc) echo "$ACC_URL" ;; prod) echo "$PROD_URL" ;; esac
}
SITE=""
while [ $# -gt 0 ]; do
  case "$1" in
    --site) SITE="${2:?--site needs acc or prod}"; DEST="$(site_dest "$SITE")"; DEST_URL="$(site_url "$SITE")"; shift 2 ;;
    --dest) DEST="${2:?--dest needs a value}"; DEST_URL=""; shift 2 ;;
    --from-site) FROM="$(site_dest "${2:?--from-site needs acc or prod}")"; shift 2 ;;
    --from) FROM="${2:?--from needs a value}"; shift 2 ;;
    --promote) PROMOTE=true; shift ;;
    --latest) LATEST=true; shift ;;
    --no-latest) LATEST=false; shift ;;
    --allow-missing) ALLOW_MISSING=true; shift ;;
    --artifacts) ARTIFACTS="${2:?--artifacts needs a value}"; shift 2 ;;
    --dry-run) DRY_RUN=true; shift ;;
    -h | --help) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" | sed '$d'; exit 0 ;;
    -*) fail "unknown option $1 (see --help)" ;;
    *)
      [ -z "$VERSION_IN" ] || fail "one version only ($VERSION_IN, $1)"
      VERSION_IN="$1"
      shift
      ;;
  esac
done
[ -n "$VERSION_IN" ] || fail "no version given (see --help)"
version_check "$VERSION_IN" || exit 1
V="$(version_file "$VERSION_IN")"
[ -n "$DEST" ] || fail "no destination: --site acc|prod or --dest <dest>"
if [ "$PROMOTE" = true ]; then
  if [ -z "$FROM" ]; then
    [ "$SITE" = prod ] || fail "--promote needs --from <dest> or --from-site acc|prod"
    FROM="$ACC_DEST"
  fi
  [ "$ALLOW_MISSING" = false ] || fail "--allow-missing does not apply to --promote"
else
  [ -z "$FROM" ] || fail "--from and --from-site go with --promote"
fi
if [ "$LATEST" = auto ]; then
  case "$V" in
    *-*) LATEST=false; echo "note: $V is a prerelease: latest stays as it is (pass --latest to change that)" >&2 ;;
    *) LATEST=true ;;
  esac
fi

# A destination: host (empty for a local folder) and path. Remote as rsync reads it: a colon
# before the first slash.
dest_host() {
  case "$1" in
    [!/]*:*) case "${1%%:*}" in */*) ;; *) echo "${1%%:*}" ;; esac ;;
  esac
}
dest_path() {
  local host
  host="$(dest_host "$1")"
  if [ -n "$host" ]; then
    echo "${1#*:}"
  else
    echo "$1"
  fi
}
# Single-quoted for a POSIX shell.
q() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}
# Runs the POSIX sh script on stdin at <host> (locally when empty).
at() {
  if [ -n "$1" ]; then
    # shellcheck disable=SC2086 # BT_PUBLISH_SSH may carry options
    $SSH -o BatchMode=yes "$1" sh -s
  else
    sh -s
  fi
}

HOST="$(dest_host "$DEST")"
DPATH="$(dest_path "$DEST")"
[ -n "$DPATH" ] || fail "--dest $DEST has no path"
if [ -z "$HOST" ]; then
  [ -d "$DPATH" ] || fail "$DPATH is not a folder (create it first)"
  DPATH="$(cd "$DPATH" && pwd)"
fi
WHERE="${HOST:+$HOST:}$DPATH"

INSTALL_SH="$HERE/install.sh"
[ -f "$INSTALL_SH" ] || fail "$INSTALL_SH is missing"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/bt-publish.XXXXXX")"
# This run's id: in every staging name at the destination and in the lock's owner file.
ID="$$.$(date +%s).$RANDOM"
LOCKED=false
LOCK=".publish.lock"
# This run's staging at the destination: <dest>/.publish-staging/<id>/, the only place the
# publisher puts files before the renames (same file system as <dest>, so they are renames), and
# the only place it ever deletes from. The remote scripts get these as STG, PV, PJ, PT, PI.
STAGING_ROOT=".publish-staging"
STG="$STAGING_ROOT/$ID"
PV=".$V.partial"
PJ=".latest.json.partial"
PT=".latest.txt.partial"
PI=".install.sh.partial"

# The destination's lock: a folder, taken by mkdir (atomic, on the host where the files are),
# with this run's id in <lock>/owner. Taken when the destination is going to change (not for
# --dry-run). As the lock holder, this also removes the staging leftovers of killed runs.
acquire_lock() {
  step "Locking $WHERE/$LOCK"
  {
    echo "D=$(q "$DPATH"); L=$(q "$LOCK"); ID=$(q "$ID"); R=$(q "$STAGING_ROOT"); WHO=$(q "${USER:-?}@$(hostname)")"
    cat <<'EOF'
[ -d "$D" ] || { echo "error: $D is not a folder (create it first)" >&2; exit 1; }
cd "$D" || exit 1
if ! mkdir "$L" 2>/dev/null; then
  echo "error: $D/$L exists: another publish to this destination is running ($(tr '\n' ' ' <"$L/owner" 2>/dev/null))." >&2
  echo "  Wait for it. If none is running (it was killed, or its connection was lost), remove the lock and run again:" >&2
  echo "    rm -rf '$D/$L'" >&2
  exit 1
fi
# From here this script owns the lock: any failure below removes it again (nothing else
# would: the caller only knows the lock once this script has succeeded).
ok=false
trap '[ "$ok" = true ] || rm -rf "$L"' EXIT
printf '%s\n%s\n%s\n' "$ID" "$WHO" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$L/owner" ||
  { echo "error: cannot write $D/$L/owner" >&2; exit 1; }
# Leftovers of killed runs: the staging folders of the publisher, nothing else.
if [ -L "$R" ] || { [ -e "$R" ] && [ ! -d "$R" ]; }; then
  echo "error: $D/$R exists and is not a folder (publish.sh keeps its staging in it): move it away and run again" >&2
  exit 1
fi
if [ -d "$R" ]; then
  for f in "$R"/* "$R"/.[!.]*; do
    [ -e "$f" ] && rm -rf "$f"
  done
else
  mkdir "$R" || { echo "error: cannot create the staging folder $D/$R" >&2; exit 1; }
fi
mkdir "$R/$ID" || { echo "error: cannot create the staging folder $D/$R/$ID" >&2; exit 1; }
ok=true
exit 0
EOF
  } >"$TMP/lock.sh"
  at "$HOST" <"$TMP/lock.sh" || fail "cannot lock $WHERE (see above); nothing was changed"
  LOCKED=true
}
# Removes this run's staging and the lock (when its owner file is this run's).
release_lock() {
  [ "$LOCKED" = true ] || return 0
  LOCKED=false
  {
    echo "D=$(q "$DPATH"); L=$(q "$LOCK"); ID=$(q "$ID"); R=$(q "$STAGING_ROOT")"
    cat <<'EOF'
cd "$D" || exit 1
rm -rf "$R/$ID"
rmdir "$R" 2>/dev/null
if [ "$(sed -n 1p "$L/owner" 2>/dev/null)" = "$ID" ]; then
  rm -rf "$L"
else
  echo "warning: $D/$L is not this run's any more; left as it is" >&2
fi
exit 0
EOF
  } >"$TMP/unlock.sh"
  at "$HOST" <"$TMP/unlock.sh" ||
    warn "cannot remove the lock $WHERE/$LOCK; if no publish is running, remove it: ${HOST:+$SSH $HOST }rm -rf '$DPATH/$LOCK'"
}
cleanup() {
  status=$?
  trap - EXIT
  release_lock
  rm -rf "$TMP"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# Messages from the scripts run at the destination: "error: ..." lines go to stderr as they are.
report_url() {
  if [ -n "$DEST_URL" ]; then
    echo "  $DEST_URL/$V/" >&2
    [ "$LATEST" = true ] && echo "  $DEST_URL/latest.json, $DEST_URL/latest.txt; install.sh at the site's top" >&2
  fi
  return 0
}

# ---------- promote ----------
if [ "$PROMOTE" = true ]; then
  FHOST="$(dest_host "$FROM")"
  FPATH="$(dest_path "$FROM")"
  [ "$FHOST" = "$HOST" ] || fail "--promote copies on one host: $FROM and $DEST are not on the same one (publish to $DEST instead)"
  if [ -z "$FHOST" ]; then
    [ -d "$FPATH" ] || fail "$FPATH is not a folder"
    FPATH="$(cd "$FPATH" && pwd)"
  fi
  [ "$FPATH" != "$DPATH" ] || fail "--from and --dest are the same folder"
  step "Promoting $V: ${FHOST:+$FHOST:}$FPATH/$V/ -> $WHERE/$V/ (latest: $LATEST)"
  {
    echo "set -e"
    echo "F=$(q "$FPATH"); D=$(q "$DPATH"); V=$(q "$V"); LATEST=$LATEST; STG=$(q "$STG"); PV=$(q "$PV"); PJ=$(q "$PJ"); PT=$(q "$PT"); PI=$(q "$PI")"
    cat <<'EOF'
[ -d "$F/$V" ] && [ -f "$F/$V/release.json" ] || { echo "error: $F/$V/ is not a published version (no release.json)" >&2; exit 1; }
[ -d "$D" ] || { echo "error: $D is not a folder (create it first)" >&2; exit 1; }
cd "$D" || exit 1
[ ! -e "$V" ] || { echo "error: $D/$V already exists; a published version is never changed (bump the version)" >&2; exit 1; }
rm -rf "$STG/$PV" "$STG/$PJ" "$STG/$PT" "$STG/$PI"
trap 'rm -rf "$STG/$PV" "$STG/$PJ" "$STG/$PT" "$STG/$PI"' EXIT
cp -pR "$F/$V" "$STG/$PV"
if [ "$LATEST" = true ]; then
  cp "$F/$V/release.json" "$STG/$PJ"
  printf '%s\n' "$V" >"$STG/$PT"
  if [ -f "$F/install.sh" ]; then
    cp "$F/install.sh" "$STG/$PI"
    echo "  install.sh from $F" >&2
  else
    cat >"$STG/$PI" <<'BT_INSTALL_SH_END'
@INSTALL_SH@
BT_INSTALL_SH_END
    echo "  install.sh from the repository ($F has none)" >&2
  fi
  chmod 644 "$STG/$PJ" "$STG/$PT" "$STG/$PI"
fi
[ ! -e "$V" ] || { echo "error: $D/$V appeared meanwhile" >&2; exit 1; }
mv "$STG/$PV" "$V"
if [ "$LATEST" = true ]; then
  mv -f "$STG/$PJ" latest.json
  mv -f "$STG/$PT" latest.txt
  mv -f "$STG/$PI" install.sh
fi
trap - EXIT
EOF
  } >"$TMP/promote.sh.in"
  if [ "$DRY_RUN" = true ]; then
    echo "Dry run: would run this at ${FHOST:-this machine} (@INSTALL_SH@: tools/release/install.sh):" >&2
    cat "$TMP/promote.sh.in" >&2
    exit 0
  fi
  # The repository's install.sh, inline, for a <from> without one.
  ! grep -qx 'BT_INSTALL_SH_END' "$INSTALL_SH" || fail "install.sh contains the line BT_INSTALL_SH_END"
  sed -e "/^@INSTALL_SH@\$/r $INSTALL_SH" -e '/^@INSTALL_SH@$/d' "$TMP/promote.sh.in" >"$TMP/promote.sh"
  acquire_lock
  at "$HOST" <"$TMP/promote.sh" || fail "promoting failed (nothing changed at $WHERE/$V; see above)"
  echo "Promoted $V to $WHERE/$V/" >&2
  report_url
  exit 0
fi

# ---------- publish: gather ----------
step "Collecting $V from $ARTIFACTS"
FILES="macos-arm64 macos BreakTest-$V-macos-arm64.pkg
macos-x86_64 macos BreakTest-$V-macos-x86_64.pkg
windows-x64 windows BreakTest-$V-windows-x64-setup.exe
linux-x86_64-deb linux breaktest_${V}_amd64.deb
linux-x86_64-rpm linux breaktest-$V-1.x86_64.rpm
linux-x86_64-arch linux breaktest-$V-1-x86_64.pkg.tar.zst
linux-arm64-deb linux breaktest_${V}_arm64.deb
linux-arm64-rpm linux breaktest-$V-1.aarch64.rpm
cli-linux-x86_64 cli bt-$V-linux-x86_64.tar.gz
cli-linux-arm64 cli bt-$V-linux-arm64.tar.gz
cli-macos-arm64 cli bt-$V-macos-arm64.tar.gz
cli-macos-x86_64 cli bt-$V-macos-x86_64.tar.gz"
UP="$TMP/up"
VD="$UP/$PV"
mkdir -p "$VD"
: >"$TMP/keys"
missing=0
found=0
while read -r key dir name; do
  src="$ARTIFACTS/$dir/$name"
  if [ -f "$src" ]; then
    # A clone where the file system has them (APFS), else a copy.
    cp -c "$src" "$VD/$name" 2>/dev/null || cp "$src" "$VD/$name"
    echo "$key $name" >>"$TMP/keys"
    found=$((found + 1))
  else
    missing=$((missing + 1))
    if [ "$ALLOW_MISSING" = true ]; then
      warn "$dir/$name is missing: left out ($key)"
    else
      echo "error: $dir/$name is missing ($key)" >&2
    fi
  fi
done <<EOF
$FILES
EOF
[ "$missing" -eq 0 ] || [ "$ALLOW_MISSING" = true ] || fail "$missing file(s) missing in $ARTIFACTS (build them, or pass --allow-missing)"
[ "$found" -gt 0 ] || fail "no file of $V in $ARTIFACTS"
cp "$REPO/LICENSE" "$VD/LICENSE.txt"
echo "license LICENSE.txt" >>"$TMP/keys"

# ---------- publish: checksums, release.json ----------
if command -v sha256sum >/dev/null; then
  sha256() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null; then
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
  fail "sha256sum or shasum is needed"
fi
size() {
  wc -c <"$1" | tr -d ' '
}
(cd "$VD" && ls) | LC_ALL=C sort | while read -r name; do
  echo "$(sha256 "$VD/$name")  $name"
done >"$TMP/SHA256SUMS.txt"
mv "$TMP/SHA256SUMS.txt" "$VD/SHA256SUMS.txt"
# The keys in the schema's order: the files, then checksums, then license.
{ grep -v '^license ' "$TMP/keys"; echo "checksums SHA256SUMS.txt"; echo "license LICENSE.txt"; } >"$TMP/keys.ordered"
# Every value is a version (checked above), a fixed file name, a number or a hex digest: no
# character needs escaping in JSON.
PUBLISHED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
{
  printf '{\n  "version": "%s",\n  "published": "%s",\n  "base": "/downloads/%s/",\n  "files": {\n' "$V" "$PUBLISHED" "$V"
  n="$(wc -l <"$TMP/keys.ordered" | tr -d ' ')"
  i=0
  while read -r key name; do
    i=$((i + 1))
    sep=","
    [ "$i" -lt "$n" ] || sep=""
    printf '    "%s": {"name": "%s", "size": %s, "sha256": "%s"}%s\n' \
      "$key" "$name" "$(size "$VD/$name")" "$(sha256 "$VD/$name")" "$sep"
  done <"$TMP/keys.ordered"
  printf '  }\n}\n'
} >"$VD/release.json"
if command -v python3 >/dev/null; then
  python3 -I -c '
import json, sys
r = json.load(open(sys.argv[1]))
assert set(r) == {"version", "published", "base", "files"}, r.keys()
for k, f in r["files"].items():
    assert set(f) == {"name", "size", "sha256"} and isinstance(f["size"], int) and len(f["sha256"]) == 64, k
' "$VD/release.json" || fail "release.json does not parse (a bug in publish.sh)"
fi
if [ "$LATEST" = true ]; then
  cp "$VD/release.json" "$UP/$PJ"
  printf '%s\n' "$V" >"$UP/$PT"
  cp "$INSTALL_SH" "$UP/$PI"
fi
# What the web server reads: files 644, folders 755 (mktemp's 700 must not reach <dest>).
chmod 755 "$UP" "$VD"
find "$UP" -type f -exec chmod 644 {} +
xattr -cr "$UP" 2>/dev/null || true

echo "Staged $V ($found of 12 files, plus LICENSE.txt, SHA256SUMS.txt, release.json; latest: $LATEST):" >&2
(cd "$VD" && ls -l | sed 1d | awk '{ printf "  %12s  %s\n", $5, $NF }') >&2
UPLOAD="$(cd "$UP" && ls -A)"

if [ "$DRY_RUN" = true ]; then
  echo >&2
  echo "release.json:" >&2
  cat "$VD/release.json" >&2
  echo >&2
  echo "Dry run: would" >&2
  echo "  take the lock $WHERE/$LOCK, stage in $WHERE/$STG; check that $WHERE/$V does not exist" >&2
  echo "  upload $(echo "$UPLOAD" | tr '\n' ' ')to $WHERE/" >&2
  echo "  rename $STG/$PV to $V" >&2
  [ "$LATEST" = true ] && echo "  rename $STG/$PJ, $STG/$PT, $STG/$PI to latest.json, latest.txt ($V), install.sh" >&2
  exit 0
fi

# ---------- publish: upload ----------
acquire_lock
step "Checking $WHERE"
{
  echo "D=$(q "$DPATH"); V=$(q "$V")"
  cat <<'EOF'
[ -d "$D" ] || { echo "error: $D is not a folder (create it first)" >&2; exit 1; }
cd "$D" || exit 1
[ ! -e "$V" ] || { echo "error: $D/$V already exists; a published version is never changed (bump the version)" >&2; exit 1; }
if command -v rsync >/dev/null; then echo rsync; else echo tar; fi
EOF
} >"$TMP/check.sh"
REMOTE_TOOL="$(at "$HOST" <"$TMP/check.sh")" || fail "the check at $WHERE failed (see above)"

step "Uploading to $WHERE/$STG"
# Each entry by name: a trailing-slash source would give <dest> itself the staging folder's mode.
set -f
# shellcheck disable=SC2086 # the entries have no spaces (version and fixed names)
if [ -z "$HOST" ]; then
  for entry in $UPLOAD; do cp -pR "$UP/$entry" "$DPATH/$STG/"; done
elif [ "$REMOTE_TOOL" = rsync ] && command -v rsync >/dev/null; then
  (cd "$UP" && rsync -a -e "$SSH -o BatchMode=yes" $UPLOAD "$HOST:$DPATH/$STG/")
else
  # bsdtar (macOS) would add extended attributes GNU tar warns about.
  tar_opts=""
  ! tar --version 2>/dev/null | grep -q bsdtar || tar_opts="--no-xattrs --no-mac-metadata"
  (cd "$UP" && COPYFILE_DISABLE=1 tar $tar_opts -cf - $UPLOAD) | $SSH -o BatchMode=yes "$HOST" "cd $(q "$DPATH/$STG") && tar -xf -"
fi
set +f

step "Putting $V in place (latest: $LATEST)"
{
  echo "D=$(q "$DPATH"); V=$(q "$V"); LATEST=$LATEST; STG=$(q "$STG"); PV=$(q "$PV"); PJ=$(q "$PJ"); PT=$(q "$PT"); PI=$(q "$PI")"
  cat <<'EOF'
cd "$D" || exit 1
if [ -e "$V" ]; then
  rm -rf "$STG/$PV" "$STG/$PJ" "$STG/$PT" "$STG/$PI"
  echo "error: $D/$V appeared meanwhile; nothing changed" >&2
  exit 1
fi
mv "$STG/$PV" "$V" || exit 1
if [ "$LATEST" = true ]; then
  mv -f "$STG/$PJ" latest.json && mv -f "$STG/$PT" latest.txt &&
    mv -f "$STG/$PI" install.sh || { echo "error: $V is published, but latest.json, latest.txt or install.sh was not replaced" >&2; exit 1; }
fi
EOF
} >"$TMP/finish.sh"
at "$HOST" <"$TMP/finish.sh" || fail "finishing at $WHERE failed (see above)"
echo "Published $V to $WHERE/$V/" >&2
report_url
