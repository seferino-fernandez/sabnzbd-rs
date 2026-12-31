mod input;

pub use input::IndexerTest;

use crate::{Call, Error, Outcome, SabnzbdClient, decode};

/// Operations on the indexers the instance is set up to search.
///
/// `SABnzbd` has these calls from 5.2 on. Before that they fail with [`Error::Unsupported`].
#[doc(alias = "newznab")]
pub struct IndexersHandle<'a> {
    client: &'a SabnzbdClient,
}

impl SabnzbdClient {
    /// Returns the handle for operations on indexers.
    pub const fn indexers(&self) -> IndexersHandle<'_> {
        IndexersHandle { client: self }
    }
}

impl IndexersHandle<'_> {
    /// Tests whether the instance can use an indexer.
    ///
    /// Sends `config/test_indexer`. The instance reads the indexer's capabilities and then runs a
    /// search for one result. Each request has a 15-second timeout, so a slow indexer can outlast
    /// the client's default timeout. A test that ran and failed returns an outcome with `passed`
    /// set to false. Its message can hold the indexer's API key, because `SABnzbd` quotes the
    /// address it could not reach.
    ///
    /// # Errors
    /// Returns [`Error::Unsupported`] before `SABnzbd` 5.2.
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned. If the client times out waiting for the test, [`Error::outcome_unknown`] is
    /// true.
    #[doc(alias = "test_indexer")]
    pub async fn test(&self, options: &IndexerTest) -> Result<Outcome, Error> {
        self.client
            .transport
            .call(Call::IndexersTest)
            .form(&options.form())
            .decode("value", decode::outcome)
            .await
    }
}
