use super::{
    Category, Indexer, InstanceConfig, InstanceConfigQuery, RssFeed, RssFilter, Section,
    SectionKind, Server, ServerQuota, SettingValue, Settings, Sorter, settings_table::Setting,
};
use crate::{
    CategoryName, CertificateVerification, Credential, NotFoundKind, Priority,
    RegeneratedCertificates, ScriptChoice,
    decode::{Decoded, WireObject, WireValue},
    transport::DecodeError,
};
use secrecy::ExposeSecret as _;
use std::time::Duration;

pub(super) fn decode_config(
    root: &WireObject<'_>,
    query: &InstanceConfigQuery,
) -> Result<InstanceConfig, DecodeError> {
    let config = root.object("config").map_err(DecodeError::InvalidField)?;
    check_found(&config, query)?;
    let requested = query.section;
    let flat = |section: Section| -> Decoded<Option<Settings>> {
        if requested.is_some_and(|s| s != section) {
            return Ok(None);
        }
        let section_object = config.object(section.as_str())?;
        Settings::from_wire(Some(section), &section_object).map(Some)
    };
    Ok(InstanceConfig {
        misc: flat(Section::Misc)?,
        logging: flat(Section::Logging)?,
        ncenter: flat(Section::Ncenter)?,
        acenter: flat(Section::Acenter)?,
        ntfosd: flat(Section::Ntfosd)?,
        prowl: flat(Section::Prowl)?,
        pushover: flat(Section::Pushover)?,
        pushbullet: flat(Section::Pushbullet)?,
        apprise: flat(Section::Apprise)?,
        nscript: flat(Section::Nscript)?,
        servers: decode_list(&config, requested, Section::Servers, decode_server)?,
        categories: decode_list(&config, requested, Section::Categories, decode_category)?,
        rss: decode_list(&config, requested, Section::Rss, decode_rss_feed)?,
        sorters: decode_list(&config, requested, Section::Sorters, decode_sorter)?,
        indexers: decode_list(&config, requested, Section::Indexers, decode_indexer)?,
    })
}

pub(super) fn decode_saved<T>(
    root: &WireObject<'_>,
    section: Section,
    read: fn(&WireObject<'_>) -> Decoded<T>,
) -> Result<T, DecodeError> {
    let config = root.object("config").map_err(DecodeError::InvalidField)?;
    let key = section.as_str();
    let entries = config.field(key)?.array(key)?;
    let [entry] = entries.as_slice() else {
        return Err(DecodeError::from(key));
    };
    let object = entry.object(key)?;
    Ok(read(&object)?)
}

pub(super) fn decode_stored_setting(
    root: &WireObject<'_>,
    setting: &Setting,
) -> Result<SettingValue, DecodeError> {
    let config = root.object("config").map_err(DecodeError::InvalidField)?;
    let section = config
        .get(setting.section)
        .and_then(|value| value.as_object())
        .ok_or(setting.name)?;
    let value = section.field(setting.name)?;
    Ok(setting.decode_wire(&value).ok_or(setting.name)?)
}

pub(super) fn decode_api_key(root: &WireObject<'_>) -> Result<Credential, DecodeError> {
    let secret = root
        .raw_secret("apikey")
        .map_err(DecodeError::InvalidField)?;
    if secret.expose_secret().trim().is_empty() {
        return Err(DecodeError::InvalidField("apikey"));
    }
    Ok(Credential::api_key(secret))
}

pub(super) fn decode_nzb_key(root: &WireObject<'_>) -> Result<Credential, DecodeError> {
    let secret = root
        .raw_secret("nzbkey")
        .map_err(DecodeError::InvalidField)?;
    if secret.expose_secret().trim().is_empty() {
        return Err(DecodeError::InvalidField("nzbkey"));
    }
    Ok(Credential::nzb_key(secret))
}

pub(super) fn decode_certificate_regenerated(
    root: &WireObject<'_>,
) -> Result<RegeneratedCertificates, DecodeError> {
    root.boolean("value")
        .map_err(DecodeError::InvalidField)
        .map(|regenerated| RegeneratedCertificates { regenerated })
}

fn check_found(config: &WireObject<'_>, query: &InstanceConfigQuery) -> Result<(), NotFoundKind> {
    if let (Some(section), Some(name)) = (query.section, &query.name) {
        let missing = match (config.get(section.as_str()), section.kind()) {
            (None, _) => true,
            (Some(value), SectionKind::NamedObjects) => value.is_empty_array(),
            (Some(value), SectionKind::Settings) => value
                .as_object()
                .is_some_and(|settings| settings.get(name).is_none()),
        };
        if missing {
            return Err(section.target());
        }
    }
    Ok(())
}

fn decode_list<T>(
    config: &WireObject<'_>,
    requested: Option<Section>,
    section: Section,
    read: fn(&WireObject<'_>) -> Decoded<T>,
) -> Decoded<Option<Vec<T>>> {
    if requested.is_some_and(|s| s != section) {
        return Ok(None);
    }
    let key = section.as_str();
    let Some(value) = config.get(key) else {
        return Ok(Some(Vec::new()));
    };
    value.rows(key, read).map(Some)
}

pub(super) fn decode_server(server: &WireObject<'_>) -> Decoded<Server> {
    let quota = server.optional_free_text("quota")?.map(ServerQuota::stored);
    let quota_counted_from_bytes = quota
        .as_ref()
        .map(|_| server.unsigned("usage_at_start"))
        .transpose()?;
    Ok(Server {
        name: server.text("name")?,
        display_name: server.text("displayname")?,
        host: server.text("host")?,
        port: server
            .unsigned("port")
            .ok()
            .and_then(|value| u16::try_from(value).ok())
            .ok_or("port")?,
        timeout: Duration::from_secs(server.unsigned("timeout")?),
        username: server.optional_free_text("username")?,
        password: server.optional_secret("password")?,
        connections: server.count("connections")?,
        tls: server.boolean("ssl")?,
        certificate_verification: decode_verification(server, "ssl_verify")?,
        tls_ciphers: server.optional_free_text("ssl_ciphers")?,
        enabled: server.boolean("enable")?,
        required: server.boolean("required")?,
        optional: server.boolean("optional")?,
        articles_per_request: server.count("pipelining_requests")?,
        retention: decode_retention_days(server, "retention")?,
        account_expiration_date: server.optional_free_text("expire_date")?,
        quota,
        quota_counted_from_bytes,
        priority: server
            .unsigned("priority")
            .ok()
            .and_then(|value| u8::try_from(value).ok())
            .ok_or("priority")?,
        notes: server.optional_free_text("notes")?,
    })
}

pub(super) fn decode_category(category: &WireObject<'_>) -> Decoded<Category> {
    Ok(Category {
        name: category.category_name("name")?,
        order: category.count("order")?,
        post_processing_level: category.optional_reply_enum_scalar("pp")?,
        script: decode_script(category.get("script"), "script")?,
        priority: decode_priority(category.get("priority"), "priority")?,
        folder: category.optional_free_text("dir")?,
        indexer_categories: category.comma_patterns("newzbin")?,
    })
}

pub(super) fn decode_rss_feed(feed: &WireObject<'_>) -> Decoded<RssFeed> {
    Ok(RssFeed {
        name: feed.text("name")?,
        urls: feed.text_list("uri")?,
        category: feed.optional_category_name("cat")?,
        post_processing_level: feed.optional_reply_enum_scalar("pp")?,
        script: decode_script(feed.get("script"), "script")?,
        priority: decode_priority(feed.get("priority"), "priority")?,
        enabled: feed.boolean("enable")?,
        fetch_duplicates: feed.optional("fetch_duplicates", WireValue::boolean)?,
        filters: decode_filters(feed)?,
    })
}

pub(super) fn decode_sorter(sorter: &WireObject<'_>) -> Decoded<Sorter> {
    let categories = sorter
        .field("sort_cats")?
        .array("sort_cats")?
        .into_iter()
        // SABnzbd 5.2 stores an emptied list as one blank entry.
        .filter(|item| !item.is_string(""))
        .map(|item| item.category_name("sort_cats"))
        .collect::<Decoded<Vec<CategoryName>>>()?;
    let job_types = sorter
        .field("sort_type")?
        .array("sort_type")?
        .into_iter()
        .map(|item| item.reply_enum_scalar("sort_type"))
        .collect::<Decoded<_>>()?;
    Ok(Sorter {
        name: sorter.text("name")?,
        order: sorter.count("order")?,
        min_size_bytes: sorter.stored_size_bytes("min_size")?,
        multipart_label: sorter.optional_free_text("multipart_label")?,
        sort_string: sorter.text("sort_string")?,
        categories,
        job_types,
        active: sorter.boolean("is_active")?,
    })
}

pub(super) fn decode_indexer(indexer: &WireObject<'_>) -> Decoded<Indexer> {
    Ok(Indexer {
        name: indexer.text("name")?,
        url: indexer.text("host")?,
        api_key: indexer.optional_secret("api_key")?,
        api_path: indexer.text("api_path")?,
        enabled: indexer.boolean("enable")?,
        notes: indexer.optional_free_text("notes")?,
    })
}

fn decode_retention_days(server: &WireObject<'_>, key: &'static str) -> Decoded<Option<Duration>> {
    server
        .optional(key, WireValue::unsigned)?
        .filter(|days| *days != 0)
        .map(|days| days.checked_mul(86_400).map(Duration::from_secs).ok_or(key))
        .transpose()
}

fn decode_verification(
    server: &WireObject<'_>,
    key: &'static str,
) -> Decoded<CertificateVerification> {
    let value = server.field(key)?;
    if value.is_scalar("0") {
        Ok(CertificateVerification::Disabled)
    } else if value.is_scalar("1") {
        Ok(CertificateVerification::Minimal)
    } else if value.is_scalar("2") {
        Ok(CertificateVerification::Medium)
    } else if value.is_scalar("3") {
        Ok(CertificateVerification::Strict)
    } else {
        Ok(CertificateVerification::from(value.text_scalar(key)?))
    }
}

fn decode_priority(value: Option<WireValue<'_>>, key: &'static str) -> Decoded<Option<Priority>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_scalar("-100") {
        Ok(None)
    } else if value.is_scalar("-1") {
        Ok(Some(Priority::Low))
    } else if value.is_scalar("0") {
        Ok(Some(Priority::Normal))
    } else if value.is_scalar("1") {
        Ok(Some(Priority::High))
    } else if value.is_scalar("2") {
        Ok(Some(Priority::Force))
    } else if value.is_scalar("3") {
        Ok(Some(Priority::Repair))
    } else {
        value.optional_reply_enum_scalar(key)
    }
}

fn decode_script(value: Option<WireValue<'_>>, key: &'static str) -> Decoded<Option<ScriptChoice>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null()
        || value.is_false()
        || value.is_string("")
        || value.is_string_ignore_ascii_case("default")
    {
        Ok(None)
    } else if value.is_string_ignore_ascii_case("none") {
        Ok(Some(ScriptChoice::NoScript))
    } else {
        value.text(key).map(|name| Some(ScriptChoice::Named(name)))
    }
}

fn decode_filters(feed: &WireObject<'_>) -> Decoded<Vec<RssFilter>> {
    feed.numbered_entries("filter")
        .into_iter()
        .map(|(_, value)| {
            let items = value.array("filter")?;
            let [category, level, script, kind, text, priority, enabled] = items.as_slice() else {
                return Err("filter");
            };
            Ok(RssFilter {
                kind: kind.reply_enum("filter.kind")?,
                text: text.text("filter.text")?,
                category: category.optional_category_name("cat")?,
                post_processing_level: level.optional_reply_enum_scalar("pp")?,
                script: decode_script(Some(*script), "script")?,
                priority: decode_priority(Some(*priority), "priority")?,
                enabled: enabled.boolean().ok_or("filter.enabled")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CredentialKind, Secret, decode::test_reply, instance_config::settings::lookup};
    use serde_json::{Value, json};

    const CONFIG: &str = r#"{"config": {
        "misc": {"port": "8080", "api_key": "key"}, "logging": {"log_level": 1},
        "ncenter": {}, "acenter": {}, "ntfosd": {}, "prowl": {}, "pushover": {},
        "pushbullet": {}, "apprise": {}, "nscript": {},
        "servers": [{
            "name": "backup", "displayname": "Backup", "host": "news.test", "port": 563,
            "timeout": 60, "username": "user", "password": "**********", "connections": 8,
            "ssl": 1, "ssl_verify": 3, "ssl_ciphers": "CHACHA20", "enable": 0, "required": 0,
            "optional": "1", "pipelining_requests": 2, "retention": 3000,
            "expire_date": "2027-01-31", "quota": "100G", "usage_at_start": 5, "priority": 2,
            "notes": "yearly"
        }],
        "categories": [{
            "name": "anime", "order": 1, "pp": "2", "script": "ok.sh", "dir": "Anime",
            "newzbin": "Anime*, TV > Anime", "priority": 1
        }],
        "rss": [{
            "name": "feed", "uri": ["https://user:pw@host/feed"], "cat": "*", "pp": "0",
            "script": "None", "priority": 0, "enable": "1", "fetch_duplicates": 1,
            "filter10": ["tv", "2", "ok.sh", "from_SHOW_episode", "S01E02", 2, 0],
            "filter2": ["", "", "deFAult", ">", "50M", -100, 1]
        }],
        "sorters": [{
            "name": "TV 排序", "order": 0, "min_size": "50M", "multipart_label": "cd%1",
            "sort_string": "%sn", "sort_cats": ["tv"], "sort_type": [1, 4], "is_active": 1
        }],
        "indexers": [{
            "name": "索引", "host": "https://api.indexer.test", "api_key": "**********",
            "api_path": "/api", "enable": 1, "notes": "yearly"
        }]
    }}"#;

    fn config_reply() -> Value {
        serde_json::from_str(CONFIG).unwrap()
    }

    fn decode(reply: &Value, query: &InstanceConfigQuery) -> Result<InstanceConfig, DecodeError> {
        decode_config(&test_reply(&reply.to_string()), query)
    }

    #[test]
    fn a_config_reply_fills_every_field() {
        let config = decode(&config_reply(), &InstanceConfigQuery::new()).unwrap();
        let expected: Value = serde_json::from_str(
            r#"{
                "misc": {"port": 8080, "api_key": "key"}, "logging": {"log_level": 1},
                "ncenter": {}, "acenter": {}, "ntfosd": {}, "prowl": {}, "pushover": {},
                "pushbullet": {}, "apprise": {}, "nscript": {},
                "servers": [{
                    "name": "backup", "display_name": "Backup", "host": "news.test", "port": 563,
                    "timeout_seconds": 60, "username": "user", "password": "**********",
                    "connections": 8, "tls": true, "certificate_verification": "strict",
                    "tls_ciphers": "CHACHA20", "enabled": false, "required": false,
                    "optional": true, "articles_per_request": 2, "retention_seconds": 259200000,
                    "account_expiration_date": "2027-01-31", "quota": "100G",
                    "quota_bytes": 107374182400, "quota_counted_from_bytes": 5, "priority": 2,
                    "notes": "yearly"
                }],
                "categories": [{
                    "name": "anime", "order": 1, "post_processing_level": "unpack",
                    "script": "ok.sh", "folder": "Anime",
                    "indexer_categories": ["Anime*", "TV > Anime"], "priority": "high"
                }],
                "rss": [{
                    "name": "feed", "urls": ["https://user:pw@host/feed"], "category": "*",
                    "post_processing_level": "download_only", "script": "None",
                    "priority": "normal", "enabled": true, "fetch_duplicates": true,
                    "filters": [
                        {"kind": "at_least", "text": "50M", "category": null,
                         "post_processing_level": null, "script": null, "priority": null,
                         "enabled": true},
                        {"kind": "from_show_episode", "text": "S01E02", "category": "tv",
                         "post_processing_level": "unpack", "script": "ok.sh",
                         "priority": "force", "enabled": false}
                    ]
                }],
                "sorters": [{
                    "name": "TV 排序", "order": 0, "min_size_bytes": 52428800,
                    "multipart_label": "cd%1", "sort_string": "%sn", "categories": ["tv"],
                    "job_types": ["tv", "unknown"], "active": true
                }],
                "indexers": [{
                    "name": "索引", "url": "https://api.indexer.test", "api_key": "**********",
                    "api_path": "/api", "enabled": true, "notes": "yearly"
                }]
            }"#,
        )
        .unwrap();
        assert_eq!(serde_json::to_value(&config).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<InstanceConfig>(expected).unwrap(),
            config
        );
    }

    #[test]
    fn a_feed_without_fetch_duplicates_leaves_it_unset() {
        // SABnzbd before 5.2 does not send it.
        let mut reply = config_reply();
        let feed = reply["config"]["rss"][0].as_object_mut().unwrap();
        feed.remove("fetch_duplicates").unwrap();
        let config = decode(&reply, &InstanceConfigQuery::new()).unwrap();
        assert_eq!(config.rss.unwrap()[0].fetch_duplicates, None);
    }

    #[test]
    fn a_query_for_one_section_returns_only_that_section() {
        for (section, reply) in [
            (Section::Servers, r#"{"config": {"servers": []}}"#),
            (Section::Misc, r#"{"config": {"misc": {}}}"#),
            // A list that is missing is empty.
            (Section::Rss, r#"{"config": {}}"#),
            (Section::Indexers, r#"{"config": {}}"#),
        ] {
            let query = InstanceConfigQuery::new().section(section);
            let config = decode_config(&test_reply(reply), &query).unwrap();
            let json = serde_json::to_value(&config).unwrap();
            let sections: Vec<_> = json.as_object().unwrap().keys().collect();
            assert_eq!(sections, [section.as_str()]);
        }
    }

    #[test]
    fn a_missing_entry_or_setting_is_not_found() {
        for (section, what) in [
            (Section::Servers, NotFoundKind::Server),
            (Section::Categories, NotFoundKind::Category),
            (Section::Rss, NotFoundKind::RssFeed),
            (Section::Sorters, NotFoundKind::Sorter),
            (Section::Indexers, NotFoundKind::Indexer),
            (Section::Misc, NotFoundKind::Setting),
        ] {
            let empty = if section == Section::Misc {
                json!({})
            } else {
                json!([])
            };
            let query = InstanceConfigQuery::new().section(section).name("port");
            for config in [json!({}), json!({section.as_str(): empty})] {
                assert_eq!(
                    decode(&json!({"config": config}), &query).unwrap_err(),
                    DecodeError::NotFound(what)
                );
            }
        }
    }

    #[test]
    fn blank_server_fields_are_absent_and_other_text_is_kept() {
        let texts = ["username", "ssl_ciphers", "expire_date", "notes", "quota"];
        let server = |text: &str| {
            let mut reply = config_reply();
            let fields = &mut reply["config"]["servers"][0];
            for name in texts {
                fields[name] = json!(text);
            }
            fields["password"] = json!("");
            fields["retention"] = json!(0);
            let query = InstanceConfigQuery::new().section(Section::Servers);
            decode(&reply, &query).unwrap().servers.unwrap().remove(0)
        };
        let blank = server("");
        assert_eq!(
            (blank.username, blank.tls_ciphers, blank.notes),
            (None, None, None)
        );
        assert_eq!(
            (blank.account_expiration_date, blank.password),
            (None, None)
        );
        assert_eq!((blank.quota, blank.quota_counted_from_bytes), (None, None));
        assert_eq!(blank.retention, None);

        // SABnzbd stores these words as typed, although they mean "absent" in other replies.
        let word = server("None");
        assert_eq!(word.username.as_deref(), Some("None"));
        assert_eq!(word.tls_ciphers.as_deref(), Some("None"));
        assert_eq!(word.account_expiration_date.as_deref(), Some("None"));
        assert_eq!(word.notes.as_deref(), Some("None"));
        assert_eq!(word.quota.unwrap().bytes(), 0);
    }

    #[test]
    fn numbered_choices_are_read_as_names() {
        for (number, verification) in [
            (0, CertificateVerification::Disabled),
            (1, CertificateVerification::Minimal),
            (2, CertificateVerification::Medium),
            (3, CertificateVerification::Strict),
        ] {
            let mut server = config_reply()["config"]["servers"][0].take();
            server["ssl_verify"] = json!(number);
            let server = server.to_string();
            let decoded = decode_server(&test_reply(&server)).unwrap();
            assert_eq!(decoded.certificate_verification, verification);
        }
        for (number, priority) in [
            (-100, None),
            (-1, Some(Priority::Low)),
            (0, Some(Priority::Normal)),
            (1, Some(Priority::High)),
            (2, Some(Priority::Force)),
            (3, Some(Priority::Repair)),
        ] {
            let mut category = config_reply()["config"]["categories"][0].take();
            category["priority"] = json!(number);
            let category = category.to_string();
            assert_eq!(
                decode_category(&test_reply(&category)).unwrap().priority,
                priority
            );
        }
    }

    #[test]
    fn a_category_without_overrides_uses_the_defaults() {
        let reply = r#"{"name": "tv", "order": 2, "pp": "", "script": "Default", "dir": "",
            "newzbin": "", "priority": -100}"#;
        let category = decode_category(&test_reply(reply)).unwrap();
        assert_eq!(
            (category.post_processing_level, category.script),
            (None, None)
        );
        assert_eq!((category.priority, category.folder), (None, None));
        assert_eq!(category.indexer_categories, Vec::<String>::new());
        // A folder and a label may be called "None" or "-".
        let named = decode_category(&test_reply(
            &reply.replace(r#""dir": """#, r#""dir": "None""#),
        ));
        assert_eq!(named.unwrap().folder.as_deref(), Some("None"));
    }

    #[test]
    fn a_blank_sorter_category_is_skipped() {
        for (stored, expected) in [
            (r#"[""]"#, vec![]),
            (r#"["", "tv"]"#, vec![CategoryName::from("tv".to_owned())]),
        ] {
            let json = format!(
                r#"{{"name": "s", "order": 0, "min_size": "any", "multipart_label": "-",
                    "sort_string": "%sn", "sort_cats": {stored}, "sort_type": [0], "is_active": 1}}"#
            );
            let sorter = decode_sorter(&test_reply(&json)).unwrap();
            assert_eq!(sorter.categories, expected);
            assert_eq!(sorter.min_size_bytes, 0);
            assert_eq!(sorter.multipart_label.as_deref(), Some("-"));
        }
    }

    #[test]
    fn an_unreadable_config_field_is_named() {
        for (path, value, field) in [
            ("/config/misc/port", json!(true), "port"),
            ("/config/servers", json!({}), "servers"),
            ("/config/servers/0/port", json!(65_536), "port"),
            ("/config/servers/0/priority", json!(256), "priority"),
            (
                "/config/servers/0/usage_at_start",
                json!("x"),
                "usage_at_start",
            ),
            ("/config/rss/0/filter2", json!(["", ""]), "filter"),
            ("/config/rss/0/filter2/6", json!("maybe"), "filter.enabled"),
            ("/config/sorters/0/sort_type", json!("1"), "sort_type"),
        ] {
            let mut reply = config_reply();
            *reply.pointer_mut(path).unwrap() = value;
            assert_eq!(
                decode(&reply, &InstanceConfigQuery::new()).unwrap_err(),
                DecodeError::InvalidOrMissing(field),
                "{path}"
            );
        }
    }

    #[test]
    fn saving_returns_the_one_stored_entry() {
        let save = |reply: &str| decode_saved(&test_reply(reply), Section::Sorters, decode_sorter);
        assert_eq!(save(CONFIG).unwrap().name, "TV 排序");
        for reply in [
            r#"{"config": {}}"#,
            r#"{"config": {"sorters": []}}"#,
            r#"{"config": {"sorters": [{}, {}]}}"#,
        ] {
            assert_eq!(
                save(reply).unwrap_err(),
                DecodeError::InvalidOrMissing("sorters")
            );
        }
    }

    #[test]
    fn a_stored_setting_is_read_by_its_kind() {
        let stored = |name: &str, reply: &str| {
            decode_stored_setting(&test_reply(reply), lookup(None, name).unwrap())
        };
        assert_eq!(
            stored(
                "history_limit",
                r#"{"config": {"misc": {"history_limit": 0}}}"#
            )
            .unwrap(),
            SettingValue::Integer(0)
        );
        assert_eq!(
            stored("email_pwd", r#"{"config": {"misc": {"email_pwd": ""}}}"#).unwrap(),
            SettingValue::Secret(None)
        );
        assert_eq!(
            stored(
                "prowl_apikey",
                r#"{"config": {"prowl": {"prowl_apikey": "token"}}}"#
            )
            .unwrap(),
            SettingValue::from(Secret::from("token"))
        );
        for reply in [
            r#"{"config": {}}"#,
            r#"{"config": {"misc": {"pre_check": "maybe"}}}"#,
        ] {
            assert_eq!(
                stored("pre_check", reply).unwrap_err(),
                DecodeError::InvalidOrMissing("pre_check")
            );
        }
    }

    #[test]
    fn a_new_key_is_returned_with_its_kind_and_never_blank() {
        let api_key = decode_api_key(&test_reply(r#"{"apikey": "new"}"#)).unwrap();
        assert_eq!(
            (api_key.kind(), api_key.expose()),
            (CredentialKind::ApiKey, "new")
        );
        let nzb_key = decode_nzb_key(&test_reply(r#"{"nzbkey": "new"}"#)).unwrap();
        assert_eq!(
            (nzb_key.kind(), nzb_key.expose()),
            (CredentialKind::NzbKey, "new")
        );
        assert_eq!(
            decode_api_key(&test_reply(r#"{"apikey": " "}"#)).unwrap_err(),
            DecodeError::InvalidField("apikey")
        );
        assert_eq!(
            decode_nzb_key(&test_reply(r#"{"nzbkey": ""}"#)).unwrap_err(),
            DecodeError::InvalidField("nzbkey")
        );
    }

    #[test]
    fn regenerating_certificates_can_do_nothing() {
        for regenerated in [true, false] {
            let reply = json!({"value": regenerated}).to_string();
            let result = decode_certificate_regenerated(&test_reply(&reply)).unwrap();
            assert_eq!(result.regenerated, regenerated);
        }
    }
}
