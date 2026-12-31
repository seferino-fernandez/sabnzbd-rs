mod input;
mod model;
mod wire;

pub use input::{
    AddOptions, DeleteOptions, FileMove, JobFileId, JobId, NzbUpload, QueueDeleteAll, QueueQuery,
    QueueSortKey, SortDirection,
};
pub use model::{
    CategoryName, DirectUnpack, JobFile, JobFileStatus, OnFinishAction, PostProcessingLevel,
    Priority, Queue, QueueJob, QueueJobStatus, QueueStatus, ScriptChoice,
};

use std::num::NonZeroUsize;

use crate::form::{FormParams, FormValue};
use crate::input::{NonBlank, NonEmpty, NzbUrl, PauseMinutes, SpeedLimit, SpeedLimitPercent};
use crate::{
    AddedJobs, Call, DeletedAllJobs, DeletedJobFiles, DeletedJobs, Error, JobFiles, JobFilesPage,
    JobPosition, SabnzbdClient,
};

/// Lists and changes the queue through a borrowed client.
///
/// ```no_run
/// use sabnzbd_core::{Error, QueueQuery, SabnzbdClient};
/// # async fn example(client: &SabnzbdClient) -> Result<(), Error> {
/// let queue = client.queue().list(&QueueQuery::new().search("episode")).await?;
/// for job in queue.jobs { println!("{}", job.name); }
/// # Ok(())
/// # }
/// ```
pub struct QueueHandle<'a> {
    client: &'a SabnzbdClient,
}

impl SabnzbdClient {
    /// Returns the handle for queue operations.
    pub const fn queue(&self) -> QueueHandle<'_> {
        QueueHandle { client: self }
    }
}

impl QueueHandle<'_> {
    /// Queues a URL for the instance to fetch, and returns the assigned job IDs.
    ///
    /// Sends `addurl`. The instance queues a placeholder and fetches the NZB later.
    /// An accepted add can go directly to failed history, for example after duplicate detection
    /// or an unwanted extension. `SABnzbd` reads a password from job names written as
    /// `name{{password}}` or `name/password`.
    ///
    /// # Errors
    /// Returns [`Error::InstanceFailure`] without a message when the instance answers with a
    /// false status. Any [error common to every call](Error#errors-common-to-every-call) can
    /// also be returned.
    #[doc(alias = "addurl")]
    pub async fn add_url(&self, url: &NzbUrl, options: &AddOptions) -> Result<AddedJobs, Error> {
        self.add_by_name(Call::QueueAddUrl, url.as_str(), options)
            .await
    }

    /// Uploads an NZB or an archive of NZBs, and returns the assigned job IDs.
    ///
    /// Sends `addfile` with a multipart body. An archive of NZBs can yield several IDs. The
    /// upload filename's extension is unchecked, so a valid NZB named `small.txt` is accepted.
    /// See [`Self::add_url`] for failed-history replies and passwords embedded in job names.
    ///
    /// # Errors
    /// Returns [`Error::InstanceFailure`] without a message when the instance answers with a
    /// false status. Any [error common to every call](Error#errors-common-to-every-call) can
    /// also be returned.
    #[doc(alias = "addfile")]
    pub async fn add_upload(
        &self,
        upload: &NzbUpload,
        options: &AddOptions,
    ) -> Result<AddedJobs, Error> {
        let form = options.form();
        let file = upload.multipart_part();
        self.client
            .transport
            .call(Call::QueueAddUpload)
            .multipart(form, file)
            .add_ids()
            .await
            .map(|job_ids| AddedJobs { job_ids })
    }

    /// Adds an NZB from the instance's own filesystem, and returns the assigned job IDs.
    ///
    /// Sends `addlocalfile`. The path is resolved on the instance's machine, not the caller's.
    /// See [`Self::add_url`] for failed-history replies and passwords embedded in job names.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::NzbPath`](crate::NotFoundKind::NzbPath)
    /// when the path does not exist on the instance, and [`Error::InstanceFailure`] without a
    /// message when the instance answers with a false status. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "addlocalfile")]
    pub async fn add_path(
        &self,
        path: &NonBlank,
        options: &AddOptions,
    ) -> Result<AddedJobs, Error> {
        self.add_by_name(Call::QueueAddPath, path.as_str(), options)
            .await
    }

    async fn add_by_name(
        &self,
        call: Call,
        name: &str,
        options: &AddOptions,
    ) -> Result<AddedJobs, Error> {
        let mut form = options.form();
        form.push("name", name);
        self.client
            .transport
            .call(call)
            .form(&form)
            .add_ids()
            .await
            .map(|job_ids| AddedJobs { job_ids })
    }

    /// Returns the matching queue jobs in queue order.
    ///
    /// Sends `queue`. Search is a plain substring. An unset limit asks for all matches.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue")]
    pub async fn list(&self, query: &QueueQuery) -> Result<Queue, Error> {
        let form = query.form();
        self.client
            .transport
            .call(Call::QueueList)
            .form(&form)
            .decode("queue", wire::decode_queue)
            .await
    }

    /// Pauses downloads, except jobs with force priority.
    ///
    /// Sends `pause`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn pause(&self) -> Result<(), Error> {
        self.client.transport.call(Call::QueuePause).ack().await
    }

    /// Resumes downloads.
    ///
    /// Sends `resume`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn resume(&self) -> Result<(), Error> {
        self.client.transport.call(Call::QueueResume).ack().await
    }

    /// Pauses downloads for a whole number of minutes.
    ///
    /// Sends `config/set_pause`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "set_pause")]
    pub async fn pause_for(&self, minutes: PauseMinutes) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueuePauseFor)
            .form(&FormParams::single("value", minutes))
            .ack()
            .await
    }

    /// Limits downloads to an absolute rate in bytes per second.
    ///
    /// Sends `config/speedlimit`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "speedlimit")]
    pub async fn set_speed_limit(&self, rate: SpeedLimit) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueSetSpeedLimit)
            .form(&FormParams::single("value", rate))
            .ack()
            .await
    }

    /// Limits downloads to a percentage of the instance's `bandwidth_max`.
    ///
    /// Sends `config/speedlimit`. With `bandwidth_max` unset, the instance accepts the call and
    /// limits nothing. The queue listing reports the resulting absolute rate in
    /// [`Queue::speed_limit_bytes_per_second`].
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "speedlimit")]
    pub async fn set_speed_limit_percent(&self, percent: SpeedLimitPercent) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueSetSpeedLimitPercent)
            .form(&FormParams::single("value", format!("{}%", percent.get())))
            .ack()
            .await
    }

    /// Removes the download speed limit.
    ///
    /// Sends `config/speedlimit` with zero. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "speedlimit")]
    pub async fn clear_speed_limit(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueClearSpeedLimit)
            .form(&FormParams::single("value", "0"))
            .ack()
            .await
    }

    /// Reorders the queue by the given key, within each priority.
    ///
    /// Sends `queue/sort`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue/sort")]
    pub async fn sort(&self, key: QueueSortKey, direction: SortDirection) -> Result<(), Error> {
        let mut form = FormParams::new();
        form.push("sort", key.wire_value())
            .push("dir", direction.wire_value());
        self.client
            .transport
            .call(Call::QueueSort)
            .form(&form)
            .ack()
            .await
    }

    /// Schedules an action for when the queue empties, which can take the instance offline.
    ///
    /// Sends `queue/change_complete_action`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "change_complete_action")]
    pub async fn set_on_finish_action(
        &self,
        action: crate::input::OnFinishAction,
    ) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueSetOnFinishAction)
            .form(&FormParams::single("value", action))
            .ack()
            .await
    }

    /// Clears the action scheduled for when the queue empties.
    ///
    /// Sends `queue/change_complete_action` with an empty value. Success means the instance
    /// accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "change_complete_action")]
    pub async fn clear_on_finish_action(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueClearOnFinishAction)
            .form(&FormParams::single("value", ""))
            .ack()
            .await
    }

    /// Pauses the selected jobs.
    ///
    /// Sends `queue/pause`. The reply echoes every ID sent, known or unknown, so an unknown job
    /// is not reported. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue/pause")]
    #[doc(alias = "pause")]
    pub async fn pause_jobs(&self, jobs: &NonEmpty<JobId>) -> Result<(), Error> {
        self.set_jobs_paused(Call::QueuePauseJobs, jobs).await
    }

    /// Resumes the selected jobs.
    ///
    /// Sends `queue/resume`. The reply echoes every ID sent, known or unknown, so an unknown
    /// job is not reported. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue/resume")]
    #[doc(alias = "resume")]
    pub async fn resume_jobs(&self, jobs: &NonEmpty<JobId>) -> Result<(), Error> {
        self.set_jobs_paused(Call::QueueResumeJobs, jobs).await
    }

    async fn set_jobs_paused(&self, call: Call, jobs: &NonEmpty<JobId>) -> Result<(), Error> {
        let mut form = FormParams::new();
        form.push_joined("value", jobs, JobId::as_str);
        self.client
            .transport
            .call(call)
            .form(&form)
            .echo_ids()
            .await
    }

    /// Changes a job's priority, and returns its new zero-based position.
    ///
    /// Sends `queue/priority`. Changing a paused job's priority resumes it.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the instance answers with position `-1`. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "queue/priority")]
    #[doc(alias = "priority")]
    pub async fn set_priority(
        &self,
        job: &JobId,
        priority: crate::input::Priority,
    ) -> Result<JobPosition, Error> {
        self.client
            .transport
            .call(Call::QueueSetPriority)
            .form(&job_and_value(job, priority))
            .position()
            .await
            .map(|position| JobPosition { position })
    }

    /// Stops downloading a job and sends it to post-processing.
    ///
    /// Sends `queue/priority` with priority `-4`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue/priority")]
    #[doc(alias = "priority")]
    pub async fn stop(&self, job: &JobId) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueStop)
            .form(&job_and_value(job, "-4"))
            .ack()
            .await
    }

    /// Moves a job to a queue position, and returns where it landed.
    ///
    /// Sends `switch`. Position zero is the top. Moving a job can also change its priority.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the instance answers with position `-1`. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "switch")]
    pub async fn move_job(&self, job: &JobId, position: u32) -> Result<JobPosition, Error> {
        self.client
            .transport
            .call(Call::QueueMoveJob)
            .form(&job_and_value(job, position))
            .nested_position()
            .await
            .map(|position| JobPosition { position })
    }

    /// Renames a job, and sets its password when one is given.
    ///
    /// Sends `queue/rename`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the instance answers with a bare false status. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "queue/rename")]
    pub async fn rename(
        &self,
        job: &JobId,
        name: &NonBlank,
        password: Option<&str>,
    ) -> Result<(), Error> {
        let mut form = job_and_value(job, name);
        form.push_opt("value3", password);
        self.client
            .transport
            .call(Call::QueueRename)
            .form(&form)
            .job_ack()
            .await
    }

    /// Changes a job's category, resetting other choices to the category's defaults.
    ///
    /// Sends `change_cat`. The post-processing level, script and priority are reset. Success
    /// means the instance accepted the call. The instance also accepts a category that does not
    /// exist.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the instance answers with a bare false status. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "change_cat")]
    pub async fn set_category(
        &self,
        job: &JobId,
        category: &crate::input::CategoryName,
    ) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueSetCategory)
            .form(&job_and_value(job, category))
            .job_ack()
            .await
    }

    /// Sets or removes a job's script.
    ///
    /// Sends `change_script`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceFailure`] without a message when the instance answers with a
    /// bare false status. Either the job or the script may be missing. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "change_script")]
    pub async fn set_script(
        &self,
        job: &JobId,
        script: &crate::input::ScriptChoice,
    ) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueSetScript)
            .form(&job_and_value(job, script))
            .ack()
            .await
    }

    /// Sets a job's post-processing level.
    ///
    /// Sends `change_opts`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceFailure`] without a message when the instance answers with a
    /// bare false status, as it does for an unknown job. Returns [`Error::NotFound`] with
    /// [`NotFoundKind::Job`](crate::NotFoundKind::Job) when it answers `item does not exist`.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "change_opts")]
    pub async fn set_post_processing_level(
        &self,
        job: &JobId,
        level: crate::input::PostProcessingLevel,
    ) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::QueueSetPostProcessingLevel)
            .form(&job_and_value(job, level))
            .ack()
            .await
    }

    /// Deletes the selected jobs, and reports which IDs the instance did not delete.
    ///
    /// Sends `queue/delete`. Requested IDs absent from the reply are returned as not found.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue/delete")]
    pub async fn delete(
        &self,
        jobs: &NonEmpty<JobId>,
        options: &DeleteOptions,
    ) -> Result<DeletedJobs, Error> {
        let mut form = FormParams::new();
        form.push_joined("value", jobs, JobId::as_str)
            .push_flag("del_files", options.removes_files());
        let deleted_job_ids = self
            .client
            .transport
            .call(Call::QueueDelete)
            .form(&form)
            .delete_ids()
            .await?;
        let not_found_job_ids = missing_ids(jobs, &deleted_job_ids);
        Ok(DeletedJobs {
            deleted_job_ids,
            not_found_job_ids,
        })
    }

    /// Deletes all matching jobs and their files, and returns the deleted IDs.
    ///
    /// Sends `queue/purge`, which always deletes the jobs' files. An empty queue returns an
    /// empty list.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue/purge")]
    #[doc(alias = "purge")]
    pub async fn delete_all(&self, options: &QueueDeleteAll) -> Result<DeletedAllJobs, Error> {
        let mut form = FormParams::new();
        form.push_opt("search", options.search.as_ref());
        self.client
            .transport
            .call(Call::QueueDeleteAll)
            .form(&form)
            .delete_ids()
            .await
            .map(|deleted_job_ids| DeletedAllJobs { deleted_job_ids })
    }

    /// Returns the files of one queue job.
    ///
    /// Sends `get_files`. An unknown job and a job with no files both return an empty list.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "get_files")]
    pub async fn files(&self, job: &JobId) -> Result<JobFiles, Error> {
        self.client
            .transport
            .call(Call::QueueFiles)
            .form(&FormParams::single("value", job))
            .decode("files", wire::decode_files)
            .await
            .map(|job_files| JobFiles { job_files })
    }

    /// Returns one page of a queue job's files, and the number of files on all pages.
    ///
    /// Sends `get_files`, which always replies with every file of the job. Only the files from
    /// `start` on, up to `limit`, are read, so a malformed file on another page does not fail the
    /// call. An unknown job and a job with no files both have a total of zero.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "get_files")]
    pub async fn files_page(
        &self,
        job: &JobId,
        start: usize,
        limit: NonZeroUsize,
    ) -> Result<JobFilesPage, Error> {
        self.client
            .transport
            .call(Call::QueueFiles)
            .form(&FormParams::single("value", job))
            .decode("files", |root| wire::decode_files_page(root, start, limit))
            .await
    }

    /// Deletes the selected files of a job, and reports which IDs were not deleted.
    ///
    /// Sends `queue/delete_nzf`. Requested IDs absent from the reply are returned as not found.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "queue/delete_nzf", alias = "delete_nzf")]
    pub async fn delete_files(
        &self,
        job: &JobId,
        files: &NonEmpty<JobFileId>,
    ) -> Result<DeletedJobFiles, Error> {
        let mut form = FormParams::single("value", job);
        form.push_joined("value2", files, JobFileId::as_str);
        let deleted_job_file_ids = self
            .client
            .transport
            .call(Call::QueueDeleteFiles)
            .form(&form)
            .delete_ids()
            .await?;
        let not_found_job_file_ids = missing_ids(files, &deleted_job_file_ids);
        Ok(DeletedJobFiles {
            deleted_job_file_ids,
            not_found_job_file_ids,
        })
    }

    /// Moves the selected files within a job's file list.
    ///
    /// Sends `move_nzf_bulk`. Success means the instance accepted the call. The instance
    /// accepts the call even for an unknown job.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "move_nzf_bulk")]
    pub async fn move_files(
        &self,
        job: &JobId,
        files: &NonEmpty<JobFileId>,
        direction: FileMove,
    ) -> Result<(), Error> {
        let (name, count) = match direction {
            FileMove::Top => ("top", None),
            FileMove::Bottom => ("bottom", None),
            FileMove::Up(count) => ("up", Some(count)),
            FileMove::Down(count) => ("down", Some(count)),
        };
        let mut form = FormParams::new();
        form.push("name", name)
            .push("value", job)
            .push_joined("nzf_ids", files, JobFileId::as_str)
            .push_opt("size", count);
        self.client
            .transport
            .call(Call::QueueMoveFiles)
            .form(&form)
            .ack()
            .await
    }
}

fn missing_ids<T: Eq + std::hash::Hash + Clone>(requested: &[T], deleted: &[T]) -> Vec<T> {
    let deleted: std::collections::HashSet<_> = deleted.iter().collect();
    requested
        .iter()
        .filter(|id| !deleted.contains(id))
        .cloned()
        .collect()
}

fn job_and_value(job: &JobId, value: impl FormValue) -> FormParams {
    let mut form = FormParams::single("value", job);
    form.push("value2", value);
    form
}

#[cfg(test)]
mod tests {
    use super::missing_ids;

    #[test]
    fn ids_that_were_not_deleted_keep_their_order() {
        assert_eq!(missing_ids(&["c", "a", "b"], &["a"]), ["c", "b"]);
        assert_eq!(missing_ids(&["a"], &["a"]), [""; 0]);
    }
}
