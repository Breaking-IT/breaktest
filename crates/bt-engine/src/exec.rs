//! Runs the steps of a flow for one virtual user.

use crate::http::{Client, Prepared, Response};
use crate::metrics::{Kind, Recorder, Sample};
use crate::program::*;
use bt_plan::model::OnError;
use bytes::Bytes;
use futures_util::StreamExt;
use http::HeaderValue;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Why an iteration ends early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abort {
    NextIteration,
    StopUser,
    StopTest,
}

/// A running transaction: what its steps add up to.
struct Tx {
    name: String,
    failed: Cell<bool>,
    sent: Cell<u64>,
    received: Cell<u64>,
}

/// What one virtual user owns.
pub struct User<'p> {
    pub program: &'p Program,
    pub vars: RefCell<Vec<Option<String>>>,
    pub client: Client,
    pub rng: RefCell<fastrand::Rng>,
    pub recorder: Rc<RefCell<Recorder>>,
    pub csv_cursors: RefCell<Vec<usize>>,
    pub on_error: OnError,
    /// Variables scripts created under names the plan does not use.
    pub extra: RefCell<std::collections::HashMap<String, String>>,
    /// The worker thread's script engine, shared by its users.
    pub scripts: Option<Rc<RefCell<crate::script::Engine>>>,
    pub id: u64,
    pub iteration: Cell<u64>,
    pub verbose: bool,
}

type Step<'a> = Pin<Box<dyn Future<Output = Result<(), Abort>> + 'a>>;

impl<'p> User<'p> {
    pub fn new(program: &'p Program, client: Client, recorder: Rc<RefCell<Recorder>>, on_error: OnError, scripts: Option<Rc<RefCell<crate::script::Engine>>>, id: u64, verbose: bool) -> User<'p> {
        User {
            program,
            vars: RefCell::new(vec![None; program.vars.len()]),
            client,
            rng: RefCell::new(fastrand::Rng::new()),
            recorder,
            csv_cursors: RefCell::new(vec![0; program.csv_sources]),
            on_error,
            extra: RefCell::new(std::collections::HashMap::new()),
            scripts,
            id,
            iteration: Cell::new(0),
            verbose,
        }
    }

    /// Runs a script for this user.
    fn script(&self, id: usize, request: Option<&RefCell<Prepared>>, response: Option<&Response>) -> Result<bool, String> {
        let engine = self.scripts.as_ref().ok_or("the plan has scripts but no script engine was started")?;
        let call = crate::script::Call { vars: &self.vars, extra: &self.extra, slots: &self.program.slots, request, response, user: self.id, iteration: self.iteration.get(), verbose: self.verbose };
        engine.borrow_mut().run(id, &call)
    }

    /// A script step or condition that failed is counted like a failed request, so it shows
    /// in the results.
    fn script_failed(&self, id: usize, error: &str, tx: Option<&Tx>) -> Result<(), Abort> {
        let name = format!("script: {}", self.program.scripts[id].name);
        self.recorder.borrow_mut().record(&Sample { source_path: None, kind: Kind::Request, name: &name, ok: false, elapsed: Duration::ZERO, latency: Duration::ZERO, connect: None, sent: 0, received: 0, status: 0, error: Some(error), parent: tx.map(|t| t.name.as_str()), detail: None });
        if let Some(tx) = tx {
            tx.failed.set(true);
        }
        match self.on_error {
            OnError::Continue => Ok(()),
            OnError::NextIteration => Err(Abort::NextIteration),
            OnError::StopUser => Err(Abort::StopUser),
            OnError::StopTest => Err(Abort::StopTest),
        }
    }

    pub fn set(&self, slot: usize, value: String) {
        self.vars.borrow_mut()[slot] = Some(value);
    }

    fn render(&self, tpl: &Tpl) -> String {
        tpl.render(&self.vars.borrow(), &self.program.vars)
    }

    pub async fn iteration(&self, steps: &'p [Node]) -> Result<(), Abort> {
        self.run(steps, None).await
    }

    fn pause_duration(&self, delay: &RuntimeDelay) -> Result<Duration, String> {
        match delay {
            RuntimeDelay::Static(d) => Ok(d.pick(&mut self.rng.borrow_mut())),
            RuntimeDelay::Template(t) => bt_plan::duration::parse(&self.render(t)),
            RuntimeDelay::Range { min, max, gaussian } => {
                let min = bt_plan::duration::parse(&self.render(min))?;
                let max = bt_plan::duration::parse(&self.render(max))?;
                if max < min { return Err("delay max must be at least min".into()); }
                let delay = if *gaussian { Delay::Gaussian(min, max) } else { Delay::Random(min, max) };
                Ok(delay.pick(&mut self.rng.borrow_mut()))
            }
        }
    }
    async fn pause(&self, delay: &RuntimeDelay, elapsed: Duration, tx: Option<&Tx>) -> Result<(), Abort> {
        match self.pause_duration(delay) {
            Ok(duration) => { if !self.verbose { tokio::time::sleep(duration.saturating_sub(elapsed)).await; } Ok(()) },
            Err(error) => {
                self.recorder.borrow_mut().record(&Sample { source_path: None, kind: Kind::Request, name: "Think time", parent: tx.map(|t| t.name.as_str()), detail: None, ok: false, elapsed: Duration::ZERO, latency: Duration::ZERO, connect: None, sent: 0, received: 0, status: 0, error: Some(&error) });
                if let Some(tx) = tx { tx.failed.set(true); }
                Err(Abort::StopTest)
            }
        }
    }

    fn run<'a>(&'a self, steps: &'a [Node], tx: Option<&'a Tx>) -> Step<'a> {
        Box::pin(async move {
            for node in steps {
                match node {
                    Node::Request(request) => self.request(request, tx).await?,
                    Node::Transaction { name, steps, source_path, delay, pacing } => {
                        let cycle_started = Instant::now();
                        if let Some(delay) = delay { self.pause(delay, Duration::ZERO, tx).await?; }
                        let inner = Tx { name: self.render(name), failed: Cell::new(false), sent: Cell::new(0), received: Cell::new(0) };
                        let started = Instant::now();
                        let result = self.run(steps, Some(&inner)).await;
                        self.recorder.borrow_mut().record(&Sample {
                            source_path: Some(source_path),
                            kind: Kind::Transaction,
                            name: &inner.name,
                            parent: None,
                            detail: None,
                            ok: !inner.failed.get(),
                            elapsed: started.elapsed(),
                            latency: Duration::ZERO,
                            connect: None,
                            sent: inner.sent.get(),
                            received: inner.received.get(),
                            status: 0,
                            error: None,
                        });
                        if let Some(outer) = tx {
                            outer.failed.set(outer.failed.get() || inner.failed.get());
                            outer.sent.set(outer.sent.get() + inner.sent.get());
                            outer.received.set(outer.received.get() + inner.received.get());
                        }
                        result?;
                        if let Some(pacing) = pacing { self.pause(pacing, cycle_started.elapsed(), tx).await?; }
                    }
                    Node::Parallel { max, steps } => {
                        let branches = steps.iter().map(|step| self.run(std::slice::from_ref(step), tx));
                        let results: Vec<Result<(), Abort>> = futures_util::stream::iter(branches).buffer_unordered(*max).collect().await;
                        for result in results {
                            result?;
                        }
                    }
                    Node::Repeat { count, steps } => {
                        let times = match count {
                            Count::Fixed(n) => *n,
                            Count::Dynamic(tpl) => self.render(tpl).trim().parse().unwrap_or(0),
                        };
                        for _ in 0..times {
                            self.run(steps, tx).await?;
                        }
                    }
                    Node::ForEach { items, slot, steps } => {
                        let values: Vec<String> = match items {
                            Items::Variable(source) => self.vars.borrow()[*source].as_deref().map(|v| v.lines().map(str::to_owned).collect()).unwrap_or_default(),
                            Items::List(list) => list.iter().map(|tpl| self.render(tpl)).collect(),
                        };
                        for value in values {
                            self.set(*slot, value);
                            self.run(steps, tx).await?;
                        }
                    }
                    Node::Think(delay) => self.pause(delay, Duration::ZERO, tx).await?,
                    Node::Csv(source) => {
                        let index = if source.shared {
                            source.cursor.fetch_add(1, Ordering::Relaxed)
                        } else {
                            let mut cursors = self.csv_cursors.borrow_mut();
                            cursors[source.id] += 1;
                            cursors[source.id] - 1
                        };
                        if index >= source.rows.len() && !source.recycle {
                            return Err(Abort::StopUser);
                        }
                        let row = &source.rows[index % source.rows.len()];
                        for (slot, value) in source.slots.iter().zip(row) {
                            self.set(*slot, value.clone());
                        }
                    }
                    Node::Set(pairs) => {
                        for (slot, tpl) in pairs {
                            let value = self.render(tpl);
                            self.set(*slot, value);
                        }
                    }
                    Node::Script(id) => {
                        if let Err(error) = self.script(*id, None, None) {
                            self.script_failed(*id, &error, tx)?;
                        }
                    }
                    Node::If { condition, then, otherwise } => match self.script(*condition, None, None) {
                        Ok(true) => self.run(then, tx).await?,
                        Ok(false) => self.run(otherwise, tx).await?,
                        Err(error) => self.script_failed(*condition, &error, tx)?,
                    },
                    Node::While { condition, max, steps } => {
                        for _ in 0..*max {
                            match self.script(*condition, None, None) {
                                Ok(true) => self.run(steps, tx).await?,
                                Ok(false) => break,
                                Err(error) => {
                                    self.script_failed(*condition, &error, tx)?;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        })
    }

    fn prepare(&self, request: &Request) -> Result<Prepared, String> {
        let vars = self.vars.borrow();
        let names = &self.program.vars;
        let target = request.url.render(&vars, names);
        let mut url = url::Url::parse(&target).map_err(|e| format!("`{target}` is not a valid URL: {e}"))?;
        if !request.query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (key, value) in &request.query {
                pairs.append_pair(key, &value.render(&vars, names));
            }
        }
        let mut headers = Vec::with_capacity(request.headers.len());
        for (name, value) in &request.headers {
            let text = value.render(&vars, names);
            headers.push((name.clone(), HeaderValue::from_str(&text).map_err(|_| format!("header `{name}` has a value that cannot be sent: {text:?}"))?));
        }
        // Text is sent in the request's character set: UTF-8 unless the plan names another.
        let encode = |text: String| -> Vec<u8> {
            match request.encoding {
                Some(encoding) => encoding.encode(&text).0.into_owned(),
                None => text.into_bytes(),
            }
        };
        let body = match &request.body {
            Body::None => Bytes::new(),
            Body::Text(tpl) => Bytes::from(encode(tpl.render(&vars, names))),
            Body::Json(json) => Bytes::from(encode(render_json(json, &vars, names).to_string())),
            Body::Form(fields) => {
                let mut form = Vec::new();
                for (key, value) in fields {
                    if !form.is_empty() {
                        form.push(b'&');
                    }
                    form_encode(&encode(key.clone()), &mut form);
                    form.push(b'=');
                    form_encode(&encode(value.render(&vars, names)), &mut form);
                }
                Bytes::from(form)
            }
            Body::File(bytes) => bytes.clone(),
            Body::Multipart { fields, files, browser_compatible } => {
                let boundary = format!("----BreakTestBoundary{:016x}", self.rng.borrow_mut().u64(..));
                let charset = request.charset.as_deref().unwrap_or("UTF-8");
                let mut out = Vec::with_capacity(files.iter().map(|f| f.bytes.len() + 256).sum::<usize>() + fields.len() * 128);
                for (name, value) in fields {
                    out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n", quote(name)).as_bytes());
                    if !browser_compatible {
                        out.extend_from_slice(format!("Content-Type: text/plain; charset={charset}\r\nContent-Transfer-Encoding: 8bit\r\n").as_bytes());
                    }
                    out.extend_from_slice(b"\r\n");
                    out.extend_from_slice(&encode(value.render(&vars, names)));
                    out.extend_from_slice(b"\r\n");
                }
                for upload in files {
                    let filename = upload.filename.render(&vars, names);
                    out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n", quote(&upload.name), quote(&filename), upload.content_type).as_bytes());
                    if !browser_compatible {
                        out.extend_from_slice(b"Content-Transfer-Encoding: binary\r\n");
                    }
                    out.extend_from_slice(b"\r\n");
                    out.extend_from_slice(&upload.bytes);
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
                headers.push((http::header::CONTENT_TYPE, HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}")).map_err(|_| "invalid multipart boundary".to_owned())?));
                Bytes::from(out)
            }
        };
        // Tell the server which character set the body is in, as a browser form does.
        if let (Some(charset), Body::Form(_) | Body::Text(_)) = (&request.charset, &request.body) {
            for (name, value) in headers.iter_mut() {
                if *name == http::header::CONTENT_TYPE && !value.as_bytes().windows(8).any(|w| w.eq_ignore_ascii_case(b"charset=")) {
                    if let Ok(with_charset) = HeaderValue::from_str(&format!("{}; charset={charset}", value.to_str().unwrap_or(""))) {
                        *value = with_charset;
                    }
                }
            }
        }
        // The first credentials whose URL prefix matches, filled in for this user.
        let credentials = self.program.auth.iter().find(|rule| url.as_str().starts_with(&rule.prefix)).map(|rule| crate::settings::Credentials {
            username: rule.username.render(&vars, names),
            password: rule.password.render(&vars, names),
            digest: rule.digest,
        });
        let version = request.version.map(|v| match v {
            bt_plan::model::HttpVersion::Http11 => crate::http::Versions::Http11,
            bt_plan::model::HttpVersion::Http2 => crate::http::Versions::Http2,
            bt_plan::model::HttpVersion::Http3 => crate::http::Versions::Http3,
            bt_plan::model::HttpVersion::Auto => crate::http::Versions::Auto,
        });
        Ok(Prepared { method: request.method.clone(), url, headers, body, keep_alive: request.keep_alive, connect_timeout: request.connect_timeout, version, credentials })
    }

    async fn request(&self, request: &Request, tx: Option<&Tx>) -> Result<(), Abort> {
        let name = self.render(&request.name);
        if self.verbose && self.recorder.borrow().json {
            println!("{}", serde_json::json!({"type": "requestStart", "name": name}));
        }
        let started = Instant::now();
        let limit = request.timeout.unwrap_or(self.program.response_timeout);
        // A validation run for the Studio keeps every response, to show it.
        let capture = self.verbose && self.recorder.borrow().json;
        let outcome = match self.prepare(request) {
            Ok(prepared) => {
                // `before` scripts can change the request that is about to be sent.
                let prepared = RefCell::new(prepared);
                let refused = request.before.iter().find_map(|id| self.script(*id, Some(&prepared), None).err());
                let mut prepared = prepared.into_inner();
                let result = match refused {
                    Some(error) => Err(error),
                    None => match tokio::time::timeout(limit, self.client.send(&mut prepared, request.needs_body || capture, request.follow_redirects)).await {
                        Ok(result) => result,
                        Err(_) => Err(format!("no complete response within {}", crate::metrics::human(limit))),
                    },
                };
                (result, Some(prepared))
            }
            Err(message) => (Err(message), None),
        };
        let (outcome, prepared) = outcome;
        let elapsed = started.elapsed();
        let (ok, error, response) = match outcome {
            Ok(response) => {
                let mut problems = self.evaluate(request, &response, elapsed);
                problems.extend(request.after.iter().filter_map(|id| self.script(*id, None, Some(&response)).err()));
                (problems.is_empty(), if problems.is_empty() { None } else { Some(problems.join("\n       ")) }, Some(response))
            }
            Err(message) => (false, Some(message), None),
        };
        let (sent, received) = response.as_ref().map(|r| (r.sent, r.received)).unwrap_or((0, 0));
        // The results store keeps what was sent and received for every failed request.
        let inspect = self.verbose && self.recorder.borrow().json;
        let texts = if (!ok && self.recorder.borrow().rows.is_some()) || inspect {
            let url = prepared.as_ref().map(|p| p.url.to_string()).unwrap_or_default();
            // What really went over the wire when the client kept it; otherwise put together
            // from what was prepared.
            let wire = response.as_ref().and_then(|r| r.wire.as_ref());
            let mut sent_headers = match wire {
                Some(wire) => wire.request.clone(),
                None => prepared.as_ref().map(|p| format!("{} {}\n", p.method, p.url)).unwrap_or_default(),
            };
            if wire.is_none() {
                for (header, value) in prepared.iter().flat_map(|p| p.headers.iter()) {
                    sent_headers.push_str(&format!("{header}: {}\n", value.to_str().unwrap_or("")));
                }
            }
            let mut received_headers = wire.map(|w| w.response.clone()).unwrap_or_default();
            if wire.is_none() {
                for (header, value) in response.iter().flat_map(|r| r.headers.iter()) {
                    received_headers.push_str(&format!("{header}: {}\n", value.to_str().unwrap_or("")));
                }
            }
            let body = response.as_ref().filter(|r| !r.body.is_empty()).map(|r| String::from_utf8_lossy(&r.body[..r.body.len().min(64 * 1024)]).into_owned());
            let sent_body = prepared.as_ref().filter(|p| !p.body.is_empty()).map(|p| String::from_utf8_lossy(&p.body[..p.body.len().min(64 * 1024)]).into_owned());
            let protocol = wire.map(|w| w.protocol).unwrap_or("");
            Some((url, sent_headers, received_headers, body, sent_body, protocol))
        } else {
            None
        };
        let message = error.as_deref().unwrap_or("");
        let detail = texts.as_ref().map(|(url, sent_headers, received_headers, body, sent_body, protocol)| bt_writer_db::ErrorDetail {
            url,
            assertions: if response.is_some() { message } else { "" },
            message: if response.is_some() { "" } else { message },
            request_headers: sent_headers,
            response_headers: received_headers,
            response_body: body.as_deref(),
            request_body: sent_body.as_deref(),
            protocol,
        });
        self.recorder.borrow_mut().record(&Sample {
            source_path: Some(&request.source_path),
            kind: Kind::Request,
            name: &name,
            parent: tx.map(|t| t.name.as_str()),
            detail: detail.as_ref(),
            ok,
            elapsed,
            latency: response.as_ref().map(|r| r.latency).unwrap_or(elapsed),
            connect: response.as_ref().and_then(|r| r.connect),
            sent,
            received,
            status: response.as_ref().map(|r| r.status).unwrap_or(0),
            error: error.as_deref(),
        });
        if let Some(tx) = tx {
            tx.sent.set(tx.sent.get() + sent);
            tx.received.set(tx.received.get() + received);
            if !ok {
                tx.failed.set(true);
            }
        }
        if ok {
            return Ok(());
        }
        match self.on_error {
            OnError::Continue => Ok(()),
            OnError::NextIteration => Err(Abort::NextIteration),
            OnError::StopUser => Err(Abort::StopUser),
            OnError::StopTest => Err(Abort::StopTest),
        }
    }

    /// Runs checks and extractors. Returns what failed, in the author's terms.
    fn evaluate(&self, request: &Request, response: &Response, elapsed: Duration) -> Vec<String> {
        let mut problems = Vec::new();
        let text = String::from_utf8_lossy(&response.body);
        let mut json: Option<Option<serde_json::Value>> = None;
        let mut parsed = |text: &str| json.get_or_insert_with(|| serde_json::from_str(text).ok()).clone();

        let checks_status = request.checks.iter().any(|c| !c.status.is_empty());
        if !checks_status && response.status >= 400 {
            problems.push(format!("status {}", response.status));
        }
        for check in &request.checks {
            if !check.status.is_empty() && !check.status.contains(&response.status) {
                let wanted = check.status.iter().map(u16::to_string).collect::<Vec<_>>().join(" or ");
                problems.push(format!("status {}, expected {wanted}", response.status));
            }
            if let Some(needle) = &check.contains {
                let needle = self.render(needle);
                if !text.contains(&needle) {
                    problems.push(format!("the body does not contain `{needle}`"));
                }
            }
            if let Some(needle) = &check.not_contains {
                let needle = self.render(needle);
                if text.contains(&needle) {
                    problems.push(format!("the body contains `{needle}`"));
                }
            }
            if let Some(regex) = &check.regex
                && !regex.is_match(&text) {
                    problems.push(format!("the body does not match `{}`", regex.as_str()));
                }
            if let Some(path) = &check.jsonpath {
                match parsed(&text) {
                    None => problems.push("the body is not JSON".to_owned()),
                    Some(value) => {
                        let found: Vec<String> = path.query(&value).all().into_iter().map(json_text).collect();
                        match &check.equals {
                            _ if found.is_empty() => problems.push(format!("`{path}` selects nothing")),
                            Some(expected) => {
                                let expected = self.render(expected);
                                if !found.contains(&expected) {
                                    problems.push(format!("`{path}` is `{}`, expected `{expected}`", found[0]));
                                }
                            }
                            None => {}
                        }
                    }
                }
            }
            if let Some(limit) = check.max_duration
                && elapsed > limit {
                    problems.push(format!("took {}, limit {}", crate::metrics::human(elapsed), crate::metrics::human(limit)));
                }
            if let Some(limit) = check.max_size
                && response.received > limit {
                    problems.push(format!("received {} bytes, limit {limit}", response.received));
                }
        }

        for extractor in &request.extract {
            let header_text;
            let text = match extractor.input {
                bt_plan::model::ExtractInput::Body => text.as_ref(),
                bt_plan::model::ExtractInput::ResponseHeaders => {
                    header_text = response.headers.iter().filter_map(|(name,value)| value.to_str().ok().map(|v| format!("{name}: {v}\r\n"))).collect::<String>();
                    &header_text
                }
            };
            let found: Vec<String> = match &extractor.source {
                Source::Regex(regex, group) => regex.captures_iter(&text).filter_map(|c| c.get(*group).map(|m| m.as_str().to_owned())).collect(),
                Source::JsonPath(path) => match parsed(&text) {
                    Some(value) => path.query(&value).all().into_iter().map(json_text).collect(),
                    None => Vec::new(),
                },
                Source::Css(selector, attribute) => {
                    let document = scraper::Html::parse_document(&text);
                    document.select(selector).filter_map(|node| match attribute {
                        Some(name) => node.value().attr(name.as_str()).map(str::to_owned),
                        None => Some(node.text().collect::<String>()),
                    }).collect()
                },
                Source::Header(name) => response.headers.get_all(name).iter().filter_map(|v| v.to_str().ok().map(str::to_owned)).collect(),
                Source::Boundary(left, right) => {
                    let mut out = Vec::new();
                    let mut rest: &str = &text;
                    while let Some(start) = rest.find(left.as_str()) {
                        let after = &rest[start + left.len()..];
                        match after.find(right.as_str()) {
                            Some(end) => {
                                out.push(after[..end].to_owned());
                                rest = &after[end + right.len()..];
                            }
                            None => break,
                        }
                    }
                    out
                }
            };
            let chosen = match extractor.which {
                _ if found.is_empty() => None,
                Which::First => found.into_iter().next(),
                Which::Random => {
                    let index = self.rng.borrow_mut().usize(0..found.len());
                    found.into_iter().nth(index)
                }
                Which::Nth(n) => found.into_iter().nth(n - 1),
                Which::All => Some(found.join("\n")),
            };
            match chosen.or_else(|| extractor.default.as_ref().map(|d| self.render(d))) {
                Some(value) => self.set(extractor.slot, value),
                None => problems.push(format!("extractor `{}` found nothing", self.program.vars[extractor.slot])),
            }
        }
        problems
    }
}

/// Form encoding of already-encoded bytes: letters, digits and `*-._` stay, a space becomes
/// `+`, everything else `%XX`.
fn form_encode(bytes: &[u8], out: &mut Vec<u8>) {
    for &byte in bytes {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(byte),
            b' ' => out.push(b'+'),
            _ => out.extend_from_slice(format!("%{byte:02X}").as_bytes()),
        }
    }
}

/// A name or file name inside a quoted multipart parameter, escaped as browsers do.
fn quote(text: &str) -> String {
    text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A")
}

fn json_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn render_json(json: &Json, vars: &[Option<String>], names: &[String]) -> serde_json::Value {
    match json {
        Json::Literal(value) => value.clone(),
        Json::Text(tpl) => serde_json::Value::String(tpl.render(vars, names)),
        Json::Array(items) => serde_json::Value::Array(items.iter().map(|j| render_json(j, vars, names)).collect()),
        Json::Object(fields) => serde_json::Value::Object(fields.iter().map(|(k, j)| (k.clone(), render_json(j, vars, names))).collect()),
    }
}
