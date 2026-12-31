//! Public JSON model contracts shared by core and its adapters.
#![cfg(feature = "schema")]

use sabnzbd_core as models;
use schemars::{JsonSchema, generate::SchemaSettings};
use serde_json::Value;
use std::collections::BTreeSet;

fn schemas<T: JsonSchema>() -> [Value; 2] {
    [
        SchemaSettings::default(),
        SchemaSettings::default().for_serialize(),
    ]
    .map(|settings| {
        settings
            .into_generator()
            .into_root_schema_for::<T>()
            .to_value()
    })
}

const INSTANCE_STATUS_OPTIONAL_FIELDS: &[&str] = &[
    "pause_time_left_seconds",
    "speed_limit_bytes_per_second",
    "quota_bytes",
    "quota_left_bytes",
    "on_finish_action",
    "color_scheme",
    "url_base",
    "new_release",
    "new_release_url",
    "log_file",
    "web_log_file",
    "load_average",
    "processor_score",
    "temporary_folder_speed_bytes_per_second",
    "completed_folder_speed_bytes_per_second",
    "internet_speed_bytes_per_second",
    "dashboard",
];

fn object<T: JsonSchema>(optional: &[&str]) -> Result<(), String> {
    for schema in schemas::<T>() {
        if schema.get("type").and_then(Value::as_str) != Some("object")
            || schema.get("additionalProperties").and_then(Value::as_bool) != Some(false)
        {
            return Err(format!("expected a closed object for {}", T::schema_name()));
        }
        let fields = schema
            .get("properties")
            .and_then(Value::as_object)
            .ok_or("expected object properties")?;
        let required = schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(Value::as_str)
            .collect::<Option<BTreeSet<_>>>()
            .ok_or("expected required field names")?;
        let names = fields.keys().map(String::as_str).collect::<BTreeSet<_>>();
        let actual = names
            .difference(&required)
            .copied()
            .collect::<BTreeSet<_>>();
        if !required.is_subset(&names) || actual != optional.iter().copied().collect() {
            return Err(format!(
                "{}: properties {names:?}, required {required:?}, expected optional {optional:?}",
                T::schema_name()
            ));
        }
    }
    Ok(())
}

#[test]
fn config_objects_are_closed_and_only_optional_fields_may_be_absent() -> Result<(), String> {
    object::<models::InstanceConfig>(&[
        "misc",
        "logging",
        "ncenter",
        "acenter",
        "ntfosd",
        "prowl",
        "pushover",
        "pushbullet",
        "apprise",
        "nscript",
        "servers",
        "categories",
        "rss",
        "sorters",
        "indexers",
    ])?;
    object::<models::Server>(&[
        "username",
        "password",
        "tls_ciphers",
        "retention_seconds",
        "account_expiration_date",
        "quota",
        "quota_bytes",
        "quota_counted_from_bytes",
        "notes",
    ])?;
    object::<models::Category>(&["post_processing_level", "script", "folder", "priority"])?;
    object::<models::RssFeed>(&[
        "category",
        "post_processing_level",
        "script",
        "priority",
        "fetch_duplicates",
    ])?;
    object::<models::RssFilter>(&["category", "post_processing_level", "script", "priority"])?;
    object::<models::Sorter>(&["multipart_label"])?;
    object::<models::Indexer>(&["api_key", "notes"])?;
    Ok(())
}

#[test]
fn public_objects_are_closed_and_only_absent_parts_are_optional() -> Result<(), String> {
    object::<models::Queue>(&[
        "pause_time_left_seconds",
        "speed_limit_bytes_per_second",
        "quota_bytes",
        "quota_left_bytes",
        "on_finish_action",
    ])?;
    object::<models::QueueJob>(&[
        "category",
        "script",
        "password",
        "direct_unpack",
        "average_age_seconds",
        "added_at",
    ])?;
    object::<models::DirectUnpack>(&["total_volumes"])?;
    object::<models::JobFile>(&["age_seconds", "par2_set"])?;
    object::<models::History>(&[])?;
    object::<models::HistoryJob>(&[
        "category",
        "post_processing_level",
        "script",
        "source_url",
        "details_url",
        "report",
        "completed_folder",
        "temporary_folder",
        "size_bytes",
        "download_time_seconds",
        "post_processing_time_seconds",
        "added_at",
        "failure_message",
        "script_last_line",
        "action_line",
        "md5sum",
        "duplicate_key",
        "password",
    ])?;
    object::<models::StageLogEntry>(&[])?;
    object::<models::ScriptLog>(&[])?;
    object::<models::RetryAllOutcome>(&[])?;
    object::<models::InstanceStatus>(INSTANCE_STATUS_OPTIONAL_FIELDS)?;
    object::<models::Dashboard>(&["socks5_proxy", "local_ipv4", "public_ipv4", "ipv6"])?;
    object::<models::InstanceStatusServer>(&[
        "tls_info",
        "address",
        "canonical_name",
        "warning",
        "error",
    ])?;
    object::<models::ServerConnection>(&[])?;
    object::<models::Warning>(&[])?;
    object::<models::ServerStatistics>(&[])?;
    object::<models::ServerStatistic>(&[])?;
    object::<models::Outcome>(&["message"])?;
    object::<models::IndexerCategories>(&[])?;
    object::<models::IndexerCategory>(&[])?;
    object::<models::IndexerSubcategory>(&[])?;
    object::<models::IndexerSearchResults>(&[])?;
    object::<models::IndexerSearchResult>(&[
        "details_url",
        "indexer_domain",
        "category",
        "size_bytes",
        "age_seconds",
    ])?;
    Ok(())
}

#[test]
fn public_strings_and_reply_enums_accept_arbitrary_text() {
    fn plain_string<T: JsonSchema>(known: &[&str]) {
        for schema in schemas::<T>() {
            assert_eq!(schema["type"], "string");
            for key in schema.as_object().unwrap().keys() {
                assert!(
                    matches!(key.as_str(), "$schema" | "title" | "description" | "type"),
                    "{} adds {key} to a plain string",
                    T::schema_name()
                );
            }
            for value in known {
                assert!(
                    schema["description"]
                        .as_str()
                        .unwrap()
                        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '*')))
                        .any(|word| word == *value),
                    "{} omits {value}",
                    T::schema_name()
                );
            }
        }
    }

    plain_string::<models::CertificateVerification>(&["disabled", "minimal", "medium", "strict"]);
    plain_string::<models::WarningLevel>(&["warning", "error", "critical"]);
    plain_string::<models::SorterJobType>(&["all", "tv", "date", "movie", "unknown"]);
    plain_string::<models::RssFilterKind>(&[
        "accept",
        "reject",
        "requires",
        "requires_category",
        "at_least",
        "at_most",
        "from_episode",
        "from_show_episode",
        "age",
    ]);
    plain_string::<models::Secret>(&[]);
    plain_string::<models::JobId>(&[]);
    plain_string::<models::JobFileId>(&[]);
    plain_string::<models::JobFileStatus>(&["finished", "active", "queued"]);
    plain_string::<models::CategoryName>(&["*"]);
    plain_string::<models::CredentialKind>(&["api_key", "nzb_key"]);
    plain_string::<models::QueueStatus>(&["downloading", "paused", "idle"]);
    plain_string::<models::QueueJobStatus>(&[
        "downloading",
        "waiting",
        "paused",
        "propagating",
        "checking",
        "fetching",
        "grabbing",
    ]);
    plain_string::<models::Priority>(&["low", "normal", "high", "force", "repair"]);
    plain_string::<models::HistoryJobStatus>(&[
        "completed",
        "failed",
        "waiting",
        "quick_check",
        "verifying",
        "repairing",
        "fetching",
        "extracting",
        "moving",
        "running",
    ]);
    plain_string::<models::PostProcessingLevel>(&["download_only", "repair", "unpack", "delete"]);
    plain_string::<models::OnFinishAction>(&[
        "shut_down_instance",
        "shut_down_machine",
        "hibernate_machine",
        "standby_machine",
    ]);
}

#[test]
fn public_time_fields_use_seconds_and_date_time_strings() {
    for (models, seconds) in [
        (schemas::<models::Queue>(), "pause_time_left_seconds"),
        (schemas::<models::QueueJob>(), "average_age_seconds"),
    ] {
        for schema in models {
            let fields = &schema["properties"];
            assert_eq!(fields["time_left_seconds"]["type"], "integer");
            assert_eq!(
                fields[seconds]["type"],
                serde_json::json!(["integer", "null"])
            );
        }
    }
    for schema in schemas::<models::QueueJob>() {
        let timestamp = &schema["properties"]["added_at"];
        assert_eq!(timestamp["type"], serde_json::json!(["string", "null"]));
        assert_eq!(timestamp["format"], "date-time");
    }
    for schema in schemas::<models::JobFile>() {
        assert_eq!(
            schema["properties"]["age_seconds"]["type"],
            serde_json::json!(["integer", "null"])
        );
    }
}

#[test]
fn history_time_fields_use_seconds_and_date_time_strings() {
    for schema in schemas::<models::HistoryJob>() {
        let fields = &schema["properties"];
        assert_eq!(fields["completed_at"]["type"], "string");
        assert_eq!(fields["completed_at"]["format"], "date-time");
        assert_eq!(
            fields["added_at"]["type"],
            serde_json::json!(["string", "null"])
        );
        assert_eq!(fields["added_at"]["format"], "date-time");
        for name in ["download_time_seconds", "post_processing_time_seconds"] {
            assert_eq!(fields[name]["type"], serde_json::json!(["integer", "null"]));
        }
    }
}

#[test]
fn instance_time_fields_use_seconds_and_date_time_strings() {
    for schema in schemas::<models::InstanceStatus>() {
        assert_eq!(schema["properties"]["uptime_seconds"]["type"], "integer");
    }
    for schema in schemas::<models::Warning>() {
        let timestamp = &schema["properties"]["logged_at"];
        assert_eq!(timestamp["type"], "string");
        assert_eq!(timestamp["format"], "date-time");
    }
}

#[test]
fn config_sections_have_typed_values_and_items() {
    for schema in schemas::<models::InstanceConfig>() {
        let fields = &schema["properties"];
        for (section, item) in [
            ("servers", "Server"),
            ("categories", "Category"),
            ("rss", "RssFeed"),
            ("sorters", "Sorter"),
            ("indexers", "Indexer"),
        ] {
            assert_eq!(fields[section]["type"], "array");
            assert_eq!(fields[section]["items"]["$ref"], format!("#/$defs/{item}"));
        }
        for section in [
            "misc",
            "logging",
            "ncenter",
            "acenter",
            "ntfosd",
            "prowl",
            "pushover",
            "pushbullet",
            "apprise",
            "nscript",
        ] {
            assert_eq!(fields[section]["$ref"], "#/$defs/Settings");
        }
        assert_eq!(schema["$defs"]["Settings"]["type"], "object");
        assert_eq!(
            schema["$defs"]["Settings"]["additionalProperties"]["$ref"],
            "#/$defs/SettingValue"
        );
    }
}

#[test]
fn named_call_results_are_closed_with_required_fields() -> Result<(), String> {
    object::<models::VersionResult>(&[])?;
    object::<models::CredentialResult>(&[])?;
    object::<models::AddedJobs>(&[])?;
    object::<models::JobPosition>(&[])?;
    object::<models::DeletedJobs>(&[])?;
    object::<models::DeletedAllJobs>(&[])?;
    object::<models::JobFiles>(&[])?;
    object::<models::JobFilesPage>(&[])?;
    object::<models::DeletedJobFiles>(&[])?;
    object::<models::RetriedJob>(&[])?;
    object::<models::Warnings>(&[])?;
    object::<models::Categories>(&[])?;
    object::<models::Scripts>(&[])?;
    object::<models::InstanceLog>(&[])?;
    object::<models::StoredSetting>(&[])?;
    object::<models::RegeneratedCertificates>(&[])?;
    Ok(())
}
