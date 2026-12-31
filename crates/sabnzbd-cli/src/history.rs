//! History commands and their terminal representations.

mod dangerous;

use crate::{
    commands::{CommandOutcome, Confirmation, ConfirmationRequirement},
    diagnostic::CliError,
    inputs::{self, LocalFilePath},
    io::{Io, LocalZone},
    listing::{Paging, local_minute, size},
    output::{self, ACCEPTANCE, CsvSpec, OutputFormat, Reply, TableColumn, TableSpec, model_text},
};
use clap::{ArgGroup, Args, Subcommand};
use dangerous::{PreparedHistoryDangerous, Targets};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::input;
use sabnzbd_core::{
    CategoryName, History, HistoryJob, HistoryQuery, JobId, RetryAllOutcome, RetryOptions,
    SabnzbdClient, input::HistoryJobStatus,
};

/// `SABnzbd` gives the same empty reply for all of these.
const EMPTY_SCRIPT_LOG: &str = "sabnzbd: the script log is empty; the job is unknown, has no script or is still in post-processing, or its script printed nothing";

#[derive(Subcommand)]
pub(crate) enum HistoryCommand {
    /// List matching history jobs.
    #[command(
        after_help = "Examples:\n  sabnzbd history list --failed\n  sabnzbd history list --archive --all --output json"
    )]
    List(ListArgs),
    /// Show everything a job's script printed.
    #[command(
        long_about = "Show everything a job's script printed. Needs SABnzbd 5.2 or later. SABnzbd gives every script its API key and the job's password, and does not mask what the script prints, so the log can hold both.",
        after_help = "Examples:\n  sabnzbd history script-log 2156828d-f499-479f-8eb7-ec1d0ac7af55\n  sabnzbd history script-log 2156828d-f499-479f-8eb7-ec1d0ac7af55 --output json"
    )]
    ScriptLog {
        /// Job ID as shown by history list.
        job: JobId,
    },
    /// Retry one history job or retry all failed jobs.
    #[command(
        long_about = "Retry one history job or retry all failed jobs. A retried job comes back under a new ID. An entry the instance cannot retry individually is reported as not found. With --all, the result includes the count of failed retries and the command exits successfully even when some retries fail.",
        after_help = "Examples:\n  sabnzbd history retry 2156828d-f499-479f-8eb7-ec1d0ac7af55 --nzb ./replacement.nzb\n  sabnzbd history retry --all --output json"
    )]
    Retry(RetryArgs),
    /// Abort a job's post-processing.
    #[command(
        long_about = format!("Abort a job's post-processing. SABnzbd also accepts a job that is still waiting for post-processing, but processes that job anyway. Before 5.2.1, SABnzbd checks only the first job in post-processing, so it can report an existing job as not found.\n\n{ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd history abort-post-processing abb107bb-e47c-4400-b73c-7abaccad0489"
    )]
    AbortPostProcessing {
        /// Job ID as shown by history list.
        job: JobId,
    },
    /// Permanently delete history records.
    #[command(
        long_about = format!("Permanently delete history records. A job in post-processing stays even when SABnzbd accepts its deletion. With --all, deletion reaches the archive too. List with the same --search first, with and without --archive, to see what it matches.\n\n{ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd history delete ce9603e3-b881-47d8-89c2-9e068a7ca602 --yes\n  sabnzbd history delete --all --failed --delete-files --yes"
    )]
    Delete {
        #[command(flatten)]
        targets: Targets,
        /// Also remove files left in the temporary folder. Completed downloads stay. The instance ignores this flag with --all --completed.
        #[arg(long)]
        delete_files: bool,
        #[command(flatten)]
        confirmation: Confirmation,
    },
    /// Archive history records.
    #[command(
        long_about = format!("Archive history records. If SABnzbd's archive is disabled, this permanently deletes the records.\n\n{ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd history archive ce9603e3-b881-47d8-89c2-9e068a7ca602 --yes\n  sabnzbd history archive --all --completed --yes"
    )]
    Archive {
        #[command(flatten)]
        targets: Targets,
        #[command(flatten)]
        confirmation: Confirmation,
    },
    /// Mark selected history jobs as completed.
    #[command(
        long_about = format!("Mark selected history jobs as completed. This deletes each job's folder from SABnzbd's temporary folder.\n\n{ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd history mark-completed ff497d1d-73fc-4241-92f0-0953b5fdb061 --yes"
    )]
    MarkCompleted {
        /// Job IDs as shown by history list.
        #[arg(required = true, value_name = "JOB")]
        jobs: Vec<JobId>,
        #[command(flatten)]
        confirmation: Confirmation,
    },
}

#[derive(Args)]
pub(crate) struct ListArgs {
    /// Match job names. '*', '%' and space match any text, '_' any one character, a leading '^' the start of the name, and without one a trailing '$' its end.
    #[arg(long, value_name = "TEXT")]
    search: Option<String>,
    /// Match a category (use '*' for Default). Repeat to include more categories.
    #[arg(long)]
    category: Vec<input::CategoryFilter>,
    /// Match a job ID. Repeat to include more jobs.
    #[arg(long)]
    job: Vec<JobId>,
    /// Match one job status.
    #[arg(long, value_enum)]
    status: Option<HistoryJobStatus>,
    /// List failed jobs only.
    #[arg(long, conflicts_with = "status")]
    failed: bool,
    /// List the archive in place of the rest of history.
    #[arg(long)]
    archive: bool,
    #[command(flatten)]
    paging: Paging,
}

impl ListArgs {
    fn query(&self) -> Result<HistoryQuery, sabnzbd_core::InvalidInput> {
        let mut query = HistoryQuery::new();
        if !self.category.is_empty() {
            query = query.categories(input::NonEmpty::new(self.category.iter().cloned())?);
        }
        if let Some(search) = &self.search {
            query = query.search(search);
        }
        if !self.job.is_empty() {
            query = query.job_ids(input::NonEmpty::new(self.job.clone())?);
        }
        if let Some(status) = &self.status {
            query = query.statuses([*status]);
        }
        if self.failed {
            query = query.failed_only();
        }
        if self.archive {
            query = query.archive();
        }
        if let Some(start) = self.paging.start {
            query = query.start(start);
        }
        if let Some(limit) = self.paging.limit() {
            query = query.limit(limit);
        }
        Ok(query)
    }
}

#[derive(Args)]
#[command(group(ArgGroup::new("targets").required(true).args(["job", "all"])))]
pub(crate) struct RetryArgs {
    /// Job ID as shown by history list.
    job: Option<JobId>,
    /// Retry all failed jobs.
    #[arg(long)]
    all: bool,
    /// Upload a replacement NZB from a local file. Requires a job ID. Standard input is unavailable.
    #[arg(long, value_name = "FILE", conflicts_with = "all")]
    nzb: Option<LocalFilePath>,
    /// Set the job's archive password. Requires a job ID.
    #[arg(long, conflicts_with = "all")]
    password: Option<String>,
}

pub(crate) enum PreparedRetry {
    All,
    Job { job: JobId, options: RetryOptions },
}

impl RetryArgs {
    fn prepare(self, io: &Io) -> Result<PreparedRetry, CliError> {
        if self.all {
            return Ok(PreparedRetry::All);
        }
        let job = self
            .job
            .ok_or_else(|| CliError::usage("history retry requires a job ID or --all"))?;
        let mut options = RetryOptions::new();
        if let Some(path) = self.nzb {
            options = options.nzb(inputs::read_nzb_file("--nzb", path.as_path(), io)?);
        }
        if let Some(password) = self.password {
            options = options.password(password);
        }
        Ok(PreparedRetry::Job { job, options })
    }
}

pub(crate) enum PreparedHistory {
    List { query: HistoryQuery, paging: Paging },
    ScriptLog(JobId),
    Retry(PreparedRetry),
    AbortPostProcessing(JobId),
    Dangerous(PreparedHistoryDangerous),
}

impl HistoryCommand {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::List(_) => &[Call::HistoryList],
            Self::ScriptLog { .. } => &[Call::HistoryScriptLog],
            Self::Retry(_) => &[Call::HistoryRetry, Call::HistoryRetryAll],
            Self::AbortPostProcessing { .. } => &[Call::HistoryAbortPostProcessing],
            Self::Delete { .. } => &[Call::HistoryDelete, Call::HistoryDeleteAll],
            Self::Archive { .. } => &[Call::HistoryArchive, Call::HistoryArchiveAll],
            Self::MarkCompleted { .. } => &[Call::HistoryMarkCompleted],
        }
    }

    pub(crate) const fn returns_rows(&self) -> bool {
        matches!(self, Self::List(_))
    }

    pub(crate) fn confirmation(&self) -> Option<ConfirmationRequirement> {
        match self {
            Self::Delete {
                targets,
                delete_files,
                confirmation,
            } => Some(dangerous::delete_confirmation(
                targets,
                *delete_files,
                confirmation,
            )),
            Self::Archive {
                targets,
                confirmation,
            } => Some(dangerous::archive_confirmation(targets, confirmation)),
            Self::MarkCompleted { jobs, confirmation } => {
                Some(dangerous::mark_completed_confirmation(jobs, confirmation))
            }
            Self::List(_)
            | Self::ScriptLog { .. }
            | Self::Retry(_)
            | Self::AbortPostProcessing { .. } => None,
        }
    }

    pub(crate) fn prepare(self, io: &Io) -> Result<PreparedHistory, CliError> {
        match self {
            Self::List(args) => Ok(PreparedHistory::List {
                query: args.query()?,
                paging: args.paging,
            }),
            Self::ScriptLog { job } => Ok(PreparedHistory::ScriptLog(job)),
            Self::Retry(args) => Ok(PreparedHistory::Retry(args.prepare(io)?)),
            Self::AbortPostProcessing { job } => Ok(PreparedHistory::AbortPostProcessing(job)),
            Self::Delete {
                targets,
                delete_files,
                ..
            } => Ok(PreparedHistory::Dangerous(
                PreparedHistoryDangerous::prepare_delete(targets, delete_files)?,
            )),
            Self::Archive { targets, .. } => Ok(PreparedHistory::Dangerous(
                PreparedHistoryDangerous::prepare_archive(targets)?,
            )),
            Self::MarkCompleted { jobs, .. } => Ok(PreparedHistory::Dangerous(
                PreparedHistoryDangerous::prepare_mark_completed(jobs)?,
            )),
        }
    }
}

impl PreparedHistory {
    pub(crate) async fn run(
        self,
        client: &SabnzbdClient,
        zone: &LocalZone,
        format: OutputFormat,
    ) -> Result<CommandOutcome, CliError> {
        match self {
            Self::List { mut query, paging } => {
                // Only JSON prints the stage logs.
                if !matches!(format, OutputFormat::Json) {
                    query = query.without_stage_logs();
                }
                let history = client.history().list(&query).await?;
                let reply = history_reply(&history, zone, format)?;
                let notice = paging.notice(history.jobs.len(), Some(history.job_count));
                Ok(CommandOutcome::ok(reply).with_notice(notice))
            }
            Self::ScriptLog(job) => {
                let script = client.history().script_log(&job).await?;
                let notice = script.log.is_empty().then(|| EMPTY_SCRIPT_LOG.into());
                let reply = Reply::log(&script, &script.log)?;
                Ok(CommandOutcome::ok(reply).with_notice(notice))
            }
            Self::Retry(PreparedRetry::All) => {
                let outcome = client.history().retry_all().await?;
                Ok(CommandOutcome::ok(retry_all_reply(&outcome)?))
            }
            Self::Retry(PreparedRetry::Job { job, options }) => {
                let retried = client.history().retry(&job, &options).await?;
                let sentence = format!("Retried as job {}.", retried.job_id.as_str());
                Ok(CommandOutcome::ok(Reply::sentence(&retried, sentence)?))
            }
            Self::AbortPostProcessing(job) => {
                client.history().abort_post_processing(&job).await?;
                Ok(CommandOutcome::ok(Reply::accepted(
                    "SABnzbd accepted the request to abort post-processing.",
                )))
            }
            Self::Dangerous(command) => command.run(client.history()).await,
        }
    }
}

const HISTORY_JOBS: TableSpec<HistoryJob, LocalZone> = TableSpec {
    table: &[
        TableColumn::new("completed_at", "Completed at", |job, zone| {
            Ok(local_minute(job.completed_at, zone))
        }),
        TableColumn::shortened_to_fit("name", "Name", |job, _| Ok(job.name.clone())),
        TableColumn::new("id", "ID", |job, _| Ok(job.id.as_str().into())),
        TableColumn::new("status", "Status", |job, _| model_text(&job.status)),
        TableColumn::new("category", "Category", |job, _| match &job.category {
            Some(CategoryName::Default) => Ok(output::display_category("*").into()),
            other => model_text(other),
        }),
        TableColumn::new("size_bytes", "Size", |job, _| {
            Ok(job.size_bytes.map_or_default(size))
        }),
    ],
    csv: CsvSpec::model_fields(&[
        "id",
        "name",
        "nzb_name",
        "status",
        "category",
        "post_processing_level",
        "script",
        "source_url",
        "details_url",
        "report",
        "completed_folder",
        "temporary_folder",
        "size_bytes",
        "download_time_seconds",
        "post_processing_time_seconds",
        "completed_at",
        "added_at",
        "failure_message",
        "script_last_line",
        "action_line",
        "md5sum",
        "duplicate_key",
        "series",
        "password",
        "archived",
        "post_processing_active",
        "retryable",
    ]),
};

fn history_reply(
    history: &History,
    zone: &LocalZone,
    format: OutputFormat,
) -> Result<Reply, CliError> {
    let listing = HISTORY_JOBS.listing(history, &history.jobs, zone, format)?;
    Ok(Reply::listing(listing))
}

fn retry_all_reply(outcome: &RetryAllOutcome) -> Result<Reply, CliError> {
    let ids = outcome
        .job_ids
        .iter()
        .map(JobId::as_str)
        .collect::<Vec<_>>();
    Reply::key_value(
        outcome,
        vec![
            ["job_ids".into(), ids.join(", ")],
            ["failed".into(), outcome.failed.to_string()],
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Status,
        test_run::{printed, run},
    };
    use serde_json::Value;

    const JOB: &str = r#"{
        "nzo_id": "job-1", "name": "Show", "nzb_name": "show.nzb", "status": "Completed",
        "category": "*", "pp": "D", "script": "ok.sh", "url": "https://host/show.nzb",
        "url_info": "", "report": "", "storage": "/done/Show", "path": "/temp/Show",
        "bytes": 20480, "download_time": 6, "postproc_time": 2, "completed": 1795385010,
        "time_added": 1795384961, "fail_message": "", "script_line": "", "action_line": "",
        "stage_log": [], "md5sum": "", "duplicate_key": "show/1/2", "series": "",
        "password": "pw", "archive": false, "loaded": false, "retry": 1
    }"#;

    fn history(jobs: &[&str], total: u32) -> String {
        format!(
            r#"{{"history": {{
                "version": "5.1.3", "total_size": "0", "month_size": "0", "week_size": "0",
                "day_size": "0", "noofslots": {total}, "ppslots": 0, "last_history_update": 1,
                "slots": [{}]
            }}}}"#,
            jobs.join(",")
        )
    }

    #[tokio::test]
    async fn history_prints_as_a_table_and_as_csv() {
        let reply = history(&[JOB], 1);
        let table = printed(&["history", "list"], "table", &reply).await;
        assert_eq!(
            table,
            "\
+------------------+------+-------+-----------+----------+----------+
| Completed at     | Name | ID    | Status    | Category | Size     |
+===================================================================+
| 2026-11-22 15:03 | Show | job-1 | completed | Default  | 20.0 KiB |
+------------------+------+-------+-----------+----------+----------+
"
        );
        let csv = printed(&["history", "list"], "csv", &reply).await;
        assert_eq!(csv, "\
id,name,nzb_name,status,category,post_processing_level,script,source_url,details_url,report,completed_folder,temporary_folder,size_bytes,download_time_seconds,post_processing_time_seconds,completed_at,added_at,failure_message,script_last_line,action_line,md5sum,duplicate_key,series,password,archived,post_processing_active,retryable
job-1,Show,show.nzb,completed,*,delete,ok.sh,https://host/show.nzb,,,/done/Show,/temp/Show,20480,6,2,2026-11-22T22:03:30Z,2026-11-22T22:02:41Z,,,,,show/1/2,,pw,false,false,true
");
        let json = printed(&["history", "list"], "json", &reply).await;
        output::assert_model_coverage(
            "HISTORY_JOBS",
            &HISTORY_JOBS,
            &serde_json::from_str::<Value>(&json).unwrap()["jobs"][0],
            &[("stage_log", "an array of stage log entries")],
            &[],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn stage_logs_are_read_only_for_json() {
        let job = JOB.replace(r#""stage_log": []"#, r#""stage_log": "unreadable""#);
        let reply = history(&[&job], 1);
        for (format, status) in [
            ("table", Status::Success),
            ("csv", Status::Success),
            ("json", Status::Queued),
        ] {
            let listed = run(&["history", "list", "--output", format], &reply).await;
            assert_eq!(listed.status, status, "{format}");
        }
    }

    #[tokio::test]
    async fn a_full_default_page_says_how_many_jobs_there_are() {
        let listed = run(&["history", "list", "-q"], &history(&[JOB; 50], 51)).await;
        assert_eq!(
            listed.stderr,
            "sabnzbd: showed 50 of 51 jobs; use --all for the rest\n"
        );
    }

    #[tokio::test]
    async fn an_empty_script_log_lists_its_possible_causes() {
        let empty = run(&["history", "script-log", "a"], "").await;
        assert_eq!(empty.status, Status::Success);
        assert_eq!(empty.stdout, "\n");
        assert_eq!(empty.stderr, format!("{EMPTY_SCRIPT_LOG}\n"));
    }

    #[tokio::test]
    async fn retrying_all_jobs_prints_the_new_ids_and_the_failures() {
        let reply = r#"{"status": ["a", null, "b"]}"#;
        let table = printed(&["history", "retry", "--all"], "table", reply).await;
        assert_eq!(
            table,
            "\
+---------+-------+
| Setting | Value |
+=================+
| job_ids | a, b  |
|---------+-------|
| failed  | 1     |
+---------+-------+
"
        );
        let json = printed(&["history", "retry", "--all"], "json", reply).await;
        assert_eq!(
            serde_json::from_str::<Value>(&json).unwrap(),
            serde_json::json!({"job_ids": ["a", "b"], "failed": 1})
        );
    }
}
