use super::*;
use crate::commands::network;
use bt_plan::{
    archive::{self, Archive},
    model::{LoadTest, Rate},
};
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize, Clone)]
pub(super) struct Target {
    pub id: String,
    pub weight: f64,
    #[serde(default)]
    pub location: String,
    #[serde(default, rename = "sourceIps")]
    pub source_ips: Vec<std::net::IpAddr>,
}
pub(super) struct Assignment {
    pub target: Target,
    pub steps: HashMap<String, usize>,
    pub packet: Packet,
}
pub(super) struct Plan {
    pub assignments: Vec<Assignment>,
    pub stages: Vec<String>,
    pub original: Value,
    /// The folder of the test, for the run's record.
    pub folder: Option<String>,
    pub scenario: Value,
    pub verify_tls: &'static str,
    pub http: bt_plan::model::HttpSettings,
    pub preview: Vec<Value>,
}
fn package(path: &Path, request: &Value) -> Result<Archive> {
    if archive::is_archive(path) {
        return Ok(Archive::open(path)?);
    }
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("test.btz");
    // Inspection and allocation previews use Studio's unsaved source files.
    // A real start always packages the project saved by Studio.
    let buffers = if matches!(request["type"].as_str(), Some("inspect" | "preview")) {
        request
            .get("buffers")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or_default()
    } else {
        bt_plan::Buffers::new()
    };
    let mut param_file = None;
    if request["params"].as_object().is_some_and(|p| !p.is_empty()) {
        let file = temp.path().join("params.json");
        std::fs::write(&file, serde_json::to_vec(&request["params"])?)?;
        param_file = Some(file);
    }
    crate::project::pack_with_buffers(
        path,
        &bt_plan::pack::Options {
            engine: bt_plan::VERSION.into(),
            output: Some(output.clone()),
            param_file,
            ..Default::default()
        },
        buffers,
    )
    .map_err(|e| e.errors.join("\n"))?;
    Ok(Archive::open(&output)?)
}
fn selected(p: &Archive, name: &str) -> Result<(Value, LoadTest)> {
    if !p.manifest.external.is_empty() {
        return Err("Repack with data files included".into());
    }
    let v: Value = serde_json::from_slice(p.get(&p.manifest.entry).ok_or("Missing plan")?)?;
    let entry = v["tests"]
        .get(name)
        .filter(|v| !v.is_null())
        .ok_or_else(|| {
            format!("Test “{name}” was not found. Check the selected test and refresh assignments.")
        })?;
    let test = serde_json::from_value(entry.clone())
        .map_err(|e| format!("Cannot load test {name}: {e}"))?;
    Ok((v, test))
}
pub(super) fn inspect(request: &Value) -> Result<Value> {
    let path = Path::new(request["path"].as_str().ok_or("Missing path")?);
    let test = request["test"].as_str().ok_or("Missing test")?;
    let p = package(path, request)?;
    let (v, t) = selected(&p, test)?;
    let describe = |key: String, id: &str, label: Option<&str>| {
        let flow = &v["flows"][id];
        let name = label.or_else(|| flow["name"].as_str()).unwrap_or(id);
        json!({"key":key,"flow":id,"name":name,"browser":flow["browser"]==true})
    };
    let mut flows = Vec::new();
    for (i, id) in t.setup.iter().enumerate() {
        flows.push(describe(format!("setup:{i}"), id, None))
    }
    for (i, w) in t.flows.iter().enumerate() {
        flows.push(describe(format!("flows:{i}"), &w.flow, w.name.as_deref()))
    }
    for (i, id) in t.teardown.iter().enumerate() {
        flows.push(describe(format!("teardown:{i}"), id, None))
    }
    let files = p
        .files()
        .filter(|s| s.to_ascii_lowercase().ends_with(".csv"))
        .collect::<Vec<_>>();
    Ok(
        json!({"type":"plan","path":path,"test":test,"flows":flows,"files":files,"durationSeconds":t.duration.0.as_secs_f64()}),
    )
}
/// Largest remainder with a stable tie break in configured order.
fn shares(total: usize, weights: &[f64]) -> Vec<usize> {
    let sum: f64 = weights.iter().sum();
    let exact: Vec<_> = weights.iter().map(|w| total as f64 * (w / sum)).collect();
    let mut out: Vec<_> = exact.iter().map(|n| *n as usize).collect();
    let mut order: Vec<_> = (0..weights.len()).collect();
    order.sort_by(|&a, &b| exact[b].fract().total_cmp(&exact[a].fract()));
    for i in order.into_iter().take(total - out.iter().sum::<usize>()) {
        out[i] += 1
    }
    out
}
fn split_csv(options: &Value) -> bool {
    options["split"].as_bool().unwrap_or(true)
}

fn csv_parts(
    data: &[u8],
    options: &Value,
    weights: &[f64],
    format: Option<&bt_plan::model::Csv>,
) -> Result<Vec<Vec<u8>>> {
    let split = split_csv(options);
    let shuffle = options["shuffle"] == true;
    if !split && !shuffle {
        return Ok(vec![data.to_owned(); weights.len()]);
    }
    let delimiter = format.and_then(|c| c.delimiter.as_deref()).unwrap_or(",");
    if delimiter.len() != 1 {
        return Err("CSV delimiter must be one byte".into());
    }
    let delimiter = delimiter.as_bytes()[0];
    let quoted = format.and_then(|c| c.quoted).unwrap_or(true);
    let has_header = format.is_none_or(|c| c.header.unwrap_or(c.variables.is_empty()));
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .quoting(quoted)
        .has_headers(has_header)
        .flexible(true)
        .from_reader(data);
    let header = reader.byte_headers()?.clone();
    let mut rows = reader
        .byte_records()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if shuffle {
        fastrand::shuffle(&mut rows)
    }
    let counts = shares(rows.len(), weights);
    let mut start = 0;
    counts
        .into_iter()
        .map(|count| {
            let mut w = csv::WriterBuilder::new()
                .delimiter(delimiter)
                .quote_style(if quoted {
                    csv::QuoteStyle::Necessary
                } else {
                    csv::QuoteStyle::Never
                })
                .flexible(true)
                .from_writer(Vec::new());
            if has_header {
                w.write_byte_record(&header)?;
            }
            let part = if split {
                let from = start;
                start += count;
                &rows[from..start]
            } else {
                &rows
            };
            for r in part {
                w.write_byte_record(r)?;
            }
            Ok(w.into_inner()?)
        })
        .collect()
}
fn describe_load(w: &bt_plan::model::Workload) -> String {
    let stages = describe_stages(w);
    match w.max_iterations {
        Some(n) => format!("{stages}, max {n} iterations total"),
        None => stages,
    }
}
fn describe_stages(w: &bt_plan::model::Workload) -> String {
    if w.stages.is_empty() {
        return "1 user".to_string();
    }
    w.stages
        .iter()
        .map(|stage| {
            if let Some(n) = stage.users {
                return if n == 1 {
                    "1 user".to_string()
                } else {
                    format!("{n} users")
                };
            }
            let rate = |r: &Rate| format!("{:.3}/s", r.per_second().unwrap_or_default());
            let start = stage.rate.as_ref().map(rate).unwrap_or_default();
            match &stage.ramp_to {
                Some(r) => format!("{start} to {}", rate(r)),
                None => start,
            }
        })
        .collect::<Vec<_>>()
        .join(" → ")
}
fn apply_run_options(value: &Value, t: &mut LoadTest, request: &Value) -> Result<()> {
    if let Some(profile) = request["profile"].as_str() {
        if value["profiles"].get(profile).is_none() {
            return Err(format!("Unknown profile {profile}").into());
        }
        t.profile = Some(profile.into());
        for w in &mut t.flows {
            w.profile = None
        }
    }
    // Apply CLI overrides before dividing the global schedule among workers.
    if request["load"].is_object() {
        let load = &request["load"];
        if !load["duration"].is_null() {
            t.duration = serde_json::from_value(load["duration"].clone())?
        }
        let overrides = bt_engine::Overrides {
            users: serde_json::from_value(load["users"].clone())?,
            ramp_up: serde_json::from_value::<Option<bt_plan::duration::Dur>>(
                load["ramp"].clone(),
            )?
            .map(|d| d.0),
            ..Default::default()
        };
        let mut closed = false;
        let mut open = false;
        for w in &mut t.flows {
            let label = w
                .name
                .as_deref()
                .or_else(|| value["flows"][&w.flow]["name"].as_str())
                .unwrap_or(&w.flow);
            if load["workload"].as_str().is_some_and(|name| name != label) {
                continue;
            }
            if w.is_open() {
                open = true;
                if let Some(rate) = load["rate"].as_f64() {
                    w.stages = vec![bt_plan::model::Stage {
                        rate: Some(Rate::PerSecond(rate)),
                        ..Default::default()
                    }]
                }
            } else {
                closed = true;
                if let Some(stage) = overrides.closed_stage(&w.stages) {
                    w.stages = vec![stage];
                }
            }
        }
        if !closed && !open {
            return Err("No matching workload".into());
        }
        if !closed && (!load["users"].is_null() || !load["ramp"].is_null()) {
            return Err("--users and --ramp-up require a closed workload".into());
        }
        if !open && !load["rate"].is_null() {
            return Err("--rate requires an open workload".into());
        }
    }
    Ok(())
}

fn check_capabilities(id: &str, peer: &Value, request: &Value) -> Result<()> {
    for (field, capability) in [
        ("params", "runtimeParameters"),
        ("workerOptions", "workerOptions"),
    ] {
        if request[field]
            .as_object()
            .is_some_and(|values| !values.is_empty())
            && peer["capabilities"][capability] != true
        {
            return Err(format!("Generator {id} lacks {capability} support. Upgrade its bt binary before running this test.").into());
        }
    }
    Ok(())
}

/// Refuse an older generator before the run. It would reject the setting itself, or leave the
/// thresholds without a verdict after the whole load has run.
fn check_test(id: &str, peer: &Value, test: &LoadTest) -> Result<()> {
    for (needed, capability) in [
        (!test.thresholds.is_empty(), "successfulTimings"),
        (
            test.flows.iter().any(|w| w.max_iterations.is_some()),
            "maxIterations",
        ),
    ] {
        if needed && peer["capabilities"][capability] != true {
            return Err(format!("Generator {id} lacks {capability} support. Upgrade its bt binary before running this test.").into());
        }
    }
    Ok(())
}

pub(super) fn build(
    request: &Value,
    peers: &HashMap<String, Value>,
    phase: impl Fn(&str),
) -> Result<Plan> {
    let path = Path::new(request["path"].as_str().ok_or("Missing project")?);
    let name = request["test"].as_str().ok_or("Missing test")?;
    phase("scripts");
    let p = package(path, request)?;
    let (mut value, mut t) = selected(&p, name)?;
    let configured_duration = t.duration;
    apply_run_options(&value, &mut t, request)?;
    // Other tests can use settings that a generator's older bt would refuse.
    if let Some(tests) = value["tests"].as_object_mut() {
        tests.retain(|id, _| id == name);
    }
    // Folders only organize a project, and a generator from before them refuses the setting.
    let folder = t.folder.take();
    for profile in value["profiles"]
        .as_object_mut()
        .into_iter()
        .flat_map(|profiles| profiles.values_mut())
    {
        if let Some(settings) = profile.as_object_mut() {
            settings.remove("folder");
        }
    }
    let warmup = t.threshold_warmup.filter(|_| !t.thresholds.is_empty());
    // A runtime override can shorten the load below the warm-up. Like a local
    // run, validate the original duration and apply --duration after compilation.
    let covered = warmup.filter(|w| *w >= t.duration && configured_duration > *w);
    let mut targets: Vec<Target> = serde_json::from_value(request["targets"].clone())?;
    let strict = request["strictSourceIps"] == true;
    if strict && targets.iter().all(|t| t.source_ips.is_empty()) {
        return Err("--strict-source-ips requires sourceIps on at least one generator".into());
    }
    let mut ids = HashSet::new();
    for target in &mut targets {
        if !ids.insert(&target.id) || !target.weight.is_finite() || target.weight <= 0. {
            return Err("Select distinct generators with positive weights".into());
        }
        let peer = peers
            .get(&target.id)
            .ok_or_else(|| format!("{} is offline", target.id))?;
        if !target.source_ips.is_empty() {
            let interfaces = serde_json::from_value(peer["interfaces"].clone()).map_err(|_| {
                format!(
                    "{} did not report interfaces. Update the generator and reconnect.",
                    target.id
                )
            })?;
            let supports_strict = peer["capabilities"]["strictSourceIps"] == true;
            if strict && !supports_strict {
                return Err(format!(
                    "{} cannot enforce --strict-source-ips. Update the generator.",
                    target.id
                )
                .into());
            }
            // Fail before reserving any workers. New workers repeat this check against
            // their live interfaces and report the effective selection at startup.
            let selection = network::select(&target.source_ips, &interfaces);
            if let Err(message) = selection.check(strict) {
                let mut event = selection.event(strict);
                event["generator"] = json!(target.id);
                controller::emit(event);
                return Err(format!("{}: {message}", target.id).into());
            }
            if !supports_strict {
                target.source_ips = selection.accepted;
            }
        }
        if peer["busy"] == true {
            return Err(format!("{} is busy", target.id).into());
        }
        if covered.is_some() && peer["capabilities"]["durationOverride"] != true {
            return Err(format!("Generator {} cannot apply --duration after validation. Upgrade its bt binary before running this test.", target.id).into());
        }
        check_test(&target.id, peer, &t)?;
        if warmup.is_some() && peer["capabilities"]["thresholdWarmup"] != true {
            return Err(format!("Generator {} lacks thresholdWarmup support. Upgrade its bt binary before running this test.", target.id).into());
        }
    }
    if targets.is_empty() || !targets.iter().map(|t| t.weight).sum::<f64>().is_finite() {
        return Err("Select generators with valid weights".into());
    }
    let choose = |key: &str, id: &str, lifecycle: bool| -> Result<Vec<usize>> {
        let browser = value["flows"][id]["browser"] == true;
        let explicit = request["assign"][key].as_array();
        let mut indices = Vec::new();
        for (i, target) in targets.iter().enumerate() {
            if explicit.is_some_and(|v| !v.iter().any(|a| a == &target.id)) {
                continue;
            }
            let peer = &peers[&target.id];
            let has_browser = peer["capabilities"]["browser"]
                .as_bool()
                .unwrap_or(peer["browser"] == true);
            if browser && !has_browser {
                if explicit.is_some() {
                    return Err(format!("{} needs browser support for {id}", target.id).into());
                }
                continue;
            }
            indices.push(i)
        }
        if indices.is_empty() || explicit.is_some_and(|v| v.len() != indices.len()) {
            return Err(format!("Check generator selection for {key} ({id})").into());
        }
        if lifecycle && explicit.is_none() {
            indices.truncate(1)
        }
        Ok(indices)
    };
    let mut parts = vec![t.clone(); targets.len()];
    let mut maps = vec![HashMap::new(); targets.len()];
    let mut stages = Vec::new();
    let mut preview = Vec::new();
    for part in &mut parts {
        part.setup.clear();
        part.teardown.clear();
        part.flows.clear();
        part.thresholds.clear();
        part.threshold_warmup = warmup;
        if covered.is_some() {
            part.duration = configured_duration;
        }
    }
    for (i, id) in t.setup.iter().enumerate() {
        let key = format!("setup:{i}");
        for j in choose(&key, id, true)? {
            maps[j].insert(format!("setup:{}", parts[j].setup.len()), stages.len());
            preview.push(json!({"label":format!("{key} · {id}"),"id":targets[j].id,"load":"once"}));
            parts[j].setup.push(id.clone())
        }
        stages.push(key);
    }
    let sequence = t.order == Some(bt_plan::model::Order::Sequence);
    for (i, flow) in t.flows.iter().enumerate() {
        let key = format!("flows:{i}");
        let selected = choose(&key, &flow.flow, false)?;
        let weights: Vec<_> = selected.iter().map(|&j| targets[j].weight).collect();
        let caps = flow.max_users.map(|n| shares(n as usize, &weights));
        let effective: Vec<_> = weights
            .iter()
            .enumerate()
            .map(|(k, &w)| {
                if caps.as_ref().is_some_and(|c| c[k] == 0) {
                    0.
                } else {
                    w
                }
            })
            .collect();
        // Divide only among generators that actually receive users. A one-user
        // flow can land entirely on one generator, even with many targets.
        let mut effective = effective;
        let budgets = flow.max_iterations.map(|limit| {
            let allocation = if flow.is_open() {
                effective.clone()
            } else {
                let mut slots = vec![0.0; effective.len()];
                let mut previous = vec![0; effective.len()];
                let counts = flow
                    .stages
                    .iter()
                    .filter_map(|s| s.users)
                    .chain(flow.stages.is_empty().then_some(1));
                for count in counts {
                    let current = shares(count as usize, &effective);
                    for (i, &users) in current.iter().enumerate() {
                        slots[i] += users.saturating_sub(previous[i]) as f64;
                    }
                    previous = current;
                }
                slots
            };
            let budgets = shares(limit as usize, &allocation);
            // Preserve the full open rate when there are fewer iterations than generators.
            if flow.is_open() {
                for (weight, &budget) in effective.iter_mut().zip(&budgets) {
                    if budget == 0 {
                        *weight = 0.;
                    }
                }
            }
            budgets
        });
        let total: f64 = effective.iter().sum();
        let mut any = false;
        for (k, &j) in selected.iter().enumerate() {
            if effective[k] == 0. {
                continue;
            }
            let mut w = flow.clone();
            if let Some(budgets) = &budgets {
                if budgets[k] == 0 {
                    continue;
                }
                w.max_iterations = Some(budgets[k] as u32);
            }
            let mut active = w.stages.is_empty() && shares(1, &effective)[k] > 0;
            if let Some(c) = &caps {
                w.max_users = Some(c[k] as u32)
            }
            for stage in &mut w.stages {
                if let Some(n) = stage.users {
                    let n = shares(n as usize, &effective)[k];
                    stage.users = Some(n as u32);
                    active |= n > 0;
                }
                for rate in [&mut stage.rate, &mut stage.ramp_to].into_iter().flatten() {
                    let r = rate.per_second()? * (effective[k] / total);
                    *rate = Rate::PerSecond(r);
                    active |= r > 0.;
                }
            }
            if !active {
                continue;
            }
            any = true;
            if sequence || parts[j].flows.is_empty() {
                maps[j].insert(format!("flows:{}", parts[j].flows.len()), stages.len());
            }
            preview.push(json!({"label":format!("{key} · {}",w.name.as_ref().unwrap_or(&w.flow)), "id":targets[j].id,"load":describe_load(&w)}));
            parts[j].flows.push(w);
        }
        if !any {
            return Err(format!("Flow {key} has no work").into());
        }
        if sequence {
            stages.push(key)
        }
    }
    if !sequence {
        stages.push("flows".into())
    }
    for (i, id) in t.teardown.iter().enumerate() {
        let key = format!("teardown:{i}");
        for j in choose(&key, id, true)? {
            maps[j].insert(
                format!("teardown:{}", parts[j].teardown.len()),
                stages.len(),
            );
            preview.push(json!({"label":format!("{key} · {id}"),"id":targets[j].id,"load":"once"}));
            parts[j].teardown.push(id.clone())
        }
        stages.push(key);
    }
    let active: Vec<_> = (0..parts.len()).filter(|&j| !maps[j].is_empty()).collect();
    for &j in &active {
        let id = &targets[j].id;
        check_capabilities(id, &peers[id], request)?;
    }
    let model: bt_plan::model::Plan =
        serde_json::from_slice(p.get(&p.manifest.entry).ok_or("Missing plan")?)?;
    let profiles = &model.profiles;
    let test_profile = t.profile.as_deref().or_else(|| model.default_profile());
    let (scenario, verify_tls) = crate::commands::banner::snapshot(
        &model,
        &t,
        None,
        request["workerOptions"]["verify-tls"] == true,
        &Default::default(),
    );
    phase("data");
    let mut files = vec![BTreeMap::new(); parts.len()];
    let copy = json!({"split":false});
    for file in p.files() {
        let data = p.get(file).unwrap();
        let options = if file.to_ascii_lowercase().ends_with(".csv") {
            &request["csv"][file]
        } else {
            &copy
        };
        let configured = profiles
            .iter()
            .filter_map(|(profile, settings)| {
                settings
                    .files
                    .iter()
                    .filter_map(|f| f.csv())
                    .find(|c| c.file == file)
                    .map(|csv| (profile.as_str(), csv))
            })
            .collect::<BTreeMap<_, _>>();
        // Split only across workers using a profile that consumes this file. Dynamic
        // script reads cannot be inferred, so assets use all participating workers.
        let consumers: Vec<_> = active
            .iter()
            .copied()
            .filter(|&j| {
                let part = &parts[j];
                configured.is_empty()
                    || part.flows.iter().any(|flow| {
                        flow.profile
                            .as_deref()
                            .or(test_profile)
                            .is_some_and(|id| configured.contains_key(id))
                    })
                    || ((!part.setup.is_empty() || !part.teardown.is_empty())
                        && test_profile.is_some_and(|id| configured.contains_key(id)))
            })
            .collect();
        if file.to_ascii_lowercase().ends_with(".csv") {
            preview.push(json!({"label":file,"id":consumers.iter().map(|&j|targets[j].id.as_str()).collect::<Vec<_>>().join(", "),"load":if split_csv(options){"split"}else{"copy"}}));
        }
        let shares: Vec<_> = consumers.iter().map(|&j| targets[j].weight).collect();
        if !consumers.is_empty() {
            for (&j, bytes) in consumers.iter().zip(csv_parts(
                data,
                options,
                &shares,
                configured.values().next(),
            )?) {
                files[j].insert(file.to_owned(), bytes);
            }
        }
        for &j in &active {
            if !files[j].contains_key(file) {
                // The archive checker still resolves unused profiles. Avoid duplicating split data.
                let bytes = if split_csv(options) {
                    csv_parts(data, options, &[1., 0.], configured.values().next())?
                        .pop()
                        .unwrap()
                } else {
                    data.to_vec()
                };
                files[j].insert(file.to_owned(), bytes);
            }
        }
    }
    phase("packages");
    let mut assignments = Vec::new();
    // Setup and teardown do not use workload slots. Only divide the test
    // cap among generators with real work, before adding placeholder flows.
    let mut caps = vec![None; parts.len()];
    if let Some(limit) = t.max_users {
        let workloads: Vec<_> = active
            .iter()
            .copied()
            .filter(|&j| !parts[j].flows.is_empty())
            .collect();
        let weights: Vec<_> = workloads.iter().map(|&j| targets[j].weight).collect();
        for (j, cap) in workloads.into_iter().zip(shares(limit as usize, &weights)) {
            if cap == 0 {
                return Err("Test concurrency cap is too small for selected generators".into());
            }
            caps[j] = Some(cap as u32);
        }
    }
    for &j in &active {
        let lifecycle = parts[j].flows.is_empty();
        parts[j].max_users = caps[j];
        if lifecycle {
            // The archive checker requires a workload. Remove this placeholder after compilation.
            let id = parts[j]
                .setup
                .first()
                .or(parts[j].teardown.first())
                .unwrap()
                .clone();
            parts[j].flows.push(bt_plan::model::Workload {
                flow: id,
                ..Default::default()
            });
        }
        value["tests"][name] = serde_json::to_value(&parts[j])?;
        let mut bytes = archive::write(
            &p.manifest.entry,
            &serde_json::to_vec(&value)?,
            &files[j],
            bt_plan::VERSION,
        )?;
        // The WebSocket metadata header is limited to 64 KiB. Transfer
        // runtime parameters in the chunked payload alongside the archive.
        let archive_len = bytes.len();
        if request["params"].as_object().is_some_and(|p| !p.is_empty()) {
            serde_json::to_writer(&mut bytes, &request["params"])?;
        }
        if bytes.len() > MAX_PACKAGE {
            return Err("Generator package exceeds 128 MiB".into());
        }
        let packet = Packet {
            meta: json!({
                "type":"prepare", "test":name, "workerOptions":request["workerOptions"],
                "durationOverride":covered.map(|_| t.duration),
                "sourceIps":targets[j].source_ips, "strictSourceIps":strict,
                "paramBytes":bytes.len()-archive_len, "lifecycleOnly":lifecycle,
                "statistics":!t.thresholds.is_empty(), "sha":archive::sha256(&bytes)
            }),
            data: bytes.into(),
        };
        assignments.push(Assignment {
            target: targets[j].clone(),
            steps: std::mem::take(&mut maps[j]),
            packet,
        });
    }
    if request["type"] == "start"
        && let Some(w) = covered
    {
        eprintln!(
            "warning: the thresholds leave out the first {} of the load, and this run lasts {}: no sample is left for them",
            bt_plan::duration::format(w.0),
            bt_plan::duration::format(t.duration.0)
        );
    }
    Ok(Plan {
        preview,
        assignments,
        stages,
        original: serde_json::to_value(&t)?,
        folder,
        scenario: json!(scenario),
        verify_tls,
        http: test_profile
            .and_then(|id| profiles.get(id))
            .map(|p| p.http.clone())
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_selection_deduplicates_and_reports_missing_addresses() {
        let interfaces = serde_json::from_value(json!({
            "en0": ["192.0.2.1", "192.0.2.2"], "en1": ["2001:db8::1"]
        }))
        .unwrap();
        let target: Target = serde_json::from_value(json!({
            "id":"a","weight":1,"sourceIps":["192.0.2.2", "2001:db8::1"]
        }))
        .unwrap();
        let mut selected = target.source_ips.clone();
        selected.push("192.0.2.99".parse().unwrap());
        selected.push(selected[0]);
        let result = network::select(&selected, &interfaces);
        assert_eq!(result.accepted, target.source_ips);
        assert_eq!(result.rejected, [selected[2]]);
        assert!(result.check(false).is_ok());
        assert!(result.check(true).unwrap_err().contains("192.0.2.99"));
        assert!(
            network::select(&selected, &network::Interfaces::new())
                .accepted
                .is_empty()
        );
        let default: Target = serde_json::from_value(json!({"id":"a","weight":1})).unwrap();
        assert!(default.source_ips.is_empty());
    }
    #[test]
    fn capabilities_are_required_only_for_requested_features() {
        let legacy = json!({"version":bt_plan::VERSION});
        let compatible = json!({"version":"older","capabilities":{"workerOptions":true,"runtimeParameters":true}});
        assert!(
            check_capabilities("A", &legacy, &json!({"workerOptions": {}, "params": {}})).is_ok()
        );
        for request in [
            json!({"workerOptions":{"verify-tls":true}}),
            json!({"params":{"region":"us"}}),
        ] {
            assert!(check_capabilities("A", &legacy, &request).is_err());
            assert!(check_capabilities("A", &compatible, &request).is_ok());
        }
    }

    #[test]
    fn older_generators_are_refused_only_for_tests_that_need_newer_support() {
        let older = json!({"capabilities":{"workerOptions":true,"runtimeParameters":true}});
        let current = agent::describe("A", "");
        let rule = json!([{"scope":"request","metric":"errorPct","condition":"<=","limit":1}]);
        for (test, missing) in [
            (json!({"duration":"1s","flows":[{"flow":"a"}]}), None),
            (
                json!({"duration":"1s","flows":[{"flow":"a"}],"thresholds":rule}),
                Some("successfulTimings"),
            ),
            (
                json!({"duration":"1s","flows":[{"flow":"a","maxIterations":5}]}),
                Some("maxIterations"),
            ),
        ] {
            let test: LoadTest = serde_json::from_value(test).unwrap();
            assert!(check_test("A", &current, &test).is_ok());
            let refused = check_test("A", &older, &test).err().map(|e| e.to_string());
            assert_eq!(refused.is_some(), missing.is_some());
            if let Some(name) = missing {
                assert!(refused.unwrap().contains(name));
            }
        }
    }

    #[test]
    fn exact_totals() {
        assert_eq!(shares(100, &[1.5, 0.5]), [75, 25]);
        assert_eq!(shares(100, &[1.5, 0.5, 0.5]), [60, 20, 20]);
        for n in 0..500 {
            assert_eq!(shares(n, &[0.2, 0.1, 0.4]).iter().sum::<usize>(), n);
        }
    }
    #[test]
    fn shuffled_partitions_cover_every_row_once() {
        let mut data = "id\n".to_string();
        for i in 0..1000 {
            data.push_str(&format!("{i}\n"))
        }
        let weights = [1.5, 0.5, 0.5];
        let parts = csv_parts(
            data.as_bytes(),
            &json!({"split":true,"shuffle":true}),
            &weights,
            None,
        )
        .unwrap();
        let mut rows = Vec::new();
        for (part, count) in parts.iter().zip([600, 200, 200]) {
            let mut lines = std::str::from_utf8(part).unwrap().lines();
            assert_eq!(lines.next(), Some("id"));
            assert_eq!(lines.clone().count(), count);
            rows.extend(lines.map(|s| s.parse::<usize>().unwrap()));
        }
        rows.sort_unstable();
        assert_eq!(rows, (0..1000).collect::<Vec<_>>());
        let copies = csv_parts(data.as_bytes(), &json!({"split":false}), &weights, None).unwrap();
        assert!(copies.iter().all(|copy| copy == data.as_bytes()));
    }
    #[test]
    fn split_quoted_rows_by_default() {
        let p = csv_parts(
            b"id,name\n1,\"a,b\"\n2,b\n3,c\n4,d\n",
            &Value::Null,
            &[1.5, 0.5],
            None,
        )
        .unwrap();
        assert_eq!(p[0], b"id,name\n1,\"a,b\"\n2,b\n3,c\n");
        assert_eq!(p[1], b"id,name\n4,d\n");
    }
}
