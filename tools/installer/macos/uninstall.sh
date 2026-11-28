#!/bin/bash
# Removes what the BreakTest Studio installer (.pkg) installed. macOS has no uninstaller for
# packages; this script ships inside the app:
#
#   sudo "/Applications/BreakTest Studio.app/Contents/Resources/uninstall.sh" [--remove-browsers]
#
# It removes /Applications/BreakTest Studio.app, /usr/local/bin/bt when it is a symlink into
# that app (any other bt is left alone), the installer's log and the package receipts
# (pkgutil --forget). With --remove-browsers also the machine-wide browser folder,
# /Library/Application Support/BreakTest/browser, which is kept otherwise so a reinstall does
# not download Chromium again.
#
# Left in place, per user: the browsers a user installed for themselves (~/.bt/browser) and
# Studio's settings and data (~/Library/Application Support/io.breaktest.studio and
# ~/Library/WebKit/io.breaktest.studio). Delete those by hand if wanted.
#
# For checks without a real installation, BT_PKG_TARGET names a scratch root instead of /; the
# receipts are then not touched and root is not required.

main() {
  local remove_browsers=false arg
  for arg in "$@"; do
    case "$arg" in
      --remove-browsers) remove_browsers=true ;;
      -h | --help)
        sed -n '2,/^$/s/^# \{0,1\}//p' "$0"
        return 0
        ;;
      *)
        echo "usage: uninstall.sh [--remove-browsers]" >&2
        return 2
        ;;
    esac
  done
  local root="${BT_PKG_TARGET:-}"
  root="${root%/}"
  if [ -z "$root" ] && [ "$(id -u)" -ne 0 ]; then
    echo "error: run it with sudo: sudo \"$0\"$([ "$remove_browsers" = true ] && echo ' --remove-browsers')" >&2
    return 1
  fi
  local app="$root/Applications/BreakTest Studio.app"
  local link="$root/usr/local/bin/bt"
  local support="$root/Library/Application Support/BreakTest"

  if [ -L "$link" ]; then
    case "$(readlink "$link")" in
      */"BreakTest Studio.app/Contents/MacOS/bt")
        rm -f "$link" && echo "Removed $link" ;;
      *) echo "Left $link: it links to $(readlink "$link"), not to BreakTest Studio" ;;
    esac
  elif [ -e "$link" ]; then
    echo "Left $link: it is not a link to BreakTest Studio"
  fi

  if [ -d "$app" ]; then
    rm -rf "$app" && echo "Removed $app"
  else
    echo "$app is not there"
  fi

  if [ -z "$root" ]; then
    local id
    # The last two are of packages built by hand before this installer existed.
    for id in io.breaktest.studio.pkg.app io.breaktest.studio.pkg.browser io.breaktest.studio.pkg.browser-full \
      io.breaktest.studio io.breaktest.studio.installer; do
      if pkgutil --pkg-info "$id" >/dev/null 2>&1; then
        pkgutil --forget "$id" >/dev/null && echo "Forgot the receipt $id"
      fi
    done
  fi

  rm -f "$support/installer.log"
  if [ "$remove_browsers" = true ]; then
    if [ -d "$support/browser" ]; then
      rm -rf "$support/browser" && echo "Removed $support/browser"
    fi
  elif [ -d "$support/browser" ]; then
    echo "Kept the browsers for all users in $support/browser (--remove-browsers removes them)"
  fi
  rmdir "$support" 2>/dev/null

  echo "Not removed: each user's own browsers (~/.bt/browser) and Studio's settings (~/Library/Application Support/io.breaktest.studio, ~/Library/WebKit/io.breaktest.studio)."
}

# All of it is read before it runs: the script deletes the app it lives in.
main "$@"
exit $?
