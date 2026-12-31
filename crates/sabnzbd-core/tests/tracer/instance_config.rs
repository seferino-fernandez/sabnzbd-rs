use crate::support::{KEY, capture, server_for};
use sabnzbd_core::input;
use sabnzbd_core::{
    Call, Credential, Error, InstanceConfig, InstanceConfigQuery, NotFoundKind, Priority,
    RssFilterKind, SabnzbdClient, ScriptChoice, Secret, Section, ServerQuota, SettingValue,
};
use sabnzbd_core::{CategoryChanges, RssFeedChanges, ServerChanges, SorterChanges};
use serde_json::{Value, json};
use std::future::Future;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::body_string_contains};

async fn read(bytes: &[u8], query: &InstanceConfigQuery) -> Result<InstanceConfig, Error> {
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(bytes)).await;
    SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()?
        .instance_config()
        .get(query)
        .await
}
#[tokio::test]
async fn config_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let handle = client.instance_config();
    let without_section = InstanceConfigQuery::new().name("port");
    assert!(
        matches!(handle.get(&without_section).await,Err(Error::InvalidInput(e)) if e.message()=="a name requires a section")
    );
    assert!(server.received_requests().await.unwrap().is_empty());
    for section in [Section::Servers, Section::Misc] {
        let blank = InstanceConfigQuery::new().section(section).name(" ");
        assert!(matches!(
            handle.get(&blank).await,
            Err(Error::InvalidInput(e)) if e.message() == "expected nonblank text"
        ));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    for (section, name) in [
        (Section::Logging, "port"),
        (Section::Misc, "unknown_setting"),
    ] {
        assert!(matches!(
            handle
                .get(&InstanceConfigQuery::new().section(section).name(name))
                .await,
            Err(Error::NotFound {
                what: NotFoundKind::Setting,
                ..
            })
        ));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    let nzb = crate::support::client(&server.uri()).unwrap();
    let lone_entry = CategoryChanges::new().indexer_categories(vec!["TV > Anime".into()]);
    assert!(matches!(
        nzb.instance_config()
            .save_category(&input::ConfigEntryName::new("anime").unwrap(), &lone_entry)
            .await,
        Err(Error::NzbKeyNotAllowed {
            call: Call::InstanceConfigSaveCategory,
            ..
        })
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
    assert!(matches!(
        nzb.instance_config().get(&InstanceConfigQuery::new()).await,
        Err(Error::NzbKeyNotAllowed {
            call: Call::InstanceConfigGet,
            ..
        })
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn config_write_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let handle = client.instance_config();
    for (section, save) in [
        (Section::Servers, "save_server"),
        (Section::Categories, "save_category"),
        (Section::Rss, "save_rss_feed"),
        (Section::Sorters, "save_sorter"),
    ] {
        assert!(matches!(
            async { handle.set(sabnzbd_core::WritableSetting::new(section, "item")?.change(1)?).await }.await,
            Err(Error::InvalidInput(e)) if e.to_string() == e.message() && e.message().contains(save)
        ));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    assert!(matches!(
        async {
            handle
                .set(sabnzbd_core::WritableSetting::new(Section::Misc, "bogus")?.change(1)?)
                .await
        }
        .await,
        Err(Error::NotFound {
            what: NotFoundKind::Setting,
            ..
        })
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
    for setting in [" ", "inet_exposure", "api_warnings", "local_ranges"] {
        let rule = if setting == " " {
            "expected nonblank text"
        } else {
            "the setting is protected"
        };
        assert!(matches!(
            async { handle.set(sabnzbd_core::WritableSetting::new(Section::Misc, setting)?.change(1)?).await }.await,
            Err(Error::InvalidInput(e)) if e.message() == rule
        ));
        assert!(server.received_requests().await.unwrap().is_empty());
        assert!(matches!(
            async { handle.reset_to_default(&sabnzbd_core::MiscSettings::new(["history_limit", setting])?).await }.await,
            Err(Error::InvalidInput(e)) if e.message() == rule
        ));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    for setting in ["bogus", "prowl_apikey"] {
        assert!(matches!(
            async {
                handle
                    .reset_to_default(&sabnzbd_core::MiscSettings::new([
                        "history_limit",
                        setting,
                    ])?)
                    .await
            }
            .await,
            Err(Error::NotFound {
                what: NotFoundKind::Setting,
                ..
            })
        ));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn invalid_setting_values_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let handle = client.instance_config();
    for (setting, value, rule) in [
        (
            "history_limit",
            "many".into(),
            "the value does not fit the setting's kind",
        ),
        (
            "pre_check",
            "maybe".into(),
            "the value does not fit the setting's kind",
        ),
        (
            "req_completion_rate",
            "NaN".into(),
            "the value does not fit the setting's kind",
        ),
        (
            "req_completion_rate",
            f64::INFINITY.into(),
            "the value does not fit the setting's kind",
        ),
        (
            "bandwidth_max",
            true.into(),
            "the value does not fit the setting's kind",
        ),
        (
            "unwanted_extensions",
            1.into(),
            "the value does not fit the setting's kind",
        ),
        (
            "email_pwd",
            "plaintext".into(),
            "this setting requires a secret",
        ),
        (
            "email_pwd",
            Secret::from("***").into(),
            "an all-asterisk secret cannot be set",
        ),
        (
            "email_pwd",
            SettingValue::Secret(None),
            "expected an available secret",
        ),
        (
            "bandwidth_max",
            Secret::from("secret").into(),
            "this setting does not take a secret",
        ),
    ] {
        assert!(matches!(
            async { handle.set(sabnzbd_core::WritableSetting::new(Section::Misc, setting)?.change(value)?).await }.await,
            Err(Error::InvalidInput(e)) if e.message() == rule
        ));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    let withheld: Secret = serde_json::from_str(r#""**********""#).unwrap();
    assert!(matches!(
        async { handle.set(sabnzbd_core::WritableSetting::new(Section::Misc, "email_pwd")?.change(withheld)?).await }.await,
        Err(Error::InvalidInput(e)) if e.message() == "expected an available secret"
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn save_requires_one_object_in_the_selected_section() {
    for path in [
        "60-config/29-set-config-category-create.json",
        "65-config-resets/14-get-config-category-star-after-delete.json",
        "60-config/32-get-config-after-creates.json",
    ] {
        let bytes = capture(path).unwrap();
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(bytes)).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let error = client
            .instance_config()
            .save_server(
                &input::ConfigEntryName::new("backup").unwrap(),
                &ServerChanges::new(),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, Error::Deserialization {call: Call::InstanceConfigSaveServer, source, ..} if source.to_string() == "invalid or missing field servers")
        );
        server.verify().await;
    }
}

macro_rules! refused {
        ($server:expr, $request:expr, $field:literal) => {{
            assert!(matches!(async { $request.await }.await, Err(Error::InvalidInput(e)) if e.message() == $field));
            assert!($server.received_requests().await.unwrap().is_empty());
        }};
    }

#[tokio::test]
async fn config_object_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let handle = client.instance_config();
    for name in ["", "   ", "a[b", "a]b"] {
        refused!(
            server,
            handle.save_server(&input::ConfigEntryName::new(name)?, &ServerChanges::new()),
            "expected a nonblank name without square brackets"
        );
        refused!(
            server,
            handle.delete_server(&input::ConfigEntryName::new(name)?),
            "expected a nonblank name without square brackets"
        );
        refused!(
            server,
            handle.save_category(&input::ConfigEntryName::new(name)?, &CategoryChanges::new()),
            "expected a nonblank name without square brackets"
        );
        refused!(
            server,
            handle.delete_category(&input::ConfigEntryName::new(name)?.try_into()?),
            "expected a nonblank name without square brackets"
        );
        refused!(
            server,
            handle.save_rss_feed(&input::ConfigEntryName::new(name)?, &RssFeedChanges::new()),
            "expected a nonblank name without square brackets"
        );
        refused!(
            server,
            handle.delete_rss_feed(&input::ConfigEntryName::new(name)?),
            "expected a nonblank name without square brackets"
        );
        refused!(
            server,
            handle.save_sorter(&input::ConfigEntryName::new(name)?, &SorterChanges::new()),
            "expected a nonblank name without square brackets"
        );
        refused!(
            server,
            handle.delete_sorter(&input::ConfigEntryName::new(name)?),
            "expected a nonblank name without square brackets"
        );
    }
    // SABnzbd 5.1.3 accepts this deletion, then resets the built-in categories on the next read.
    refused!(
        server,
        handle.delete_category(&input::ConfigEntryName::new("*")?.try_into()?),
        "the default category cannot be deleted"
    );
}

#[tokio::test]
async fn invalid_object_changes_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let handle = client.instance_config();
    macro_rules! invalid_changes {
        ($save:ident, $changes:ident, $($field:literal => $setter:ident($value:expr)),+ $(,)?) => {
            $(refused!(server, handle.$save(&sabnzbd_core::input::ConfigEntryName::new("valid")?, &$changes::new().$setter($value)), $field);)+
        };
    }
    invalid_changes!(save_server, ServerChanges,
        "an all-asterisk password cannot be used" => password(Secret::from("***").try_into()?),
        "expected an available secret" => password(serde_json::from_str::<Secret>(r#""**********""#).unwrap().try_into()?),
        "expected whole seconds" => timeout(std::time::Duration::from_millis(1).try_into()?),
        "expected whole days" => retention(std::time::Duration::from_secs(1).try_into()?),
        "expected a leading number representable in bytes" => quota(serde_json::from_str(r#""unlimited""#).unwrap()),
        "expected a leading number representable in bytes" => quota(serde_json::from_str(r#""-1""#).unwrap()),
    );
    invalid_changes!(save_sorter, SorterChanges,
        "expected a name other than a default-category keyword" => categories(vec![input::CategoryName::named("*")?]),
    );
    invalid_changes!(save_rss_feed, RssFeedChanges,
        "expected a name other than a default-category keyword" => category(input::CategoryName::named("Default")?),
    );
    macro_rules! invalid_overrides {
        ($save:ident, $changes:ident) => {
            invalid_changes!($save, $changes,
                "expected a name other than None or Default" => script(input::ScriptChoice::Named(input::ScriptName::new("dEfAuLt")?)),
                "expected a name other than None or Default" => script(input::ScriptChoice::Named(input::ScriptName::new("nOnE")?)),
            );
        };
    }
    invalid_overrides!(save_category, CategoryChanges);
    invalid_overrides!(save_rss_feed, RssFeedChanges);
}

type UpkeepResult<'a> = std::pin::Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

struct UpkeepRow {
    call: Call,
    capture: &'static str,
    invoke: fn(&SabnzbdClient) -> UpkeepResult<'_>,
}

macro_rules! locked_upkeep {
    ($call:ident, $capture:literal, $method:ident($($arg:expr),*)) => {
        UpkeepRow {
            call: Call::$call,
            capture: $capture,
            invoke: |client| Box::pin(async move {
                client.instance_config().$method($($arg),*).await?;
                Ok(())
            }),
        }
    };
}

const LOCKED_UPKEEP: &[UpkeepRow] = &[
    locked_upkeep!(
        InstanceConfigSaveServer,
        "02-set-config.json",
        save_server(
            &input::ConfigEntryName::new("example")?,
            &ServerChanges::new()
        )
    ),
    locked_upkeep!(
        InstanceConfigSaveCategory,
        "02-set-config.json",
        save_category(
            &input::ConfigEntryName::new("example")?,
            &CategoryChanges::new()
        )
    ),
    locked_upkeep!(
        InstanceConfigSaveRssFeed,
        "02-set-config.json",
        save_rss_feed(
            &input::ConfigEntryName::new("example")?,
            &RssFeedChanges::new()
        )
    ),
    locked_upkeep!(
        InstanceConfigSaveSorter,
        "02-set-config.json",
        save_sorter(
            &input::ConfigEntryName::new("example")?,
            &SorterChanges::new()
        )
    ),
    locked_upkeep!(
        InstanceConfigDeleteServer,
        "05-del-config.json",
        delete_server(&input::ConfigEntryName::new("example")?)
    ),
    locked_upkeep!(
        InstanceConfigDeleteCategory,
        "05-del-config.json",
        delete_category(&input::ConfigEntryName::new("example")?.try_into()?)
    ),
    locked_upkeep!(
        InstanceConfigDeleteRssFeed,
        "05-del-config.json",
        delete_rss_feed(&input::ConfigEntryName::new("example")?)
    ),
    locked_upkeep!(
        InstanceConfigDeleteSorter,
        "05-del-config.json",
        delete_sorter(&input::ConfigEntryName::new("example")?)
    ),
    locked_upkeep!(
        InstanceConfigSet,
        "02-set-config.json",
        set(sabnzbd_core::WritableSetting::new(Section::Misc, "history_limit")?.change(25)?)
    ),
    locked_upkeep!(
        InstanceConfigResetToDefault,
        "04-set-config-default.json",
        reset_to_default(&sabnzbd_core::MiscSettings::new(["history_limit"])?)
    ),
    locked_upkeep!(
        InstanceConfigRegenerateApiKey,
        "09-config-set-apikey.json",
        regenerate_api_key()
    ),
    locked_upkeep!(
        InstanceConfigCreateBackup,
        "10-config-create-backup.json",
        create_backup()
    ),
    // The config dispatcher reports this same refusal before looking up any action.
    locked_upkeep!(
        InstanceConfigRegenerateNzbKey,
        "11-config-unknown-name.json",
        regenerate_nzb_key()
    ),
    locked_upkeep!(
        InstanceConfigRegenerateCertificates,
        "11-config-unknown-name.json",
        regenerate_certificates()
    ),
    locked_upkeep!(
        InstanceConfigDeleteLogs,
        "11-config-unknown-name.json",
        delete_logs()
    ),
];

#[tokio::test]
async fn config_upkeep_reports_instance_config_locked() {
    for row in LOCKED_UPKEEP {
        let bytes = capture(format!("90-config-locked/{}", row.capture)).unwrap();
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(bytes)).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        assert!(
            matches!(
                (row.invoke)(&client).await,
                Err(Error::InstanceConfigLocked)
            ),
            "{}",
            row.call
        );
        server.verify().await;
    }
}

#[tokio::test]
async fn config_upkeep_refuses_nzb_key_without_sending() {
    let server = MockServer::start().await;
    let client = crate::support::client(&server.uri()).unwrap();
    for row in LOCKED_UPKEEP {
        assert!(
            matches!((row.invoke)(&client).await, Err(Error::NzbKeyNotAllowed { call: actual, .. }) if actual == row.call)
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn empty_named_sections_report_their_target() {
    let reply = capture("65-config-resets/14-get-config-category-star-after-delete.json").unwrap();
    for (section, kind) in [
        (Section::Servers, NotFoundKind::Server),
        (Section::Categories, NotFoundKind::Category),
        (Section::Rss, NotFoundKind::RssFeed),
        (Section::Sorters, NotFoundKind::Sorter),
    ] {
        assert!(
            matches!(read(&reply,&InstanceConfigQuery::new().section(section).name("missing")).await,Err(Error::NotFound{what,..}) if what==kind)
        );
    }
}
#[tokio::test]
async fn populated_config_round_trips_and_restores_secret_kinds() {
    let reply = capture("60-config/32-get-config-after-creates.json").unwrap();
    let config = read(&reply, &InstanceConfigQuery::new()).await.unwrap();
    let servers = config.servers.as_ref().unwrap();
    let backup = servers.iter().find(|s| s.name == "backup").unwrap();
    assert_eq!(backup.password.as_ref().unwrap().expose(), None);
    assert_eq!(backup.retention.unwrap().as_secs(), 259_200_000);
    let quota = backup.quota.as_ref().unwrap();
    assert_eq!((quota.as_str(), quota.bytes()), ("100G", 107_374_182_400));
    let json = serde_json::to_value(&config).unwrap();
    assert_eq!(json["servers"][1]["quota_bytes"], quota.bytes());
    assert_eq!(json["servers"][1]["quota_counted_from_bytes"], 0);
    for key in ["quota", "quota_bytes", "quota_counted_from_bytes"] {
        assert!(json["servers"][0].get(key).is_none());
    }
    assert_eq!(
        json["categories"][1]["indexer_categories"],
        serde_json::json!(["Anime*", "TV > Anime"])
    );
    assert_eq!(json["sorters"][0]["min_size_bytes"], 52_428_800);
    let restored: InstanceConfig = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&restored).unwrap(), json);
    assert_eq!(restored, config);
    assert_eq!(json["servers"][1]["password"], "**********");
    let sent: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(json["misc"]["api_key"], sent["config"]["misc"]["api_key"]);
    assert!(matches!(
        restored.misc.unwrap().get("api_key"),
        Some(SettingValue::Secret(Some(_)))
    ));
}

#[tokio::test]
async fn rss_filters_follow_numeric_order_and_preserve_overrides() {
    // Hand-written configured filters; the capture has only the default accept rule.
    let config = read(
        include_bytes!("../hand-written/config-rss-filters.json"),
        &InstanceConfigQuery::new().section(Section::Rss),
    )
    .await
    .unwrap();
    let json = serde_json::to_value(&config).unwrap();
    let restored: InstanceConfig = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), json);
    let feeds = config.rss.unwrap();
    let feed = &feeds[0];
    assert_eq!(feed.name, KEY);
    assert_eq!(
        feed.urls,
        ["https://reader:password@example.org/feed?token=hidden"]
    );
    assert_eq!(feed.priority, Some(Priority::Normal));
    assert_eq!(feed.script, Some(ScriptChoice::NoScript));
    let [size, episode, future] = feed.filters.as_slice() else {
        panic!("expected three configured filters")
    };
    assert_eq!(size.kind, RssFilterKind::AtLeast);
    assert_eq!(size.priority, None);
    assert_eq!(size.script, None);
    assert_eq!(episode.kind, RssFilterKind::FromShowEpisode);
    assert_eq!(episode.script, Some(ScriptChoice::Named("ok.sh".into())));
    assert!(!episode.enabled);
    assert_eq!(
        future.kind,
        RssFilterKind::Unrecognized("future-rule".into())
    );
    assert_eq!(future.text, KEY);
}

#[tokio::test]
async fn flat_settings_apply_table_kinds_and_drop_unknowns() {
    // Hand-written reply covers forward compatibility and credential-bearing proxy URLs.
    let query = InstanceConfigQuery::new().section(Section::Misc);
    let config = read(
        include_bytes!("../hand-written/config-setting-encodings.json"),
        &query,
    )
    .await
    .unwrap();
    let misc = config.misc.unwrap();
    assert_eq!(
        misc.iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["port", "pre_check", "socks5_proxy_url"]
    );
    assert_eq!(misc.get("port"), Some(&SettingValue::from("8080")));
    assert_eq!(misc.get("pre_check"), Some(&SettingValue::from(true)));
    assert_eq!(
        misc.get("socks5_proxy_url"),
        Some(&SettingValue::from("socks5://user:pass@example.org:1080"))
    );
    // Hand-written malformed text setting; never coerce a flag to text.
    let error = read(
        include_bytes!("../hand-written/config-invalid-text.json"),
        &query,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, Error::Deserialization {call:Call::InstanceConfigGet, source,..}
        if source.to_string() == "invalid or missing field port")
    );
}

#[tokio::test]
async fn a_category_is_read_by_its_exact_name_before_the_lowercase_one() {
    let query = InstanceConfigQuery::new()
        .section(Section::Categories)
        .name("TV");
    for (stored, requests) in [("keyword=TV", 1), ("keyword=tv", 2)] {
        let server = MockServer::start().await;
        for (keyword, reply) in [
            (stored, "60-config/17-get-config-category-by-name.json"),
            (
                "section=categories",
                "67-odd-values/09-get-config-category-other-case.json",
            ),
        ] {
            Mock::given(body_string_contains(keyword))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(capture(reply).unwrap()))
                .mount(&server)
                .await;
        }
        let config = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap()
            .instance_config()
            .get(&query)
            .await
            .unwrap();
        assert_eq!(config.categories.unwrap().len(), 1, "{stored}");
        let received = server.received_requests().await.unwrap();
        assert_eq!(received.len(), requests, "{stored}");
    }
}

#[tokio::test]
async fn server_text_that_looks_like_an_empty_marker_is_kept() {
    let mut reply = serde_json::from_slice::<Value>(
        &capture("67-odd-values/06-get-config-server-unreadable-quota.json").unwrap(),
    )
    .unwrap();
    for (field, text) in [
        ("username", "None"),
        ("notes", "-"),
        ("quota", "None"),
        ("ssl_ciphers", "None"),
        ("expire_date", "-"),
    ] {
        reply["config"]["servers"][0][field] = text.into();
    }
    let config = read(
        &serde_json::to_vec(&reply).unwrap(),
        &InstanceConfigQuery::new().section(Section::Servers),
    )
    .await
    .unwrap();
    let server = &config.servers.unwrap()[0];
    assert_eq!(server.username.as_deref(), Some("None"));
    assert_eq!(server.notes.as_deref(), Some("-"));
    assert_eq!(server.quota.as_ref().unwrap().as_str(), "None");
    assert_eq!(server.tls_ciphers.as_deref(), Some("None"));
    assert_eq!(server.account_expiration_date.as_deref(), Some("-"));
}

#[tokio::test]
async fn category_and_sorter_text_that_looks_like_an_empty_marker_is_kept() {
    for (file, section, pointer, field, text) in [
        (
            "60-config/17-get-config-category-by-name.json",
            Section::Categories,
            "/config/categories/0/dir",
            "/categories/0/folder",
            "None",
        ),
        (
            "67-odd-values/08-get-config-sorter-unreadable-min-size.json",
            Section::Sorters,
            "/config/sorters/0/multipart_label",
            "/sorters/0/multipart_label",
            "-",
        ),
    ] {
        let mut reply = serde_json::from_slice::<Value>(&capture(file).unwrap()).unwrap();
        *reply.pointer_mut(pointer).unwrap() = text.into();
        let body = serde_json::to_vec(&reply).unwrap();
        let config = read(&body, &InstanceConfigQuery::new().section(section))
            .await
            .unwrap();
        let json = serde_json::to_value(&config).unwrap();
        assert_eq!(json.pointer(field), Some(&text.into()), "{field}");
    }
}

#[tokio::test]
async fn a_stored_quota_with_an_amount_is_sent_back_as_it_is() {
    let saved = capture("65-config-resets/03-set-config-server-same-quota.json").unwrap();
    for (text, sent) in [
        ("up to 5 M", "&quota=up+to+5+M"),
        (".5T", "&quota=.5T"),
        ("0", "&quota=0"),
    ] {
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(saved.clone())).await;
        let quota = serde_json::from_value::<ServerQuota>(text.into()).unwrap();
        SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap()
            .instance_config()
            .save_server(
                &input::ConfigEntryName::new("quotanews").unwrap(),
                &ServerChanges::new().quota(quota),
            )
            .await
            .unwrap();
        let requests = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&requests[0].body);
        assert!(body.contains(sent), "{body}");
    }
}

#[tokio::test]
async fn stored_text_without_an_amount_reads_as_zero_bytes() {
    let config = read(
        &capture("67-odd-values/06-get-config-server-unreadable-quota.json").unwrap(),
        &InstanceConfigQuery::new().section(Section::Servers),
    )
    .await
    .unwrap();
    let json = serde_json::to_value(&config).unwrap();
    assert_eq!(json["servers"][0]["quota"], "unlimited");
    assert_eq!(json["servers"][0]["quota_bytes"], 0);
    assert_eq!(
        serde_json::from_value::<InstanceConfig>(json).unwrap(),
        config
    );

    let sorted = read(
        &capture("67-odd-values/08-get-config-sorter-unreadable-min-size.json").unwrap(),
        &InstanceConfigQuery::new().section(Section::Sorters),
    )
    .await
    .unwrap();
    assert_eq!(sorted.sorters.unwrap()[0].min_size_bytes, 0);
}

#[test]
fn server_quota_keeps_spelling_and_truncates_scaled_bytes() {
    for (text, bytes) in [
        ("  1.999 kBytes ", 2046),
        ("2m", 2 << 20),
        ("3 G", 3 << 30),
        ("4T", 4 << 40),
        ("5p", 5 << 50),
        ("17.9 anything", 17),
        ("0", 0),
    ] {
        let quota = ServerQuota::new(text).unwrap();
        assert_eq!(quota.as_str(), text);
        assert_eq!(quota.bytes(), bytes);
        assert_eq!(serde_json::to_value(&quota).unwrap(), text);
    }
    for text in ["", "   ", "about 100G", "-100"] {
        assert_eq!(
            ServerQuota::new(text).unwrap_err().message(),
            "expected a leading number representable in bytes"
        );
    }
    assert_eq!(
        ServerQuota::from(u64::MAX),
        ServerQuota::new(u64::MAX.to_string()).unwrap()
    );
}

/// `SABnzbd` before 5.2 splits a lone list entry on spaces unless a comma follows it. Later versions
/// store that comma.
#[tokio::test]
async fn a_lone_list_entry_with_a_space_gets_a_comma_only_before_5_2() {
    for (version, comma) in [("5.1.3", "%2C"), ("5.2.1", "")] {
        let server = MockServer::start().await;
        Mock::given(body_string_contains("mode=version"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"version": version})))
            .expect(3)
            .mount(&server)
            .await;
        for (section, reply) in [
            ("categories", "29-set-config-category-create.json"),
            ("rss", "30-set-config-rss-create.json"),
            ("sorters", "31-set-config-sorter-create.json"),
        ] {
            let reply = capture(format!("60-config/{reply}")).unwrap();
            Mock::given(body_string_contains(format!("section={section}")))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(reply))
                .expect(1)
                .mount(&server)
                .await;
        }
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let config = client.instance_config();
        let name = input::ConfigEntryName::new("example").unwrap();

        let category = CategoryChanges::new().indexer_categories(vec!["TV > Anime".into()]);
        config.save_category(&name, &category).await.unwrap();
        let feed = RssFeedChanges::new().urls(vec!["https://example.com/a b".into()]);
        config.save_rss_feed(&name, &feed).await.unwrap();
        let sorter =
            SorterChanges::new().categories(vec![input::CategoryName::new("my cat").unwrap()]);
        config.save_sorter(&name, &sorter).await.unwrap();

        let requests = server.received_requests().await.unwrap();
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
async fn a_lone_list_entry_is_not_saved_when_the_version_is_unknown() {
    let server = server_for(ResponseTemplate::new(500)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let changes = CategoryChanges::new().indexer_categories(vec!["TV > Anime".into()]);
    let result = client
        .instance_config()
        .save_category(&input::ConfigEntryName::new("example").unwrap(), &changes)
        .await;
    assert!(matches!(result, Err(Error::UnexpectedHttpStatus { .. })));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].body.starts_with(b"mode=version&"));
}
