//! Where bt finds the Node and the Playwright package that run its browsers, where the
//! browsers are installed, and what is installed there.
//!
//! A packaged bt ships Node and the pinned playwright-core beside it ([`Runtime`]); a bt built
//! from source finds Node on `PATH` and downloads the package. The browsers are always
//! downloaded, by `bt browser install`, into a browser folder:
//!
//! ```text
//! ~/.bt/browser/                       the user's; BT_BROWSER_DIR, if set, instead of both
//! <machine-wide folder>/               `--system`, for all users (see `system_root`)
//!   playwright-1.65.1/package/         the pinned playwright-core, unless bt has one bundled
//!   playwright-1.65.1/installed.json   what `bt browser install` installed, and with which Node
//!   ms-playwright/                     the browsers (PLAYWRIGHT_BROWSERS_PATH)
//! ```
//!
//! A run looks in the user's folder first and then in the machine-wide one, for the package
//! and for each browser on its own: the first folder that has it is used. So a user who
//! installed only the headless shell still gets full Chromium for `--headed` from the
//! machine-wide folder.
use std::ffi::OsString;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The browsers bt uses, by Playwright's names: the headless shell for headless runs, full
/// Chromium for `--headed`.
pub(crate) const HEADLESS_SHELL: &str = "chromium-headless-shell";
pub(crate) const CHROMIUM: &str = "chromium";

/// What each browser takes on disk once installed, in MB (Playwright 1.65 on macOS, about
/// the same elsewhere): what `bt browser install` and Studio say before they download.
pub(crate) const BROWSER_MB: [(&str, u32); 2] = [(HEADLESS_SHELL, 210), (CHROMIUM, 380)];

pub(crate) fn browser_mb(name: &str) -> u32 {
    BROWSER_MB
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(0, |(_, mb)| *mb)
}

/// Overrides the machine-wide browser folder, for tests and for packagers who stage an
/// installation elsewhere. Not for everyday use: `BT_BROWSER_DIR` picks one folder for all.
pub(crate) const SYSTEM_DIR_VARIABLE: &str = "BT_SYSTEM_BROWSER_DIR";

/// The runtime a packaged bt ships beside itself: Node and the pinned playwright-core. The
/// installers build to this layout; it is found from the real path of the running `bt`, with
/// symlinks followed (`/usr/local/bin/bt` and `/usr/bin/bt` are links into the installation).
///
/// ```text
/// macOS    BreakTest Studio.app/Contents/MacOS/bt         (beside Studio's executable)
///          BreakTest Studio.app/Contents/Resources/runtime/
/// Windows  <install folder>\bt.exe                         (beside BreakTest Studio.exe)
///          <install folder>\runtime\
/// Linux    /usr/lib/breaktest/bt                           (/usr/bin/bt links to it)
///          /usr/lib/breaktest/runtime/
///
/// runtime/node/                the official Node distribution as unpacked: node/bin/node on
///                              macOS and Linux, node\node.exe on Windows
/// runtime/playwright-core/     the npm package's contents: package.json, cli.js,
///                              browsers.json at its top
/// ```
///
/// The rule behind it, the same everywhere: a `bt` in a folder `Contents/MacOS` uses
/// `Contents/Resources/runtime`, any other `bt` the `runtime` folder beside it. A bt built
/// from source has none, and finds Node on `PATH` and downloads the package as before.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Runtime {
    pub root: PathBuf,
    windows: bool,
}

impl Runtime {
    /// The runtime of the running bt.
    pub fn current() -> Option<Runtime> {
        Runtime::of(&std::env::current_exe().ok()?, cfg!(windows))
    }

    /// The runtime of the `bt` at `exe`, by the layout of Windows (`windows`) or of Unix.
    pub fn of(exe: &Path, windows: bool) -> Option<Runtime> {
        let exe = std::fs::canonicalize(exe).map_or_else(|_| exe.to_owned(), plain);
        let dir = exe.parent()?;
        let bundle = (dir.file_name()? == "MacOS")
            .then(|| dir.parent())
            .flatten()
            .filter(|contents| contents.file_name().is_some_and(|name| name == "Contents"));
        let root = match bundle {
            Some(contents) => contents.join("Resources").join("runtime"),
            None => dir.join("runtime"),
        };
        Some(Runtime { root, windows })
    }

    pub fn node(&self) -> PathBuf {
        let node = self.root.join("node");
        if self.windows {
            node.join("node.exe")
        } else {
            node.join("bin").join("node")
        }
    }

    pub fn package(&self) -> PathBuf {
        self.root.join("playwright-core")
    }
}

/// A canonical path as a program expects it. On Windows `canonicalize` gives a verbatim
/// path (`\\?\C:\…`, `\\?\UNC\server\share\…`), which bt passes on to Node as its own
/// executable, `cli.js` and the package folder: back to `C:\…` and `\\server\share\…`, the
/// form Node and Playwright resolve paths in. A verbatim path of another kind stays.
fn plain(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(text) = path.to_str()
        && let Some(rest) = text.strip_prefix(r"\\?\")
    {
        if let Some(share) = rest.strip_prefix(r"UNC\") {
            return PathBuf::from(format!(r"\\{share}"));
        }
        let drive = rest.as_bytes();
        if drive.len() >= 3 && drive[0].is_ascii_alphabetic() && &drive[1..3] == br":\" {
            return PathBuf::from(rest);
        }
    }
    path
}

/// A browser folder.
pub(crate) struct Layout {
    pub root: PathBuf,
}

impl Layout {
    /// `BT_BROWSER_DIR`, for tests and shared setups, or `~/.bt/browser`: where a plain
    /// `bt browser install` installs.
    pub fn new() -> Layout {
        let root = std::env::var_os("BT_BROWSER_DIR")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(user_root);
        Layout { root }
    }
    /// The machine-wide folder, where `bt browser install --system` installs.
    pub fn system() -> Layout {
        Layout {
            root: system_root(),
        }
    }
    pub fn version_dir(&self) -> PathBuf {
        self.root
            .join(format!("playwright-{}", bt_engine::PLAYWRIGHT))
    }
    pub fn package(&self) -> PathBuf {
        self.version_dir().join("package")
    }
    pub fn record(&self) -> PathBuf {
        self.version_dir().join("installed.json")
    }
    pub fn browsers(&self) -> PathBuf {
        self.root.join("ms-playwright")
    }
    /// Playwright's own folder name of a browser's revision, completed by its marker file.
    pub fn browser(&self, name: &str, revision: &str) -> PathBuf {
        self.browsers()
            .join(format!("{}-{revision}", name.replace('-', "_")))
    }
    pub fn has_browser(&self, name: &str, revision: &str) -> bool {
        self.browser(name, revision)
            .join("INSTALLATION_COMPLETE")
            .is_file()
    }
}

fn user_root() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".bt")
        .join("browser")
}

/// The machine-wide browser folder: [`SYSTEM_DIR_VARIABLE`] if set, else
/// `/Library/Application Support/BreakTest/browser` on macOS,
/// `%ProgramData%\BreakTest\browser` on Windows and `/opt/breaktest/browser` elsewhere.
pub(crate) fn system_root() -> PathBuf {
    if let Some(dir) = std::env::var_os(SYSTEM_DIR_VARIABLE).filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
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

/// Which browser folder something was found in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Folder {
    /// `BT_BROWSER_DIR`, the only one looked in when it is set.
    Variable,
    /// `~/.bt/browser`.
    User,
    /// The machine-wide folder.
    System,
}

impl Folder {
    pub fn name(self) -> &'static str {
        match self {
            Folder::Variable => "BT_BROWSER_DIR",
            Folder::User => "user",
            Folder::System => "system",
        }
    }
    /// As status shows it after a path.
    pub fn label(self) -> &'static str {
        match self {
            Folder::Variable => "BT_BROWSER_DIR",
            Folder::User => "your folder",
            Folder::System => "machine-wide",
        }
    }
}

/// The browser folders a run looks in, in order: `BT_BROWSER_DIR` alone when it is set,
/// else the user's and then the machine-wide one.
pub(crate) fn folders() -> Vec<(Folder, Layout)> {
    folders_from(
        std::env::var_os("BT_BROWSER_DIR"),
        user_root(),
        system_root(),
    )
}

fn folders_from(
    variable: Option<OsString>,
    user: PathBuf,
    system: PathBuf,
) -> Vec<(Folder, Layout)> {
    match variable.filter(|dir| !dir.is_empty()) {
        Some(dir) => vec![(Folder::Variable, Layout { root: dir.into() })],
        None => vec![
            (Folder::User, Layout { root: user }),
            (Folder::System, Layout { root: system }),
        ],
    }
}

/// Where the package in use came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// Shipped with bt ([`Runtime`]).
    Bundled,
    /// Downloaded into a browser folder.
    Folder(Folder),
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Bundled => "bundled",
            Source::Folder(folder) => folder.name(),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Source::Bundled => "bundled with bt",
            Source::Folder(folder) => folder.label(),
        }
    }
}

/// What a `playwright-core` folder says of itself.
#[derive(Default)]
struct PackageInfo {
    version: Option<String>,
    /// Its `engines.node`, such as `>=18`.
    node_required: Option<String>,
    /// The headless shell and full Chromium: name, revision and browser version.
    browsers: Vec<(&'static str, String, Option<String>)>,
}

impl PackageInfo {
    fn read(dir: &Path) -> PackageInfo {
        let json = |path: PathBuf| -> Option<serde_json::Value> {
            serde_json::from_slice(&std::fs::read(path).ok()?).ok()
        };
        let package = json(dir.join("package.json"));
        let listed = json(dir.join("browsers.json"));
        let browsers = [HEADLESS_SHELL, CHROMIUM]
            .into_iter()
            .filter_map(|name| {
                let entry = listed.as_ref()?["browsers"]
                    .as_array()?
                    .iter()
                    .find(|b| b["name"] == name)?;
                Some((
                    name,
                    entry["revision"].as_str()?.to_owned(),
                    entry["browserVersion"].as_str().map(str::to_owned),
                ))
            })
            .collect();
        let field = |pointer: &str| {
            package
                .as_ref()
                .and_then(|p| p.pointer(pointer)?.as_str())
                .map(str::to_owned)
        };
        PackageInfo {
            version: field("/version"),
            node_required: field("/engines/node"),
            browsers,
        }
    }

    fn pinned(&self) -> bool {
        self.version.as_deref() == Some(bt_engine::PLAYWRIGHT)
    }
}

/// One browser of the pinned Playwright, and where it is installed.
#[derive(Clone, Debug)]
pub(crate) struct Browser {
    pub name: &'static str,
    pub revision: String,
    pub version: Option<String>,
    /// Its folder: where it is installed, else where the first browser folder would have it.
    pub dir: PathBuf,
    pub installed: bool,
    /// The browser folder it is installed in.
    pub folder: Option<Folder>,
}

/// What is installed for browser flows, across the bundled runtime and the browser folders.
pub(crate) struct State {
    /// The browser folders looked in, in order.
    pub folders: Vec<(Folder, Layout)>,
    /// The package in use: the first of the bundled one and the folders' of the pinned
    /// version. Without one, the first folder's, which is missing or of another version.
    pub package_dir: PathBuf,
    /// Where `package_dir` came from; `None` when no package of the pinned version was found.
    pub package_source: Option<Source>,
    /// The version of `package_dir`, when it has one.
    pub package: Option<String>,
    /// A bundled package of another version, which is not used: what status says of it.
    pub ignored: Option<String>,
    /// The headless shell and full Chromium, as the package names them; empty without it.
    pub browsers: Vec<Browser>,
    /// The package's `engines.node`, such as `>=18`.
    pub node_required: Option<String>,
}

/// A Chromium supplied by the platform (for example Alpine's musl build).
pub(crate) fn chromium_executable() -> Option<PathBuf> {
    std::env::var_os("BT_CHROMIUM_EXECUTABLE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

impl State {
    /// What the running bt would use: its bundled runtime and the browser folders of its
    /// environment.
    pub fn find() -> State {
        State::read(Runtime::current().as_ref(), folders())
    }

    /// What is installed in one browser folder alone, with the bundled package if there is
    /// one: what `bt browser install` finds already there.
    pub fn only(folder: Folder, layout: Layout) -> State {
        State::read(Runtime::current().as_ref(), vec![(folder, layout)])
    }

    pub fn read(runtime: Option<&Runtime>, folders: Vec<(Folder, Layout)>) -> State {
        let bundled =
            runtime.map(|runtime| (runtime.package(), PackageInfo::read(&runtime.package())));
        let ignored = bundled
            .as_ref()
            .filter(|(_, info)| info.version.is_some() && !info.pinned())
            .map(|(dir, info)| {
                format!(
                    "the playwright-core bundled with bt ({}) is {}, not {}, and is not used",
                    dir.display(),
                    info.version.as_deref().unwrap_or_default(),
                    bt_engine::PLAYWRIGHT
                )
            });
        let candidates = bundled
            .into_iter()
            .map(|(dir, info)| (Source::Bundled, dir, info))
            .chain(folders.iter().map(|(folder, layout)| {
                (
                    Source::Folder(*folder),
                    layout.package(),
                    PackageInfo::read(&layout.package()),
                )
            }));
        let mut first = None;
        let mut found = None;
        for (source, dir, info) in candidates {
            if info.pinned() {
                found = Some((source, dir, info));
                break;
            }
            if first.is_none() && source != Source::Bundled {
                first = Some((dir, info));
            }
        }
        let (package_source, package_dir, info) = match found {
            Some((source, dir, info)) => (Some(source), dir, info),
            None => {
                let (dir, info) = first.unwrap_or_default();
                (None, dir, info)
            }
        };
        let browsers = info
            .browsers
            .iter()
            .map(|(name, revision, version)| {
                let at = folders
                    .iter()
                    .find(|(_, layout)| layout.has_browser(name, revision));
                Browser {
                    name,
                    revision: revision.clone(),
                    version: version.clone(),
                    dir: at
                        .or(folders.first())
                        .map(|(_, layout)| layout.browser(name, revision))
                        .unwrap_or_default(),
                    installed: at.is_some(),
                    folder: at.map(|(folder, _)| *folder),
                }
            })
            .collect();
        State {
            folders,
            package_dir,
            package_source,
            package: info.version,
            ignored,
            browsers,
            node_required: info.node_required,
        }
    }

    /// A package of the pinned version is there, bundled or in a browser folder.
    pub fn package_ok(&self) -> bool {
        self.package_source.is_some()
    }

    pub fn browser(&self, name: &str) -> Option<&Browser> {
        self.browsers.iter().find(|b| b.name == name)
    }

    fn layout(&self, folder: Folder) -> Option<&Layout> {
        self.folders
            .iter()
            .find(|(f, _)| *f == folder)
            .map(|(_, layout)| layout)
    }

    /// The browser folders, or what of them `part` names, as a message lists them.
    fn looked_in(&self, part: impl Fn(&Layout) -> PathBuf) -> String {
        self.folders
            .iter()
            .map(|(_, layout)| part(layout).display().to_string())
            .collect::<Vec<_>>()
            .join(" or ")
    }

    /// How to install: for oneself, and with a machine-wide folder also for all users.
    fn fix(&self, option: &str) -> String {
        if self.layout(Folder::System).is_none() {
            return format!("run `bt browser install{option}`");
        }
        let system = if cfg!(windows) {
            format!("`bt browser install --system{option}` as administrator")
        } else {
            format!("`sudo bt browser install --system{option}`")
        };
        format!("run `bt browser install{option}`, or {system} for all users of this machine")
    }

    /// What is missing for a headless run, or with `headed` for a headed one, each naming
    /// the fix.
    pub fn missing(&self, headed: bool) -> Option<String> {
        if !self.package_ok() {
            return Some(match &self.package {
                None => format!(
                    "the browser is not installed (looked in {}): {}",
                    self.looked_in(|layout| layout.root.clone()),
                    self.fix("")
                ),
                Some(other) => format!(
                    "{} holds playwright-core {other}, and bt needs {}: {}",
                    self.package_dir.display(),
                    bt_engine::PLAYWRIGHT,
                    self.fix("")
                ),
            });
        }
        if let Some(path) = chromium_executable() {
            return (!path.is_absolute() || !path.is_file()).then(|| {
                format!(
                    "BT_CHROMIUM_EXECUTABLE must name an absolute path to Chromium: {}",
                    path.display()
                )
            });
        }
        let missing = |name: &str| self.browser(name).is_none_or(|b| !b.installed);
        if missing(HEADLESS_SHELL) {
            return Some(format!(
                "Chromium's headless shell is not installed in {}: {}",
                self.looked_in(Layout::browsers),
                self.fix("")
            ));
        }
        if headed && missing(CHROMIUM) {
            return Some(format!(
                "--headed needs full Chromium, which is not installed in {}: {} without --headless-only",
                self.looked_in(Layout::browsers),
                self.fix("")
            ));
        }
        None
    }

    /// The `PLAYWRIGHT_BROWSERS_PATH` of a run: the folder of the browser it starts.
    pub fn browsers_path(&self, headed: bool) -> Option<PathBuf> {
        let folder = self
            .browser(if headed { CHROMIUM } else { HEADLESS_SHELL })?
            .folder?;
        self.layout(folder).map(Layout::browsers)
    }
}

/// Where the Node in use came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeSource {
    /// `BT_NODE`.
    Variable,
    /// Shipped with bt ([`Runtime::node`]).
    Bundled,
    Path,
}

impl NodeSource {
    pub fn name(self) -> &'static str {
        match self {
            NodeSource::Variable => "BT_NODE",
            NodeSource::Bundled => "bundled",
            NodeSource::Path => "PATH",
        }
    }
}

/// The Node that runs the launcher and Playwright's installer.
#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub path: PathBuf,
    /// As `node --version` prints it, such as `v22.22.3`.
    pub version: String,
    pub source: NodeSource,
}

/// `BT_NODE`, else the Node bundled with bt, else `node` on `PATH`, with its version.
pub(crate) fn node() -> Result<Node, String> {
    find_node(
        std::env::var_os("BT_NODE"),
        Runtime::current().map(|runtime| runtime.node()),
        std::env::var_os("PATH"),
    )
}

fn find_node(
    bt_node: Option<OsString>,
    bundled: Option<PathBuf>,
    path: Option<OsString>,
) -> Result<Node, String> {
    let (path, source) = match bt_node.filter(|value| !value.is_empty()) {
        Some(node) => {
            let node = PathBuf::from(node);
            if !node.is_file() {
                return Err(format!(
                    "BT_NODE is {}, which is not a file: set it to the Node executable",
                    node.display()
                ));
            }
            (node, NodeSource::Variable)
        }
        None => match bundled.filter(|node| executable(node)) {
            Some(node) => (node, NodeSource::Bundled),
            None => {
                let names: &[&str] = if cfg!(windows) {
                    &["node.exe", "node.cmd"]
                } else {
                    &["node"]
                };
                let node = path.iter()
                    .flat_map(std::env::split_paths)
                    .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
                    .find(|candidate| executable(candidate))
                    .ok_or(
                        "Node.js was not found on PATH: browser flows run Playwright on Node. Install Node, or set BT_NODE to its executable",
                    )?;
                (node, NodeSource::Path)
            }
        },
    };
    let output = std::process::Command::new(&path)
        .env_remove("BT_CLOUD_TOKEN")
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cannot run Node ({}): {e}", path.display()))?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || parse_version(&version).is_none() {
        return Err(format!(
            "{} --version did not print a Node version: set BT_NODE to the Node executable",
            path.display()
        ));
    }
    Ok(Node {
        path,
        version,
        source,
    })
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

/// `v22.1.0` or `18` to its numbers; missing parts are 0.
fn parse_version(text: &str) -> Option<[u64; 3]> {
    let text = text.trim().trim_start_matches('v');
    let mut parts = text.split('.');
    let mut numbers = [0u64; 3];
    for (i, slot) in numbers.iter_mut().enumerate() {
        match parts.next() {
            Some(part) => {
                let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
                if digits.is_empty() {
                    return None;
                }
                *slot = digits.parse().ok()?;
            }
            None if i > 0 => break,
            None => return None,
        }
    }
    Some(numbers)
}

impl Node {
    /// Whether it has `--use-system-ca`, which trusts the machine's certificates too: from
    /// 23.8, and 22.15 on the 22 line. An older Node does not start with it.
    pub fn has_system_ca(&self) -> bool {
        parse_version(&self.version).is_some_and(|[major, minor, _]| {
            major >= 24 || (major == 23 && minor >= 8) || (major == 22 && minor >= 15)
        })
    }

    /// Refuses a Node older than `required`, the package's `engines.node` (`>=18`, or a
    /// list such as `^18.12 || >=20`: the lowest version named counts).
    pub fn check(&self, required: Option<&str>) -> Result<(), String> {
        let Some(required) = required else {
            return Ok(());
        };
        let lowest = required
            .split("||")
            .filter_map(|range| {
                parse_version(range.trim().trim_start_matches(['>', '=', '^', '~']))
            })
            .min();
        let (Some(lowest), Some(found)) = (lowest, parse_version(&self.version)) else {
            return Ok(());
        };
        if found < lowest {
            return Err(format!(
                "Node {} ({}) is too old: Playwright {} needs Node {required}. Install a newer Node, or set BT_NODE to one",
                self.version,
                self.path.display(),
                bt_engine::PLAYWRIGHT
            ));
        }
        Ok(())
    }
}

/// What a run with a browser flow starts its browsers with, or what is missing.
pub(crate) fn launch(
    headed: bool,
    users_per_browser: u32,
) -> Result<bt_engine::BrowserLaunch, String> {
    let state = State::find();
    if let Some(missing) = state.missing(headed) {
        return Err(missing);
    }
    let node = node()?;
    node.check(state.node_required.as_deref())?;
    let mut launch = bt_engine::BrowserLaunch::new(node.path, &state.package_dir);
    launch.browsers = state.browsers_path(headed);
    launch.headed = headed;
    launch.users_per_browser = users_per_browser;
    Ok(launch)
}

/// Checks a download against an npm `integrity` value (`sha512-<base64>`).
pub(crate) fn verify(bytes: &[u8], integrity: &str) -> Result<(), String> {
    use base64::Engine;
    use sha2::Digest;
    let expected = integrity
        .strip_prefix("sha512-")
        .ok_or_else(|| format!("unsupported integrity {integrity}"))?;
    let actual = base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(bytes));
    if actual != expected {
        return Err(format!(
            "the download's checksum is sha512-{actual}, expected {integrity}: nothing was installed"
        ));
    }
    Ok(())
}

/// Unpacks an npm tarball (gzip, tar, every path under `package/`) into `into`, which then
/// holds the package's files. Regular files and folders only; a path that would leave `into`
/// is refused.
pub(crate) fn unpack(tgz: &[u8], into: &Path) -> Result<(), String> {
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(tgz)
        .read_to_end(&mut tar)
        .map_err(|e| format!("cannot unpack the package: {e}"))?;
    let fail = |what: String| format!("cannot unpack the package: {what}");
    let mut at = 0;
    let mut long_name: Option<String> = None;
    while at + 512 <= tar.len() {
        let header = &tar[at..at + 512];
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let field = |range: std::ops::Range<usize>| {
            let bytes = &header[range];
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..end]).into_owned()
        };
        let octal = |range: std::ops::Range<usize>| {
            u64::from_str_radix(field(range).trim(), 8).map_err(|_| fail("a damaged header".into()))
        };
        let size = octal(124..136)? as usize;
        let mode = octal(100..108).unwrap_or(0o644);
        let kind = header[156];
        let start = at + 512;
        let end = start
            .checked_add(size)
            .filter(|&end| end <= tar.len())
            .ok_or_else(|| fail("it is cut short".into()))?;
        at = start + size.div_ceil(512) * 512;
        let data = &tar[start..end];
        let name = match long_name.take() {
            Some(name) => name,
            None => {
                let (prefix, name) = (field(345..500), field(0..100));
                if prefix.is_empty() {
                    name
                } else {
                    format!("{prefix}/{name}")
                }
            }
        };
        match kind {
            // A pax header: its `path` names the next entry.
            b'x' => {
                long_name = String::from_utf8_lossy(data).lines().find_map(|record| {
                    let (_, entry) = record.split_once(' ')?;
                    entry.strip_prefix("path=").map(str::to_owned)
                });
                continue;
            }
            b'L' => {
                long_name = Some(
                    String::from_utf8_lossy(data)
                        .trim_end_matches('\0')
                        .to_owned(),
                );
                continue;
            }
            b'0' | 0 | b'5' => {}
            // Global pax headers, links and the rest: an npm package has none that matter.
            _ => continue,
        }
        let relative = Path::new(&name);
        let mut parts = relative.components();
        if parts.next() != Some(Component::Normal("package".as_ref())) {
            return Err(fail(format!("{name} is outside package/")));
        }
        let rest = parts.as_path();
        if rest
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(fail(format!("{name} leaves the package folder")));
        }
        let target = into.join(rest);
        let made = |e: std::io::Error| fail(format!("{}: {e}", target.display()));
        if kind == b'5' {
            std::fs::create_dir_all(&target).map_err(made)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(made)?;
        }
        std::fs::write(&target, data).map_err(made)?;
        #[cfg(unix)]
        if mode & 0o111 != 0 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
                .map_err(made)?;
        }
        #[cfg(not(unix))]
        let _ = mode;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bt-browser-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Canonical, as the runtime lookup sees paths (`/var` is `/private/var` on macOS), and
        // not verbatim on Windows: there `/` in the paths the tests join would not separate.
        plain(std::fs::canonicalize(dir).unwrap())
    }

    #[cfg(unix)]
    fn fake_node(dir: &Path, version: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let node = dir.join("node");
        bt_test_support::write_script(&node, &format!("#!/bin/sh\necho {version}\n"));
        node
    }

    /// A playwright-core folder of `version` whose browsers are of revision 1255.
    fn fake_package(dir: &Path, version: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            format!(r#"{{"version":"{version}","engines":{{"node":">=18"}}}}"#),
        )
        .unwrap();
        std::fs::write(
            dir.join("browsers.json"),
            r#"{"browsers":[{"name":"chromium","revision":"1255","browserVersion":"159.0"},{"name":"chromium-headless-shell","revision":"1255","browserVersion":"159.0"},{"name":"firefox","revision":"1"}]}"#,
        )
        .unwrap();
    }

    fn fake_browser(layout: &Layout, name: &str) {
        let dir = layout.browser(name, "1255");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("INSTALLATION_COMPLETE"), "").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn node_is_bt_node_or_on_path_and_must_be_new_enough() {
        let dir = dir("node");
        let bin = dir.join("bin");
        let old = fake_node(&bin, "v16.20.0");
        // On PATH, after a folder without one.
        let path = std::env::join_paths([dir.join("empty"), bin.clone()]).unwrap();
        let found = find_node(None, None, Some(path)).unwrap();
        assert_eq!(found.path, old);
        assert_eq!(found.version, "v16.20.0");
        assert_eq!(found.source, NodeSource::Path);
        let refused = found.check(Some(">=18")).unwrap_err();
        assert!(
            refused.contains("too old") && refused.contains(">=18"),
            "{refused}"
        );
        assert!(refused.contains("BT_NODE"), "{refused}");
        // BT_NODE wins over PATH.
        let new = fake_node(&dir.join("other"), "v22.1.0");
        let found = find_node(Some(new.clone().into()), None, Some(bin.into())).unwrap();
        assert_eq!(found.path, new);
        assert_eq!(found.source, NodeSource::Variable);
        found.check(Some(">=18")).unwrap();
        found.check(Some("^18.12 || >=20")).unwrap();
        found.check(None).unwrap();
        // Missing everywhere, or BT_NODE wrong.
        let missing = find_node(None, None, Some(dir.join("empty").into())).unwrap_err();
        assert!(
            missing.contains("not found on PATH") && missing.contains("BT_NODE"),
            "{missing}"
        );
        let wrong = find_node(Some(dir.join("nope").into()), None, None).unwrap_err();
        assert!(wrong.contains("BT_NODE"), "{wrong}");
        // Something that is not Node.
        let liar = fake_node(&dir, "hello");
        let refused = find_node(Some(liar.into()), None, None).unwrap_err();
        assert!(
            refused.contains("did not print a Node version"),
            "{refused}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_bundled_node_comes_before_path_and_after_bt_node() {
        let dir = dir("bundled-node");
        let on_path = fake_node(&dir.join("bin"), "v20.0.0");
        let path: OsString = dir.join("bin").into();
        let runtime = Runtime::of(&dir.join("app/bt"), false).unwrap();
        // No bundled Node yet: PATH's.
        let found = find_node(None, Some(runtime.node()), Some(path.clone())).unwrap();
        assert_eq!((found.path, found.source), (on_path, NodeSource::Path));
        let bundled = fake_node(&dir.join("app/runtime/node/bin"), "v24.11.1");
        assert_eq!(runtime.node(), bundled);
        let found = find_node(None, Some(runtime.node()), Some(path.clone())).unwrap();
        assert_eq!(
            (found.path, found.version.as_str(), found.source),
            (bundled.clone(), "v24.11.1", NodeSource::Bundled)
        );
        // Also with nothing on PATH.
        let found = find_node(Some("".into()), Some(runtime.node()), None).unwrap();
        assert_eq!(found.path, bundled);
        // BT_NODE still wins.
        let chosen = fake_node(&dir.join("chosen"), "v22.0.0");
        let found = find_node(
            Some(chosen.clone().into()),
            Some(runtime.node()),
            Some(path),
        )
        .unwrap();
        assert_eq!((found.path, found.source), (chosen, NodeSource::Variable));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_runtime_is_found_in_each_platforms_layout() {
        let dir = dir("runtime");
        // macOS: in the app bundle's resources.
        let app = dir.join("BreakTest Studio.app/Contents");
        let runtime = Runtime::of(&app.join("MacOS/bt"), false).unwrap();
        assert_eq!(runtime.root, app.join("Resources/runtime"));
        assert_eq!(runtime.node(), app.join("Resources/runtime/node/bin/node"));
        assert_eq!(
            runtime.package(),
            app.join("Resources/runtime/playwright-core")
        );
        // A folder named MacOS outside a bundle is an ordinary folder.
        let plain = Runtime::of(&dir.join("MacOS/bt"), false).unwrap();
        assert_eq!(plain.root, dir.join("MacOS/runtime"));
        // Windows: beside bt.exe, with Node's own layout.
        let windows = Runtime::of(&dir.join("BreakTest").join("bt.exe"), true).unwrap();
        assert_eq!(windows.root, dir.join("BreakTest").join("runtime"));
        assert_eq!(
            windows.node(),
            dir.join("BreakTest")
                .join("runtime")
                .join("node")
                .join("node.exe")
        );
        // Linux: beside the real bt.
        let linux = Runtime::of(&dir.join("usr/lib/breaktest/bt"), false).unwrap();
        assert_eq!(linux.root, dir.join("usr/lib/breaktest/runtime"));
        assert_eq!(
            linux.node(),
            dir.join("usr/lib/breaktest/runtime/node/bin/node")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_bt_finds_the_runtime_of_the_file_it_links_to() {
        let dir = dir("runtime-link");
        let link = |target: &Path, at: &Path| {
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(target, at).unwrap();
        };
        // Linux: /usr/bin/bt -> /usr/lib/breaktest/bt.
        let real = dir.join("usr/lib/breaktest/bt");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "").unwrap();
        link(&real, &dir.join("usr/bin/bt"));
        assert_eq!(
            Runtime::of(&dir.join("usr/bin/bt"), false).unwrap().root,
            dir.join("usr/lib/breaktest/runtime")
        );
        // macOS: /usr/local/bin/bt -> the app bundle's, through a relative link.
        let bundled = dir.join("Applications/BreakTest Studio.app/Contents/MacOS/bt");
        std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::fs::write(&bundled, "").unwrap();
        link(
            Path::new("../../../Applications/BreakTest Studio.app/Contents/MacOS/bt"),
            &dir.join("usr/local/bin/bt"),
        );
        assert_eq!(
            Runtime::of(&dir.join("usr/local/bin/bt"), false)
                .unwrap()
                .root,
            dir.join("Applications/BreakTest Studio.app/Contents/Resources/runtime")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_bundled_package_is_used_when_it_is_the_pinned_version() {
        let dir = dir("bundled-package");
        let runtime = Runtime::of(&dir.join("app/bt"), false).unwrap();
        let user = Layout {
            root: dir.join("user"),
        };
        let folders = || {
            vec![(
                Folder::User,
                Layout {
                    root: dir.join("user"),
                },
            )]
        };
        fake_package(&user.package(), bt_engine::PLAYWRIGHT);
        // No bundled package: the downloaded one.
        let state = State::read(Some(&runtime), folders());
        assert_eq!(state.package_source, Some(Source::Folder(Folder::User)));
        assert_eq!(state.package_dir, user.package());
        assert_eq!(state.ignored, None);
        // A bundled one of another version is ignored, and said so.
        fake_package(&runtime.package(), "1.57.0");
        let state = State::read(Some(&runtime), folders());
        assert_eq!(state.package_source, Some(Source::Folder(Folder::User)));
        let ignored = state.ignored.unwrap();
        assert!(
            ignored.contains("1.57.0") && ignored.contains("not used"),
            "{ignored}"
        );
        // Without a downloaded one, too: the fix is to install.
        std::fs::remove_dir_all(user.package()).unwrap();
        let state = State::read(Some(&runtime), folders());
        assert!(!state.package_ok());
        let missing = state.missing(false).unwrap();
        assert!(missing.contains("bt browser install"), "{missing}");
        // Of the pinned version, it is used before any folder's.
        fake_package(&runtime.package(), bt_engine::PLAYWRIGHT);
        fake_package(&user.package(), bt_engine::PLAYWRIGHT);
        let state = State::read(Some(&runtime), folders());
        assert_eq!(state.package_source, Some(Source::Bundled));
        assert_eq!(state.package_dir, runtime.package());
        assert_eq!(state.node_required.as_deref(), Some(">=18"));
        // Its browsers are still in the folders.
        let shell = state.missing(false).unwrap();
        assert!(shell.contains("headless shell"), "{shell}");
        fake_browser(&user, HEADLESS_SHELL);
        assert_eq!(State::read(Some(&runtime), folders()).missing(false), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn browser_folders_are_bt_browser_dir_alone_or_the_users_then_the_machines() {
        let only = folders_from(
            Some("/x".into()),
            "/home/u/.bt/browser".into(),
            "/opt/b".into(),
        );
        assert_eq!(only.len(), 1);
        assert_eq!(
            (only[0].0, only[0].1.root.as_path()),
            (Folder::Variable, Path::new("/x"))
        );
        let both = folders_from(
            Some("".into()),
            "/home/u/.bt/browser".into(),
            "/opt/b".into(),
        );
        let order: Vec<_> = both.iter().map(|(f, l)| (*f, l.root.clone())).collect();
        assert_eq!(
            order,
            [
                (Folder::User, PathBuf::from("/home/u/.bt/browser")),
                (Folder::System, PathBuf::from("/opt/b"))
            ]
        );
    }

    #[test]
    fn each_browser_comes_from_the_first_folder_that_has_it() {
        let dir = dir("folders");
        let (user, system) = (dir.join("user"), dir.join("system"));
        let folders = || folders_from(None, user.clone(), system.clone());
        let user_layout = Layout { root: user.clone() };
        let system_layout = Layout {
            root: system.clone(),
        };
        // Nothing anywhere: both folders and both ways to install are named.
        let missing = State::read(None, folders()).missing(false).unwrap();
        for part in [
            user.display().to_string(),
            system.display().to_string(),
            "`bt browser install`".into(),
            "--system".into(),
        ] {
            assert!(missing.contains(&part), "{part}: {missing}");
        }
        // The machine-wide install has both browsers and the package.
        fake_package(&system_layout.package(), bt_engine::PLAYWRIGHT);
        fake_browser(&system_layout, HEADLESS_SHELL);
        fake_browser(&system_layout, CHROMIUM);
        let state = State::read(None, folders());
        assert_eq!(state.package_source, Some(Source::Folder(Folder::System)));
        assert_eq!(state.missing(true), None);
        assert_eq!(state.browsers_path(false), Some(system_layout.browsers()));
        // The user installs the headless shell for themselves: headless runs use theirs,
        // headed runs still get full Chromium from the machine-wide folder.
        fake_package(&user_layout.package(), bt_engine::PLAYWRIGHT);
        fake_browser(&user_layout, HEADLESS_SHELL);
        let state = State::read(None, folders());
        assert_eq!(state.package_source, Some(Source::Folder(Folder::User)));
        assert_eq!(state.missing(true), None);
        assert_eq!(state.browsers_path(false), Some(user_layout.browsers()));
        assert_eq!(state.browsers_path(true), Some(system_layout.browsers()));
        let chromium = state.browser(CHROMIUM).unwrap();
        assert_eq!(chromium.folder, Some(Folder::System));
        assert_eq!(chromium.dir, system_layout.browser(CHROMIUM, "1255"));
        // Neither has full Chromium: headed is refused, naming both folders.
        std::fs::remove_dir_all(system_layout.browser(CHROMIUM, "1255")).unwrap();
        let state = State::read(None, folders());
        assert_eq!(state.missing(false), None);
        let headed = state.missing(true).unwrap();
        assert!(
            headed.contains("--headed needs full Chromium")
                && headed.contains(&user_layout.browsers().display().to_string())
                && headed.contains(&system_layout.browsers().display().to_string())
                && headed.contains("--headless-only"),
            "{headed}"
        );
        // BT_BROWSER_DIR alone is looked in: the machine-wide install does not count.
        let alone = State::read(
            None,
            folders_from(Some(dir.join("empty").into()), user, system),
        );
        let missing = alone.missing(false).unwrap();
        assert!(
            missing.contains("empty") && !missing.contains("--system"),
            "{missing}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn versions_parse_and_compare() {
        assert_eq!(parse_version("v22.22.3"), Some([22, 22, 3]));
        assert_eq!(parse_version("18"), Some([18, 0, 0]));
        assert_eq!(parse_version("18.12"), Some([18, 12, 0]));
        assert_eq!(parse_version("x"), None);
        let node = |version: &str| Node {
            path: "node".into(),
            version: version.into(),
            source: NodeSource::Path,
        };
        assert!(node("v18.0.0").check(Some(">=18")).is_ok());
        assert!(node("v17.9.1").check(Some(">=18")).is_err());
        assert!(node("v18.11.0").check(Some("^18.12 || >=20")).is_err());
    }

    #[test]
    fn system_ca_from_node_22_15_and_23_8() {
        let node = |version: &str| Node {
            path: "node".into(),
            version: version.into(),
            source: NodeSource::Path,
        };
        for has in ["v22.15.0", "v22.22.3", "v23.8.0", "v24.22.3", "v26.1.0"] {
            assert!(node(has).has_system_ca(), "{has}");
        }
        for lacks in ["v20.19.0", "v22.14.0", "v23.7.0", "x"] {
            assert!(!node(lacks).has_system_ca(), "{lacks}");
        }
    }

    /// A tar entry: header plus data, padded.
    fn entry(name: &str, kind: u8, data: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..107].copy_from_slice(b"0000755");
        header[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        header[156] = kind;
        header[257..262].copy_from_slice(b"ustar");
        let mut out = header.to_vec();
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
        out
    }

    fn tgz(entries: &[Vec<u8>]) -> Vec<u8> {
        use std::io::Write;
        let mut tar: Vec<u8> = entries.concat();
        tar.extend_from_slice(&[0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn a_package_unpacks_under_its_folder_and_nothing_leaves_it() {
        let dir = dir("unpack");
        let long = format!("package/lib/{}.js", "a".repeat(120));
        let mut pax = Vec::new();
        let record = format!("path={long}\n");
        let length = record.len() + 4;
        pax.extend_from_slice(format!("{length} {record}").as_bytes());
        let archive = tgz(&[
            entry("package/package.json", b'0', br#"{"version":"1.65.1"}"#),
            entry("package/lib", b'5', b""),
            entry("PaxHeader", b'x', &pax),
            entry("ignored-name", b'0', b"long"),
        ]);
        unpack(&archive, &dir.join("out")).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("out/package.json")).unwrap(),
            r#"{"version":"1.65.1"}"#
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("out").join(&long["package/".len()..])).unwrap(),
            "long"
        );
        for bad in ["package/../../evil", "/etc/evil", "other/file"] {
            let archive = tgz(&[entry(bad, b'0', b"x")]);
            let refused = unpack(&archive, &dir.join("bad")).unwrap_err();
            assert!(refused.contains("cannot unpack"), "{bad}: {refused}");
        }
        assert!(!dir.join("evil").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_download_must_match_its_integrity() {
        use base64::Engine;
        use sha2::Digest;
        let bytes = b"playwright-core";
        let good = format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(bytes))
        );
        verify(bytes, &good).unwrap();
        let refused = verify(b"tampered", &good).unwrap_err();
        assert!(refused.contains("nothing was installed"), "{refused}");
        assert!(verify(bytes, "sha1-abc").is_err());
        assert!(bt_engine::PLAYWRIGHT_INTEGRITY.starts_with("sha512-"));
        assert!(
            bt_engine::PLAYWRIGHT_TARBALL
                .ends_with(&format!("playwright-core-{}.tgz", bt_engine::PLAYWRIGHT))
        );
    }

    #[test]
    fn the_layout_reports_what_is_missing_with_its_fix() {
        let dir = dir("layout");
        let layout = Layout { root: dir.clone() };
        let read = |layout: &Layout| {
            State::read(
                None,
                vec![(
                    Folder::Variable,
                    Layout {
                        root: layout.root.clone(),
                    },
                )],
            )
        };
        assert_eq!(
            layout.package(),
            dir.join(format!("playwright-{}/package", bt_engine::PLAYWRIGHT))
        );
        let missing = read(&layout).missing(false).unwrap();
        assert!(
            missing.contains("not installed") && missing.contains("bt browser install"),
            "{missing}"
        );
        std::fs::create_dir_all(layout.package()).unwrap();
        std::fs::write(
            layout.package().join("package.json"),
            r#"{"version":"1.57.0"}"#,
        )
        .unwrap();
        let wrong = read(&layout).missing(false).unwrap();
        assert!(
            wrong.contains("1.57.0") && wrong.contains("bt browser install"),
            "{wrong}"
        );
        std::fs::write(
            layout.package().join("package.json"),
            format!(
                r#"{{"version":"{}","engines":{{"node":">=18"}}}}"#,
                bt_engine::PLAYWRIGHT
            ),
        )
        .unwrap();
        std::fs::write(
            layout.package().join("browsers.json"),
            r#"{"browsers":[{"name":"chromium","revision":"1255"},{"name":"chromium-headless-shell","revision":"1255","browserVersion":"159.0"},{"name":"firefox","revision":"1"}]}"#,
        )
        .unwrap();
        let state = read(&layout);
        assert_eq!(state.node_required.as_deref(), Some(">=18"));
        let shell = state.missing(false).unwrap();
        assert!(
            shell.contains("headless shell") && shell.contains("bt browser install"),
            "{shell}"
        );
        let marker = layout.browsers().join("chromium_headless_shell-1255");
        std::fs::create_dir_all(&marker).unwrap();
        std::fs::write(marker.join("INSTALLATION_COMPLETE"), "").unwrap();
        let state = read(&layout);
        assert_eq!(state.missing(false), None);
        let headed = state.missing(true).unwrap();
        assert!(
            headed.contains("--headed needs full Chromium") && headed.contains("--headless-only"),
            "{headed}"
        );
        let chromium = layout.browsers().join("chromium-1255");
        std::fs::create_dir_all(&chromium).unwrap();
        std::fs::write(chromium.join("INSTALLATION_COMPLETE"), "").unwrap();
        assert_eq!(read(&layout).missing(true), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
