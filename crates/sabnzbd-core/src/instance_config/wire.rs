use super::{
    Category, InstanceConfig, InstanceConfigQuery, RssFeed, RssFilter, Section, SectionKind,
    Server, ServerQuota, SettingValue, Settings, Sorter, settings_table::Setting,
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
    use super::decode_sorter;
    use crate::{CategoryName, decode::WireValue};

    #[test]
    fn a_blank_sorter_category_is_skipped() {
        for (stored, expected) in [
            (r#"[""]"#, vec![]),
            (r#"["", "tv"]"#, vec![CategoryName::from("tv".to_owned())]),
        ] {
            let json = format!(
                r#"{{"name": "s", "order": 0, "min_size": "50M", "multipart_label": "",
                    "sort_string": "%sn", "sort_cats": {stored}, "sort_type": [0], "is_active": 1}}"#
            );
            let root = WireValue::parse(json.as_bytes()).unwrap();
            let sorter = decode_sorter(&root.as_object().unwrap()).unwrap();
            assert_eq!(sorter.categories, expected);
        }
    }
}
