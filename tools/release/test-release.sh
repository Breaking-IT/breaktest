#!/bin/bash
# Tests install.sh and publish.sh against local folders and stand-in tools: nothing is
# downloaded from, uploaded to or run on a real host.
#
#   tools/release/test-release.sh
#
# install.sh runs under sh, bash and dash (the ones present), publish.sh under bash with its
# remote-side scripts run by the system sh, and again with dash as sh when dash is present.
#
# Covers: a reinstall of the same version whose replacement move (or final link) fails keeps the
# old, working bt; a failed fresh install leaves nothing behind; a second publish to a
# destination another publish holds is refused without touching anything, and each publish
# stages under its own name.
set -uo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/bt-release-test.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
REAL_MV="$(command -v mv)"
REAL_LN="$(command -v ln)"
REAL_CP="$(command -v cp)"
PASS=0
FAILED=0

ok() {
  PASS=$((PASS + 1))
  echo "  ok   $*"
}
bad() {
  FAILED=$((FAILED + 1))
  echo "  FAIL $*"
}
check() { # check <description> <command...>
  local d="$1"
  shift
  if "$@"; then ok "$d"; else bad "$d"; fi
}
refused() { ! "$@"; }
to() { # to <file> <command...>: output to a file
  local f="$1"
  shift
  "$@" >"$f" 2>&1
}
contains() { # contains <file> <text>
  grep -qF -- "$2" "$1"
}

# ---------- install.sh ----------
case "$(uname -s)" in Darwin) OS=macos ;; *) OS=linux ;; esac
case "$(uname -m)" in aarch64 | arm64) ARCH=arm64 ;; *) ARCH=x86_64 ;; esac

# make_release <dir> <version> <marker>: a release whose bt prints "bt <version> <marker>".
make_release() {
  local dir="$1" v="$2" marker="$3" name="bt-$2-$OS-$ARCH"
  mkdir -p "$dir/$v" "$WORK/pack/$name"
  printf '#!/bin/sh\necho "bt %s %s"\n' "$v" "$marker" >"$WORK/pack/$name/bt"
  chmod 755 "$WORK/pack/$name/bt"
  (cd "$WORK/pack" && tar -czf "$dir/$v/$name.tar.gz" "$name")
  local sum
  sum="$(shasum -a 256 "$dir/$v/$name.tar.gz" | cut -d' ' -f1)"
  echo "$sum  $name.tar.gz" >"$dir/$v/SHA256SUMS.txt"
  echo "$v" >"$dir/latest.txt"
}

# shim <dir> <tool> <real> <case-pattern for the last argument> [<pattern for the first>]:
# a tool that fails when its last argument matches, else runs the real one.
shim() {
  mkdir -p "$1"
  cat >"$1/$2" <<EOF
#!/bin/sh
for a; do last=\$a; done
case "\$last" in
  $4) case "\$1" in ${5:-*}) exit 1 ;; esac ;;
esac
exec "$3" "\$@"
EOF
  chmod 755 "$1/$2"
}

run_install() { # run_install <shell> <name> <shim dir or ""> [args]
  local sh="$1" name="$2" shims="$3"
  shift 3
  HOME="$WORK/$name/home" BT_INSTALL_DIR="$WORK/$name/inst" BT_BIN_DIR="$WORK/$name/bin" \
    BT_DOWNLOAD_URL="file://$WORK/rel" PATH="${shims:+$shims:}$PATH" \
    "$sh" "$HERE/install.sh" "$@" >"$WORK/$name.out" 2>&1
}

test_install() {
  local sh="$1" n="inst-$(basename "$1")"
  echo "install.sh under $sh"
  rm -rf "$WORK/rel" "$WORK/$n"
  mkdir -p "$WORK/$n/home"
  make_release "$WORK/rel" 0.1.0 first
  check "first install runs" run_install "$sh" "$n" "" --version 0.1.0
  check "  bt works" test "$("$WORK/$n/bin/bt")" = "bt 0.1.0 first"
  make_release "$WORK/rel" 0.1.0 second

  # The new version's move to its place fails: the old one must be back.
  shim "$WORK/$n.shim-mv" mv "$REAL_MV" '*/versions/0.1.0' '*/unpack/*'
  check "reinstall with a failing move is an error" \
    refused run_install "$sh" "$n" "$WORK/$n.shim-mv" --version 0.1.0
  check "  current/bt still the old bt" test "$("$WORK/$n/inst/current/bt")" = "bt 0.1.0 first"
  check "  bin link still the old bt" test "$("$WORK/$n/bin/bt")" = "bt 0.1.0 first"
  check "  said the old one is back" contains "$WORK/$n.out" "is back in"
  check "  no temporary folder left" test -z "$(ls -A "$WORK/$n/inst" | grep '^\.install\.')"

  # The move aside is the one that fails: nothing was touched.
  shim "$WORK/$n.shim-mv2" mv "$REAL_MV" '*/previous' '*/versions/0.1.0'
  check "reinstall failing to set aside is an error" \
    refused run_install "$sh" "$n" "$WORK/$n.shim-mv2" --version 0.1.0
  check "  bin link still the old bt" test "$("$WORK/$n/bin/bt")" = "bt 0.1.0 first"

  # The new version is in place but the final link fails: rolled back too.
  shim "$WORK/$n.shim-ln" ln "$REAL_LN" '*/bin/bt'
  check "reinstall with a failing link is an error" \
    refused run_install "$sh" "$n" "$WORK/$n.shim-ln" --version 0.1.0
  check "  current/bt back to the old bt" test "$("$WORK/$n/inst/current/bt")" = "bt 0.1.0 first"
  check "  bin link still the old bt" test "$("$WORK/$n/bin/bt")" = "bt 0.1.0 first"

  # An interrupt right after the old copy is set aside (the stand-in signals the installer
  # once the rename has happened): the old bt must be back, through both links.
  for sig in INT TERM; do
    mkdir -p "$WORK/$n.shim-$sig"
    cat >"$WORK/$n.shim-$sig/mv" <<EOS
#!/bin/sh
for a; do last=\$a; done
"$REAL_MV" "\$@" || exit 1
case "\$last" in
  */previous) kill -$sig "\$PPID" ;;
esac
EOS
    chmod 755 "$WORK/$n.shim-$sig/mv"
    check "reinstall interrupted by $sig after the move aside is an error" \
      refused run_install "$sh" "$n" "$WORK/$n.shim-$sig" --version 0.1.0
    check "  current/bt still the old bt" test "$("$WORK/$n/inst/current/bt")" = "bt 0.1.0 first"
    check "  bin link still the old bt" test "$("$WORK/$n/bin/bt")" = "bt 0.1.0 first"
    check "  no temporary folder left" test -z "$(ls -A "$WORK/$n/inst" | grep '^\.install\.')"
  done

  # Without a failure the reinstall replaces it and leaves no backup.
  check "reinstall succeeds" run_install "$sh" "$n" "" --version 0.1.0
  check "  new bt" test "$("$WORK/$n/bin/bt")" = "bt 0.1.0 second"
  check "  no temporary folder left" test -z "$(ls -A "$WORK/$n/inst" | grep '^\.install\.')"

  # A failed first install leaves no versions/<v> and no temporary folder.
  local f="$n-fresh"
  mkdir -p "$WORK/$f/home"
  check "failed fresh install is an error" \
    refused run_install "$sh" "$f" "$WORK/$n.shim-mv" --version 0.1.0
  check "  nothing installed" test ! -e "$WORK/$f/bin/bt" -a ! -e "$WORK/$f/inst/versions/0.1.0"
  check "  no temporary folder left" test -z "$(ls -A "$WORK/$f/inst" | grep '^\.install\.')"
}

# ---------- publish.sh ----------
# The remote-side scripts run through `sh -s`; <shdir>, when given, puts a different sh first.
test_publish() {
  local label="$1" shdir="$2" n="pub-$1"
  local dest="$WORK/$n/dest" art="$WORK/$n/art" env_path="${shdir:+$shdir:}$PATH"
  echo "publish.sh ($label)"
  mkdir -p "$dest" "$art/cli" "$WORK/$n/shim"
  dest="$(cd "$dest" && pwd)" # as publish.sh spells it
  for v in 0.1.0 0.2.0 0.3.0; do
    echo "archive $v" >"$art/cli/bt-$v-linux-x86_64.tar.gz"
  done
  pub() { # pub <version> [args]
    local v="$1"
    shift
    PATH="$env_path" bash "$HERE/publish.sh" "$v" --dest "$dest" --artifacts "$art" --allow-missing "$@"
  }
  promote() { # promote <from> <to>
    PATH="$env_path" bash "$HERE/publish.sh" 0.2.0 --promote --from "$1" --dest "$2"
  }

  check "a publish to an empty destination works" to "$WORK/$n.p1" pub 0.1.0
  check "  version folder and latest.json" test -f "$dest/0.1.0/release.json" -a -f "$dest/latest.json"
  check "  lock removed" test ! -e "$dest/.publish.lock"
  check "  no staging left" test ! -e "$dest/.publish-staging"

  # A lock held by someone else: refused at once, nothing touched, lock stays.
  mkdir "$dest/.publish.lock"
  printf '99.1.1\nsomeone@elsewhere\n2026-12-03T10:00:00Z\n' >"$dest/.publish.lock/owner"
  check "a publish while the lock is held is an error" \
    refused to "$WORK/$n.p2" pub 0.2.0
  check "  names the lock" contains "$WORK/$n.p2" ".publish.lock"
  check "  tells how to clear a stale one" contains "$WORK/$n.p2" "rm -rf '$dest/.publish.lock'"
  check "  shows the owner" contains "$WORK/$n.p2" "someone@elsewhere"
  check "  lock left as it was" test "$(sed -n 1p "$dest/.publish.lock/owner")" = 99.1.1
  check "  nothing published" test ! -e "$dest/0.2.0"
  check "  first version intact" test -f "$dest/0.1.0/release.json"
  rm -rf "$dest/.publish.lock"

  # Two publishes at once: a cp that waits keeps the first inside its upload while the second starts.
  mkdir -p "$WORK/$n/slow"
  cat >"$WORK/$n/slow/cp" <<EOF
#!/bin/sh
for a; do last=\$a; done
case "\$last" in
  "$dest/.publish-staging/"*"/")
    "$REAL_CP" "\$@" || exit 1
    ls -A "\$last" >>"$WORK/$n/during-upload"
    while [ ! -e "$WORK/$n/release-first" ]; do sleep 0.1; done
    exit 0 ;;
esac
exec "$REAL_CP" "\$@"
EOF
  chmod 755 "$WORK/$n/slow/cp"
  : >"$WORK/$n/during-upload"
  # Stale staging of a killed earlier run is cleaned by the next one holding the lock.
  mkdir -p "$dest/.publish-staging/9999.1.1/.0.9.9.partial"
  # Unrelated hidden .partial entries in the destination must never be touched.
  mkdir "$dest/.unrelated.partial"
  echo keep >"$dest/.unrelated.partial/keep"
  echo keep >"$dest/.foo.partial"
  (
    export PATH="$WORK/$n/slow:$env_path"
    bash "$HERE/publish.sh" 0.2.0 --dest "$dest" --artifacts "$art" --allow-missing >"$WORK/$n.pa" 2>&1
  ) &
  local first=$! i=0
  while [ ! -s "$WORK/$n/during-upload" ] && [ $i -lt 100 ]; do
    sleep 0.1
    i=$((i + 1))
  done
  check "the first publish holds the lock" test -f "$dest/.publish.lock/owner"
  check "  it stages under its own name" bash -c "grep -qx '\.0\.2\.0\.partial' '$WORK/$n/during-upload'"
  check "a concurrent publish is refused" \
    refused to "$WORK/$n.pb" pub 0.2.0
  check "  names the lock" contains "$WORK/$n.pb" ".publish.lock"
  check "  does not delete the first one's staging" bash -c "ls -A '$dest'/.publish-staging/*/ | grep -qx '\.0\.2\.0\.partial'"
  check "  lock still the first one's" test -f "$dest/.publish.lock/owner"
  : >"$WORK/$n/release-first"
  check "the first publish finishes" wait "$first"
  check "  published complete" test -f "$dest/0.2.0/release.json" -a -f "$dest/0.2.0/bt-0.2.0-linux-x86_64.tar.gz"
  check "  earlier version intact" test -f "$dest/0.1.0/release.json"
  check "  latest is 0.2.0" test "$(cat "$dest/latest.txt")" = 0.2.0
  check "  lock removed" test ! -e "$dest/.publish.lock"
  check "  staging (stale and own) gone" test ! -e "$dest/.publish-staging"
  check "  unrelated .partial entries survived the publish" test "$(cat "$dest/.unrelated.partial/keep")" = keep -a "$(cat "$dest/.foo.partial")" = keep

  # Failure paths release the lock: a refused (already published) version.
  check "republishing a version is an error" refused to "$WORK/$n.pc" pub 0.2.0
  check "  lock removed" test ! -e "$dest/.publish.lock"
  # --dry-run neither locks nor changes anything.
  check "dry run works" to "$WORK/$n.pd" pub 0.3.0 --dry-run
  check "  no lock, no folder" test ! -e "$dest/.publish.lock" -a ! -e "$dest/0.3.0"
  # Staging setup failing after the lock was taken must release the lock, and a retry works.
  echo "not a folder" >"$dest/.publish-staging"
  check "publish with .publish-staging as a file is an error" refused to "$WORK/$n.pg" pub 0.3.0
  check "  says what is wrong" contains "$WORK/$n.pg" ".publish-staging exists and is not a folder"
  check "  no lock left, nothing published" test ! -e "$dest/.publish.lock" -a ! -e "$dest/0.3.0"
  check "  the file is untouched" test "$(cat "$dest/.publish-staging")" = "not a folder"
  rm -f "$dest/.publish-staging"
  check "  after removing it a retry publishes" to "$WORK/$n.ph" pub 0.3.0
  check "  published, lock removed" test -f "$dest/0.3.0/release.json" -a ! -e "$dest/.publish.lock"
  # The run's own staging folder cannot be created (a read-only .publish-staging).
  if [ "$(id -u)" != 0 ]; then
    mkdir "$dest/.publish-staging"
    chmod 555 "$dest/.publish-staging"
    for v in 0.4.0; do echo "archive $v" >"$art/cli/bt-$v-linux-x86_64.tar.gz"; done
    check "publish with a read-only .publish-staging is an error" refused to "$WORK/$n.pi" pub 0.4.0
    check "  says what is wrong" contains "$WORK/$n.pi" "cannot create the staging folder"
    check "  no lock left" test ! -e "$dest/.publish.lock"
    chmod 755 "$dest/.publish-staging"
    check "  after fixing it a retry publishes" to "$WORK/$n.pj" pub 0.4.0
    check "  published, lock removed" test -f "$dest/0.4.0/release.json" -a ! -e "$dest/.publish.lock"
  fi
  # Promote takes the lock too.
  mkdir -p "$WORK/$n/prod"
  mkdir "$WORK/$n/prod/.unrelated.partial"
  echo keep >"$WORK/$n/prod/.unrelated.partial/keep"
  echo keep >"$WORK/$n/prod/.foo.partial"
  mkdir "$WORK/$n/prod/.publish.lock"
  check "promote while the destination is locked is an error" \
    refused to "$WORK/$n.pe" promote "$dest" "$WORK/$n/prod"
  rm -rf "$WORK/$n/prod/.publish.lock"
  echo "not a folder" >"$WORK/$n/prod/.publish-staging"
  check "promote with .publish-staging as a file is an error" refused to "$WORK/$n.pk" promote "$dest" "$WORK/$n/prod"
  check "  says what is wrong" contains "$WORK/$n.pk" ".publish-staging exists and is not a folder"
  check "  no lock left, nothing promoted" test ! -e "$WORK/$n/prod/.publish.lock" -a ! -e "$WORK/$n/prod/0.2.0"
  rm -f "$WORK/$n/prod/.publish-staging"
  check "promote works" to "$WORK/$n.pf" promote "$dest" "$WORK/$n/prod"
  check "  unrelated .partial entries survived the promote" test "$(cat "$WORK/$n/prod/.unrelated.partial/keep")" = keep -a "$(cat "$WORK/$n/prod/.foo.partial")" = keep
  check "  promoted, lock removed, no staging" test -f "$WORK/$n/prod/0.2.0/release.json" -a ! -e "$WORK/$n/prod/.publish.lock" -a ! -e "$WORK/$n/prod/.publish-staging"
}

for s in sh bash dash; do
  if command -v "$s" >/dev/null 2>&1; then
    test_install "$(command -v "$s")"
  else
    echo "install.sh under $s: skipped (not installed)"
  fi
done
test_publish system ""
if command -v dash >/dev/null 2>&1; then
  mkdir -p "$WORK/dash-as-sh"
  ln -s "$(command -v dash)" "$WORK/dash-as-sh/sh"
  test_publish dash "$WORK/dash-as-sh"
else
  echo "publish.sh with dash as sh: skipped (not installed)"
fi

echo
echo "$PASS passed, $FAILED failed"
[ "$FAILED" -eq 0 ]
