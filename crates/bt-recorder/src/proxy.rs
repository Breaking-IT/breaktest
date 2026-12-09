//! The recording proxy: `bt record`.
//!
//! A browser (or any client) set to use the proxy sends its traffic through it. Plain HTTP is
//! forwarded as is; HTTPS (`CONNECT`) is opened with a certificate for the host signed by a
//! local certificate authority, kept in `~/.bt/recorder-ca/`. Clients speak
//! HTTP/1.1 or HTTP/2 (ALPN), and the proxy speaks to the server in whatever it offers.
//!
//! Every exchange with an included host is kept, with its timing, as a HAR entry. Transaction
//! markers come from the control endpoints (`/__bt/transaction?name=…` on the proxy port, as
//! Studio sends them, or `http://bt.recorder/transaction?name=…` through the proxy). When the
//! recording stops, the entries go through the HAR import, so grouping, parallel waves, header
//! profiles, think times and correlation are the same as for a recorded HAR file.

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body as HttpBody, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, TcpStream};

type Body = Full<Bytes>;
type ProxyBody = http_body_util::combinators::UnsyncBoxBody<Bytes, hyper::Error>;
fn full(bytes: Bytes) -> ProxyBody {
    Full::new(bytes)
        .map_err(|never| match never {})
        .boxed_unsync()
}

pub const DEFAULT_CA_DAYS: u16 = 365;
/// A CA with less validity left than this is replaced instead of reused.
const REUSE_MARGIN: time::Duration = time::Duration::hours(1);
/// Longest validity of a per-host certificate.
const LEAF_LIFETIME: time::Duration = time::Duration::days(365);

/// What to record and how.
#[derive(Debug, Clone)]
pub struct ProxyOptions {
    /// Collect incremental request updates for a live monitor.
    pub monitor_requests: bool,
    /// Local IPv4 address to listen on.
    pub listen_address: Ipv4Addr,
    /// Port to listen on; 0 picks a free one.
    pub port: u16,
    /// Hosts to record (a name, or a suffix starting with a dot); all when empty.
    pub include: Vec<String>,
    /// Hosts not to record, and whose HTTPS is passed through without being opened.
    pub exclude: Vec<String>,
    /// Folder of the certificate authority.
    pub ca_dir: PathBuf,
    /// Lifetime of a new recording authority, in days.
    pub ca_days: u16,
    /// Check the recorded servers' certificates against the public certificate authorities.
    /// Off by default, as in JMeter and NeoLoad: test servers with self-signed or private-CA
    /// certificates are recorded as they are.
    pub verify_upstream: bool,
    /// Stop on Ctrl+C instead of ending the process (the command line).
    pub stop_on_interrupt: bool,
}

impl ProxyOptions {
    pub fn new(port: u16) -> ProxyOptions {
        ProxyOptions {
            monitor_requests: false,
            listen_address: Ipv4Addr::LOCALHOST,
            port,
            include: Vec::new(),
            exclude: Vec::new(),
            ca_dir: default_ca_dir(),
            ca_days: DEFAULT_CA_DAYS,
            verify_upstream: false,
            stop_on_interrupt: false,
        }
    }
}

/// `~/.bt/recorder-ca`.
pub fn default_ca_dir() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
    home.join(".bt").join("recorder-ca")
}

fn matches(host: &str, pattern: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let pattern = pattern.trim().to_ascii_lowercase();
    match pattern
        .strip_prefix('.')
        .or_else(|| pattern.strip_prefix("*."))
    {
        Some(suffix) => host == suffix || host.ends_with(&format!(".{suffix}")),
        None => host == pattern,
    }
}

/// Whether exchanges with `host` are recorded.
pub fn recorded(options: &ProxyOptions, host: &str) -> bool {
    !options.exclude.iter().any(|p| matches(host, p))
        && (options.include.is_empty() || options.include.iter().any(|p| matches(host, p)))
}

// ---------------------------------------------------------------------------------------------
// Certificate authority

/// The local certificate authority: its certificate (to trust in the browser) and signing key.
pub struct Authority {
    cert: Vec<u8>,
    cert_path: PathBuf,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
    expires: time::OffsetDateTime,
    leaves: Mutex<HashMap<String, Arc<rustls::ServerConfig>>>,
}

/// Days since 1970-01-01 to (year, month, day).
fn civil(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    ((yoe + era * 400 + i64::from(m <= 2)) as i32, m, d)
}

fn key_id(key: &rcgen::KeyPair) -> String {
    rcgen::CertificateParams::default().key_identifier(key)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn public_path(dir: &Path, key: &rcgen::KeyPair) -> PathBuf {
    dir.join(format!("breaktest-{}.cer", key_id(key)))
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().expect("certificate directory"))
        .map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    temp.persist(path)
        .map_err(|e| format!("cannot save {}: {e}", path.display()))?;
    Ok(())
}

impl Authority {
    /// True once less than [`REUSE_MARGIN`] of validity is left: too little to start a recording on.
    pub fn expired(&self) -> bool {
        self.expires - REUSE_MARGIN <= time::OffsetDateTime::now_utc()
    }

    pub fn cert_path(&self) -> &Path {
        &self.cert_path
    }

    pub fn load_or_create(dir: &Path, days: u16) -> Result<Self, String> {
        if !(1..=365).contains(&days) {
            return Err("Recording certificate lifetime must be between 1 and 365 days".into());
        }
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let private = dir.join(".breaktest-private");
        let builder = &mut std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
        match builder.create(&private) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.to_string()),
            _ => {}
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(private.join("lock"))
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        let identity = private.join("authority.pem");
        if let Some(bundle) = read_optional(&identity)?
            && let Ok(parts) = pem::parse_many(&bundle)
        {
            let cert = parts.iter().find(|p| p.tag() == "CERTIFICATE");
            let key = parts.iter().find(|p| p.tag() == "PRIVATE KEY");
            if let (Some(cert), Some(key)) = (cert, key)
                && let Some(authority) =
                    Self::restore(dir, cert.contents(), pem::encode(key).as_bytes())
            {
                authority.export()?;
                return Ok(authority);
            }
        }
        // Earlier versions used a PEM pair directly inside the certificate folder.
        if let (Some(cert), Some(key)) = (
            read_optional(&dir.join("ca.pem"))?,
            read_optional(&dir.join("ca-key.pem"))?,
        ) && let Ok(cert) = pem::parse(cert)
            && let Some(authority) = Self::restore(dir, cert.contents(), &key)
        {
            authority.export()?;
            return Ok(authority);
        }
        Self::generate(dir, days, &identity)
    }

    fn restore(dir: &Path, der: &[u8], key_pem: &[u8]) -> Option<Self> {
        use rcgen::PublicKeyData;
        let (rest, cert) = x509_parser::parse_x509_certificate(der).ok()?;
        let key = rcgen::KeyPair::from_pem(std::str::from_utf8(key_pem).ok()?).ok()?;
        if !rest.is_empty()
            || !cert.validity().is_valid()
            || !cert.is_ca()
            || cert.subject() != cert.issuer()
            || cert.verify_signature(None).is_err()
            || cert
                .key_usage()
                .ok()?
                .is_some_and(|usage| !usage.value.key_cert_sign())
            || cert.public_key().raw != key.subject_public_key_info()
        {
            return None;
        }
        let expires = cert.validity().not_after.to_datetime();
        if expires - REUSE_MARGIN <= time::OffsetDateTime::now_utc() {
            return None;
        }
        let cert_path = public_path(dir, &key);
        let issuer = rcgen::Issuer::from_ca_cert_der(&der.into(), key).ok()?;
        Some(Self {
            cert: der.to_vec(),
            cert_path,
            issuer,
            expires,
            leaves: Mutex::default(),
        })
    }

    fn export(&self) -> Result<(), String> {
        if std::fs::read(&self.cert_path).ok().as_ref() != Some(&self.cert) {
            atomic_write(&self.cert_path, &self.cert)?;
        }
        Ok(())
    }

    fn generate(dir: &Path, days: u16, identity: &Path) -> Result<Self, String> {
        let key = rcgen::KeyPair::generate().map_err(|e| e.to_string())?;
        let mut params = rcgen::CertificateParams::default();
        let id = key_id(&key);
        params.distinguished_name.push(
            rcgen::DnType::CommonName,
            format!("BreakTest Recorder {id}"),
        );
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Constrained(0));
        params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
        let now = time::OffsetDateTime::now_utc();
        let expires = now + time::Duration::days(i64::from(days));
        params.not_before = now - time::Duration::minutes(5);
        params.not_after = expires;
        let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
        let bundle = format!("{}{}", cert.pem(), key.serialize_pem());
        atomic_write(identity, bundle.as_bytes())?;
        let authority = Self {
            cert: cert.der().to_vec(),
            cert_path: public_path(dir, &key),
            issuer: rcgen::Issuer::new(params, key),
            expires,
            leaves: Mutex::default(),
        };
        authority.export()?;
        Ok(authority)
    }

    /// When a per-host certificate made at `now` expires. Apple platforms refuse server
    /// certificates valid for more than 825 days, even from a trusted local root, and a CA from an
    /// earlier version can last ten years, so the leaf is capped on its own.
    fn leaf_not_after(&self, now: time::OffsetDateTime) -> time::OffsetDateTime {
        self.expires.min(now + LEAF_LIFETIME)
    }

    /// A TLS server configuration with a certificate for `host`, made once per host.
    fn server_config(&self, host: &str) -> Result<Arc<rustls::ServerConfig>, String> {
        if let Some(config) = self.leaves.lock().map_err(|e| e.to_string())?.get(host) {
            return Ok(config.clone());
        }
        let mut params =
            rcgen::CertificateParams::new(vec![host.to_owned()]).map_err(|e| e.to_string())?;
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, host);
        params.use_authority_key_identifier_extension = true;
        params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        params.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyEncipherment,
        ];
        let now = time::OffsetDateTime::now_utc();
        params.not_before = now - time::Duration::minutes(5);
        params.not_after = self.leaf_not_after(now);
        let leaf_key = rcgen::KeyPair::generate().map_err(|e| e.to_string())?;
        let leaf = params
            .signed_by(&leaf_key, &self.issuer)
            .map_err(|e| e.to_string())?;
        let chain = vec![leaf.der().clone()];
        let private = rustls::pki_types::PrivateKeyDer::try_from(leaf_key.serialize_der())
            .map_err(|e| e.to_string())?;
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(chain, private)
        .map_err(|e| e.to_string())?;
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let config = Arc::new(config);
        self.leaves
            .lock()
            .map_err(|e| e.to_string())?
            .insert(host.to_owned(), config.clone());
        Ok(config)
    }
}

// ---------------------------------------------------------------------------------------------
// Recording state

mod activity;
pub use activity::RequestUpdate;
mod sse;
mod websocket;

struct RecordedEntry {
    started: Instant,
    entry: Value,
}

struct Shared {
    options: ProxyOptions,
    authority: Arc<Authority>,
    client: Arc<rustls::ClientConfig>,
    entries: Mutex<Vec<RecordedEntry>>,
    activity: Option<Mutex<activity::Activity>>,
    /// Current transaction: id and name.
    transaction: Mutex<Option<(u32, String)>>,
    marks: std::sync::atomic::AtomicU32,
    stop: tokio::sync::Notify,
    stopped: std::sync::atomic::AtomicBool,
}

/// A running recording.
pub struct Recording {
    shared: Arc<Shared>,
    pub address: SocketAddr,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recording {
    /// Starts recording a new transaction; later exchanges belong to it.
    pub fn mark(&self, name: &str) {
        mark(&self.shared, name);
    }

    /// Whether a control request, Ctrl+C or [`Recording::stopper`] ended the recording.
    pub fn stopped(&self) -> bool {
        self.shared
            .stopped
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn requests(&self) -> usize {
        self.shared.entries.lock().map(|e| e.len()).unwrap_or(0)
    }

    pub fn request_detail(
        &self,
        id: usize,
        revision: Option<usize>,
    ) -> Result<Option<Value>, String> {
        let log = self
            .shared
            .activity
            .as_ref()
            .ok_or("Request monitor is unavailable")?;
        let detail = log.lock().unwrap().detail(id, revision)?;
        Ok(detail.map(|detail| detail.snapshot()))
    }

    pub fn request_updates(&self, cursor: usize) -> Vec<RequestUpdate> {
        self.shared
            .activity
            .as_ref()
            .map(|log| log.lock().unwrap().since(cursor))
            .unwrap_or_default()
    }

    pub fn ca_path(&self) -> &Path {
        &self.shared.authority.cert_path
    }

    /// Stops listening and waits for the proxy to end; returns the recording as HAR text.
    pub fn stop(mut self) -> String {
        self.shared
            .stopped
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.shared.stop.notify_waiters();
        self.shared.stop.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // Stream observers use entry indices while recording, so order only the final HAR.
        let mut entries = self
            .shared
            .entries
            .lock()
            .map(|mut e| std::mem::take(&mut *e))
            .unwrap_or_default();
        entries.sort_by_key(|e| e.started);
        har(&entries.into_iter().map(|e| e.entry).collect::<Vec<_>>())
    }

    /// Blocks until a control request (`/__bt/stop`) stops the recording, then returns it.
    pub fn wait(self) -> String {
        while !self
            .shared
            .stopped
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        self.stop()
    }

    /// A handle that can stop the recording from another thread (Ctrl+C).
    pub fn stopper(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = self.shared.clone();
        move || {
            shared
                .stopped
                .store(true, std::sync::atomic::Ordering::SeqCst);
            shared.stop.notify_waiters();
            shared.stop.notify_one();
        }
    }
}

fn mark(shared: &Shared, name: &str) {
    let id = shared
        .marks
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        + 1;
    let name = if name.trim().is_empty() {
        format!("{id:02}_Transaction")
    } else {
        name.trim().to_owned()
    };
    if let Ok(mut current) = shared.transaction.lock() {
        if let Some(activity) = &shared.activity {
            activity.lock().unwrap().mark(&name);
        }
        *current = Some((id, name));
    }
}

/// The HAR text of recorded entries.
pub fn har(entries: &[Value]) -> String {
    serde_json::to_string_pretty(&json!({"log": {"version": "1.2", "creator": {"name": "bt record", "version": bt_plan::VERSION}, "entries": entries}})).unwrap_or_default()
}

fn client_config(verify: bool) -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    let mut config = if !verify {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
            .with_no_client_auth()
    } else {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        builder.with_root_certificates(roots).with_no_client_auth()
    };
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Starts the proxy on its own thread; returns once it listens.
pub fn start(options: ProxyOptions) -> Result<Recording, String> {
    start_with_authority(options, None)
}

/// Reuse the certificate opened during setup, including when retrying a failed bind.
pub fn start_with_authority(
    options: ProxyOptions,
    prepared: Option<Arc<Authority>>,
) -> Result<Recording, String> {
    let endpoint = SocketAddr::from((options.listen_address, options.port));
    let std_listener = std::net::TcpListener::bind(endpoint)
        .map_err(|e| format!("cannot listen on {endpoint}: {e}"))?;
    std_listener
        .set_nonblocking(true)
        .map_err(|e| e.to_string())?;
    let address = std_listener.local_addr().map_err(|e| e.to_string())?;
    let authority = match prepared {
        Some(authority) if !authority.expired() => authority,
        Some(_) => return Err("The prepared certificate has expired or expires within the hour. Reopen the certificate folder to prepare a new one.".into()),
        None => Arc::new(Authority::load_or_create(&options.ca_dir, options.ca_days)?),
    };
    let client = client_config(options.verify_upstream)?;
    let shared = Arc::new(Shared {
        activity: options.monitor_requests.then(Mutex::default),
        options,
        authority,
        client,
        entries: Mutex::default(),
        transaction: Mutex::default(),
        marks: Default::default(),
        stop: tokio::sync::Notify::new(),
        stopped: Default::default(),
    });
    let inner = shared.clone();
    let thread = std::thread::Builder::new()
        .name("bt-record".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("a runtime");
            runtime.block_on(async move {
                let listener = TcpListener::from_std(std_listener).expect("listener");
                let interrupt = inner.options.stop_on_interrupt;
                loop {
                    tokio::select! {
                        _ = inner.stop.notified() => break,
                        _ = tokio::signal::ctrl_c(), if interrupt => {
                            inner.stopped.store(true, std::sync::atomic::Ordering::SeqCst);
                            break;
                        }
                        accepted = listener.accept() => {
                            let Ok((stream, _)) = accepted else { continue };
                            let shared = inner.clone();
                            tokio::spawn(async move { serve_plain(shared, stream).await });
                        }
                    }
                    if inner.stopped.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                }
            });
            runtime.shutdown_timeout(std::time::Duration::from_millis(500));
        })
        .map_err(|e| e.to_string())?;
    Ok(Recording {
        shared,
        address,
        thread: Some(thread),
    })
}

// ---------------------------------------------------------------------------------------------
// Serving

async fn serve_plain(shared: Arc<Shared>, stream: TcpStream) {
    let service = hyper::service::service_fn(move |request| {
        let shared = shared.clone();
        async move { Ok::<_, std::convert::Infallible>(handle(shared, request, None).await) }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades()
        .await;
}

fn text_response(status: StatusCode, text: impl Into<String>) -> Response<ProxyBody> {
    Response::builder()
        .status(status)
        .header("content-type", "text/plain; charset=utf-8")
        .body(full(Bytes::from(text.into())))
        .expect("response")
}

/// `/__bt/...` on the proxy itself, or any path on `http://bt.recorder/`.
fn control(shared: &Shared, path: &str, query: &str) -> Response<ProxyBody> {
    let parameter = |name: &str| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    match path.trim_start_matches("/__bt").trim_matches('/') {
        "transaction" => {
            mark(shared, &parameter("name"));
            text_response(StatusCode::OK, "transaction started\n")
        }
        "stop" => {
            shared
                .stopped
                .store(true, std::sync::atomic::Ordering::SeqCst);
            shared.stop.notify_waiters();
            shared.stop.notify_one();
            text_response(StatusCode::OK, "recording stopped\n")
        }
        "ca.cer" => Response::builder()
            .header("cache-control", "no-store")
            .header("content-type", "application/x-x509-ca-cert")
            .header(
                "content-disposition",
                "attachment; filename=breaktest-recorder.cer",
            )
            .body(full(Bytes::copy_from_slice(&shared.authority.cert)))
            .expect("response"),
        "ca.pem" => Response::builder()
            .header("cache-control", "no-store")
            .header("content-type", "application/x-pem-file")
            .header(
                "content-disposition",
                "attachment; filename=\"breaktest-recorder-ca.pem\"",
            )
            .body(full(Bytes::from(pem::encode(&pem::Pem::new(
                "CERTIFICATE",
                shared.authority.cert.clone(),
            )))))
            .expect("response"),
        "status" | "" => {
            let current = shared
                .transaction
                .lock()
                .ok()
                .and_then(|t| t.as_ref().map(|(_, n)| n.clone()));
            let requests = shared.entries.lock().map(|e| e.len()).unwrap_or(0);
            Response::builder()
                .header("content-type", "application/json")
                .body(full(Bytes::from(
                    json!({"requests": requests, "transaction": current}).to_string(),
                )))
                .expect("response")
        }
        other => text_response(
            StatusCode::NOT_FOUND,
            format!("unknown recorder command `{other}`\n"),
        ),
    }
}

/// Handles one request. `tunnel` is the host and port of the `CONNECT` it came through.
async fn handle(
    shared: Arc<Shared>,
    request: Request<Incoming>,
    tunnel: Option<(String, u16, bool)>,
) -> Response<ProxyBody> {
    if request.method() == Method::CONNECT {
        return connect(shared, request);
    }
    let uri = request.uri().clone();
    let (scheme, host, port) = match (&tunnel, uri.host()) {
        (Some((host, port, secure)), _) => {
            (if *secure { "https" } else { "http" }, host.clone(), *port)
        }
        (None, Some(host)) => {
            let https = matches!(uri.scheme_str(), Some("https" | "wss"));
            (
                if https { "https" } else { "http" },
                host.to_owned(),
                uri.port_u16().unwrap_or(if https { 443 } else { 80 }),
            )
        }
        (None, None) => return control(&shared, uri.path(), uri.query().unwrap_or("")),
    };
    if host.eq_ignore_ascii_case("bt.recorder") {
        return control(&shared, uri.path(), uri.query().unwrap_or(""));
    }
    let upgrading = request
        .headers()
        .get("upgrade")
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"));
    let (transaction, pending) = {
        // Keep the live divider and the transaction saved in the HAR on the same boundary.
        let current = shared.transaction.lock().unwrap();
        let pending = shared.activity.as_ref().map(|log| {
            let authority = uri.authority().map(|a| a.to_string()).unwrap_or_else(|| {
                if port == if scheme == "https" { 443 } else { 80 } {
                    host.clone()
                } else {
                    format!("{host}:{port}")
                }
            });
            let protocol = match (upgrading, scheme) {
                (true, "https") => "wss",
                (true, _) => "ws",
                _ => scheme,
            };
            let path = uri.path_and_query().map_or("/", |p| p.as_str());
            activity::Pending::start(
                log,
                request.method().as_str(),
                format!("{protocol}://{authority}{path}"),
                recorded(&shared.options, &host).then_some(request.headers()),
            )
        });
        (current.clone(), pending)
    };
    let result = if upgrading {
        websocket::upgrade(
            shared.clone(),
            request,
            scheme == "https",
            &host,
            port,
            pending.as_ref(),
            transaction,
        )
        .await
    } else {
        forward(
            &shared,
            request,
            scheme,
            &host,
            port,
            pending.as_ref(),
            transaction,
        )
        .await
    };
    let response = match result {
        Ok(response) => response,
        Err(error) => {
            let message = format!("bt record could not reach {scheme}://{host}:{port}: {error}\n");
            let response = text_response(StatusCode::BAD_GATEWAY, &message);
            if let Some(pending) = &pending {
                pending.response_headers(response.headers());
                pending.response_body(&Bytes::from(message));
            }
            response
        }
    };
    if let Some(pending) = pending {
        pending.finish(
            response.status().as_u16(),
            response.body().size_hint().exact(),
        );
    }
    response
}

/// `CONNECT host:port`: open the TLS tunnel with our own certificate, or pass it through for an
/// excluded host.
fn connect(shared: Arc<Shared>, request: Request<Incoming>) -> Response<ProxyBody> {
    let authority = request
        .uri()
        .authority()
        .map(|a| a.to_string())
        .unwrap_or_default();
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h.trim_matches(['[', ']']).to_owned(),
            p.parse().unwrap_or(443),
        ),
        None => (authority.clone(), 443),
    };
    tokio::spawn(async move {
        let Ok(upgraded) = hyper::upgrade::on(request).await else {
            return;
        };
        let mut client = TokioIo::new(upgraded);
        if !recorded(&shared.options, &host) {
            // Not recorded: a plain tunnel, so certificate pinning and other protocols still work.
            let pending = shared
                .activity
                .as_ref()
                .map(|log| activity::Pending::start(log, "CONNECT", authority, None));
            if let Ok(mut server) = TcpStream::connect((host.as_str(), port)).await {
                if let Some(pending) = pending {
                    pending.finish(200, None);
                }
                let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
            }
            return;
        }
        // Browsers and WebSocket clients also tunnel plain ws:// via CONNECT.
        use tokio::io::AsyncBufReadExt;
        let mut client = tokio::io::BufReader::new(client);
        if client.fill_buf().await.is_ok_and(|b| b.starts_with(b"G")) {
            let service = hyper::service::service_fn(move |request| {
                let shared = shared.clone();
                let tunnel = Some((host.clone(), port, false));
                async move { Ok::<_, std::convert::Infallible>(handle(shared, request, tunnel).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(client), service)
                .with_upgrades()
                .await;
            return;
        }
        let Ok(config) = shared.authority.server_config(&host) else {
            return;
        };
        let Ok(tls) = tokio_rustls::TlsAcceptor::from(config).accept(client).await else {
            return;
        };
        let tunnel = Some((host.clone(), port, true));
        let service = hyper::service::service_fn(move |request| {
            let shared = shared.clone();
            let tunnel = tunnel.clone();
            async move { Ok::<_, std::convert::Infallible>(handle(shared, request, tunnel).await) }
        });
        let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
            .serve_connection_with_upgrades(TokioIo::new(tls), service)
            .await;
    });
    Response::new(full(Bytes::new()))
}

const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "proxy-connection",
    "keep-alive",
    "proxy-authorization",
    "proxy-authenticate",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn strip_hop_by_hop(headers: &mut http::HeaderMap) {
    for name in HOP_BY_HOP {
        headers.remove(name);
    }
}

fn iso_time(ms: u128) -> String {
    let seconds = (ms / 1000) as i64;
    let (y, m, d) = civil(seconds.div_euclid(86_400));
    let rest = seconds.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        ms % 1000
    )
}

fn post_data(mime: &str, body: &[u8]) -> Value {
    match std::str::from_utf8(body) {
        Ok(text) if !text.contains('\0') => json!({"mimeType": mime, "text": text}),
        _ => json!({"mimeType": mime, "text": base64(body), "_encoding": "base64"}),
    }
}

fn header_list(headers: &http::HeaderMap) -> Vec<Value> {
    headers
        .iter()
        .map(|(n, v)| json!({"name": n.as_str(), "value": String::from_utf8_lossy(v.as_bytes())}))
        .collect()
}

/// The body as the server meant it: decompressed per `Content-Encoding`.
fn decoded(body: &[u8], encoding: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    match encoding.trim().to_ascii_lowercase().as_str() {
        "" | "identity" => return Some(body.to_vec()),
        "gzip" | "x-gzip" => flate2::read::MultiGzDecoder::new(body)
            .read_to_end(&mut out)
            .ok()?,
        "deflate" => flate2::read::ZlibDecoder::new(body)
            .read_to_end(&mut out)
            .ok()?,
        "br" => brotli::Decompressor::new(body, 4096)
            .read_to_end(&mut out)
            .ok()?,
        _ => return None,
    };
    Some(out)
}

async fn forward(
    shared: &Arc<Shared>,
    request: Request<Incoming>,
    scheme: &str,
    host: &str,
    port: u16,
    pending: Option<&activity::Pending<'_>>,
    transaction: Option<(u32, String)>,
) -> Result<Response<ProxyBody>, String> {
    let started = Instant::now();
    let started_wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let (mut parts, body) = request.into_parts();
    let body = body.collect().await.map_err(|e| e.to_string())?.to_bytes();
    if let Some(pending) = pending {
        pending.request_body(&body);
    }
    let path = parts
        .uri
        .path_and_query()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_else(|| "/".into());
    let default_port = if scheme == "https" { 443 } else { 80 };
    let authority = if port == default_port {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    };
    let url = format!("{scheme}://{authority}{path}");
    strip_hop_by_hop(&mut parts.headers);
    let headers = &parts.headers;

    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|e| e.to_string())?;
    let upstream = if scheme == "https" {
        let name =
            rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|e| e.to_string())?;
        let tls = tokio_rustls::TlsConnector::from(shared.client.clone())
            .connect(name, tcp)
            .await
            .map_err(|e| e.to_string())?;
        let h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
        send(
            TokioIo::new(tls),
            h2,
            &parts.method,
            &url,
            &path,
            &authority,
            headers,
            body.clone(),
        )
        .await?
    } else {
        send(
            TokioIo::new(tcp),
            false,
            &parts.method,
            &url,
            &path,
            &authority,
            headers,
            body.clone(),
        )
        .await?
    };
    let (upstream, incoming) = upstream.into_parts();
    let status = upstream.status;
    let version = if upstream.version == http::Version::HTTP_2 {
        "h2"
    } else {
        "http/1.1"
    };
    let response_headers = upstream.headers;
    if let Some(pending) = pending {
        pending.response_headers(&response_headers);
    }
    let content_type = response_headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if status == StatusCode::OK && bt_plan::sse::is_event_stream(content_type) {
        if let Some(pending) = pending {
            pending.streaming();
        }
        let stream = if recorded(&shared.options, host) {
            let index = sse::record_open(
                shared,
                &parts,
                &url,
                host,
                &body,
                transaction,
                started_wall,
                started,
                version,
                &response_headers,
            );
            let encoding = response_headers
                .get("content-encoding")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            sse::observe(incoming, shared.clone(), index, encoding)
        } else {
            incoming.boxed_unsync()
        };
        let mut response = Response::new(stream);
        *response.headers_mut() = response_headers;
        strip_hop_by_hop(response.headers_mut());
        return Ok(response);
    }
    let response_body = incoming
        .collect()
        .await
        .map_err(|e| e.to_string())?
        .to_bytes();
    if let Some(pending) = pending {
        pending.response_body(&response_body);
    }
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;

    if recorded(&shared.options, host) {
        let request_type = headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let response_type = response_headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let encoding = response_headers
            .get("content-encoding")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let content = match decoded(&response_body, &encoding).map(String::from_utf8) {
            Some(Ok(text)) => {
                json!({"size": response_body.len(), "mimeType": response_type, "text": text})
            }
            _ => {
                json!({"size": response_body.len(), "mimeType": response_type, "text": base64(&response_body), "encoding": "base64"})
            }
        };
        let mut request_json = json!({"method": parts.method.as_str(), "url": url, "httpVersion": format!("{:?}", parts.version), "headers": header_list(headers), "queryString": [], "cookies": [], "headersSize": -1, "bodySize": body.len()});
        if !body.is_empty() {
            request_json["postData"] = post_data(&request_type, &body);
        }
        let location = response_headers
            .get("location")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let mut entry = json!({
            "startedDateTime": iso_time(started_wall),
            "time": elapsed,
            "serverIPAddress": host,
            "request": request_json,
            "response": {"status": status.as_u16(), "statusText": status.canonical_reason().unwrap_or(""), "httpVersion": version, "headers": header_list(&response_headers), "cookies": [], "content": content, "redirectURL": location, "headersSize": -1, "bodySize": response_body.len()},
            "cache": {},
            "timings": {"send": 0, "wait": elapsed, "receive": 0},
        });
        if let Some((id, name)) = transaction {
            entry["_breaktest"] = json!({"transactionId": id.to_string(), "transactionName": name});
        }
        if let Ok(mut entries) = shared.entries.lock() {
            entries.push(RecordedEntry { started, entry });
        }
    }

    let mut builder = Response::builder().status(status);
    let mut out_headers = response_headers;
    strip_hop_by_hop(&mut out_headers);
    if let Some(headers) = builder.headers_mut() {
        *headers = out_headers;
    }
    builder.body(full(response_body)).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
async fn send<IO>(
    io: IO,
    h2: bool,
    method: &Method,
    url: &str,
    path: &str,
    authority: &str,
    headers: &http::HeaderMap,
    body: Bytes,
) -> Result<Response<Incoming>, String>
where
    IO: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let mut headers = headers.clone();
    let response = if h2 {
        headers.remove("host");
        let mut request = Request::builder()
            .method(method.clone())
            .uri(url)
            .version(http::Version::HTTP_2)
            .body(Full::new(body))
            .map_err(|e| e.to_string())?;
        *request.headers_mut() = headers;
        let (mut sender, connection) =
            hyper::client::conn::http2::handshake(TokioExecutor::new(), io)
                .await
                .map_err(|e| e.to_string())?;
        tokio::spawn(connection);
        sender
            .send_request(request)
            .await
            .map_err(|e| e.to_string())?
    } else {
        if !headers.contains_key("host") {
            headers.insert(
                "host",
                http::HeaderValue::from_str(authority).map_err(|e| e.to_string())?,
            );
        }
        let mut request = Request::builder()
            .method(method.clone())
            .uri(path)
            .body(Full::new(body))
            .map_err(|e| e.to_string())?;
        *request.headers_mut() = headers;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(io)
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(connection);
        sender
            .send_request(request)
            .await
            .map_err(|e| e.to_string())?
    };
    Ok(response)
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handshake of the recorder's upstream client with a self-signed server for localhost.
    fn self_signed_handshake(verify: bool) -> Result<(), rustls::Error> {
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let server = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![made.cert.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der())),
        )
        .unwrap();
        let mut client = rustls::ClientConnection::new(
            client_config(verify).unwrap(),
            "localhost".try_into().unwrap(),
        )
        .unwrap();
        let mut server = rustls::ServerConnection::new(Arc::new(server)).unwrap();
        while client.is_handshaking() {
            let mut wire = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut wire).unwrap();
            }
            server.read_tls(&mut wire.as_slice()).unwrap();
            if server.process_new_packets().is_err() {
                // The client's alert follows: its error is the one to report.
                let mut wire = Vec::new();
                while server.wants_write() {
                    server.write_tls(&mut wire).unwrap();
                }
                client.read_tls(&mut wire.as_slice()).unwrap();
                client.process_new_packets()?;
                return Err(rustls::Error::General("server failed".into()));
            }
            let mut wire = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut wire).unwrap();
            }
            client.read_tls(&mut wire.as_slice()).unwrap();
            client.process_new_packets()?;
        }
        Ok(())
    }

    /// Recording accepts any server certificate by default; `--verify-tls` checks it.
    #[test]
    fn upstream_certificates_are_checked_only_when_asked() {
        assert!(self_signed_handshake(false).is_ok());
        let refused = self_signed_handshake(true).unwrap_err();
        assert!(
            format!("{refused:?}").contains("UnknownIssuer"),
            "{refused:?}"
        );
    }

    #[test]
    fn leaves_of_a_long_lived_legacy_ca_stay_within_a_year() {
        let dir = tempfile::tempdir().unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::default();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let now = time::OffsetDateTime::now_utc();
        params.not_after = now + time::Duration::days(3650);
        std::fs::write(
            dir.path().join("ca.pem"),
            params.self_signed(&key).unwrap().pem(),
        )
        .unwrap();
        std::fs::write(dir.path().join("ca-key.pem"), key.serialize_pem()).unwrap();
        let authority = Authority::load_or_create(dir.path(), 365).unwrap();
        assert!(
            authority.expires > now + time::Duration::days(3000),
            "the legacy CA is reused"
        );
        assert_eq!(authority.leaf_not_after(now), now + LEAF_LIFETIME);
        // A CA ending sooner bounds its leaves.
        let soon = now + time::Duration::days(10);
        let short = Authority {
            expires: soon,
            ..authority
        };
        assert_eq!(short.leaf_not_after(now), soon);
        assert!(short.server_config("shop.example.com").is_ok());
    }

    #[test]
    fn host_filters_take_names_and_suffixes() {
        let mut options = ProxyOptions::new(0);
        assert!(recorded(&options, "anything.example"));
        options.include = vec![".example.com".into()];
        options.exclude = vec!["cdn.example.com".into()];
        assert!(recorded(&options, "example.com") && recorded(&options, "shop.example.com"));
        assert!(!recorded(&options, "cdn.example.com") && !recorded(&options, "example.org"));
    }

    #[test]
    fn times_and_base64_are_written_as_har_expects() {
        assert_eq!(iso_time(1_794_470_400_123), "2026-11-12T08:00:00.123Z");
        assert_eq!(base64(b"hello"), "aGVsbG8=");
        assert_eq!(base64(&[0, 255, 7, 8]), "AP8HCA==");
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
    }
}
