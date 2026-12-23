use crate::form::FormParams;
use crate::input::NonBlank;
use crate::{Call, Error, SabnzbdClient};

/// Operations on orphaned jobs in the instance's temporary folder.
///
/// ```no_run
/// # async fn example(client: &sabnzbd_core::SabnzbdClient) -> sabnzbd_core::Result<()> {
/// use sabnzbd_core::StatusOptions;
/// let status = client.instance().status(&StatusOptions::new().skip_dashboard()).await?;
/// if let Some(folder) = status.orphaned_jobs.first() {
///     client.orphaned_jobs().retry(&sabnzbd_core::input::NonBlank::new(folder)?).await?;
/// }
/// # Ok(())
/// # }
/// ```
pub struct OrphanedJobsHandle<'a> {
    client: &'a SabnzbdClient,
}

impl SabnzbdClient {
    /// Returns the handle for operations on orphaned jobs.
    pub const fn orphaned_jobs(&self) -> OrphanedJobsHandle<'_> {
        OrphanedJobsHandle { client: self }
    }
}

impl OrphanedJobsHandle<'_> {
    /// Deletes one orphaned job and its files.
    ///
    /// Sends `status/delete_orphan`. Success means the instance accepted the call. The instance
    /// accepts a folder that does not exist.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the folder name leaves the temporary folder. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "delete_orphan")]
    pub async fn delete(&self, folder: &NonBlank) -> Result<(), Error> {
        self.for_folder(Call::OrphanedJobsDelete, folder).await
    }

    /// Deletes all orphaned jobs and their files.
    ///
    /// Sends `status/delete_all_orphan`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "delete_all_orphan")]
    pub async fn delete_all(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::OrphanedJobsDeleteAll)
            .ack()
            .await
    }

    /// Retries one orphaned job, which gets a new ID.
    ///
    /// Sends `status/add_orphan`. Success means the instance accepted the call. The instance
    /// accepts a folder that does not exist.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Job`](crate::NotFoundKind::Job) when
    /// the folder name leaves the temporary folder. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "add_orphan")]
    pub async fn retry(&self, folder: &NonBlank) -> Result<(), Error> {
        self.for_folder(Call::OrphanedJobsRetry, folder).await
    }

    /// Retries all orphaned jobs, which get new IDs.
    ///
    /// Sends `status/add_all_orphan`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "add_all_orphan")]
    pub async fn retry_all(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::OrphanedJobsRetryAll)
            .ack()
            .await
    }

    async fn for_folder(&self, call: Call, folder: &NonBlank) -> Result<(), Error> {
        self.client
            .transport
            .call(call)
            .form(&FormParams::single("value", folder))
            .ack()
            .await
    }
}
