//! EC2 generators. A session owns only machines it launched, and their WSS identities.

mod marketplace;
use marketplace::{LISTING, Subscription};

pub fn listing_url() -> Option<&'static str> {
    LISTING.as_ref().map(|listing| listing.url)
}

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

type Result<T> = std::result::Result<T, String>;
const PRIVATE_AMI: &str = "ami-0b8a3bf69f5e97367";
const MARKETPLACE_REGION: &str = "us-east-1";

// The launch wizard and the native AWS CLI boundary share one region allowlist.
fn supported_region(region: &str) -> bool {
    static REGIONS: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../src/lib/generator-map/regions.json"))
            .expect("valid Studio region catalog")
    });
    REGIONS
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .any(|entry| entry["id"] == region)
}

pub const GUIDE: &str = "aws-guide";

#[tauri::command]
pub async fn cloud_documentation(app: AppHandle) -> Result<()> {
    if let Some(window) = app.get_webview_window(GUIDE) {
        let _ = window.unminimize();
        window.show().map_err(|e| e.to_string())?;
        return window.set_focus().map_err(|e| e.to_string());
    }
    tauri::WebviewWindowBuilder::new(&app, GUIDE, tauri::WebviewUrl::default())
        .title("AWS documentation — BreakTest Studio")
        .inner_size(900.0, 720.0)
        .min_inner_size(430.0, 400.0)
        .initialization_script("window.__BT_AWS_GUIDE__ = true;")
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    profile: String,
    region: String,
}

fn tool(name: &str) -> Result<Command> {
    let path = crate::agents::tool_path(name)
        .ok_or_else(|| format!("Cannot find {name}. Install AWS CLI v2, then restart Studio."))?;
    let mut cmd = crate::agents::command(&path);
    cmd.stdin(Stdio::null());
    Ok(cmd)
}

fn aws_command() -> Result<Command> {
    let mut cmd = tool("aws")?;
    cmd.env("AWS_PAGER", "")
        .env("AWS_CLI_AUTO_PROMPT", "off")
        .env("AWS_EC2_METADATA_DISABLED", "true")
        .env("AWS_IGNORE_CONFIGURED_ENDPOINT_URLS", "true");
    Ok(cmd)
}

fn cli_output(cmd: &mut Command) -> Result<Vec<u8>> {
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        let message = message.trim();
        if message.is_empty() {
            return Err(format!("AWS command failed ({})", out.status));
        }
        return Err(message.chars().take(400).collect());
    }
    Ok(out.stdout)
}

fn profile_names(bytes: &[u8]) -> Result<Vec<String>> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Invalid AWS profile list")?;
    let mut names: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

#[derive(serde::Serialize)]
pub struct CloudSetup {
    sso: Option<bool>,
}

// Only check non-secret configuration fields. Missing fields exit with code 1.
// A profile may use a named IAM Identity Center session or legacy inline SSO.
fn profile_sso(profile: &str) -> Option<bool> {
    if profile.trim().is_empty() || profile.starts_with('-') {
        return None;
    }
    for field in ["sso_session", "sso_start_url"] {
        let out = aws_command()
            .ok()?
            .args(["configure", "get", field, "--profile", profile])
            .output()
            .ok()?;
        match out.status.code() {
            Some(0) if !out.stdout.is_empty() => return Some(true),
            Some(1) if out.stderr.is_empty() => (),
            _ => return None,
        }
    }
    Some(false)
}

#[tauri::command]
pub async fn cloud_setup(profile: Option<String>) -> Result<CloudSetup> {
    tauri::async_runtime::spawn_blocking(move || CloudSetup {
        sso: profile.as_deref().and_then(profile_sso),
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cloud_profiles() -> Result<Vec<String>> {
    tauri::async_runtime::spawn_blocking(|| {
        let bytes = cli_output(aws_command()?.args(["configure", "list-profiles"]))?;
        profile_names(&bytes)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
pub struct Identity {
    account: String,
    arn: String,
    subscription: Subscription,
    ami: Option<String>,
    listing: Option<&'static str>,
}

#[tauri::command]
pub async fn cloud_test_connection(credentials: Credentials) -> Result<Identity> {
    tauri::async_runtime::spawn_blocking(move || credentials.identity())
        .await
        .map_err(|e| e.to_string())?
}

impl Credentials {
    fn identity(&self) -> Result<Identity> {
        let value = self.request("sts", &["get-caller-identity"])?;
        let account = value["Account"]
            .as_str()
            .ok_or("Missing AWS account in identity response")?;
        let arn = value["Arn"]
            .as_str()
            .ok_or("Missing AWS principal in identity response")?;
        let subscription = LISTING.as_ref().map_or(Subscription::Private, |listing| {
            listing.check(self, account)
        });
        let ami = match &LISTING {
            Some(listing) if subscription == Subscription::Active => Some(listing.resolve(self)?),
            Some(_) => None,
            None => Some(PRIVATE_AMI.to_owned()),
        };
        Ok(Identity {
            account: account.into(),
            arn: arn.into(),
            subscription,
            ami,
            listing: listing_url(),
        })
    }

    fn ec2(&self, args: &[&str]) -> Result<Value> {
        self.request("ec2", args)
    }

    fn endpoint_region(&self, service: &str) -> Result<&str> {
        if !supported_region(&self.region) {
            return Err("Choose a supported AWS region.".into());
        }
        Ok(if service == "marketplace-agreement" {
            MARKETPLACE_REGION
        } else {
            &self.region
        })
    }

    fn request(&self, service: &str, args: &[&str]) -> Result<Value> {
        if self.profile.trim().is_empty() || self.profile.starts_with('-') {
            return Err("Choose an AWS profile.".into());
        }
        let mut cmd = aws_command()?;
        cmd.args(["--profile", &self.profile]);
        cmd.args([
            "--region",
            self.endpoint_region(service)?,
            "--output",
            "json",
            "--cli-connect-timeout",
            "8",
            "--cli-read-timeout",
            "20",
            service,
        ]);
        cmd.args(args);
        let stdout = cli_output(&mut cmd)?;
        if stdout.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&stdout).map_err(|_| "Unexpected response from AWS CLI".into())
    }
}

fn id(value: &str, prefix: &str) -> Result<()> {
    if value
        .strip_prefix(prefix)
        .is_some_and(|s| matches!(s.len(), 8 | 17) && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        Ok(())
    } else {
        Err(format!("Expected an AWS ID starting with {prefix}"))
    }
}

struct Batch {
    credentials: Credentials,
    identity: rcgen::CertifiedKey<rcgen::KeyPair>,
    request: String,
    launched: Instant,
    addresses: Mutex<Addresses>,
}

#[derive(Default)]
struct Addresses {
    checked: Option<Instant>,
    ips: HashMap<String, Ipv4Addr>,
}

impl Batch {
    fn address(&self, instance: &str) -> Result<Option<Ipv4Addr>> {
        // Coalesce the parallel startup polls.
        let mut cache = self.addresses.lock().unwrap();
        if !cache.ips.contains_key(instance)
            && cache
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
        {
            let response = self.credentials.ec2(&[
                "describe-instances",
                "--filters",
                &format!("Name=tag:BreakTestLaunch,Values={}", self.request),
                "--query",
                "Reservations[].Instances[].[InstanceId,State.Name,PublicIpAddress]",
            ])?;
            cache.update(&response);
        }
        Ok(cache.ips.get(instance).copied())
    }
}

impl Addresses {
    fn update(&mut self, response: &Value) {
        for row in response.as_array().into_iter().flatten() {
            if row[1] == "running"
                && let Some(instance) = row[0].as_str()
                && let Some(ip) = row[2].as_str().and_then(|s| s.parse().ok())
            {
                self.ips.insert(instance.to_owned(), ip);
            }
        }
        self.checked = Some(Instant::now());
    }
}

struct Machine {
    batch: Arc<Batch>,
    connection: Option<Value>,
}

fn launched_ids(result: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    for entry in result["Instances"].as_array().into_iter().flatten() {
        if let Some(instance) = entry["InstanceId"].as_str()
            && id(instance, "i-").is_ok()
            && !ids.iter().any(|other| other == instance)
        {
            ids.push(instance.to_owned());
        }
    }
    ids
}

#[derive(Default, Clone)]
pub struct Cloud {
    machines: Arc<Mutex<HashMap<String, Arc<Mutex<Machine>>>>>,
    launching: Arc<AtomicUsize>,
}

/// Counts a launch until AWS has answered and its machines are listed.
struct Launching<'a>(&'a AtomicUsize);
impl<'a> Launching<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}
impl Drop for Launching<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How long AWS may still answer "not found" for an instance it has only just created.
const NEW_INSTANCE: Duration = Duration::from_secs(600);

/// AWS forgets an instance some time after it was terminated, for example by its own timer.
fn already_gone(error: &str, age: Duration) -> bool {
    age > NEW_INSTANCE && error.contains("InvalidInstanceID.NotFound")
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LaunchOutcome {
    Instances(Vec<String>),
    UpdatedAmi(String),
}

impl Identity {
    fn check_review(&self, account: &str, reviewed: &str) -> Result<Option<LaunchOutcome>> {
        if self.account != account || self.subscription != Subscription::Active {
            return Err("Return to Connection and verify the AWS account and Marketplace subscription again.".into());
        }
        let current = self.ami.as_ref().ok_or("Missing Marketplace AMI")?;
        Ok((current != reviewed).then(|| LaunchOutcome::UpdatedAmi(current.clone())))
    }
}

impl Cloud {
    /// Closing now would lose track of machines that AWS charges for.
    pub fn holds_machines(&self) -> bool {
        self.launching.load(Ordering::SeqCst) > 0 || !self.machines.lock().unwrap().is_empty()
    }

    pub fn cleanup(&self) {
        // Explicit termination is separate. An app exit only releases local resources.
        self.machines.lock().unwrap().clear();
    }

    fn machine(&self, instance: &str) -> Result<Arc<Mutex<Machine>>> {
        self.machines
            .lock()
            .unwrap()
            .get(instance)
            .cloned()
            .ok_or("Unknown Studio instance".into())
    }
    fn launch(
        &self,
        credentials: Credentials,
        size: &str,
        group: &str,
        count: u32,
        account: &str,
        ami: &str,
    ) -> Result<LaunchOutcome> {
        if count == 0 {
            return Err("Enter at least one load generator.".into());
        }
        id(group, "sg-")?;
        if !matches!(size, "c8g.medium" | "t4g.medium") {
            return Err("Unsupported instance size".into());
        }
        if LISTING.is_some() {
            if let Some(update) = credentials.identity()?.check_review(account, ami)? {
                return Ok(update);
            }
        } else {
            if credentials.region != MARKETPLACE_REGION {
                return Err("The private development AMI is only in us-east-1.".into());
            }
            let images = credentials.ec2(&["describe-images", "--image-ids", PRIVATE_AMI])?;
            let image = &images["Images"][0];
            if ami != PRIVATE_AMI
                || image["ImageId"] != PRIVATE_AMI
                || image["Public"] != false
                || image["State"] != "available"
                || image["Architecture"] != "arm64"
            {
                return Err(
                    "The private BreakTest AMI is unavailable. Check access in us-east-1.".into(),
                );
            }
        }
        let groups = credentials.ec2(&["describe-security-groups", "--group-ids", group])?;
        let source = check_ingress(&groups["SecurityGroups"][0]["IpPermissions"])?;
        if source != public_ip()? {
            return Err(
                "Update TCP 7357 to your current public IPv4 or create a new group.".into(),
            );
        }
        let identity = rcgen::generate_simple_self_signed(vec!["studio.invalid".into()])
            .map_err(|e| e.to_string())?;
        let data = include_str!("cloud-init.sh")
            .replace("STUDIO_CERT", identity.cert.pem().trim())
            .replace("PAIR_SERVER", include_str!("cloud-pair.py"));
        let request = uuid::Uuid::new_v4().to_string();
        let launch = json!({
            "ImageId":ami,"InstanceType":size,"MinCount":count,"MaxCount":count,
            "ClientToken":request,"InstanceInitiatedShutdownBehavior":"terminate",
            "MetadataOptions":{"HttpTokens":"required"},
            "NetworkInterfaces":[{"DeviceIndex":0,"AssociatePublicIpAddress":true,"Groups":[group],"DeleteOnTermination":true}],
            "UserData":data,
            "TagSpecifications":[{"ResourceType":"instance","Tags":[{"Key":"Name","Value":"BreakTest Studio"},{"Key":"BreakTestLaunch","Value":request}]}]
        });
        let _launching = Launching::new(&self.launching);
        let launched = Instant::now();
        let result = credentials
            .ec2(&["run-instances", "--cli-input-json", &launch.to_string()])
            .map_err(|e| format!("{e} Check EC2 for launch {request} before retrying."))?;
        let instances = launched_ids(&result);
        if instances.is_empty() {
            return Err(format!(
                "AWS returned no instance IDs. Check EC2 for launch {request} before retrying."
            ));
        }
        let batch = Arc::new(Batch {
            credentials,
            identity,
            request,
            launched,
            addresses: Mutex::default(),
        });
        let mut machines = self.machines.lock().unwrap();
        for instance in &instances {
            machines.insert(
                instance.clone(),
                Arc::new(Mutex::new(Machine {
                    batch: batch.clone(),
                    connection: None,
                })),
            );
        }
        Ok(LaunchOutcome::Instances(instances))
    }
    fn terminate(&self, instance: &str) -> Result<()> {
        let entry = self.machine(instance)?;
        let mut machine = entry.lock().unwrap();
        if let Err(error) =
            machine
                .batch
                .credentials
                .ec2(&["terminate-instances", "--instance-ids", instance])
            && !already_gone(&error, machine.batch.launched.elapsed())
        {
            return Err(error);
        }
        machine.connection = None;
        self.machines.lock().unwrap().remove(instance);
        Ok(())
    }
}

fn public_ip() -> Result<Ipv4Addr> {
    let addr = ureq::get("https://checkip.amazonaws.com")
        .config()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .map_err(|_| {
            "Could not determine your public IPv4. Check your network connection.".to_owned()
        })?;
    let ip: Ipv4Addr = addr
        .trim()
        .parse()
        .map_err(|_| "An IPv4 connection is required".to_owned())?;
    Ok(ip)
}

fn check_ingress(rules: &Value) -> Result<Ipv4Addr> {
    let error = "Allow only TCP 7357 from your public IPv4 address (/32).";
    let [rule] = rules.as_array().map(Vec::as_slice).unwrap_or_default() else {
        return Err(error.into());
    };
    if rule["IpProtocol"] != "tcp"
        || rule["FromPort"] != 7357
        || rule["ToPort"] != 7357
        || ["UserIdGroupPairs", "Ipv6Ranges", "PrefixListIds"]
            .iter()
            .any(|k| rule[*k].as_array().is_some_and(|a| !a.is_empty()))
    {
        return Err(error.into());
    }
    let [source] = rule["IpRanges"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(error.into());
    };
    source["CidrIp"]
        .as_str()
        .and_then(|s| s.strip_suffix("/32")?.parse().ok())
        .ok_or_else(|| error.into())
}

impl Machine {
    fn open(&mut self, ip: Ipv4Addr) -> Result<Option<Value>> {
        if self.connection.is_some() {
            return Ok(self.connection.clone());
        }
        let Ok(socket) = TcpStream::connect_timeout(&(ip, 7357).into(), Duration::from_secs(3))
        else {
            return Ok(None);
        };
        let message = pair(socket, ip, &self.batch.identity)
            .map_err(|e| format!("WSS pairing failed. {e}"))?;
        self.connection = Some(message.clone());
        Ok(Some(message))
    }
}

// As with first-use SSH host keys, trust the first certificate at the EC2
// address. Use that certificate alone for both pairing and WSS reconnects.
fn pair(
    mut socket: TcpStream,
    ip: Ipv4Addr,
    identity: &rcgen::CertifiedKey<rcgen::KeyPair>,
) -> std::result::Result<Value, Box<dyn std::error::Error>> {
    use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName};
    socket.set_read_timeout(Some(Duration::from_secs(6)))?;
    socket.set_write_timeout(Some(Duration::from_secs(6)))?;
    let mut header = [0; 6];
    socket.read_exact(&mut header)?;
    let len = u16::from_be_bytes([header[4], header[5]]) as usize;
    if &header[..4] != b"BT01" || !(1..=4096).contains(&len) {
        return Err("Invalid pairing header".into());
    }
    let mut cert = vec![0; len];
    socket.read_exact(&mut cert)?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert.clone()))?;
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])?
    .with_root_certificates(roots)
    .with_client_auth_cert(
        vec![identity.cert.der().clone()],
        PrivatePkcs8KeyDer::from(identity.signing_key.serialize_der()).into(),
    )?;
    let mut client =
        rustls::ClientConnection::new(Arc::new(config), ServerName::IpAddress(ip.into()))?;
    let mut stream = rustls::Stream::new(&mut client, &mut socket);
    let mut token = [0; 64];
    stream.read_exact(&mut token)?;
    if !token.iter().all(u8::is_ascii_hexdigit) {
        return Err("Invalid generator token".into());
    }
    stream.write_all(b"1")?;
    stream.flush()?;
    Ok(
        json!({"url":format!("wss://{ip}:7357"),"trustedCert":STANDARD.encode(cert),"token":std::str::from_utf8(&token)?}),
    )
}

#[derive(serde::Serialize)]
pub struct SecurityGroup {
    id: String,
    name: String,
    problem: Option<String>,
}

#[derive(serde::Serialize)]
pub struct GroupList {
    scope: String,
    groups: Vec<SecurityGroup>,
}

struct DefaultVpc {
    id: String,
    scope: String,
}

fn default_vpc(credentials: &Credentials) -> Result<DefaultVpc> {
    let vpcs = credentials.ec2(&["describe-vpcs", "--filters", "Name=is-default,Values=true"])?;
    let vpc = &vpcs["Vpcs"][0];
    let id = vpc["VpcId"]
        .as_str()
        .ok_or_else(|| format!("No default VPC in {}", credentials.region))?;
    let owner = vpc["OwnerId"].as_str().ok_or("Missing VPC owner")?;
    Ok(DefaultVpc {
        id: id.into(),
        scope: format!("{}/{owner}/{id}", credentials.region),
    })
}

fn security_groups(response: &Value, vpc: &str) -> Vec<SecurityGroup> {
    let mut groups: Vec<_> = response["SecurityGroups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|group| group["VpcId"] == vpc)
        .filter_map(|group| {
            Some(SecurityGroup {
                id: group["GroupId"].as_str()?.to_owned(),
                name: group["GroupName"].as_str()?.to_owned(),
                problem: check_ingress(&group["IpPermissions"]).err(),
            })
        })
        .collect();
    groups.sort_by_key(|g| (g.problem.is_some(), g.name.to_lowercase()));
    groups
}

#[tauri::command]
pub async fn cloud_groups(credentials: Credentials) -> Result<GroupList> {
    tauri::async_runtime::spawn_blocking(move || {
        let vpc = default_vpc(&credentials)?;
        let response = credentials.ec2(&[
            "describe-security-groups",
            "--filters",
            &format!("Name=vpc-id,Values={}", vpc.id),
        ])?;
        Ok(GroupList {
            scope: vpc.scope,
            groups: security_groups(&response, &vpc.id),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cloud_group(credentials: Credentials) -> Result<SecurityGroup> {
    tauri::async_runtime::spawn_blocking(move || {
        let ip = public_ip()?;
        let vpc = default_vpc(&credentials)?;
        let name = format!("breaktest-{}", uuid::Uuid::new_v4());
        let group = credentials.ec2(&[
            "create-security-group",
            "--vpc-id",
            &vpc.id,
            "--group-name",
            &name,
            "--description",
            "BreakTest Studio generator WSS",
        ])?;
        let group = group["GroupId"]
            .as_str()
            .ok_or("AWS returned no group ID")?;
        if let Err(e) = credentials.ec2(&[
            "authorize-security-group-ingress",
            "--group-id",
            group,
            "--protocol",
            "tcp",
            "--port",
            "7357",
            "--cidr",
            &format!("{ip}/32"),
        ]) {
            if credentials
                .ec2(&["delete-security-group", "--group-id", group])
                .is_err()
            {
                return Err(format!("{e}. Check unused security group {group}."));
            }
            return Err(e);
        }
        Ok(SecurityGroup {
            id: group.to_owned(),
            name,
            problem: None,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cloud_launch(
    app: AppHandle,
    credentials: Credentials,
    size: String,
    group: String,
    count: u32,
    account: String,
    ami: String,
) -> Result<LaunchOutcome> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Cloud>()
            .launch(credentials, &size, &group, count, &account, &ami)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cloud_connect(app: AppHandle, instance: String) -> Result<Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let entry = app.state::<Cloud>().machine(&instance)?;
        let mut machine = entry.lock().unwrap();
        let Some(ip) = machine.batch.address(&instance)? else {
            return Ok(json!({}));
        };
        let Some(mut message) = machine.open(ip)? else {
            return Ok(json!({"ip":ip}));
        };
        message["label"] = json!(instance);
        message["type"] = json!("connect");
        crate::generators::generator_command(app.clone(), app.state(), message)?;
        Ok(json!({"ip":ip,"forwarded":true}))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Asks in the main window what to do with the machines, instead of closing. False when there
/// are none, so Studio can close.
pub fn ask_before_closing(app: &AppHandle) -> bool {
    if !app.state::<Cloud>().holds_machines() {
        return false;
    }
    crate::validation_window::focus_main(app.clone());
    let _ = app.emit_to("main", "close-studio", ());
    true
}

/// Closes Studio after the user has answered that question.
#[tauri::command]
pub fn cloud_close(app: AppHandle) {
    app.state::<Cloud>().cleanup();
    app.exit(0);
}

#[tauri::command]
pub async fn cloud_terminate(app: AppHandle, instance: String) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Cloud>().terminate(&instance))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_distinct_profiles_and_handles_empty_config() {
        assert_eq!(
            profile_names(b"work sso\r\ndefault\n\nwork sso\n").unwrap(),
            ["default", "work sso"]
        );
        assert!(profile_names(b"\n").unwrap().is_empty());
    }

    #[test]
    fn accepts_only_local_profiles_without_inline_secrets() {
        for invalid in [
            json!({"mode":"remote","host":"192.0.2.1"}),
            json!({"region":"us-east-1","profile":"default","host":"192.0.2.1"}),
            json!({"region":"us-east-1","profile":"default","secret":"unused"}),
        ] {
            assert!(serde_json::from_value::<Credentials>(invalid).is_err());
        }
        assert!(
            serde_json::from_value::<Credentials>(
                json!({"region":"us-east-1","profile":"default"})
            )
            .is_ok()
        );
    }

    #[test]
    fn regional_ec2_keeps_marketplace_agreements_in_virginia() {
        let mut credentials = Credentials {
            profile: "test".into(),
            region: "eu-west-1".into(),
        };
        assert_eq!(credentials.endpoint_region("ec2").unwrap(), "eu-west-1");
        assert_eq!(
            credentials
                .endpoint_region("marketplace-agreement")
                .unwrap(),
            "us-east-1"
        );
        for invalid in ["me-south-1", "me-central-1", "--endpoint-url", ""] {
            credentials.region = invalid.into();
            assert!(credentials.endpoint_region("ec2").is_err());
        }
    }

    #[test]
    fn zero_count_is_rejected_before_accessing_aws() {
        let cloud = Cloud::default();
        let credentials = Credentials {
            region: "us-east-1".into(),
            profile: String::new(),
        };
        assert!(
            cloud
                .launch(credentials, "c8g.medium", "sg-12345678", 0, "", "")
                .unwrap_err()
                .contains("at least one")
        );
    }

    #[test]
    fn launch_tracks_every_distinct_valid_id_even_in_an_incomplete_response() {
        let result = json!({"Instances":[{"InstanceId":"i-12345678"}, {}, {"InstanceId":"i-12345678"}, {"InstanceId":"i-abcdef01"}]});
        assert_eq!(launched_ids(&result), ["i-12345678", "i-abcdef01"]);
        assert!(launched_ids(&Value::Null).is_empty());
    }

    #[test]
    fn readiness_is_tracked_by_id_across_out_of_order_polls() {
        let mut cache = Addresses::default();
        cache.update(&json!([
            ["i-b", "running", "192.0.2.2"],
            ["i-a", "pending", null],
            ["i-c", "running", null]
        ]));
        assert_eq!(cache.ips.len(), 1);
        assert_eq!(cache.ips["i-b"], Ipv4Addr::new(192, 0, 2, 2));
        cache.update(&json!([
            ["i-a", "running", "192.0.2.1"],
            ["i-c", "terminated", null]
        ]));
        assert_eq!(cache.ips.len(), 2);
        assert_eq!(cache.ips["i-a"], Ipv4Addr::new(192, 0, 2, 1));
    }

    #[test]
    fn replacement_requires_review_before_launch() {
        let mut identity = Identity {
            account: "123".into(),
            arn: "test".into(),
            listing: listing_url(),
            subscription: Subscription::Active,
            ami: Some("ami-00000002".into()),
        };
        assert!(
            matches!(identity.check_review("123", "ami-00000001").unwrap(),
            Some(LaunchOutcome::UpdatedAmi(id)) if id == "ami-00000002")
        );
        assert!(
            identity
                .check_review("123", "ami-00000002")
                .unwrap()
                .is_none()
        );
        assert!(identity.check_review("456", "ami-00000001").is_err());
        identity.subscription = Subscription::Required;
        assert!(identity.check_review("123", "ami-00000002").is_err());
    }

    #[test]
    fn only_small_arm_launch_requests_reach_aws() {
        let cloud = Cloud::default();
        for (size, group) in [
            ("c8g.large", "sg-12345678"),
            ("t3.medium", "sg-12345678"),
            ("t4g.medium", "sg-bad;cmd"),
        ] {
            let credentials = Credentials {
                region: "us-east-1".into(),
                profile: String::new(),
            };
            let error = cloud
                .launch(credentials, size, group, 1, "", "")
                .unwrap_err();
            assert!(error.contains("Unsupported") || error.contains("Expected an AWS ID"));
        }
    }

    #[test]
    fn lists_only_default_vpc_groups_and_puts_compatible_groups_first() {
        let group = |vpc: &str, name: &str, port: u16| {
            json!({
                "VpcId":vpc, "GroupName":name, "GroupId":format!("sg-{name}"),
                "IpPermissions":[{"IpProtocol":"tcp","FromPort":port,"ToPort":port,"IpRanges":[{"CidrIp":"192.0.2.1/32"}]}]
            })
        };
        let result = security_groups(
            &json!({"SecurityGroups":[
                group("vpc-1","default",22),group("vpc-2","other",7357),
                group("vpc-1","worker",7357),group("vpc-1","Test",7357)
            ]}),
            "vpc-1",
        );
        assert_eq!(
            result.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
            ["sg-Test", "sg-worker", "sg-default"]
        );
        assert!(result[0].problem.is_none());
        assert!(result[2].problem.is_some());
    }

    #[test]
    fn group_allows_only_wss_from_one_address() {
        let rule = |protocol: &str, from: u16, to: u16, source: &str| json!({"IpProtocol":protocol,"FromPort":from,"ToPort":to,"IpRanges":[{"CidrIp":source}]});
        let ip = "192.0.2.1/32";
        let good = rule("tcp", 7357, 7357, ip);
        assert!(check_ingress(&json!([good])).is_ok());
        assert!(check_ingress(&json!([rule("tcp", 7300, 7400, ip)])).is_err());
        assert!(check_ingress(&json!([rule("tcp", 22, 22, ip)])).is_err());
        assert!(check_ingress(&json!([rule("udp", 7357, 7357, ip)])).is_err());
        assert!(check_ingress(&json!([good, rule("-1", 0, 65535, "0.0.0.0/0")])).is_err());
        assert!(check_ingress(&json!([])).is_err());
    }

    #[test]
    fn a_launch_in_progress_counts_as_a_machine_until_it_ends() {
        let cloud = Cloud::default();
        assert!(!cloud.holds_machines());
        {
            let _launching = Launching::new(&cloud.launching);
            assert!(cloud.holds_machines());
        }
        assert!(!cloud.holds_machines());
    }

    #[test]
    fn only_an_older_instance_that_aws_forgot_counts_as_gone() {
        let missing = "An error occurred (InvalidInstanceID.NotFound) when calling the TerminateInstances operation";
        assert!(already_gone(missing, Duration::from_secs(7200)));
        assert!(!already_gone(missing, Duration::from_secs(5)));
        assert!(!already_gone(
            "An error occurred (UnauthorizedOperation)",
            Duration::from_secs(7200)
        ));
    }

    #[test]
    fn unknown_instances_cannot_be_terminated() {
        let cloud = Cloud::default();
        assert_eq!(
            cloud.terminate("i-12345678").unwrap_err(),
            "Unknown Studio instance"
        );
    }

    #[test]
    fn rejects_missing_or_option_like_profiles_before_running_aws() {
        for profile in ["", "  ", "--endpoint-url"] {
            let credentials = Credentials {
                region: "us-east-1".into(),
                profile: profile.to_owned(),
            };
            assert_eq!(
                credentials.ec2(&["describe-vpcs"]).unwrap_err(),
                "Choose an AWS profile."
            );
        }
    }

    #[test]
    #[ignore = "Requires Python 3 with TLS 1.3"]
    fn local_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let identity = rcgen::generate_simple_self_signed(vec!["studio.invalid".into()]).unwrap();
        let server = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        for (name, value) in [
            ("studio.pem", identity.cert.pem()),
            ("tls.pem", server.cert.pem()),
            ("tls.key", server.signing_key.serialize_pem()),
            ("token", "a".repeat(64)),
        ] {
            std::fs::write(dir.path().join(name), value).unwrap();
        }
        let mut child = Command::new("python3")
            .args(["-c", include_str!("cloud-pair.py"), "127.0.0.1", "0"])
            .current_dir(dir.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::BufRead;
        let port: u16 = std::io::BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next()
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let ip = Ipv4Addr::LOCALHOST;
        let connect = || TcpStream::connect((ip, port)).unwrap();
        let other = rcgen::generate_simple_self_signed(vec!["other.invalid".into()]).unwrap();
        let bad = pair(connect(), ip, &other);
        let good = pair(connect(), ip, &identity);
        let _ = child.kill();
        let _ = child.wait();
        assert!(bad.is_err());
        assert_eq!(
            good.unwrap()["token"],
            std::fs::read_to_string(dir.path().join("token"))
                .unwrap()
                .trim()
        );
    }

    #[test]
    #[ignore = "Live EC2 launch incurs AWS charges"]
    fn live_wss() {
        let profile = std::env::var("BT_TEST_AWS_PROFILE").unwrap();
        let group = std::env::var("BT_TEST_GROUP").unwrap();
        let size = std::env::var("BT_TEST_SIZE").unwrap();
        let controller = std::env::var("BT_TEST_CLIENT").unwrap();
        let cloud = Cloud::default();
        let credentials = Credentials {
            profile,
            region: "us-east-1".into(),
        };
        let identity = credentials.identity().unwrap();
        let LaunchOutcome::Instances(ids) = cloud
            .launch(
                credentials,
                &size,
                &group,
                1,
                &identity.account,
                identity.ami.as_deref().unwrap(),
            )
            .unwrap()
        else {
            panic!("AMI changed during live test")
        };
        eprintln!("{size} {ids:?}");
        let result = std::panic::catch_unwind(|| {
            let entry = cloud.machine(&ids[0]).unwrap();
            let mut machine = entry.lock().unwrap();
            let start = Instant::now();
            let mut message = loop {
                assert!(start.elapsed().as_secs() < 180);
                if let Some(ip) = machine.batch.address(&ids[0]).unwrap()
                    && let Some(message) = machine.open(ip).unwrap()
                {
                    break message;
                }
                std::thread::sleep(Duration::from_secs(2));
            };
            drop(machine);
            eprintln!("{size} paired in {:?}", start.elapsed());
            message["label"] = json!(ids[0]);
            message["type"] = json!("connect");
            let mut child = Command::new("python3")
                .args(["../../../tools/ami/wss_test.py", &controller])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            writeln!(child.stdin.take().unwrap(), "{message}").unwrap();
            assert!(child.wait().unwrap().success());
        });
        for id in ids {
            cloud.machine(&id).unwrap().clear_poison();
            cloud.terminate(&id).unwrap();
            eprintln!("Terminating {id}");
        }
        result.unwrap();
    }
}
