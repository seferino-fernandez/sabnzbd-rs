//! History listings and job operations.

use std::num::{NonZeroU32, NonZeroUsize};

use sabnzbd_core::input::{self, HistoryJobStatus, HistorySelection, NonBlank, NonEmpty};
use sabnzbd_core::{
    Call, CategoryName, DeleteOptions, History, HistoryBulkFilter, HistoryJob, HistoryQuery, JobId,
    PostProcessingLevel, RetriedJob, RetryAllOutcome, RetryOptions, SabnzbdClient, StageLogEntry,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::budget::Narrowing;
use super::confirm::format_ids;
use super::error::ToolError;
use super::registry::{EmptyParams, ToolRegistry, ToolSpec};
use super::upload::read_nzb_upload;
use super::{MAX_RESULT_IDS, count_and_cap, default_list_limit};

const ARCHIVE_WARNING: &str = "Nothing here moves a job back out of the archive, and on an instance with its archive disabled this deletes them for good.";

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListHistory {
    /// Job name filter. The instance treats asterisks, percent signs and spaces as any text, and an underscore as any one character. A leading ^ matches the start of the name, and without one a trailing $ matches its end. Omitted, all names match.
    #[serde(default)]
    search: Option<String>,
    /// Category names from `sabnzbd_list_categories`, including "*" for the default category. Omitted, all categories match.
    #[serde(default)]
    categories: Option<NonEmpty<input::CategoryFilter>>,
    /// History job IDs from `sabnzbd_list_history`. Omitted, all matching jobs are eligible.
    #[serde(default)]
    job_ids: Option<NonEmpty<JobId>>,
    /// History statuses to include. Omitted, all statuses match unless `failed_only` is true.
    #[serde(default)]
    statuses: Option<NonEmpty<HistoryJobStatus>>,
    /// Selects only failed jobs, equivalent to statuses containing only failed. It cannot be used with statuses.
    #[serde(default)]
    failed_only: bool,
    /// Lists the archive instead of the normal history. Omitted, only the normal history is listed.
    #[serde(default)]
    archive: bool,
    /// Includes each job's stage log. Omitted, stage logs are left out.
    #[serde(default)]
    include_stage_log: bool,
    /// Number of matching jobs to skip from the top, zero by default.
    #[serde(default)]
    start: Option<u32>,
    /// Maximum jobs to return. The default of 20 leaves later jobs for another page.
    #[serde(default = "default_list_limit")]
    limit: NonZeroU32,
}

impl ListHistory {
    fn query(self) -> Result<(HistoryQuery, bool), ToolError> {
        let mut query = HistoryQuery::new().limit(self.limit);
        if let Some(search) = self.search {
            query = query.search(search);
        }
        if let Some(categories) = self.categories {
            query = query.categories(categories);
        }
        if let Some(ids) = self.job_ids {
            query = query.job_ids(ids);
        }
        if let Some(statuses) = self.statuses {
            if self.failed_only {
                return Err("statuses and failed_only: cannot be given together"
                    .to_owned()
                    .into());
            }
            query = query.statuses(statuses);
        } else if self.failed_only {
            query = query.failed_only();
        }
        if self.archive {
            query = query.archive();
        }
        if let Some(start) = self.start {
            query = query.start(start);
        }
        if !self.include_stage_log {
            query = query.without_stage_logs();
        }
        Ok((query, self.include_stage_log))
    }
}

#[derive(JsonSchema)]
#[schemars(with = "String", extend("format" = "date-time"), inline)]
struct SchemaTimestamp;

#[derive(Serialize, JsonSchema)]
#[schemars(rename = "History", deny_unknown_fields)]
pub(super) struct ProjectedHistory {
    /// Instance version.
    version: String,
    /// All-time transfer total, precise to the displayed digit.
    total_bytes: u64,
    /// Month transfer total, precise to the displayed digit.
    month_bytes: u64,
    /// Week transfer total, precise to the displayed digit.
    week_bytes: u64,
    /// Day transfer total, precise to the displayed digit.
    day_bytes: u64,
    /// Number of jobs matching the query before paging.
    job_count: u32,
    /// Number of matching jobs still in post-processing, including waiting jobs.
    post_processing_jobs: u32,
    #[schemars(
        description = "Instance change counter, with no time unit. Pass it to\n[`crate::HistoryHandle::list_if_changed`] to poll the same query."
    )]
    change_counter: u64,
    /// Jobs on the returned page, in instance order.
    jobs: Vec<ProjectedHistoryJob>,
}

/// A job from history, the archive, or the post-processing queue.
#[derive(Serialize, JsonSchema)]
#[schemars(rename = "HistoryJob", deny_unknown_fields)]
struct ProjectedHistoryJob {
    /// Opaque job identifier.
    id: JobId,
    /// Job name.
    name: String,
    /// Original NZB name.
    nzb_name: String,
    /// Current job status.
    status: sabnzbd_core::HistoryJobStatus,
    /// Selected category.
    #[schemars(skip_serializing_if = "Option::is_none")]
    category: Option<CategoryName>,
    /// Selected post-processing level.
    #[schemars(skip_serializing_if = "Option::is_none")]
    post_processing_level: Option<PostProcessingLevel>,
    /// Selected script name.
    #[schemars(skip_serializing_if = "Option::is_none")]
    script: Option<String>,
    /// URL the instance fetched the NZB from.
    #[schemars(skip_serializing_if = "Option::is_none")]
    source_url: Option<String>,
    /// URL for additional information about the download.
    #[schemars(skip_serializing_if = "Option::is_none")]
    details_url: Option<String>,
    /// Job report value returned by the instance.
    #[schemars(skip_serializing_if = "Option::is_none")]
    report: Option<String>,
    /// Completed folder reported by the instance.
    #[schemars(skip_serializing_if = "Option::is_none")]
    completed_folder: Option<String>,
    /// Temporary folder.
    #[schemars(skip_serializing_if = "Option::is_none")]
    temporary_folder: Option<String>,
    /// Exact downloaded size in bytes.
    #[schemars(skip_serializing_if = "Option::is_none")]
    size_bytes: Option<u64>,
    /// Reported download time, to the second. Absent when the instance reports zero.
    #[schemars(skip_serializing_if = "Option::is_none")]
    download_time_seconds: Option<u64>,
    /// Reported post-processing time, to the second. Absent when the instance reports zero.
    #[schemars(skip_serializing_if = "Option::is_none")]
    post_processing_time_seconds: Option<u64>,
    /// Completion timestamp reported by the instance, to the second.
    /// While a job is in post-processing, the instance supplies the time of the listing.
    #[schemars(with = "SchemaTimestamp")]
    completed_at: String,
    /// Instant the job was added, to the second.
    #[schemars(
        skip_serializing_if = "Option::is_none",
        with = "Option<SchemaTimestamp>"
    )]
    added_at: Option<String>,
    /// Failure text from the instance.
    #[schemars(skip_serializing_if = "Option::is_none")]
    failure_message: Option<String>,
    /// Last line from the script.
    #[schemars(skip_serializing_if = "Option::is_none")]
    script_last_line: Option<String>,
    /// Action text from the instance.
    #[schemars(skip_serializing_if = "Option::is_none")]
    action_line: Option<String>,
    /// Log of the stages the instance reports, in reply order.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<StageLogEntry>")]
    stage_log: Option<Vec<StageLogEntry>>,
    /// MD5 digest reported by the instance.
    #[schemars(skip_serializing_if = "Option::is_none")]
    md5sum: Option<String>,
    /// Key used by the instance for duplicate detection.
    #[schemars(skip_serializing_if = "Option::is_none")]
    duplicate_key: Option<String>,
    /// Series information reported by the instance.
    #[schemars(skip_serializing_if = "Option::is_none")]
    series: Option<String>,
    /// Job archive password.
    #[schemars(skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    /// Whether the job is in the archive.
    archived: bool,
    /// Whether the job is currently active in post-processing.
    post_processing_active: bool,
    /// Whether the instance reports that this job can be retried.
    retryable: bool,
}

impl ProjectedHistory {
    fn from_core(history: History, include_stage_log: bool) -> Self {
        Self {
            version: history.version,
            total_bytes: history.total_bytes,
            month_bytes: history.month_bytes,
            week_bytes: history.week_bytes,
            day_bytes: history.day_bytes,
            job_count: history.job_count,
            post_processing_jobs: history.post_processing_jobs,
            change_counter: history.change_counter,
            jobs: history
                .jobs
                .into_iter()
                .map(|job| ProjectedHistoryJob::from_core(job, include_stage_log))
                .collect(),
        }
    }
}

impl ProjectedHistoryJob {
    fn from_core(job: HistoryJob, include_stage_log: bool) -> Self {
        Self {
            id: job.id,
            name: job.name,
            nzb_name: job.nzb_name,
            status: job.status,
            category: job.category,
            post_processing_level: job.post_processing_level,
            script: job.script,
            source_url: job.source_url,
            details_url: job.details_url,
            report: job.report,
            completed_folder: job.completed_folder,
            temporary_folder: job.temporary_folder,
            size_bytes: job.size_bytes,
            download_time_seconds: job.download_time.map(|duration| duration.as_secs()),
            post_processing_time_seconds: job
                .post_processing_time
                .map(|duration| duration.as_secs()),
            completed_at: job.completed_at.to_string(),
            added_at: job.added_at.map(|timestamp| timestamp.to_string()),
            failure_message: job.failure_message,
            script_last_line: job.script_last_line,
            action_line: job.action_line,
            stage_log: include_stage_log.then_some(job.stage_log),
            md5sum: job.md5sum,
            duplicate_key: job.duplicate_key,
            series: job.series,
            password: job.password,
            archived: job.archived,
            post_processing_active: job.post_processing_active,
            retryable: job.retryable,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetScriptLog {
    /// History job ID from `sabnzbd_list_history`.
    job_id: JobId,
    /// Number of lines to skip from the top. Omitted, the page holds the last lines of the log.
    #[serde(default)]
    start: Option<usize>,
    /// Maximum lines to return. The default is 100.
    #[serde(default = "default_line_limit")]
    limit: NonZeroUsize,
}

const fn default_line_limit() -> NonZeroUsize {
    const { NonZeroUsize::new(100).unwrap() }
}

#[derive(Serialize, JsonSchema)]
struct ScriptLogPage {
    /// Number of lines in the whole log.
    line_count: usize,
    /// Number of lines above this page.
    start: usize,
    /// Lines on this page, in order.
    lines: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RetryHistoryJob {
    /// History job ID from `sabnzbd_list_history`.
    job_id: JobId,
    /// Archive password for unpacking the job. Omitted, no replacement password is supplied.
    #[serde(default)]
    password: Option<String>,
    /// Absolute path to a replacement NZB on the MCP server's machine. Omitted, the instance uses its existing job data.
    #[serde(default)]
    nzb_local_path: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct RetriedJobs {
    /// Total number of new job IDs reported by the instance.
    job_count: usize,
    /// First 100 new job IDs reported by the instance, in order.
    #[schemars(length(max = MAX_RESULT_IDS))]
    job_ids: Vec<JobId>,
    /// Number of jobs the instance could not retry.
    failed: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HistoryJobId {
    /// History job ID from `sabnzbd_list_history`.
    job_id: JobId,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HistoryJobIds {
    /// History job IDs from `sabnzbd_list_history`.
    job_ids: NonEmpty<JobId>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteHistoryJobs {
    /// History job IDs from `sabnzbd_list_history`.
    job_ids: NonEmpty<JobId>,
    /// Also deletes what failed jobs left in the temporary folder. Omitted, those files stay. Completed downloads always stay.
    #[serde(default)]
    delete_files: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteAllHistoryJobs {
    /// Selects only failed or only completed jobs. Omitted, every history job is eligible.
    #[serde(default)]
    only: Option<HistorySelection>,
    /// Job name filter. The instance treats asterisks, percent signs and spaces as any text, and an underscore as any one character. A leading ^ matches the start of the name, and without one a trailing $ matches its end. Listing the history and the archive with the same search first shows what it matches. Omitted, all names match.
    #[serde(default)]
    search: Option<NonBlank>,
    /// Also deletes what failed jobs left in the temporary folder. Omitted, those files stay. With only: completed, no files are deleted.
    #[serde(default)]
    delete_files: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ArchiveAllHistoryJobs {
    /// Selects only failed or only completed jobs. Omitted, every history job is eligible.
    #[serde(default)]
    only: Option<HistorySelection>,
    /// Job name filter. The instance treats asterisks, percent signs and spaces as any text, and an underscore as any one character. A leading ^ matches the start of the name, and without one a trailing $ matches its end. Listing with the same search first shows what it matches. Omitted, all names match.
    #[serde(default)]
    search: Option<NonBlank>,
}

fn history_bulk_filter(
    only: Option<HistorySelection>,
    search: Option<NonBlank>,
) -> HistoryBulkFilter {
    let mut filter = HistoryBulkFilter::new().only(only);
    if let Some(search) = search {
        filter = filter.search(search);
    }
    filter
}

fn history_ids_prompt(jobs: &[JobId], sentence: impl FnOnce(String) -> String) -> String {
    let count = jobs.len();
    let noun = if count == 1 { "job" } else { "jobs" };
    let message = sentence(format!("{count} history {noun}"));
    let ids = format_ids(jobs.iter().map(JobId::as_str));
    format!("{message} This cannot be undone.\nJobs: {ids}")
}

fn history_selection(only: Option<HistorySelection>, search: Option<&str>) -> String {
    let status = only.map_or(String::new(), |value| format!("{} ", value.as_str()));
    let filter = search.map_or_else(String::new, |search| {
        format!(" whose name matches {search:?}")
    });
    format!("every {status}history job{filter}")
}

fn delete_history_jobs_prompt(params: &DeleteHistoryJobs) -> String {
    let files = if params.delete_files {
        ", and what failed jobs among them left in the temporary folder"
    } else {
        ""
    };
    history_ids_prompt(&params.job_ids, |selection| {
        format!("Delete {selection}, from the history or the archive{files}?")
    })
}

fn delete_all_history_jobs_prompt(params: &DeleteAllHistoryJobs) -> String {
    let selection = history_selection(params.only, params.search.as_ref().map(NonBlank::as_str));
    let files = if params.delete_files && !matches!(params.only, Some(HistorySelection::Completed))
    {
        ", and what failed jobs left in the temporary folder"
    } else {
        ""
    };
    format!("Delete {selection}, in the history and the archive{files}? This cannot be undone.")
}

fn archive_history_jobs_prompt(params: &HistoryJobIds) -> String {
    history_ids_prompt(&params.job_ids, |selection| {
        format!("Archive {selection}? {ARCHIVE_WARNING}")
    })
}

fn archive_all_history_jobs_prompt(params: &ArchiveAllHistoryJobs) -> String {
    let selection = history_selection(params.only, params.search.as_ref().map(NonBlank::as_str));
    format!("Archive {selection}? {ARCHIVE_WARNING} This cannot be undone.")
}

fn mark_history_jobs_completed_prompt(params: &HistoryJobIds) -> String {
    history_ids_prompt(&params.job_ids, |selection| {
        format!(
            "Mark {selection} as completed? This deletes each job's folder in the temporary folder, so they can no longer be retried."
        )
    })
}

pub(super) fn register(registry: &mut ToolRegistry) {
    register_reads_and_retries(registry);
    register_dangerous(registry);
}

fn register_reads_and_retries(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::HistoryList,
            "sabnzbd_list_history",
            "List history",
            "Lists history jobs, including jobs in post-processing, and returns matching jobs with the instance's count in job_count. The default page holds up to 20 jobs and omits stage logs. Search treats asterisks, percent signs, underscores and spaces as wildcards, and setting archive searches only the archive. The failed_only argument is the same filter as statuses holding only failed, and the two cannot be given together.",
        )
        .narrowing(Narrowing::with_filters(
            &["limit", "start", "include_stage_log"],
            &["search", "categories", "statuses", "failed_only", "job_ids"],
        )),
        list_history,
    );
    registry.register(
        ToolSpec::new(
            Call::HistoryScriptLog,
            "sabnzbd_get_script_log",
            "Get script log",
            "Gets what the script of one history job printed and returns a page of lines with the total in line_count. The default page holds the last 100 lines, and start in the result shows where the page begins. An empty log can mean an unknown job, a job without a script, a script that printed nothing or a job still in post-processing. This needs SABnzbd 5.2 or later, and the log can hold the API key and the job's password, because SABnzbd gives both to every script and does not mask what it prints.",
        )
        .narrowing(Narrowing::new(&["limit", "start"])),
        get_script_log,
    );
    registry.register(
        ToolSpec::new(
            Call::HistoryRetry,
            "sabnzbd_retry_history_job",
            "Retry history job",
            "Retries one history job and returns its new job ID. A replacement NZB can be uploaded from the MCP server's machine. The tool sabnzbd_retry_all_history_jobs retries jobs in bulk.",
        )
        .non_idempotent(),
        retry_history_job,
    );
    registry.register(
        ToolSpec::new(
            Call::HistoryRetryAll,
            "sabnzbd_retry_all_history_jobs",
            "Retry all history jobs",
            "Retries history jobs in bulk and returns the total new job count, the first 100 new job IDs and the number that could not be retried. The tool sabnzbd_retry_history_job selects one job by ID and can take a replacement NZB and password.",
        )
        .non_idempotent(),
        retry_all_history_jobs,
    );
    registry.register(
        ToolSpec::new(
            Call::HistoryAbortPostProcessing,
            "sabnzbd_abort_post_processing",
            "Abort post-processing",
            "Aborts post-processing for one history job and returns an empty object on acceptance or a tool error if the instance refuses the call. SABnzbd also accepts a job that is still waiting for post-processing, but processes that job anyway. Before 5.2.1, SABnzbd checks only the first job in post-processing and can report another existing job as missing.",
        )
        .non_idempotent(),
        abort_post_processing,
    );
}

fn register_dangerous(registry: &mut ToolRegistry) {
    registry.register_confirming(
        ToolSpec::new(
            Call::HistoryDelete,
            "sabnzbd_delete_history_jobs",
            "Delete history jobs",
            "Deletes selected history jobs permanently from the history or archive and returns an empty object on acceptance or a tool error if the instance refuses the call. The tool sabnzbd_delete_all_history_jobs selects jobs in bulk. With delete_files, the instance also deletes what failed jobs left in the temporary folder, and files in the completed folder always stay. Deleting a job in post-processing reports acceptance without removing the job.",
        ),
        delete_history_jobs_prompt,
        delete_history_jobs,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::HistoryDeleteAll,
            "sabnzbd_delete_all_history_jobs",
            "Delete all history jobs",
            "Deletes history jobs in bulk by status or name and returns an empty object on acceptance or a tool error if the instance refuses the call. With or without only, the jobs it matches are deleted from the history and from the archive alike. With delete_files, the instance also deletes what failed jobs left in the temporary folder, and files in the completed folder always stay. With only: completed, delete_files deletes nothing.",
        ),
        delete_all_history_jobs_prompt,
        delete_all_history_jobs,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::HistoryArchive,
            "sabnzbd_archive_history_jobs",
            "Archive history jobs",
            "Archives history jobs selected by ID and returns an empty object on acceptance or a tool error if the instance refuses the call. The tool sabnzbd_archive_all_history_jobs selects jobs in bulk. Archived jobs cannot be moved back, and an instance with its archive disabled deletes them permanently. The disable_archive setting in section misc of sabnzbd_get_instance_config shows whether the archive is disabled.",
        ),
        archive_history_jobs_prompt,
        archive_history_jobs,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::HistoryArchiveAll,
            "sabnzbd_archive_all_history_jobs",
            "Archive all history jobs",
            "Archives matching history jobs and returns an empty object on acceptance or a tool error if the instance refuses the call. The tool sabnzbd_archive_history_jobs selects explicit job IDs. Archived jobs cannot be moved back, and an instance with its archive disabled deletes them permanently. The disable_archive setting in section misc of sabnzbd_get_instance_config shows whether the archive is disabled.",
        ),
        archive_all_history_jobs_prompt,
        archive_all_history_jobs,
    );
    registry.register_confirming(
        ToolSpec::new(
            Call::HistoryMarkCompleted,
            "sabnzbd_mark_history_jobs_completed",
            "Mark history jobs completed",
            "Marks selected history jobs as completed and returns an empty object on acceptance or a tool error if the instance refuses the call. This deletes each job's temporary folder, so the jobs can no longer be retried.",
        ),
        mark_history_jobs_completed_prompt,
        mark_history_jobs_completed,
    );
}

async fn list_history(
    client: &SabnzbdClient,
    params: ListHistory,
) -> Result<ProjectedHistory, ToolError> {
    let (query, include_stage_log) = params.query()?;
    let history = client.history().list(&query).await?;
    Ok(ProjectedHistory::from_core(history, include_stage_log))
}

async fn get_script_log(
    client: &SabnzbdClient,
    params: GetScriptLog,
) -> Result<ScriptLogPage, ToolError> {
    let script = client.history().script_log(&params.job_id).await?;
    let line_count = script.log.lines().count();
    let limit = params.limit.get();
    let start = params
        .start
        .unwrap_or_else(|| line_count.saturating_sub(limit));
    let page = script.log.lines().skip(start).take(limit);
    Ok(ScriptLogPage {
        line_count,
        start,
        lines: page.map(str::to_owned).collect(),
    })
}

async fn retry_history_job(
    client: &SabnzbdClient,
    params: RetryHistoryJob,
) -> Result<RetriedJob, ToolError> {
    let job = params.job_id;
    let mut options = RetryOptions::new();
    if let Some(password) = params.password {
        options = options.password(password);
    }
    if let Some(path) = params.nzb_local_path {
        options = options.nzb(read_nzb_upload("nzb_local_path", &path).await?);
    }
    Ok(client.history().retry(&job, &options).await?)
}

async fn retry_all_history_jobs(
    client: &SabnzbdClient,
    _: EmptyParams,
) -> Result<RetriedJobs, ToolError> {
    let RetryAllOutcome {
        mut job_ids,
        failed,
        ..
    } = client.history().retry_all().await?;
    Ok(RetriedJobs {
        job_count: count_and_cap(&mut job_ids),
        job_ids,
        failed,
    })
}

async fn abort_post_processing(
    client: &SabnzbdClient,
    params: HistoryJobId,
) -> Result<(), ToolError> {
    client
        .history()
        .abort_post_processing(&params.job_id)
        .await?;
    Ok(())
}

async fn delete_history_jobs(
    client: &SabnzbdClient,
    params: DeleteHistoryJobs,
) -> Result<(), ToolError> {
    let mut options = DeleteOptions::new();
    if params.delete_files {
        options = options.delete_files();
    }
    client.history().delete(&params.job_ids, &options).await?;
    Ok(())
}

async fn delete_all_history_jobs(
    client: &SabnzbdClient,
    params: DeleteAllHistoryJobs,
) -> Result<(), ToolError> {
    let filter = history_bulk_filter(params.only, params.search);
    let mut options = DeleteOptions::new();
    if params.delete_files {
        options = options.delete_files();
    }
    client.history().delete_all(&filter, &options).await?;
    Ok(())
}

async fn archive_history_jobs(
    client: &SabnzbdClient,
    params: HistoryJobIds,
) -> Result<(), ToolError> {
    client.history().archive(&params.job_ids).await?;
    Ok(())
}

async fn archive_all_history_jobs(
    client: &SabnzbdClient,
    params: ArchiveAllHistoryJobs,
) -> Result<(), ToolError> {
    let filter = history_bulk_filter(params.only, params.search);
    client.history().archive_all(&filter).await?;
    Ok(())
}

async fn mark_history_jobs_completed(
    client: &SabnzbdClient,
    params: HistoryJobIds,
) -> Result<(), ToolError> {
    client.history().mark_completed(&params.job_ids).await?;
    Ok(())
}
