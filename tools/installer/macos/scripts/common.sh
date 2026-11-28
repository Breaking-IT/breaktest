# Shared by the .pkg's postinstall scripts, which Installer runs as root with
#   $1 the package, $2 its install location, $3 the target volume ("/").
#
# For checks without installing, these environment variables move everything into a scratch
# folder (Installer itself never sets them):
#   BT_PKG_TARGET          the root the app and /usr/local/bin are under, instead of $3
#   BT_SYSTEM_BROWSER_DIR  the machine-wide browser folder (bt reads it too)
#   BT_PKG_LOG             the log file
#   BT_PKG_BROWSER_TIMEOUT seconds before a browser download is given up (default 3300,
#                          under the browser packages' script timeout of 3600)

ROOT="${BT_PKG_TARGET:-${3:-/}}"
ROOT="${ROOT%/}"
APP="$ROOT/Applications/BreakTest Studio.app"
BT="$APP/Contents/MacOS/bt"
SUPPORT="$ROOT/Library/Application Support/BreakTest"
SYSTEM_DIR="${BT_SYSTEM_BROWSER_DIR:-$SUPPORT/browser}"
LOG="${BT_PKG_LOG:-$SUPPORT/installer.log}"

umask 022

# Writes to Installer's own log (/var/log/install.log, the script's standard output) and to
# $LOG, which stays readable by every user.
say() {
  echo "BreakTest: $*"
  echo "$(date '+%Y-%m-%d %H:%M:%S') $*" >>"$LOG"
}

open_log() {
  mkdir -p "$(dirname "$LOG")"
  chmod 755 "$(dirname "$LOG")" 2>/dev/null
  touch "$LOG"
  chmod 644 "$LOG"
}

# Kills a process and everything it started.
kill_tree() {
  local child
  for child in $(pgrep -P "$1" 2>/dev/null); do
    kill_tree "$child"
  done
  kill "$1" 2>/dev/null
}

# install_browser <title> [--headless-only]: runs the installed bt's `browser install --system`.
# Never fails the installation: when the download fails or times out, it says so in the log and
# leaves browser support to Studio's "Install browser support" or a later `sudo bt browser
# install --system`.
install_browser() {
  local title="$1" option="${2:-}"
  open_log
  say "$title: installing into $SYSTEM_DIR (details in $LOG)"
  if [ ! -x "$BT" ]; then
    say "NOTE: $title was not installed: $BT is missing. Run the installer again."
    return 0
  fi
  # Root's run sees no one's home: a private, empty HOME and TMPDIR, removed afterwards, and
  # only the variables it needs (a proxy, if the installer was given one).
  local home
  home="$(mktemp -d /tmp/breaktest-pkg.XXXXXX)" || home=""
  if [ -z "$home" ]; then
    say "NOTE: $title was not installed: cannot create a temporary folder."
    return 0
  fi
  local env_args=(PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME="$home" TMPDIR="$home/"
    BT_SYSTEM_BROWSER_DIR="$SYSTEM_DIR")
  local name
  for name in HTTPS_PROXY https_proxy HTTP_PROXY http_proxy NO_PROXY no_proxy; do
    if [ -n "${!name:-}" ]; then env_args+=("$name=${!name}"); fi
  done
  echo "----- bt browser install --system${option:+ $option} ($(date '+%Y-%m-%d %H:%M:%S'))" >>"$LOG"
  (cd / && exec env -i "${env_args[@]}" "$BT" browser install --system $option) >>"$LOG" 2>&1 </dev/null &
  local pid=$! waited=0 timeout="${BT_PKG_BROWSER_TIMEOUT:-3300}" status
  # Installer shows no progress for scripts: a line in its log every 15 seconds.
  while kill -0 "$pid" 2>/dev/null; do
    if [ "$waited" -ge "$timeout" ]; then
      kill_tree "$pid"
      say "gave up after $timeout seconds"
      break
    fi
    sleep 1
    waited=$((waited + 1))
    if [ $((waited % 15)) -eq 0 ]; then
      say "still downloading after ${waited}s: $(du -sm "$SYSTEM_DIR" 2>/dev/null | cut -f1) MB in $SYSTEM_DIR"
    fi
  done
  # (Its "Terminated" job message, after a timeout, is not wanted in Installer's log.)
  wait "$pid" 2>/dev/null
  status=$?
  rm -rf "$home"
  if [ -d "$SYSTEM_DIR" ]; then
    # Readable and runnable by every user, whatever the archive's modes.
    chmod 755 "$(dirname "$SYSTEM_DIR")" 2>/dev/null
    chmod -R a+rX "$SYSTEM_DIR"
  fi
  if [ "$status" -eq 0 ]; then
    say "$title: installed in $SYSTEM_DIR"
  else
    say "NOTE: $title could not be installed now (bt exited with $status; its output is in $LOG)."
    say "NOTE: BreakTest Studio and bt are installed and work; browser flows need this download."
    say "NOTE: Studio offers \"Install browser support\" when a project needs it, or run in Terminal:"
    say "NOTE:   sudo bt browser install --system${option:+ $option}"
  fi
  return 0
}
