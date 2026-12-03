//! Starting a project from the command line: `bt init` writes the starter project of Studio's
//! New Project command, with the editor declarations Studio adds to it.
use super::{Format, failed};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Init {
    /// The project folder: made when it is not there; the current folder when not given.
    folder: Option<PathBuf>,
    /// The project's name; by default the folder's name.
    #[arg(long)]
    name: Option<String>,
    /// Write into a folder that already holds files without asking.
    #[arg(long, short)]
    yes: bool,
}

impl Init {
    pub fn run(self, format: Format) -> ExitCode {
        let folder = self.folder.unwrap_or_else(|| PathBuf::from("."));
        let name = match self.name.or_else(|| folder_name(&folder)) {
            Some(name) => name.trim().to_owned(),
            None => {
                return failed(format!(
                    "Cannot name a project after {}; give one with --name.",
                    folder.display()
                ));
            }
        };
        if folder.join(bt_plan::typescript::MANIFEST).exists() {
            return failed(format!(
                "{} already holds a project ({}).",
                shown(&folder),
                bt_plan::typescript::MANIFEST
            ));
        }
        match occupied(&folder) {
            Ok(false) => {}
            Ok(true) if self.yes => {}
            Ok(true) => match confirm(&folder) {
                Ok(true) => {}
                Ok(false) => return failed("Nothing created."),
                Err(error) => return failed(error),
            },
            Err(error) => return failed(format!("Cannot read {}: {error}", shown(&folder))),
        }
        match bt_codegen::starter::init(&folder, &name) {
            Ok(manifest) => created(&manifest, &name, format),
            Err(error) => failed(error),
        }
    }
}

/// The last component of `folder` once resolved, so `.` names the current folder.
fn folder_name(folder: &Path) -> Option<String> {
    let absolute = std::path::absolute(folder).ok()?;
    let resolved = absolute.canonicalize().unwrap_or(absolute);
    resolved
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// Whether `folder` exists and holds anything besides the Finder's `.DS_Store`.
fn occupied(folder: &Path) -> std::io::Result<bool> {
    match std::fs::read_dir(folder) {
        Ok(entries) => {
            for entry in entries {
                if entry?.file_name() != ".DS_Store" {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Asks on the terminal whether to write into the non-empty `folder`. Without a terminal to
/// ask on, the answer is `--yes`.
fn confirm(folder: &Path) -> Result<bool, String> {
    let where_ = if folder == Path::new(".") {
        "The current folder".to_owned()
    } else {
        shown(folder)
    };
    if !std::io::stdin().is_terminal() {
        return Err(format!(
            "{where_} is not empty; pass --yes to create the project beside its files."
        ));
    }
    eprint!("{where_} is not empty. Create the project beside its files? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Adds the editor declarations and reports the new project. A declaration that cannot be
/// written leaves the project in place and is only noted: `bt init-types` tries again.
fn created(manifest: &Path, name: &str, format: Format) -> ExitCode {
    let folder = manifest.parent().unwrap_or(Path::new("."));
    let types = bt_plan::editor_support::enable(folder).map_err(|e| e.to_string());
    let flow = folder.join(bt_codegen::starter::FLOW_FILE);
    match format {
        Format::Json => println!(
            "{}",
            serde_json::json!({
                "project": folder,
                "name": name,
                "config": manifest,
                "flow": flow,
                "editorSupport": match &types {
                    Ok(status) => serde_json::json!({"status": status}),
                    Err(error) => serde_json::json!({"error": error}),
                },
            })
        ),
        Format::Text => {
            println!("created {}", shown(manifest));
            println!("created {}", shown(&flow));
            match &types {
                Ok(status) => println!("{status}"),
                Err(error) => eprintln!("editor support not added: {error} (try bt init-types)"),
            }
            let project = shell_word(folder);
            eprintln!(
                "\nNext: set baseUrl in {}, then\n  bt check {project}\n  bt validate {project}",
                shown(manifest)
            );
        }
    }
    ExitCode::SUCCESS
}

/// `path` for a message, without a leading `./`.
fn shown(path: &Path) -> String {
    match path.strip_prefix(".") {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
        _ => path.display().to_string(),
    }
}

/// `path` as one word for a shell: quoted when it holds a space or a shell character.
fn shell_word(path: &Path) -> String {
    let text = shown(path);
    if text.is_empty() {
        ".".into()
    } else if text
        .chars()
        .all(|c| c.is_alphanumeric() || "-_./\\:".contains(c))
    {
        text
    } else {
        format!("\"{}\"", text.replace('"', "\\\""))
    }
}
