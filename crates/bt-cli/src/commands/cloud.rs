//! Cloud packages are normal .btz projects. Resolve and authorize each invocation
//! before consulting the cache, then run in an isolated folder (not the cache).
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};
use tempfile::{NamedTempFile, TempDir};
use url::Url;

type Result<T> = std::result::Result<T, String>;

#[derive(clap::Args, Default)]
pub(super) struct Source {
    /// Stream run results to Cloud independently of where the scenario was loaded.
    #[arg(long, env = "BT_CLOUD_ENABLED")]
    pub cloud: bool,
    /// Fail if Cloud result delivery fails.
    #[arg(long, env = "BT_CLOUD_REQUIRED")]
    pub cloud_required: bool,
    /// Cloud instance base URL. Authenticate with BT_CLOUD_TOKEN.
    #[arg(long, env = "BT_CLOUD_URL")]
    pub cloud_url: Option<String>,
    /// Project name or ID. Omit for the token's project or Cloud default.
    #[arg(long, env = "BT_CLOUD_PROJECT")]
    pub cloud_project: Option<String>,
    /// Stable scenario name for a local project.
    #[arg(long, env = "BT_CLOUD_SCENARIO")]
    pub cloud_scenario: Option<String>,
    /// Environment label for the run.
    #[arg(long, env = "BT_CLOUD_ENVIRONMENT")]
    pub cloud_environment: Option<String>,
    /// Publish this local project with all packed files and configuration inputs.
    #[arg(long, env="BT_CLOUD_UPLOAD_SCENARIO", num_args=0..=1, require_equals=true, default_missing_value="true", action=clap::ArgAction::Set, default_value_t=false)]
    pub cloud_upload_scenario: bool,
    /// Bypass the local package cache. Cloud authorization is always checked.
    #[arg(long, env = "BT_CLOUD_NO_CACHE")]
    pub no_cache: bool,
    #[arg(skip)]
    pub version: Option<String>,
    #[arg(skip)]
    pub scenario_id: Option<String>,
}

#[derive(clap::Args)]
pub struct Cloud {
    /// Cloud instance base URL. Authenticate with BT_CLOUD_TOKEN.
    #[arg(long, alias = "cloud-url", env = "BT_CLOUD_URL", global = true)]
    url: Option<String>,
    /// Name or ID of the Cloud project.
    #[arg(long, alias = "cloud-project", env = "BT_CLOUD_PROJECT", global = true)]
    project: Option<String>,
    /// Always download the requested package.
    #[arg(long, env = "BT_CLOUD_NO_CACHE", global = true)]
    no_cache: bool,
    #[command(subcommand)]
    action: Action,
}

#[derive(clap::Subcommand)]
enum Action {
    /// List accessible projects as JSON.
    Projects,
    /// List scenarios in the selected project as JSON.
    Scenarios,
    /// Show the selected scenario and version as JSON.
    Show { uri: String },
    /// List available versions as JSON.
    Versions { uri: String },
    /// Download a verified cloud://[project/]scenario[@version] archive.
    Pull {
        uri: String,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Publish a local project or complete .btz archive. Never includes runtime --secret bindings.
    Push {
        path: PathBuf,
        #[arg(long, alias = "cloud-scenario", env = "BT_CLOUD_SCENARIO")]
        scenario: Option<String>,
        #[arg(long)]
        test: Option<String>,
        #[arg(long)]
        param_file: Option<PathBuf>,
        #[arg(long = "param")]
        parameters: Vec<String>,
    },
}

impl Cloud {
    pub fn run(self) -> ExitCode {
        match self.execute() {
            Ok(data) => {
                println!("{data:#}");
                ExitCode::SUCCESS
            }
            Err(error) => super::failed(error),
        }
    }

    fn execute(self) -> Result<Value> {
        let mut source = Source {
            cloud_url: self.url,
            cloud_project: self.project,
            no_cache: self.no_cache,
            ..Default::default()
        };
        let client = Client::new(&source)?;
        let mut query = Query::default();
        match self.action {
            Action::Projects => client.get("/api/cli/projects"),
            Action::Scenarios => {
                query.add("project", source.cloud_project.as_deref());
                client.get(&query.path(""))
            }
            Action::Push {
                path,
                scenario,
                test,
                param_file,
                parameters,
            } => {
                source.cloud_scenario = scenario;
                let inputs = crate::parameters::load(param_file.as_deref(), &parameters)?;
                source.publish(&client, &path, &inputs, test.as_deref())
            }
            Action::Show { uri } => client.get(&source.reference(&uri)?.path("/show")),
            Action::Versions { uri } => client.get(&source.reference(&uri)?.path("/versions")),
            Action::Pull { uri, output } => {
                let (metadata, bytes) = source.download(&client, &uri)?;
                save(&output, &bytes, false)
                    .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
                Ok(metadata)
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Client {
    base: String,
    token: String,
    http: ureq::Agent,
}

impl Client {
    pub fn new(source: &Source) -> Result<Self> {
        let base = base_url(
            source
                .cloud_url
                .as_deref()
                .ok_or("set --cloud-url or BT_CLOUD_URL")?,
        )?;
        let token = std::env::var("BT_CLOUD_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
            .ok_or("set BT_CLOUD_TOKEN to a Cloud API token")?;
        let http = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .max_redirects(0)
                .timeout_connect(Some(Duration::from_secs(8)))
                .timeout_global(Some(Duration::from_secs(20)))
                .build(),
        );
        Ok(Self { base, token, http })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base, path.trim_start_matches('/'))
    }

    fn request(&self, path: &str, body: Option<(&str, &[u8])>, binary: bool) -> Result<Vec<u8>> {
        self.send(path, body, binary).map_err(request_error)
    }

    pub fn register(&self, data: &Value) -> Result<Option<Value>> {
        let bytes = data.to_string();
        self.control("/api/external-runs", bytes.as_bytes())
    }

    /// Finalization is idempotent. Replay the same verdict after a lost response,
    /// but never retry registration, which creates a new run.
    pub fn finish(&self, path: &str, data: &Value) -> Result<()> {
        let bytes = data.to_string();
        for delay_ms in [0, 250, 1000] {
            std::thread::sleep(Duration::from_millis(delay_ms));
            if self.control(path, bytes.as_bytes())?.is_some() {
                return Ok(());
            }
        }
        Err("Cloud did not acknowledge the final verdict".into())
    }

    fn control(&self, path: &str, bytes: &[u8]) -> Result<Option<Value>> {
        match self.send(path, Some(("application/json", bytes)), false) {
            Ok(reply) => parse(&reply).map(Some),
            Err(
                ureq::Error::StatusCode(500..=599)
                | ureq::Error::ConnectionFailed
                | ureq::Error::Timeout(_)
                | ureq::Error::HostNotFound
                | ureq::Error::Io(_),
            ) => Ok(None),
            Err(e) => Err(request_error(e)),
        }
    }

    fn send(
        &self,
        path: &str,
        body: Option<(&str, &[u8])>,
        binary: bool,
    ) -> std::result::Result<Vec<u8>, ureq::Error> {
        let auth = format!("Bearer {}", self.token);
        let url = self.url(path);
        let result = match body {
            Some((mime, bytes)) => self
                .http
                .post(url)
                .header("Authorization", auth)
                .content_type(mime)
                .config()
                .timeout_global(Some(Duration::from_secs(if binary { 300 } else { 20 })))
                .build()
                .send(bytes),
            None => self
                .http
                .get(url)
                .header("Authorization", auth)
                .config()
                .timeout_global(Some(Duration::from_secs(if binary { 300 } else { 20 })))
                .build()
                .call(),
        };
        let mut response = result?;
        if !response.status().is_success() {
            return Err(ureq::Error::StatusCode(response.status().as_u16()));
        }
        let limit = if binary && body.is_none() {
            bt_plan::archive::MAX_TOTAL
        } else {
            16 * 1024 * 1024
        };
        response.body_mut().with_config().limit(limit).read_to_vec()
    }

    fn get(&self, path: &str) -> Result<Value> {
        parse(&self.request(path, None, false)?)
    }

    pub fn post(&self, path: &str, data: &Value) -> Result<Value> {
        parse(&self.request(
            path,
            Some(("application/json", data.to_string().as_bytes())),
            false,
        )?)
    }
}

fn request_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(401 | 403) => {
            "Cloud authentication or permission denied. Check BT_CLOUD_TOKEN and project access"
                .to_string()
        }
        ureq::Error::StatusCode(300..=399) => {
            "Cloud redirects are disabled. Check BT_CLOUD_URL".to_string()
        }
        _ => format!("Cloud request failed: {error}"),
    }
}

fn base_url(value: &str) -> Result<String> {
    let url = Url::parse(value).map_err(|_| "invalid Cloud URL")?;
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain("localhost")) => true,
        _ => false,
    };
    if !(url.scheme() == "https" || (url.scheme() == "http" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err("use a Cloud HTTPS base URL without credentials, query or fragment (HTTP only for localhost)".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn parse(bytes: &[u8]) -> Result<Value> {
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(bytes).map_err(|e| format!("invalid Cloud JSON response: {e}"))
}

#[derive(Default)]
struct Query(String);
impl Query {
    fn add(&mut self, key: &str, value: Option<&str>) {
        if let Some(v) = value {
            url::form_urlencoded::Serializer::new(&mut self.0)
                .append_pair(key, v)
                .finish();
        }
    }
    fn path(&self, suffix: &str) -> String {
        format!("/api/cli/scenarios{suffix}?{}", self.0)
    }
}

pub(super) struct Package {
    _work: TempDir,
    pub path: PathBuf,
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn save(path: &Path, bytes: &[u8], replace: bool) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    if replace {
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)?;
    }
    Ok(())
}

fn verify(bytes: &[u8]) -> Result<()> {
    let archive = bt_plan::archive::Archive::from_bytes(bytes)
        .map_err(|e| format!("invalid Cloud package: {e}"))?;
    if !archive.manifest.external.is_empty() {
        return Err("Cloud scenarios must include all data files. Pack without --no-data".into());
    }
    if archive
        .files()
        .any(|name| bt_plan::pack::looks_secret(name, archive.get(name).unwrap()))
    {
        return Err("Cloud packages cannot contain private keys or certificates".into());
    }
    Ok(())
}

// Retire only digest-named packages within the active project's private cache.
// Download authorization is checked before looking at any cache entry.
fn prune_cache(dir: &Path) {
    let Ok(items) = fs::read_dir(dir) else {
        return;
    };
    for entry in items.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "btz")
            && path
                .file_stem()
                .and_then(|v| v.to_str())
                .is_some_and(is_digest)
            && let Ok(meta) = entry.metadata()
            && meta.is_file()
            && let Ok(time) = meta.modified()
            && time
                .elapsed()
                .is_ok_and(|age| age > Duration::from_secs(30 * 24 * 60 * 60))
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn is_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Source {
    fn reference(&self, uri: &str) -> Result<Query> {
        let usage = "expected cloud://[project/]scenario[@version]";
        let value = uri.strip_prefix("cloud://").ok_or(usage)?;
        let (project, scenario) = match value.split_once('/') {
            Some((project, scenario)) => (Some(project), scenario),
            None => (self.cloud_project.as_deref(), value),
        };
        let (scenario, version) = match scenario.split_once('@') {
            Some((name, v)) if v.parse::<u64>().is_ok_and(|n| n > 0) => (name, Some(v)),
            Some(_) => return Err("Cloud scenario version must be a positive integer".into()),
            None => (scenario, None),
        };
        for part in project.into_iter().chain([scenario]) {
            if part.trim().is_empty()
                || part.contains(['/', '@', '?', '#', '\\'])
                || part.chars().any(char::is_control)
            {
                return Err(usage.into());
            }
        }
        let mut query = Query::default();
        query.add("project", project);
        query.add("scenario", Some(scenario));
        query.add("version", version);
        Ok(query)
    }

    fn download(&self, client: &Client, uri: &str) -> Result<(Value, Vec<u8>)> {
        let mut query = self.reference(uri)?;
        query.add("forRun", Some("true"));
        let metadata = client.get(&query.path("/show"))?;
        let version = metadata["version"]
            .as_u64()
            .ok_or("invalid Cloud version")?;
        if let Some((_, requested)) = uri.split_once('@') {
            if requested.parse::<u64>().ok() != Some(version) {
                return Err("Cloud returned a different scenario version".into());
            }
        } else {
            query.add("version", Some(&version.to_string()));
        }
        let hash = metadata["sha256"]
            .as_str()
            .filter(|s| is_digest(s))
            .ok_or("missing or invalid Cloud package fingerprint")?;
        // Never allow a tag change between metadata and download to change the selected bytes.
        query.add("sha256", Some(hash));
        let cache = if self.no_cache {
            None
        } else {
            let root = std::env::var_os("BT_CLOUD_CACHE_DIR")
                .map(PathBuf::from)
                .or_else(|| std::env::home_dir().map(|p| p.join(".bt/cloud")));
            root.map(|root| {
                let dir = root.join(sha(format!(
                    "{}\n{}\n{}",
                    client.base, client.token, metadata["project"]
                )
                .as_bytes()));
                prune_cache(&dir);
                dir.join(format!("{hash}.btz"))
            })
        };
        if let Some(path) = cache.as_ref()
            && fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && m.len() <= bt_plan::archive::MAX_TOTAL)
            && let Ok(bytes) = fs::read(path)
            && sha(&bytes) == hash
        {
            verify(&bytes)?;
            return Ok((metadata, bytes));
        }
        let bytes = client.request(&query.path("/download"), None, true)?;
        if sha(&bytes) != hash {
            return Err("Cloud package fingerprint mismatch. Refusing to run or cache it".into());
        }
        verify(&bytes)?;
        if let Some(path) = cache
            && let Err(e) = save(&path, &bytes, true)
        {
            eprintln!("warning: cannot cache Cloud scenario: {e}");
        }
        Ok((metadata, bytes))
    }

    fn publish(
        &self,
        client: &Client,
        path: &Path,
        inputs: &HashMap<String, String>,
        test: Option<&str>,
    ) -> Result<Value> {
        let bytes = if bt_plan::archive::is_archive(path) {
            fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?
        } else {
            let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
            let params = tmp.path().join("inputs.json");
            fs::write(&params, serde_json::to_vec(inputs).unwrap()).map_err(|e| e.to_string())?;
            let options = bt_plan::pack::Options {
                output: Some(tmp.path().join("scenario.btz")),
                include: vec![],
                param_file: Some(params),
                include_secrets: false,
                exclude_data: false,
                engine: bt_plan::VERSION.into(),
            };
            let packed = crate::project::pack(path, &options).map_err(|e| e.errors.join("\n"))?;
            fs::read(packed.output).map_err(|e| e.to_string())?
        };
        verify(&bytes)?;
        let scenario = self
            .cloud_scenario
            .clone()
            .unwrap_or_else(|| scenario_name(path, test));
        let mut query = Query::default();
        query.add("project", self.cloud_project.as_deref());
        query.add("scenario", Some(&scenario));
        query.add("test", test);
        query.add("sha256", Some(&sha(&bytes)));
        let existing = client.post(&query.path("/check"), &serde_json::json!({}))?;
        if existing["exists"] == true {
            return Ok(existing);
        }
        parse(&client.request(
            &query.path("/push"),
            Some(("application/octet-stream", &bytes)),
            true,
        )?)
    }

    pub fn prepare(
        &mut self,
        plan: &Path,
        inputs: &HashMap<String, String>,
        test: &mut Option<String>,
        validate: bool,
        flow: bool,
    ) -> Result<Option<Package>> {
        self.cloud |= self.cloud_required;
        let uri = plan.to_str().filter(|p| p.starts_with("cloud://"));
        if uri.is_none() && (validate || !self.cloud_upload_scenario) {
            if self.cloud && self.cloud_scenario.is_none() {
                self.cloud_scenario = Some(scenario_name(plan, test.as_deref()));
            }
            return Ok(None);
        }
        let client = Client::new(self)?;
        let (metadata, package) = if let Some(uri) = uri {
            let (metadata, bytes) = self.download(&client, uri)?;
            let work = tempfile::tempdir().map_err(|e| e.to_string())?;
            let path = work.path().join("scenario.btz");
            fs::write(&path, bytes).map_err(|e| e.to_string())?;
            (metadata, Some(Package { _work: work, path }))
        } else {
            (self.publish(&client, plan, inputs, test.as_deref())?, None)
        };
        let field = |key: &str| {
            metadata[key]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| format!("Cloud scenario lacks {key}"))
        };
        self.cloud_project = Some(field("project")?);
        self.cloud_scenario = Some(field("scenario")?);
        self.scenario_id = metadata["scenarioId"].as_str().map(str::to_owned);
        self.version = Some(
            metadata["version"]
                .as_u64()
                .ok_or("invalid Cloud version")?
                .to_string(),
        );
        if !flow {
            let name = field("test")?;
            if test.as_ref().is_some_and(|t| t != &name) {
                return Err("selected Cloud scenario has a different test".into());
            }
            *test = Some(name);
        }
        Ok(package)
    }
}

fn scenario_name(path: &Path, test: Option<&str>) -> String {
    let absolute = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let root = if absolute.is_dir() {
        absolute.file_name()
    } else if bt_plan::archive::is_archive(&absolute) {
        absolute.file_stem()
    } else {
        absolute.parent().and_then(Path::file_name)
    };
    let name = test
        .or_else(|| root.and_then(|s| s.to_str()))
        .unwrap_or("scenario");
    match std::env::var("GITHUB_REPOSITORY") {
        Ok(repo) if !repo.is_empty() => format!("{}-{name}", repo.replace('/', "-")),
        _ => name.to_owned(),
    }
}
