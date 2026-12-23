mod model;
mod wire;

pub use model::{
    Dashboard, InstanceStatus, InstanceStatusServer, ServerConnection, Warning, WarningLevel,
};

use crate::form::FormParams;
use crate::{Call, Categories, Error, InstanceLog, SabnzbdClient, Scripts, Warnings};

/// Options for an instance status request.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct StatusOptions {
    skip_dashboard: bool,
}

impl StatusOptions {
    /// Creates options that include the dashboard.
    pub const fn new() -> Self {
        Self {
            skip_dashboard: false,
        }
    }

    /// Leaves out the dashboard and its external address lookup.
    #[must_use]
    pub const fn skip_dashboard(mut self) -> Self {
        self.skip_dashboard = true;
        self
    }
}

/// Instance operations on a borrowed client.
///
/// ```no_run
/// use sabnzbd_core::{Error, SabnzbdClient, StatusOptions};
/// # async fn example(client: &SabnzbdClient) -> Result<(), Error> {
/// let status = client.instance().status(&StatusOptions::new().skip_dashboard()).await?;
/// println!("{}", status.version);
/// # Ok(())
/// # }
/// ```
pub struct InstanceHandle<'a> {
    client: &'a SabnzbdClient,
}

impl SabnzbdClient {
    /// Returns the handle for instance operations.
    pub const fn instance(&self) -> InstanceHandle<'_> {
        InstanceHandle { client: self }
    }
}

impl InstanceHandle<'_> {
    /// Returns the instance's status, with its dashboard unless skipped.
    ///
    /// Sends `status`. With the dashboard included, the instance asks an outside service for
    /// its public address. That service can answer HTTP 429 from the fifth request on, and
    /// without working DNS the status takes 3 to 8 seconds. Use
    /// [`StatusOptions::skip_dashboard`] to omit the dashboard. A client that times out waiting
    /// for this lookup receives a [transport error](Error::Transport) that
    /// [may have acted](Error::outcome_unknown).
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "fullstatus")]
    pub async fn status(&self, options: &StatusOptions) -> Result<InstanceStatus, Error> {
        let mut form = FormParams::new();
        form.push_flag("skip_dashboard", options.skip_dashboard);
        self.read_status(Call::InstanceStatus, &form, options.skip_dashboard)
            .await
    }

    /// Runs the instance's performance test, and returns its status with the results.
    ///
    /// This writes up to 480 MiB to each of the temporary and completed folders and downloads
    /// up to 500 MiB from `sabnzbd.org`. It can take more than 30 seconds on slow storage.
    /// Build a client with a longer
    /// [`request_timeout`](crate::SabnzbdClientBuilder::request_timeout) for this call.
    /// Sends `status` with `calculate_performance=1`. The returned status includes the
    /// [dashboard lookup](Self::status).
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call). If the
    /// request times out while the test runs, [`Error::outcome_unknown`] is true.
    #[doc(alias = "calculate_performance")]
    #[doc(alias = "status")]
    pub async fn test_performance(&self) -> Result<InstanceStatus, Error> {
        self.read_status(
            Call::InstanceTestPerformance,
            &FormParams::single("calculate_performance", true),
            false,
        )
        .await
    }

    /// Returns the warnings the instance has logged.
    ///
    /// Sends `warnings`.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn warnings(&self) -> Result<Warnings, Error> {
        self.client
            .transport
            .call(Call::InstanceWarnings)
            .decode("warnings", |root| {
                wire::decode_warnings(root).map(|warnings| Warnings { warnings })
            })
            .await
    }

    /// Clears the warnings the instance has logged.
    ///
    /// Sends `warnings/clear`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "clear")]
    pub async fn clear_warnings(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceClearWarnings)
            .ack()
            .await
    }

    /// Returns the instance's log as redacted text.
    ///
    /// Sends `showlog`. The seven-character ends of the keys that `SABnzbd` leaves in the log
    /// remain visible.
    ///
    /// The reply is limited to 64 MiB after decoding. The UTF-8 check and redaction run inline
    /// on the calling task, without an await point, in time linear in the log's size. If a
    /// current-thread runtime must stay responsive, call this from a task on a multi-thread
    /// runtime.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call). A log that
    /// is not UTF-8 is [`Error::Deserialization`].
    #[doc(alias = "showlog")]
    pub async fn log(&self) -> Result<InstanceLog, Error> {
        self.client
            .transport
            .call(Call::InstanceLog)
            .log()
            .await
            .map(|log| InstanceLog { log })
    }

    /// Returns the instance's categories.
    ///
    /// Sends `get_cats`. If the default category was removed outside core, reading the category
    /// list rebuilds it and the built-in movies, tv, audio, and software categories.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "get_cats")]
    pub async fn categories(&self) -> Result<Categories, Error> {
        self.client
            .transport
            .call(Call::InstanceCategories)
            .decode("categories", |root| {
                wire::decode_categories(root).map(|categories| Categories { categories })
            })
            .await
    }

    /// Returns the instance's scripts.
    ///
    /// Sends `get_scripts` and drops the leading `None` entry of the reply.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "get_scripts")]
    pub async fn scripts(&self) -> Result<Scripts, Error> {
        self.client
            .transport
            .call(Call::InstanceScripts)
            .decode("scripts", |root| {
                wire::decode_scripts(root).map(|scripts| Scripts { scripts })
            })
            .await
    }

    /// Translates text into the instance's language.
    ///
    /// Sends `translate`.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn translate(&self, text: &crate::input::NonBlank) -> Result<String, Error> {
        self.client
            .transport
            .call(Call::InstanceTranslate)
            .form(&FormParams::single("value", text))
            .decode("value", wire::decode_translation)
            .await
    }

    /// Pauses post-processing while downloading continues.
    ///
    /// Sends `pause_pp`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "pause_pp")]
    pub async fn pause_post_processing(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstancePausePostProcessing)
            .ack()
            .await
    }

    /// Resumes post-processing.
    ///
    /// Sends `resume_pp`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "resume_pp")]
    pub async fn resume_post_processing(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceResumePostProcessing)
            .ack()
            .await
    }

    /// Makes the instance read its RSS feeds now.
    ///
    /// Sends `rss_now`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "rss_now")]
    pub async fn read_rss_feeds(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceReadRssFeeds)
            .ack()
            .await
    }

    /// Makes the instance scan its watched folder now.
    ///
    /// Sends `watched_now`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "watched_now")]
    #[doc(alias = "dirscan", alias = "dirscan_dir")]
    pub async fn scan_watched_folder(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceScanWatchedFolder)
            .ack()
            .await
    }

    /// Resets the download quota.
    ///
    /// Sends `reset_quota`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn reset_quota(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceResetQuota)
            .ack()
            .await
    }

    /// Shuts down the instance.
    ///
    /// Sends `shutdown`. Success means the instance accepted the call. An HTTP 200 response
    /// whose body is cut short counts as acceptance, because the instance can stop while it is
    /// replying.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "shutdown")]
    pub async fn shut_down(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceShutDown)
            .lifecycle()
            .await
    }

    /// Restarts the instance.
    ///
    /// Sends `restart`. Success means the instance accepted the call. An HTTP 200 response
    /// whose body is cut short counts as acceptance, because the instance can stop while it is
    /// replying.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn restart(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceRestart)
            .lifecycle()
            .await
    }

    /// Restarts the instance and repairs its queue.
    ///
    /// Sends `restart_repair`. Success means the instance accepted the call. An HTTP 200
    /// response whose body is cut short counts as acceptance, because the instance can stop
    /// while it is replying.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "restart_repair")]
    pub async fn restart_and_repair_queue(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceRestartAndRepairQueue)
            .lifecycle()
            .await
    }

    async fn read_status(
        &self,
        call: Call,
        form: &FormParams,
        skip_dashboard: bool,
    ) -> Result<InstanceStatus, Error> {
        self.client
            .transport
            .call(call)
            .form(form)
            .decode("status", |root| wire::decode_status(root, skip_dashboard))
            .await
    }
}
