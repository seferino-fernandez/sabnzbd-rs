use jiff::SignedDuration;

use super::{
    IndexerCategories, IndexerCategory, IndexerSearchResult, IndexerSearchResults,
    IndexerSubcategory,
};
use crate::decode::{Decoded, WireObject};
use crate::transport::DecodeError;

pub(super) fn decode_categories(root: &WireObject<'_>) -> Result<IndexerCategories, DecodeError> {
    let reply = root.object("nzbsearch")?;
    let categories = reply.rows("categories", |category| {
        Ok(IndexerCategory {
            id: category.count("id")?,
            name: category.text("name")?,
            subcategories: category.rows("subcats", |subcategory| {
                Ok(IndexerSubcategory {
                    id: subcategory.count("id")?,
                    name: subcategory.text("name")?,
                })
            })?,
        })
    })?;
    Ok(IndexerCategories { categories })
}

pub(super) fn decode_results(root: &WireObject<'_>) -> Result<IndexerSearchResults, DecodeError> {
    let reply = root.object("nzbsearch")?;
    Ok(IndexerSearchResults {
        results: reply.rows("results", decode_result)?,
        total_available: reply.unsigned("total_available")?,
    })
}

fn decode_result(result: &WireObject<'_>) -> Decoded<IndexerSearchResult> {
    Ok(IndexerSearchResult {
        title: result.text("title")?,
        nzb_url: result.text("url")?,
        details_url: result.optional_text("details_url")?,
        indexer_domain: result.optional_text("baselink")?,
        category: result.optional_text("category")?,
        // A size the indexer left out is sent as zero, and a wrong one can be negative.
        size_bytes: result
            .field("size_str")?
            .size_bytes()
            .filter(|bytes| *bytes > 0),
        age: translated_age(result)?,
        password_protected: result.boolean("password")?,
    })
}

/// Reads an age whose unit is a letter in the instance's language. An unknown letter gives none.
fn translated_age(result: &WireObject<'_>) -> Decoded<Option<SignedDuration>> {
    let age = result.field("age")?;
    // The instance never counts in seconds, and Turkish uses this letter for hours.
    if age.text("age")?.ends_with('s') {
        return Ok(None);
    }
    Ok(age.age("age").ok().flatten())
}

#[cfg(test)]
mod tests {
    use super::{decode_categories, decode_results};
    use crate::decode::test_reply;
    use serde_json::{Value, json};

    #[test]
    fn categories_have_their_subcategories() {
        let reply = r#"{"nzbsearch": {
            "categories": [
                {"id": 1000, "name": "Console", "subcats": []},
                {"id": 5000, "name": "TV", "subcats": [{"id": 5040, "name": "HD"}]}
            ],
            "indexers": [{"name": "mine"}]
        }}"#;
        let categories = decode_categories(&test_reply(reply)).unwrap();
        assert_eq!(
            serde_json::to_value(categories).unwrap(),
            json!({"categories": [
                {"id": 1000, "name": "Console", "subcategories": []},
                {"id": 5000, "name": "TV", "subcategories": [{"id": 5040, "name": "HD"}]}
            ]})
        );
    }

    fn result_with(changes: &Value) -> Value {
        let mut result = json!({
            "title": "Show", "url": "https://indexer.test/get?apikey=k", "baselink": "indexer.test",
            "size_str": "1.5 GB", "age": "5d", "category": "TV > HD",
            "details_url": "https://indexer.test/details/1", "password": true
        });
        let changes = changes.as_object().unwrap().clone();
        result.as_object_mut().unwrap().extend(changes);
        let reply = json!({"nzbsearch": {
            "query": "", "results": [result], "total": 1, "total_available": 250
        }});
        let results = decode_results(&test_reply(&reply.to_string())).unwrap();
        assert_eq!(results.total_available, 250);
        serde_json::to_value(&results.results[0]).unwrap()
    }

    #[test]
    fn a_result_has_its_link_as_sent() {
        assert_eq!(
            result_with(&json!({})),
            json!({
                "title": "Show", "nzb_url": "https://indexer.test/get?apikey=k",
                "details_url": "https://indexer.test/details/1", "indexer_domain": "indexer.test",
                "category": "TV > HD", "size_bytes": 1_610_612_736, "age_seconds": 432_000,
                "password_protected": true
            })
        );
        let unknown = json!({
            "baselink": "", "size_str": "0 B", "age": "", "category": "", "details_url": "",
            "password": false
        });
        assert_eq!(
            result_with(&unknown),
            json!({
                "title": "Show", "nzb_url": "https://indexer.test/get?apikey=k",
                "details_url": null, "indexer_domain": null, "category": null, "size_bytes": null,
                "age_seconds": null, "password_protected": false
            })
        );
    }

    #[test]
    fn an_age_or_size_that_cannot_be_read_is_left_out() {
        for (age, seconds) in [
            ("20m", json!(1200)),
            ("3h", json!(10_800)),
            ("-1d", json!(-86_400)),
            ("5j", Value::Null),
            ("5s", Value::Null),
            ("5 天", Value::Null),
            ("-", Value::Null),
        ] {
            assert_eq!(result_with(&json!({"age": age}))["age_seconds"], seconds);
        }
        assert_eq!(
            result_with(&json!({"size_str": "-1 B"}))["size_bytes"],
            Value::Null
        );
    }
}
