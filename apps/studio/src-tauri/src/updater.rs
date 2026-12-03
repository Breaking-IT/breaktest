//! Studio's own updates: whether breaktest.io has a newer version, and its installer
//! downloaded, checked and run for the user, after which Studio starts again.
//!
//! The latest stable version is one line at `<site>/version.txt`; the files of a version are
//! listed with their sizes and SHA-256 sums in `<site>/downloads/<version>/release.json`
//! (tools/installer/README.md, "Updating from Studio"). `<site>` is https://breaktest.io, or
//! `BT_UPDATE_URL` (such as `https://acc.breaktest.io`) to try a test site. Only a packaged
//! install updates itself: a build from the sources says why not, and the interface offers the
//! download page instead.
//!
//! What runs the installer is a [`Plan`], made of the platform, the file and what the machine
//! has: the functions that make it are pure and tested here; only running it is not.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

const SITE: &str = "https://breaktest.io";
const DOWNLOAD_PAGE: &str = "https://breaktest.io/download";
const CHANGES_PAGE: &str = "https://breaktest.io/changes";
/// The event an install reports on: `{type: "progress", phase: "download", done, total}`,
/// `{type: "progress", phase: "install"}`, then one `{type: "done", ok, cancelled, restarting,
/// error}`.
const EVENT: &str = "update-install";

#[derive(Default)]
pub struct Updater {
    install: Arc<Mutex<Option<Running>>>,
}

/// The install under way. Its download can be cancelled; the installer, once started, not.
struct Running {
    cancel: Arc<AtomicBool>,
    installing: bool,
}

// ---- Versions ---------------------------------------------------------------------------

/// A SemVer version, ordered by SemVer's precedence: build metadata is left out, and a
/// prerelease comes before its release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    pre: Vec<Identifier>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    // In this order: numeric identifiers have lower precedence than alphanumeric ones.
    Number(u64),
    Text(String),
}

impl Version {
    /// MAJOR.MINOR.PATCH, optionally `-PRERELEASE` and `+BUILD`; anything else is refused.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.split_once('+').map_or(text, |(version, _)| version);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let number = |part: &str| -> Option<u64> {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        };
        let mut parts = core.split('.');
        let core = [
            number(parts.next()?)?,
            number(parts.next()?)?,
            number(parts.next()?)?,
        ];
        if parts.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(pre) => {
                pre.split('.')
                    .map(|part| {
                        if part.is_empty()
                            || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                        {
                            None
                        } else {
                            Some(number(part).map_or_else(
                                || Identifier::Text(part.to_owned()),
                                Identifier::Number,
                            ))
                        }
                    })
                    .collect::<Option<_>>()?
            }
        };
        Some(Version { core, pre })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core.cmp(&other.core).then_with(|| {
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                // Identifier by identifier; a longer list wins when the shorter is its start.
                (false, false) => self.pre.cmp(&other.pre),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether `latest` (version.txt's line) is newer than `current`.
pub fn newer(current: &str, latest: &str) -> Result<bool, String> {
    let current = Version::parse(current).ok_or_else(|| format!("`{current}` is no version"))?;
    let latest =
        Version::parse(latest).ok_or_else(|| format!("the site gave `{latest}` as version"))?;
    Ok(latest > current)
}

// ---- What this Studio was installed with ------------------------------------------------

/// What this Studio was installed from, which is what updates it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    /// The `.pkg`, into /Applications/BreakTest Studio.app.
    Mac,
    /// The NSIS setup, machine-wide.
    Windows,
    Deb,
    Rpm,
    Arch,
}

/// Where the Linux packages put bt, which a package manager owns when one installed it.
const LINUX_BT: &str = "/usr/lib/breaktest/bt";
const MAC_APP: &str = "/Applications/BreakTest Studio.app";

/// The package Studio at `exe` came from on `os` (`std::env::consts::OS`), or why it cannot
/// update itself. `exists` looks at the disk; `owner` asks the package managers which owns
/// bt on Linux.
pub fn package_at(
    os: &str,
    exe: &Path,
    exists: impl Fn(&Path) -> bool,
    owner: impl FnOnce() -> Option<Package>,
) -> Result<Package, String> {
    if exe.ancestors().any(|dir| exists(&dir.join("CACHEDIR.TAG"))) {
        return Err("Studio runs from a Cargo build folder, not from an installation".into());
    }
    match os {
        "macos" if exe.starts_with(Path::new(MAC_APP).join("Contents/MacOS")) => Ok(Package::Mac),
        "macos" => Err(format!("Studio is not the one installed in {MAC_APP}")),
        // Tauri's setup writes its uninstaller beside the executable.
        "windows"
            if exe
                .parent()
                .is_some_and(|dir| exists(&dir.join("uninstall.exe"))) =>
        {
            Ok(Package::Windows)
        }
        "windows" => Err("Studio was not installed with its setup".into()),
        "linux"
            if exe == Path::new("/usr/bin/bt-studio") || exe.starts_with("/usr/lib/breaktest") =>
        {
            owner().ok_or_else(|| format!("no package manager (dpkg, rpm, pacman) owns {LINUX_BT}"))
        }
        "linux" => Err("Studio was not installed from a deb, rpm or Arch package".into()),
        _ => Err("Studio has no installer for this system".into()),
    }
}

/// Which package manager installed bt on Linux: the first of dpkg, rpm and pacman that owns it.
fn linux_owner() -> Option<Package> {
    [
        ("dpkg", "-S", Package::Deb),
        ("rpm", "-qf", Package::Rpm),
        ("pacman", "-Qo", Package::Arch),
    ]
    .into_iter()
    .find_map(|(tool, flag, package)| {
        let path = find_tool(tool)?;
        Command::new(path)
            .args([flag, LINUX_BT])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
            .then_some(package)
    })
}

/// This Studio's package, or why it cannot update itself.
fn packaged() -> Result<Package, String> {
    if cfg!(debug_assertions) {
        return Err("this is a development build of Studio".into());
    }
    let exe =
        std::env::current_exe().map_err(|e| format!("cannot find Studio's executable: {e}"))?;
    package_at(std::env::consts::OS, &exe, Path::is_file, linux_owner)
}

/// The key of release.json's `files` for a package on an architecture
/// (`std::env::consts::ARCH`).
pub fn file_key(package: Package, arch: &str) -> Option<&'static str> {
    Some(match (package, arch) {
        (Package::Mac, "aarch64") => "macos-arm64",
        (Package::Mac, "x86_64") => "macos-x86_64",
        (Package::Windows, "x86_64") => "windows-x64",
        (Package::Deb, "x86_64") => "linux-x86_64-deb",
        (Package::Deb, "aarch64") => "linux-arm64-deb",
        (Package::Rpm, "x86_64") => "linux-x86_64-rpm",
        (Package::Rpm, "aarch64") => "linux-arm64-rpm",
        (Package::Arch, "x86_64") => "linux-x86_64-arch",
        _ => return None,
    })
}

// ---- The site ---------------------------------------------------------------------------

/// The site: `BT_UPDATE_URL` when set, else breaktest.io; without a trailing slash.
fn site() -> String {
    site_from(std::env::var("BT_UPDATE_URL").ok())
}

fn site_from(variable: Option<String>) -> String {
    variable
        .map(|url| url.trim().trim_end_matches('/').to_owned())
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| SITE.to_owned())
}

fn user_agent() -> String {
    format!(
        "BreakTest-Studio/{} ({}; {})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

fn agent(download: bool) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .user_agent(user_agent())
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(10)));
    let config = if download {
        // A download takes what it takes, as long as data keeps coming.
        config.timeout_per_read(Some(Duration::from_secs(60)))
    } else {
        config.timeout_global(Some(Duration::from_secs(10)))
    };
    ureq::Agent::new_with_config(config.build())
}

/// A small text of the site.
fn fetch_text(url: &str, limit: u64) -> Result<String, String> {
    agent(false)
        .get(url)
        .call()
        .map_err(|e| format!("cannot read {url}: {e}"))?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .map_err(|e| format!("cannot read {url}: {e}"))
}

/// One installer of release.json.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ReleaseFile {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    base: String,
    #[serde(default)]
    files: std::collections::HashMap<String, ReleaseFile>,
}

/// The installer `key` of release.json (`text`) for `version`, and its URL on `site`.
pub fn release_file(
    text: &str,
    version: &str,
    key: &str,
    site: &str,
) -> Result<(String, ReleaseFile), String> {
    let release: Release = serde_json::from_str(text)
        .map_err(|e| format!("release.json of {version} is not readable: {e}"))?;
    if release.version != version {
        return Err(format!(
            "release.json of {version} is that of {}",
            release.version
        ));
    }
    let file = release
        .files
        .get(key)
        .cloned()
        .ok_or_else(|| format!("version {version} has no installer for this system ({key})"))?;
    // The name is the file's name here too: nothing that leaves the download folder.
    let safe = |c: char| c.is_ascii_alphanumeric() || "._+~-".contains(c);
    if file.name.is_empty() || file.name.starts_with('.') || !file.name.chars().all(safe) {
        return Err(format!(
            "release.json names an unusable file `{}`",
            file.name
        ));
    }
    if file.sha256.len() != 64 || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("release.json gives no SHA-256 for {}", file.name));
    }
    let base = release.base.trim_end_matches('/');
    // Elsewhere only over HTTPS: the checksum guards the file, but not what reading it reveals.
    let url = if base.starts_with("https://") {
        format!("{base}/{}", file.name)
    } else if base.starts_with('/') || base.is_empty() {
        format!("{site}{base}/{}", file.name)
    } else {
        return Err(format!(
            "release.json has an unusable base `{}`",
            release.base
        ));
    };
    Ok((url, file))
}

// ---- The check --------------------------------------------------------------------------

/// What the interface gets of a check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub current: String,
    pub latest: String,
    pub newer: bool,
    /// Studio can install it itself; otherwise `reason` says why not.
    pub installable: bool,
    pub reason: Option<String>,
}

/// Whether the site has a newer version. A failure (offline, the site down) is an error the
/// interface does not show for the checks it makes by itself.
#[tauri::command]
pub async fn update_check() -> Result<Check, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let url = format!("{}/version.txt", site());
        let text = fetch_text(&url, 256).inspect_err(|e| eprintln!("[update] {e}"))?;
        let latest = text.lines().next().unwrap_or("").trim().to_owned();
        let current = env!("CARGO_PKG_VERSION").to_owned();
        let newer = newer(&current, &latest).inspect_err(|e| eprintln!("[update] {e}"))?;
        let package = packaged();
        Ok(Check {
            current,
            latest,
            newer,
            installable: package.is_ok(),
            reason: package.err(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens the site's download page (`download`) or its list of changes (`changes`) in the
/// browser.
#[tauri::command]
pub fn update_open_page(page: String) -> Result<(), String> {
    let url = match page.as_str() {
        "download" => DOWNLOAD_PAGE,
        "changes" => CHANGES_PAGE,
        _ => return Err(format!("no page `{page}`")),
    };
    crate::open_external(std::ffi::OsStr::new(url))
}

// ---- Browsers ---------------------------------------------------------------------------

/// What browser support the machine-wide folder has: an update installs the same, so a new
/// Playwright gets its browsers (what is there already is skipped), and nothing is added that
/// was not there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Browsers {
    pub headless: bool,
    pub full: bool,
}

/// The machine-wide browser folder the installers download into (bt's `system_root`; its
/// variable is not read, as the installer does not see Studio's environment).
fn system_browsers() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/BreakTest/browser")
    } else if cfg!(windows) {
        std::env::var_os("ProgramData")
            .filter(|dir| !dir.is_empty())
            .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from)
            .join("BreakTest")
            .join("browser")
    } else {
        PathBuf::from("/opt/breaktest/browser")
    }
}

/// The browsers of a browser folder, of any revision, completely installed (Playwright's
/// marker file). None when the folder cannot be read: the installer's defaults apply then.
pub fn browsers_in(root: &Path) -> Option<Browsers> {
    let entries = match std::fs::read_dir(root.join("ms-playwright")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Browsers::default()),
        Err(_) => return None,
    };
    let mut found = Browsers::default();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().join("INSTALLATION_COMPLETE").is_file() {
            continue;
        }
        if name.starts_with("chromium_headless_shell-") {
            found.headless = true;
        } else if name
            .strip_prefix("chromium-")
            .is_some_and(|revision| revision.bytes().all(|b| b.is_ascii_digit()))
        {
            found.full = true;
        }
    }
    Some(found)
}

/// The Windows setup's `/BROWSER=` for what the machine has (`full` installs both).
pub fn windows_browser(browsers: Option<Browsers>) -> &'static str {
    match browsers {
        None => "headless",
        Some(Browsers { full: true, .. }) => "full",
        Some(Browsers { headless: true, .. }) => "headless",
        Some(_) => "none",
    }
}

/// The macOS package's choice changes (`installer -applyChoiceChangesXML`) for what the
/// machine has: `browser` (the headless shell) and `browser-full`, which needs `browser`.
pub fn mac_choices(browsers: Option<Browsers>) -> String {
    let Browsers { headless, full } = browsers.unwrap_or(Browsers {
        headless: true,
        full: false,
    });
    let choice = |id: &str, on: bool| {
        format!(
            "  <dict>\n    <key>choiceIdentifier</key><string>{id}</string>\n    <key>choiceAttribute</key><string>selected</string>\n    <key>attributeSetting</key><integer>{}</integer>\n  </dict>\n",
            u8::from(on)
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<array>\n{}{}</array>\n</plist>\n",
        choice("browser", headless || full),
        choice("browser-full", full)
    )
}

// ---- Command lines ----------------------------------------------------------------------

/// A word for `sh`: single-quoted, a `'` in it closed, escaped and reopened.
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// A string for AppleScript: double-quoted, with `\` and `"` escaped.
pub fn applescript_quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""))
}

/// A single-quoted PowerShell string: each quote doubled, the typographic ones PowerShell also
/// takes for a quote included.
pub fn powershell_quote(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

/// What runs an installer, and what follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// `osascript -e <script>`: `installer` as administrator, which asks for the password.
    /// Studio starts again after.
    Mac { script: String },
    /// A PowerShell script, started on its own: it waits for Studio to end, runs the setup as
    /// administrator (Windows asks) and starts Studio again whatever came of it.
    Windows { script: String },
    /// `pkexec` with the package manager's install command; Studio starts again after.
    Linux { argv: Vec<String> },
}

fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{} is not a usable path", path.display()))
}

/// The AppleScript that installs `pkg` with the choices in `choices` as administrator.
pub fn mac_script(pkg: &Path, choices: &Path, version: &str) -> Result<String, String> {
    let shell = format!(
        "/usr/sbin/installer -pkg {} -target / -applyChoiceChangesXML {}",
        sh_quote(utf8(pkg)?),
        sh_quote(utf8(choices)?)
    );
    Ok(format!(
        "do shell script {} with administrator privileges with prompt {}",
        applescript_quote(&shell),
        applescript_quote(&format!(
            "BreakTest Studio wants to install version {version}."
        ))
    ))
}

/// The PowerShell script that, once Studio (`pid`) has ended, runs `setup` passively as
/// administrator with `/BROWSER=<browser>`, starts `studio` again (also when the setup was
/// declined or failed: the old one is still there then) and removes the download `folder`.
pub fn windows_script(
    setup: &Path,
    browser: &str,
    studio: &Path,
    pid: u32,
    folder: &Path,
) -> Result<String, String> {
    Ok(format!(
        "$ErrorActionPreference = 'Stop'\n\
         try {{ Wait-Process -Id {pid} -Timeout 60 }} catch {{ }}\n\
         try {{ Start-Process -FilePath {setup} -ArgumentList '/P',{browser} -Verb RunAs -Wait }} catch {{ }}\n\
         try {{ Start-Process -FilePath {studio} }} catch {{ }}\n\
         Remove-Item -LiteralPath {folder} -Recurse -Force -ErrorAction SilentlyContinue\n",
        setup = powershell_quote(utf8(setup)?),
        browser = powershell_quote(&format!("/BROWSER={browser}")),
        studio = powershell_quote(utf8(studio)?),
        folder = powershell_quote(utf8(folder)?),
    ))
}

/// PowerShell's `-EncodedCommand`: the script as UTF-16LE in Base64, which no quoting of the
/// command line can change.
pub fn powershell_encoded(script: &str) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    STANDARD.encode(bytes)
}

/// `pkexec` and the install command of a package, the file still to add. `find` finds a
/// program; what is missing is said before anything is downloaded.
pub fn linux_command(
    package: Package,
    find: impl Fn(&str) -> Option<PathBuf>,
) -> Result<Vec<String>, String> {
    let pkexec = find("pkexec").ok_or(
        "pkexec (polkit) is not installed, so Studio cannot ask for administrator rights: install the package from the download page with sudo",
    )?;
    let with = |tool: &str, args: &[&str]| {
        find(tool).map(|path| {
            [path.to_string_lossy().into_owned()]
                .into_iter()
                .chain(args.iter().map(|arg| (*arg).to_owned()))
                .collect::<Vec<_>>()
        })
    };
    let install = match package {
        Package::Deb => with("apt-get", &["install", "-y", "--allow-downgrades"])
            .or_else(|| with("dpkg", &["-i"])),
        Package::Rpm => with("dnf", &["install", "-y"])
            .or_else(|| {
                with(
                    "zypper",
                    &["--non-interactive", "install", "--allow-unsigned-rpm"],
                )
            })
            .or_else(|| with("rpm", &["-U"])),
        Package::Arch => with("pacman", &["-U", "--noconfirm"]),
        Package::Mac | Package::Windows => None,
    }
    .ok_or("no package manager to install it with was found")?;
    Ok([pkexec.to_string_lossy().into_owned()]
        .into_iter()
        .chain(install)
        .collect())
}

/// A program on the PATH, or in the system's own folders (pkexec drops the PATH; a desktop
/// session's may lack the sbin folders).
fn find_tool(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/sbin", "/usr/bin", "/sbin", "/bin"].map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// How an osascript install ended: cancelled in the password dialog (error -128), failed with
/// what it said, or done.
pub fn mac_outcome(success: bool, stderr: &str) -> Outcome {
    if success {
        Outcome::Done
    } else if stderr.contains("(-128)") {
        Outcome::Cancelled
    } else {
        Outcome::Failed(said(stderr, "the installer failed"))
    }
}

/// How a pkexec install ended: 126 is the password dialog dismissed, 127 the authentication
/// failed (or no agent to ask it).
pub fn linux_outcome(code: Option<i32>, stderr: &str) -> Outcome {
    match code {
        Some(0) => Outcome::Done,
        Some(127) if stderr.contains("authentication agent") => Outcome::Failed(said(
            stderr,
            "no polkit authentication agent runs to ask for the password",
        )),
        Some(126 | 127) => Outcome::Cancelled,
        _ => Outcome::Failed(said(stderr, "the package manager failed")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed(String),
}

/// The last lines of what a program said, else `otherwise`.
fn said(stderr: &str, otherwise: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        otherwise.to_owned()
    } else {
        lines[lines.len().saturating_sub(3)..].join("\n")
    }
}

// ---- The install ------------------------------------------------------------------------

fn emit(app: &AppHandle, value: serde_json::Value) {
    let _ = app.emit(EVENT, value);
}

fn done(app: &AppHandle, outcome: Result<(), Outcome>) {
    let value = match outcome {
        Ok(()) | Err(Outcome::Done) => {
            serde_json::json!({"type": "done", "ok": true, "cancelled": false, "restarting": true})
        }
        Err(Outcome::Cancelled) => {
            serde_json::json!({"type": "done", "ok": false, "cancelled": true})
        }
        Err(Outcome::Failed(error)) => {
            eprintln!("[update] {error}");
            serde_json::json!({"type": "done", "ok": false, "cancelled": false, "error": error})
        }
    };
    emit(app, value);
}

/// Downloads `url` into `path`, checking its size and SHA-256; stops when `cancel` is set.
/// A file that is not the one release.json describes is deleted.
fn download(
    app: &AppHandle,
    url: &str,
    file: &ReleaseFile,
    path: &Path,
    cancel: &AtomicBool,
) -> Result<(), Outcome> {
    let result = (|| {
        let mut response = agent(true)
            .get(url)
            .call()
            .map_err(|e| Outcome::Failed(format!("cannot download {url}: {e}")))?;
        let mut reader = response
            .body_mut()
            .with_config()
            .limit(file.size + 1)
            .reader();
        let mut out = std::fs::File::create(path)
            .map_err(|e| Outcome::Failed(format!("cannot write {}: {e}", path.display())))?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0u8; 256 * 1024];
        let (mut done, mut shown) = (0u64, Instant::now());
        emit(
            app,
            serde_json::json!({"type": "progress", "phase": "download", "done": 0, "total": file.size}),
        );
        loop {
            if cancel.load(Atomic::SeqCst) {
                return Err(Outcome::Cancelled);
            }
            let n = reader
                .read(&mut buffer)
                .map_err(|e| Outcome::Failed(format!("the download of {url} broke off: {e}")))?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            out.write_all(&buffer[..n])
                .map_err(|e| Outcome::Failed(format!("cannot write {}: {e}", path.display())))?;
            done += n as u64;
            if shown.elapsed() >= Duration::from_millis(100) {
                shown = Instant::now();
                emit(
                    app,
                    serde_json::json!({"type": "progress", "phase": "download", "done": done, "total": file.size}),
                );
            }
        }
        out.flush()
            .map_err(|e| Outcome::Failed(format!("cannot write {}: {e}", path.display())))?;
        emit(
            app,
            serde_json::json!({"type": "progress", "phase": "download", "done": done, "total": file.size}),
        );
        if done != file.size {
            return Err(Outcome::Failed(format!(
                "the download of {} has {done} bytes, release.json says {}",
                file.name, file.size
            )));
        }
        let sum = hex::encode(hash.finalize());
        if !sum.eq_ignore_ascii_case(&file.sha256) {
            return Err(Outcome::Failed(format!(
                "the download of {} is not the published file (SHA-256 {sum}, expected {})",
                file.name, file.sha256
            )));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// Everything an install needs before it downloads: the package, the installer's URL and
/// what runs it (the Linux command lacks the file still).
struct Prepared {
    package: Package,
    url: String,
    file: ReleaseFile,
    linux: Vec<String>,
}

fn prepare(version: &str) -> Result<Prepared, String> {
    let package = packaged()?;
    let arch = std::env::consts::ARCH;
    let key = file_key(package, arch)
        .ok_or_else(|| format!("there is no installer for {arch} on this system"))?;
    let linux = match package {
        Package::Deb | Package::Rpm | Package::Arch => linux_command(package, find_tool)?,
        Package::Mac | Package::Windows => Vec::new(),
    };
    let site = site();
    let text = fetch_text(
        &format!("{site}/downloads/{version}/release.json"),
        1024 * 1024,
    )?;
    let (url, file) = release_file(&text, version, key, &site)?;
    Ok(Prepared {
        package,
        url,
        file,
        linux,
    })
}

/// The plan for an installer downloaded to `path` in `folder`.
fn plan(prepared: &Prepared, version: &str, path: &Path, folder: &Path) -> Result<Plan, String> {
    let browsers = browsers_in(&system_browsers());
    Ok(match prepared.package {
        Package::Mac => {
            let choices = folder.join("choices.plist");
            std::fs::write(&choices, mac_choices(browsers))
                .map_err(|e| format!("cannot write {}: {e}", choices.display()))?;
            Plan::Mac {
                script: mac_script(path, &choices, version)?,
            }
        }
        Package::Windows => {
            let studio = std::env::current_exe()
                .map_err(|e| format!("cannot find Studio's executable: {e}"))?;
            Plan::Windows {
                script: windows_script(
                    path,
                    windows_browser(browsers),
                    &studio,
                    std::process::id(),
                    folder,
                )?,
            }
        }
        Package::Deb | Package::Rpm | Package::Arch => {
            let mut argv = prepared.linux.clone();
            argv.push(utf8(path)?.to_owned());
            Plan::Linux { argv }
        }
    })
}

/// Runs a plan. Ok means Studio should start again (macOS and Linux) or end (Windows, where
/// the script starts it once the setup is done).
fn run(plan: &Plan) -> Result<(), Outcome> {
    match plan {
        Plan::Mac { script } => {
            let output = Command::new("/usr/bin/osascript")
                .args(["-e", script])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| Outcome::Failed(format!("cannot start osascript: {e}")))?;
            match mac_outcome(
                output.status.success(),
                &String::from_utf8_lossy(&output.stderr),
            ) {
                Outcome::Done => Ok(()),
                other => Err(other),
            }
        }
        Plan::Linux { argv } => {
            let output = Command::new(&argv[0])
                .args(&argv[1..])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| Outcome::Failed(format!("cannot start pkexec: {e}")))?;
            match linux_outcome(
                output.status.code(),
                &String::from_utf8_lossy(&output.stderr),
            ) {
                Outcome::Done => Ok(()),
                other => Err(other),
            }
        }
        Plan::Windows { script } => {
            let mut command = Command::new("powershell.exe");
            command
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-WindowStyle",
                    "Hidden",
                    "-EncodedCommand",
                    &powershell_encoded(script),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
                command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
            }
            command
                .spawn()
                .map(drop)
                .map_err(|e| Outcome::Failed(format!("cannot start PowerShell: {e}")))
        }
    }
}

/// Starts Studio again, from `exe` as it was when the install began (on Linux the running
/// executable's own path points at the deleted file once the package replaced it).
fn restart(app: &AppHandle, package: Package, exe: Option<PathBuf>) {
    match package {
        // Through LaunchServices, which Tauri's restart does for an app bundle.
        Package::Mac => app.restart(),
        Package::Windows => app.exit(0),
        Package::Deb | Package::Rpm | Package::Arch => {
            if let Some(exe) = exe {
                let mut command = Command::new(exe);
                command
                    .args(std::env::args_os().skip(1))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    command.process_group(0);
                }
                if let Err(e) = command.spawn() {
                    eprintln!("[update] cannot start Studio again: {e}");
                }
            }
            app.exit(0);
        }
    }
}

/// Downloads and installs `version`, then starts Studio again. Progress and the end are
/// `update-install` events; errors before the download starts are returned.
#[tauri::command]
pub fn update_install(
    app: AppHandle,
    updater: State<'_, Updater>,
    version: String,
) -> Result<(), String> {
    if Version::parse(&version).is_none() {
        return Err(format!("`{version}` is no version"));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = updater.install.lock().unwrap();
        if slot.is_some() {
            return Err("an update is already being installed".into());
        }
        *slot = Some(Running {
            cancel: cancel.clone(),
            installing: false,
        });
    }
    let install = updater.install.clone();
    let exe = std::env::current_exe().ok();
    std::thread::spawn(move || {
        let outcome = (|| {
            let prepared = prepare(&version).map_err(Outcome::Failed)?;
            let folder = tempfile::Builder::new()
                .prefix("breaktest-update-")
                .tempdir()
                .map_err(|e| Outcome::Failed(format!("cannot make a download folder: {e}")))?;
            let path = folder.path().join(&prepared.file.name);
            download(&app, &prepared.url, &prepared.file, &path, &cancel)?;
            if let Some(running) = install.lock().unwrap().as_mut() {
                running.installing = true;
            }
            if cancel.load(Atomic::SeqCst) {
                return Err(Outcome::Cancelled);
            }
            emit(
                &app,
                serde_json::json!({"type": "progress", "phase": "install"}),
            );
            let plan = plan(&prepared, &version, &path, folder.path()).map_err(Outcome::Failed)?;
            if matches!(plan, Plan::Windows { .. }) {
                // The script runs the setup after Studio ended, and removes the folder.
                let _ = folder.keep();
            }
            run(&plan)?;
            Ok(prepared.package)
        })();
        *install.lock().unwrap() = None;
        match outcome {
            Ok(package) => {
                done(&app, Ok(()));
                // Long enough for the interface to say so.
                std::thread::sleep(Duration::from_millis(1500));
                restart(&app, package, exe);
            }
            Err(outcome) => done(&app, Err(outcome)),
        }
    });
    Ok(())
}

/// Stops an install that is still downloading; what was downloaded is deleted. Once the
/// installer runs it is not stopped.
#[tauri::command]
pub fn update_install_cancel(updater: State<'_, Updater>) {
    if let Some(running) = updater.install.lock().unwrap().as_ref()
        && !running.installing
    {
        running.cancel.store(true, Atomic::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_ordered_by_semver_precedence() {
        // SemVer 2.0.0's own example, in order.
        let ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
            "10.0.0",
        ];
        for pair in ordered.windows(2) {
            let (a, b) = (
                Version::parse(pair[0]).unwrap(),
                Version::parse(pair[1]).unwrap(),
            );
            assert!(a < b, "{} < {}", pair[0], pair[1]);
            assert!(newer(pair[0], pair[1]).unwrap());
            assert!(!newer(pair[1], pair[0]).unwrap());
        }
        // Build metadata is no part of precedence; spaces and the newline of version.txt go.
        assert_eq!(
            Version::parse("0.1.0+abc")
                .unwrap()
                .cmp(&Version::parse(" 0.1.0\n").unwrap()),
            Ordering::Equal
        );
        assert!(!newer("0.1.0", "0.1.0").unwrap());
        assert!(
            newer("0.1.0-rc.1", "0.1.0").unwrap(),
            "a prerelease updates to its release"
        );
        assert!(!newer("0.1.0", "0.1.0-rc.2").unwrap());
        assert!(newer("0.0.9", "0.1.0-rc.1").unwrap());
    }

    #[test]
    fn what_is_not_a_version_is_refused() {
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.2.x",
            "1..3",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3-a_b",
            "<html>",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(
            newer("0.1.0", "<!doctype html>")
                .unwrap_err()
                .contains("as version")
        );
        assert!(
            Version::parse("1.2.3-rc-1.x").is_some(),
            "hyphens are allowed in identifiers"
        );
    }

    #[test]
    fn only_an_installed_studio_updates_itself() {
        let none = |_: &Path| false;
        let never = || None;
        let mac = Path::new("/Applications/BreakTest Studio.app/Contents/MacOS/bt-studio");
        assert_eq!(package_at("macos", mac, none, never), Ok(Package::Mac));
        let copied = Path::new("/Users/u/Downloads/BreakTest Studio.app/Contents/MacOS/bt-studio");
        assert!(
            package_at("macos", copied, none, never)
                .unwrap_err()
                .contains("/Applications")
        );
        // A build in a Cargo target folder, even bundled as an app there.
        let built = Path::new(
            "/repo/target/release/bundle/macos/BreakTest Studio.app/Contents/MacOS/bt-studio",
        );
        let tagged = |p: &Path| p == Path::new("/repo/target/CACHEDIR.TAG");
        assert!(
            package_at("macos", built, tagged, never)
                .unwrap_err()
                .contains("Cargo")
        );

        let setup = Path::new("/Program Files/BreakTest Studio/bt-studio.exe");
        let uninstaller =
            |p: &Path| p == Path::new("/Program Files/BreakTest Studio/uninstall.exe");
        assert_eq!(
            package_at("windows", setup, uninstaller, never),
            Ok(Package::Windows)
        );
        assert!(package_at("windows", setup, none, never).is_err());

        let linux = Path::new("/usr/bin/bt-studio");
        assert_eq!(
            package_at("linux", linux, none, || Some(Package::Rpm)),
            Ok(Package::Rpm)
        );
        assert_eq!(
            package_at(
                "linux",
                Path::new("/usr/lib/breaktest/bt-studio"),
                none,
                || Some(Package::Deb)
            ),
            Ok(Package::Deb)
        );
        assert!(
            package_at("linux", linux, none, never)
                .unwrap_err()
                .contains("owns")
        );
        assert!(
            package_at("linux", Path::new("/home/u/bin/bt-studio"), none, || Some(
                Package::Deb
            ))
            .is_err()
        );
        assert!(package_at("freebsd", linux, none, never).is_err());
    }

    #[test]
    fn the_installer_is_chosen_by_package_and_architecture() {
        assert_eq!(file_key(Package::Mac, "aarch64"), Some("macos-arm64"));
        assert_eq!(file_key(Package::Mac, "x86_64"), Some("macos-x86_64"));
        assert_eq!(file_key(Package::Windows, "x86_64"), Some("windows-x64"));
        assert_eq!(file_key(Package::Windows, "aarch64"), None);
        assert_eq!(file_key(Package::Deb, "aarch64"), Some("linux-arm64-deb"));
        assert_eq!(file_key(Package::Rpm, "x86_64"), Some("linux-x86_64-rpm"));
        assert_eq!(file_key(Package::Arch, "x86_64"), Some("linux-x86_64-arch"));
        assert_eq!(file_key(Package::Arch, "aarch64"), None);
    }

    const RELEASE: &str = r#"{"version":"0.2.0","published":"2026-12-01T10:00:00Z","base":"/downloads/0.2.0/",
        "files":{"macos-arm64":{"name":"BreakTest-0.2.0-macos-universal.pkg","size":123,"sha256":"aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11"},
                 "windows-x64":{"name":"BreakTest-0.2.0-windows-x64-setup.exe","size":9,"sha256":"BB22BB22BB22BB22BB22BB22BB22BB22BB22BB22BB22BB22BB22BB22BB22BB22"},
                 "linux-x86_64-deb":{"name":"../../etc/passwd","size":1,"sha256":"aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11"},
                 "linux-x86_64-rpm":{"name":"breaktest-0.2.0-1.x86_64.rpm","size":1,"sha256":"short"}}}"#;

    #[test]
    fn release_json_gives_the_installer_and_its_url() {
        let (url, file) =
            release_file(RELEASE, "0.2.0", "macos-arm64", "https://acc.breaktest.io").unwrap();
        assert_eq!(
            url,
            "https://acc.breaktest.io/downloads/0.2.0/BreakTest-0.2.0-macos-universal.pkg"
        );
        assert_eq!(
            (file.size, file.name.as_str()),
            (123, "BreakTest-0.2.0-macos-universal.pkg")
        );
        let (url, _) = release_file(RELEASE, "0.2.0", "windows-x64", SITE).unwrap();
        assert_eq!(
            url,
            "https://breaktest.io/downloads/0.2.0/BreakTest-0.2.0-windows-x64-setup.exe"
        );
        // A base elsewhere is taken as it is.
        let elsewhere = RELEASE.replace(
            r#""base":"/downloads/0.2.0/""#,
            r#""base":"https://cdn.example/b""#,
        );
        assert_eq!(
            release_file(&elsewhere, "0.2.0", "macos-arm64", SITE)
                .unwrap()
                .0,
            "https://cdn.example/b/BreakTest-0.2.0-macos-universal.pkg"
        );
        let plain = RELEASE.replace(
            r#""base":"/downloads/0.2.0/""#,
            r#""base":"http://cdn.example/b""#,
        );
        assert!(
            release_file(&plain, "0.2.0", "macos-arm64", SITE)
                .unwrap_err()
                .contains("unusable base")
        );
    }

    #[test]
    fn release_json_that_does_not_fit_is_refused() {
        let error = |text: &str, version: &str, key: &str| {
            release_file(text, version, key, SITE).unwrap_err()
        };
        assert!(
            error(RELEASE, "0.2.0", "linux-arm64-rpm")
                .contains("no installer for this system (linux-arm64-rpm)")
        );
        assert!(error(RELEASE, "0.3.0", "macos-arm64").contains("that of 0.2.0"));
        assert!(error(RELEASE, "0.2.0", "linux-x86_64-deb").contains("unusable file"));
        assert!(error(RELEASE, "0.2.0", "linux-x86_64-rpm").contains("SHA-256"));
        assert!(error("<html>", "0.2.0", "macos-arm64").contains("not readable"));
        let relative = RELEASE.replace(r#""base":"/downloads/0.2.0/""#, r#""base":"downloads""#);
        assert!(error(&relative, "0.2.0", "macos-arm64").contains("base"));
    }

    #[test]
    fn the_site_is_breaktest_io_unless_the_variable_names_another() {
        assert_eq!(site_from(None), "https://breaktest.io");
        assert_eq!(site_from(Some(" ".into())), "https://breaktest.io");
        assert_eq!(
            site_from(Some("https://acc.breaktest.io/".into())),
            "https://acc.breaktest.io"
        );
        assert!(
            user_agent().starts_with(&format!("BreakTest-Studio/{} (", env!("CARGO_PKG_VERSION")))
        );
    }

    #[test]
    fn the_machine_wide_browsers_are_read_from_playwrights_folders() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            browsers_in(root.path()),
            Some(Browsers::default()),
            "no folder: none"
        );
        let folder = root.path().join("ms-playwright");
        let browser = |name: &str, complete: bool| {
            std::fs::create_dir_all(folder.join(name)).unwrap();
            if complete {
                std::fs::write(folder.join(name).join("INSTALLATION_COMPLETE"), "").unwrap();
            }
        };
        browser("chromium_headless_shell-1200", false);
        browser("chromium-tip-of-tree-1", true);
        browser("ffmpeg-1011", true);
        assert_eq!(
            browsers_in(root.path()),
            Some(Browsers::default()),
            "incomplete or other browsers"
        );
        browser("chromium_headless_shell-1255", true);
        assert_eq!(
            browsers_in(root.path()),
            Some(Browsers {
                headless: true,
                full: false
            })
        );
        browser("chromium-1255", true);
        assert_eq!(
            browsers_in(root.path()),
            Some(Browsers {
                headless: true,
                full: true
            })
        );
    }

    #[test]
    fn the_installers_install_the_browsers_the_machine_has() {
        let none = Some(Browsers::default());
        let headless = Some(Browsers {
            headless: true,
            full: false,
        });
        let full = Some(Browsers {
            headless: true,
            full: true,
        });
        assert_eq!(windows_browser(none), "none");
        assert_eq!(windows_browser(headless), "headless");
        assert_eq!(windows_browser(full), "full");
        assert_eq!(
            windows_browser(Some(Browsers {
                headless: false,
                full: true
            })),
            "full"
        );
        assert_eq!(
            windows_browser(None),
            "headless",
            "not known: the setup's default"
        );

        let selected = |plist: &str, id: &str| {
            let at = plist.find(&format!("<string>{id}</string>")).unwrap();
            let setting = &plist[at..][plist[at..].find("<integer>").unwrap() + 9..];
            setting.starts_with('1')
        };
        for (browsers, browser, browser_full) in [
            (none, false, false),
            (headless, true, false),
            (full, true, true),
            (None, true, false),
        ] {
            let plist = mac_choices(browsers);
            assert_eq!(
                (
                    selected(&plist, "browser"),
                    selected(&plist, "browser-full")
                ),
                (browser, browser_full),
                "{browsers:?}"
            );
            assert!(
                plist.starts_with("<?xml")
                    && plist.contains("<key>choiceAttribute</key><string>selected</string>")
            );
        }
    }

    #[test]
    fn words_are_quoted_for_sh_applescript_and_powershell() {
        assert_eq!(sh_quote("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote("$(rm -rf /)`x`"), "'$(rm -rf /)`x`'");
        assert_eq!(
            applescript_quote(r#"say "hi" \ bye"#),
            r#""say \"hi\" \\ bye""#
        );
        assert_eq!(
            powershell_quote(r"C:\Users\O'Brien\x.exe"),
            r"'C:\Users\O''Brien\x.exe'"
        );
        assert_eq!(
            powershell_quote("a\u{2019}b $env:x"),
            "'a\u{2019}\u{2019}b $env:x'"
        );
    }

    #[test]
    fn the_mac_install_runs_installer_as_administrator() {
        let script = mac_script(
            Path::new("/var/folders/x/T/breaktest-update-1/Break \"Test\" it's.pkg"),
            Path::new("/var/folders/x/T/breaktest-update-1/choices.plist"),
            "0.2.0",
        )
        .unwrap();
        assert_eq!(
            script,
            r#"do shell script "/usr/sbin/installer -pkg '/var/folders/x/T/breaktest-update-1/Break \"Test\" it'\\''s.pkg' -target / -applyChoiceChangesXML '/var/folders/x/T/breaktest-update-1/choices.plist'" with administrator privileges with prompt "BreakTest Studio wants to install version 0.2.0.""#
        );
        assert_eq!(mac_outcome(true, ""), Outcome::Done);
        assert_eq!(
            mac_outcome(false, "0:150: execution error: User canceled. (-128)\n"),
            Outcome::Cancelled
        );
        assert_eq!(
            mac_outcome(
                false,
                "0:300: execution error: installer: Error - the package is damaged. (1)\n"
            ),
            Outcome::Failed(
                "0:300: execution error: installer: Error - the package is damaged. (1)".into()
            )
        );
        assert_eq!(
            mac_outcome(false, ""),
            Outcome::Failed("the installer failed".into())
        );
    }

    #[test]
    fn the_windows_install_waits_for_studio_and_starts_it_again() {
        let script = windows_script(
            Path::new(r"C:\Users\O'Brien\AppData\Local\Temp\breaktest-update-1\BreakTest-0.2.0-windows-x64-setup.exe"),
            "full",
            Path::new(r"C:\Program Files\BreakTest Studio\bt-studio.exe"),
            4242,
            Path::new(r"C:\Users\O'Brien\AppData\Local\Temp\breaktest-update-1"),
        )
        .unwrap();
        assert_eq!(
            script.lines().collect::<Vec<_>>(),
            [
                "$ErrorActionPreference = 'Stop'",
                "try { Wait-Process -Id 4242 -Timeout 60 } catch { }",
                r"try { Start-Process -FilePath 'C:\Users\O''Brien\AppData\Local\Temp\breaktest-update-1\BreakTest-0.2.0-windows-x64-setup.exe' -ArgumentList '/P','/BROWSER=full' -Verb RunAs -Wait } catch { }",
                r"try { Start-Process -FilePath 'C:\Program Files\BreakTest Studio\bt-studio.exe' } catch { }",
                r"Remove-Item -LiteralPath 'C:\Users\O''Brien\AppData\Local\Temp\breaktest-update-1' -Recurse -Force -ErrorAction SilentlyContinue",
            ]
        );
        // UTF-16LE in Base64, as `powershell -EncodedCommand` reads it.
        assert_eq!(powershell_encoded("dir"), "ZABpAHIA");
    }

    #[test]
    fn the_linux_install_runs_the_package_manager_through_pkexec() {
        let on = |tools: &'static [&'static str]| {
            move |name: &str| {
                tools
                    .contains(&name)
                    .then(|| PathBuf::from(format!("/usr/bin/{name}")))
            }
        };
        let command = |package, tools| linux_command(package, on(tools));
        assert_eq!(
            command(Package::Deb, &["pkexec", "apt-get", "dpkg"]).unwrap(),
            [
                "/usr/bin/pkexec",
                "/usr/bin/apt-get",
                "install",
                "-y",
                "--allow-downgrades"
            ]
        );
        assert_eq!(
            command(Package::Deb, &["pkexec", "dpkg"]).unwrap(),
            ["/usr/bin/pkexec", "/usr/bin/dpkg", "-i"]
        );
        assert_eq!(
            command(Package::Rpm, &["pkexec", "dnf", "rpm"]).unwrap(),
            ["/usr/bin/pkexec", "/usr/bin/dnf", "install", "-y"]
        );
        assert_eq!(
            command(Package::Rpm, &["pkexec", "zypper", "rpm"]).unwrap(),
            [
                "/usr/bin/pkexec",
                "/usr/bin/zypper",
                "--non-interactive",
                "install",
                "--allow-unsigned-rpm"
            ]
        );
        assert_eq!(
            command(Package::Rpm, &["pkexec", "rpm"]).unwrap(),
            ["/usr/bin/pkexec", "/usr/bin/rpm", "-U"]
        );
        assert_eq!(
            command(Package::Arch, &["pkexec", "pacman"]).unwrap(),
            ["/usr/bin/pkexec", "/usr/bin/pacman", "-U", "--noconfirm"]
        );
        assert!(
            command(Package::Deb, &["apt-get"])
                .unwrap_err()
                .contains("pkexec")
        );
        assert!(
            command(Package::Arch, &["pkexec", "apt-get"])
                .unwrap_err()
                .contains("package manager")
        );

        assert_eq!(linux_outcome(Some(0), ""), Outcome::Done);
        assert_eq!(
            linux_outcome(
                Some(126),
                "Error executing command as another user: Request dismissed"
            ),
            Outcome::Cancelled
        );
        assert_eq!(
            linux_outcome(
                Some(127),
                "Error executing command as another user: Not authorized"
            ),
            Outcome::Cancelled
        );
        assert!(
            matches!(linux_outcome(Some(127), "Error executing command as another user: No authentication agent found."), Outcome::Failed(e) if e.contains("authentication agent"))
        );
        assert_eq!(
            linux_outcome(
                Some(100),
                "Reading package lists...\nE: Unable to locate package\nE: second\nE: third\n"
            ),
            Outcome::Failed("E: Unable to locate package\nE: second\nE: third".into())
        );
        assert_eq!(
            linux_outcome(None, ""),
            Outcome::Failed("the package manager failed".into())
        );
    }

    /// The live site: `cargo test -p bt-studio updater -- --ignored`, with `BT_UPDATE_URL` for
    /// another site (acc.breaktest.io by default here).
    #[test]
    #[ignore = "reads the live site"]
    fn the_site_says_its_latest_version() {
        let site = site_from(
            std::env::var("BT_UPDATE_URL")
                .ok()
                .or(Some("https://acc.breaktest.io".into())),
        );
        let text = fetch_text(&format!("{site}/version.txt"), 256).unwrap();
        let latest = text.lines().next().unwrap().trim();
        assert!(
            Version::parse(latest).is_some(),
            "{site}/version.txt: {text:?}"
        );
        eprintln!("{site}: {latest}");
    }
}
