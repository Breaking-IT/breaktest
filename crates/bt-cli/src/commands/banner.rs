//! The logo and summary `bt run` prints on standard error before the load starts.
use bt_engine::{Program, Shape};
use bt_plan::duration::format as duration;
use std::fmt::Write as _;
use std::time::Duration;

/// The logo, after the app icon: a tilted hammer above three rising bars, then the name on
/// their baseline.
const LOGO: [&str; 13] = [
    "            _",
    "          /' `-._",
    "         /       `-._",
    "        /            /",
    "       `-._         /     ___",
    "           `-._    /     |   |",
    "          //   `-./      |   |",
    "        //          ___  |   |",
    "      //           |   | |   |    ____                 _    _____         _",
    "    //        ___  |   | |   |   | __ ) _ __ ___  __ _| | _|_   _|__  ___| |_",
    "  //         |   | |   | |   |   |  _ \\| '__/ _ \\/ _` | |/ / | |/ _ \\/ __| __|",
    "             |   | |   | |   |   | |_) | | |  __/ (_| |   <  | |  __/\\__ \\ |_",
    "             |___| |___| |___|   |____/|_|  \\___|\\__,_|_|\\_\\ |_|\\___||___/\\__|",
];

/// The part of the logo each character of [`LOGO`] belongs to: `H` the hammer's head, `h` its
/// handle, `b` the bars, `w` the name.
const PARTS: [&str; 13] = [
    "            H",
    "          HH HHHH",
    "         H       HHHH",
    "        H            H",
    "       HHHH         H     bbb",
    "           HHHH    H     b   b",
    "          hh   HHHH      b   b",
    "        hh          bbb  b   b",
    "      hh           b   b b   b   wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
    "    hh        bbb  b   b b   b   wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
    "  hh         b   b b   b b   b   wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
    "             b   b b   b b   b   wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
    "             bbbbb bbbbb bbbbb   wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
];

/// The color of a part of the logo, as SGR parameters.
fn paint(part: u8) -> &'static str {
    match part {
        b'H' => "1;38;5;221",
        b'h' => "38;5;74",
        b'b' => "38;5;221",
        _ => "1",
    }
}

/// What the run is about to do.
pub(crate) struct Banner<'a> {
    pub program: &'a Program,
    pub test: &'a str,
    pub project: &'a std::path::Path,
    /// Where the results go, `none` for nowhere.
    pub output: String,
}

impl Banner<'_> {
    /// Prints it on standard error, in color when that is a terminal that wants color.
    pub fn print(&self) {
        let color = std::io::IsTerminal::is_terminal(&std::io::stderr())
            && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
            && std::env::var("TERM").as_deref() != Ok("dumb");
        eprint!("{}", self.render(color));
    }

    fn render(&self, color: bool) -> String {
        let mut out = String::from("\n");
        for (index, line) in LOGO.iter().enumerate() {
            let line = line.trim_end();
            if !color {
                let _ = writeln!(out, "{line}");
                continue;
            }
            // Runs of one color; spaces keep the color of the run they are in.
            let mut current = "";
            for (character, &part) in line.chars().zip(PARTS[index].as_bytes()) {
                let code = paint(part);
                if character != ' ' && code != current {
                    let _ = write!(out, "\x1b[0;{code}m");
                    current = code;
                }
                out.push(character);
            }
            let _ = writeln!(out, "\x1b[0m");
        }
        out.push_str("  https://breaktest.io  ·  Apache 2.0  ·  Built by Breaking IT\n");
        out.push('\n');
        fn field(out: &mut String, label: &str, value: &str) {
            let _ = writeln!(out, "{label:>12}: {value}");
        }
        let name = if self.program.name.is_empty() {
            self.project.display().to_string()
        } else {
            format!("{} ({})", self.program.name, self.project.display())
        };
        field(&mut out, "project", &name);
        let profile = self.program.profile.as_deref().unwrap_or("default");
        field(
            &mut out,
            "test",
            &format!("{}, profile {profile}", self.test),
        );
        field(&mut out, "output", &self.output);
        let Some(test) = self.program.tests.get(self.test) else {
            out.push('\n');
            return out;
        };
        let users: u32 = test.workloads.iter().map(users).sum();
        let users = match test.max_users {
            Some(max) => users.min(max),
            None => users,
        };
        let count = test.workloads.len();
        field(
            &mut out,
            "workloads",
            &format!(
                "{count} workload{}{}, {users} max users, {} max duration",
                if count == 1 { "" } else { "s" },
                if test.sequence && count > 1 {
                    " in sequence"
                } else {
                    ""
                },
                duration(test.duration),
            ),
        );
        for workload in &test.workloads {
            let flow = self.program.flows.get(&workload.flow);
            let mut line = format!("* {}", workload.name);
            if let Some(flow) = flow
                && flow.name != workload.name
                && flow.name != workload.flow
            {
                let _ = write!(line, " ({})", flow.name);
            }
            let _ = write!(line, ": {}", describe(workload));
            if let Some(max) = workload.max_users {
                let _ = write!(line, ", at most {max} users");
            }
            if flow.is_some_and(|f| f.browser) {
                line.push_str(", browser");
            }
            let _ = writeln!(out, "{:>14}{line}", "");
        }
        for (label, flows) in [("setup", &test.setup), ("teardown", &test.teardown)] {
            if !flows.is_empty() {
                let names = flows
                    .iter()
                    .map(|id| {
                        self.program
                            .flows
                            .get(id)
                            .map_or(id.as_str(), |f| f.name.as_str())
                    })
                    .collect::<Vec<_>>();
                field(&mut out, label, &names.join(", "));
            }
        }
        out.push('\n');
        out
    }
}

/// Record the selected test before splitting it across generators. Use the
/// original stage boundaries as compiled slots lose holds and single-user ramps.
pub(super) fn snapshot(
    plan: &bt_plan::model::Plan,
    test: &bt_plan::model::LoadTest,
    profile_override: Option<&str>,
    force_tls: bool,
    overrides: &bt_engine::Overrides,
) -> (bt_report::Scenario, &'static str) {
    use bt_plan::model::{Order, Rate, ShapedDelay, Stage};
    let profile = profile_override
        .or(test.profile.as_deref())
        .or_else(|| plan.default_profile());
    // Only selected entries and lifecycle flows contribute. A CLI profile
    // replaces entry profiles, and setup/teardown run under the test profile.
    let verify = |id: &str, entry: Option<&str>| {
        force_tls
            || plan
                .effective(profile_override.or(entry).or(profile), plan.flows.get(id))
                .http
                .verify_certificates
                == Some(true)
    };
    let mut policies = test
        .flows
        .iter()
        .map(|w| verify(&w.flow, w.profile.as_deref()))
        .chain(
            test.setup
                .iter()
                .chain(&test.teardown)
                .map(|id| verify(id, None)),
        );
    let policy = match policies.next() {
        Some(first) if policies.any(|v| v != first) => "mixed",
        Some(true) => "enabled",
        _ => "disabled",
    };
    let scenario = bt_report::Scenario {
        load_format: Some(1),
        profile: profile.map(str::to_owned),
        duration_seconds: overrides.duration.unwrap_or(test.duration.0).as_secs_f64(),
        max_users: test.max_users,
        sequence: test.order == Some(Order::Sequence),
        setup: test.setup.clone(),
        teardown: test.teardown.clone(),
        workloads: test
            .flows
            .iter()
            .map(|w| {
                let flow = plan.flows.get(&w.flow);
                let name = w
                    .name
                    .as_ref()
                    .or_else(|| flow?.name.as_ref())
                    .unwrap_or(&w.flow);
                let mut effective = w.clone();
                if overrides
                    .workload
                    .as_ref()
                    .is_none_or(|selected| selected == name)
                {
                    if w.is_open() {
                        if let Some(rate) = overrides.rate {
                            effective.stages = vec![Stage {
                                rate: Some(Rate::PerSecond(rate)),
                                ..Default::default()
                            }];
                        }
                    } else if let Some(stage) = overrides.closed_stage(&w.stages) {
                        effective.stages = vec![stage];
                    }
                }
                let pacing = w.pacing.as_ref().map(|p| match p.shape() {
                    ShapedDelay::Fixed(t) => duration(t.0),
                    ShapedDelay::Random(r) => {
                        format!("random {}–{}", duration(r.min.0), duration(r.max.0))
                    }
                    ShapedDelay::Gaussian(r) => {
                        format!("Gaussian {}–{}", duration(r.min.0), duration(r.max.0))
                    }
                });
                bt_report::Workload {
                    name: name.clone(),
                    flow: w.flow.clone(),
                    profile: profile_override
                        .or(w.profile.as_deref())
                        .or(profile)
                        .map(str::to_owned),
                    browser: flow.and_then(|f| f.browser).unwrap_or(false),
                    open: w.is_open(),
                    load: describe_schedule(&effective),
                    pacing,
                    max_users: w.max_users,
                    new_user_each_iteration: !w.is_open()
                        && w.new_user_each_iteration
                            .or_else(|| flow?.new_user_each_iteration)
                            .unwrap_or(true),
                }
            })
            .collect(),
    };
    (scenario, policy)
}

fn describe_schedule(w: &bt_plan::model::Workload) -> String {
    use bt_plan::model::{Arrivals, Rate};
    let rate = |r: &Rate| match r {
        Rate::Text(s) => s.clone(),
        Rate::PerSecond(n) => format!("{n}/s"),
    };
    let mut stages = Vec::new();
    for stage in &w.stages {
        let mut text = match stage.users {
            Some(1) => "1 user".to_owned(),
            Some(n) => format!("{n} users"),
            None => stage.rate.as_ref().map(rate).unwrap_or_default(),
        };
        if let Some(to) = &stage.ramp_to {
            let _ = write!(text, " to {}", rate(to));
        }
        for (label, time) in [("ramp", stage.ramp), ("hold", stage.hold)] {
            if let Some(d) = time.filter(|t| !t.0.is_zero()) {
                let _ = write!(text, ", {label} {}", duration(d.0));
            }
        }
        stages.push(text.trim_start_matches([',', ' ']).to_owned());
    }
    let mut text = if stages.is_empty() {
        "1 user".into()
    } else {
        stages.join(" → ")
    };
    if w.arrivals == Some(Arrivals::Random) {
        text.push_str(", random arrivals");
    }
    if let Some(n) = w.loops {
        let _ = write!(
            text,
            ", {n} iteration{} each",
            if n == 1 { "" } else { "s" }
        );
    }
    if let Some(d) = w.duration {
        let _ = write!(text, ", {} each", duration(d.0));
    }
    if let Some(n) = w.max_iterations {
        let _ = write!(text, ", max {n} iterations total");
    }
    text
}

/// Most users of a workload at once; an open workload counts its cap, if any.
fn users(workload: &bt_engine::Workload) -> u32 {
    match &workload.shape {
        Shape::Closed { users, .. } => bt_engine::peak(users),
        Shape::Open { .. } => workload.max_users.unwrap_or(0),
    }
}

/// A workload's load in a few words.
fn describe(w: &bt_engine::Workload) -> String {
    let shape = describe_shape(&w.shape);
    match w.max_iterations {
        Some(n) => format!("{shape}, max {n} iterations total"),
        None => shape,
    }
}

fn describe_shape(shape: &Shape) -> String {
    match shape {
        Shape::Closed {
            users,
            loops,
            user_duration,
            ..
        } => {
            let peak = bt_engine::peak(users);
            let mut text = format!("{peak} user{}", if peak == 1 { "" } else { "s" });
            let mut starts: Vec<Duration> = users.iter().map(|slot| slot.start).collect();
            starts.sort();
            let last = starts.last().copied().unwrap_or_default();
            // One ramp starts its users evenly, the first at once and the last one step before
            // its end; stages that hold or ramp down do not.
            let step = starts.get(1).copied().unwrap_or_default();
            let even = users.iter().all(|slot| slot.stop.is_none())
                && starts
                    .windows(2)
                    .all(|pair| (pair[1] - pair[0]).abs_diff(step) <= Duration::from_millis(1));
            if !last.is_zero() {
                let _ = if even {
                    let ramp = Duration::from_millis((last + step).as_millis() as u64);
                    write!(text, ", ramp-up {}", duration(ramp))
                } else {
                    write!(text, " at peak, staged over {}", duration(last))
                };
            }
            match loops {
                Some(1) => text.push_str(", 1 iteration each"),
                Some(n) => {
                    let _ = write!(text, ", {n} iterations each");
                }
                None => {}
            }
            if let Some(length) = user_duration {
                let _ = write!(text, ", {} each", duration(*length));
            }
            text
        }
        Shape::Open { rate, .. } => {
            let (peak, unit) = match rate.peak() {
                peak if peak < 1.0 => (peak * 60.0, "min"),
                peak => (peak, "s"),
            };
            let peak = format!("{peak:.2}");
            let peak = peak.trim_end_matches('0').trim_end_matches('.');
            format!("arrivals up to {peak}/{unit}")
        }
    }
}

/// Snapshot before the test starts. Only record a commit hash, never remote URLs,
/// author data, local paths, command arguments or configuration values.
pub(super) fn metadata(path: &std::path::Path, generators: usize) -> serde_json::Value {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
    };
    let git = (path.extension().is_none_or(|ext| ext != "btz"))
        .then(|| {
            std::process::Command::new("git")
                .current_dir(dir)
                .args(["rev-parse", "--verify", "HEAD"])
                .output()
                .ok()
        })
        .flatten()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit()));
    let memory = sysinfo::System::new().ok().map(|mut system| {
        system.refresh_memory();
        system.total_memory()
    });
    serde_json::json!({
        "version":bt_plan::VERSION, "os":std::env::consts::OS, "arch":std::env::consts::ARCH,
        "gitCommit":git, "generators":generators, "cpus":std::thread::available_parallelism().ok(),
        "memoryBytes":memory
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(Duration::from_secs(120)), "2m");
        assert_eq!(duration(Duration::from_secs(3723)), "1h2m3s");
        assert_eq!(duration(Duration::from_millis(250)), "250ms");
        assert_eq!(duration(Duration::ZERO), "0s");
    }

    #[test]
    fn logo_fits_eighty_columns_and_its_parts() {
        for (line, parts) in LOGO.iter().zip(PARTS) {
            assert!(line.is_ascii() && line.len() <= 80, "{line}");
            assert_eq!(line.len(), parts.len(), "{line}");
        }
    }
}
