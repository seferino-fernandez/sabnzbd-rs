mod input;
mod model;
mod wire;

pub use input::{IndexerSearchQuery, IndexerTest};
pub use model::{
    IndexerCategories, IndexerCategory, IndexerSearchResult, IndexerSearchResults,
    IndexerSubcategory,
};

use crate::{Call, Error, Outcome, SabnzbdClient, decode};

/// Operations on the indexers the instance is set up to search.
///
/// `SABnzbd` has these calls from 5.2 on. Before that they fail with [`Error::Unsupported`].
///
/// ```no_run
/// use sabnzbd_core::{IndexerSearchQuery, SabnzbdClient, input::NonBlank};
///
/// # async fn example(client: &SabnzbdClient) -> sabnzbd_core::Result<()> {
/// let query = IndexerSearchQuery::new().text(NonBlank::new("big buck bunny")?);
/// let found = client.indexers().search(&query).await?;
/// for result in found.results {
///     println!("{} ({:?} bytes)", result.title, result.size_bytes);
/// }
/// # Ok(())
/// # }
/// ```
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
    /// Searches every enabled indexer and returns the results, newest first.
    ///
    /// Sends `nzbsearch`. The instance asks each indexer for at most 100 results, and there is no
    /// second page. To see more, search for something narrower. The search runs even when the
    /// instance's own search page is turned off. Every search counts against the limits the
    /// indexers set.
    ///
    /// Each [`nzb_url`](IndexerSearchResult::nzb_url) usually holds the indexer's API key, so do
    /// not log or share it. [`QueueHandle::add_url`](crate::QueueHandle::add_url) accepts it.
    ///
    /// An indexer that fails is left out without an error. Only a warning on the instance tells,
    /// which [`InstanceHandle::warnings`](crate::InstanceHandle::warnings) returns. An empty
    /// result can therefore mean that nothing matched, that no indexer is enabled, or that every
    /// indexer failed.
    ///
    /// The instance waits 15 seconds for an indexer that does not answer, and longer for one with
    /// several addresses. One such indexer can make the whole search outlast the client's default
    /// timeout.
    ///
    /// # Errors
    /// Returns [`Error::InvalidInput`] when the query has neither text nor a category. Nothing is
    /// sent.
    /// Returns [`Error::Unsupported`] before `SABnzbd` 5.2.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "nzbsearch")]
    pub async fn search(&self, query: &IndexerSearchQuery) -> Result<IndexerSearchResults, Error> {
        let form = query.form()?;
        self.client
            .transport
            .call(Call::IndexersSearch)
            .form(&form)
            .decode("nzbsearch", wire::decode_results)
            .await
    }

    /// Returns the categories a search can be limited to.
    ///
    /// Sends `nzbsearch/caps`. The main categories are always the same eight. Their subcategories
    /// come from the enabled indexers, and an indexer that fails adds none. The instance keeps the
    /// answer until its indexers change.
    ///
    /// # Errors
    /// Returns [`Error::Unsupported`] before `SABnzbd` 5.2.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "caps")]
    pub async fn categories(&self) -> Result<IndexerCategories, Error> {
        self.client
            .transport
            .call(Call::IndexersCategories)
            .decode("nzbsearch", wire::decode_categories)
            .await
    }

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
