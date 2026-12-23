//! Terminal client for `SABnzbd` with table, JSON and CSV output. It uses
//! shared configuration and API types from `sabnzbd-core`.
//!
//! This crate's library target is an internal entry point for the `sabnzbd`
//! binary and in-process integration tests; it is not a semver-stable public API.

mod add;
mod app;
mod cli_docs;
mod commands;
mod diagnostic;
mod history;
mod inputs;
mod instance;
mod instance_config;
mod io;
mod listing;
mod local_config;
mod orphaned_jobs;
mod output;
mod queue;
mod servers;

pub(crate) use app::command_tree;
use tracing_subscriber::filter::LevelFilter;

pub(crate) const DEFAULT_LOG_LEVEL: LevelFilter = LevelFilter::ERROR;

#[doc(hidden)]
pub use app::{App, run_cli};
#[doc(hidden)]
pub use diagnostic::Status;
#[doc(hidden)]
pub use io::Io;

#[cfg(test)]
pub(crate) async fn capture_client(
    file: &str,
) -> anyhow::Result<(wiremock::MockServer, sabnzbd_core::SabnzbdClient)> {
    let reply = sabnzbd_test_support::json_reply(file)?;
    Ok(
        sabnzbd_test_support::instance_for(sabnzbd_core::Credential::api_key("test"), reply)
            .await?,
    )
}
