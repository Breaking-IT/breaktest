//! Loopback-only browser transport for the Studio. Files are confined to the opened root.
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
include!(concat!(env!("OUT_DIR"), "/studio_assets.rs"));

#[derive(Default)]
struct EventHistory {
    cursor: u64,
    bytes: usize,
    entries: VecDeque<String>,
}

struct State {
    root: PathBuf,
    path: PathBuf,
    authority: String,
    events: Mutex<EventHistory>,
    running: AtomicBool,
    files: Mutex<()>,
    child: Mutex<Option<Child>>,
    recording: Mutex<Option<bt_recorder::proxy::Recording>>,
}
impl State {
    fn push(&self, event: &str, payload: Value) {
        let mut queue = self.events.lock().unwrap();
        queue.cursor += 1;
        let entry = json!({"cursor":queue.cursor, "event":event, "payload":payload}).to_string();
        queue.bytes += entry.len();
        queue.entries.push_back(entry);
        while queue.entries.len() > 20_000 || (queue.entries.len() > 1 && queue.bytes > 32 * 1024 * 1024) {
            queue.bytes -= queue.entries.pop_front().unwrap().len();
        }
    }
    fn path(&self, text: &str, writing: bool) -> Result<PathBuf, String> {
        confined(&self.root, text, writing)
    }
}

fn confined(root: &Path, text: &str, writing: bool) -> Result<PathBuf, String> {
    let input = Path::new(text);
    if input
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("parent-directory paths are not allowed".into());
    }
    let path = if input.is_absolute() {
        input.to_path_buf()
    } else {
        root.join(input)
    };
    if path.exists() {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        return if path.starts_with(root) {
            Ok(path)
        } else {
            Err("path is outside the opened project".into())
        };
    }
    if !writing {
        return Err(format!("{} does not exist", path.display()));
    }
    let mut ancestor = path.as_path();
    let mut tail = Vec::new();
    while !ancestor.exists() {
        tail.push(
            ancestor
                .file_name()
                .ok_or("invalid file path")?
                .to_os_string(),
        );
        ancestor = ancestor.parent().ok_or("invalid file path")?;
    }
    let mut resolved = ancestor.canonicalize().map_err(|e| e.to_string())?;
    if !resolved.starts_with(root) {
        return Err("path is outside the opened project".into());
    }
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

pub fn serve(path: &Path, port: u16, open: bool) -> Result<(), String> {
    let input = path
        .canonicalize()
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let root = if input.is_dir() {
        input.clone()
    } else {
        input.parent().unwrap().to_path_buf()
    };
    bt_plan::load::refuse_legacy(&input)?;
    let plan = bt_plan::load::resolve(&input);
    if !ASSETS.iter().any(|(name, _)| *name == "index.html") {
        return Err("Studio assets are missing; build apps/studio before compiling bt".into());
    }
    let listener =
        TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).map_err(|e| e.to_string())?;
    let authority = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .to_string();
    let url = format!("http://{authority}");
    let state = Arc::new(State {
        root,
        path: plan,
        authority,
        events: Mutex::default(),
        running: AtomicBool::new(false),
        files: Mutex::new(()),
        child: Mutex::new(None),
        recording: Mutex::new(None),
    });
    println!("BreakTest Studio: {url}");
    if open {
        #[cfg(target_os = "macos")]
        let result = Command::new("open").arg(&url).spawn();
        #[cfg(target_os = "windows")]
        let result = Command::new("cmd").args(["/C", "start", "", &url]).spawn();
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let result = Command::new("xdg-open").arg(&url).spawn();
        if let Err(error) = result {
            eprintln!("Open {url} in your browser ({error})");
        }
    }
    let connections = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if connections.fetch_add(1, Ordering::AcqRel) >= 64 {
            connections.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let state = state.clone();
        let connections = connections.clone();
        std::thread::spawn(move || {
            let _ = handle(stream, &state);
            connections.fetch_sub(1, Ordering::AcqRel);
        });
    }
    Ok(())
}

fn response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        _ => "Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}
fn handle(mut stream: TcpStream, state: &Arc<State>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    Read::by_ref(&mut reader).take(8192).read_line(&mut first)?;
    let mut words = first.split_whitespace();
    let method = words.next().unwrap_or("");
    let url = words.next().unwrap_or("");
    let mut host = String::new();
    let mut origin = None;
    let mut content_type = String::new();
    let mut length = 0usize;
    let mut total = 0;
    loop {
        let mut line = String::new();
        Read::by_ref(&mut reader).take(8192).read_line(&mut line)?;
        total += line.len();
        if total > 32_768 {
            return response(&mut stream, 400, "text/plain", b"headers too large");
        }
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            match key.to_ascii_lowercase().as_str() {
                "host" => host = value.into(),
                "origin" => origin = Some(value.to_owned()),
                "content-type" => content_type = value.into(),
                "content-length" => length = value.parse().unwrap_or(usize::MAX),
                "transfer-encoding" => {
                    return response(
                        &mut stream,
                        400,
                        "text/plain",
                        b"chunked requests are not accepted",
                    );
                }
                _ => {}
            }
        }
    }
    if host != state.authority
        || origin
            .as_ref()
            .is_some_and(|o| o != &format!("http://{}", state.authority))
    {
        return response(
            &mut stream,
            403,
            "application/json",
            br#"{"error":"same-origin requests required"}"#,
        );
    }
    if method == "GET" && url == "/api/session" {
        return response(
            &mut stream,
            200,
            "application/json",
            json!({"path":state.path.is_file().then_some(&state.path),"root":state.root})
                .to_string()
                .as_bytes(),
        );
    }
    if method == "GET" && url.starts_with("/api/events") {
        let after: u64 = url
            .split("after=")
            .nth(1)
            .and_then(|s| s.split('&').next())
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let queue = state.events.lock().unwrap();
        let first = queue.cursor - queue.entries.len() as u64;
        let skip = after.saturating_sub(first).min(queue.entries.len() as u64) as usize;
        let events = queue.entries.iter().skip(skip).map(String::as_str).collect::<Vec<_>>().join(",");
        let body = format!("{{\"cursor\":{},\"events\":[{}]}}",queue.cursor,events);
        drop(queue);
        return response(&mut stream, 200, "application/json", body.as_bytes());
    }
    if method == "POST" && let Some((route, query)) = url.split_once('?')
        && matches!(route,"/api/import_result" | "/api/export_result")
    {
        use std::io::Seek;
        let args: std::collections::HashMap<_,_> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
        let transfer = (|| -> Result<_,String> {
            if content_type != "application/octet-stream" { return Err("Expected a result archive transfer".into()); }
            let root = result_root(state,&json!(args))?;
            let mut file = tempfile::tempfile().map_err(|e|e.to_string())?;
            if route == "/api/export_result" {
                crate::results::archive::export(&root,args.get("id").ok_or("Missing run ID")?,&mut file)?;
                file.rewind().map_err(|e|e.to_string())?;
                Ok((Some(file),Value::Null))
            } else {
                if length == 0 || length as u64 >= bt_local_db::Embedded::available_bytes(&std::env::temp_dir())? {
                    return Err("Empty result upload or insufficient temporary disk space".into());
                }
                let received = std::io::copy(&mut reader.take(length as u64),&mut file).map_err(|e|e.to_string())?;
                if received != length as u64 {return Err("Incomplete result upload".into());}
                file.rewind().map_err(|e|e.to_string())?;
                Ok((None,crate::results::archive::import(&root,file)?))
            }
        })();
        return match transfer {
            Ok((Some(mut file),_)) => {
                let size=file.metadata()?.len();
                write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {size}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
                std::io::copy(&mut file,&mut stream).map(|_| ())
            }
            Ok((None,row)) => response(&mut stream,200,"application/json",row.to_string().as_bytes()),
            Err(error) => response(&mut stream,400,"application/json",json!({"error":error}).to_string().as_bytes()),
        };
    }
    if method == "POST" && url.starts_with("/api/") {
        if !content_type.starts_with("application/json") || length > 16 * 1024 * 1024 {
            return response(
                &mut stream,
                400,
                "application/json",
                br#"{"error":"bounded application/json body required"}"#,
            );
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let result = serde_json::from_slice::<Value>(&body)
            .map_err(|e| e.to_string())
            .and_then(|args| {
                if url == "/api/result_history" && args["compact"] == true {
                    return crate::results::studio_dashboard(&result_root(state, &args)?, arg(&args, "id")?)
                        .map(|value| Box::<str>::from(value).into_string());
                }
                dispatch(state, &url[5..], &args).map(|value| value.to_string())
            });
        let (status, value) = match result {
            Ok(v) => (200, v),
            Err(e) => (400, json!({"error":e}).to_string()),
        };
        return response(
            &mut stream,
            status,
            "application/json",
            value.as_bytes(),
        );
    }
    if method == "GET" {
        let name = url.split('?').next().unwrap_or("").trim_start_matches('/');
        let name = if name.is_empty() { "index.html" } else { name };
        if let Some((_, bytes)) = ASSETS.iter().find(|(p, _)| *p == name) {
            let mime = if name.ends_with(".html") {
                "text/html; charset=utf-8"
            } else if name.ends_with(".js") {
                "text/javascript"
            } else if name.ends_with(".css") {
                "text/css"
            } else if name.ends_with(".svg") {
                "image/svg+xml"
            } else if name.ends_with(".png") {
                "image/png"
            } else if name.ends_with(".woff2") {
                "font/woff2"
            } else {
                "application/octet-stream"
            };
            return response(&mut stream, 200, mime, bytes);
        }
    }
    response(
        &mut stream,
        404,
        "application/json",
        br#"{"error":"not found"}"#,
    )
}

fn arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args[key].as_str().ok_or_else(|| format!("missing {key}"))
}
fn result_root(state: &State, args: &Value) -> Result<PathBuf, String> {
    let project = state.path(arg(args, "path")?, false)?;
    let root = crate::results::directory(&project);
    state.path(root.to_str().ok_or("invalid results path")?, true)
}

fn dispatch(state: &Arc<State>, command: &str, args: &Value) -> Result<Value, String> {
    // Serialize browser read/compare/write sequences across tabs.
    let _files = if matches!(command, "create_project" | "save_plan" | "delete_file") {
        Some(state.files.lock().unwrap())
    } else {
        None
    };
    match command {
        "initial_path" => Ok(json!(state.path)),
        "read_file" => Ok(json!(
            fs::read_to_string(state.path(arg(args, "path")?, false)?).map_err(|e| e.to_string())?
        )),
        "create_project" => {
            let parent = state.path(arg(args, "parent")?, false)?;
            Ok(json!(bt_plan::starter_project::create(&parent, arg(args, "name")?)?))
        }
        "save_plan" => {
            let path = state.path(arg(args, "path")?, true)?;
            if let Some(expected) = args["expected"].as_str() {
                let current = fs::read_to_string(&path).map_err(|e| e.to_string())?;
                if current != expected {
                    return Err("file changed on disk; reload before saving".into());
                }
            } else if path.exists() {
                return Err("file already exists; read it before saving".into());
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(path, arg(args, "text")?).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "delete_file" => {
            fs::remove_file(state.path(arg(args, "path")?, false)?).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "enable_editor_support" => {
            let dir = state.path(arg(args, "dir")?, false)?;
            Ok(json!(bt_plan::editor_support::enable(&dir)?))
        }
        "list_files" => {
            let root = state.path(arg(args, "dir")?, false)?;
            Ok(Value::Array(list_files(&root, &root, 0, &mut 5000)))
        }
        "edit_result" => {
            let root = result_root(state,args)?;
            let edit = serde_json::from_value(args["edit"].clone()).map_err(|e|e.to_string())?;
            crate::results::edit_history(&root,edit)
        }
        "result_history" => {
            let root = result_root(state, args)?;
            if let Some(id) = args["id"].as_str() {
                let series = args.get("series").cloned().map(serde_json::from_value).transpose().map_err(|e|e.to_string())?;
                let range=args.get("range").cloned().map(serde_json::from_value).transpose().map_err(|e|e.to_string())?;
                if let (Some(range),Some(width))=(range,args["chartWidth"].as_f64()) { return crate::results::chart_window(&root,id,range,width); }
                crate::results::dashboard(&root,id,series.as_ref(),range)
            } else { crate::results::history(&root,None) }
        }
        "scatter" => {
            if let Some(stdin) = state.child.lock().unwrap().as_mut().and_then(|child| child.stdin.as_mut()) {
                writeln!(stdin, "{}", json!({"scatter":args["series"]})).map_err(|e| e.to_string())?;
            }
            Ok(Value::Null)
        }
        "start" => start(state, args),
        "stop" => {
            if let Some(child) = state.child.lock().unwrap().as_mut() {
                if args["force"] == true {
                    child.kill().map_err(|e| e.to_string())?;
                } else {
                    let stdin = child.stdin.as_mut().ok_or("engine control pipe is unavailable")?;
                    writeln!(stdin, "stop").map_err(|e| e.to_string())?;
                }
            }
            Ok(Value::Null)
        }
        "record_start" => {
            let mut current = state.recording.lock().unwrap();
            if current.is_some() {
                return Err("a recording is already running".into());
            }
            let mut options = bt_recorder::proxy::ProxyOptions::new(
                args["port"]
                    .as_u64()
                    .unwrap_or(8888)
                    .try_into()
                    .map_err(|_| "invalid port")?,
            );
            let hosts = |key: &str| {
                args[key]
                    .as_str()
                    .unwrap_or("")
                    .split([',', ' ', '\n'])
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            options.include = hosts("include");
            options.exclude = hosts("exclude");
            let recording = bt_recorder::proxy::start(options)?;
            let result =
                json!({"address":recording.address.to_string(),"caPath":recording.ca_path()});
            *current = Some(recording);
            Ok(result)
        }
        "record_mark" => {
            state
                .recording
                .lock()
                .unwrap()
                .as_ref()
                .ok_or("no recording is active")?
                .mark(arg(args, "name")?);
            Ok(Value::Null)
        }
        "record_status" => Ok(json!(
            state
                .recording
                .lock()
                .unwrap()
                .as_ref()
                .map(|r| r.requests())
                .unwrap_or(0)
        )),
        "record_stop" | "record_cancel" => {
            let recording = state
                .recording
                .lock()
                .unwrap()
                .take()
                .ok_or("no recording is active")?;
            let text = recording.stop();
            if command == "record_cancel" {
                return Ok(Value::Null);
            }
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos();
            let path = state.root.join(format!("recording-{stamp}.har"));
            fs::write(&path, text).map_err(|e| e.to_string())?;
            Ok(json!(path))
        }
        "har_analyze" | "har_correlations" | "har_import" | "har_import_project" => {
            let path = state.path(arg(args, "path")?, false)?;
            let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let har = bt_recorder::har::parse(&text)?;
            if command == "har_analyze" {
                return serde_json::to_value(bt_recorder::har::analyze(&har))
                    .map_err(|e| e.to_string());
            }
            let mut options: bt_recorder::har::Options =
                serde_json::from_value(args["options"].clone()).map_err(|e| e.to_string())?;
            options.correlation.rule_files = options
                .correlation
                .rule_files
                .iter()
                .map(|p| state.path(&p.to_string_lossy(), false))
                .collect::<Result<_, _>>()?;
            if command == "har_correlations" {
                return serde_json::to_value(bt_recorder::har::proposals(&har, &options)?)
                    .map_err(|e| e.to_string());
            }
            if command == "har_import_project" {
                // A new flow of the open TypeScript project, as the desktop app adds it.
                let manifest = state.path(arg(args, "manifest")?, false)?;
                let imported = bt_import::har_project::import(&path, &manifest, arg(args, "flow")?, options)?;
                return serde_json::to_value(imported).map_err(|e| e.to_string());
            }
            let out = state.path(arg(args, "out")?, true)?;
            if out.exists() {
                return Err("output already exists".into());
            }
            let converted = bt_recorder::har::import(&path, &out, &options)?;
            Ok(
                json!({"path":out,"requests":converted.requests,"transactions":converted.transactions,"notes":converted.notes}),
            )
        }
        "curl_import" => {
            let out = state.path(arg(args, "out")?, true)?;
            if out.exists() {
                return Err("output already exists".into());
            }
            let converted =
                bt_recorder::curl::convert(arg(args, "text")?, &state.root, arg(args, "name")?)?;
            bt_recorder::har::write(&out, &converted)?;
            Ok(
                json!({"path":out,"requests":converted.requests,"transactions":converted.transactions,"notes":converted.notes}),
            )
        }
        "export_pack" => {
            // `bt pack` of the open project into a `.btz` inside the opened folder.
            let plan = state.path(arg(args, "plan")?, false)?;
            let out = state.path(arg(args, "out")?, true)?;
            let options = bt_plan::pack::Options {
                output: Some(out),
                exclude_data: args["includeData"] == json!(false),
                engine: env!("CARGO_PKG_VERSION").into(),
                ..Default::default()
            };
            match crate::project::pack(&plan, &options) {
                Ok(packed) => serde_json::to_value(packed).map_err(|e| e.to_string()),
                Err(refused) => Err(refused.errors.join("\n")),
            }
        }
        "jmx_import" => {
            let path = state.path(arg(args, "path")?, false)?;
            if let Some(manifest) = args["manifest"].as_str() {
                let manifest = state.path(manifest, false)?;
                let (module, report) = bt_import::import_typescript_into(&path, &manifest)?;
                return Ok(json!({"path":manifest,"module":module,"summary":report.summary(),"report":report}));
            }
            let (config, imported) = bt_import::import_typescript_beside(&path)?;
            Ok(json!({"path":config,"summary":imported.report.summary(),"report":imported.report}))
        }
        "recorded_read" => {
            let plan = state.path(arg(args, "plan")?, false)?;
            let recording = bt_recorder::recorded::load(
                &bt_recorder::recorded::dir_for(&plan),
                arg(args, "id")?,
            )?;
            let mut value = serde_json::to_value(&recording).map_err(|e| e.to_string())?;
            let shown = |body: &bt_recorder::recorded::Body| {
                let mut v = json!({"mimeType":body.mime_type,"size":body.size});
                if let Some(text) = body.as_text() {
                    let mut end = text.len().min(2 * 1024 * 1024);
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    v["text"] = json!(&text[..end]);
                    v["truncated"] = json!(end < text.len());
                } else {
                    v["binary"] = json!(true);
                }
                v
            };
            value["request"]["body"] = recording
                .request
                .body
                .as_ref()
                .map(shown)
                .unwrap_or(Value::Null);
            value["response"]["body"] = recording
                .response
                .body
                .as_ref()
                .map(shown)
                .unwrap_or(Value::Null);
            Ok(value)
        }
        "recorded_status" | "recorded_clean" | "configuration_check" => {
            let plan = state.path(arg(args, "plan")?, false)?;
            let buffers = args["buffers"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| {
                    Ok((
                        state.path(k, true)?,
                        v.as_str().ok_or("invalid buffer")?.to_owned(),
                    ))
                })
                .collect::<Result<bt_plan::Buffers, String>>()?;
            if command=="configuration_check" {return Ok(json!(bt_agent::check::diagnostics(&plan,buffers)));}
            bt_plan::load::refuse_legacy(&plan)?;
            if !bt_plan::typescript::is_typescript(&plan) {
                return Err(format!("{} is not a TypeScript project ({})", plan.display(), bt_plan::typescript::MANIFEST));
            }
            // A project that cannot be read names no recording for sure; one whose requests
            // name an id that cannot be known without running it says which requests.
            let (uses, readable) = match bt_plan::typescript::prepare_buffers(&plan, buffers) {
                Ok(project) => (project.recording_uses(), true),
                Err(_) => (Default::default(), false),
            };
            let bt_plan::typescript::RecordingUses { ids, uncertain } = &uses;
            let status =
                bt_recorder::recorded::status(&bt_recorder::recorded::dir_for(&plan), ids);
            if command == "recorded_clean" {
                if !readable {
                    return Err("The project has errors, so the recordings it uses are not known. Fix them first.".into());
                }
                if !uses.certain() {
                    return Err(format!("Nothing was removed: {}.", uses.reason()));
                }
                bt_recorder::recorded::remove(Path::new(&status.dir), &status.orphaned)?;
                return Ok(json!(status.orphaned));
            }
            let mut value = serde_json::to_value(status).map_err(|e| e.to_string())?;
            value["planErrors"] = json!(!readable || !uncertain.is_empty());
            value["uncertain"] = json!(uncertain);
            Ok(value)
        }
        "rules_files" => {
            let path = state.root.join("correlation-rules.json");
            Ok(if path.exists() {
                json!([path])
            } else {
                json!([])
            })
        }
        "rules_load" => {
            let path = state.root.join("correlation-rules.json");
            let data = fs::read_to_string(&path)
                .ok()
                .map(|s| serde_json::from_str::<Value>(&s))
                .transpose()
                .map_err(|e| e.to_string())?;
            Ok(
                json!({"builtin":serde_json::from_str::<Value>(bt_recorder::correlate::BUILTIN_RULES).map_err(|e|e.to_string())?,"user":{"path":"","data":null,"error":"User-wide rules are managed in the desktop app"},"project":{"path":path,"data":data}}),
            )
        }
        "rules_save" => {
            if arg(args, "scope")? != "project" {
                return Err("browser rules are scoped to the opened project".into());
            }
            bt_recorder::correlate::parse_rules(&args["data"].to_string())?;
            let path = state.root.join("correlation-rules.json");
            fs::write(
                &path,
                serde_json::to_string_pretty(&args["data"]).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            Ok(json!(path))
        }
        "rules_test" => {
            let rules = bt_recorder::correlate::parse_rules(
                &json!({"rules":[args["rule"].clone()]}).to_string(),
            )?;
            Ok(json!(
                rules
                    .first()
                    .map(|r| bt_recorder::correlate::sample_values(
                        r,
                        args["sample"].as_str().unwrap_or("")
                    ))
                    .unwrap_or_default()
            ))
        }
        "agent_list" => Ok(json!([])),
        _ => Err(format!(
            "Studio command {command} is not available in the browser transport"
        )),
    }
}
fn list_files(root: &Path, dir: &Path, depth: usize, budget: &mut usize) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(dir) else {
        return vec![];
    };
    let mut out = vec![];
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || bt_plan::stored_result_entry(root,&entry.path()) || matches!(name.as_str(), "target" | "node_modules") {
            continue;
        }
        let Ok(meta) = entry.file_type() else {
            continue;
        };
        if meta.is_symlink() {
            continue;
        }
        *budget -= 1;
        let path = entry.path();
        let children = if meta.is_dir() && depth < 8 {
            list_files(root, &path, depth + 1, budget)
        } else {
            vec![]
        };
        let metadata = entry.metadata().ok();
        out.push(json!({"name":name,"path":path.strip_prefix(root).unwrap().to_string_lossy().replace('\\',"/"),"dir":meta.is_dir(),"modified":metadata.as_ref().and_then(|m|m.modified().ok()).and_then(|t|t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d|d.as_millis() as u64),"size":metadata.as_ref().map(|m|m.len()).unwrap_or(0),"children":children}));
    }
    out.sort_by(|a, b| {
        b["dir"]
            .as_bool()
            .cmp(&a["dir"].as_bool())
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    out
}
fn start(state: &Arc<State>, args: &Value) -> Result<Value, String> {
    let path = state.path(arg(args, "path")?, false)?;
    if args["validate"] != true {
        let root = crate::results::directory(&path);
        state.path(root.to_str().ok_or("invalid results path")?, true)?;
    }
    if state.running.swap(true, Ordering::AcqRel) {
        return Err("a run is already active".into());
    }
    let result = (|| {
        let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        command
            .env("BT_STUDIO_INFO_LOG", "1").env("BT_STUDIO_RUN_DETAILS", "1")
            .arg(if args["validate"] == true { "validate" } else { "run" })
            .arg(path)
            .arg("--control");
        command.arg("--events");
        if args["validate"] != true {
            // Studio history and raw sample queries use the open project's database.
            command.env_remove("BT_DB_URL").env_remove("BT_DB_RUN_ID").env_remove("BT_DB_TOKEN").env_remove("BREAKTEST_DB_ADMIN_TOKEN");
            if let Some(name) = args["runName"].as_str() { command.arg(format!("--run-name={name}")); }
            if let Some(notes) = args["description"].as_str() { command.arg(format!("--description={notes}")); }
        }
        if let Some(test) = args["test"].as_str() {
            command.args(["--test", test]);
        }
        if let Some(policy) = args["onError"].as_str() {
            command.args(["--on-error", policy]);
        }
        if let Some(proxy) = args["proxy"].as_str() { command.env("BT_STUDIO_PROXY", proxy); }
        if args["validate"] == true {
            if let Some(flow) = args["flow"].as_str() { command.arg("--flow").arg(flow); }
            if args["parallel"] == true { command.arg("--parallel"); }
        }
        if args["thinkTime"].as_bool() == Some(true) && args["validate"].as_bool() == Some(true) {
            command.arg("--think-time");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let out = child.stdout.take().unwrap();
        let err = child.stderr.take().unwrap();
        *state.child.lock().unwrap() = Some(child);
        let state = state.clone();
        std::thread::spawn(move || {
            let logs = state.clone();
            let log_thread = std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    logs.push("bt-log", json!(line));
                }
            });
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                match serde_json::from_str(&line) {
                    Ok(value) => state.push("bt-event", value),
                    Err(_) => state.push("bt-log", json!(line)),
                }
            }
            let _ = log_thread.join();
            let code = state.child.lock().unwrap().take().and_then(|mut child| child.wait().ok()).and_then(|s| s.code());
            state.running.store(false, Ordering::Release);
            state.push("bt-exit", json!(code));
        });
        Ok(Value::Null)
    })();
    if result.is_err() {
        state.running.store(false, Ordering::Release);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state(root: &Path) -> Arc<State> {
        Arc::new(State {
            root: root.to_path_buf(),
            path: root.to_path_buf(),
            authority: String::new(),
            events: Mutex::default(),
            running: AtomicBool::new(false),
            files: Mutex::new(()),
            child: Mutex::new(None),
            recording: Mutex::new(None),
        })
    }

    #[test]
    fn imports_make_typescript_projects_that_bt_plan_accepts() {
        let root = std::env::temp_dir().join(format!("bt-studio-ts-imports-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let state = state(&root);
        let entry = |second: u32, url: &str| json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}]},
            "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": "{}"}},
        });
        let har = json!({"log": {"entries": [entry(0, "https://shop.example.com/api/home"), entry(1, "https://shop.example.com/api/products")]}});
        fs::write(root.join("shop.har"), har.to_string()).unwrap();
        let accepted = |config: &Path| {
            assert!(fs::read_to_string(config).unwrap().contains("defineProject"));
            let project = bt_plan::typescript::prepare(config).unwrap_or_else(|e| panic!("{e:?}"));
            let used = project.recording_uses().ids;
            let status = bt_recorder::recorded::status(&bt_recorder::recorded::dir_for(config), &used);
            assert!(status.missing.is_empty() && status.orphaned.is_empty(), "{status:?}");
            used.len()
        };
        let imported = dispatch(&state, "har_import", &json!({"path": "shop.har", "out": "har/breaktest.config.ts", "options": {}})).unwrap();
        assert_eq!(imported["requests"], 2);
        assert_eq!(accepted(&root.join("har/breaktest.config.ts")), 2);
        assert!(root.join("har/recorded").is_dir());
        // The import spreads its header set into `headers`; that hides no id, so an orphan
        // is found and removed.
        assert!(fs::read_to_string(root.join("har/breaktest.config.ts")).unwrap().contains("headers: { ...browserHeaders"));
        let gone = bt_recorder::recorded::Recording { version: bt_recorder::recorded::VERSION, id: "gone".into(), ..Default::default() };
        bt_recorder::recorded::save(&root.join("har/recorded"), &[gone]).unwrap();
        let status = dispatch(&state, "recorded_status", &json!({"plan": "har/breaktest.config.ts", "buffers": {}})).unwrap();
        assert_eq!((&status["orphaned"], &status["planErrors"]), (&json!(["gone"]), &json!(false)), "{status}");
        assert_eq!(dispatch(&state, "recorded_clean", &json!({"plan": "har/breaktest.config.ts", "buffers": {}})).unwrap(), json!(["gone"]));
        dispatch(&state, "curl_import", &json!({"text": "curl https://api.example.com/items", "out": "curl.ts", "name": "api"})).unwrap();
        accepted(&root.join("curl.ts"));
        let jmx = root.join("shop.jmx");
        fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../bt-import/tests/fixtures/extractors.jmx"), &jmx).unwrap();
        let imported = dispatch(&state, "jmx_import", &json!({"path": "shop.jmx"})).unwrap();
        assert_eq!(imported["path"], json!(root.join("shop-plan/breaktest.config.ts")));
        accepted(&root.join("shop-plan/breaktest.config.ts"));
        // A recording into the open TypeScript project: a new flow module, not a new project.
        fs::create_dir_all(root.join("open")).unwrap();
        let config = root.join("open/breaktest.config.ts");
        fs::write(&config, "import { defineProject, flow } from \"breaktest\";\n\nexport const main = flow({ name: \"Main\" }, async (vu) => {\n    await vu.get(\"/\");\n});\n\nexport default defineProject({\n    name: \"Open\",\n    profiles: { local: { default: true, http: { baseUrl: \"http://localhost\" } } },\n    tests: { load: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] } },\n});\n").unwrap();
        let imported = dispatch(&state, "har_import_project", &json!({"path": "shop.har", "manifest": "open/breaktest.config.ts", "flow": "shop", "options": {}})).unwrap();
        assert_eq!(imported["path"], json!(root.join("open/flows/shop.ts")));
        assert!(fs::read_to_string(&config).unwrap().contains("import { shop } from \"./flows/shop\";"));
        assert_eq!(accepted(&config), 2);
        assert!(dispatch(&state, "har_import_project", &json!({"path": "shop.har", "manifest": "open/breaktest.config.ts", "flow": "shop", "options": {}})).is_err());
        let source = root.join("scripts.jmx");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bt-import/tests/fixtures/untranslated.jmx");
        fs::copy(&fixture, &source).unwrap();
        fs::copy(fixture.with_file_name("customers.csv"), root.join("customers.csv")).unwrap();
        let old_main = fs::read_to_string(&config).unwrap();
        fs::write(&config, old_main.replacen("default: true, ", "", 1)).unwrap();
        let into = || dispatch(&state, "jmx_import", &json!({"path": "scripts.jmx", "manifest": "open/breaktest.config.ts"})).unwrap();
        let first = into();
        assert_eq!(first["path"], json!(config));
        assert_eq!(first["module"], json!(root.join("open/flows/jmx-scripts.ts")));
        let script = first["report"]["scripts"][0]["file"].as_str().unwrap();
        assert!(script.starts_with("scripts/jmx-scripts/"));
        assert!(root.join("open").join(script).is_file());
        assert!(fs::read_to_string(root.join("open/flows/jmx-scripts.ts")).unwrap().contains(script));
        let after = fs::read_to_string(&config).unwrap();
        assert!(after.contains("name: \"Open\"") && after.contains("flow: main") && after.contains("flow: shop"), "{old_main}\n{after}");
        assert!(root.join("open/data/jmx-scripts/customers.csv").is_file());
        assert_eq!(into()["module"], json!(root.join("open/flows/jmx-scripts-2.ts")));
        assert_eq!(accepted(&config), 2);
        let (_, resolved) = bt_agent::check::project(&config, Default::default(), &Default::default());
        let loaded = resolved.expect("merged project runs its TypeScript configuration");
        assert!(!loaded.diagnostics.iter().any(|issue| issue.severity == bt_plan::Severity::Error), "{:?}", loaded.diagnostics);
        let plan = loaded.plan.expect("merged plan");
        assert_eq!(plan.tests.len(), 4);
        assert!(plan.profiles["local"].default);
        assert!(!root.join("scripts-plan").exists());
        assert_eq!(fs::read(source).unwrap(), fs::read(fixture).unwrap());
        for project in ["har", "open", "shop-plan"] {
            for file in ["tsconfig.json", "breaktest.d.ts", "vars.d.ts", "native.d.ts"] {
                assert!(root.join(project).join(file).is_file(), "{project}/{file}");
            }
        }
        let custom = "{ \"files\": [\"breaktest.config.ts\"] }";
        fs::write(root.join("open/tsconfig.json"), custom).unwrap();
        for _ in 0..2 {
            dispatch(&state, "enable_editor_support", &json!({"dir":"open"})).unwrap();
        }
        assert_eq!(fs::read_to_string(root.join("open/tsconfig.json")).unwrap(), custom);
        assert!(root.join("open/node_modules/breaktest/index.d.ts").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn paths_cannot_escape_project() {
        let root = std::env::temp_dir().canonicalize().unwrap();
        assert!(confined(&root, "../escape", true).is_err());
        assert!(confined(&root, "/etc/passwd", false).is_err());
        assert!(
            confined(&root, "new/project/flow.ts", true)
                .unwrap()
                .starts_with(root)
        );
    }
}
