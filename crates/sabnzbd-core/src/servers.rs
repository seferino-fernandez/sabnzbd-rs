use crate::input::NonBlank;
mod input;
mod model;
mod wire;

use crate::decode;
use crate::form::FormParams;
pub use input::ServerTest;
pub use model::{CertificateVerification, Outcome, ServerStatistic, ServerStatistics};

use crate::{Call, Error, SabnzbdClient};

/// Operations on the instance's Servers.
///
/// ```no_run
/// # async fn example(client: &sabnzbd_core::SabnzbdClient) -> sabnzbd_core::Result<()> {
/// let totals = client.servers().statistics().await?;
/// for (name, server) in totals.servers {
///     println!("{name}: {} bytes today", server.day_bytes);
/// }
/// # Ok(())
/// # }
/// ```
pub struct ServersHandle<'a> {
    client: &'a SabnzbdClient,
}

impl SabnzbdClient {
    /// Returns the handle for operations on Usenet servers.
    pub const fn servers(&self) -> ServersHandle<'_> {
        ServersHandle { client: self }
    }
}

impl ServersHandle<'_> {
    /// Returns transfer totals for the instance and for each server.
    ///
    /// Sends `server_stats`.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "server_stats")]
    pub async fn statistics(&self) -> Result<ServerStatistics, Error> {
        self.client
            .transport
            .call(Call::ServersStatistics)
            .decode("servers", wire::decode_statistics)
            .await
    }

    /// Tests whether the instance can connect to a server.
    ///
    /// Sends `config/test_server`. The instance applies its own five-second timeout. A slow
    /// server can fail the test, and a silent address can take 15 to 20 seconds to report. A
    /// test that ran and failed returns an outcome with `passed` set to false.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned. If the client times out waiting for the test, [`Error::outcome_unknown`] is
    /// true.
    #[doc(alias = "test_server")]
    pub async fn test(&self, options: &ServerTest) -> Result<Outcome, Error> {
        self.client
            .transport
            .call(Call::ServersTest)
            .form(&options.form())
            .decode("value", decode::instance_outcome)
            .await
    }

    /// Unblocks the server with the given configuration name.
    ///
    /// Sends `status/unblock_server`. Use the name in the instance configuration. The display
    /// name shown in instance status is ignored, and the instance answers true in either case.
    /// Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    #[doc(alias = "unblock_server")]
    pub async fn unblock(&self, name: &NonBlank) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::ServersUnblock)
            .form(&FormParams::single("value", name))
            .ack()
            .await
    }

    /// Disconnects the instance from its servers.
    ///
    /// Sends `disconnect`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn disconnect(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::ServersDisconnect)
            .ack()
            .await
    }
}
