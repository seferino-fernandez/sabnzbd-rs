use crate::{
    OnFinishAction,
    decode::{optional_seconds, reply_enum, signed_seconds},
};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::time::Duration;

reply_enum! {
    /// Severity of a warning logged by the instance.
    WarningLevel {
        Warning("warning") => "WARNING",
        Error("error") => "ERROR",
        Critical("critical") => "CRITICAL",
    }
}

/// Instance status, including the dashboard when requested.
#[expect(
    clippy::struct_excessive_bools,
    reason = "The public status contract requires independent boolean fields that can vary together"
)]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "fullstatus")]
#[doc(alias = "status")]
pub struct InstanceStatus {
    /// Instance version.
    pub version: String,
    /// Whether the queue is paused.
    pub paused: bool,
    /// Whether the instance reports all activity paused.
    pub all_paused: bool,
    /// Remaining timed pause, to the second.
    #[serde(default, rename = "pause_time_left_seconds", with = "optional_seconds")]
    #[cfg_attr(
        feature = "schema",
        schemars(skip_serializing_if = "Option::is_none", with = "Option<u64>")
    )]
    pub pause_time_left: Option<Duration>,
    /// Configured speed limit, exact to one byte per second.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub speed_limit_bytes_per_second: Option<u64>,
    /// Free temporary-folder space from GiB with two decimals (about 10 MiB).
    pub temporary_folder_free_bytes: u64,
    /// Total temporary-folder space from GiB with two decimals (about 10 MiB).
    pub temporary_folder_total_bytes: u64,
    /// Free completed-folder space from GiB with two decimals (about 10 MiB).
    pub completed_folder_free_bytes: u64,
    /// Total completed-folder space from GiB with two decimals (about 10 MiB).
    pub completed_folder_total_bytes: u64,
    /// Period download quota, precise to the last displayed digit in the instance's size text.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub quota_bytes: Option<u64>,
    /// Unused quota, precise to the last displayed digit in the instance's size text.
    ///
    /// Negative when more than the quota was downloaded.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub quota_left_bytes: Option<i64>,
    /// Exact number of cached articles.
    pub cached_articles: u32,
    /// Cache size, precise to the last displayed digit in the instance's size text.
    pub cache_bytes: u64,
    /// Exact warning count.
    pub warning_count: u32,
    /// Scheduled on-queue-finish action.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub on_finish_action: Option<OnFinishAction>,
    /// Uptime from the instance's coarse age, rounded down to the displayed unit.
    ///
    /// Negative when the instance's clock was set back to before it started.
    #[serde(rename = "uptime_seconds", with = "signed_seconds")]
    #[cfg_attr(feature = "schema", schemars(with = "i64"))]
    pub uptime: SignedDuration,
    /// Process identifier of the instance.
    pub process_id: u32,
    /// Active language code.
    pub language: String,
    /// Whether the active language reads right to left.
    pub right_to_left: bool,
    /// Active color scheme.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub color_scheme: Option<String>,
    /// Configuration help URL.
    pub help_url: String,
    /// Configured URL base path.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub url_base: Option<String>,
    /// Whether the instance runs on Windows.
    pub windows: bool,
    /// Whether the instance runs on macOS.
    pub macos: bool,
    /// Whether machine power actions are available.
    pub power_options: bool,
    /// Whether the scheduler has paused post-processing.
    pub post_processing_pause_scheduled: bool,
    /// Version of a newer available release.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub new_release: Option<String>,
    /// URL for the newer release.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub new_release_url: Option<String>,
    /// Version and revision used to refresh static assets.
    pub cache_buster: String,
    /// Path to the instance data folder.
    pub data_folder: String,
    /// Path to the instance home folder.
    pub home_folder: String,
    /// Path to the web interface templates.
    pub web_folder: String,
    /// Path to the Temporary folder.
    #[doc(alias = "downloaddir", alias = "download_dir")]
    pub temporary_folder: String,
    /// Path to the Completed folder.
    #[doc(alias = "completedir", alias = "complete_dir")]
    pub completed_folder: String,
    /// Path to the instance configuration file.
    pub config_file: String,
    /// Path to the instance log file.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub log_file: Option<String>,
    /// Path to the web server log file.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub web_log_file: Option<String>,
    /// Numeric log level.
    pub log_level: i8,
    /// Load average and memory usage as reported by the instance.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub load_average: Option<String>,
    /// Exact number of assembler delays today.
    pub assembler_delays_today: u32,
    /// Folder names of orphaned jobs.
    pub orphaned_jobs: Vec<String>,
    /// Warnings the instance has logged.
    pub warnings: Vec<Warning>,
    /// Pystone performance test score, if measured.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub processor_score: Option<u32>,
    /// Temporary folder performance test, measured to one decimal in MiB/s.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub temporary_folder_speed_bytes_per_second: Option<u64>,
    /// Completed folder performance test, measured to one decimal in MiB/s.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub completed_folder_speed_bytes_per_second: Option<u64>,
    /// Internet performance test, measured to two decimals in MiB/s.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub internet_speed_bytes_per_second: Option<u64>,
    /// Address and DNS information, omitted when skipped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dashboard: Option<Dashboard>,
    /// Configured Servers reported by the instance.
    pub servers: Vec<InstanceStatusServer>,
}

/// Network information returned with instance status.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Dashboard {
    /// Active SOCKS5 proxy address.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub socks5_proxy: Option<String>,
    /// Local IPv4 address.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub local_ipv4: Option<String>,
    /// Public IPv4 address.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub public_ipv4: Option<String>,
    /// IPv6 address.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub ipv6: Option<String>,
    /// Whether the DNS check succeeded.
    pub dns_lookup_works: bool,
}

/// Instance status for one Server.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct InstanceStatusServer {
    /// Display name of the server.
    pub display_name: String,
    /// Whether this server is active. Blocked servers are inactive.
    pub active: bool,
    /// Exact count of active connections.
    pub active_connections: u32,
    /// Exact count of configured connections.
    pub total_connections: u32,
    /// Connections currently fetching an article.
    pub busy_connections: Vec<ServerConnection>,
    /// Whether TLS is enabled for the server.
    pub tls: bool,
    /// TLS information from the connection.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub tls_info: Option<String>,
    /// Resolved server address.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub address: Option<String>,
    /// Canonical name from address resolution.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub canonical_name: Option<String>,
    /// Warning text reported for the server.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub warning: Option<String>,
    /// Error text reported for the server.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub error: Option<String>,
    /// Configured priority of the server.
    pub priority: u8,
    /// Whether the server is optional.
    pub optional: bool,
    /// Transfer rate, precise to the last digit shown in the instance's rate text.
    pub speed_bytes_per_second: u64,
}

/// One busy server connection.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct ServerConnection {
    /// Connection thread number.
    pub thread: u32,
    /// Identifier of the article being fetched.
    pub article: String,
    /// Name of the file being downloaded.
    pub file_name: String,
    /// Name of the job being downloaded.
    pub job_name: String,
}

/// A past warning, error or critical event logged by the instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Warning {
    /// Severity of the logged event.
    pub level: WarningLevel,
    /// Warning text.
    pub text: String,
    /// When the instance logged the warning, to the second.
    #[cfg_attr(feature = "schema", schemars(with = "crate::decode::Timestamp"))]
    pub logged_at: Timestamp,
    /// Source location reported for the warning.
    pub origin: String,
}
