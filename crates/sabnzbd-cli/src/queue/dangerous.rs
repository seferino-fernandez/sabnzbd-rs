//! Queue commands that can remove jobs, files, or access to the instance.

use crate::{
    commands::{CommandOutcome, Confirmation, ConfirmationRequirement, quoted_list},
    diagnostic::CliError,
    output::Reply,
};
use clap::{ArgGroup, Args, ValueEnum};
use sabnzbd_core::input::{NonBlank, NonEmpty, OnFinishAction};
use sabnzbd_core::{DeleteOptions, JobFileId, JobId, QueueDeleteAll, QueueHandle};

#[derive(Args)]
#[command(group(ArgGroup::new("targets").required(true).args(["jobs", "all"])))]
pub(crate) struct DeleteArgs {
    /// Job IDs as shown by queue list.
    #[arg(value_name = "JOB")]
    jobs: Vec<JobId>,
    /// Also remove the selected jobs' downloaded files.
    #[arg(long, conflicts_with = "all")]
    delete_files: bool,
    /// Delete all matching jobs and their downloaded files.
    #[arg(long)]
    all: bool,
    /// Match a plain substring of the job name. Requires --all.
    #[arg(long, requires = "all", conflicts_with = "jobs", value_name = "TEXT")]
    search: Option<String>,
    #[command(flatten)]
    confirmation: Confirmation,
}

pub(crate) enum PreparedQueueDangerous {
    DeleteAll(QueueDeleteAll),
    DeleteJobs {
        jobs: NonEmpty<JobId>,
        options: DeleteOptions,
    },
    DeleteFiles {
        job: JobId,
        files: NonEmpty<JobFileId>,
    },
    SetOnFinishAction(OnFinishAction),
}

impl DeleteArgs {
    pub(super) fn confirmation(&self) -> ConfirmationRequirement {
        ConfirmationRequirement::new(&self.confirmation, self.describe())
    }

    fn describe(&self) -> String {
        if self.all {
            return match &self.search {
                Some(search) => {
                    format!("delete all queue jobs matching {search:?} and their downloaded files")
                }
                None => "delete all queue jobs and their downloaded files".into(),
            };
        }
        let ids = quoted_list(self.jobs.iter().map(JobId::as_str));
        let files = if self.delete_files {
            " and their downloaded files"
        } else {
            ""
        };
        format!("delete queue jobs {ids}{files}")
    }

    pub(super) fn prepare(self) -> Result<PreparedQueueDangerous, CliError> {
        if self.all {
            let options = QueueDeleteAll::new();
            let options = match self.search {
                Some(search) => options.search(NonBlank::new(search)?),
                None => options,
            };
            return Ok(PreparedQueueDangerous::DeleteAll(options));
        }
        let options = if self.delete_files {
            DeleteOptions::new().delete_files()
        } else {
            DeleteOptions::new()
        };
        Ok(PreparedQueueDangerous::DeleteJobs {
            jobs: NonEmpty::new(self.jobs)?,
            options,
        })
    }
}

pub(super) fn delete_files_confirmation(
    job: &JobId,
    files: &[JobFileId],
    confirmation: &Confirmation,
) -> ConfirmationRequirement {
    ConfirmationRequirement::new(
        confirmation,
        format!(
            "delete files {} from queue job {:?}",
            quoted_list(files.iter().map(JobFileId::as_str)),
            job.as_str()
        ),
    )
}

pub(super) fn on_finish_confirmation(
    action: OnFinishAction,
    confirmation: &Confirmation,
) -> ConfirmationRequirement {
    let possible = action.to_possible_value();
    let name = possible
        .as_ref()
        .map_or("the requested action", |value| value.get_name());
    ConfirmationRequirement::new(
        confirmation,
        format!("schedule {name} for when the queue empties"),
    )
}

impl PreparedQueueDangerous {
    pub(super) fn delete_files(job: JobId, files: Vec<JobFileId>) -> Result<Self, CliError> {
        Ok(Self::DeleteFiles {
            job,
            files: NonEmpty::new(files)?,
        })
    }

    pub(super) async fn run(self, queue: QueueHandle<'_>) -> Result<CommandOutcome, CliError> {
        match self {
            Self::DeleteAll(options) => {
                let deleted = queue.delete_all(&options).await?;
                let ids: Vec<_> = deleted.deleted_job_ids.iter().map(JobId::as_str).collect();
                Ok(CommandOutcome::ok(deleted_reply(
                    &deleted,
                    "queue jobs",
                    &ids,
                )?))
            }
            Self::DeleteJobs { jobs, options } => {
                let deleted = queue.delete(&jobs, &options).await?;
                let ids: Vec<_> = deleted.deleted_job_ids.iter().map(JobId::as_str).collect();
                let reply = deleted_reply(&deleted, "queue jobs", &ids)?;
                let missing = missing_error("queue job", &deleted.not_found_job_ids, JobId::as_str);
                Ok(CommandOutcome::ok(reply).with_trailing_error(missing))
            }
            Self::DeleteFiles { job, files } => {
                let deleted = queue.delete_files(&job, &files).await?;
                let ids: Vec<_> = deleted
                    .deleted_job_file_ids
                    .iter()
                    .map(JobFileId::as_str)
                    .collect();
                let reply = deleted_reply(&deleted, "job files", &ids)?;
                let missing = missing_error(
                    "job file",
                    &deleted.not_found_job_file_ids,
                    JobFileId::as_str,
                );
                Ok(CommandOutcome::ok(reply).with_trailing_error(missing))
            }
            Self::SetOnFinishAction(action) => {
                queue.set_on_finish_action(action).await?;
                Ok(CommandOutcome::ok(Reply::accepted(
                    "Scheduled the on-finish action.",
                )))
            }
        }
    }
}

fn deleted_reply(
    result: &impl serde::Serialize,
    noun: &str,
    deleted: &[&str],
) -> Result<Reply, CliError> {
    let sentence = if deleted.is_empty() {
        format!("Deleted no {noun}.")
    } else {
        format!("Deleted {noun} {}.", quoted_list(deleted.iter().copied()))
    };
    Reply::sentence(result, sentence)
}

fn missing_error<T>(noun: &str, missing: &[T], id: impl Fn(&T) -> &str) -> Option<CliError> {
    if missing.is_empty() {
        return None;
    }
    let missing = quoted_list(missing.iter().map(id));
    Some(CliError::not_found(format!(
        "{noun} IDs not found: {missing}"
    )))
}

#[cfg(test)]
mod tests {
    use crate::{Status, test_run::run};

    #[tokio::test]
    async fn a_deletion_names_the_ids_that_were_not_found_and_fails() {
        for (args, reply, stdout, stderr) in [
            (
                ["queue", "delete", "a", "b", "--yes"],
                r#"{"status": true, "nzo_ids": ["a"]}"#,
                "Deleted queue jobs \"a\".\n",
                "sabnzbd: queue job IDs not found: \"b\"\n",
            ),
            (
                ["queue", "delete", "a", "b", "--yes"],
                r#"{"status": true, "nzo_ids": []}"#,
                "Deleted no queue jobs.\n",
                "sabnzbd: queue job IDs not found: \"a\", \"b\"\n",
            ),
            (
                ["queue", "delete-files", "a", "f", "--yes"],
                r#"{"status": true, "nzf_ids": []}"#,
                "Deleted no job files.\n",
                "sabnzbd: job file IDs not found: \"f\"\n",
            ),
        ] {
            let deleted = run(&args, reply).await;
            assert_eq!(deleted.status, Status::Failure);
            assert_eq!(deleted.stdout, stdout);
            assert_eq!(deleted.stderr, stderr);
        }
    }
}
