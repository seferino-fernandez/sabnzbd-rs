mod input;
mod model;
mod wire;

pub use input::{HistoryBulkFilter, HistoryQuery, RetryOptions};
pub use model::{History, HistoryJob, HistoryJobStatus, RetryAllOutcome, ScriptLog, StageLogEntry};

use crate::{
    Call, DeleteOptions, Error, JobId, RetriedJob, SabnzbdClient,
    form::FormParams,
    input::NonEmpty,
    transport::{DecodeError, RequestBody},
};

/// History operations on a borrowed client.
///
/// ```no_run
/// use sabnzbd_core::{Error, HistoryQuery, SabnzbdClient};
/// # async fn example(client: &SabnzbdClient) -> Result<(), Error> {
/// let history = client.history();
/// let query = HistoryQuery::new();
/// let listing = history.list(&query).await?;
/// if let Some(updated) = history.list_if_changed(&query, listing.change_counter).await? {
///     println!("{} matching jobs", updated.job_count);
/// }
/// # Ok(())
/// # }
/// ```
pub struct HistoryHandle<'a> {
    client: &'a SabnzbdClient,
}

impl SabnzbdClient {
    /// Returns the handle for history operations.
    pub const fn history(&self) -> HistoryHandle<'_> {
        HistoryHandle { client: self }
    }
}

impl HistoryHandle<'_> {
    /// Returns the matching history jobs, including jobs in post-processing.
    ///
    /// Sends `history`. An unset limit asks for all matches. See [`HistoryQuery::search`] for the
    /// search syntax. Use [`HistoryQuery::archive`] to list the archive instead.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "history")]
    pub async fn list(&self, query: &HistoryQuery) -> Result<History, Error> {
        let form = query.form();
        self.client
            .transport
            .call(Call::HistoryList)
            .form(&form)
            .decode("history", |root| {
                wire::decode_history_if_changed(root, query)?
                    .ok_or(DecodeError::InvalidOrMissing("history"))
            })
            .await
    }

    /// Returns the matching history jobs, or `None` when nothing has changed.
    ///
    /// Sends `history` with `last_history_update`. Pass [`History::change_counter`] from the
    /// previous listing of the same query.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "last_history_update")]
    #[doc(alias = "history")]
    pub async fn list_if_changed(
        &self,
        query: &HistoryQuery,
        counter: u64,
    ) -> Result<Option<History>, Error> {
        let mut form = query.form();
        form.push("last_history_update", counter);
        self.client
            .transport
            .call(Call::HistoryListIfChanged)
            .form(&form)
            .decode("history", |root| {
                wire::decode_history_if_changed(root, query)
            })
            .await
    }

    /// Returns everything a job's script printed.
    ///
    /// Sends `scriptlog`, which needs `SABnzbd` 5.2 or later. The log is empty for an unknown job,
    /// a job without a script, a script that printed nothing and a job still in post-processing,
    /// and the reply does not say which it was.
    ///
    /// The log can hold secrets. `SABnzbd` gives every script its API key and the job's password,
    /// and does not mask what the script prints.
    ///
    /// The reply is limited to 64 MiB after decoding.
    ///
    /// # Errors
    /// Returns [`Error::Unsupported`] before `SABnzbd` 5.2. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "scriptlog")]
    pub async fn script_log(&self, job: &JobId) -> Result<ScriptLog, Error> {
        self.client
            .transport
            .call(Call::HistoryScriptLog)
            .form(&FormParams::single("value", job))
            .log()
            .await
            .map(|log| ScriptLog { log })
    }

    /// Permanently deletes the selected history records.
    ///
    /// Sends `history/delete` with `archive=0`. Success means the instance accepted the call.
    /// Deleting a job in post-processing succeeds without removing the job.
    ///
    /// When [`DeleteOptions::delete_files`] is set, the instance also removes what failed jobs
    /// left in the temporary folder. Files in the completed folder stay.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "history/delete")]
    pub async fn delete(
        &self,
        jobs: &NonEmpty<JobId>,
        options: &DeleteOptions,
    ) -> Result<(), Error> {
        self.remove_jobs(Call::HistoryDelete, jobs, options.removes_files())
            .await
    }

    /// Permanently deletes the matching history records, archived ones included.
    ///
    /// Sends `history/delete` with `archive=0` and the selector `all`, `failed` or `completed`.
    /// Success means the instance accepted the call.
    ///
    /// When [`DeleteOptions::delete_files`] is set, the instance also removes what failed jobs
    /// left in the temporary folder for `all` and `failed` selections, and ignores it when
    /// selecting only completed jobs. Files in the completed folder stay.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "history/delete")]
    #[doc(alias = "delete")]
    pub async fn delete_all(
        &self,
        filter: &HistoryBulkFilter,
        options: &DeleteOptions,
    ) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::HistoryDeleteAll)
            .form(&filter.form(false, options.removes_files()))
            .ack()
            .await
    }

    /// Moves the selected history records to the archive.
    ///
    /// Sends `history/delete` with `archive=1`. Success means the instance accepted the call.
    /// An instance with its archive disabled permanently deletes the records.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "history/delete")]
    #[doc(alias = "delete")]
    pub async fn archive(&self, jobs: &NonEmpty<JobId>) -> Result<(), Error> {
        self.remove_jobs(Call::HistoryArchive, jobs, false).await
    }

    /// Moves the matching history records to the archive.
    ///
    /// Sends `history/delete` with `archive=1` and the selector `all`, `failed` or `completed`.
    /// Success means the instance accepted the call. An instance with its archive disabled
    /// permanently deletes the records.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "history/delete")]
    #[doc(alias = "delete")]
    pub async fn archive_all(&self, filter: &HistoryBulkFilter) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::HistoryArchiveAll)
            .form(&filter.form(true, false))
            .ack()
            .await
    }

    /// Marks the selected jobs as completed, removing their temporary folders.
    ///
    /// Sends `history/mark_as_completed`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "mark_as_completed")]
    pub async fn mark_completed(&self, jobs: &NonEmpty<JobId>) -> Result<(), Error> {
        let mut form = FormParams::new();
        form.push_joined("value", jobs, JobId::as_str);
        self.client
            .transport
            .call(Call::HistoryMarkCompleted)
            .form(&form)
            .ack()
            .await
    }

    /// Retries a job, optionally with a replacement NZB, and returns the new job ID.
    ///
    /// Sends `retry`, as multipart when a replacement NZB is given.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the instance cannot find a job to retry. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    pub async fn retry(&self, job: &JobId, options: &RetryOptions) -> Result<RetriedJob, Error> {
        let mut form = FormParams::single("value", job);
        form.push_opt("password", options.password.as_deref());
        let body = match &options.nzb {
            Some(nzb) => RequestBody::multipart(form, nzb.multipart_part()),
            None => RequestBody::Form(&form),
        };
        self.client
            .transport
            .call(Call::HistoryRetry)
            .body(body)
            .decode_with_status("nzo_id", |root| {
                wire::decode_retry(root).map(|job_id| RetriedJob { job_id })
            })
            .await
    }

    /// Retries every eligible job, and returns the new IDs and the number of failed retries.
    ///
    /// Sends `retry_all`. Null entries in the reply count as failed retries.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn retry_all(&self) -> Result<RetryAllOutcome, Error> {
        self.client
            .transport
            .call(Call::HistoryRetryAll)
            .decode("status", wire::decode_retry_all)
            .await
    }

    /// Aborts the post-processing of one job.
    ///
    /// Sends `cancel_pp`. Success means the instance accepted the call. It also accepts a job that
    /// is still waiting for post-processing, but processes that job anyway. Before 5.2.1,
    /// `SABnzbd` checks only the first job in post-processing and can report that an existing job
    /// was not found.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the instance reports the job missing. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "cancel_pp")]
    pub async fn abort_post_processing(&self, job: &JobId) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::HistoryAbortPostProcessing)
            .form(&FormParams::single("value", job))
            .ack()
            .await
    }

    async fn remove_jobs(
        &self,
        call: Call,
        jobs: &NonEmpty<JobId>,
        delete_files: bool,
    ) -> Result<(), Error> {
        let archive = matches!(call, Call::HistoryArchive);
        let mut form = FormParams::new();
        form.push_joined("value", jobs, JobId::as_str)
            .push("archive", archive)
            .push_flag("del_files", delete_files);
        self.client.transport.call(call).form(&form).ack().await
    }
}
