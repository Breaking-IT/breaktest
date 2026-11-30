# The rpm's scriptlets, copied into the spec by package.sh (each block without its BEGIN and
# END lines). They ask nothing and download nothing. $1 is the number of installed versions
# after the operation: 1 on a first installation, 2 during an upgrade, 0 after erase.

# BEGIN post
if [ "$1" -eq 1 ]; then
  echo "BreakTest Studio and bt are installed. For browser flows, add browser support:"
  echo "  sudo bt browser install --system --headless-only   (headless shell, about 190 MB)"
  echo "  sudo bt browser install --system                   (also full Chromium, about 520 MB)"
  echo "or use \"Install browser support\" in BreakTest Studio."
fi
# END post

# BEGIN postun
# rpm has no purge: the downloaded browsers are not the package's and are kept, also on upgrade.
if [ "$1" -eq 0 ] && [ -d /opt/breaktest/browser ]; then
  echo "BreakTest: the downloaded browsers in /opt/breaktest/browser are kept."
  echo "  To remove them too: sudo rm -rf /opt/breaktest"
fi
# END postun
