use crate::{CategoryName, CredentialKind, JobFile, JobFileId, JobId, SettingValue, Warning};
use serde::{Deserialize, Serialize};

/// Version reported by the instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct VersionResult {
    /// Instance version string.
    pub version: String,
}

/// Result of checking the configured credential.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct CredentialResult {
    /// Kind of key reported by the instance.
    pub credential: CredentialKind,
}

/// Result of adding an NZB.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct AddedJobs {
    /// Job IDs assigned by the instance, in reply order.
    pub job_ids: Vec<JobId>,
}

/// Result of moving a job or changing its priority.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct JobPosition {
    /// New queue position, counting from zero.
    pub position: u32,
}

/// Result of deleting selected queue jobs.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct DeletedJobs {
    /// Job IDs the instance reports deleting.
    pub deleted_job_ids: Vec<JobId>,
    /// Requested IDs absent from the reply, in request order.
    pub not_found_job_ids: Vec<JobId>,
}

/// Result of purging the queue, optionally by search.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct DeletedAllJobs {
    /// Job IDs the instance reports deleting.
    pub deleted_job_ids: Vec<JobId>,
}

/// Files reported for a queue job.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct JobFiles {
    /// Files in the order reported by the instance.
    pub job_files: Vec<JobFile>,
}

/// One page of the files reported for a queue job.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct JobFilesPage {
    /// Files on the page, in the order reported by the instance.
    pub job_files: Vec<JobFile>,
    /// Number of files on all pages.
    pub total: usize,
}

/// Result of deleting selected job files.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct DeletedJobFiles {
    /// File IDs the instance reports deleting.
    pub deleted_job_file_ids: Vec<JobFileId>,
    /// Requested file IDs absent from the reply, in request order.
    pub not_found_job_file_ids: Vec<JobFileId>,
}

/// Result of retrying one history job.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct RetriedJob {
    /// New ID assigned to the job.
    pub job_id: JobId,
}

/// Warnings from the instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Warnings {
    /// Warnings in the order reported by the instance.
    pub warnings: Vec<Warning>,
}

/// Category names from the instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Categories {
    /// Available category names.
    pub categories: Vec<CategoryName>,
}

/// Scripts available on the instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Scripts {
    /// Available script names, excluding the no-script choice.
    pub scripts: Vec<String>,
}

/// Log returned by the instance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct InstanceLog {
    /// Log text.
    pub log: String,
}

/// Result of changing a configuration setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct StoredSetting {
    /// Value stored by the instance after the change.
    pub value: SettingValue,
}

/// Result of requesting new HTTPS certificates.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct RegeneratedCertificates {
    /// Whether the instance regenerated its certificates.
    pub regenerated: bool,
}
