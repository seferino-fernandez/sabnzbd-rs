use crate::{
    CategoryName, JobId, PostProcessingLevel,
    decode::{optional_seconds, reply_enum},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::time::Duration;

reply_enum! {
    /// Current state of a history job.
    #[doc(alias = "status")]
    HistoryJobStatus {
        Completed("completed") => "Completed",
        Failed("failed") => "Failed",
        #[doc(alias = "Queued")]
        Waiting("waiting") => "Queued" | "Waiting",
        QuickCheck("quick_check") => "QuickCheck",
        Verifying("verifying") => "Verifying",
        Repairing("repairing") => "Repairing",
        Fetching("fetching") => "Fetching",
        Extracting("extracting") => "Extracting",
        Moving("moving") => "Moving",
        Running("running") => "Running",
    }
}

/// A listing of history or the archive and the instance's transfer totals.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct History {
    /// Instance version.
    pub version: String,
    /// All-time transfer total, precise to the displayed digit.
    pub total_bytes: u64,
    /// Month transfer total, precise to the displayed digit.
    pub month_bytes: u64,
    /// Week transfer total, precise to the displayed digit.
    pub week_bytes: u64,
    /// Day transfer total, precise to the displayed digit.
    pub day_bytes: u64,
    /// Number of jobs matching the query before paging.
    pub job_count: u32,
    /// Number of matching jobs still in post-processing, including waiting jobs.
    pub post_processing_jobs: u32,
    /// Instance change counter, with no time unit. Pass it to
    /// [`crate::HistoryHandle::list_if_changed`] to poll the same query.
    pub change_counter: u64,
    /// Jobs on the returned page, in instance order.
    #[doc(alias = "slots")]
    pub jobs: Vec<HistoryJob>,
}

/// A job from history, the archive, or the post-processing queue.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "slot", alias = "nzo")]
pub struct HistoryJob {
    /// Opaque job identifier.
    #[doc(alias = "nzo_id")]
    pub id: JobId,
    /// Job name.
    pub name: String,
    /// Original NZB name.
    pub nzb_name: String,
    /// Current job status.
    pub status: HistoryJobStatus,
    /// Selected category.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub category: Option<CategoryName>,
    /// Selected post-processing level.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "pp")]
    pub post_processing_level: Option<PostProcessingLevel>,
    /// Selected script name.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub script: Option<String>,
    /// URL the instance fetched the NZB from.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub source_url: Option<String>,
    /// URL for additional information about the download.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub details_url: Option<String>,
    /// Job report value returned by the instance.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub report: Option<String>,
    /// Completed folder reported by the instance.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub completed_folder: Option<String>,
    /// Temporary folder.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub temporary_folder: Option<String>,
    /// Exact downloaded size in bytes.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub size_bytes: Option<u64>,
    /// Reported download time, to the second. Absent when the instance reports zero.
    #[serde(default, rename = "download_time_seconds", with = "optional_seconds")]
    #[cfg_attr(
        feature = "schema",
        schemars(skip_serializing_if = "Option::is_none", with = "Option<u64>")
    )]
    pub download_time: Option<Duration>,
    /// Reported post-processing time, to the second. Absent when the instance reports zero.
    #[serde(
        default,
        rename = "post_processing_time_seconds",
        with = "optional_seconds"
    )]
    #[cfg_attr(
        feature = "schema",
        schemars(skip_serializing_if = "Option::is_none", with = "Option<u64>")
    )]
    #[doc(alias = "postproc_time")]
    pub post_processing_time: Option<Duration>,
    /// Completion timestamp reported by the instance, to the second.
    /// While a job is in post-processing, the instance supplies the time of the listing.
    #[cfg_attr(feature = "schema", schemars(with = "crate::decode::Timestamp"))]
    pub completed_at: Timestamp,
    /// Instant the job was added, to the second.
    #[cfg_attr(
        feature = "schema",
        schemars(
            skip_serializing_if = "Option::is_none",
            with = "Option<crate::decode::Timestamp>"
        )
    )]
    pub added_at: Option<Timestamp>,
    /// Failure text from the instance.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub failure_message: Option<String>,
    /// Last line from the script.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub script_last_line: Option<String>,
    /// Action text from the instance.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub action_line: Option<String>,
    /// Log of the stages the instance reports, in reply order.
    pub stage_log: Vec<StageLogEntry>,
    /// MD5 digest reported by the instance.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub md5sum: Option<String>,
    /// Key used by the instance for duplicate detection.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub duplicate_key: Option<String>,
    /// Series information reported by the instance.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub series: Option<String>,
    /// Job archive password.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub password: Option<String>,
    /// Whether the job is in the archive.
    pub archived: bool,
    /// Whether the job is currently active in post-processing.
    #[doc(alias = "loaded")]
    pub post_processing_active: bool,
    /// Whether the instance reports that this job can be retried.
    pub retryable: bool,
}

/// Log text for a single history stage.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "stage_log")]
pub struct StageLogEntry {
    /// Stage name.
    pub stage: String,
    /// Lines from the instance or script, in reply order.
    pub lines: Vec<String>,
}

/// Everything a history job's script printed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "script_log")]
pub struct ScriptLog {
    /// Log text, which is empty when the instance has none for the job.
    pub log: String,
}

/// The instance's reported results from retrying history jobs in bulk.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct RetryAllOutcome {
    /// New job IDs in the order returned by the instance.
    pub job_ids: Vec<JobId>,
    /// Number of jobs the instance could not retry.
    pub failed: u32,
}
