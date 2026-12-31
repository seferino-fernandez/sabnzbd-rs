use crate::form::FormParams;
use crate::input::{IndexerApiKey, NonBlank};

/// Settings for a test of an indexer.
#[derive(Clone, Debug)]
#[must_use]
pub struct IndexerTest {
    url: NonBlank,
    api_key: Option<IndexerApiKey>,
    saved_indexer: Option<NonBlank>,
}

impl IndexerTest {
    /// Creates a test of the indexer at the given URL.
    ///
    /// The instance uses HTTPS when the URL has no scheme, and the API path `/api`.
    pub const fn new(url: NonBlank) -> Self {
        Self {
            url,
            api_key: None,
            saved_indexer: None,
        }
    }

    /// Sets the indexer's API key.
    pub fn api_key(mut self, key: IndexerApiKey) -> Self {
        self.api_key = Some(key);
        self
    }

    /// Selects a saved indexer by its configuration name.
    ///
    /// The test uses its API path, and its API key unless [`api_key`](Self::api_key) gives one.
    /// The URL still comes from this test. The instance ignores a name it does not know.
    pub fn saved_indexer(mut self, name: NonBlank) -> Self {
        self.saved_indexer = Some(name);
        self
    }

    pub(super) fn form(&self) -> FormParams {
        let mut form = FormParams::single("host", &self.url);
        form.push_opt("indexer", self.saved_indexer.as_ref());
        if let Some(key) = &self.api_key {
            form.push("api_key", key);
        } else if self.saved_indexer.is_some() {
            form.push("api_key", crate::MASKED_VALUE);
        }
        form
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Secret;

    fn text(text: &str) -> NonBlank {
        NonBlank::new(text).unwrap()
    }

    #[test]
    fn a_saved_indexers_key_is_used_only_when_no_key_is_given() {
        let test = || IndexerTest::new(text("indexer.test"));
        let key: IndexerApiKey = Secret::from("k+1").try_into().unwrap();
        let host = ("host", "indexer.test");
        let name = ("indexer", "mine");
        assert_eq!(test().form().text_pairs(), [host]);
        assert_eq!(
            test().api_key(key.clone()).form().text_pairs(),
            [host, ("api_key", "k+1")]
        );
        assert_eq!(
            test().saved_indexer(text("mine")).form().text_pairs(),
            [host, name, ("api_key", "********")]
        );
        let both = test().api_key(key).saved_indexer(text("mine"));
        assert_eq!(both.form().text_pairs(), [host, name, ("api_key", "k+1")]);
        assert!(!format!("{both:?}").contains("k+1"));
    }
}
