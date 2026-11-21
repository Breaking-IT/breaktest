//! Monitoring has a tenant/time lifecycle independent of load-test bundles.
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

struct Worker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(root: &Path) -> std::io::Result<Self> {
        let mut child = Command::new("python3")
            .arg("/usr/lib/breaktest/monitoring/worker.py")
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        Ok(Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        })
    }

    fn call(&mut self, meta: &Value, body: &[u8]) -> std::io::Result<Value> {
        serde_json::to_writer(&mut self.input, meta)?;
        self.input.write_all(b"\n")?;
        self.input.write_all(body)?;
        self.input.flush()?;
        let mut line = Vec::new();
        self.output
            .by_ref()
            .take(96 << 20)
            .read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Err(std::io::Error::other("monitoring worker disconnected"));
        }
        Ok(serde_json::from_slice(&line)?)
    }
}
// A long historical query for one tenant should leave ingestion capacity for others.
static WORKERS: [Mutex<Option<Worker>>; 6] = [const { Mutex::new(None) }; 6];
static NEXT_READER: AtomicUsize = AtomicUsize::new(0);

pub fn dispatch(
    root: &Path,
    path: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
    admin: bool,
    token: &str,
    readonly: bool,
) -> Result<Value, String> {
    let mut meta = if let Some(route) = path.strip_prefix("/monitoring/") {
        if !admin {
            return Err("403 monitoring admin required".into());
        }
        let (cid, action) = route.split_once('/').ok_or("400 monitoring route")?;
        if !matches!(
            action,
            "trend"
                | "scenario-trend"
                | "query"
                | "initialize"
                | "start"
                | "complete"
                | "screenshot"
                | "retention"
        ) {
            return Err("404 monitoring operation".into());
        }
        json!({"customer":cid,"action":action})
    } else {
        let parts: Vec<_> = token.split('.').collect();
        if parts.len() != 4 || parts[0] != "smdb" || parts[2].len() != 36 || parts[3].len() != 64 {
            return Err("403 invalid monitoring token".into());
        }
        let (scope, signature) = token
            .rsplit_once('.')
            .ok_or("403 invalid monitoring token")?;
        let key = std::env::var("BREAKTEST_DB_ADMIN_TOKEN")
            .map_err(|_| "503 missing storage credentials")?;
        let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes())
            .map_err(|_| "503 storage credentials")?;
        mac.update(scope.as_bytes());
        mac.verify_slice(&hex::decode(signature).map_err(|_| "403 invalid monitoring token")?)
            .map_err(|_| "403 invalid monitoring token")?;
        json!({"customer":parts[1],"run":parts[2],"action":"ingest","path":path,
               "hash":hex::encode(Sha256::digest(token.as_bytes())),
               "headers":{"content-encoding":headers.get("content-encoding").map_or("identity", String::as_str),
                          "content-type":headers.get("content-type")}})
    };
    let cid = meta["customer"].as_str().unwrap_or_default();
    if cid.len() != 24 || !cid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("400 invalid monitoring customer".into());
    }
    if readonly
        && !matches!(
            meta["action"].as_str(),
            Some("trend" | "scenario-trend" | "query" | "screenshot")
        )
    {
        return Err("403 storage is read-only".into());
    }
    if meta["action"] == "trend" {
        return crate::engine::monitor_trend::query(root, cid, body);
    }
    let lane = if matches!(
        meta["action"].as_str(),
        Some("scenario-trend" | "query" | "screenshot")
    ) {
        NEXT_READER.fetch_add(1, Ordering::Relaxed) % 4
    } else {
        4 + usize::from(Sha256::digest(cid.as_bytes())[0]) % 2
    };
    meta["size"] = json!(body.len());
    let mut guard = WORKERS[lane].lock().map_err(|_| "503 monitoring worker")?;
    if guard.is_none() {
        *guard = Some(Worker::start(root).map_err(|_| "503 monitoring worker unavailable")?);
    }
    match guard.as_mut().unwrap().call(&meta, body) {
        Ok(mut value) if value.get("value").is_some() => Ok(value["value"].take()),
        Ok(value) => Err(value["error"]
            .as_str()
            .unwrap_or("503 monitoring error")
            .to_owned()),
        Err(_) => {
            *guard = None;
            Err("503 monitoring worker disconnected".into())
        }
    }
}
