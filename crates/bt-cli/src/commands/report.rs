//! Output selection is a CLI concern. Rendering a saved run is shared with Studio.
use std::{
    io::Write,
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Html,
    Json,
    Markdown,
}

#[derive(Debug, Clone)]
pub(super) struct Destination {
    kind: Kind,
    path: PathBuf,
}

impl FromStr for Destination {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        // Only consume known prefixes. In particular, keep Windows drive letters.
        let (kind, path) = match value.split_once(':') {
            Some(("markdown" | "md", p)) => (Kind::Markdown, p),
            Some(("json", p)) => (Kind::Json, p),
            Some(("html", p)) => (Kind::Html, p),
            _ => {
                let ext = Path::new(value)
                    .extension()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let kind = match ext.to_str() {
                    Some("html" | "htm") => Kind::Html,
                    Some("json") => Kind::Json,
                    Some("md" | "markdown") => Kind::Markdown,
                    _ => return Err("choose .html, .json or .md, or use FORMAT:FILE".into()),
                };
                (kind, value)
            }
        };
        if path.is_empty() || path == "-" {
            return Err("a report needs an output file".into());
        }
        Ok(Self {
            kind,
            path: path.into(),
        })
    }
}

fn portable(value: &str) -> Result<PathBuf, String> {
    let path = Path::new(value);
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("btresult"))
    {
        return Err("choose a file ending in .btresult".into());
    }
    Ok(path.to_owned())
}

#[derive(clap::Args, Default)]
pub(super) struct Outputs {
    #[arg(skip)]
    pub cloud_link: Option<String>,
    /// Write a standalone .html, .json or .md report after the run. Repeatable.
    /// Use FORMAT:FILE to override extension detection.
    #[arg(long="report", value_name="[FORMAT:]FILE", conflicts_with_all=["no_db","url"])]
    reports: Vec<Destination>,
    /// Append the Markdown summary to GitHub Actions' GITHUB_STEP_SUMMARY.
    #[arg(long, conflicts_with_all=["no_db","url"])]
    github_summary: bool,
    /// Export the saved run, including retained samples and errors, as a .btresult file.
    #[arg(long, value_name="FILE", value_parser=portable, conflicts_with_all=["no_db","url"])]
    export_result: Option<PathBuf>,
}

// A workflow can give the same destination as a relative path and as the
// absolute GITHUB_STEP_SUMMARY. Treat both spellings as the same file.
fn identity(path: &Path) -> PathBuf {
    path.canonicalize()
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_owned())
}

impl Outputs {
    pub fn requested(&self) -> bool {
        !self.reports.is_empty() || self.export_result.is_some() || self.github_summary
    }

    pub fn prepare(&mut self, reserved: Option<&Path>) -> Result<(), String> {
        if self.github_summary {
            let path = github_path().ok_or("--github-summary needs GITHUB_STEP_SUMMARY")?;
            self.reports.push(Destination {
                kind: Kind::Markdown,
                path,
            });
        }
        let mut seen: std::collections::HashSet<_> = reserved.map(identity).into_iter().collect();
        for path in self
            .reports
            .iter()
            .map(|d| &d.path)
            .chain(&self.export_result)
        {
            if !seen.insert(identity(path)) {
                return Err(format!("choose distinct output files: {}", path.display()));
            }
        }
        Ok(())
    }

    pub fn reports(reports: Vec<Destination>) -> Self {
        Self {
            reports,
            ..Self::default()
        }
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.reports.iter().map(|d| d.path.as_path())
    }

    pub fn compare(&self, root: &Path, id: &str, b: &bt_report::Report) -> Result<(), String> {
        for dest in &self.reports {
            if dest.kind != Kind::Html {
                return Err("--compare requires HTML output".into());
            }
            bt_report::check_destination(root, &dest.path)?;
        }
        let text = bt_report::comparison_html(&bt_report::load(root, id)?, b, None)?;
        for path in self.paths() {
            bt_report::write_file(path, &text)?;
        }
        Ok(())
    }

    // Try all destinations independently, especially the CI summary after a failed export.
    pub fn write(&self, root: &Path, id: &str) -> Result<(), String> {
        let mut errors = Vec::new();
        if let Some(path) = &self.export_result {
            let result = bt_report::check_destination(root, path)
                .and_then(|_| bt_results::export(root, id, path).map_err(String::from));
            if let Err(e) = result {
                errors.push(format!("cannot export {}: {e}", path.display()))
            }
        }
        if !self.reports.is_empty() {
            match bt_report::load(root, id) {
                Ok(report) => {
                    for dest in &self.reports {
                        if let Err(e) = dest.write(root, &report, self.cloud_link.as_deref()) {
                            errors
                                .push(format!("cannot write report {}: {e}", dest.path.display()));
                        }
                    }
                }
                Err(e) => errors.push(format!("cannot load {id} for reporting: {e}")),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }
}

fn github_path() -> Option<PathBuf> {
    std::env::var_os("GITHUB_STEP_SUMMARY")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

impl Destination {
    fn write(
        &self,
        root: &Path,
        report: &bt_report::Report,
        cloud_link: Option<&str>,
    ) -> Result<(), String> {
        bt_report::check_destination(root, &self.path)?;
        let text = match self.kind {
            Kind::Html => bt_report::html(report, None),
            Kind::Json => bt_report::json(report),
            Kind::Markdown => bt_report::markdown(report),
        }?;
        if github_path().is_some_and(|p| identity(&p) == identity(&self.path)) {
            if self.kind != Kind::Markdown {
                return Err("GITHUB_STEP_SUMMARY requires Markdown".into());
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
                .map_err(|e| e.to_string())?;
            if let Some(link) = cloud_link {
                writeln!(file, "\n[View results in BreakTest Cloud](<{link}>)")
                    .map_err(|e| e.to_string())?;
            }
            writeln!(file, "\n{text}").map_err(|e| e.to_string())
        } else {
            bt_report::write_file(&self.path, &text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_windows_paths_and_explicit_formats() {
        let file = r"C:\reports\run.HTML";
        let d: Destination = file.parse().unwrap();
        assert_eq!(d.kind, Kind::Html);
        assert_eq!(d.path, Path::new(file));
        assert_eq!(
            "markdown:summary".parse::<Destination>().unwrap().kind,
            Kind::Markdown
        );
        for bad in ["results.xml", "html:", "summary", "json:-"] {
            assert!(bad.parse::<Destination>().is_err());
        }
    }
}
