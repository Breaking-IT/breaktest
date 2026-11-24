//! What an import is asked to do: the delay between transactions and the other options.

#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Delay {
    /// The recorded pause, spread by plus and minus this percentage.
    AsRecorded {
        percent: u32,
    },
    Fixed {
        ms: u64,
    },
    Random {
        min_ms: u64,
        max_ms: u64,
    },
    Gaussian {
        min_ms: u64,
        max_ms: u64,
    },
    None,
}

/// Names of the profile variables that hold the think time, for `Options::think_variables`.
/// The variables are durations with a unit (`5s`, `1500ms`), written in the plan's default
/// profile under `variables`; each pause is the template `"${name}"` of them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThinkVariables {
    /// With `Random` and `Gaussian`: the variable of the shortest pause.
    pub min: String,
    /// With `Random` and `Gaussian`: the variable of the longest pause.
    pub max: String,
    /// With `Fixed`: the variable of the pause.
    pub fixed: String,
}

impl Default for ThinkVariables {
    fn default() -> Self {
        ThinkVariables {
            min: "thinkMin".into(),
            max: "thinkMax".into(),
            fixed: "thinkTime".into(),
        }
    }
}

/// The think-time variable names a caller asked for: whether variables are on at all, and
/// the names given for the shortest, longest and fixed pause, each with how the caller calls
/// that option (`--think-min-var`, `thinkMinVar`) so an error names what was written. A name
/// the delay mode does not use is an error, not silently ignored: `fixed` uses only the fixed
/// name, `random` and `gaussian` only the shortest and longest. Giving any name turns
/// variables on. The names themselves are checked by [`check_think_variables`].
pub fn think_variable_names(
    delay: &Delay,
    on: bool,
    min: (Option<String>, &str),
    max: (Option<String>, &str),
    fixed: (Option<String>, &str),
) -> Result<Option<ThinkVariables>, String> {
    if !on && min.0.is_none() && max.0.is_none() && fixed.0.is_none() {
        return Ok(None);
    }
    let unused: Vec<&str> = match delay {
        Delay::Fixed { .. } => [&min, &max]
            .iter()
            .filter(|(v, _)| v.is_some())
            .map(|(_, flag)| *flag)
            .collect(),
        Delay::Random { .. } | Delay::Gaussian { .. } => [&fixed]
            .iter()
            .filter(|(v, _)| v.is_some())
            .map(|(_, flag)| *flag)
            .collect(),
        Delay::AsRecorded { .. } | Delay::None => Vec::new(),
    };
    if !unused.is_empty() {
        let (mode, uses) = match delay {
            Delay::Fixed { .. } => ("fixed", format!("`{}`", fixed.1)),
            Delay::Gaussian { .. } => ("gaussian", format!("`{}` and `{}`", min.1, max.1)),
            _ => ("random", format!("`{}` and `{}`", min.1, max.1)),
        };
        let names = unused
            .iter()
            .map(|f| format!("`{f}`"))
            .collect::<Vec<_>>()
            .join(" and ");
        let verb = if unused.len() == 1 { "does" } else { "do" };
        return Err(format!(
            "{names} {verb} not apply to the {mode} delay, which uses {uses}"
        ));
    }
    let defaults = ThinkVariables::default();
    Ok(Some(ThinkVariables {
        min: min.0.unwrap_or(defaults.min),
        max: max.0.unwrap_or(defaults.max),
        fixed: fixed.0.unwrap_or(defaults.fixed),
    }))
}

/// A duration as the plan writes it: whole seconds as `5s`, else milliseconds.
pub fn duration_text(ms: u64) -> String {
    if ms >= 1000 && ms.is_multiple_of(1000) {
        format!("{}s", ms / 1000)
    } else {
        format!("{ms}ms")
    }
}

/// Whether the think-time variable options can be used: the delay is `Fixed`, `Random` or
/// `Gaussian`, the names are variable names of the template language (and differ), and the
/// shortest pause is not longer than the longest. Nothing is checked when the option is off.
pub fn check_think_variables(options: &Options) -> Result<(), String> {
    let Some(names) = &options.think_variables else {
        return Ok(());
    };
    let valid = |name: &str, what: &str| {
        if bt_plan::template::is_name(name) {
            Ok(())
        } else {
            Err(format!(
                "`{name}` cannot be the {what} variable: start with a letter or _, then use letters, digits, _, - or ."
            ))
        }
    };
    match &options.delay {
        Delay::Fixed { .. } => valid(&names.fixed, "think time"),
        Delay::Random { min_ms, max_ms } | Delay::Gaussian { min_ms, max_ms } => {
            valid(&names.min, "minimum think time")?;
            valid(&names.max, "maximum think time")?;
            if names.min == names.max {
                return Err(format!(
                    "the minimum and maximum think time need different variables; both are `{}`",
                    names.min
                ));
            }
            if min_ms > max_ms {
                return Err(format!(
                    "the minimum think time ({}) is longer than the maximum ({})",
                    duration_text(*min_ms),
                    duration_text(*max_ms)
                ));
            }
            Ok(())
        }
        Delay::AsRecorded { .. } | Delay::None => Err(
            "think time variables only apply to the fixed, random and gaussian delay modes".into(),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Uploads {
    /// Write the uploaded files next to the plan and refer to them.
    SaveFiles,
    /// Refer to the file names only; the files are supplied separately.
    ReferenceOnly,
    /// Keep the recorded request body as it was sent.
    RecordedBody,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub name: String,
    /// Hosts to include; all when absent.
    pub hosts: Option<Vec<String>>,
    /// Origin whose requests become relative to the replay base URL.
    pub recorded_origin: Option<String>,
    /// Replay base URL. An empty string keeps absolute recorded URLs; omission enables automatic selection.
    pub base_url: Option<String>,
    /// Accept the recorded 4xx/5xx status of a request instead of failing on it.
    pub ignore_errors: bool,
    /// Add `-001`, `-002`… to request names.
    pub add_index: bool,
    /// A new transaction starts after this many seconds without requests.
    pub idle_seconds: u32,
    pub delay: Delay,
    /// Write the pause between transactions as profile variables instead of numbers: the
    /// pause refers to them and the profile defines them with the values of `delay`. Only
    /// for `Fixed`, `Random` and `Gaussian`; see `check_think_variables`.
    pub think_variables: Option<ThinkVariables>,
    pub uploads: Uploads,
    /// Which correlations to apply: rules by default, generic candidates when asked.
    pub correlation: crate::correlate::Choice,
    /// Keep the browser's `Sec-*` request headers; when off they are dropped (`Sec-WebSocket-*` always stays).
    #[serde(alias = "includeSecFetch")]
    pub include_sec_headers: bool,
    /// Replay matched OPTIONS exchanges as individual recorded requests.
    pub separate_preflights: bool,
    /// Give every request a readable `id` that names its recorded request and response.
    pub record_ids: bool,
    /// Request ids already in use where the import goes (the project or plan it is added to,
    /// read from its TypeScript); the new ids avoid them.
    pub used_ids: std::collections::BTreeSet<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            name: "Recorded".into(),
            hosts: None,
            recorded_origin: None,
            base_url: None,
            ignore_errors: true,
            add_index: false,
            idle_seconds: 4,
            delay: Delay::AsRecorded { percent: 50 },
            think_variables: None,
            uploads: Uploads::SaveFiles,
            correlation: Default::default(),
            include_sec_headers: true,
            separate_preflights: false,
            record_ids: true,
            used_ids: Default::default(),
        }
    }
}
