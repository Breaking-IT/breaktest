//! The API token stays on the control connection. The DB writer only receives
//! a run-specific producer credential and uses its own bounded queue.
use super::cloud::{Client, Source};
use serde_json::{Value, json};
use std::{sync::mpsc, thread, time::Duration};

#[derive(clap::Args)]
pub(super) struct Capture {
    /// Include diagnostics for failed samples in Cloud.
    #[arg(long="cloud-error-details",env="BT_CLOUD_ERROR_DETAILS",action=clap::ArgAction::Set,default_value_t=true)]
    details: bool,
    /// Include request bodies with Cloud error details.
    #[arg(long="cloud-request-bodies",env="BT_CLOUD_REQUEST_BODIES",action=clap::ArgAction::Set,default_value_t=true)]
    requests: bool,
    /// Include response bodies with Cloud error details. Default: the test's
    /// `saveFailedResponseBodies`, which is true unless the test turns it off.
    #[arg(long="cloud-response-bodies",env="BT_CLOUD_RESPONSE_BODIES",action=clap::ArgAction::Set)]
    responses: Option<bool>,
    /// Include browser failure screenshots with Cloud error details.
    #[arg(long="cloud-screenshots",env="BT_CLOUD_SCREENSHOTS",action=clap::ArgAction::Set,default_value_t=true)]
    screenshots: bool,
}

pub(super) struct Run {
    client: Client,
    path: String,
    pub link: String,
    pub writer: std::sync::Arc<bt_writer_db::Sink>,
    stop: mpsc::Sender<()>,
    done: bool,
}

fn metadata() -> Value {
    // Whitelist CI labels. Never forward the environment, command or inputs.
    let mut meta = json!({"source":"CLI","cliVersion":env!("CARGO_PKG_VERSION")});
    if std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true") {
        meta["source"] = json!("GitHub Actions");
        for (field, key) in [
            ("repository", "GITHUB_REPOSITORY"),
            ("branch", "GITHUB_REF_NAME"),
            ("commit", "GITHUB_SHA"),
            ("workflow", "GITHUB_WORKFLOW"),
            ("runNumber", "GITHUB_RUN_NUMBER"),
            ("runId", "GITHUB_RUN_ID"),
            ("runner", "RUNNER_NAME"),
            ("server", "GITHUB_SERVER_URL"),
        ] {
            if let Ok(value) = std::env::var(key) {
                meta[field] = json!(value);
            }
        }
        if let Ok(reference) = std::env::var("GITHUB_REF")
            && let Some(number) = reference
                .strip_prefix("refs/pull/")
                .and_then(|v| v.split('/').next())
                .and_then(|s| s.parse::<u64>().ok())
        {
            meta["pullRequest"] = json!(number);
        }
    }
    meta
}

impl Run {
    pub fn start(
        source: &Source,
        program: &bt_engine::Program,
        test: &str,
        scenario: Option<&bt_report::Scenario>,
        capture: &Capture,
        queue_mb: u64,
        overrides: Value,
    ) -> Result<Option<Self>, String> {
        let client = Client::new(source)?;
        let plan = program.tests.get(test).ok_or("Unknown Cloud test")?;
        let mut users = 0u32;
        for w in &plan.workloads {
            let count = match &w.shape {
                bt_engine::Shape::Open { .. } => w
                    .max_users
                    .or(plan.max_users)
                    .ok_or("Set maxUsers for open workloads before publishing to Cloud")?,
                bt_engine::Shape::Closed { users, .. } => bt_engine::peak(users),
            };
            let count = w.max_users.unwrap_or(count).min(count);
            users = if plan.sequence {
                users.max(count)
            } else {
                users.saturating_add(count)
            };
        }
        let mut settings = json!(scenario);
        settings["duration"] = json!(plan.duration.as_secs());
        settings["overrides"] = overrides;
        settings["metricsPrecision"] = json!(plan.metrics_precision);
        settings["thresholds"] = json!(plan.thresholds);
        if let Some(warmup) = plan.threshold_warmup {
            settings["thresholdWarmupSeconds"] = json!(warmup.as_secs_f64());
        }
        let input = json!({
            "project":source.cloud_project,"scenario":source.cloud_scenario.as_deref().unwrap_or(test),
            "scenarioId":source.scenario_id,"version":source.version,"test":test,
            "environment":source.cloud_environment,"metadata":metadata(),"settings":settings,
            "users":plan.max_users.unwrap_or(users).min(users).max(1)
        });
        let Some(reply) = client.register(&input)? else {
            if source.cloud_required {
                return Err("Cloud registration failed".into());
            }
            eprintln!("warning: Cloud unavailable, continuing locally");
            return Ok(None);
        };
        let id = reply["runId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            .ok_or("Invalid Cloud run id")?;
        let ingest = &reply["ingestion"];
        let token = ingest["token"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("Missing Cloud producer token")?;
        if ingest["url"] != "/api/external-ingest"
            || reply["resultsUrl"] != format!("/test-summary/{id}")
        {
            return Err("Unexpected Cloud registration endpoints".into());
        }
        let writer = bt_writer_db::Sink::mirror(
            bt_writer_db::Config {
                local: None,
                url: client.url("/api/external-ingest"),
                run_id: id.into(),
                token: token.into(),
                location: "external".into(),
                node_name: std::env::var("RUNNER_NAME").unwrap_or_else(|_| "bt".into()),
                error_details: capture.details,
                response_bodies: capture
                    .responses
                    .unwrap_or(plan.save_failed_response_bodies),
                queue_bytes: (queue_mb as usize).saturating_mul(1024 * 1024),
            },
            bt_writer_db::MirrorCapture {
                request_bodies: capture.requests,
                screenshots: capture.screenshots,
            },
        );
        let path = format!("/api/external-runs/{id}");
        let link = client.url(&format!("/test-summary/{id}"));
        let (stop, rx) = mpsc::channel();
        let heartbeat = format!("{path}/heartbeat");
        let sender = client.clone();
        let run = Self {
            client,
            path,
            link,
            writer: std::sync::Arc::new(writer),
            stop,
            done: false,
        };
        thread::Builder::new()
            .name("bt-cloud-heartbeat".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    rx.recv_timeout(Duration::from_secs(30))
                {
                    if let Err(error) = sender.post(&heartbeat, &json!({})) {
                        eprintln!("warning: Cloud heartbeat failed: {error}");
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        eprintln!(
            "Live dashboard: {}",
            run.client.url(&format!("/console?runId={id}"))
        );
        eprintln!("BreakTest Cloud: {}", run.link);
        Ok(Some(run))
    }

    pub fn finish(
        mut self,
        summary: Option<&bt_engine::Summary>,
        limits_failed: bool,
        stopped: bool,
    ) -> Result<(), String> {
        let _ = self.stop.send(());
        let Some(summary) = summary else {
            return Err("Execution aborted".into());
        };
        summary
            .mirror
            .as_ref()
            .ok_or("No Cloud delivery status")?
            .as_ref()
            .map_err(Clone::clone)?;
        let status = if stopped {
            "stopped"
        } else if summary.failure.is_some()
            || summary.script_errors > 0
            || limits_failed
            || summary.thresholds.results.iter().any(|r| !r.passed)
        {
            "failed"
        } else {
            "passed"
        };
        // A lost finish acknowledgment must never turn a completed run into an abort.
        self.done = true;
        self.client.finish(
            &format!("{}/finish", self.path),
            &json!({"status":status,"thresholds":summary.thresholds.results}),
        )
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.stop.send(());
            if let Err(error) = self
                .client
                .post(&format!("{}/abort", self.path), &json!({}))
            {
                eprintln!("warning: Cloud cancellation failed: {error}");
            }
        }
    }
}
