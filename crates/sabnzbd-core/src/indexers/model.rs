use jiff::SignedDuration;
use serde::{Deserialize, Serialize};

use crate::decode::optional_signed_seconds;

/// Categories an indexer search can be limited to.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct IndexerCategories {
    /// Main categories, in ID order.
    pub categories: Vec<IndexerCategory>,
}

/// A main category of the indexers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct IndexerCategory {
    /// Category ID. Searching for it includes its subcategories.
    pub id: u32,
    /// Category name.
    pub name: String,
    /// Subcategories that at least one enabled indexer has, in ID order.
    pub subcategories: Vec<IndexerSubcategory>,
}

/// A subcategory of the indexers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct IndexerSubcategory {
    /// Category ID.
    pub id: u32,
    /// Category name, without the name of the main category.
    pub name: String,
}

/// Results of an indexer search.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct IndexerSearchResults {
    /// Results from every indexer that answered, newest first.
    pub results: Vec<IndexerSearchResult>,
    /// Number of matches the indexers report, which can be more than they returned.
    pub total_available: u64,
}

/// One NZB found by an indexer search.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct IndexerSearchResult {
    /// Title given by the indexer.
    pub title: String,
    /// Address to download the NZB from, which usually holds the indexer's API key.
    pub nzb_url: String,
    /// Address of the indexer's page about the NZB.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub details_url: Option<String>,
    /// Domain of the indexer that has the NZB.
    #[doc(alias = "baselink")]
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub indexer_domain: Option<String>,
    /// Category name given by the indexer, such as `TV > HD`.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub category: Option<String>,
    /// Size in bytes, which the instance rounds to at most one decimal of its unit.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub size_bytes: Option<u64>,
    /// Age of the post, rounded down to whole days, hours or minutes.
    ///
    /// It is missing when the indexer gives no date, and when the instance's language shortens
    /// the unit to a letter other than `d`, `h` or `m`. Turkish uses `d` for minutes, which reads
    /// as days here.
    #[serde(default, rename = "age_seconds", with = "optional_signed_seconds")]
    #[cfg_attr(
        feature = "schema",
        schemars(skip_serializing_if = "Option::is_none", with = "Option<i64>")
    )]
    pub age: Option<SignedDuration>,
    /// Whether the indexer marks the download as password protected.
    pub password_protected: bool,
}
