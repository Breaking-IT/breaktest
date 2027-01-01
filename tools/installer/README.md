# Installers

Scripts that build the installers of BreakTest Studio and `bt`. Each installation holds Studio,
`bt` beside Studio's executable, and the runtime `bt` runs browsers with: Node.js and the
pinned `playwright-core`. Chromium is not inside: it is downloaded when browser support is
chosen. The layout is the one `bt` looks for, documented on `Runtime` in
`crates/bt-cli/src/commands/browser/install.rs`.

- `version.sh` (and `windows/version.ps1`): the version each package format gets; see
  "Versions". `test-version.sh` checks its table offline.
- `pins.sh`: the Node version and the SHA-256 of each platform's archive. Playwright's pin
  (version, npm tarball, integrity) stays in `crates/bt-engine/src/browser/version.rs`, the
  version bt's embedded client is built from.
- `fetch-runtime.sh <platform> <dir>`: downloads, verifies and stages `<dir>/runtime/node`,
  `<dir>/runtime/playwright-core` and `<dir>/licenses/`.
- `build-macos.sh`: the macOS `.pkg`.
- `macos/`: the `.pkg`'s distribution file, panes, postinstall scripts and `uninstall.sh`.
- `build-linux.sh`: the Linux `.deb`, `.rpm` and Arch Linux package, built in containers.
- `linux/`: the build image, the packaging scripts, the Arch `PKGBUILD`, and
  `test-install.sh` with its test project.
- `build-windows.ps1`: the Windows setup (Tauri's NSIS bundle).
- `windows/`: the setup's NSIS hooks (`hooks.nsh`), the helper they run (`setup.ps1`) and
  `test-install.ps1`.
- `macos/test-install.sh`: installs the `.pkg` on a throwaway Mac, checks it and removes it.
- `cli-archive.sh`: the standalone `bt` archive (no Studio), packed by `build-macos.sh` and
  `build-linux.sh` from what they staged; see "Standalone bt archives".
- `../release/publish.sh` and `../release/install.sh`: publishing to the website, and the
  `curl | sh` installer of the standalone `bt`; see "Publishing a release".
- `.github/workflows/release.yml` (at the repository's top): builds and tests all of them on
  GitHub's runners; see "The release workflow".

For users: [`docs/INSTALL.md`](../../docs/INSTALL.md).

## The runtime

    tools/installer/fetch-runtime.sh darwin-arm64 target/installer/stage

Platforms: `darwin-arm64`, `darwin-x64`, `darwin-universal`, `linux-x64`, `linux-arm64`
(glibc), `win-x64`. Downloads come only from `https://nodejs.org/dist/` and the npm registry
and are kept in `BT_INSTALLER_CACHE` (default `target/installer-cache`, git-ignored). Every use
checks them against the pins again; a cached file that does not match stops the script with
both checksums (delete the file to download it again). A failure leaves `<dir>` as it was.

Node is staged without npm, corepack, C headers and docs: on macOS arm64 199 MB unpacked,
117 MB staged (the `node` binary alone). `node cli.js install` and `chromium.launchServer` need
none of it. `darwin-universal` joins the arm64 and x64 binaries with `lipo` into one
`bin/node` (about twice the size), so a universal app needs no change in `bt`'s lookup and
keeps working when it is copied to a Mac of the other kind.

`licenses/` holds `node/LICENSE` (Node's licence with its third-party notices),
`playwright/` (`LICENSE`, `NOTICE` from `tools/playwright-client/`, `ThirdPartyNotices.txt`
from the package) and `breaktest/LICENSE`.

## macOS

    tools/installer/build-macos.sh [--version 0.1.0] [--arch arm64|x86_64|universal] [--cli-out <dir>] [--no-build]

Builds release `bt` (`cargo build --release -p bt-cli`) and Studio's `.app` (`tauri build
--bundles app`, needs `pnpm install` in `apps/studio`), then stages the app in
`target/installer/macos/work/root/`:

    BreakTest Studio.app/Contents/MacOS/bt-studio
    BreakTest Studio.app/Contents/MacOS/bt
    BreakTest Studio.app/Contents/Resources/runtime/{node,playwright-core}
    BreakTest Studio.app/Contents/Resources/licenses/
    BreakTest Studio.app/Contents/Resources/uninstall.sh

and writes `target/installer/macos/BreakTest-<version>-macos-<arch>.pkg` (see "Versions") and
`target/installer/cli/bt-<version>-macos-<arm64|x86_64>.tar.gz` (see "Standalone bt archives";
a universal build gives both). The version defaults to the workspace version; the architecture to `universal` when both Rust targets
(`aarch64-apple-darwin`, `x86_64-apple-darwin`) are installed, else this Mac's. A universal
build also needs bt's V8 for x86_64, which the `v8` crate downloads on its first build.

`bt` and the runtime are added after `tauri build`, not through Tauri's `externalBin` and
`resources`: tauri-build checks those paths on every Cargo build of Studio, so listing them in
`tauri.conf.json` would break `tauri dev`, `cargo test` and clippy on any checkout without a
staged runtime; a universal `bt` is made with `lipo` anyway; and signing has to go inside out
over every file once all are in place, which Tauri would not do for Node in `Resources`. The
Windows setup is built by Tauri itself (nothing can be added afterwards), so there the same
files go in through an installer-only overlay, `tauri build --config <generated json>` (see
"Windows"); the Linux packages are assembled from a staged tree (see "Linux").

### The package

`productbuild` with `macos/distribution.xml` over three component packages:

| Choice (identifier, title) | Package identifier | What it does |
| --- | --- | --- |
| `app`, "BreakTest Studio and bt (required)" | `io.breaktest.studio.pkg.app` | the app into `/Applications`; postinstall links `/usr/local/bin/bt` |
| `browser`, "Install browser support (downloads Chromium now)", on by default | `io.breaktest.studio.pkg.browser` | no payload; postinstall runs `bt browser install --system --headless-only` |
| `browser-full`, "Also install full Chromium (visible browser)", off, only with `browser` | `io.breaktest.studio.pkg.browser-full` | no payload; postinstall runs `bt browser install --system` |

The panes, in order (see the comment at the top of `distribution.xml`):

1. **Introduction**: `macos/resources/welcome.txt`, three sentences.
2. **License**: the Apache License 2.0 from the repository's `LICENSE`. Studio also
   shows the full text under Help, and the CLI prints it with `bt license`.
3. **Installation Type**, opened directly on the list of choices (`customize="always"`), so
   the browser question is a step of its own with each choice's description below the list.
   With `customize="allow"` (before) the pane showed a "Standard Install" summary and hid the
   choices behind a Customize button.
4. **Installation**: the password, then the packages. Scripts get no progress bar; the log
   gets a line every 15 s.
5. **Summary**: `macos/resources/conclusion.txt`, worded to be true whether the browser
   download worked, failed or was not chosen (the distribution cannot read the scripts'
   outcome).

No Read Me pane (its content is in `docs/INSTALL.md`, the choice descriptions and the
Summary). Destination Select stays in Installer's list of steps (no distribution option
removes it; `rootVolumeOnly` is deprecated in favour of `<domains>`), but with only
`enable_localSystem` there is no other destination to pick.

Only the app package leaves a receipt (`pkgutil --pkgs | grep io.breaktest`); packages
without payload leave none. The app package is not relocatable (Installer would otherwise
update a copy of the app it finds elsewhere, such as in `target/`) and not version-checked, so
any version replaces the installed app. Upgrades keep the browsers: they live in
`/Library/Application Support/BreakTest/browser`, outside the app.

The postinstall scripts (`macos/scripts/`) run as root and never fail the installation:

- **app**: creates `/usr/local/bin` if missing and links `/usr/local/bin/bt` to the app's `bt`.
  An existing link to a `BreakTest Studio.app/Contents/MacOS/bt` is replaced; anything else
  (Homebrew, `cargo install`, a copy) is left alone, with a note in the log.
- **browser**, **browser-full**: run the installed `bt` with the bundled Node, a private empty
  `HOME` and `TMPDIR` (removed afterwards) and a minimal environment, so nothing is written in
  anyone's home. Output goes to `/Library/Application Support/BreakTest/installer.log`, plus a
  line every 15 s in `/var/log/install.log`. Afterwards the browser folder is made readable by
  all users. A failure, an offline machine or a download slower than 55 minutes (the
  packages' script timeout is raised from Installer's 600 s to 3600 s) ends in a `NOTE:` in
  both logs; the installation still succeeds and Studio offers "Install browser support".

For checks without installing, the scripts take `BT_PKG_TARGET` (a scratch root instead of
`/`), `BT_SYSTEM_BROWSER_DIR`, `BT_PKG_LOG` and `BT_PKG_BROWSER_TIMEOUT`; Installer sets none
of them:

    BT_PKG_TARGET=/tmp/root tools/installer/macos/scripts/app-postinstall x /Applications /
    BT_PKG_TARGET=/tmp/root HTTPS_PROXY=http://127.0.0.1:9 \
      tools/installer/macos/scripts/browser-postinstall x / /

The package requires macOS 13.5 (Node 24's minimum, newer than the app's own) and, built for
arm64 only, Apple silicon (`hostArchitectures`).

To install, and to remove again:

    sudo installer -pkg target/installer/macos/BreakTest-0.0.3-macos-arm64.pkg -target /
    sudo "/Applications/BreakTest Studio.app/Contents/Resources/uninstall.sh" [--remove-browsers]

or open the `.pkg` (unsigned: Control-click > Open). From the command line the browser choices
are changed with `-applyChoiceChangesXML` (see `installer -showChoiceChangesXML`).

### Signing and notarization

Not set up: the package is unsigned and the app signed ad hoc. The places are marked
`SIGNING GOES HERE` and `SIGNING AND NOTARIZATION GO HERE` in `build-macos.sh`. In order:
Node's binary and `bt` (both need the JIT entitlements with the hardened runtime), then the
app, all with a Developer ID Application identity after every file is in place; then
`productsign` with a Developer ID Installer identity, `notarytool submit --wait` and
`stapler staple` on the `.pkg`.

## Linux

    tools/installer/build-linux.sh [--version 0.1.0] [--arch arm64|x86_64] [--cli-out <dir>] [--no-build] [--no-pacman]

Needs only Docker. Everything is built in containers named `bt-installer-*`:

- `linux/Dockerfile.build` (image `bt-installer-build:<arch>`): Ubuntu 22.04 with Tauri's
  build dependencies, `dpkg-dev` and `rpm`, and the Rust toolchain copied from the official
  `rust:<rust-version>-slim-trixie` image.
- `linux/build-in-container.sh` copies the sources into the volume `bt-installer-work-<arch>`
  (which also keeps Cargo's target folder, the pnpm store and the build's Node, so a rebuild
  downloads nothing), stages the runtime with `fetch-runtime.sh`, builds release `bt` and
  Studio (`tauri build --bundles deb`, used for Studio's executable, desktop entry and icons),
  stages the installation tree and runs `linux/package.sh` (`dpkg-deb`, `rpmbuild`) and
  `cli-archive.sh` (into `target/installer/cli/`, mounted as `/out-cli`).
- For x86_64, `linux/arch/` (image `bt-installer-arch:x86_64`) runs `makepkg` with
  `arch/PKGBUILD` over the same tree.

The architecture defaults to Docker's; the other one is emulated. On Apple silicon Docker
Desktop runs amd64 containers with Rosetta, which makes an x86_64 build practical (see the
timings below); with QEMU it is much slower. Output in `target/installer/linux/` (`<version>`:
see "Versions"; the packages inside carry `0.1.0~rc.1` or `0.1.0rc.1` for `0.1.0-rc.1`):

| File | For |
| --- | --- |
| `breaktest_<version>_<arm64\|amd64>.deb` | Debian 12+, Ubuntu 22.04+ |
| `breaktest-<version>-1.<aarch64\|x86_64>.rpm` | Fedora, and other rpm systems with glibc 2.34+ and WebKitGTK 4.1 |
| `breaktest-<version>-1-x86_64.pkg.tar.zst` | Arch Linux and distributions built on it (Omarchy, ...) |
| `dependencies-<arch>.txt` | what the deb and rpm declare |
| `../cli/bt-<version>-linux-<x86_64\|arm64>.tar.gz` | `bt` alone, any glibc 2.34+ distribution; see "Standalone bt archives" |

### What is installed

    /usr/bin/bt-studio                         Studio (Tauri's executable)
    /usr/bin/bt -> ../lib/breaktest/bt         a link the package owns
    /usr/lib/breaktest/bt
    /usr/lib/breaktest/runtime/node/           Node, as for the other platforms
    /usr/lib/breaktest/runtime/playwright-core/
    /usr/share/applications/BreakTest Studio.desktop
    /usr/share/icons/hicolor/*/apps/bt-studio.png
    /usr/share/doc/breaktest/{copyright,licenses/}   .deb
    /usr/share/licenses/breaktest/                   .rpm, Arch

`bt` finds its runtime from its real path (`/usr/bin/bt` is followed to `/usr/lib/breaktest`).
Studio finds `bt` beside its own executable, as everywhere: `/usr/bin/bt`, the package's link
(`apps/studio/src-tauri/src/engine.rs`; nothing else in `/usr/bin` or `/usr/lib` is searched).

The packages ask nothing and download nothing. After installing they print how browser
support is added: `sudo bt browser install --system [--headless-only]` (into
`/opt/breaktest/browser`, for all users) or Studio's "Install browser support". That folder is
not the package's: an upgrade (or reinstall) keeps it; removal keeps it and says so; a deb
`purge` removes it. rpm and pacman have no purge: their removal says to `rm -rf
/opt/breaktest`.

### Glibc and supported distributions

Built on Ubuntu 22.04 (glibc 2.35). The newest glibc symbol `bt`, Studio and Node need is
`GLIBC_2.34` (the build prints it), and Studio needs WebKitGTK 4.1. So: Debian 12+,
Ubuntu 22.04+, current Fedora and Arch. RHEL 9 and its rebuilds have glibc 2.34; whether their
repositories provide everything (WebKitGTK 4.1 above all) is not checked: not claimed until
it is. musl distributions (Alpine) are not supported (Node and V8 builds are glibc).

Tested with `test-install.sh` (all checks passed; the date of the images: November 2026):

| Image | arm64 | x86_64 (emulated, Rosetta) |
| --- | --- | --- |
| `debian:trixie` (13) | deb | deb |
| `ubuntu:24.04` | deb | |
| `ubuntu:22.04` (the baseline) | deb | |
| `fedora:latest` (45) | rpm | rpm |
| `archlinux:latest` | (no arm64 image) | pacman |

Debian 12 is claimed from its glibc and WebKitGTK versions, not tested. On Fedora and Arch
Playwright says `BEWARE: your OS is not officially supported by Playwright; downloading
fallback build for ubuntu24.04-<arch>` and downloads the same headless shell as for Ubuntu;
with the packages' dependencies it starts and the validation passes.

**Omarchy** is built on Arch Linux, so the pacman package applies. It was tested on Arch Linux
(the official x86_64 image, headless), not on an Omarchy installation; nothing
Omarchy-specific is known to matter for headless runs.

An x86_64 build on Apple silicon under Rosetta took about 15 minutes from a cold volume
(image included; Cargo about 9 of them); the native arm64 build about 5 (Cargo 4.5).

### Dependencies and where they come from

- **bt, Studio, Node**: computed from the binaries: `dpkg-shlibdeps` for the deb (Debian
  package names with the minimum versions this build needs: `libc6 (>= 2.34)`,
  `libwebkit2gtk-4.1-0 (>= 2.41.90)`, `libgtk-3-0`, `libsoup-3.0-0`, ...), rpm's own soname
  requirements for the rpm (`libwebkit2gtk-4.1.so.0()(64bit)`, ...).
- **Playwright's Chromium**: from the pinned playwright-core's own tables
  (`server/registry/nativeDeps.ts`, what `playwright install-deps` installs; since 1.59 a
  module inside `lib/coreBundle.js`), read by `linux/playwright-deps.js`. Playwright keeps one list for the headless shell and full
  Chromium alike, so all of it is a hard dependency; its "tools" list (fonts, Xvfb) is weak.
  - deb `Depends`: the chromium list of every Debian (12+) and Ubuntu (22.04+) release
    Playwright knows, merged, with the newer name first where releases differ
    (`libasound2t64 | libasound2`, `libglib2.0-0t64 | libglib2.0-0`, ...), plus
    `libfontconfig1`, `libfreetype6`. `Recommends`: Playwright's fonts
    (`fonts-liberation`, `fonts-noto-color-emoji`, `fonts-wqy-zenhei`, ...). `Suggests`: `xvfb`.
  - rpm `Requires`: the same libraries by soname (`libnss3.so()(64bit)`, `libgbm.so.1()(64bit)`,
    ...): any rpm distribution resolves them to its own packages. `Recommends`:
    `liberation-fonts`, `google-noto-color-emoji-fonts`; `Suggests`: `xorg-x11-server-Xvfb`.
  - Arch `depends`: the same libraries mapped by hand to the Arch packages that hold them
    (checked with `pacman -F`; the mapping is in `arch/PKGBUILD`), `optdepends`: fonts and
    `xorg-server-xvfb`. Arch is not a platform Playwright supports; see below.

To see what a package declares: `dependencies-<arch>.txt`, `dpkg -I`, `rpm -qp --requires`,
`pacman -Qip`.

### Testing in clean containers

    tools/installer/linux/test-install.sh [--lint] <package> <image>

Installs the package with the image's own tool (apt, dnf, pacman) from the local file, so the
dependencies come from the distribution's standard repositories, and then, with no Node on
the system: `bt --version`, `bt browser status --no-probe` (the bundled Node and package),
`ldd` of `bt`, Node and Studio (nothing missing), Studio started without a display (it stops
at GTK's initialisation), `bt browser install --system --headless-only` as root and `ldd` of
the headless shell, a headless browser validation of `linux/test-project/` against the local
test site (`tools/playwright-client/site.js` run with the bundled Node) as an unprivileged
user, the package installed again over itself (browsers kept), removal (nothing of the
package left; for the deb also purge). `--lint` adds `lintian`, `rpmlint` or `namcap`.
Exit status 0 when all checks pass. Each run downloads the distribution's packages and one
headless shell (about 110 MB).

pacman 7's download sandbox fails inside Docker Desktop's emulated amd64 containers ("error
restricting syscalls via seccomp"); the build and test containers set `DisableSandbox` in
`/etc/pacman.conf`. A real Arch system needs nothing of the kind.

### Signing

Unsigned. The places are marked `SIGNING GOES HERE` in `linux/package.sh` (deb: a signed apt
repository, or `debsigs` / a detached signature for a single file; rpm: `rpmsign --addsign`)
and `linux/arch/makepkg-in-container.sh` (a detached `gpg` signature beside the package).

## Windows

    tools\installer\build-windows.ps1 [-Version 0.1.0] [-Out <dir>] [-NoBuild]

**Unverified**: written on a Mac, never run. It is meant for a `windows-latest` GitHub runner
(the release workflow's `windows` job), where it is first proven. Needs the Rust toolchain of
`rust-version`, Node with pnpm (`pnpm install` in `apps/studio`) and Git for Windows, whose
`bash` runs `fetch-runtime.sh win-x64` (found under `%ProgramFiles%\Git`, not WSL's
`bash.exe`; paths are passed with forward slashes). The checkout must keep LF line endings
(`git config --global core.autocrlf false` before cloning; the workflow does).

It builds release `bt.exe` with the C runtime linked statically (`+crt-static`, as Studio is by
tauri-build's default and as Node is), so the installed programs need no Visual C++
Redistributable; it fails when `bt.exe` or Studio's executable imports `VCRUNTIME140.dll` or
`MSVCP140.dll`. It stages `bt.exe`, `runtime\` and `licenses\` in
`target\installer\windows\stage\`, checks that the staged `bt` reports its Node and package as
`bundled`, writes the overlay `target\installer\windows\tauri-installer.json` and runs
`tauri build --bundles nsis --config <overlay>`. Output:
`target\installer\windows\BreakTest-<version>-windows-x64-setup.exe` (`<version>` as in
"Versions").

The overlay (the shared `tauri.conf.json` stays as it is):

```json
{
  "version": "<version without build metadata>",
  "bundle": {
    "publisher": "Breaking IT",
    "resources": {
      "<stage>\\bt.exe": "bt.exe",
      "<stage>\\runtime": "runtime",
      "<stage>\\licenses": "licenses"
    },
    "windows": { "nsis": { "installMode": "perMachine", "installerHooks": "<repo>\\tools\\installer\\windows\\hooks.nsh" } }
  }
}
```

Its keys were checked against the Tauri 2 config schema that `@tauri-apps/cli` 2.12.4 ships.

`fetch-runtime.sh win-x64` unpacks Node's zip with bsdtar when `tar` is one, else `unzip`,
else Windows' own `tar.exe` (bsdtar, given Windows paths), else Python's `zipfile`: Git Bash's
`tar` is GNU tar, which cannot read a zip. It keeps `node.exe` and `LICENSE` (npm, corepack,
their `.cmd`/`.ps1` launchers, `node_modules`, `install_tools.bat`, `nodevars.bat` and the docs
go), checks that `node.exe` is at the top, and verifies the zip against `pins.sh` like any other.

### Where things land

Tauri's NSIS script (`installer.nsi` of tauri-bundler, read from the copy embedded in the CLI
2.12.4) installs the main executable as `$INSTDIR\<main binary name>.exe` and each resource
with `File /a "/oname=<target>" "<source>"` after `SetOutPath $INSTDIR`: a resource lands at
`$INSTDIR\<target>`. A map entry of a folder keeps the folder's structure below its target
(the resource walk of `tauri-utils`). So the map above gives the layout bt looks for, with
nothing moved by a hook:

    C:\Program Files\BreakTest Studio\BreakTest Studio.exe
    C:\Program Files\BreakTest Studio\bt.exe
    C:\Program Files\BreakTest Studio\runtime\node\node.exe
    C:\Program Files\BreakTest Studio\runtime\playwright-core\...
    C:\Program Files\BreakTest Studio\licenses\...

Studio finds `bt.exe` beside its executable (`engine.rs`), `bt` its runtime beside itself. The
uninstaller deletes each resource file Tauri listed; the hook then removes `runtime\` and
`licenses\` recursively (only those two folders, never the install folder).

A side effect: tauri-build also copies the resources next to the Cargo-built Studio in
`target\release\` (so `target\release\bt.exe` becomes the staged copy and finds the runtime
there). Harmless on a build machine; delete `target\release\runtime` to undo.

### Install mode

Per machine only (`installMode: perMachine`; the setup asks for elevation): the machine-wide
browser folder is in `%ProgramData%` and `bt` goes onto the machine `PATH`. A per-user mode
(Tauri's `currentUser` or `both`) is not offered: without elevation neither could be written
and `bt browser install --system` would fail. A user without administrator rights uses
`bt browser install` (into `%USERPROFILE%\.bt\browser`) or Studio's offer instead.

### The hooks (`windows/hooks.nsh`)

Tauri includes the hooks file at the top of its script, after MUI2 and before its pages, and
expands `NSIS_HOOK_POSTINSTALL`, `NSIS_HOOK_PREUNINSTALL` and `NSIS_HOOK_POSTUNINSTALL` inside
its Install and Uninstall sections. That leaves no place for a page of its own (one declared in
the hooks file would come before the Welcome page), so the choice is two checkboxes added to
the **Welcome page** through its `MUI_PAGE_CUSTOMFUNCTION_SHOW` and `_LEAVE` (Tauri sets only
`_PRE` there), at x 120u and y 170u to 191u of the page's 193u, below MUI2's text (its label,
found by its text, is cut from 130u to 120u tall to make room):
**Browser support (headless Chromium, about 210 MB)**, on, and **Full Chromium (visible
browser, about 380 MB more)**, off and enabled only while the first is on. The Welcome text is
replaced by one that says where the browsers go.

After the files are copied:

1. `setup.ps1 path-add <install folder>`, then `WM_SETTINGCHANGE`, so new terminals see it.
2. `setup.ps1 browser-install <bt.exe> <log> headless|full`: `bt.exe browser install --system
   [--headless-only]`, its output streamed into the details pane (`nsExec::ExecToLog`) and
   appended to `%ProgramData%\BreakTest\installer.log`. When PowerShell cannot be started, bt
   runs directly (its output then in the details only).
3. A failure (any exit status but 0) writes `NOTE:` lines to the log and the details and, unless
   silent, shows a message that Studio offers "Install browser support"; the setup still
   succeeds.

Silent (`/S`) and passive (`/P`) installs skip the pages and take the choice from
`/BROWSER=headless|full|none` (default `headless`). On uninstall: `setup.ps1 path-remove`
first; after Tauri's removal the `runtime\` and `licenses\` folders; for
`%ProgramData%\BreakTest\browser` a question (default No), or for silent and passive uninstalls
the switch `/REMOVEBROWSERS`; an update (`/UPDATE`) keeps everything. The log goes with the
installation.

Tauri's defines and variables (`VERSION`, `$PassiveMode`, `$UpdateMode`) are declared after the
hooks file is included, so the hooks' functions get them from the macros through the stack.

### The PATH

`setup.ps1` edits `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment\Path`
through .NET's registry API, read with `DoNotExpandEnvironmentNames` and written back as the
type it had (`REG_EXPAND_SZ` normally): `%SystemRoot%` and the like stay unexpanded, and there
is no length limit. NSIS's own registry calls would cut a long `PATH` at NSIS's string length,
and `[Environment]::SetEnvironmentVariable` would write it back expanded. The folder is appended
once (an entry equal to it, ignoring case and a trailing `\`, counts as present) and removed by
taking out exactly the entries equal to it; everything else stays as it was.

### Checking an installation

    tools\installer\windows\test-install.ps1 <setup.exe>

On a throwaway machine, as administrator (the workflow's runner): a silent install with
`/BROWSER=headless`; the layout, the uninstall entry and the `PATH` (the old one plus the
folder, same type); `bt browser status` with its probe, Node and package `bundled`, the headless
shell and not full Chromium in `%ProgramData%\BreakTest\browser`; a headless validation of
`linux\test-project` against `tools\playwright-client\site.js`, run with the installed Node;
**the orphan check**: `bt validate` of a flow that waits two minutes in the browser, `bt`
killed with `Stop-Process -Force` (TerminateProcess) once the browser runs, and no launcher
(`node.exe`) and no process under the browser folder left after it (the job object with
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` in `crates/bt-engine/src/browser/server.rs`); a silent
uninstall (folder, entry and `PATH` gone or restored, browsers kept); a second install with
`/BROWSER=none` and an uninstall with `/REMOVEBROWSERS` (nothing left in
`%ProgramData%\BreakTest`).

### Signing

Unsigned: SmartScreen warns. `SIGNING GOES HERE` in `build-windows.ps1`: `signtool` on `bt.exe`
before the setup is built (Node keeps its own signature), and Tauri's
`bundle.windows.certificateThumbprint` (or `signCommand`), `digestAlgorithm` and `timestampUrl`
in the overlay for Studio, the uninstaller and the setup.

## Standalone bt archives

    tools/installer/cli-archive.sh <bt> <runtime-dir> <licenses-dir> <linux|macos> <x86_64|arm64> <version> <out>

`bt` without Studio, for servers, CI and anyone who wants only the command line, packed from
the same staged `bt`, runtime and licences as the installers (no extra build). The build
scripts call it; output in `target/installer/cli/`:

| File | Built by |
| --- | --- |
| `bt-<version>-linux-x86_64.tar.gz`, `bt-<version>-linux-arm64.tar.gz` | `build-linux.sh`, from `/usr/lib/breaktest` of the staged tree |
| `bt-<version>-macos-arm64.tar.gz`, `bt-<version>-macos-x86_64.tar.gz` | `build-macos.sh`, from the signed app's `Contents/MacOS/bt` and `Contents/Resources` |

One top folder, named as the archive:

    bt-<version>-<os>-<arch>/bt
    bt-<version>-<os>-<arch>/runtime/{node,playwright-core}
    bt-<version>-<os>-<arch>/licenses/
    bt-<version>-<os>-<arch>/LICENSE.txt

`bt` finds `runtime/` beside its real path, so the folder works wherever it is unpacked, also
through a link such as `~/.local/bin/bt` (what `tools/release/install.sh` sets up). From a
universal macOS build, each archive gets its architecture's slice of `bt` and Node
(`lipo -thin`; each slice keeps its signature, checked with `codesign --verify`). The entries
are in a fixed order and owned by `0:0`, without extended attributes or AppleDouble files; the
same with GNU tar and bsdtar. The archives are no more signed than the installers: on macOS a
file downloaded with `curl` gets no quarantine attribute, so Gatekeeper does not stop it; one
downloaded with a browser does (`xattr -dr com.apple.quarantine <folder>`).

## Publishing a release

The website serves `release-files/` of its deployment as `/downloads/` (and
`release-files/install.sh` as `/install.sh`):

    release-files/<version>/            the version's files, LICENSE.txt, SHA256SUMS.txt, release.json
    release-files/latest.json           a copy of the latest version's release.json
    release-files/latest.txt            the latest version, one line
    release-files/install.sh            tools/release/install.sh

1. Build on each platform with the same `--version`: `build-macos.sh --arch arm64` and
   `--arch x86_64` (the `.pkg`s are published per architecture, not universal),
   `build-linux.sh --arch x86_64` and `--arch arm64`, the Windows setup. Collect everything in
   `target/installer/{macos,linux,windows,cli}/` of one checkout.
2. `tools/release/publish.sh <version> --site acc`, then check https://acc.breaktest.io/download
   and the standalone installer against acc:
   `curl -fsSL https://acc.breaktest.io/install.sh | BT_DOWNLOAD_URL=https://acc.breaktest.io/downloads sh`.
3. `tools/release/publish.sh <version> --promote --site prod`: copies acc's `<version>/` to prod
   on the server itself (one ssh; nothing uploaded again), then prod's `latest.json`,
   `latest.txt` and `install.sh` from acc's.

`publish.sh --help` has the rest. What it does:

- Collects the 12 files of the version (`--allow-missing` publishes without the missing ones,
  each a warning and a key left out of `release.json`; otherwise any missing one stops it),
  adds `LICENSE.txt` (the repository's `LICENSE`), `SHA256SUMS.txt` (`<sha256>  <name>`, as
  `sha256sum` prints, of every file but itself and `release.json`, which lists its checksum)
  and `release.json`, the file the download page reads:

  ```json
  {
    "version": "0.1.0",
    "published": "2026-12-02T21:00:00Z",
    "base": "/downloads/0.1.0/",
    "files": {
      "macos-arm64": {"name": "BreakTest-0.1.0-macos-arm64.pkg", "size": 123, "sha256": "..."},
      ...
    }
  }
  ```

  Keys: `macos-arm64`, `macos-x86_64`, `windows-x64`, `linux-x86_64-deb`, `linux-x86_64-rpm`,
  `linux-x86_64-arch`, `linux-arm64-deb`, `linux-arm64-rpm`, `cli-linux-x86_64`,
  `cli-linux-arm64`, `cli-macos-arm64`, `cli-macos-x86_64`, `checksums`, `license`.
- Uploads into `<dest>/.publish-staging/<id>/` (rsync over ssh with `BatchMode=yes` when both
  ends have rsync, else tar over ssh; `cp` for a local `--dest`) and renames it to
  `<dest>/<version>/`. Then, for a release (not a prerelease, unless `--latest`; never with
  `--no-latest`), writes `latest.json`, `latest.txt` and `install.sh`, each through a
  temporary name and a rename. A run removes its own staging; a killed
  run's leftovers in `.publish-staging/` are removed by the next run. Nothing else in the
  destination is ever deleted.
- **One publish at a time per destination.** A run holds the folder `<dest>/.publish.lock` (made
  with `mkdir` on the host where the files are) until it ends, however it ends. A second run
  fails at once and names the lock; if no publish is running (the first was killed, or its ssh
  connection dropped), clear it with the `rm -rf` command the error prints. Each run also stages
  in its own folder. `tools/release/test-release.sh` tests this and `install.sh`
  against local folders and stand-in tools.
- **Never overwrites a published version.** Cloudflare caches the installers' extensions
  (`.exe`, `.gz`, `.zst`, ...) at its edge for a long time, so a changed file under the same URL
  would reach some users and not others. A fix gets a new version, published as the latest;
  a broken version's folder can then be deleted on the server by hand.
- `--dry-run` stages everything, prints `release.json` and the steps, and touches nothing at
  the destination. `--dest <user@host:/path | folder>` and `--from` take any other destination;
  `--site` and `--from-site` are the two known ones.

The standalone installer, for users:

    curl -fsSL https://breaktest.io/install.sh | sh
    curl -fsSL https://breaktest.io/install.sh | sh -s -- --version 0.1.0

POSIX `sh` (dash, busybox, macOS). It picks `bt-<version>-<linux|macos>-<x86_64|arm64>.tar.gz`
(arm64 under Rosetta; refuses musl and glibc older than 2.34), checks it against the release's
`SHA256SUMS.txt`, unpacks it into `~/.breaktest/versions/<version>/`, points
`~/.breaktest/current` at it and links `~/.local/bin/bt` to `~/.breaktest/current/bt`. No sudo.
`BT_DOWNLOAD_URL` (default `https://breaktest.io/downloads`), `BT_VERSION`, `BT_INSTALL_DIR`
and `BT_BIN_DIR` change that.

## Versions

Every script takes one SemVer version (`--version`, `-Version`, the release workflow's input
or tag) and translates it per format with `version.sh` (`windows/version.ps1` for
`build-windows.ps1`): MAJOR.MINOR.PATCH, optionally `-PRERELEASE` and `+BUILD`, the prerelease
being one word of letters followed by numbers only (`alpha`, `beta.2`, `rc.1`, `test`). No
leading `v`. `rc1`, `rc-1` and `alpha.beta` are refused: SemVer orders them differently from
rpm and pacman.

| Input | File names | deb, rpm `Version` | pacman `pkgver` | macOS (pkgbuild, pkg-refs, `CFBundle*Version`) | Windows (Tauri `version`; VIProductVersion) |
| --- | --- | --- | --- | --- | --- |
| `0.1.0` | `0.1.0` | `0.1.0` | `0.1.0` | `0.1.0` | `0.1.0`; `0.1.0.0` |
| `0.1.0-rc.1` | `0.1.0-rc.1` | `0.1.0~rc.1` | `0.1.0rc.1` | `0.1.0` | `0.1.0-rc.1`; `0.1.0.0` |
| `0.1.0-rc.1+abc` | `0.1.0-rc.1` | `0.1.0~rc.1` | `0.1.0rc.1` | `0.1.0` | `0.1.0-rc.1`; `0.1.0.0` |

- **File names** carry the SemVer without build metadata on every platform
  (`breaktest_0.1.0-rc.1_amd64.deb`, `breaktest-0.1.0-rc.1-1.x86_64.rpm`,
  `breaktest-0.1.0-rc.1-1-x86_64.pkg.tar.zst`, `BreakTest-0.1.0-rc.1-macos-universal.pkg`,
  `BreakTest-0.1.0-rc.1-windows-x64-setup.exe`), so one name pattern finds them all; the
  packages inside carry the translated versions (dpkg, rpm and pacman read those, not the
  file name).
- **deb, rpm, pacman**: a prerelease sorts below its release and above the release before, and
  prereleases among themselves as in SemVer (`dpkg --compare-versions`, `rpm.vercmp` of rpm 6.1
  and `vercmp` of pacman 7.1 agree on every pair of a 17-version sequence). pacman needs the
  letters glued to the patch number: its `vercmp` puts `0.1.0~rc.1`, `0.1.0_rc.1` and
  `0.1.0.rc.1` above `0.1.0`.
- **macOS**: numeric only, so a prerelease and its release carry the same version (neither is
  ordered first); harmless, as the app package is not version-checked. The installer's title
  and Welcome pane show the full input. `CFBundleShortVersionString` and `CFBundleVersion` are
  set in the staged app before it is signed (Tauri writes `tauri.conf.json`'s version, which
  has no prerelease and is the workspace's, not `--version`).
- **Windows**: the setup shows Tauri's `version`, writes it as `DisplayVersion` and compares
  it with the installed one as SemVer, so prereleases order there; the numeric
  VIProductVersion Tauri derives is MAJOR.MINOR.PATCH.0 (equal for a prerelease and its
  release; each part at most 65535, checked).
- Build metadata is dropped everywhere but the macOS installer's text.

## Updating from Studio

Studio checks for a newer version 1 second after startup, then every 4 hours and when its
window is focused after a longer gap (Settings > Updates turns this off and has **Check for
updates now**). It reads the version from the latest stable GitHub release at
`https://github.com/Breaking-IT/breaktest/releases/latest/download/release.json` and compares it with
its own as SemVer (a prerelease is older than its release). Its own is the version the
installer was built with: the build scripts set `BT_RELEASE_VERSION` to their `--version` for
cargo, which `bt_plan::VERSION` (bt --version, Studio) takes instead of the workspace's, and
they stop when the built bt says another. A newer version is offered once in a dialog
(Install and restart, or Later); the status bar keeps an **Update to <version>** button.
Errors of a check (offline, the site down) are only logged.

When installing, Studio fetches the manifest again from the selected tag at
`https://github.com/Breaking-IT/breaktest/releases/download/v<version>/release.json`.
Publish the manifest and installers together as release assets. For example,

    {"version": "0.1.0", "published": "...", "base": "/downloads/0.1.0/",
     "files": {"macos-arm64": {"name": "...", "size": 123, "sha256": "..."}, ...}}

with the keys `macos-arm64`, `macos-x86_64`, `windows-x64`, `linux-x86_64-deb`,
`linux-x86_64-rpm`, `linux-x86_64-arch`, `linux-arm64-deb` and `linux-arm64-rpm` (a missing
key is an error: no installer for this system). On GitHub, Studio downloads `name` from
the same tag as the manifest. The website-relative `base` only applies to website feeds.
Studio installs only a version newer than its own (its backend refuses any other, whatever the
interface asks for), so no package manager is told to allow a downgrade. It downloads it into
a new temporary folder, checks its size and SHA-256 (a mismatch deletes it and fails), then
runs:

| Platform | What Studio runs |
| --- | --- |
| macOS | `osascript -e 'do shell script "/usr/sbin/installer -pkg <pkg> -target / -applyChoiceChangesXML <choices.plist>" with administrator privileges with prompt "BreakTest Studio wants to install version <v>."'`, which asks for the password (Cancel there returns to the offer); then Studio starts again through LaunchServices |
| Windows | a hidden, detached `powershell -EncodedCommand` script; Studio says "Starting the installer… Studio will close and reopen" and exits. The script waits for Studio to end, runs `<setup> /P /BROWSER=<x>` with the `runas` verb (UAC asks; `/P` shows only the progress), writes how it ended to the result file (below) and starts Studio again, also when UAC was declined or the setup failed, then deletes the download. NSIS's exit code 0 is installed, 1 cancelled (the user), 2 failed (aborted by the script), others failed with the code; `ERROR_CANCELLED` (1223) from starting it is the declined UAC prompt |
| Linux | `pkexec` with `apt-get install -y <deb>` (else `dpkg -i`), `dnf install -y <rpm>` (else `zypper --non-interactive install --allow-unsigned-rpm`, else `rpm -U`) or `pacman -U --noconfirm <pkg>`; pkexec's 126 and 127 (dismissed, not authorised) return to the offer. Then Studio starts again from `/usr/bin/bt-studio` |

**How it ended** is told at Studio's next start from `update-result.json` in its local data
folder (`%LOCALAPPDATA%\io.breaktest.studio`, `~/Library/Application Support/io.breaktest.studio`,
`~/.local/share/io.breaktest.studio`), which Studio removes once read:
`{"version", "from", "outcome": "installed" | "cancelled" | "failed", "code", "detail"}`. The
Windows script writes it after the setup; macOS and Linux, whose installer Studio waits for,
write `installed` before the restart (a cancel or failure there is shown in the dialog and Studio
stays open). Studio compares the version with its own: "Updated to x.y.z" when it runs that
version (or a later one), "The update to x.y.z was cancelled: …" or "The update to x.y.z
failed: …" with **Try again** otherwise, also when the setup said it installed while the old
version still runs.

The package format on Linux is that of the package manager that owns `/usr/lib/breaktest/bt`
(`dpkg -S`, `rpm -qf`, `pacman -Qo`). Only a packaged Studio updates itself: one in
`/Applications/BreakTest Studio.app`, one with the setup's `uninstall.exe` beside it, or
`/usr/bin/bt-studio` owned by a package; a debug build or a build in a Cargo target folder
offers the download page (`https://breaktest.io/download`) instead.

**Browsers** are kept as they are: Studio looks in the machine-wide browser folder (the one
the installers use) for a complete headless shell and full Chromium of any revision, and
chooses the same, so a new Playwright pin gets its browsers and nothing is added: on macOS the
choices `browser` and `browser-full`, on Windows `/BROWSER=full`, `headless` or `none`. When the
folder cannot be read, the installer's defaults apply (the headless shell). Linux packages
download no browsers; Studio's Install browser support offers them after the restart if the new
version needs others.

To try another site, start Studio with `BT_UPDATE_URL` set to it, such as
`BT_UPDATE_URL=https://acc.breaktest.io`: `downloads/latest.txt` and the versions'
`release.json` are read there. The live check uses GitHub by default or this override:
`cargo test -p bt-studio the_site_says_its_latest_version -- --ignored --nocapture`.

Studio 0.3.0 and 0.4.0 still check `https://breaktest.io/downloads/latest.txt`.
Keep publishing the full release to the website with `tools/release/publish.sh` so those
installations can discover and install a version with the GitHub updater. Changing
`latest.txt` alone leaves those clients without a manifest or installers.

## The release workflow

`.github/workflows/release.yml` runs only by hand (**Actions > Release > Run workflow**, on a
pushed branch, with an optional version and a toggle per platform) or for a pushed tag `v*`. It
publishes nothing, needs no secrets, and uploads the installers as the run's artefacts.
**Unverified until it has run.** Jobs:

| Job | Runner | What it proves |
| --- | --- | --- |
| `prepare` | ubuntu-latest | the version (the input, else the tag, else the workspace version; a leading `v` dropped; checked by `version.sh`, whose table `test-version.sh` checks) and the Rust of `rust-version` |
| `macos` | macos-latest (arm64) | `build-macos.sh --arch universal` (the never-run universal path: x86_64 `bt` and V8 cross-built, Node joined with `lipo`, a universal Studio), then `macos/test-install.sh`: the expanded package (payload, universal binaries, signature), `sudo installer` with Browser support chosen through a choice-changes file, `/usr/local/bin/bt`, `bt browser status`, a headless validation of the local test site, `uninstall.sh --remove-browsers`, nothing left. The Intel half runs on no Intel Mac here |
| `linux` | ubuntu-22.04 (x86_64), ubuntu-22.04-arm (arm64) | `build-linux.sh` for the runner's architecture, then `linux/test-install.sh` in `debian:stable`, `ubuntu:22.04`, `ubuntu:latest`, `fedora:latest` and, on x86_64, `archlinux:latest` |
| `windows-tests` | windows-latest | `cargo test` of `bt-engine`, `bt-cli` and `bt-studio`: the Windows code (job objects, process groups, the console handler, verbatim paths, `taskkill`) compiled and its tests run for the first time; then a real headless browser (`bt browser install --headless-only` into a temporary `BT_BROWSER_DIR`, `BT_TEST_BROWSER=1 cargo test -p bt-cli --test browser`); clippy for Windows, reported but not failing |
| `windows` | windows-latest | `build-windows.ps1`, then `windows/test-install.ps1` (above) |
| `summary` | ubuntu-latest | the artefacts with sizes and SHA-256 sums in the run's summary, and a `SHA256SUMS` artefact |

Actions are pinned by commit, the tag in a comment: `actions/checkout` v7.0.1, `actions/cache`
v6.1.0, `actions/upload-artifact` v7.0.1, `actions/download-artifact` v8. Rust comes from the
runner's `rustup` (the version of `rust-version`); Node is the runner's own (22 or newer is
required, ci.yml uses 22) with pnpm 10 from npm, as in ci.yml. Cached: Cargo's registry (keyed
on `Cargo.lock`) and `target/installer-cache` (keyed on `pins.sh`, `version.rs` and
`Cargo.lock`). The Linux build's Cargo target lives in a Docker volume and is not cached, so
each run builds it from scratch.

To run it: push the branch, then **Actions > Release > Run workflow**, choose the branch and
optionally a version and the platforms; or
`gh workflow run release.yml --ref <branch> -f version=0.1.0`. The installers are under the
run's **Artifacts**.

## Bumping a pin

- **Node**: pick the release from `https://nodejs.org/dist/index.json` (an LTS line that
  satisfies `engines.node` of `runtime/playwright-core/package.json`), copy the five archives'
  lines from its `SHASUMS256.txt` into `pins.sh`, set `NODE_VERSION`, and check
  `NODE_MACOS_MIN` against the new binary: `otool -l runtime/node/bin/node | grep minos`.
- **Playwright**: change `version.rs` as its comment says (rebuild the embedded client and
  the flow types); `fetch-runtime.sh` follows it. A new Playwright can also change the browser
  sizes quoted in `install.rs`, the macOS choices in `macos/distribution.xml`, the Windows
  checkboxes in `windows/hooks.nsh` and `docs/INSTALL.md`.
