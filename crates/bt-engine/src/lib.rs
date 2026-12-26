//! The load engine: compiles a plan and runs its scenarios.
//!
//! The public surface is what this file re-exports: [`compile`] / [`compile_for`] a loaded
//! plan into a [`Program`], [`run`] it with [`Options`] into a [`Summary`], and hand results
//! to [`sink`]s. Everything else is internal.

mod browser;
mod csvrows;
mod error;
mod exec;
mod functions;
mod http;
mod labels;
mod lean;
mod metrics;
mod pause;
mod program;
pub mod run_log;
mod runner;
mod script;
mod settings;
mod sse;
pub mod startup;
mod thresholds;
mod udp;
mod websocket;
mod xpath;

pub use browser::{
    Config as BrowserConfig, Launch as BrowserLaunch, PLAYWRIGHT, PLAYWRIGHT_INTEGRITY,
    PLAYWRIGHT_TARBALL, READY_TIMEOUT as BROWSER_READY_TIMEOUT, Servers as BrowserServers,
    probe as probe_browser,
};
pub use bt_sink as sink;
pub use error::EngineError;
pub use metrics::distributed::{SeriesSnapshot, distributed_thresholds};
pub use metrics::{Kind, Stats, Summary};
pub use pause::Pause;
pub use program::{
    Delay, OnError, Overrides, Program, Shape, Target, Workload, compile, compile_for, peak,
};
pub use runner::{
    Options, ScatterSeries, ScatterSubscription, run, run_controlled, run_selected, scatter_channel,
};
pub use script::evaluate_project;

/// Internals the engine's own integration tests drive directly: the HTTP client and how many
/// exchanges validation runs captured. Not part of the API.
#[doc(hidden)]
pub mod testing {
    pub use crate::exec::SNAPSHOTS;
    pub use crate::http::{BodyMode, Client, Net, Prepared, Tls, Versions};
    pub use crate::settings::HttpSettings;
    /// The translation of a page's DevTools `Network.*` events into request records, for
    /// feeding recorded sequences through it.
    pub const BROWSER_CAPTURE: &str = crate::script::BROWSER_CAPTURE;
    /// The translation of a page's DevTools events into page metrics.
    pub const BROWSER_METRICS: &str = crate::script::BROWSER_METRICS;
    /// The translation of a page's DevTools readings into page stats and long frames.
    pub const BROWSER_STATS: &str = crate::script::BROWSER_STATS;
}
