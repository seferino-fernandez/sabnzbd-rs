use super::calls::{SAVED_CATEGORY, SAVED_FEED, SAVED_SORTER};
use crate::support::{self, KEY};
use sabnzbd_core::input::{CategoryName, ConfigEntryName};
use sabnzbd_core::{
    Call, CategoryChanges, Credential, Error, IndexerChanges, InstanceConfigQuery, RssFeedChanges,
    SabnzbdClient, Section, SorterChanges,
};
use serde_json::json;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::body_string_contains};

/// Answers every request whose body has `text` in it.
async fn answer(server: &MockServer, text: &str, reply: &str) {
    Mock::given(body_string_contains(text))
        .respond_with(ResponseTemplate::new(200).set_body_string(reply))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_category_is_read_by_its_exact_name_before_the_lowercase_one() {
    let query = InstanceConfigQuery::new()
        .section(Section::Categories)
        .name("TV");
    for (stored, requests) in [("keyword=TV", 1), ("keyword=tv", 2)] {
        let server = MockServer::start().await;
        answer(&server, stored, SAVED_CATEGORY).await;
        let none = r#"{"config":{"categories":[]}}"#;
        answer(&server, "section=categories", none).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let config = client.instance_config().get(&query).await.unwrap();
        assert_eq!(config.categories.unwrap().len(), 1, "{stored}");
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), requests, "{stored}");
    }
}

/// `SABnzbd` before 5.2 splits a lone list entry on spaces unless a comma follows it. Later versions
/// store that comma.
#[tokio::test]
async fn a_lone_list_entry_with_a_space_gets_a_comma_only_before_5_2() {
    for (version, comma) in [("5.1.3", "%2C"), ("5.2.1", "")] {
        let server = MockServer::start().await;
        let version_reply = json!({"version": version}).to_string();
        answer(&server, "mode=version", &version_reply).await;
        answer(&server, "section=categories", SAVED_CATEGORY).await;
        answer(&server, "section=rss", SAVED_FEED).await;
        answer(&server, "section=sorters", SAVED_SORTER).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let config = client.instance_config();
        let name = ConfigEntryName::new("example").unwrap();

        let category = CategoryChanges::new().indexer_categories(vec!["TV > Anime".into()]);
        config.save_category(&name, &category).await.unwrap();
        let feed = RssFeedChanges::new().urls(vec!["https://example.com/a b".into()]);
        config.save_rss_feed(&name, &feed).await.unwrap();
        let sorter = SorterChanges::new().categories(vec![CategoryName::new("my cat").unwrap()]);
        config.save_sorter(&name, &sorter).await.unwrap();

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 6);
        let saved: Vec<_> = requests
            .iter()
            .filter_map(|request| {
                let body = str::from_utf8(&request.body).unwrap();
                body.split_once("&name=example&").map(|(_, list)| list)
            })
            .collect();
        let expected = [
            format!("newzbin=TV+%3E+Anime{comma}"),
            format!("uri=https%3A%2F%2Fexample.com%2Fa+b{comma}"),
            format!("sort_cats=my+cat{comma}"),
        ];
        assert_eq!(saved, expected, "{version}");
    }
}

#[tokio::test]
async fn saving_an_indexer_before_5_2_is_unsupported() {
    let server = MockServer::start().await;
    let refused = r#"{"status":false,"error":"Config item does not exist"}"#;
    answer(&server, "section=indexers", refused).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let saved = client
        .instance_config()
        .save_indexer(
            &ConfigEntryName::new("example").unwrap(),
            &IndexerChanges::new(),
        )
        .await;
    assert!(matches!(
        saved,
        Err(Error::Unsupported {
            call: Call::InstanceConfigSaveIndexer,
            ..
        })
    ));
}

#[tokio::test]
async fn a_lone_list_entry_is_not_saved_when_the_version_is_unknown() {
    let server = MockServer::start().await;
    Mock::given(body_string_contains("mode=version"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;
    let name = ConfigEntryName::new("example").unwrap();
    let changes = CategoryChanges::new().indexer_categories(vec!["TV > Anime".into()]);

    // The key is checked before the version is read.
    let nzb_client = support::client(&server.uri()).unwrap();
    let refused = nzb_client
        .instance_config()
        .save_category(&name, &changes)
        .await;
    assert!(matches!(
        refused,
        Err(Error::NzbKeyNotAllowed {
            call: Call::InstanceConfigSaveCategory,
            ..
        })
    ));

    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let failed = client
        .instance_config()
        .save_category(&name, &changes)
        .await;
    assert!(matches!(failed, Err(Error::UnexpectedHttpStatus { .. })));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}
