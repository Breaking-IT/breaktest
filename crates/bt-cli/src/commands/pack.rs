//! `bt pack`: a project and every file it reads in one archive (.btz).
use super::Format;
use crate::project;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Pack {
    /// The project folder or its breaktest.config.ts.
    #[arg(default_value = ".")]
    project: PathBuf,
    /// Where to write. Default: next to the project's breaktest.config.ts, with `.btz`.
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Also pack the project files matching this glob, relative to the project folder:
    /// `recorded/*` for the recordings, or files a flow builds the path of at run time.
    /// Repeat for more.
    #[arg(long = "include", value_name = "GLOB")]
    include: Vec<String>,
    /// Evaluate the configuration with this parameter file (JSON name/value mapping), so
    /// `env(...)` gives its values; the archive runs with them. `--param` on a run of the
    /// archive does not change them.
    #[arg(long, value_name = "FILE")]
    param_file: Option<PathBuf>,
    /// Pack files that look like private keys or certificates (a client certificate);
    /// a warning names each one. Secret values (`--secret`) are never packed.
    #[arg(long)]
    include_secrets: bool,
    /// Leave the data files (the CSV files the project reads) out of the archive. The
    /// archive lists them; a run reads each from beside the archive, at its path in the
    /// project folder (`data/users.csv` next to `shop.btz`).
    #[arg(long)]
    no_data: bool,
}

impl Pack {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            project,
            output,
            include,
            param_file,
            include_secrets,
            no_data,
        } = self;
        let options = bt_plan::pack::Options {
            output,
            include,
            param_file,
            include_secrets,
            exclude_data: no_data,
            engine: bt_plan::VERSION.into(),
        };
        let result = project::pack(&project, &options);
        if matches!(format, Format::Json) {
            let value = match &result {
                Ok(packed) => serde_json::to_value(packed),
                Err(refused) => serde_json::to_value(refused),
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&value.expect("json")).expect("json")
            );
        }
        match result {
            Ok(packed) => {
                if matches!(format, Format::Text) {
                    for warning in &packed.warnings {
                        eprintln!("warning: {warning}");
                    }
                    let kib = |bytes: u64| bytes.div_ceil(1024);
                    println!("{}", packed.output.display());
                    eprintln!(
                        "{} file(s), {} KiB packed into {} KiB",
                        packed.files.len(),
                        kib(packed.total_size),
                        kib(packed.archive_size)
                    );
                    if !packed.external.is_empty() {
                        eprintln!(
                            "data left out, read from beside the archive: {}",
                            packed.external.join(", ")
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(refused) => {
                if matches!(format, Format::Text) {
                    for warning in &refused.warnings {
                        eprintln!("warning: {warning}");
                    }
                    for error in &refused.errors {
                        eprintln!("error: {error}");
                    }
                    eprintln!("nothing was packed");
                }
                ExitCode::FAILURE
            }
        }
    }
}

#[derive(clap::Args)]
pub struct Unpack {
    /// The packed project (.btz).
    archive: PathBuf,
    /// The project folder to write. Default: a folder named after the archive, next to it
    /// (`shop.btz` → `shop/`).
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Unpack into a folder that is not empty: the archive's files replace the files of the
    /// same name; the folder's other files stay.
    #[arg(long)]
    replace: bool,
}

impl Unpack {
    pub fn run(self, format: Format) -> ExitCode {
        let folder = self
            .output
            .unwrap_or_else(|| bt_plan::unpack::default_folder(&self.archive));
        match bt_plan::unpack::unpack(&self.archive, &folder, self.replace) {
            Ok(unpacked) => {
                // An editor sees the `breaktest` declarations, as in a project made by `bt init`.
                let editor = bt_plan::editor_support::enable_for_plan(&unpacked.config);
                match format {
                    Format::Json => {
                        println!("{}", serde_json::to_string_pretty(&unpacked).expect("json"))
                    }
                    Format::Text => {
                        println!("{}", unpacked.config.display());
                        eprintln!(
                            "{} file(s) unpacked into {}",
                            unpacked.files.len(),
                            unpacked.folder.display()
                        );
                        if !unpacked.copied.is_empty() {
                            eprintln!(
                                "data the archive left out, copied from beside it: {}",
                                unpacked.copied.join(", ")
                            );
                        }
                        if !unpacked.missing.is_empty() {
                            eprintln!(
                                "data the archive left out; copy into the project folder before it runs: {}",
                                unpacked.missing.join(", ")
                            );
                        }
                    }
                }
                if let Err(error) = editor {
                    eprintln!("warning: editor support: {error}");
                }
                ExitCode::SUCCESS
            }
            Err(error) => super::failed(format!("error: {error}")),
        }
    }
}
