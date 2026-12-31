//! Search the indexers set up on the instance.

use std::num::NonZeroUsize;

use sabnzbd_core::input::{NonBlank, NonEmpty};
use sabnzbd_core::{
    Call, IndexerCategories, IndexerSearchQuery, IndexerSearchResult, SabnzbdClient,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::budget::Narrowing;
use super::error::ToolError;
use super::registry::{EmptyParams, ToolRegistry, ToolSpec};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchIndexers {
    /// Text to search for. Omitted, the indexers return their newest NZBs in the given categories.
    #[serde(default)]
    text: Option<NonBlank>,
    /// Category IDs from `sabnzbd_list_indexer_categories`. Omitted, every category is searched. A search needs text or a category.
    #[serde(default)]
    category_ids: Option<NonEmpty<u32>>,
    /// Number of results to skip from the newest, zero by default.
    #[serde(default)]
    start: usize,
    /// Maximum results to return. The default of 50 leaves older results for another page.
    #[serde(default = "default_result_limit")]
    limit: NonZeroUsize,
}

const fn default_result_limit() -> NonZeroUsize {
    const { NonZeroUsize::new(50).unwrap() }
}

#[derive(Serialize, JsonSchema)]
struct IndexerSearchPage {
    /// Number of results the indexers returned, before paging.
    result_count: usize,
    /// Number of matches the indexers report, which can be more than they returned.
    total_available: u64,
    /// Results on this page, newest first.
    results: Vec<IndexerSearchResult>,
}

pub(super) fn register(registry: &mut ToolRegistry) {
    registry.register(
        ToolSpec::new(
            Call::IndexersSearch,
            "sabnzbd_search_indexers",
            "Search indexers",
            "Searches every enabled indexer and returns a page of NZBs, newest first, with links that sabnzbd_add_nzb_url accepts and that usually hold the indexer's API key. Needs SABnzbd 5.2 or later. Every call, also one for another page, searches again and counts against the indexers' limits, and each indexer returns at most 100 results. An indexer that fails is left out and only sabnzbd_list_warnings shows it, so an empty page can mean that nothing matched, that no indexer is enabled or that every indexer failed.",
        )
        .open_world()
        .narrowing(Narrowing::new(&["limit", "start"])),
        search_indexers,
    );
    registry.register(
        ToolSpec::new(
            Call::IndexersCategories,
            "sabnzbd_list_indexer_categories",
            "List indexer categories",
            "Lists the categories that an indexer search can be limited to, with their IDs. Needs SABnzbd 5.2 or later. The main categories are always the same, and searching for one includes its subcategories. Subcategories come from the enabled indexers, and an indexer that fails adds none.",
        )
        .open_world(),
        list_indexer_categories,
    );
}

async fn search_indexers(
    client: &SabnzbdClient,
    params: SearchIndexers,
) -> Result<IndexerSearchPage, ToolError> {
    let mut query = IndexerSearchQuery::new();
    if let Some(text) = params.text {
        query = query.text(text);
    }
    if let Some(ids) = params.category_ids {
        query = query.categories(ids);
    }
    let found = client.indexers().search(&query).await?;
    let result_count = found.results.len();
    let page = found.results.into_iter().skip(params.start);
    Ok(IndexerSearchPage {
        result_count,
        total_available: found.total_available,
        results: page.take(params.limit.get()).collect(),
    })
}

async fn list_indexer_categories(
    client: &SabnzbdClient,
    _: EmptyParams,
) -> Result<IndexerCategories, ToolError> {
    Ok(client.indexers().categories().await?)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wiremock::MockServer;

    use crate::tools::test_support::{
        assert_no_requests, call_error, run_tool, structured, tools_for,
    };

    const SEARCH: &str = "sabnzbd_search_indexers";

    #[tokio::test]
    async fn a_search_returns_the_50_newest_results_unless_asked_for_others() {
        let results: Vec<_> = (0..120)
            .map(|index| {
                json!({
                    "title": index.to_string(), "url": "https://indexer.test/1", "baselink": "",
                    "size_str": "1 KB", "age": "1h", "category": "", "details_url": "",
                    "password": false
                })
            })
            .collect();
        let reply = json!({"nzbsearch": {
            "query": "a", "results": results, "total": 120, "total_available": 900
        }})
        .to_string();
        for (paging, titles) in [
            (json!({}), 0..50),
            (json!({"start": 100}), 100..120),
            (json!({"start": 10, "limit": 2}), 10..12),
            (json!({"start": 120}), 0..0),
        ] {
            let mut arguments = paging.clone();
            arguments["text"] = json!("a");
            let (_, page) = run_tool(SEARCH, arguments, &reply).await;
            let page = structured(page);
            assert_eq!(page["result_count"], 120);
            assert_eq!(page["total_available"], 900);
            let shown: Vec<_> = page["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|result| result["title"].clone())
                .collect();
            let expected: Vec<_> = titles
                .map(|index: i32| Value::from(index.to_string()))
                .collect();
            assert_eq!(shown, expected, "{paging}");
        }
    }

    #[tokio::test]
    async fn a_search_without_text_or_a_category_is_refused_locally() {
        let server = MockServer::start().await;
        let tools = tools_for(&server);
        for (arguments, expected) in [
            (json!({}), "a search needs text or a category"),
            (json!({"text": " "}), "text: expected nonblank text"),
            (json!({"category_ids": []}), "expected at least one value"),
            (json!({"text": "a", "limit": 0}), "nonzero"),
        ] {
            let message = call_error(&tools, SEARCH, arguments.clone()).await;
            assert!(message.contains(expected), "{arguments}: {message}");
        }
        assert_no_requests(&server).await;
    }
}
