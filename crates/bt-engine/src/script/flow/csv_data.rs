//! `vu.csv`: rows of a CSV file, shared by the users of a worker as the plan says.

use super::*;

pub(in crate::script) struct CsvData {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    cursors: HashMap<String, usize>,
    sharing: bt_plan::model::CsvSharing,
    on_end: bt_plan::model::CsvEnd,
}
pub(in crate::script) fn csv_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let path = host::arg(scope, &args, 0);
    let options = host::arg(scope, &args, 1);
    let host = host::host(scope);
    let call = host.call.get();
    if call.is_null() {
        return host::throw(scope, "CSV requires an active flow");
    }
    let call = unsafe { &*call };
    let key = format!("{path}:{options}");
    let runtime = host.runtime.clone();
    let mut sources = runtime.flow_csv.lock().unwrap();
    if !sources.contains_key(&key) {
        let mut value: serde_json::Value = match serde_json::from_str(&options) {
            Ok(v) => v,
            Err(e) => return host::throw(scope, &e.to_string()),
        };
        value["file"] = serde_json::Value::String(path.clone());
        let spec: bt_plan::model::Csv = match serde_json::from_value(value) {
            Ok(v) => v,
            Err(e) => return host::throw(scope, &e.to_string()),
        };
        let loaded = (|| -> Result<CsvData, String> {
            let bytes = bt_plan::archive::read(&runtime.path(&path)).map_err(|e| e.to_string())?;
            let delimiter = spec.delimiter.as_deref().unwrap_or(",");
            if delimiter.len() != 1 {
                return Err("CSV delimiter must be one byte".into());
            }
            let has_headers = spec.header.unwrap_or(spec.variables.is_empty());
            let mut reader = csv::ReaderBuilder::new()
                .delimiter(delimiter.as_bytes()[0])
                .has_headers(has_headers)
                .flexible(true)
                .quoting(spec.quoted.unwrap_or(true))
                .from_reader(bytes.as_slice());
            let header_line: Option<Vec<String>> = if has_headers {
                Some(
                    reader
                        .headers()
                        .map_err(|e| e.to_string())?
                        .iter()
                        .map(str::to_owned)
                        .collect(),
                )
            } else {
                None
            };
            let headers = if spec.variables.is_empty() {
                header_line.clone().unwrap_or_default()
            } else {
                spec.variables.clone()
            };
            let mut lines = crate::csvrows::Lines::new(&bytes);
            let records = reader
                .records()
                .map(|r| {
                    r.map(|r| {
                        (
                            lines.of(r.position().map_or(0, |p| p.byte())),
                            r.iter().map(str::to_owned).collect::<Vec<_>>(),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            let expected = header_line.as_ref().map_or(headers.len(), Vec::len);
            let (mut rows, warnings) = crate::csvrows::fit(&path, expected, headers.len(), records);
            for warning in warnings {
                if runtime.csv_warned.lock().unwrap().insert(warning.clone()) {
                    crate::run_log::stderr(format_args!("warning: {warning}"));
                }
            }
            if spec.order == Some(bt_plan::model::CsvOrder::Random) {
                fastrand::Rng::with_seed(spec.seed.unwrap_or(0)).shuffle(&mut rows);
            }
            if rows.is_empty() {
                return Err("CSV has no data rows".into());
            }
            Ok(CsvData {
                headers,
                rows,
                cursors: HashMap::new(),
                sharing: spec.sharing.unwrap_or(bt_plan::model::CsvSharing::Shared),
                on_end: spec.on_end.unwrap_or(bt_plan::model::CsvEnd::Recycle),
            })
        })();
        match loaded {
            Ok(data) => {
                sources.insert(key.clone(), data);
            }
            Err(e) => return host::throw(scope, &e),
        }
    }
    let data = sources.get_mut(&key).unwrap();
    let cursor_key = match data.sharing {
        bt_plan::model::CsvSharing::Shared => String::new(),
        bt_plan::model::CsvSharing::PerUser => format!("user:{}", call.user),
        bt_plan::model::CsvSharing::Workload => {
            call.state.map(|s| s.workload.clone()).unwrap_or_default()
        }
    };
    let cursor = data.cursors.entry(cursor_key).or_default();
    if *cursor >= data.rows.len() {
        match data.on_end {
            bt_plan::model::CsvEnd::Recycle => *cursor = 0,
            other => {
                host.stop
                    .set(Some(if other == bt_plan::model::CsvEnd::StopTest {
                        Stop::Test
                    } else {
                        Stop::DataEnd
                    }));
                return host::throw(scope, "CSV exhausted");
            }
        }
    }
    let row = &data.rows[*cursor];
    *cursor += 1;
    if !call.verbose {
        // Fast path for load runs: build the JS object directly without JSON serialization/parsing.
        let obj = v8::Object::new(scope);
        for (k, v) in data.headers.iter().zip(row) {
            let (Some(key), Some(value)) = (v8::String::new(scope, k), v8::String::new(scope, v))
            else {
                return host::throw(scope, "CSV field exceeds the JavaScript string limit");
            };
            // JSON.parse creates own properties even for names such as __proto__.
            if obj.create_data_property(scope, key.into(), value.into()) != Some(true) {
                return host::throw(scope, "cannot create CSV field");
            }
        }
        rv.set(obj.into());
        return;
    }
    let object: serde_json::Map<String, serde_json::Value> = data
        .headers
        .iter()
        .zip(row)
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
        .collect();
    let values = serde_json::Value::Object(object);
    let mut text = values.to_string();
    // Validation runs only: the leading `!` tells `vu.csv` to guard unknown columns.
    text.insert(0, '!');
    // The row, as an `inputs` event of the transaction the flow read it in.
    let index = args.get(2).int32_value(scope).unwrap_or(-1);
    let mut event = serde_json::Map::new();
    event.insert("source".into(), "data".into());
    event.insert("file".into(), path.into());
    event.insert(
        "options".into(),
        serde_json::from_str(&options).unwrap_or_default(),
    );
    event.insert("values".into(), values);
    show_inputs(scope, index, event);
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into())
    }
}
