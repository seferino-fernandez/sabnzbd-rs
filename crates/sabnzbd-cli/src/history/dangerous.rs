//! History commands that can permanently remove records or files.

use crate::{
    commands::{CommandOutcome, Confirmation, ConfirmationRequirement},
    diagnostic::CliError,
    output::Reply,
};
use clap::{ArgGroup, Args};
use sabnzbd_core::input::{NonBlank, NonEmpty};
use sabnzbd_core::{DeleteOptions, HistoryBulkFilter, HistoryHandle, JobId};

#[derive(Args)]
#[command(group(ArgGroup::new("targets").required(true).args(["jobs", "all"])))]
pub(crate) struct Targets {
    /// Job IDs as shown by history list.
    #[arg(value_name = "JOB")]
    jobs: Vec<JobId>,
    /// Select all history jobs matching the filters.
    #[arg(long)]
    all: bool,
    /// Select failed jobs only. Requires --all.
    #[arg(long, requires = "all", conflicts_with_all = ["completed", "jobs"])]
    failed: bool,
    /// Select completed jobs only. Requires --all.
    #[arg(long, requires = "all", conflicts_with = "jobs")]
    completed: bool,
    /// Match job names. '*', '%' and space match any text, '_' any one character, a leading '^' the start of the name and a trailing '$' its end. Requires --all.
    #[arg(long, requires = "all", conflicts_with = "jobs", value_name = "TEXT")]
    search: Option<String>,
}

pub(crate) enum PreparedHistoryDangerous {
    DeleteAll {
        filter: HistoryBulkFilter,
        options: DeleteOptions,
    },
    DeleteJobs {
        jobs: NonEmpty<JobId>,
        options: DeleteOptions,
    },
    ArchiveAll(HistoryBulkFilter),
    ArchiveJobs(NonEmpty<JobId>),
    MarkCompleted(NonEmpty<JobId>),
}

pub(super) fn delete_confirmation(
    targets: &Targets,
    delete_files: bool,
    confirmation: &Confirmation,
) -> ConfirmationRequirement {
    let files = if delete_files && !targets.completed {
        " and remove their files from the temporary folder"
    } else {
        ""
    };
    ConfirmationRequirement::new(
        confirmation,
        format!("permanently delete {}{files}", targets.describe()),
    )
}

pub(super) fn archive_confirmation(
    targets: &Targets,
    confirmation: &Confirmation,
) -> ConfirmationRequirement {
    ConfirmationRequirement::new(
        confirmation,
        format!(
            "archive {} (permanently delete if the archive is disabled)",
            targets.describe()
        ),
    )
}

pub(super) fn mark_completed_confirmation(
    jobs: &[JobId],
    confirmation: &Confirmation,
) -> ConfirmationRequirement {
    ConfirmationRequirement::new(
        confirmation,
        format!(
            "mark history jobs {} as completed and remove their temporary folders",
            quoted_job_ids(jobs)
        ),
    )
}

impl PreparedHistoryDangerous {
    pub(super) fn prepare_delete(targets: Targets, delete_files: bool) -> Result<Self, CliError> {
        let options = if delete_files {
            DeleteOptions::new().delete_files()
        } else {
            DeleteOptions::new()
        };
        if targets.all {
            Ok(Self::DeleteAll {
                filter: targets.bulk_filter()?,
                options,
            })
        } else {
            Ok(Self::DeleteJobs {
                jobs: NonEmpty::new(targets.jobs)?,
                options,
            })
        }
    }

    pub(super) fn prepare_archive(targets: Targets) -> Result<Self, CliError> {
        if targets.all {
            Ok(Self::ArchiveAll(targets.bulk_filter()?))
        } else {
            Ok(Self::ArchiveJobs(NonEmpty::new(targets.jobs)?))
        }
    }

    pub(super) fn prepare_mark_completed(jobs: Vec<JobId>) -> Result<Self, CliError> {
        Ok(Self::MarkCompleted(NonEmpty::new(jobs)?))
    }

    pub(super) async fn run(self, history: HistoryHandle<'_>) -> Result<CommandOutcome, CliError> {
        let sentence = match self {
            Self::DeleteAll { filter, options } => {
                history.delete_all(&filter, &options).await?;
                "SABnzbd accepted the history deletion request."
            }
            Self::DeleteJobs { jobs, options } => {
                history.delete(&jobs, &options).await?;
                "SABnzbd accepted the history deletion request."
            }
            Self::ArchiveAll(filter) => {
                history.archive_all(&filter).await?;
                "SABnzbd accepted the history archive request."
            }
            Self::ArchiveJobs(jobs) => {
                history.archive(&jobs).await?;
                "SABnzbd accepted the history archive request."
            }
            Self::MarkCompleted(jobs) => {
                history.mark_completed(&jobs).await?;
                "SABnzbd accepted the request to mark history jobs as completed."
            }
        };
        Ok(CommandOutcome::ok(Reply::accepted(sentence)))
    }
}

impl Targets {
    fn describe(&self) -> String {
        if !self.all {
            return format!("history jobs {}", quoted_job_ids(&self.jobs));
        }
        let jobs = match (self.failed, self.completed) {
            (true, _) => "all failed history jobs",
            (_, true) => "all completed history jobs",
            _ => "all history jobs",
        };
        match &self.search {
            Some(search) => format!("{jobs} matching {search:?}"),
            None => jobs.into(),
        }
    }

    fn bulk_filter(&self) -> Result<HistoryBulkFilter, sabnzbd_core::InvalidInput> {
        let mut filter = HistoryBulkFilter::new();
        if self.failed {
            filter = filter.failed_only();
        } else if self.completed {
            filter = filter.completed_only();
        }
        if let Some(search) = &self.search {
            filter = filter.search(NonBlank::new(search)?);
        }
        Ok(filter)
    }
}

fn quoted_job_ids(jobs: &[JobId]) -> String {
    jobs.iter()
        .map(|job| format!("{:?}", job.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}
