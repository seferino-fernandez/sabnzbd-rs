//! Queue writes that run without confirmation.

use crate::{commands::CommandOutcome, diagnostic::CliError, output::Reply};
use clap::{ArgGroup, Args};
use sabnzbd_core::input::{
    self, FileEnd, NonBlank, NonEmpty, PauseMinutes, PostProcessingLevel, Priority, SpeedLimit,
    SpeedLimitPercent,
};
use sabnzbd_core::{FileMove, JobFileId, JobId, QueueHandle, QueueSortKey, SortDirection};
use std::{num::NonZeroU32, time::Duration};

#[derive(Args)]
#[command(group(ArgGroup::new("destination").required(true).args(["to", "up", "down"])))]
pub(crate) struct MoveFilesArgs {
    /// Job ID as shown by queue list.
    job: JobId,
    /// File IDs as shown by queue files.
    #[arg(required = true, value_name = "FILE")]
    files: Vec<JobFileId>,
    /// Move to the top or bottom.
    #[arg(long, value_enum)]
    to: Option<FileEnd>,
    /// Move up by at least one place.
    #[arg(long, value_name = "N")]
    up: Option<NonZeroU32>,
    /// Move down by at least one place.
    #[arg(long, value_name = "N")]
    down: Option<NonZeroU32>,
}

impl MoveFilesArgs {
    pub(super) fn prepare(self) -> Result<PreparedQueueWrite, CliError> {
        let destination = match (self.to, self.up, self.down) {
            (Some(end), None, None) => end.into(),
            (None, Some(places), None) => FileMove::Up(places),
            (None, None, Some(places)) => FileMove::Down(places),
            _ => return Err(CliError::usage("expected one of --to, --up or --down")),
        };
        Ok(PreparedQueueWrite::MoveFiles {
            job: self.job,
            files: NonEmpty::new(self.files)?,
            destination,
        })
    }
}

pub(crate) enum PreparedQueueWrite {
    Pause(Option<PauseMinutes>),
    Resume,
    PauseJobs(NonEmpty<JobId>),
    ResumeJobs(NonEmpty<JobId>),
    Job(PreparedJobWrite),
    Sort(QueueSortKey, SortDirection),
    SetSpeedLimit(SpeedLimit),
    SetSpeedLimitPercent(SpeedLimitPercent),
    ClearSpeedLimit,
    ClearOnFinishAction,
    MoveFiles {
        job: JobId,
        files: NonEmpty<JobFileId>,
        destination: FileMove,
    },
}

pub(crate) enum PreparedJobWrite {
    Stop(JobId),
    SetPriority(JobId, Priority),
    SetCategory(JobId, input::CategoryName),
    SetScript(JobId, input::ScriptChoice),
    SetPostProcessingLevel(JobId, PostProcessingLevel),
    MoveJob(JobId, u32),
    Rename {
        job: JobId,
        name: NonBlank,
        password: Option<String>,
    },
}

impl PreparedQueueWrite {
    pub(super) const fn sort(key: QueueSortKey, descending: bool) -> Self {
        let direction = if descending {
            SortDirection::Descending
        } else {
            SortDirection::Ascending
        };
        Self::Sort(key, direction)
    }

    pub(super) async fn run(self, queue: QueueHandle<'_>) -> Result<CommandOutcome, CliError> {
        let (reply, sentence) = match self {
            Self::Pause(Some(duration)) => (
                queue.pause_for(duration).await,
                "Paused the queue for the requested duration.",
            ),
            Self::Pause(None) => (queue.pause().await, "Paused the queue."),
            Self::Resume => (queue.resume().await, "Resumed the queue."),
            Self::PauseJobs(jobs) => (queue.pause_jobs(&jobs).await, "Sent the job pause request."),
            Self::ResumeJobs(jobs) => (
                queue.resume_jobs(&jobs).await,
                "Sent the job resume request.",
            ),
            Self::Job(job) => return job.run(queue).await,
            Self::Sort(key, direction) => (queue.sort(key, direction).await, "Sorted the queue."),
            Self::SetSpeedLimit(limit) => (
                queue.set_speed_limit(limit).await,
                "Set the download speed limit.",
            ),
            Self::SetSpeedLimitPercent(percent) => (
                queue.set_speed_limit_percent(percent).await,
                "Set the download speed limit.",
            ),
            Self::ClearSpeedLimit => (
                queue.clear_speed_limit().await,
                "Cleared the download speed limit.",
            ),
            Self::ClearOnFinishAction => (
                queue.clear_on_finish_action().await,
                "Cleared the on-finish action.",
            ),
            Self::MoveFiles {
                job,
                files,
                destination,
            } => (
                queue.move_files(&job, &files, destination).await,
                "Sent the file move request.",
            ),
        };
        reply?;
        Ok(CommandOutcome::ok(Reply::accepted(sentence)))
    }
}

impl PreparedJobWrite {
    async fn run(self, queue: QueueHandle<'_>) -> Result<CommandOutcome, CliError> {
        let (reply, sentence) = match self {
            Self::Stop(job) => (queue.stop(&job).await, "Sent the job stop request."),
            Self::SetPriority(job, priority) => {
                let position = queue.set_priority(&job, priority).await?;
                return position_outcome("Changed the job's priority", position);
            }
            Self::SetCategory(job, category) => (
                queue.set_category(&job, &category).await,
                "Sent the category change request.",
            ),
            Self::SetScript(job, script) => (
                queue.set_script(&job, &script).await,
                "Sent the script change request.",
            ),
            Self::SetPostProcessingLevel(job, level) => (
                queue.set_post_processing_level(&job, level).await,
                "Set the job's post-processing level.",
            ),
            Self::MoveJob(job, position) => {
                let position = queue.move_job(&job, position).await?;
                return position_outcome("Moved the job", position);
            }
            Self::Rename {
                job,
                name,
                password,
            } => (
                queue.rename(&job, &name, password.as_deref()).await,
                "Renamed the job.",
            ),
        };
        reply?;
        Ok(CommandOutcome::ok(Reply::accepted(sentence)))
    }
}

fn position_outcome(
    action: &str,
    result: sabnzbd_core::JobPosition,
) -> Result<CommandOutcome, CliError> {
    let sentence = format!("{action} (position {}).", result.position);
    Ok(CommandOutcome::ok(Reply::sentence(&result, sentence)?))
}

pub(super) fn pause_duration(mut text: &str) -> Result<PauseMinutes, String> {
    let invalid = "expected whole numbers followed by h or m, with hours first (e.g. 1h30m)";
    if text.is_empty() {
        return Err(invalid.into());
    }

    let mut seconds = 0_u64;
    let mut seen_minutes = false;
    while !text.is_empty() {
        let unit = text.find(|ch: char| !ch.is_ascii_digit()).ok_or(invalid)?;
        let (digits, rest) = text.split_at(unit);
        let count = digits.parse::<u64>().map_err(|_parse_error| invalid)?;
        let (factor, remainder) =
            if let Some(next) = rest.strip_prefix('h').filter(|_| !seen_minutes) {
                (3600, next)
            } else if let Some(next) = rest.strip_prefix('m') {
                seen_minutes = true;
                (60, next)
            } else {
                return Err(invalid.into());
            };
        seconds = count
            .checked_mul(factor)
            .and_then(|part| seconds.checked_add(part))
            .ok_or("duration is too large")?;
        text = remainder;
    }

    PauseMinutes::try_from(Duration::from_secs(seconds)).map_err(|error| error.to_string())
}

pub(super) fn speed_limit(text: &str) -> Result<SpeedLimit, String> {
    SpeedLimit::try_from(crate::listing::binary_size(
        text,
        "speed limit is too large",
    )?)
    .map_err(|error| error.to_string())
}

pub(super) fn speed_limit_percent(text: &str) -> Result<SpeedLimitPercent, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("expected a whole percentage".into());
    }

    // An integer too large for u8 is also out of range for core's percentage.
    let percent = text.parse::<u8>().unwrap_or(u8::MAX);
    SpeedLimitPercent::try_from(percent).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_speeds_are_read_with_their_units() {
        for (text, minutes) in [("30m", 30), ("2h", 120), ("1h30m", 90), ("1h2h3m4m", 187)] {
            let expected = PauseMinutes::try_from(Duration::from_mins(minutes)).unwrap();
            assert_eq!(pause_duration(text).unwrap(), expected, "{text}");
        }
        for (text, bytes) in [
            ("101", 101),
            ("200K", 204_800),
            ("200k", 204_800),
            ("2M", 2_097_152),
            ("2g", 2_147_483_648),
        ] {
            let expected = SpeedLimit::try_from(bytes).unwrap();
            assert_eq!(speed_limit(text).unwrap(), expected, "{text}");
        }
        let half = SpeedLimitPercent::try_from(50).unwrap();
        assert_eq!(speed_limit_percent("50").unwrap(), half);
    }
}
