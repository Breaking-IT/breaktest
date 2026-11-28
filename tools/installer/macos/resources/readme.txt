What is installed where

  /Applications/BreakTest Studio.app
      The app. Inside it:
        Contents/MacOS/bt              bt, the engine (Studio runs this one)
        Contents/Resources/runtime/    Node.js @NODE_VERSION@ and Playwright @PLAYWRIGHT@ (playwright-core),
                                       which run the browsers of browser flows
        Contents/Resources/licenses/   the licences of BreakTest, Node.js and Playwright
        Contents/Resources/uninstall.sh

  /usr/local/bin/bt
      A link to the bt inside the app, so "bt" works in Terminal. An existing
      /usr/local/bin/bt that is not BreakTest's is left as it is (the log says so).

Browser support (optional, chosen under Customize)

  Browser support: Chromium's headless shell, about 190 MB, for browser flows.
  Full Chromium (visible browser): about 330 MB more, for "Show browser" in a
  validation and for bt's --headed. Only with Browser support.

  Both are downloaded during the installation from Playwright's download servers
  (Microsoft's CDN), by the bt just installed, into

      /Library/Application Support/BreakTest/browser

  for all users of this Mac. This can take a few minutes; the installer shows no
  progress meanwhile. The log of the download is
  /Library/Application Support/BreakTest/installer.log.

  If the download fails (offline, a proxy, a firewall), the installation still
  completes: Studio then offers "Install browser support" when a project needs it,
  or run in Terminal:

      sudo bt browser install --system --headless-only     (the headless shell)
      sudo bt browser install --system                     (also full Chromium)

  Without administrator rights, "bt browser install" installs it for yourself
  only, into ~/.bt/browser.

Upgrading

  Installing a newer version replaces the app and keeps the downloaded browsers.

Removing it

  In Terminal:

      sudo "/Applications/BreakTest Studio.app/Contents/Resources/uninstall.sh"

  removes the app, the /usr/local/bin/bt link and the installer's records. Add
  --remove-browsers to also remove /Library/Application Support/BreakTest/browser.
  Each user's own browsers (~/.bt/browser) and Studio's settings are left.
