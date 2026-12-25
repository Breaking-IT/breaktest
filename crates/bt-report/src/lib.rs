//! Shared, offline reports of saved BreakTest runs.
mod html;
mod markdown;
mod model;
mod output;

pub use html::{Clock, comparison_html, html};
pub use markdown::markdown;
pub use model::{Report, Run, Scenario, Threshold, Tick, Workload, json, load};
pub use output::{check_destination, write_file};
