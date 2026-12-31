//! MCP tool implementations for the `SABnzbd` API.

use std::num::NonZeroU32;

mod add;
#[cfg(test)]
mod add_tests;
mod budget;
mod confirm;
mod error;
mod history;
#[cfg(test)]
mod history_tests;
mod indexers;
mod instance;
mod instance_config;
mod job_files;
mod orphaned_jobs;
mod queue;
#[cfg(test)]
mod queue_tests;
mod registry;
#[cfg(test)]
mod request_tests;
mod schema;
mod server;
mod servers;
#[cfg(test)]
pub(crate) mod test_support;
mod upload;

#[cfg(test)]
use server::all_tools;
pub(crate) use server::{AppTools, ToolOptions, min_response_bytes};

/// Maximum number of IDs shown from each list in a write result.
const MAX_RESULT_IDS: usize = 100;

fn count_and_cap<T>(ids: &mut Vec<T>) -> usize {
    let count = ids.len();
    ids.truncate(MAX_RESULT_IDS);
    count
}

const fn default_list_limit() -> NonZeroU32 {
    const { NonZeroU32::new(20).unwrap() }
}
