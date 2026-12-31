use std::time::Duration;

use clap::Args;
use sabnzbd_core::input;
use sabnzbd_core::{
    CategoryChanges, IndexerChanges, RssFeedChanges, ServerChanges, ServerQuota, SorterChanges,
    input::{CertificateVerification, PostProcessingLevel, Priority, SorterJobType},
};

use super::named::PreparedNamedConfig;
use crate::{
    commands::Confirmation,
    diagnostic::CliError,
    inputs::{self, LocalFilePath},
    io::Io,
    listing::binary_size,
};

pub(super) const QUOTA_CAVEAT: &str = "A server quota is counted from when it was set. SABnzbd restarts the count on any save that does not give the quota exactly as it is stored, letter for letter: `100G` and `107374182400` are the same amount and still restart it, and so does leaving out `--quota`. Nothing in the reply says the count moved. To keep the count, read the stored text with `instance-config get servers <NAME>` and repeat it. A server with no quota is not affected.";

#[derive(Args)]
pub(crate) struct NamedEntry {
    /// Entry name in the instance configuration.
    pub(super) name: input::ConfigEntryName,
    #[command(flatten)]
    pub(super) confirmation: Confirmation,
}

#[derive(Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Enabled, required, optional and quota removal are independent settings; clap rejects each conflicting flag pair"
)]
pub(crate) struct SaveServer {
    #[command(flatten)]
    pub(super) entry: NamedEntry,
    /// Display name.
    #[arg(long, value_name = "TEXT")]
    display_name: Option<String>,
    #[command(flatten)]
    connection: ServerConnection,
    /// Enable the server.
    #[arg(long, conflicts_with = "no_enabled")]
    enabled: bool,
    /// Disable the server.
    #[arg(long)]
    no_enabled: bool,
    /// Mark the server as required.
    #[arg(long, conflicts_with = "no_required")]
    required: bool,
    /// Clear the required setting.
    #[arg(long)]
    no_required: bool,
    /// Mark the server as optional.
    #[arg(long, conflicts_with = "no_optional")]
    optional: bool,
    /// Clear the optional setting.
    #[arg(long)]
    no_optional: bool,
    /// Number of articles per pipelined request.
    #[arg(long, value_name = "N")]
    articles_per_request: Option<u32>,
    /// Article retention in whole days.
    #[arg(long, value_name = "DAYS", value_parser = retention_days)]
    retention: Option<sabnzbd_core::ServerRetention>,
    /// Account expiration date.
    #[arg(long, value_name = "TEXT")]
    account_expiration_date: Option<String>,
    /// Set the quota using this exact text.
    #[arg(long, value_name = "TEXT", conflicts_with = "no_quota")]
    quota: Option<String>,
    /// Remove the quota.
    #[arg(long)]
    no_quota: bool,
    /// Server priority from 0 to 99.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(0..=99))]
    priority: Option<u8>,
    /// Server notes.
    #[arg(long, value_name = "TEXT")]
    notes: Option<String>,
}

impl SaveServer {
    pub(super) fn prepare(
        self,
        io: &Io,
    ) -> Result<(input::ConfigEntryName, ServerChanges), CliError> {
        let mut changes = ServerChanges::new();
        if let Some(value) = self.display_name {
            changes = changes.display_name(value);
        }
        changes = self.connection.apply(changes, io)?;
        if let Some(value) = boolean_change(self.enabled, self.no_enabled) {
            changes = changes.enabled(value);
        }
        if let Some(value) = boolean_change(self.required, self.no_required) {
            changes = changes.required(value);
        }
        if let Some(value) = boolean_change(self.optional, self.no_optional) {
            changes = changes.optional(value);
        }
        if let Some(value) = self.articles_per_request {
            changes = changes.articles_per_request(value);
        }
        if let Some(value) = self.retention {
            changes = changes.retention(value);
        }
        if let Some(value) = self.account_expiration_date {
            changes = changes.account_expiration_date(value);
        }
        if let Some(value) = self.quota {
            changes = changes.quota(
                ServerQuota::new(value)
                    .map_err(|error| CliError::usage(format!("--quota: {error}")))?,
            );
        } else if self.no_quota {
            changes = changes.remove_quota();
        }
        if let Some(value) = self.priority {
            changes = changes.priority(value);
        }
        if let Some(value) = self.notes {
            changes = changes.notes(value);
        }
        Ok((self.entry.name, changes))
    }
}

#[derive(Args)]
struct ServerConnection {
    /// Server host.
    #[arg(long)]
    host: Option<String>,
    /// Server port.
    #[arg(long)]
    port: Option<u16>,
    /// Server timeout in whole seconds.
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u64>,
    /// Server username.
    #[arg(long)]
    username: Option<String>,
    /// Read the password from a local file, trimming trailing whitespace.
    #[arg(long, value_name = "FILE")]
    password_file: Option<LocalFilePath>,
    /// Number of connections.
    #[arg(long, value_name = "N")]
    connections: Option<u32>,
    /// Use TLS.
    #[arg(long, conflicts_with = "no_tls")]
    tls: bool,
    /// Disable TLS.
    #[arg(long)]
    no_tls: bool,
    /// TLS certificate verification level.
    #[arg(long, value_enum, value_name = "LEVEL")]
    certificate_verification: Option<CertificateVerification>,
    /// TLS cipher list.
    #[arg(long, value_name = "TEXT")]
    tls_ciphers: Option<String>,
}

impl ServerConnection {
    fn apply(self, mut changes: ServerChanges, io: &Io) -> Result<ServerChanges, CliError> {
        if let Some(value) = self.host {
            changes = changes.host(value);
        }
        if let Some(value) = self.port {
            changes = changes.port(value);
        }
        if let Some(value) = self.timeout {
            changes = changes.timeout(sabnzbd_core::ServerTimeout::from_seconds(value));
        }
        if let Some(value) = self.username {
            changes = changes.username(value);
        }
        if let Some(path) = self.password_file {
            changes = changes.password(inputs::read_password_file(path.as_path(), io)?);
        }
        if let Some(value) = self.connections {
            changes = changes.connections(value);
        }
        if let Some(value) = boolean_change(self.tls, self.no_tls) {
            changes = changes.tls(value);
        }
        if let Some(value) = self.certificate_verification {
            changes = changes.certificate_verification(value);
        }
        if let Some(value) = self.tls_ciphers {
            changes = changes.tls_ciphers(value);
        }
        Ok(changes)
    }
}

#[derive(Args)]
struct JobSettings {
    /// Post-processing level.
    #[arg(long, value_enum, value_name = "LEVEL")]
    post_processing: Option<PostProcessingLevel>,
    /// Script to run.
    #[arg(long, conflicts_with = "no_script")]
    script: Option<input::ScriptName>,
    /// Disable the script.
    #[arg(long)]
    no_script: bool,
    /// Job priority.
    #[arg(long, value_enum)]
    priority: Option<Priority>,
}

fn script_change(
    script: Option<input::ScriptName>,
    no_script: bool,
) -> Option<input::ScriptChoice> {
    script
        .map(input::ScriptChoice::Named)
        .or_else(|| no_script.then_some(input::ScriptChoice::NoScript))
}

#[derive(Args)]
pub(crate) struct SaveCategory {
    #[command(flatten)]
    pub(super) entry: NamedEntry,
    /// Category order.
    #[arg(long, value_name = "N")]
    order: Option<u32>,
    #[command(flatten)]
    job: JobSettings,
    /// Destination folder on the instance.
    #[arg(long, value_name = "PATH")]
    folder: Option<String>,
    /// Indexer category. Repeat to replace the list.
    #[arg(long, value_name = "TEXT")]
    indexer_category: Vec<String>,
}

impl SaveCategory {
    pub(super) fn prepare(self) -> (input::ConfigEntryName, CategoryChanges) {
        let mut changes = CategoryChanges::new();
        if let Some(value) = self.order {
            changes = changes.order(value);
        }
        if let Some(value) = self.job.post_processing {
            changes = changes.post_processing_level(value);
        }
        if let Some(value) = self.job.priority {
            changes = changes.priority(value);
        }
        if let Some(value) = script_change(self.job.script, self.job.no_script) {
            changes = changes.script(value);
        }
        if let Some(value) = self.folder {
            changes = changes.folder(value);
        }
        if !self.indexer_category.is_empty() {
            changes = changes.indexer_categories(self.indexer_category);
        }
        (self.entry.name, changes)
    }
}

#[derive(Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Enabled and fetching duplicates are independent settings; clap rejects each conflicting flag pair"
)]
pub(crate) struct SaveRssFeed {
    #[command(flatten)]
    pub(super) entry: NamedEntry,
    /// Feed URL. Repeat to replace the list.
    #[arg(long)]
    url: Vec<String>,
    /// Category for jobs from this feed.
    #[arg(long)]
    category: Option<input::CategoryName>,
    #[command(flatten)]
    job: JobSettings,
    /// Enable the feed.
    #[arg(long, conflicts_with = "no_enabled")]
    enabled: bool,
    /// Disable the feed.
    #[arg(long)]
    no_enabled: bool,
    #[arg(
        long,
        conflicts_with = "no_fetch_duplicates",
        help = "Fetch an NZB before checking for duplicates, for feeds that only remove items once they are fetched. Needs SABnzbd 5.2 or later."
    )]
    fetch_duplicates: bool,
    /// Check for duplicates before fetching an NZB.
    #[arg(long)]
    no_fetch_duplicates: bool,
}

impl SaveRssFeed {
    pub(super) fn prepare(self) -> PreparedNamedConfig {
        let mut changes = RssFeedChanges::new();
        if !self.url.is_empty() {
            changes = changes.urls(self.url);
        }
        if let Some(value) = self.category {
            changes = changes.category(value);
        }
        if let Some(value) = self.job.post_processing {
            changes = changes.post_processing_level(value);
        }
        if let Some(value) = self.job.priority {
            changes = changes.priority(value);
        }
        if let Some(value) = script_change(self.job.script, self.job.no_script) {
            changes = changes.script(value);
        }
        if let Some(value) = boolean_change(self.enabled, self.no_enabled) {
            changes = changes.enabled(value);
        }
        let fetch_duplicates = boolean_change(self.fetch_duplicates, self.no_fetch_duplicates);
        if let Some(value) = fetch_duplicates {
            changes = changes.fetch_duplicates(value);
        }
        PreparedNamedConfig::SaveRssFeed {
            name: self.entry.name,
            changes,
            sets_fetch_duplicates: fetch_duplicates.is_some(),
        }
    }
}

#[derive(Args)]
pub(crate) struct SaveSorter {
    #[command(flatten)]
    pub(super) entry: NamedEntry,
    /// Sorter order.
    #[arg(long, value_name = "N")]
    order: Option<u32>,
    /// Minimum size in bytes or with a K, M or G suffix.
    #[arg(long, value_name = "SIZE", value_parser = |text: &str| binary_size(text, "minimum size is too large"))]
    min_size: Option<u64>,
    /// Label for multipart releases.
    #[arg(long, value_name = "TEXT")]
    multipart_label: Option<String>,
    /// Sorting pattern.
    #[arg(long, value_name = "TEXT")]
    sort_string: Option<String>,
    /// Category to match. Repeat to replace the list.
    #[arg(long)]
    category: Vec<input::CategoryName>,
    /// Job type to match. Repeat to replace the list.
    #[arg(long, value_enum, value_name = "TYPE")]
    job_type: Vec<SorterJobType>,
    /// Activate the sorter.
    #[arg(long, conflicts_with = "no_active")]
    active: bool,
    /// Deactivate the sorter.
    #[arg(long)]
    no_active: bool,
}

impl SaveSorter {
    pub(super) fn prepare(self) -> (input::ConfigEntryName, SorterChanges) {
        let mut changes = SorterChanges::new();
        if let Some(value) = self.order {
            changes = changes.order(value);
        }
        if let Some(value) = self.min_size {
            changes = changes.min_size_bytes(value);
        }
        if let Some(value) = self.multipart_label {
            changes = changes.multipart_label(value);
        }
        if let Some(value) = self.sort_string {
            changes = changes.sort_string(value);
        }
        if !self.category.is_empty() {
            changes = changes.categories(self.category);
        }
        if !self.job_type.is_empty() {
            changes = changes.job_types(self.job_type);
        }
        if let Some(value) = boolean_change(self.active, self.no_active) {
            changes = changes.active(value);
        }
        (self.entry.name, changes)
    }
}

#[derive(Args)]
pub(crate) struct SaveIndexer {
    #[command(flatten)]
    pub(super) entry: NamedEntry,
    /// Indexer URL.
    #[arg(long)]
    url: Option<String>,
    /// Read the indexer's API key from a local file, trimming trailing whitespace.
    #[arg(long, value_name = "FILE")]
    indexer_key_file: Option<LocalFilePath>,
    /// Path of the API under the indexer URL. A new indexer has /api.
    #[arg(long, value_name = "PATH")]
    api_path: Option<String>,
    /// Use the indexer in searches.
    #[arg(long, conflicts_with = "no_enabled")]
    enabled: bool,
    /// Leave the indexer out of searches.
    #[arg(long)]
    no_enabled: bool,
    /// Notes about the indexer.
    #[arg(long, value_name = "TEXT")]
    notes: Option<String>,
}

impl SaveIndexer {
    pub(super) fn prepare(
        self,
        io: &Io,
    ) -> Result<(input::ConfigEntryName, IndexerChanges), CliError> {
        let mut changes = IndexerChanges::new();
        if let Some(value) = self.url {
            changes = changes.url(value);
        }
        if let Some(path) = self.indexer_key_file {
            changes = changes.api_key(inputs::read_indexer_key_file(path.as_path(), io)?);
        }
        if let Some(value) = self.api_path {
            changes = changes.api_path(value);
        }
        if let Some(value) = boolean_change(self.enabled, self.no_enabled) {
            changes = changes.enabled(value);
        }
        if let Some(value) = self.notes {
            changes = changes.notes(value);
        }
        Ok((self.entry.name, changes))
    }
}

fn boolean_change(enable: bool, disable: bool) -> Option<bool> {
    (enable || disable).then_some(enable)
}

fn retention_days(text: &str) -> Result<sabnzbd_core::ServerRetention, &'static str> {
    text.parse::<u64>()
        .map_err(|_parse_error| "expected a whole number of days")?
        .checked_mul(86_400)
        .map(Duration::from_secs)
        .ok_or("retention is too large")?
        .try_into()
        .map_err(|_invalid_duration| "expected whole days")
}
