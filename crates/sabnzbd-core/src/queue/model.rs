use super::{JobFileId, JobId};
use crate::decode::{optional_seconds, optional_signed_seconds, reply_enum, seconds};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::time::Duration;

reply_enum! {
    /// What the queue as a whole is doing.
    #[doc(alias = "status")]
    QueueStatus {
        Downloading("downloading") => "Downloading",
        Paused("paused") => "Paused",
        Idle("idle") => "Idle",
    }
}
reply_enum! {
    /// Current state of one queue job.
    #[doc(alias = "status")]
    QueueJobStatus {
        Downloading("downloading") => "Downloading",
        #[doc(alias = "Queued")]
        Waiting("waiting") => "Waiting" | "Queued",
        Paused("paused") => "Paused",
        Propagating("propagating") => "Propagating",
        Checking("checking") => "Checking",
        Fetching("fetching") => "Fetching",
        Grabbing("grabbing") => "Grabbing",
    }
}
reply_enum! {
    /// A job's scheduling priority. Only the instance assigns repair priority.
    Priority {
        Low("low") => "Low",
        Normal("normal") => "Normal",
        High("high") => "High",
        Force("force") => "Force",
        Repair("repair") => "Repair",
    }
}
reply_enum! {
    /// How far the job proceeds through post-processing.
    #[doc(alias = "pp", alias = "unpackopts", alias = "opts")]
    PostProcessingLevel {
        DownloadOnly("download_only") => "0",
        Repair("repair") => "1",
        Unpack("unpack") => "2",
        Delete("delete") => "3",
    }
}
reply_enum! {
    /// The action scheduled for when the queue empties.
    #[doc(alias = "finishaction", alias = "complete_action")]
    OnFinishAction {
        ShutDownInstance("shut_down_instance") => "shutdown_program",
        ShutDownMachine("shut_down_machine") => "shutdown_pc",
        HibernateMachine("hibernate_machine") => "hibernate_pc",
        StandbyMachine("standby_machine") => "standby_pc",
    }
}

reply_enum! {
    /// Current state of a file in a queue job.
    #[doc(alias = "status")]
    JobFileStatus {
        Finished("finished") => "finished",
        Active("active") => "active",
        Queued("queued") => "queued",
    }
}

/// One file in a queue job.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "nzf")]
pub struct JobFile {
    /// Opaque file identifier.
    #[doc(alias = "nzf_id")]
    pub id: JobFileId,
    /// File name.
    pub name: String,
    /// Current file status.
    pub status: JobFileStatus,
    /// Exact file size in bytes.
    pub size_bytes: u64,
    /// Remaining size from MiB with two decimals (about 10 KiB).
    pub size_left_bytes: u64,
    /// Article age, rounded down to the displayed unit.
    ///
    /// Negative when the article is dated after the instance's clock. Any such date less than a
    /// day ahead reads as minus one day.
    #[serde(default, rename = "age_seconds", with = "optional_signed_seconds")]
    #[cfg_attr(
        feature = "schema",
        schemars(skip_serializing_if = "Option::is_none", with = "Option<i64>")
    )]
    pub age: Option<SignedDuration>,
    /// PAR2 set name when the instance reports it.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub par2_set: Option<String>,
}

/// Queue totals and matching jobs from one listing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Queue {
    /// Instance version.
    pub version: String,
    /// Current queue status.
    pub status: QueueStatus,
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
    /// Download rate from KiB per second with two decimals (about 10 bytes/s).
    pub speed_bytes_per_second: u64,
    /// Configured speed limit, exact to one byte per second.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub speed_limit_bytes_per_second: Option<u64>,
    /// Total active size from MiB with two decimals (about 10 KiB).
    pub size_bytes: u64,
    /// Remaining active size from MiB with two decimals (about 10 KiB).
    pub size_left_bytes: u64,
    /// Estimated download time remaining, to the second.
    #[serde(rename = "time_left_seconds", with = "seconds")]
    #[cfg_attr(feature = "schema", schemars(with = "u64"))]
    pub time_left: Duration,
    /// Exact count matching the search text and job ids, before category, priority and paging.
    /// With neither search nor ids this counts the whole queue.
    pub jobs_matching_search: u32,
    /// Exact count covered by the two sizes, excluding paused and checking jobs and including forced jobs.
    pub active_jobs: u32,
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
    /// The selected jobs in queue order.
    #[doc(alias = "slots")]
    pub jobs: Vec<QueueJob>,
}

/// A job waiting in the queue or downloading.
#[doc(alias = "slot", alias = "nzo")]
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct QueueJob {
    /// Opaque job identifier.
    #[doc(alias = "nzo_id")]
    pub id: JobId,
    /// Exact zero-based queue position.
    pub position: u32,
    /// Display name.
    pub name: String,
    /// Current job status.
    pub status: QueueJobStatus,
    /// Scheduling priority.
    pub priority: Priority,
    /// Assigned category, if known.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "cat")]
    pub category: Option<CategoryName>,
    /// Post-processing requested for this job.
    #[doc(alias = "unpackopts")]
    pub post_processing_level: PostProcessingLevel,
    /// Selected user script.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub script: Option<String>,
    /// Localized display text. These labels must never be matched on.
    pub labels: Vec<String>,
    /// Job archive password, if present.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub password: Option<String>,
    /// Job size from MiB with two decimals (about 10 KiB).
    pub size_bytes: u64,
    /// Remaining size from MiB with two decimals (about 10 KiB).
    pub size_left_bytes: u64,
    /// Missing data from MiB with two decimals (about 10 KiB).
    pub missing_bytes: u64,
    /// Download progress, in whole percentage points.
    pub percentage: u8,
    /// Volume progress while unpacking during download.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub direct_unpack: Option<DirectUnpack>,
    /// Estimated time remaining, to the second.
    #[serde(rename = "time_left_seconds", with = "seconds")]
    #[cfg_attr(feature = "schema", schemars(with = "u64"))]
    pub time_left: Duration,
    /// Average article age, rounded down to the displayed unit.
    ///
    /// Negative when the articles are dated after the instance's clock. Any such date less than a
    /// day ahead reads as minus one day.
    #[serde(
        default,
        rename = "average_age_seconds",
        with = "optional_signed_seconds"
    )]
    #[cfg_attr(
        feature = "schema",
        schemars(skip_serializing_if = "Option::is_none", with = "Option<i64>")
    )]
    pub average_age: Option<SignedDuration>,
    /// Instant the job was added, to the second.
    #[cfg_attr(
        feature = "schema",
        schemars(
            skip_serializing_if = "Option::is_none",
            with = "Option<crate::decode::Timestamp>"
        )
    )]
    pub added_at: Option<Timestamp>,
}

/// Progress unpacking volumes while the download is running.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct DirectUnpack {
    /// Volume of the current archive set being unpacked, counted from one.
    ///
    /// Zero until unpacking starts.
    pub current_volume: u32,
    /// Volumes known in the current archive set.
    ///
    /// Absent when the instance has not matched the volumes to a set, as with obfuscated file names.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub total_volumes: Option<u32>,
}

/// The instance's default category or a user-chosen category name.
#[doc(alias = "cat")]
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(
        with = "String",
        description = "The default category (*) or a user-chosen category name."
    )
)]
#[serde(from = "String", into = "String")]
#[non_exhaustive]
pub enum CategoryName {
    /// The default category (`*`).
    #[doc(alias = "*", alias = "None")]
    Default,
    /// A user-chosen name.
    Named(String),
}

impl From<String> for CategoryName {
    fn from(name: String) -> Self {
        if name == "*" {
            Self::Default
        } else {
            Self::Named(name)
        }
    }
}

impl From<CategoryName> for String {
    fn from(name: CategoryName) -> Self {
        match name {
            CategoryName::Default => "*".into(),
            CategoryName::Named(name) => name,
        }
    }
}

/// A script override for a job.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "String")
)]
#[non_exhaustive]
pub enum ScriptChoice {
    /// Run no script.
    #[doc(alias = "None")]
    NoScript,
    /// Run a named script.
    Named(String),
}

impl From<String> for ScriptChoice {
    fn from(text: String) -> Self {
        if text.eq_ignore_ascii_case("None") {
            Self::NoScript
        } else {
            Self::Named(text)
        }
    }
}

impl From<ScriptChoice> for String {
    fn from(value: ScriptChoice) -> Self {
        match value {
            ScriptChoice::NoScript => "None".to_owned(),
            ScriptChoice::Named(name) => name,
        }
    }
}
