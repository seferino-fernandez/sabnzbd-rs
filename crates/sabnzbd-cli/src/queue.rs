//! Queue commands and their terminal representations.

mod dangerous;
mod write;

use crate::commands::{CommandOutcome, Confirmation, ConfirmationRequirement};
use crate::diagnostic::CliError;
use crate::listing::{Paging, age, duration, size};
use crate::output::{ACCEPTANCE, CsvSpec, OutputFormat, Reply, TableColumn, TableSpec, model_text};
use clap::{Args, Subcommand};
use dangerous::{DeleteArgs, PreparedQueueDangerous};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::input::{
    self, NonBlank, NonEmpty, OnFinishAction, PauseMinutes, PostProcessingLevel, Priority,
    SpeedLimit, SpeedLimitPercent,
};
use sabnzbd_core::{
    JobFile, JobFileId, JobFiles, JobId, Queue, QueueJob, QueueQuery, QueueSortKey, SabnzbdClient,
};
use write::{
    MoveFilesArgs, PreparedJobWrite, PreparedQueueWrite, pause_duration, speed_limit,
    speed_limit_percent,
};

#[derive(Subcommand)]
pub(crate) enum QueueCommand {
    /// List matching jobs in queue order.
    #[command(
        after_help = "Examples:\n  sabnzbd queue list --search episode\n  sabnzbd queue list --category '*' --all"
    )]
    List(ListArgs),
    /// List a job's files. An unknown job and a job with no files both give an empty listing.
    #[command(after_help = "Examples:\n  sabnzbd queue files 745397fa-4954-4481-aa0e-970db15ed158")]
    Files {
        /// Job ID as shown by queue list.
        job: JobId,
    },
    /// Pause the queue, optionally for a duration.
    #[command(long_about = format!("Pause the queue, optionally for a duration. SABnzbd's config lock refuses a timed pause.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue pause\n  sabnzbd queue pause --for 1h30m")]
    Pause {
        /// Pause for whole minutes, written with hours before minutes (e.g. 1h30m).
        #[arg(long = "for", value_name = "DURATION", value_parser = pause_duration)]
        duration: Option<PauseMinutes>,
    },
    /// Resume the queue.
    #[command(long_about = format!("Resume the queue.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue resume")]
    Resume,
    /// Pause selected jobs.
    #[command(long_about = format!("Pause selected jobs. SABnzbd echoes every job ID sent, including unknown IDs.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue pause-jobs 3061944e-0660-481b-8bfe-984569d9b86b")]
    PauseJobs {
        /// Job IDs as shown by queue list.
        #[arg(required = true, value_name = "JOB")]
        jobs: Vec<JobId>,
    },
    /// Resume selected jobs.
    #[command(long_about = format!("Resume selected jobs. SABnzbd echoes every job ID sent, including unknown IDs.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue resume-jobs 3061944e-0660-481b-8bfe-984569d9b86b")]
    ResumeJobs {
        /// Job IDs as shown by queue list.
        #[arg(required = true, value_name = "JOB")]
        jobs: Vec<JobId>,
    },
    /// Stop a download and send the job to post-processing.
    #[command(long_about = format!("Stop a download and send the job to post-processing.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue stop 3061944e-0660-481b-8bfe-984569d9b86b")]
    Stop {
        /// Job ID as shown by queue list.
        job: JobId,
    },
    /// Change a job's priority and report its new zero-based position.
    #[command(
        long_about = "Change a job's priority and report its new zero-based position. Changing a paused job's priority resumes it.",
        after_help = "Examples:\n  sabnzbd queue set-priority 3061944e-0660-481b-8bfe-984569d9b86b high"
    )]
    SetPriority {
        /// Job ID as shown by queue list.
        job: JobId,
        /// New priority.
        #[arg(value_enum)]
        priority: Priority,
    },
    /// Change a job's category.
    #[command(long_about = format!("Change a job's category. This also resets its post-processing level, script and priority to the category's defaults. SABnzbd also accepts an unknown category name.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue set-category 3061944e-0660-481b-8bfe-984569d9b86b movies\n  sabnzbd queue set-category 3061944e-0660-481b-8bfe-984569d9b86b --default")]
    SetCategory {
        /// Job ID as shown by queue list.
        job: JobId,
        /// Category name. Use '*' for Default.
        #[arg(required_unless_present = "default")]
        category: Option<input::CategoryName>,
        /// Use the default category.
        #[arg(long, conflicts_with = "category")]
        default: bool,
    },
    /// Set or remove a job's script.
    #[command(long_about = format!("Set or remove a job's script. If SABnzbd refuses the request without a message, either the job or the script may be missing.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue set-script 3061944e-0660-481b-8bfe-984569d9b86b sleep.sh\n  sabnzbd queue set-script 3061944e-0660-481b-8bfe-984569d9b86b --no-script")]
    SetScript {
        /// Job ID as shown by queue list.
        job: JobId,
        /// Script name as listed by the instance.
        #[arg(required_unless_present = "no_script")]
        script: Option<input::ScriptName>,
        /// Remove the job's script.
        #[arg(long, conflicts_with = "script")]
        no_script: bool,
    },
    /// Set a job's post-processing level.
    #[command(long_about = format!("Set a job's post-processing level. SABnzbd may refuse an unknown job without a message.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue set-post-processing-level 3061944e-0660-481b-8bfe-984569d9b86b download-only")]
    SetPostProcessingLevel {
        /// Job ID as shown by queue list.
        job: JobId,
        /// New post-processing level.
        #[arg(value_enum)]
        level: PostProcessingLevel,
    },
    /// Move a job and report its new zero-based position.
    #[command(
        long_about = "Move a job and report its new zero-based position. Moving a job can also change its priority.",
        after_help = "Examples:\n  sabnzbd queue move-job 3061944e-0660-481b-8bfe-984569d9b86b 0"
    )]
    MoveJob {
        /// Job ID as shown by queue list.
        job: JobId,
        /// Destination position (0 is the top).
        position: u32,
    },
    /// Rename a job, optionally setting its archive password.
    #[command(long_about = format!("Rename a job, optionally setting its archive password.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue rename 3061944e-0660-481b-8bfe-984569d9b86b Episode")]
    Rename {
        /// Job ID as shown by queue list.
        job: JobId,
        /// New job name.
        name: NonBlank,
        /// Set the job's archive password.
        #[arg(long)]
        password: Option<String>,
    },
    /// Sort the queue.
    #[command(long_about = format!("Sort the queue. SABnzbd groups jobs by priority.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue sort name\n  sabnzbd queue sort remaining-size --descending")]
    Sort {
        /// Field to sort on.
        #[arg(value_enum)]
        key: QueueSortKey,
        /// Sort in descending order instead of ascending order.
        #[arg(long)]
        descending: bool,
    },
    /// Set the download speed limit.
    #[command(long_about = format!("Set the download speed limit. SABnzbd's config lock refuses this request.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue set-speed-limit 2M")]
    SetSpeedLimit {
        /// Whole bytes per second above 100, optionally suffixed with K, M or G (powers of 1024).
        #[arg(value_parser = speed_limit)]
        limit: SpeedLimit,
    },
    /// Set the download speed limit as a percentage.
    #[command(long_about = format!("Set the download speed limit as a share of the instance's bandwidth_max. The percentage limits nothing while bandwidth_max is unset. SABnzbd's config lock refuses this request.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue set-speed-limit-percent 50")]
    SetSpeedLimitPercent {
        /// Whole percentage from 1 to 100.
        #[arg(value_parser = speed_limit_percent)]
        percent: SpeedLimitPercent,
    },
    /// Clear the download speed limit.
    #[command(long_about = format!("Clear the download speed limit. SABnzbd's config lock refuses this request.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue clear-speed-limit")]
    ClearSpeedLimit,
    /// Clear the action scheduled for when the queue empties.
    #[command(long_about = format!("Clear the action scheduled for when the queue empties.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue clear-on-finish-action")]
    ClearOnFinishAction,
    /// Move selected files within a job.
    #[command(long_about = format!("Move selected files within a job. SABnzbd also reports success for an unknown job.\n\n{ACCEPTANCE}"), after_help = "Examples:\n  sabnzbd queue move-files f9838c8a-1f92-4f4f-842e-732ceba7bf34 SABnzbd_nzf_f8v_1528 --to top")]
    MoveFiles(MoveFilesArgs),
    /// Delete selected jobs or delete all jobs from the queue.
    #[command(
        long_about = "Delete selected jobs from the queue. Use --delete-files to also remove their downloaded files. --all always deletes the jobs' files, so it cannot be combined with --delete-files. SABnzbd reports which jobs it deleted. Missing job IDs give exit 1, even if some jobs were deleted. Deleting all jobs that match no jobs succeeds with an empty result.",
        after_help = "Examples:\n  sabnzbd queue delete 3cea1fcb-146a-46e4-a3db-0a8fa1b03213 --yes\n  sabnzbd queue delete --all --search golf --yes"
    )]
    Delete(DeleteArgs),
    /// Permanently delete selected files from a queue job.
    #[command(
        long_about = "Permanently delete selected files from a queue job. SABnzbd reports which files it deleted. Missing file IDs give exit 1, even if some files were deleted.",
        after_help = "Examples:\n  sabnzbd queue delete-files f9838c8a-1f92-4f4f-842e-732ceba7bf34 SABnzbd_nzf_dypa2z05 --yes"
    )]
    DeleteFiles {
        /// Job ID as shown by queue list.
        job: JobId,
        /// File IDs as shown by queue files.
        #[arg(required = true, value_name = "FILE")]
        files: Vec<JobFileId>,
        #[command(flatten)]
        confirmation: Confirmation,
    },
    /// Schedule an action that takes the instance offline when the queue empties.
    #[command(
        long_about = format!("Schedule an action for when the queue empties. It will take the instance offline by shutting down SABnzbd or by shutting down, hibernating, or putting its machine on standby.\n\n{ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd queue set-on-finish-action shut-down-instance --yes"
    )]
    SetOnFinishAction {
        /// Action to run when the queue empties.
        #[arg(value_enum)]
        action: OnFinishAction,
        #[command(flatten)]
        confirmation: Confirmation,
    },
}

#[derive(Args)]
pub(crate) struct ListArgs {
    /// Match a plain substring of the job name.
    #[arg(long, value_name = "TEXT")]
    search: Option<String>,
    /// Match a category (use '*' for Default). Repeat to include more categories.
    #[arg(long)]
    category: Vec<input::CategoryFilter>,
    /// Match a priority. Repeat to include more priorities.
    #[arg(long, value_enum)]
    priority: Vec<Priority>,
    /// Match a job ID. Repeat to include more jobs.
    #[arg(long)]
    job: Vec<JobId>,
    #[command(flatten)]
    paging: Paging,
}

impl ListArgs {
    fn query(&self) -> Result<QueueQuery, sabnzbd_core::InvalidInput> {
        let mut query = QueueQuery::new();
        if !self.category.is_empty() {
            query = query.categories(NonEmpty::new(self.category.iter().cloned())?);
        }
        if !self.priority.is_empty() {
            query = query.priorities(NonEmpty::new(self.priority.iter().copied())?);
        }
        if let Some(search) = &self.search {
            query = query.search(search);
        }
        if !self.job.is_empty() {
            query = query.job_ids(NonEmpty::new(self.job.clone())?);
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

pub(crate) enum PreparedQueue {
    List {
        query: QueueQuery,
        paging: Paging,
        has_filters: bool,
    },
    Files(JobId),
    Write(PreparedQueueWrite),
    Dangerous(PreparedQueueDangerous),
}

impl QueueCommand {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::List(_) => &[Call::QueueList],
            Self::Files { .. } => &[Call::QueueFiles],
            Self::Pause { .. } => &[Call::QueuePause, Call::QueuePauseFor],
            Self::Resume => &[Call::QueueResume],
            Self::PauseJobs { .. } => &[Call::QueuePauseJobs],
            Self::ResumeJobs { .. } => &[Call::QueueResumeJobs],
            Self::Stop { .. } => &[Call::QueueStop],
            Self::SetPriority { .. } => &[Call::QueueSetPriority],
            Self::SetCategory { .. } => &[Call::QueueSetCategory],
            Self::SetScript { .. } => &[Call::QueueSetScript],
            Self::SetPostProcessingLevel { .. } => &[Call::QueueSetPostProcessingLevel],
            Self::MoveJob { .. } => &[Call::QueueMoveJob],
            Self::Rename { .. } => &[Call::QueueRename],
            Self::Sort { .. } => &[Call::QueueSort],
            Self::SetSpeedLimit { .. } => &[Call::QueueSetSpeedLimit],
            Self::SetSpeedLimitPercent { .. } => &[Call::QueueSetSpeedLimitPercent],
            Self::ClearSpeedLimit => &[Call::QueueClearSpeedLimit],
            Self::ClearOnFinishAction => &[Call::QueueClearOnFinishAction],
            Self::MoveFiles(_) => &[Call::QueueMoveFiles],
            Self::Delete(_) => &[Call::QueueDelete, Call::QueueDeleteAll],
            Self::DeleteFiles { .. } => &[Call::QueueDeleteFiles],
            Self::SetOnFinishAction { .. } => &[Call::QueueSetOnFinishAction],
        }
    }

    pub(crate) const fn returns_rows(&self) -> bool {
        matches!(self, Self::List(_) | Self::Files { .. })
    }

    pub(crate) fn confirmation(&self) -> Option<ConfirmationRequirement> {
        match self {
            Self::Delete(args) => Some(args.confirmation()),
            Self::DeleteFiles {
                job,
                files,
                confirmation,
            } => Some(dangerous::delete_files_confirmation(
                job,
                files,
                confirmation,
            )),
            Self::SetOnFinishAction {
                action,
                confirmation,
            } => Some(dangerous::on_finish_confirmation(*action, confirmation)),
            Self::List(_)
            | Self::Files { .. }
            | Self::Pause { .. }
            | Self::Resume
            | Self::PauseJobs { .. }
            | Self::ResumeJobs { .. }
            | Self::Stop { .. }
            | Self::SetPriority { .. }
            | Self::SetCategory { .. }
            | Self::SetScript { .. }
            | Self::SetPostProcessingLevel { .. }
            | Self::MoveJob { .. }
            | Self::Rename { .. }
            | Self::Sort { .. }
            | Self::SetSpeedLimit { .. }
            | Self::SetSpeedLimitPercent { .. }
            | Self::ClearSpeedLimit
            | Self::ClearOnFinishAction
            | Self::MoveFiles(_) => None,
        }
    }

    pub(crate) fn prepare(self) -> Result<PreparedQueue, CliError> {
        match self {
            Self::List(args) => {
                let query = args.query()?;
                let has_filters = !args.category.is_empty() || !args.priority.is_empty();
                Ok(PreparedQueue::List {
                    query,
                    paging: args.paging,
                    has_filters,
                })
            }
            Self::Files { job } => Ok(PreparedQueue::Files(job)),
            Self::Pause { duration } => {
                Ok(PreparedQueue::Write(PreparedQueueWrite::Pause(duration)))
            }
            Self::Resume => Ok(PreparedQueue::Write(PreparedQueueWrite::Resume)),
            Self::PauseJobs { jobs } => Ok(PreparedQueue::Write(PreparedQueueWrite::PauseJobs(
                NonEmpty::new(jobs)?,
            ))),
            Self::ResumeJobs { jobs } => Ok(PreparedQueue::Write(PreparedQueueWrite::ResumeJobs(
                NonEmpty::new(jobs)?,
            ))),
            Self::Stop { job } => Ok(PreparedQueue::Write(PreparedQueueWrite::Job(
                PreparedJobWrite::Stop(job),
            ))),
            Self::SetPriority { job, priority } => Ok(PreparedQueue::Write(
                PreparedQueueWrite::Job(PreparedJobWrite::SetPriority(job, priority)),
            )),
            Self::SetCategory { job, category, .. } => Ok(PreparedQueue::Write(
                PreparedQueueWrite::Job(PreparedJobWrite::SetCategory(
                    job,
                    category.unwrap_or(input::CategoryName::DEFAULT),
                )),
            )),
            Self::SetScript { job, script, .. } => {
                let choice =
                    script.map_or(input::ScriptChoice::NoScript, input::ScriptChoice::Named);
                Ok(PreparedQueue::Write(PreparedQueueWrite::Job(
                    PreparedJobWrite::SetScript(job, choice),
                )))
            }
            Self::SetPostProcessingLevel { job, level } => Ok(PreparedQueue::Write(
                PreparedQueueWrite::Job(PreparedJobWrite::SetPostProcessingLevel(job, level)),
            )),
            Self::MoveJob { job, position } => Ok(PreparedQueue::Write(PreparedQueueWrite::Job(
                PreparedJobWrite::MoveJob(job, position),
            ))),
            Self::Rename {
                job,
                name,
                password,
            } => Ok(PreparedQueue::Write(PreparedQueueWrite::Job(
                PreparedJobWrite::Rename {
                    job,
                    name,
                    password,
                },
            ))),
            Self::Sort { key, descending } => Ok(PreparedQueue::Write(PreparedQueueWrite::sort(
                key, descending,
            ))),
            Self::SetSpeedLimit { limit } => Ok(PreparedQueue::Write(
                PreparedQueueWrite::SetSpeedLimit(limit),
            )),
            Self::SetSpeedLimitPercent { percent } => Ok(PreparedQueue::Write(
                PreparedQueueWrite::SetSpeedLimitPercent(percent),
            )),
            Self::ClearSpeedLimit => Ok(PreparedQueue::Write(PreparedQueueWrite::ClearSpeedLimit)),
            Self::ClearOnFinishAction => Ok(PreparedQueue::Write(
                PreparedQueueWrite::ClearOnFinishAction,
            )),
            Self::MoveFiles(args) => Ok(PreparedQueue::Write(args.prepare()?)),
            Self::Delete(args) => Ok(PreparedQueue::Dangerous(args.prepare()?)),
            Self::DeleteFiles { job, files, .. } => Ok(PreparedQueue::Dangerous(
                PreparedQueueDangerous::delete_files(job, files)?,
            )),
            Self::SetOnFinishAction { action, .. } => Ok(PreparedQueue::Dangerous(
                PreparedQueueDangerous::SetOnFinishAction(action),
            )),
        }
    }
}

impl PreparedQueue {
    pub(crate) async fn run(
        self,
        client: &SabnzbdClient,
        format: OutputFormat,
    ) -> Result<CommandOutcome, CliError> {
        match self {
            Self::List {
                query,
                paging,
                has_filters,
            } => {
                let queue = client.queue().list(&query).await?;
                let reply = queue_reply(&queue, format)?;
                let total = (!has_filters).then_some(queue.jobs_matching_search);
                Ok(CommandOutcome::ok(reply).with_notice(paging.notice(queue.jobs.len(), total)))
            }
            Self::Files(job) => {
                let files = client.queue().files(&job).await?;
                Ok(CommandOutcome::ok(files_reply(&files, format)?))
            }
            Self::Write(command) => command.run(client.queue()).await,
            Self::Dangerous(command) => command.run(client.queue()).await,
        }
    }
}

const QUEUE_JOBS: TableSpec<QueueJob> = TableSpec {
    table: &[
        TableColumn::new("position", "#", |job, ()| Ok(job.position.to_string())),
        TableColumn::shortened_to_fit("name", "Name", |job, ()| Ok(job.name.clone())),
        TableColumn::new("id", "ID", |job, ()| Ok(job.id.as_str().into())),
        TableColumn::new("status", "Status", |job, ()| model_text(&job.status)),
        TableColumn::new("size_left_bytes", "Left", |job, ()| {
            Ok(size(job.size_left_bytes))
        }),
        TableColumn::new("percentage", "Done", |job, ()| {
            Ok(format!("{}%", job.percentage))
        }),
        TableColumn::new("time_left_seconds", "Time left", |job, ()| {
            Ok(duration(job.time_left))
        }),
    ],
    csv: CsvSpec::model_fields(&[
        "id",
        "position",
        "name",
        "status",
        "priority",
        "category",
        "post_processing_level",
        "script",
        "password",
        "size_bytes",
        "size_left_bytes",
        "missing_bytes",
        "percentage",
        "time_left_seconds",
        "average_age_seconds",
        "added_at",
    ]),
};

const JOB_FILES: TableSpec<JobFile> = TableSpec {
    table: &[
        TableColumn::new("name", "Name", |file, ()| Ok(file.name.clone())),
        TableColumn::new("id", "ID", |file, ()| Ok(file.id.as_str().into())),
        TableColumn::new("status", "Status", |file, ()| model_text(&file.status)),
        TableColumn::new("size_bytes", "Size", |file, ()| Ok(size(file.size_bytes))),
        TableColumn::new("size_left_bytes", "Left", |file, ()| {
            Ok(size(file.size_left_bytes))
        }),
        TableColumn::new("age_seconds", "Age", |file, ()| {
            Ok(file.age.map_or_default(age))
        }),
    ],
    csv: CsvSpec::model_fields(&[
        "id",
        "name",
        "status",
        "size_bytes",
        "size_left_bytes",
        "age_seconds",
        "par2_set",
    ]),
};

fn queue_reply(queue: &Queue, format: OutputFormat) -> Result<Reply, CliError> {
    let banner = format!(
        "Queue: {} | {}/s | {} left",
        model_text(&queue.status)?,
        size(queue.speed_bytes_per_second),
        size(queue.size_left_bytes)
    );
    let listing = QUEUE_JOBS
        .listing(queue, &queue.jobs, &(), format)?
        .with_banner(banner);
    Ok(Reply::listing(listing))
}

fn files_reply(result: &JobFiles, format: OutputFormat) -> Result<Reply, CliError> {
    let listing = JOB_FILES.listing(result, &result.job_files, &(), format)?;
    Ok(Reply::listing(listing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Status,
        output::assert_model_coverage,
        test_run::{printed, run},
    };
    use serde_json::Value;

    const JOB: &str = r#"{
        "nzo_id": "job-1", "index": 0, "filename": "Show, part 1", "status": "Downloading",
        "priority": "Force", "unpackopts": "3", "cat": "*", "script": "ok.sh", "password": "pw",
        "labels": [], "mb": "2.00", "mbleft": "1.50", "mbmissing": "0.25", "percentage": "25",
        "direct_unpack": "02/11", "timeleft": "1:23:20", "avg_age": "2d", "time_added": 1795384961
    }"#;

    fn queue(jobs: &[&str], jobs_matching_search: u32) -> String {
        format!(
            r#"{{"queue": {{
                "version": "5.1.3", "status": "Downloading", "paused": false, "paused_all": false,
                "pause_int": "0", "kbpersec": "2048.00", "speedlimit_abs": "0", "mb": "2.00",
                "mbleft": "1.50", "timeleft": "1:23:20", "noofslots": {jobs_matching_search},
                "noofslots_total": 1, "diskspace1": "1.00", "diskspacetotal1": "1.00",
                "diskspace2": "1.00", "diskspacetotal2": "1.00", "have_quota": false,
                "quota": "0 B", "left_quota": "0 B", "cache_art": "0", "cache_size": "0 B",
                "have_warnings": "0", "finishaction": null, "slots": [{}]
            }}}}"#,
            jobs.join(",")
        )
    }

    #[tokio::test]
    async fn a_queue_prints_as_a_table_and_as_csv() {
        let reply = queue(&[JOB], 1);
        let table = printed(&["queue", "list"], "table", &reply).await;
        assert_eq!(
            table,
            "\
Queue: downloading | 2.0 MiB/s | 1.5 MiB left
+---+--------------+-------+-------------+---------+------+-----------+
| # | Name         | ID    | Status      | Left    | Done | Time left |
+=====================================================================+
| 0 | Show, part 1 | job-1 | downloading | 1.5 MiB | 25%  | 1h 23m    |
+---+--------------+-------+-------------+---------+------+-----------+
"
        );
        let csv = printed(&["queue", "list"], "csv", &reply).await;
        assert_eq!(csv, "\
id,position,name,status,priority,category,post_processing_level,script,password,size_bytes,size_left_bytes,missing_bytes,percentage,time_left_seconds,average_age_seconds,added_at
job-1,0,\"Show, part 1\",downloading,force,*,delete,ok.sh,pw,2097152,1572864,262144,25,5000,172800,2026-11-22T22:02:41Z
");
        let json = printed(&["queue", "list"], "json", &reply).await;
        assert_model_coverage(
            "QUEUE_JOBS",
            &QUEUE_JOBS,
            &serde_json::from_str::<Value>(&json).unwrap()["jobs"][0],
            &[
                ("labels", "an array of localized labels"),
                ("direct_unpack", "an optional object with unpack progress"),
            ],
            &[],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn job_files_print_as_a_table_and_as_csv() {
        let reply = r#"{"files": [{
            "nzf_id": "file-1", "filename": "show.vol0+2.par2", "status": "queued", "mb": "2.00",
            "mbleft": "1.50", "bytes": "2097152.00", "age": "2d", "set": "show"
        }]}"#;
        let table = printed(&["queue", "files", "job-1"], "table", reply).await;
        assert_eq!(
            table,
            "\
+------------------+--------+--------+---------+---------+--------+
| Name             | ID     | Status | Size    | Left    | Age    |
+=================================================================+
| show.vol0+2.par2 | file-1 | queued | 2.0 MiB | 1.5 MiB | 48h 0m |
+------------------+--------+--------+---------+---------+--------+
"
        );
        let csv = printed(&["queue", "files", "job-1"], "csv", reply).await;
        assert_eq!(
            csv,
            "\
id,name,status,size_bytes,size_left_bytes,age_seconds,par2_set
file-1,show.vol0+2.par2,queued,2097152,1572864,172800,show
"
        );
        let json = printed(&["queue", "files", "job-1"], "json", reply).await;
        let files: Value = serde_json::from_str(&json).unwrap();
        assert_model_coverage("JOB_FILES", &JOB_FILES, &files["job_files"][0], &[], &[]).unwrap();
    }

    /// The count of matching jobs ignores the category and priority filters.
    #[tokio::test]
    async fn a_full_default_page_says_that_there_are_more_jobs() {
        let reply = queue(&[JOB; 50], 51);
        for (options, notice) in [
            (
                &[][..],
                "sabnzbd: showed 50 of 51 jobs; use --all for the rest\n",
            ),
            (
                &["--category", "tv"],
                "sabnzbd: showed 50 jobs; there may be more; use --all for the rest\n",
            ),
            (&["--limit", "50"], ""),
            (&["--all"], ""),
        ] {
            let args: Vec<&str> = ["queue", "list", "-q"]
                .iter()
                .chain(options)
                .copied()
                .collect();
            let listed = run(&args, &reply).await;
            assert_eq!(listed.status, Status::Success);
            assert_eq!(listed.stderr, notice, "{options:?}");
        }
    }
}
