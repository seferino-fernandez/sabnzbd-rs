use super::{ServerQuota, Settings, quota};
use crate::{
    CategoryName, CertificateVerification, PostProcessingLevel, Priority, ScriptChoice, Secret,
    decode::{optional_seconds, reply_enum, seconds},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

reply_enum! {
    /// Kind of job matched by a sorter.
    SorterJobType {
        All("all") => "0",
        Tv("tv") => "1",
        Date("date") => "2",
        Movie("movie") => "3",
        Unknown("unknown") => "4",
    }
}
reply_enum! {
    /// How an RSS filter interprets its expression.
    RssFilterKind {
        Accept("accept") => "A",
        Reject("reject") => "R",
        Requires("requires") => "M",
        RequiresCategory("requires_category") => "C",
        AtLeast("at_least") => ">",
        AtMost("at_most") => "<",
        FromEpisode("from_episode") => "F",
        FromShowEpisode("from_show_episode") => "S",
        Age("age") => "G",
    }
}

/// Requested sections of the instance configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "config")]
pub struct InstanceConfig {
    /// The requested `misc` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub misc: Option<Settings>,
    /// The requested `logging` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub logging: Option<Settings>,
    /// The requested `ncenter` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub ncenter: Option<Settings>,
    /// The requested `acenter` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub acenter: Option<Settings>,
    /// The requested `ntfosd` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub ntfosd: Option<Settings>,
    /// The requested `prowl` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub prowl: Option<Settings>,
    /// The requested `pushover` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub pushover: Option<Settings>,
    /// The requested `pushbullet` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub pushbullet: Option<Settings>,
    /// The requested `apprise` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub apprise: Option<Settings>,
    /// The requested `nscript` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Settings"))]
    pub nscript: Option<Settings>,
    /// The requested `servers` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<Server>"))]
    pub servers: Option<Vec<Server>>,
    /// The requested `categories` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<Category>"))]
    pub categories: Option<Vec<Category>>,
    /// The requested `rss` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<RssFeed>"))]
    pub rss: Option<Vec<RssFeed>>,
    /// The requested `sorters` section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<Sorter>"))]
    pub sorters: Option<Vec<Sorter>>,
    /// The requested `indexers` section, which is always empty before `SABnzbd` 5.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Vec<Indexer>"))]
    pub indexers: Option<Vec<Indexer>>,
}

/// A configured Server.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "TLS, enabled, required and optional are independent server settings in the public API"
)]
pub struct Server {
    /// Configuration name.
    pub name: String,
    /// Display name.
    pub display_name: String,
    /// Server hostname.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// Connection timeout in whole seconds.
    #[serde(rename = "timeout_seconds", with = "seconds")]
    #[cfg_attr(feature = "schema", schemars(with = "u64"))]
    pub timeout: Duration,
    /// Account username.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub username: Option<String>,
    /// Account password, masked in debug output.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub password: Option<Secret>,
    /// Connection limit.
    pub connections: u32,
    /// Whether connections use TLS.
    pub tls: bool,
    /// TLS certificate verification level.
    pub certificate_verification: CertificateVerification,
    /// Configured TLS ciphers.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub tls_ciphers: Option<String>,
    /// Whether this server is enabled.
    pub enabled: bool,
    /// Whether downloading requires this server.
    pub required: bool,
    /// Whether the instance may skip this server.
    pub optional: bool,
    /// Pipelined articles per request.
    pub articles_per_request: u32,
    /// Article retention, precise to one day.
    #[serde(default, rename = "retention_seconds", with = "optional_seconds")]
    #[cfg_attr(
        feature = "schema",
        schemars(skip_serializing_if = "Option::is_none", with = "Option<u64>")
    )]
    pub retention: Option<Duration>,
    /// Expiration date as configured.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub account_expiration_date: Option<String>,
    /// Quota text, with its derived byte count in JSON.
    #[serde(flatten, with = "quota::fields")]
    #[cfg_attr(feature = "schema", schemars(with = "quota::fields::QuotaFields"))]
    pub quota: Option<ServerQuota>,
    /// Exact usage in bytes when the current quota started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_counted_from_bytes: Option<u64>,
    /// Server selection priority.
    pub priority: u8,
    /// User-supplied notes.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub notes: Option<String>,
}

/// A configured job category.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "cat")]
pub struct Category {
    /// Configured category name.
    pub name: CategoryName,
    /// Display order.
    pub order: u32,
    /// Post-processing override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "pp")]
    pub post_processing_level: Option<PostProcessingLevel>,
    /// Script override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "Default")]
    pub script: Option<ScriptChoice>,
    /// Download folder override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub folder: Option<String>,
    /// Indexer category patterns.
    pub indexer_categories: Vec<String>,
    /// Job priority override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "-100")]
    pub priority: Option<Priority>,
}

/// A configured RSS feed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "rss")]
pub struct RssFeed {
    /// Feed configuration name.
    pub name: String,
    /// Feed URLs.
    pub urls: Vec<String>,
    /// Category override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "cat")]
    pub category: Option<CategoryName>,
    /// Post-processing override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "pp")]
    pub post_processing_level: Option<PostProcessingLevel>,
    /// Script override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "Default")]
    pub script: Option<ScriptChoice>,
    /// Job priority override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "-100")]
    pub priority: Option<Priority>,
    /// Whether this feed is enabled.
    pub enabled: bool,
    /// Whether the instance fetches an NZB before it checks for duplicates. Not reported before
    /// `SABnzbd` 5.2.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub fetch_duplicates: Option<bool>,
    /// Feed filters in evaluation order.
    pub filters: Vec<RssFilter>,
}

/// One RSS feed filter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct RssFilter {
    /// Filter rule.
    pub kind: RssFilterKind,
    /// Filter expression.
    pub text: String,
    /// Category override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "cat")]
    pub category: Option<CategoryName>,
    /// Post-processing override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "pp")]
    pub post_processing_level: Option<PostProcessingLevel>,
    /// Script override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "Default")]
    pub script: Option<ScriptChoice>,
    /// Job priority override.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    #[doc(alias = "-100")]
    pub priority: Option<Priority>,
    /// Whether this filter is enabled.
    pub enabled: bool,
}

/// A configured job sorter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
pub struct Sorter {
    /// Sorter configuration name.
    pub name: String,
    /// Application order.
    pub order: u32,
    /// Minimum size in whole bytes.
    pub min_size_bytes: u64,
    /// Label for multipart files.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub multipart_label: Option<String>,
    /// Sorting format string.
    pub sort_string: String,
    /// Categories selected by this sorter.
    pub categories: Vec<CategoryName>,
    /// Job types selected by this sorter.
    pub job_types: Vec<SorterJobType>,
    /// Whether this sorter is active.
    pub active: bool,
}

/// A configured indexer, which the instance can search.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
#[non_exhaustive]
#[doc(alias = "newznab")]
pub struct Indexer {
    /// Indexer configuration name.
    pub name: String,
    /// Indexer URL.
    #[doc(alias = "host")]
    pub url: String,
    /// The indexer's API key, masked in debug output. The instance withholds the value.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub api_key: Option<Secret>,
    /// Path of the API under the indexer URL.
    pub api_path: String,
    /// Whether searches use this indexer.
    pub enabled: bool,
    /// User-supplied notes.
    #[cfg_attr(feature = "schema", schemars(skip_serializing_if = "Option::is_none"))]
    pub notes: Option<String>,
}

#[cfg(all(test, feature = "schema"))]
#[test]
fn changes_cover_model_properties() {
    use super::{CategoryChanges, IndexerChanges, RssFeedChanges, ServerChanges, SorterChanges};
    use std::collections::BTreeSet;

    // Compare writable fields against the independent public schema, accounting
    // for the object identity, read-only data and public duration names.
    fn writable_properties(schema: &schemars::Schema, model: &str) -> BTreeSet<String> {
        let mut properties: BTreeSet<_> = schema
            .get("properties")
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert!(properties.remove("name"));
        if model == "Server" {
            assert!(properties.remove("quota_counted_from_bytes"));
            assert!(properties.remove("quota_bytes"));
            assert!(properties.remove("timeout_seconds"));
            assert!(properties.remove("retention_seconds"));
            properties.extend(["timeout".into(), "retention".into()]);
        }
        if model == "RssFeed" {
            assert!(properties.remove("filters"));
        }
        properties
    }

    for (model, fields, schema) in [
        (
            "Server",
            ServerChanges::FIELDS,
            schemars::schema_for!(Server),
        ),
        (
            "Category",
            CategoryChanges::FIELDS,
            schemars::schema_for!(Category),
        ),
        (
            "RssFeed",
            RssFeedChanges::FIELDS,
            schemars::schema_for!(RssFeed),
        ),
        (
            "Sorter",
            SorterChanges::FIELDS,
            schemars::schema_for!(Sorter),
        ),
        (
            "Indexer",
            IndexerChanges::FIELDS,
            schemars::schema_for!(Indexer),
        ),
    ] {
        let declared: BTreeSet<String> = fields.iter().map(|&name| String::from(name)).collect();
        let actual = writable_properties(&schema, model);
        assert_eq!(declared, actual, "{model}");
    }
}
