//! The store of recordings: for every request made from a recording, what was sent and what
//! came back when it was recorded, kept beside the plan and found by the request's `rec` id.
//! The format is described in `docs/RECORDED-STORE.md`. The engine never reads the store.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Version of the file format, written in every recording.
pub const VERSION: u32 = 1;
/// A text body up to this size is kept in the recording's JSON file; a larger one, and every
/// binary body, goes to a file of its own beside it.
pub const INLINE_LIMIT: usize = 64 * 1024;
/// A body larger than this is not stored; the recording says how large it was.
pub const BODY_LIMIT: usize = 8 * 1024 * 1024;

/// Where the recordings of a plan are: `recorded/` in a project folder (one with a
/// `breaktest.config.ts`), `<name>.recorded/` beside a single plan file (`shop.ts` has
/// `shop.recorded/`). A project that already has the store `breaktest.config.recorded/` of
/// earlier versions keeps using it.
pub fn dir_for(plan: &Path) -> PathBuf {
    let plan = bt_plan::load::resolve(plan);
    let folder = plan.parent().map(Path::to_path_buf).unwrap_or_default();
    let typescript = plan
        .file_name()
        .is_some_and(|name| name == bt_plan::typescript::MANIFEST);
    if typescript {
        let earlier = folder.join("breaktest.config.recorded");
        return if earlier.is_dir() && !folder.join("recorded").exists() {
            earlier
        } else {
            folder.join("recorded")
        };
    }
    let stem = plan
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "plan".into());
    folder.join(format!("{stem}.recorded"))
}

/// Whether `id` can name a recording: what a request's `id` may be.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    pub version: u32,
    pub id: String,
    /// The file the recording came from, by name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// When the request started, as the recording has it (ISO 8601).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub started_at: String,
    pub request: Request,
    pub response: Response,
    /// Milliseconds per phase (`total`, `blocked`, `dns`, `connect`, `ssl`, `send`, `wait`,
    /// `receive`); a phase the recording does not have is left out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub timings: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub web_socket_messages: Vec<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub web_socket_messages_truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_sent_events: Vec<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub server_sent_events_truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub http_version: String,
    /// One `Name: value` per header, in the recorded order.
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub status: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub status_text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub http_version: String,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
}

/// A body, decoded (not compressed). Exactly one of `text`, `file` and `omitted` is set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Body {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mime_type: String,
    /// Size in bytes.
    pub size: u64,
    /// The body, when it is text of at most [`INLINE_LIMIT`] bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The file beside the recording that holds the body's bytes (`<id>.response.body`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Why the body is not stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<String>,
    /// The bytes of `file`: set by [`from_har`] and by [`load`], never written in the JSON.
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
}

impl Body {
    /// A body from its bytes: text stays in the recording when it is small enough.
    pub fn new(mime_type: &str, bytes: Vec<u8>) -> Body {
        let size = bytes.len() as u64;
        let mime_type = mime_type.to_owned();
        if bytes.len() > BODY_LIMIT {
            return Body {
                mime_type,
                size,
                omitted: Some(format!("larger than {} MiB", BODY_LIMIT / 1024 / 1024)),
                ..Default::default()
            };
        }
        if bytes.len() <= INLINE_LIMIT && !bytes.contains(&0) {
            return match String::from_utf8(bytes) {
                Ok(text) => Body {
                    mime_type,
                    size,
                    text: Some(text),
                    ..Default::default()
                },
                Err(error) => Body {
                    mime_type,
                    size,
                    bytes: Some(error.into_bytes()),
                    ..Default::default()
                },
            };
        }
        Body {
            mime_type,
            size,
            bytes: Some(bytes),
            ..Default::default()
        }
    }

    /// The body as text, when it is text: from the recording or from its file.
    pub fn as_text(&self) -> Option<&str> {
        match (&self.text, &self.bytes) {
            (Some(text), _) => Some(text),
            (None, Some(bytes)) if !bytes.contains(&0) => std::str::from_utf8(bytes).ok(),
            _ => None,
        }
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}

fn headers(list: &Value) -> Vec<String> {
    list.as_array()
        .map(|h| {
            h.iter()
                .map(|x| format!("{}: {}", text(&x["name"]), text(&x["value"])))
                .collect()
        })
        .unwrap_or_default()
}

/// The recordings of the entries a HAR import made requests from: `recorded` pairs each `rec`
/// id with the index of its entry in the HAR's `log.entries` (`har::Converted::recorded`).
pub fn from_har(root: &Value, recorded: &[(String, usize)], source: &str) -> Vec<Recording> {
    let entries = root["log"]["entries"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    recorded
        .iter()
        .filter_map(|(id, index)| {
            entries
                .get(*index)
                .map(|entry| recording(id, entry, source))
        })
        .collect()
}

fn recording(id: &str, entry: &Value, source: &str) -> Recording {
    let (request, response) = (&entry["request"], &entry["response"]);
    let post = &request["postData"];
    let request_body = post
        .is_object()
        .then(|| {
            let mime = text(&post["mimeType"]);
            match post["text"].as_str().filter(|t| !t.is_empty()) {
                Some(sent) if post["_encoding"] == "base64" => {
                    crate::har::base64_decode(sent).map(|bytes| Body::new(&mime, bytes))
                }
                Some(sent) => Some(Body::new(&mime, sent.as_bytes().to_vec())),
                // A form the recording kept only as parameters.
                None => post["params"]
                    .as_array()
                    .filter(|p| !p.is_empty())
                    .map(|params| {
                        let lines: Vec<String> = params
                            .iter()
                            .map(|p| match p["fileName"].as_str() {
                                Some(file) => format!("{}=@{file}", text(&p["name"])),
                                None => format!("{}={}", text(&p["name"]), text(&p["value"])),
                            })
                            .collect();
                        Body::new(&mime, lines.join("\n").into_bytes())
                    }),
            }
        })
        .flatten();
    let content = &response["content"];
    let mime = text(&content["mimeType"]);
    let response_body = match content["text"].as_str() {
        Some(raw)
            if content["encoding"]
                .as_str()
                .is_some_and(|e| e.eq_ignore_ascii_case("base64")) =>
        {
            Some(match crate::har::base64_decode(raw) {
                Some(bytes) => Body::new(&mime, bytes),
                None => Body {
                    mime_type: mime,
                    size: content["size"].as_u64().unwrap_or(0),
                    omitted: Some("the recording's base64 cannot be read".into()),
                    ..Default::default()
                },
            })
        }
        Some(raw) if !raw.is_empty() => Some(Body::new(&mime, raw.as_bytes().to_vec())),
        // Browsers leave out bodies they no longer have; the size is still worth knowing.
        _ => content["size"]
            .as_u64()
            .filter(|size| *size > 0)
            .map(|size| Body {
                mime_type: mime,
                size,
                omitted: Some("not in the recording".into()),
                ..Default::default()
            }),
    };
    let mut timings = BTreeMap::new();
    if let Some(total) = entry["time"].as_f64().filter(|t| *t >= 0.0) {
        timings.insert("total".to_owned(), total);
    }
    for phase in [
        "blocked", "dns", "connect", "ssl", "send", "wait", "receive",
    ] {
        if let Some(ms) = entry["timings"][phase].as_f64().filter(|t| *t >= 0.0) {
            timings.insert(phase.to_owned(), ms);
        }
    }
    Recording {
        version: VERSION,
        id: id.to_owned(),
        source: source.to_owned(),
        started_at: text(&entry["startedDateTime"]),
        request: Request {
            method: text(&request["method"]).to_ascii_uppercase(),
            url: text(&request["url"]),
            http_version: text(&request["httpVersion"]),
            headers: headers(&request["headers"]),
            body: request_body,
        },
        response: Response {
            status: response["status"].as_u64().unwrap_or(0) as u16,
            status_text: text(&response["statusText"]),
            http_version: text(&response["httpVersion"]),
            headers: headers(&response["headers"]),
            body: response_body,
        },
        timings,
        server_sent_events: entry["_serverSentEvents"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        server_sent_events_truncated: entry["_serverSentEventsTruncated"] == true,
        web_socket_messages: entry["_webSocketMessages"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        web_socket_messages_truncated: entry["_webSocketMessagesTruncated"]
            .as_bool()
            .unwrap_or(false),
    }
}

/// The files of recordings, by name in the store folder: `<id>.json`, and `<id>.request.body`
/// or `<id>.response.body` for a body kept outside it.
pub fn files(recordings: &[Recording]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    for recording in recordings {
        if !valid_id(&recording.id) {
            return Err(format!("`{}` cannot name a recording", recording.id));
        }
        let mut stored = recording.clone();
        for (body, side) in [
            (&mut stored.request.body, "request"),
            (&mut stored.response.body, "response"),
        ] {
            if let Some(body) = body
                && let Some(bytes) = body.bytes.take()
            {
                let name = format!("{}.{side}.body", recording.id);
                body.file = Some(name.clone());
                out.push((name, bytes));
            }
        }
        let mut json = serde_json::to_string_pretty(&stored)
            .map_err(|e| format!("cannot write recording {}: {e}", recording.id))?;
        json.push('\n');
        out.push((format!("{}.json", recording.id), json.into_bytes()));
    }
    Ok(out)
}

/// Writes `bytes` to `target` whole or not at all: to a temporary name beside it first, then
/// renamed over it.
pub fn write_file(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = target.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let written =
        std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, target));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        format!("cannot write {}: {e}", target.display())
    })
}

/// The body files a recording of `id` can have.
fn side_files(id: &str) -> [String; 2] {
    [format!("{id}.request.body"), format!("{id}.response.body")]
}

/// Writes recordings into the store folder `dir`, creating it, replacing recordings with the
/// same ids. A body file the new recording no longer uses (its body is inline now) is removed.
pub fn save(dir: &Path, recordings: &[Recording]) -> Result<(), String> {
    if recordings.is_empty() {
        return Ok(());
    }
    let files = files(recordings)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for (name, bytes) in &files {
        write_file(&dir.join(name), bytes)?;
    }
    for recording in recordings {
        for side in side_files(&recording.id) {
            if !files.iter().any(|(name, _)| *name == side) {
                let stale = dir.join(&side);
                if stale.is_file() {
                    std::fs::remove_file(&stale)
                        .map_err(|e| format!("cannot remove {}: {e}", stale.display()))?;
                }
            }
        }
    }
    Ok(())
}

/// What [`add`] wrote, so a caller whose next step fails can take it back.
#[derive(Debug, Default)]
pub struct Added {
    dir: PathBuf,
    files: Vec<PathBuf>,
    made_dir: bool,
}

impl Added {
    /// Removes the files that were added, and the store folder when the add made it and it is
    /// empty again. Nothing that was there before is touched.
    pub fn undo(self) {
        for file in self.files.iter().rev() {
            let _ = std::fs::remove_file(file);
        }
        if self.made_dir {
            let _ = std::fs::remove_dir(&self.dir);
        }
    }
}

/// Adds new recordings to the store folder `dir`, creating it. Refuses, before writing
/// anything, when a file it would write is already there: an import never replaces a
/// recording. When a write fails, what was written so far is removed again.
pub fn add(dir: &Path, recordings: &[Recording]) -> Result<Added, String> {
    let mut added = Added {
        dir: dir.to_path_buf(),
        ..Default::default()
    };
    if recordings.is_empty() {
        return Ok(added);
    }
    let files = files(recordings)?;
    for recording in recordings {
        for name in
            std::iter::once(format!("{}.json", recording.id)).chain(side_files(&recording.id))
        {
            let target = dir.join(&name);
            if target.exists() {
                return Err(format!(
                    "{} already exists; the import would overwrite it",
                    target.display()
                ));
            }
        }
    }
    added.made_dir = !dir.exists();
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for (name, bytes) in &files {
        let target = dir.join(name);
        if let Err(error) = write_file(&target, bytes) {
            added.undo();
            return Err(error);
        }
        added.files.push(target);
    }
    Ok(added)
}

/// Every id the store folder `dir` has a file for, a recording or not: ids a new recording must
/// not take.
pub fn taken(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = name
                .strip_suffix(".json")
                .or_else(|| name.strip_suffix(".request.body"))
                .or_else(|| name.strip_suffix(".response.body"))?;
            Some(id.to_owned())
        })
        .collect()
}

/// Whether `<id>.json` in `dir` is a recording of this store: it reads as one, in this
/// version of the format, under its own id. Other JSON files in the folder are not.
fn is_recording(dir: &Path, id: &str) -> bool {
    valid_id(id)
        && std::fs::read(dir.join(format!("{id}.json")))
            .ok()
            .and_then(|json| serde_json::from_slice::<Recording>(&json).ok())
            .is_some_and(|r| r.version == VERSION && r.id == id)
}

/// Reads the recording `id` with the bodies it keeps in files of their own.
pub fn load(dir: &Path, id: &str) -> Result<Recording, String> {
    if !valid_id(id) {
        return Err(format!("`{id}` cannot name a recording"));
    }
    let file = dir.join(format!("{id}.json"));
    let json = std::fs::read_to_string(&file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let mut recording: Recording = serde_json::from_str(&json)
        .map_err(|e| format!("{} is not a recording: {e}", file.display()))?;
    if recording.version > VERSION {
        return Err(format!(
            "{} is written in format {}, newer than this version reads ({VERSION})",
            file.display(),
            recording.version
        ));
    }
    for (body, side) in [
        (&mut recording.request.body, "request"),
        (&mut recording.response.body, "response"),
    ] {
        if let Some(body) = body
            && body.file.is_some()
        {
            // The name is always the id's own: a recording cannot point anywhere else.
            let side_file = dir.join(format!("{id}.{side}.body"));
            match std::fs::read(&side_file) {
                Ok(bytes) => body.bytes = Some(bytes),
                Err(e) => body.omitted = Some(format!("cannot read {}: {e}", side_file.display())),
            }
        }
    }
    Ok(recording)
}

/// The ids of the recordings in `dir` with the bytes each takes on disk, by id. Only files
/// that are recordings count (see `is_recording`), and a body file only with its recording.
pub fn stored(dir: &Path) -> BTreeMap<String, u64> {
    let mut out: BTreeMap<String, u64> = BTreeMap::new();
    let mut sides: Vec<(String, u64)> = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if let Some(id) = name
            .strip_suffix(".json")
            .filter(|id| is_recording(dir, id))
        {
            *out.entry(id.to_owned()).or_default() += size;
        } else if let Some(id) = name
            .strip_suffix(".request.body")
            .or_else(|| name.strip_suffix(".response.body"))
        {
            sides.push((id.to_owned(), size));
        }
    }
    for (id, size) in sides {
        if let Some(total) = out.get_mut(&id) {
            *total += size;
        }
    }
    out
}

/// Removes recordings and their body files; the folder goes with its last file. A file named
/// like a recording that is not one is left alone. Returns how many recordings were removed.
pub fn remove(dir: &Path, ids: &[String]) -> Result<usize, String> {
    let mut removed = 0;
    for id in ids {
        if !valid_id(id) {
            return Err(format!("`{id}` cannot name a recording"));
        }
        if !is_recording(dir, id) {
            continue;
        }
        let file = dir.join(format!("{id}.json"));
        std::fs::remove_file(&file)
            .map_err(|e| format!("cannot remove {}: {e}", file.display()))?;
        for side in side_files(id) {
            let _ = std::fs::remove_file(dir.join(side));
        }
        removed += 1;
    }
    // Only an empty folder goes.
    let _ = std::fs::remove_dir(dir);
    Ok(removed)
}

/// How the store and the plan fit together.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The store folder.
    pub dir: String,
    /// Recordings in the store: id and bytes on disk.
    pub stored: Vec<(String, u64)>,
    /// Recordings no request of the plan names.
    pub orphaned: Vec<String>,
    /// Ids requests name that have no recording.
    pub missing: Vec<String>,
    /// Ids more than one request names.
    pub shared: Vec<String>,
}

/// Compares the store in `dir` with the `rec` ids the plan's requests carry (`used`, one per
/// request, so an id two requests share is there twice).
pub fn status(dir: &Path, used: &[String]) -> Status {
    let stored = stored(dir);
    let names: BTreeSet<&String> = used.iter().collect();
    let mut counts: BTreeMap<&String, usize> = BTreeMap::new();
    for id in used {
        *counts.entry(id).or_default() += 1;
    }
    Status {
        dir: dir.to_string_lossy().into_owned(),
        orphaned: stored
            .keys()
            .filter(|id| !names.contains(id))
            .cloned()
            .collect(),
        missing: names
            .iter()
            .filter(|id| !stored.contains_key(**id))
            .map(|id| (*id).clone())
            .collect(),
        shared: counts
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(id, _)| id.clone())
            .collect(),
        stored: stored.into_iter().collect(),
    }
}
