//! Retry or delete orphaned jobs in the instance's temporary folder.

use clap::{Args, Subcommand};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::SabnzbdClient;
use sabnzbd_core::input;

use crate::{
    commands::{CommandOutcome, Confirmation, ConfirmationRequirement},
    diagnostic::CliError,
    output::{ACCEPTANCE, Reply},
};

const FOLDER_NAMES: &str = "Find folder names under orphaned_jobs in sabnzbd instance status.";

#[derive(Subcommand)]
pub(crate) enum OrphanedJobsCommand {
    #[command(
        about = "Retry orphaned jobs.",
        long_about = format!("Retry orphaned jobs. {FOLDER_NAMES} Retried jobs get new IDs. A missing folder can still report success. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd orphaned-jobs retry My.Job\n  sabnzbd orphaned-jobs retry --all"
    )]
    Retry(FolderSelection),
    #[command(
        about = "Delete orphaned jobs and their files.",
        long_about = format!("Permanently delete orphaned jobs and their files from the temporary folder. {FOLDER_NAMES} A missing folder can still report success. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd orphaned-jobs delete My.Job --yes\n  sabnzbd orphaned-jobs delete --all --yes"
    )]
    Delete {
        #[command(flatten)]
        selection: FolderSelection,
        #[command(flatten)]
        confirmation: Confirmation,
    },
}

#[derive(Args)]
pub(crate) struct FolderSelection {
    /// Orphaned job folder name.
    #[arg(required_unless_present = "all", conflicts_with = "all")]
    folder: Option<input::NonBlank>,
    /// Select all orphaned jobs.
    #[arg(long)]
    all: bool,
}

pub(crate) enum PreparedOrphanedJobs {
    Retry(Option<input::NonBlank>),
    Delete(Option<input::NonBlank>),
}

impl OrphanedJobsCommand {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::Retry(_) => &[Call::OrphanedJobsRetry, Call::OrphanedJobsRetryAll],
            Self::Delete { .. } => &[Call::OrphanedJobsDelete, Call::OrphanedJobsDeleteAll],
        }
    }

    pub(crate) fn confirmation(&self) -> Option<ConfirmationRequirement> {
        let Self::Delete {
            selection,
            confirmation,
        } = self
        else {
            return None;
        };
        let action = selection.folder.as_ref().map_or_else(
            || "delete all orphaned jobs and their files".to_owned(),
            |folder| format!("delete orphaned job {:?} and its files", folder.as_str()),
        );
        Some(ConfirmationRequirement::new(confirmation, action))
    }

    pub(crate) fn prepare(self) -> Result<PreparedOrphanedJobs, CliError> {
        match self {
            Self::Retry(selection) => Ok(PreparedOrphanedJobs::Retry(selection.target()?)),
            Self::Delete { selection, .. } => Ok(PreparedOrphanedJobs::Delete(selection.target()?)),
        }
    }
}

impl PreparedOrphanedJobs {
    pub(crate) async fn run(self, client: &SabnzbdClient) -> Result<CommandOutcome, CliError> {
        let jobs = client.orphaned_jobs();
        let accepted = match self {
            Self::Retry(Some(folder)) => {
                jobs.retry(&folder).await?;
                "Requested an orphaned job retry."
            }
            Self::Retry(None) => {
                jobs.retry_all().await?;
                "Requested a retry of all orphaned jobs."
            }
            Self::Delete(Some(folder)) => {
                jobs.delete(&folder).await?;
                "Requested deletion of an orphaned job and its files."
            }
            Self::Delete(None) => {
                jobs.delete_all().await?;
                "Requested deletion of all orphaned jobs and their files."
            }
        };
        Ok(CommandOutcome::ok(Reply::accepted(accepted)))
    }
}

impl FolderSelection {
    fn target(self) -> Result<Option<input::NonBlank>, CliError> {
        match (self.folder, self.all) {
            (Some(folder), false) => Ok(Some(folder)),
            (None, true) => Ok(None),
            _ => Err(CliError::usage("specify an orphaned job folder or --all")),
        }
    }
}
