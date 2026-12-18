# Installing BreakTest Studio and bt

There is one installer per operating system. Each installs BreakTest Studio and `bt` together,
with the runtime `bt` drives browsers with: Node.js (24 LTS) and the pinned Playwright package
(`playwright-core` 1.65.1). Neither Node nor npm is needed on the machine, and nothing is
installed into a Node of the user's.

Chromium itself is not inside the installer. It is downloaded when browser support is chosen:
during installation on macOS and Windows, afterwards on Linux.

The installers are **unsigned** for now. macOS and Windows warn about that; the steps below
say how to proceed. Download them from https://breaktest.io/download.

Only the command line, without Studio (servers, CI): see [bt alone](#bt-alone).

| System | Installer | Tested |
| --- | --- | --- |
| macOS 13.5 or later on Apple silicon; Intel only once the universal package is proven | `BreakTest-<version>-macos-universal.pkg` (or `-macos-arm64.pkg`) | the arm64 package on Apple silicon; the universal package (also for Intel) is untested until the release workflow has run, and its Intel half then still only by building |
| Debian 12+, Ubuntu 22.04+ | `breaktest_<version>_<amd64\|arm64>.deb` | Debian 13 and Ubuntu 22.04 and 24.04 in containers |
| Fedora (current) | `breaktest-<version>-1.<x86_64\|aarch64>.rpm` | Fedora 45 in containers |
| Arch Linux and distributions built on it (Omarchy, ...) | `breaktest-<version>-1-x86_64.pkg.tar.zst` | Arch Linux x86_64 in an emulated container only; not on Omarchy itself |
| Windows 10 and 11, x64 | `BreakTest-<version>-windows-x64-setup.exe` | **untested** until the release workflow has run on a Windows runner |

Linux packages need glibc 2.34 or later and WebKitGTK 4.1; musl distributions (Alpine) are not
supported. Debian 12 is claimed from its library versions, not tested. RHEL 9 and its rebuilds
are not claimed.

## Homebrew

The [BreakTest tap](https://github.com/Breaking-IT/homebrew-tap) follows stable GitHub
releases. Choose one package to avoid putting two copies of `bt` on your PATH.

For the CLI on macOS or Linux (ARM64 and x86-64), including Node and Playwright:

```sh
brew install breaking-it/tap/breaktest
bt --version
```

Use `brew upgrade breaking-it/tap/breaktest` for updates and `brew uninstall breaktest`
to remove the CLI.

For Studio and the CLI together on macOS:

```sh
brew install --cask breaking-it/tap/breaktest-studio
```

This runs the macOS package installer with its default options, including the Chromium
download. It requires administrator access. Gatekeeper may block unsigned releases.
Use `brew upgrade --cask breaking-it/tap/breaktest-studio` for updates and
`brew uninstall --cask breaktest-studio` to remove it.

## bt alone

For Linux and macOS, `bt` also comes on its own, without Studio and without administrator
rights:

```sh
curl -fsSL https://breaktest.io/install.sh | sh
curl -fsSL https://breaktest.io/install.sh | sh -s -- --version <version>   # a given version
```

The script downloads the archive for the system, checks its SHA-256 against the release's
`SHA256SUMS.txt`, unpacks it into `~/.breaktest/versions/<version>/`, points
`~/.breaktest/current` at it and links `~/.local/bin/bt` to it. It says when `~/.local/bin` is
not on the `PATH` and what to add to the shell's profile. Running it again installs the latest
version (or reinstalls the same); older versions stay in `~/.breaktest/versions/` until removed
with `rm -rf`. `BT_INSTALL_DIR` and `BT_BIN_DIR` choose other folders, `BT_VERSION` a version.

The archives, also for unpacking by hand (anywhere; `bt` finds its `runtime/` beside itself,
also through a link):

| System | Archive |
| --- | --- |
| Linux x86_64, glibc 2.34+ | `bt-<version>-linux-x86_64.tar.gz` |
| Linux arm64, glibc 2.34+ | `bt-<version>-linux-arm64.tar.gz` |
| macOS 13.5+, Apple silicon | `bt-<version>-macos-arm64.tar.gz` |
| macOS 13.5+, Intel | `bt-<version>-macos-x86_64.tar.gz` |

Each holds one folder, `bt-<version>-<os>-<arch>/`, with `bt`, `runtime/` (Node.js and
`playwright-core`, as in the installers), `licenses/` and `LICENSE.txt`. Alpine and other musl
distributions are not supported. A macOS archive downloaded with a browser is quarantined:
remove that with `xattr -dr com.apple.quarantine bt-<version>-macos-<arch>` (the install script
downloads with `curl`, which sets no quarantine). On Windows, use the setup.

Browser flows then need a browser: `bt browser install` (into `~/.bt/browser`; add
`--headless-only` for the headless shell alone). To remove everything:
`rm -rf ~/.breaktest ~/.local/bin/bt ~/.bt/browser`.

## Browser support: the choices

| Choice | Downloads | Needed for |
| --- | --- | --- |
| **Browser support** | Chromium's headless shell, about 210 MB on disk | every browser flow in `bt run` and `bt validate`, and in Studio |
| **Full Chromium (visible browser)** | full Chromium, about 380 MB more | **Show browser** in Studio's validation, and `--headed` |
| neither | nothing | protocol flows only; browser support can be added later |

The browsers come from Playwright's download servers (`cdn.playwright.dev` and its mirrors),
through Playwright's own installer run by `bt browser install`; set `HTTPS_PROXY` for a proxy,
or `PLAYWRIGHT_DOWNLOAD_HOST` for a mirror, as Playwright documents. The installers put them in
a folder for all users of the machine:

| System | Machine-wide browser folder |
| --- | --- |
| macOS | `/Library/Application Support/BreakTest/browser` |
| Windows | `%ProgramData%\BreakTest\browser` |
| Linux | `/opt/breaktest/browser` |

A download that fails (offline, a proxy, a timeout) never fails the installation: the
installer notes it in its log, and Studio offers **Install browser support** the first time a
project needs it.

## macOS

Open the `.pkg`. Because it is unsigned, macOS says it is from an unidentified developer:
Control-click the file and choose **Open**, or allow it under **System Settings > Privacy &
Security** after the first attempt. The installer then shows these steps:

1. **Introduction**: what is installed (the app in `/Applications`, `bt` in
   `/usr/local/bin`) and that the next question is about browser support.
2. **License**: the Apache License 2.0; installing means accepting it (**Agree**).
3. **Installation Type**, the browser question, shown as a list of choices with a description
   under it for the one you click:
   - **BreakTest Studio and bt (required)**: always ticked.
   - **Install browser support (downloads Chromium now)**: ticked. Untick it to skip the
     download (about 210 MB).
   - **Also install full Chromium (visible browser)**: unticked; about 380 MB more, for
     **Show browser** and `--headed`. It can be ticked only while browser support is.
4. **Installation**: **Install** asks for your administrator password. With browser support
   the download runs at the end and takes a few minutes; Installer shows no download progress
   meanwhile (the log gets a line every 15 seconds).
5. **Summary**: says where to look if the browser download failed
   (`/Library/Application Support/BreakTest/installer.log`); Studio then offers **Install
   browser support**.

The package installs onto the startup disk only; Installer's list of steps still names
**Destination Select**, but there is nothing to choose there.

From Terminal:

```sh
sudo installer -pkg BreakTest-<version>-macos-universal.pkg -target /
```

The choices are changed with `-applyChoiceChangesXML <file>` (the identifiers are `browser` and
`browser-full`; `installer -pkg <pkg> -showChoicesXML -target /` lists them).

What lands where:

```text
/Applications/BreakTest Studio.app
  Contents/MacOS/bt                       bt, beside Studio's executable
  Contents/Resources/runtime/node/        Node.js
  Contents/Resources/runtime/playwright-core/
  Contents/Resources/licenses/
  Contents/Resources/uninstall.sh
/usr/local/bin/bt                         a link to the app's bt
/Library/Application Support/BreakTest/browser/        the browsers, for all users
/Library/Application Support/BreakTest/installer.log   what the browser download did
```

Upgrades: install a newer package over it. The browsers stay (they live outside the app); a
newer bt that pins a newer Playwright downloads its own browser version when browser support is
installed again.

## Windows

Run the setup. Because it is unsigned, SmartScreen says "Windows protected your PC": choose
**More info**, then **Run anyway**. The setup asks for administrator rights: it installs for all
users, puts `bt` on the machine `PATH` and the browsers in `%ProgramData%`, which all need them.
There is no per-user installation; a user without administrator rights can still use a copy
installed by an administrator and add browsers for themselves with `bt browser install`.

The two choices are checkboxes at the bottom of the setup's first page: **Browser support**
(on) and **Full Chromium (visible browser)** (off, only with Browser support). The download
runs after the files are copied, with its output in the setup's details.

Silent installation, for software distribution:

```bat
BreakTest-<version>-windows-x64-setup.exe /S /BROWSER=headless
```

| Switch | Meaning |
| --- | --- |
| `/S` | silent: no pages, no questions |
| `/P` | passive: a progress window, no questions |
| `/BROWSER=headless` | Browser support (the default) |
| `/BROWSER=full` | Browser support and full Chromium |
| `/BROWSER=none` | no browser download now |
| `/D=<folder>` | another install folder (NSIS's own switch; must be the last one) |

What lands where:

```text
C:\Program Files\BreakTest Studio\
  BreakTest Studio.exe                  Studio
  bt.exe                                bt, beside Studio's executable; this folder is on the PATH
  runtime\node\node.exe                 Node.js
  runtime\playwright-core\
  licenses\
  uninstall.exe
%ProgramData%\BreakTest\browser\        the browsers, for all users
%ProgramData%\BreakTest\installer.log   what the setup and the browser download did
```

Studio needs Microsoft Edge WebView2, which Windows 10 and 11 normally have; the setup
downloads Microsoft's installer for it when it is missing.

## Linux

The packages ask nothing and download nothing. Install the one for your distribution with its
package manager, which also installs the libraries Studio and Chromium need:

```sh
sudo apt install ./breaktest_<version>_amd64.deb                  # Debian, Ubuntu
sudo dnf install ./breaktest-<version>-1.x86_64.rpm               # Fedora
sudo pacman -U breaktest-<version>-1-x86_64.pkg.tar.zst           # Arch Linux, Omarchy, ...
```

Then add browser support, for all users or just for yourself:

```sh
sudo bt browser install --system --headless-only     # or without --headless-only: also full Chromium
bt browser install --headless-only                   # into ~/.bt/browser, no sudo
```

or open a project with a browser flow in Studio and choose **Install browser support**.

What lands where:

```text
/usr/bin/bt-studio                          Studio
/usr/bin/bt -> ../lib/breaktest/bt
/usr/lib/breaktest/bt
/usr/lib/breaktest/runtime/node/            Node.js
/usr/lib/breaktest/runtime/playwright-core/
/usr/share/applications/, /usr/share/icons/ the menu entry and icons
/usr/share/doc/breaktest/ (deb), /usr/share/licenses/breaktest/ (rpm, Arch)
/opt/breaktest/browser/                     the browsers, after sudo bt browser install --system
```

The Arch package is built for x86_64 only (the official Arch Linux image is x86_64 only).

## Adding browser support later

- **Studio**: when a project with a browser flow is opened or validated and the browser is
  missing, Studio offers **Install browser support** (headless only, or also full Chromium) and
  shows the download's progress. **Show browser** offers full Chromium when only the headless
  shell is there. Studio installs for the signed-in user only (`~/.bt/browser`); it never asks
  for administrator rights.
- **The command line**:

  ```sh
  bt browser install [--headless-only]                 # for yourself, into ~/.bt/browser
  sudo bt browser install --system [--headless-only]   # for all users (Windows: in a terminal run as administrator)
  ```

  Running it again repairs a partial download. With the installed `bt` it downloads only
  Chromium: Node and the Playwright package are the bundled ones.

bt looks for browsers in `BT_BROWSER_DIR` when set, else in `~/.bt/browser` when that has an
installation, else in the machine-wide folder.

## Checking

```sh
bt browser status
```

shows where Node, the Playwright package and each browser come from (`bundled`, `user`,
`system`), what is missing with the command that fixes it, and starts a headless browser once
to check that a run would work (`--no-probe` skips that; `--format json` for tools). Its exit
status is 0 when a headless run would work.

## Removing everything

**macOS** (a `.pkg` has no uninstaller of its own; one ships inside the app):

```sh
sudo "/Applications/BreakTest Studio.app/Contents/Resources/uninstall.sh" --remove-browsers
```

It removes the app, the `/usr/local/bin/bt` link (only when it points into the app), the
installer's log and the package receipts; with `--remove-browsers` also the machine-wide
browsers.

**Windows**: **Settings > Apps > Installed apps > BreakTest Studio > Uninstall**, or
`"C:\Program Files\BreakTest Studio\uninstall.exe"`. It removes the program folder and the
`PATH` entry, and asks whether to remove the browsers in `%ProgramData%\BreakTest\browser`
(default: keep them). Its **Delete the application data** checkbox also removes Studio's
settings (`%APPDATA%\io.breaktest.studio`, `%LOCALAPPDATA%\io.breaktest.studio`). Silently:
`uninstall.exe /S` keeps the browsers, `uninstall.exe /S /REMOVEBROWSERS` removes them.

**Linux**:

```sh
sudo apt purge breaktest           # Debian, Ubuntu: also removes /opt/breaktest
sudo dnf remove breaktest && sudo rm -rf /opt/breaktest
sudo pacman -R breaktest && sudo rm -rf /opt/breaktest
```

`apt remove` (without purge) keeps `/opt/breaktest` and says so.

**Left on every system**, per user, to delete by hand when wanted: the browsers a user installed
for themselves (`~/.bt/browser`, on Windows `%USERPROFILE%\.bt\browser`), and Studio's settings
and data (macOS `~/Library/Application Support/io.breaktest.studio` and
`~/Library/WebKit/io.breaktest.studio`; Linux `~/.local/share/io.breaktest.studio` and
`~/.cache/io.breaktest.studio`).

## Offline and locked-down machines

- **Copy a browser folder.** The browser folder (`playwright-1.65.1/` and `ms-playwright/`) is
  self-contained. Install it on a machine with internet access and copy it to a machine of the
  **same operating system and architecture** (for Linux, also a distribution that has the
  libraries the package declares), into the machine-wide folder above, or anywhere with
  `BT_BROWSER_DIR` pointing at it. Then check with `bt browser status`. A Windows folder does
  not work on Linux, nor an arm64 one on x86_64.
- **Mirror the download.** `PLAYWRIGHT_DOWNLOAD_HOST` points Playwright's installer at a mirror
  of its download servers.
- **No browser on the machine at all.** Run the browsers somewhere else and point bt at them:
  `bt browser serve --host 0.0.0.0` on a machine that has them, and `bt run ...
  --browser-endpoint ws://<that machine>:<port>/<id>` here. With an endpoint bt starts nothing
  and needs no browser install (see [Browser servers](BROWSER-SERVERS.md)).
- **No administrator rights.** On Linux and macOS a user can install browsers for themselves
  (`bt browser install`, into `~/.bt/browser`); Studio does the same. The installers themselves
  need administrator rights.

## Not there yet

- **Signing and notarization.** The packages are unsigned: macOS shows the unidentified-developer
  warning, Windows SmartScreen warns, and the Linux packages carry no signature. The places for
  signing are marked `SIGNING GOES HERE` in `tools/installer/`.
- **Automatic updates.** None: a newer installer replaces the old one. Chromium follows bt: a
  newer bt pins a newer Playwright and downloads its browser when browser support is installed
  again.
- **Package repositories** (apt, dnf, the AUR, winget): not set up; the files come
  from https://breaktest.io/download.
- **Windows on Arm and 32-bit Windows**: not built.

How the installers are built: [`tools/installer/README.md`](../tools/installer/README.md).
