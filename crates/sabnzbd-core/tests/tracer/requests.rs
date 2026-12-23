use crate::support::{KEY, assert_no_held_key, capture};
use sabnzbd_core::input;
use sabnzbd_core::{
    AddOptions, Call, Credential, CredentialKind, DeleteOptions, Error, FileMove,
    HistoryBulkFilter, HistoryQuery, JobFileId, JobId, LocalConfigError, MASKED_VALUE, NzbUpload,
    QueueDeleteAll, QueueQuery, QueueSortKey, RetryOptions, SabnzbdClient, Secret, ServerTest,
    SortDirection, StatusOptions,
};
use serde_json::Value;
use std::{future::Future, num::NonZeroU32, pin::Pin, time::Duration};

use sabnzbd_test_support::RequestBody;
use wiremock::matchers::{body_bytes, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

type Reply<'a> = Pin<Box<dyn Future<Output = Result<Value, Error>> + Send + 'a>>;

struct Row {
    name: &'static str,
    call: Call,
    credential: CredentialKind,
    form: &'static str,
    capture: &'static str,
    upload: Option<UploadBody>,
    invoke: fn(&SabnzbdClient) -> Reply<'_>,
}

fn credential_reply(client: &SabnzbdClient) -> Reply<'_> {
    Box::pin(async move {
        Ok(serde_json::json!(
            client.check_credential().await?.credential
        ))
    })
}

macro_rules! form_row {
    ($name:literal, $call:ident, $mode:literal, $capture:literal, $form:literal, $handle:ident.$method:ident($($arg:expr),*) $(.$field:ident)?) => {
        form_row!(ApiKey; $name, $call, $mode, $capture, $form, $handle.$method($($arg),*) $(.$field)?)
    };
    ($credential:ident; $name:literal, $call:ident, $mode:literal, $capture:literal, $form:literal, $handle:ident.$method:ident($($arg:expr),*) $(.$field:ident)?) => {
        Row {
            name: $name,
            call: Call::$call,
            credential: CredentialKind::$credential,
            form: concat!("mode=", $mode, "&output=json&apikey=held%2Bkey%26suffix", $form),
            capture: $capture,
            upload: None,
            invoke: |client| {
                Box::pin(async move {
                    Ok(serde_json::json!(client.$handle().$method($($arg),*).await? $(.$field)?))
                })
            },
        }
    };
}

const CHANGED_JOB: &str = "3061944e-0660-481b-8bfe-984569d9b86b";
const PACK_JOB: &str = "f9838c8a-1f92-4f4f-842e-732ceba7bf34";
const UNKNOWN_JOB: &str = "SABnzbd_nzo_doesnotexist";
const UNKNOWN_FILE: &str = "SABnzbd_nzf_nope";

use sabnzbd_core::{
    CategoryChanges, InstanceConfigQuery, RedactedUrl, RssFeedChanges, Section, ServerChanges,
    ServerQuota, SorterChanges,
};

macro_rules! rotation_row {
    ($name:literal, $call:ident, $action:literal, $capture:literal, $method:ident, $kind:ident, $key:literal) => {
        Row {
            name: $name,
            call: Call::$call,
            credential: CredentialKind::ApiKey,
            form: concat!(
                "mode=config&output=json&apikey=held%2Bkey%26suffix&name=",
                $action
            ),
            capture: $capture,
            upload: None,
            invoke: |client| {
                Box::pin(async move {
                    let credential = client.instance_config().$method().await?;
                    let captured: Value =
                        serde_json::from_slice(&capture($capture).unwrap()).unwrap();
                    assert!(
                        captured.get($key).and_then(Value::as_str) == Some(credential.expose())
                    );
                    assert_eq!(credential.kind(), CredentialKind::$kind);
                    assert!(format!("{credential:?}").contains(MASKED_VALUE));
                    assert!(!format!("{credential:?}").contains(credential.expose()));
                    Ok(serde_json::json!(credential.kind()))
                })
            },
        }
    };
}

const ROWS: &[Row] = &[
    form_row!(
        "config_save_sorter_job_types",
        InstanceConfigSaveSorter,
        "set_config",
        "60-config/31-set-config-sorter-create.json",
        "&section=sorters&name=rigsort&sort_cats=&sort_type=0&sort_type=1&sort_type=2&sort_type=3&sort_type=4",
        instance_config.save_sorter(
            &input::ConfigEntryName::new("rigsort")?,
            &SorterChanges::new().categories(vec![]).job_types(vec![
                input::SorterJobType::All,
                input::SorterJobType::Tv,
                input::SorterJobType::Date,
                input::SorterJobType::Movie,
                input::SorterJobType::Unknown
            ])
        )
    ),
    form_row!(
        "config_save_category_one_pattern",
        InstanceConfigSaveCategory,
        "set_config",
        "60-config/29-set-config-category-create.json",
        "&section=categories&name=anime&newzbin=TV+%3E+Anime%2C",
        instance_config.save_category(
            &input::ConfigEntryName::new("Anime")?,
            &CategoryChanges::new().indexer_categories(vec!["TV > Anime".into()])
        )
    ),
    form_row!(
        "config_save_rss_urls",
        InstanceConfigSaveRssFeed,
        "set_config",
        "60-config/30-set-config-rss-create.json",
        "&section=rss&name=rigfeed&uri=https%3A%2F%2Ffeed.test%2Fa%3Fkey%3Done&uri=https%3A%2F%2Ffeed.test%2Fb&cat=*",
        instance_config.save_rss_feed(
            &input::ConfigEntryName::new("rigfeed")?,
            &RssFeedChanges::new()
                .urls(vec![
                    RedactedUrl::from("https://feed.test/a?key=one".to_owned()),
                    RedactedUrl::from("https://feed.test/b".to_owned())
                ])
                .category(input::CategoryName::DEFAULT)
        )
    ),
    form_row!(
        "config_save_server_clear_password",
        InstanceConfigSaveServer,
        "set_config",
        "60-config/28-set-config-server-typo.json",
        "&section=servers&name=backup2&password=",
        instance_config.save_server(
            &input::ConfigEntryName::new("backup2")?,
            &ServerChanges::new().password(Secret::from("").try_into()?)
        )
    ),
    form_row!(
        "config_save_server_fields",
        InstanceConfigSaveServer,
        "set_config",
        "60-config/26-set-config-server-create.json",
        "&section=servers&name=backup&displayname=Backup&host=fakenews&port=563&timeout=60&username=rig-user&password=rig-password&connections=4&ssl=1&ssl_verify=3&ssl_ciphers=&enable=0&required=0&optional=0&pipelining_requests=2&retention=3000&expire_date=&quota=100G&priority=2&notes=",
        instance_config.save_server(
            &input::ConfigEntryName::new("backup")?,
            &ServerChanges::new()
                .display_name("Backup")
                .host("fakenews")
                .port(563)
                .timeout(Duration::from_secs(60).try_into()?)
                .username("rig-user")
                .password(Secret::from("rig-password").try_into()?)
                .connections(4)
                .tls(true)
                .certificate_verification(input::CertificateVerification::Strict)
                .tls_ciphers("")
                .enabled(false)
                .required(false)
                .optional(false)
                .articles_per_request(2)
                .retention(Duration::from_hours(72_000).try_into()?)
                .account_expiration_date("")
                .quota(ServerQuota::new("100G")?)
                .priority(2)
                .notes("")
        )
    ),
    form_row!(
        "config_save_server_typo",
        InstanceConfigSaveServer,
        "set_config",
        "60-config/28-set-config-server-typo.json",
        "&section=servers&name=backup2&connections=1",
        instance_config.save_server(
            &input::ConfigEntryName::new("backup2")?,
            &ServerChanges::new().connections(1)
        )
    ),
    form_row!(
        "config_save_server_quota_repeated",
        InstanceConfigSaveServer,
        "set_config",
        "65-config-resets/03-set-config-server-same-quota.json",
        "&section=servers&name=quotanews&connections=3&quota=100G",
        instance_config.save_server(
            &input::ConfigEntryName::new("quotanews")?,
            &ServerChanges::new()
                .connections(3)
                .remove_quota()
                .quota(ServerQuota::new("100G")?)
        )
    ),
    form_row!(
        "config_save_server_quota_omitted",
        InstanceConfigSaveServer,
        "set_config",
        "65-config-resets/04-set-config-server-without-quota.json",
        "&section=servers&name=quotanews&connections=4",
        instance_config.save_server(
            &input::ConfigEntryName::new("quotanews")?,
            &ServerChanges::new().connections(4)
        )
    ),
    form_row!(
        "config_save_server_quota_changed",
        InstanceConfigSaveServer,
        "set_config",
        "65-config-resets/07-set-config-server-same-amount-other-spelling.json",
        "&section=servers&name=quotanews&quota=107374182400",
        instance_config.save_server(
            &input::ConfigEntryName::new("quotanews")?,
            &ServerChanges::new().quota(ServerQuota::from(107_374_182_400))
        )
    ),
    form_row!(
        "config_save_server_quota_removed",
        InstanceConfigSaveServer,
        "set_config",
        "65-config-resets/09-set-config-server-quota-cleared.json",
        "&section=servers&name=quotanews&quota=",
        instance_config.save_server(
            &input::ConfigEntryName::new("quotanews")?,
            &ServerChanges::new()
                .quota(ServerQuota::from(1024))
                .remove_quota()
        )
    ),
    form_row!(
        "config_save_server_quota_none_stored",
        InstanceConfigSaveServer,
        "set_config",
        "65-config-resets/11-set-config-server-without-quota-none-stored.json",
        "&section=servers&name=quotanews&connections=2",
        instance_config.save_server(
            &input::ConfigEntryName::new("quotanews")?,
            &ServerChanges::new().connections(2)
        )
    ),
    form_row!(
        "config_save_category_fields",
        InstanceConfigSaveCategory,
        "set_config",
        "60-config/29-set-config-category-create.json",
        "&section=categories&name=anime&order=0&pp=2&script=ok.sh&priority=1&dir=Anime&newzbin=Anime*&newzbin=TV+%3E+Anime",
        instance_config.save_category(
            &input::ConfigEntryName::new("AniME")?,
            &CategoryChanges::new()
                .order(0)
                .post_processing_level(input::PostProcessingLevel::Unpack)
                .script(input::ScriptChoice::Named(input::ScriptName::new("ok.sh")?))
                .folder("Anime")
                .indexer_categories(vec!["Anime*".into(), "TV > Anime".into()])
                .priority(input::Priority::High)
        )
    ),
    form_row!(
        "config_save_category_no_script",
        InstanceConfigSaveCategory,
        "set_config",
        "60-config/29-set-config-category-create.json",
        "&section=categories&name=anime&script=None",
        instance_config.save_category(
            &input::ConfigEntryName::new("anime")?,
            &CategoryChanges::new().script(input::ScriptChoice::NoScript)
        )
    ),
    form_row!(
        "config_save_rss_fields",
        InstanceConfigSaveRssFeed,
        "set_config",
        "60-config/30-set-config-rss-create.json",
        "&section=rss&name=rigfeed&uri=http%3A%2F%2Ffakenews%3A8000%2Fnzb%2Ffeed.xml&cat=tv&pp=3&script=None&priority=1&enable=0",
        instance_config.save_rss_feed(
            &input::ConfigEntryName::new("rigfeed")?,
            &RssFeedChanges::new()
                .urls(vec![RedactedUrl::from(String::from(
                    "http://fakenews:8000/nzb/feed.xml"
                ))])
                .category(input::CategoryName::named("tv")?)
                .post_processing_level(input::PostProcessingLevel::Delete)
                .script(input::ScriptChoice::NoScript)
                .priority(input::Priority::High)
                .enabled(false)
        )
    ),
    form_row!(
        "config_save_sorter_fields",
        InstanceConfigSaveSorter,
        "set_config",
        "60-config/31-set-config-sorter-create.json",
        "&section=sorters&name=rigsort&order=0&min_size=52428800&multipart_label=&sort_string=%25sn&sort_cats=tv&sort_type=1&is_active=1",
        instance_config.save_sorter(
            &input::ConfigEntryName::new("rigsort")?,
            &SorterChanges::new()
                .order(0)
                .min_size_bytes(52_428_800)
                .multipart_label("")
                .sort_string("%sn")
                .categories(vec![input::CategoryName::named("tv")?])
                .job_types(vec![input::SorterJobType::Tv])
                .active(true)
        )
    ),
    form_row!(
        "config_delete_server",
        InstanceConfigDeleteServer,
        "del_config",
        "60-config/36-del-config-servers.json",
        "&section=servers&keyword=backup",
        instance_config.delete_server(&input::ConfigEntryName::new("backup")?)
    ),
    form_row!(
        "config_delete_category",
        InstanceConfigDeleteCategory,
        "del_config",
        "60-config/37-del-config-categories.json",
        "&section=categories&keyword=anime",
        instance_config.delete_category(&input::ConfigEntryName::new("AniME")?.try_into()?)
    ),
    form_row!(
        "config_delete_rss_feed",
        InstanceConfigDeleteRssFeed,
        "del_config",
        "60-config/38-del-config-rss.json",
        "&section=rss&keyword=rigfeed",
        instance_config.delete_rss_feed(&input::ConfigEntryName::new("rigfeed")?)
    ),
    form_row!(
        "config_delete_sorter",
        InstanceConfigDeleteSorter,
        "del_config",
        "60-config/39-del-config-sorters.json",
        "&section=sorters&keyword=rigsort",
        instance_config.delete_sorter(&input::ConfigEntryName::new("rigsort")?)
    ),
    form_row!(
        "config_set_integer_text",
        InstanceConfigSet,
        "set_config",
        "60-config/18-set-config.json",
        "&section=misc&keyword=history_limit&value=25",
        instance_config
            .set(sabnzbd_core::WritableSetting::new(Section::Misc, "history_limit")?.change("25")?)
            .value
    ),
    form_row!(
        "config_set_clamped",
        InstanceConfigSet,
        "set_config",
        "20-errors/67-set-config-out-of-range.json",
        "&section=misc&keyword=history_limit&value=-5",
        instance_config
            .set(sabnzbd_core::WritableSetting::new(Section::Misc, "history_limit")?.change(-5)?)
            .value
    ),
    form_row!(
        "config_set_size",
        InstanceConfigSet,
        "set_config",
        "60-config/19-set-config-size.json",
        "&section=misc&keyword=bandwidth_max&value=10M",
        instance_config
            .set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "bandwidth_max")?
                    .change("10M")?
            )
            .value
    ),
    form_row!(
        "config_set_boolean",
        InstanceConfigSet,
        "set_config",
        "60-config/20-set-config-bool.json",
        "&section=misc&keyword=pre_check&value=1",
        instance_config
            .set(sabnzbd_core::WritableSetting::new(Section::Misc, "pre_check")?.change(true)?)
            .value
    ),
    form_row!(
        "config_set_boolean_word",
        InstanceConfigSet,
        "set_config",
        "60-config/21-set-config-bool-word.json",
        "&section=misc&keyword=pre_check&value=0",
        instance_config
            .set(sabnzbd_core::WritableSetting::new(Section::Misc, "pre_check")?.change("false")?)
            .value
    ),
    form_row!(
        "config_set_list",
        InstanceConfigSet,
        "set_config",
        "60-config/22-set-config-list.json",
        "&section=misc&keyword=unwanted_extensions&value=exe%2C+com",
        instance_config
            .set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "unwanted_extensions")?
                    .change("exe, com")?
            )
            .value
    ),
    form_row!(
        "config_set_typed_list",
        InstanceConfigSet,
        "set_config",
        "60-config/22-set-config-list.json",
        "&section=misc&keyword=unwanted_extensions&value=exe%2C+com",
        instance_config
            .set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "unwanted_extensions")?
                    .change(vec!["exe", "com"])?
            )
            .value
    ),
    form_row!(
        "config_set_decimal_text",
        InstanceConfigSet,
        "set_config",
        "hand-written/config-set-decimal.json",
        "&section=misc&keyword=req_completion_rate&value=100.2",
        instance_config
            .set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "req_completion_rate")?
                    .change("100.2")?
            )
            .value
    ),
    form_row!(
        "config_set_secret",
        InstanceConfigSet,
        "set_config",
        "60-config/23-set-config-password.json",
        "&section=misc&keyword=email_pwd&value=rig-secret",
        instance_config
            .set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "email_pwd")?
                    .change(Secret::from("rig-secret"))?
            )
            .value
    ),
    form_row!(
        "config_clear_secret",
        InstanceConfigSet,
        "set_config",
        "hand-written/config-set-empty-secret.json",
        "&section=misc&keyword=email_pwd&value=",
        instance_config
            .set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "email_pwd")?
                    .change(Secret::from(""))?
            )
            .value
    ),
    form_row!(
        "config_set_token",
        InstanceConfigSet,
        "set_config",
        "60-config/25-set-config-other-flat-section.json",
        "&section=prowl&keyword=prowl_apikey&value=rig-prowl-token",
        instance_config
            .set(
                sabnzbd_core::WritableSetting::new(Section::Prowl, "prowl_apikey")?
                    .change(Secret::from("rig-prowl-token"))?
            )
            .value
    ),
    form_row!(
        "config_reset_to_default",
        InstanceConfigResetToDefault,
        "set_config_default",
        "60-config/34-set-config-default.json",
        "&keyword=history_limit&keyword=bandwidth_max",
        instance_config.reset_to_default(&sabnzbd_core::MiscSettings::new([
            "history_limit",
            "bandwidth_max"
        ])?)
    ),
    rotation_row!(
        "config_regenerate_api_key",
        InstanceConfigRegenerateApiKey,
        "set_apikey",
        "60-config/70-set-apikey.json",
        regenerate_api_key,
        ApiKey,
        "apikey"
    ),
    rotation_row!(
        "config_regenerate_nzb_key",
        InstanceConfigRegenerateNzbKey,
        "set_nzbkey",
        "60-config/68-set-nzbkey.json",
        regenerate_nzb_key,
        NzbKey,
        "nzbkey"
    ),
    form_row!(
        "config_regenerate_certificates",
        InstanceConfigRegenerateCertificates,
        "config",
        "60-config/67-regenerate-certs.json",
        "&name=regenerate_certs",
        instance_config.regenerate_certificates().regenerated
    ),
    form_row!(
        "config_create_backup",
        InstanceConfigCreateBackup,
        "config",
        "60-config/65-create-backup.json",
        "&name=create_backup",
        instance_config.create_backup()
    ),
    form_row!(
        "config_create_backup_failed",
        InstanceConfigCreateBackup,
        "config",
        "hand-written/config-backup-failed.json",
        "&name=create_backup",
        instance_config.create_backup()
    ),
    form_row!(
        "config_delete_logs",
        InstanceConfigDeleteLogs,
        "config",
        "60-config/66-purge-log-files.json",
        "&name=purge_log_files",
        instance_config.delete_logs()
    ),
    form_row!(
        "config_whole",
        InstanceConfigGet,
        "get_config",
        "00-fresh/12-get-config.json",
        "",
        instance_config.get(&InstanceConfigQuery::new())
    ),
    form_row!(
        "config_misc",
        InstanceConfigGet,
        "get_config",
        "60-config/01-get-config-misc.json",
        "&section=misc",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Misc))
    ),
    form_row!(
        "config_logging",
        InstanceConfigGet,
        "get_config",
        "60-config/02-get-config-logging.json",
        "&section=logging",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Logging))
    ),
    form_row!(
        "config_ncenter",
        InstanceConfigGet,
        "get_config",
        "60-config/03-get-config-ncenter.json",
        "&section=ncenter",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Ncenter))
    ),
    form_row!(
        "config_acenter",
        InstanceConfigGet,
        "get_config",
        "60-config/04-get-config-acenter.json",
        "&section=acenter",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Acenter))
    ),
    form_row!(
        "config_ntfosd",
        InstanceConfigGet,
        "get_config",
        "60-config/05-get-config-ntfosd.json",
        "&section=ntfosd",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Ntfosd))
    ),
    form_row!(
        "config_prowl",
        InstanceConfigGet,
        "get_config",
        "60-config/06-get-config-prowl.json",
        "&section=prowl",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Prowl))
    ),
    form_row!(
        "config_pushover",
        InstanceConfigGet,
        "get_config",
        "60-config/07-get-config-pushover.json",
        "&section=pushover",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Pushover))
    ),
    form_row!(
        "config_pushbullet",
        InstanceConfigGet,
        "get_config",
        "60-config/08-get-config-pushbullet.json",
        "&section=pushbullet",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Pushbullet))
    ),
    form_row!(
        "config_apprise",
        InstanceConfigGet,
        "get_config",
        "60-config/09-get-config-apprise.json",
        "&section=apprise",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Apprise))
    ),
    form_row!(
        "config_nscript",
        InstanceConfigGet,
        "get_config",
        "60-config/10-get-config-nscript.json",
        "&section=nscript",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Nscript))
    ),
    form_row!(
        "config_servers",
        InstanceConfigGet,
        "get_config",
        "60-config/11-get-config-servers.json",
        "&section=servers",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Servers))
    ),
    form_row!(
        "config_categories",
        InstanceConfigGet,
        "get_config",
        "60-config/12-get-config-categories.json",
        "&section=categories",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Categories))
    ),
    form_row!(
        "config_rss",
        InstanceConfigGet,
        "get_config",
        "60-config/13-get-config-rss.json",
        "&section=rss",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Rss))
    ),
    form_row!(
        "config_sorters",
        InstanceConfigGet,
        "get_config",
        "60-config/14-get-config-sorters.json",
        "&section=sorters",
        instance_config.get(&InstanceConfigQuery::new().section(Section::Sorters))
    ),
    form_row!(
        "config_misc_named",
        InstanceConfigGet,
        "get_config",
        "60-config/15-get-config-keyword.json",
        "&section=misc&keyword=api_key",
        instance_config.get(
            &InstanceConfigQuery::new()
                .section(Section::Misc)
                .name("api_key")
        )
    ),
    form_row!(
        "config_servers_named",
        InstanceConfigGet,
        "get_config",
        "60-config/16-get-config-server-by-name.json",
        "&section=servers&keyword=fakenews",
        instance_config.get(
            &InstanceConfigQuery::new()
                .section(Section::Servers)
                .name("fakenews")
        )
    ),
    form_row!(
        "config_categories_named",
        InstanceConfigGet,
        "get_config",
        "60-config/17-get-config-category-by-name.json",
        "&section=categories&keyword=tv",
        instance_config.get(
            &InstanceConfigQuery::new()
                .section(Section::Categories)
                .name("tv")
        )
    ),
    form_row!(
        "config_rss_named",
        InstanceConfigGet,
        "get_config",
        "60-config/30-set-config-rss-create.json",
        "&section=rss&keyword=rigfeed",
        instance_config.get(
            &InstanceConfigQuery::new()
                .section(Section::Rss)
                .name("rigfeed")
        )
    ),
    form_row!(
        "config_sorters_named",
        InstanceConfigGet,
        "get_config",
        "60-config/31-set-config-sorter-create.json",
        "&section=sorters&keyword=rigsort",
        instance_config.get(
            &InstanceConfigQuery::new()
                .section(Section::Sorters)
                .name("rigsort")
        )
    ),
    form_row!(
        "server_statistics",
        ServersStatistics,
        "server_stats",
        "50-status/08-server-stats.json",
        "",
        servers.statistics()
    ),
    form_row!(
        "server_statistics_empty",
        ServersStatistics,
        "server_stats",
        "00-fresh/08-server-stats.json",
        "",
        servers.statistics()
    ),
    form_row!(
        "server_test_defaults",
        ServersTest,
        "config",
        "60-config/60-test-server.json",
        "&name=test_server&host=fakenews",
        servers.test(&ServerTest::new(input::NonBlank::new("fakenews")?))
    ),
    form_row!(
        "server_test_options",
        ServersTest,
        "config",
        "60-config/60-test-server.json",
        "&name=test_server&host=fakenews&port=1119&username=rig-user&password=pass%2Bword%26&connections=1&ssl=0&ssl_verify=0&ssl_ciphers=HIGH%3A%21aNULL&pipelining_requests=4",
        servers.test(
            &ServerTest::new(input::NonBlank::new("fakenews")?)
                .port(1119)
                .username("rig-user")
                .password(Secret::from("pass+word&").try_into()?)
                .connections(1)
                .tls(false)
                .certificate_verification(input::CertificateVerification::Disabled)
                .tls_ciphers("HIGH:!aNULL")
                .articles_per_request(4)
        )
    ),
    form_row!(
        "server_test_saved_password_replaces_supplied",
        ServersTest,
        "config",
        "60-config/61-test-server-by-name.json",
        "&name=test_server&host=fakenews&port=1119&server=rig+server%2B&password=********",
        servers.test(
            &ServerTest::new(input::NonBlank::new("fakenews")?)
                .port(1119)
                .password(Secret::from("wrong").try_into()?)
                .saved_password_of(input::NonBlank::new("rig server+")?)
        )
    ),
    form_row!(
        "server_test_supplied_password_replaces_saved",
        ServersTest,
        "config",
        "60-config/63-test-server-wrong-password.json",
        "&name=test_server&host=fakenews&port=1119&username=rig-user&password=wrong",
        servers.test(
            &ServerTest::new(input::NonBlank::new("fakenews")?)
                .port(1119)
                .username("rig-user")
                .saved_password_of(input::NonBlank::new("fakenews")?)
                .password(Secret::from("wrong").try_into()?)
        )
    ),
    form_row!(
        "server_test_empty_password",
        ServersTest,
        "config",
        "60-config/60-test-server.json",
        "&name=test_server&host=fakenews&password=",
        servers.test(
            &ServerTest::new(input::NonBlank::new("fakenews")?)
                .password(Secret::from("").try_into()?)
        )
    ),
    form_row!(
        "server_test_minimal",
        ServersTest,
        "config",
        "60-config/62-test-server-unreachable.json",
        "&name=test_server&host=127.0.0.1&port=119&ssl=1&ssl_verify=1",
        servers.test(
            &ServerTest::new(input::NonBlank::new("127.0.0.1")?)
                .port(119)
                .tls(true)
                .certificate_verification(input::CertificateVerification::Minimal)
        )
    ),
    form_row!(
        "server_test_medium",
        ServersTest,
        "config",
        "60-config/62-test-server-unreachable.json",
        "&name=test_server&host=127.0.0.1&port=119&ssl=1&ssl_verify=2",
        servers.test(
            &ServerTest::new(input::NonBlank::new("127.0.0.1")?)
                .port(119)
                .tls(true)
                .certificate_verification(input::CertificateVerification::Medium)
        )
    ),
    form_row!(
        "server_test_strict",
        ServersTest,
        "config",
        "60-config/62-test-server-unreachable.json",
        "&name=test_server&host=127.0.0.1&port=119&ssl=1&ssl_verify=3",
        servers.test(
            &ServerTest::new(input::NonBlank::new("127.0.0.1")?)
                .port(119)
                .tls(true)
                .certificate_verification(input::CertificateVerification::Strict)
        )
    ),
    form_row!(
        "server_unblock",
        ServersUnblock,
        "status",
        "50-status/05-unblock-server.json",
        "&name=unblock_server&value=deadnews",
        servers.unblock(&input::NonBlank::new("deadnews")?)
    ),
    form_row!(
        "server_unblock_unknown",
        ServersUnblock,
        "status",
        "20-errors/57-status-unblock-server-unknown.json",
        "&name=unblock_server&value=nope",
        servers.unblock(&input::NonBlank::new("nope")?)
    ),
    form_row!(
        "server_disconnect",
        ServersDisconnect,
        "disconnect",
        "70-control/26-disconnect.json",
        "",
        servers.disconnect()
    ),
    form_row!(
        "orphaned_job_delete",
        OrphanedJobsDelete,
        "status",
        "50-status/19-delete-orphan.json",
        "&name=delete_orphan&value=Rig.Orphan.Other",
        orphaned_jobs.delete(&input::NonBlank::new("Rig.Orphan.Other")?)
    ),
    form_row!(
        "orphaned_job_delete_missing",
        OrphanedJobsDelete,
        "status",
        "20-errors/59-status-delete-orphan-unknown.json",
        "&name=delete_orphan&value=no-such-folder",
        orphaned_jobs.delete(&input::NonBlank::new("no-such-folder")?)
    ),
    form_row!(
        "orphaned_jobs_delete_all",
        OrphanedJobsDeleteAll,
        "status",
        "50-status/23-delete-all-orphan.json",
        "&name=delete_all_orphan",
        orphaned_jobs.delete_all()
    ),
    form_row!(
        "orphaned_job_retry",
        OrphanedJobsRetry,
        "status",
        "50-status/14-add-orphan.json",
        "&name=add_orphan&value=Rig.Status.Job",
        orphaned_jobs.retry(&input::NonBlank::new("Rig.Status.Job")?)
    ),
    form_row!(
        "orphaned_job_retry_missing",
        OrphanedJobsRetry,
        "status",
        "20-errors/60-status-add-orphan-unknown.json",
        "&name=add_orphan&value=no-such-folder",
        orphaned_jobs.retry(&input::NonBlank::new("no-such-folder")?)
    ),
    form_row!(
        "orphaned_jobs_retry_all",
        OrphanedJobsRetryAll,
        "status",
        "50-status/21-add-all-orphan.json",
        "&name=add_all_orphan",
        orphaned_jobs.retry_all()
    ),
    form_row!(
        "instance_status",
        InstanceStatus,
        "status",
        "50-status/01-status.json",
        "",
        instance.status(&StatusOptions::default())
    ),
    form_row!(
        "instance_status_skip_dashboard",
        InstanceStatus,
        "status",
        "50-status/02-status-skip-dashboard.json",
        "&skip_dashboard=1",
        instance.status(&StatusOptions::new().skip_dashboard())
    ),
    form_row!(
        "instance_test_performance",
        InstanceTestPerformance,
        "status",
        "50-status/07-status-calculate-performance.json",
        "&calculate_performance=1",
        instance.test_performance()
    ),
    form_row!(
        "instance_status_orphans_after_performance",
        InstanceStatus,
        "status",
        "50-status/13-status-orphans.json",
        "&skip_dashboard=1",
        instance.status(&StatusOptions::new().skip_dashboard())
    ),
    form_row!(
        "instance_warnings",
        InstanceWarnings,
        "warnings",
        "50-status/09-warnings.json",
        "",
        instance.warnings().warnings
    ),
    form_row!(
        "instance_clear_warnings",
        InstanceClearWarnings,
        "warnings",
        "50-status/11-warnings-clear.json",
        "&name=clear",
        instance.clear_warnings()
    ),
    form_row!(
        "instance_warnings_after_clear",
        InstanceWarnings,
        "warnings",
        "50-status/12-warnings-after-clear.json",
        "",
        instance.warnings().warnings
    ),
    form_row!(
        "instance_log",
        InstanceLog,
        "showlog",
        "70-control/05-showlog.html.gz",
        "",
        instance.log().log
    ),
    form_row!(
        "instance_categories",
        InstanceCategories,
        "get_cats",
        "70-control/03-get-cats.json",
        "",
        instance.categories().categories
    ),
    form_row!(
        "instance_scripts",
        InstanceScripts,
        "get_scripts",
        "70-control/04-get-scripts.json",
        "",
        instance.scripts().scripts
    ),
    form_row!(
        "instance_scripts_without_folder",
        InstanceScripts,
        "get_scripts",
        "00-fresh/11-get-scripts.json",
        "",
        instance.scripts().scripts
    ),
    form_row!(
        "instance_translate",
        InstanceTranslate,
        "translate",
        "70-control/01-translate.json",
        "&value=Paused",
        instance.translate(&input::NonBlank::new("Paused")?)
    ),
    form_row!(
        "instance_translate_unknown",
        InstanceTranslate,
        "translate",
        "70-control/02-translate-unknown.json",
        "&value=No+such+phrase",
        instance.translate(&input::NonBlank::new("No such phrase")?)
    ),
    form_row!(
        "instance_pause_post_processing",
        InstancePausePostProcessing,
        "pause_pp",
        "70-control/28-pause-pp.json",
        "",
        instance.pause_post_processing()
    ),
    form_row!(
        "instance_resume_post_processing",
        InstanceResumePostProcessing,
        "resume_pp",
        "70-control/29-resume-pp.json",
        "",
        instance.resume_post_processing()
    ),
    form_row!(
        "instance_read_rss_feeds",
        InstanceReadRssFeeds,
        "rss_now",
        "70-control/24-rss-now.json",
        "",
        instance.read_rss_feeds()
    ),
    form_row!(
        "instance_scan_watched_folder",
        InstanceScanWatchedFolder,
        "watched_now",
        "70-control/25-watched-now.json",
        "",
        instance.scan_watched_folder()
    ),
    form_row!(
        "instance_reset_quota",
        InstanceResetQuota,
        "reset_quota",
        "70-control/27-reset-quota.json",
        "",
        instance.reset_quota()
    ),
    form_row!(
        "instance_shut_down",
        InstanceShutDown,
        "shutdown",
        "70-control/34-shutdown.json",
        "",
        instance.shut_down()
    ),
    form_row!(
        "instance_restart",
        InstanceRestart,
        "restart",
        "70-control/30-restart.json",
        "",
        instance.restart()
    ),
    form_row!(
        "instance_restart_and_repair_queue",
        InstanceRestartAndRepairQueue,
        "restart_repair",
        "70-control/32-restart-repair.json",
        "",
        instance.restart_and_repair_queue()
    ),
    form_row!(
        "history_delete",
        HistoryDelete,
        "history",
        "40-history/45-delete-permanent.json",
        "&name=delete&value=first%2Csecond&archive=0",
        history.delete(
            &input::NonEmpty::new([JobId::new("first")?, JobId::new("second")?])?,
            &DeleteOptions::new()
        )
    ),
    form_row!(
        "history_delete_files",
        HistoryDelete,
        "history",
        "40-history/47-delete-several-with-files.json",
        "&name=delete&value=first&archive=0&del_files=1",
        history.delete(
            &input::NonEmpty::one(JobId::new("first")?),
            &DeleteOptions::new().delete_files()
        )
    ),
    form_row!(
        "history_delete_all",
        HistoryDeleteAll,
        "history",
        "40-history/52-delete-all.json",
        "&name=delete&value=all&archive=0",
        history.delete_all(&HistoryBulkFilter::new(), &DeleteOptions::new())
    ),
    form_row!(
        "history_delete_all_with_files",
        HistoryDeleteAll,
        "history",
        "40-history/52-delete-all.json",
        "&name=delete&value=all&archive=0&del_files=1",
        history.delete_all(
            &HistoryBulkFilter::new(),
            &DeleteOptions::new().delete_files()
        )
    ),
    form_row!(
        "history_delete_failed_files",
        HistoryDeleteAll,
        "history",
        "40-history/48-delete-failed.json",
        "&name=delete&value=failed&archive=0&del_files=1",
        history.delete_all(
            &HistoryBulkFilter::new().completed_only().failed_only(),
            &DeleteOptions::new().delete_files()
        )
    ),
    form_row!(
        "history_delete_completed_search",
        HistoryDeleteAll,
        "history",
        "40-history/49-delete-completed-search.json",
        "&name=delete&value=completed&archive=0&search=Tiny+*%26",
        history.delete_all(
            &HistoryBulkFilter::new()
                .failed_only()
                .completed_only()
                .search(input::NonBlank::new("Tiny *&")?),
            &DeleteOptions::new()
        )
    ),
    form_row!(
        "history_archive_selected",
        HistoryArchive,
        "history",
        "40-history/41-delete.json",
        "&name=delete&value=first%2Csecond&archive=1",
        history.archive(&input::NonEmpty::new([
            JobId::new("first")?,
            JobId::new("second")?
        ])?)
    ),
    form_row!(
        "history_archive_all",
        HistoryArchiveAll,
        "history",
        "40-history/41-delete.json",
        "&name=delete&value=all&archive=1",
        history.archive_all(&HistoryBulkFilter::new())
    ),
    form_row!(
        "history_archive_failed",
        HistoryArchiveAll,
        "history",
        "40-history/48-delete-failed.json",
        "&name=delete&value=failed&archive=1",
        history.archive_all(&HistoryBulkFilter::new().completed_only().failed_only())
    ),
    form_row!(
        "history_archive_completed_search",
        HistoryArchiveAll,
        "history",
        "40-history/49-delete-completed-search.json",
        "&name=delete&value=completed&archive=1&search=Tiny+*%26",
        history.archive_all(
            &HistoryBulkFilter::new()
                .failed_only()
                .completed_only()
                .search(input::NonBlank::new("Tiny *&")?)
        )
    ),
    form_row!(
        "history_mark_completed",
        HistoryMarkCompleted,
        "history",
        "40-history/39-mark-as-completed.json",
        "&name=mark_as_completed&value=first%2Csecond",
        history.mark_completed(&input::NonEmpty::new([
            JobId::new("first")?,
            JobId::new("second")?
        ])?)
    ),
    form_row!(
        "history_retry",
        HistoryRetry,
        "retry",
        "40-history/29-retry.json",
        "&value=first",
        history
            .retry(&JobId::new("first")?, &RetryOptions::new())
            .job_id
    ),
    form_row!(
        "history_retry_url",
        HistoryRetry,
        "retry",
        "40-history/33-retry-url.json",
        "&value=first",
        history
            .retry(&JobId::new("first")?, &RetryOptions::new())
            .job_id
    ),
    form_row!(
        "history_retry_password",
        HistoryRetry,
        "retry",
        "40-history/29-retry.json",
        "&value=first&password=pass%2Bword%26",
        history
            .retry(
                &JobId::new("first")?,
                &RetryOptions::new().password("pass+word&")
            )
            .job_id
    ),
    form_row!(
        "history_retry_all",
        HistoryRetryAll,
        "retry_all",
        "40-history/36-retry-all.json",
        "",
        history.retry_all()
    ),
    form_row!(
        "history_abort_post_processing",
        HistoryAbortPostProcessing,
        "cancel_pp",
        "40-history/24-cancel-pp-first.json",
        "&value=first",
        history.abort_post_processing(&JobId::new("first")?)
    ),
    Row {
        name: "history_retry_upload",
        call: Call::HistoryRetry,
        credential: CredentialKind::ApiKey,
        form: "",
        capture: "40-history/32-retry-with-nzb.json",
        upload: Some(UploadBody {
            mode: "retry",
            file_name: "small.nzb",
            fields: &[("value", "first"), ("password", "retry-pw")],
        }),
        invoke: |client| {
            Box::pin(async move {
                let upload = NzbUpload::new("small.nzb", UPLOAD_BYTES)?;
                Ok(serde_json::json!(
                    client
                        .history()
                        .retry(
                            &JobId::new("first")?,
                            &RetryOptions::new().nzb(upload).password("retry-pw"),
                        )
                        .await?
                        .job_id
                ))
            })
        },
    },
    form_row!(
        "history_empty",
        HistoryList,
        "history",
        "00-fresh/04-history-empty.json",
        "&archive=0&limit=4294967295",
        history.list(&HistoryQuery::new())
    ),
    form_row!(
        "history_page",
        HistoryList,
        "history",
        "40-history/04-history-page.json",
        "&start=2&archive=0&limit=3",
        history.list(&HistoryQuery::new().start(2).limit(input::list_limit(3)?))
    ),
    form_row!(
        "history_search",
        HistoryList,
        "history",
        "40-history/06-history-search-wildcard.json",
        "&search=Rig*Pack&archive=0&limit=100",
        history.list(
            &HistoryQuery::new()
                .search("Rig*Pack")
                .limit(input::list_limit(100)?)
        )
    ),
    form_row!(
        "history_category",
        HistoryList,
        "history",
        "40-history/07-history-cat.json",
        "&cat=tv&archive=0&limit=100",
        history.list(
            &HistoryQuery::new()
                .categories([input::CategoryFilter::new("tv")?])
                .limit(input::list_limit(100)?)
        )
    ),
    form_row!(
        "history_default_category",
        HistoryList,
        "history",
        "40-history/08-history-category-default.json",
        "&cat=*&archive=0&limit=3",
        history.list(
            &HistoryQuery::new()
                .categories([input::CategoryFilter::new("*")?])
                .limit(input::list_limit(3)?)
        )
    ),
    form_row!(
        "history_failed_status",
        HistoryList,
        "history",
        "40-history/09-history-status-failed.json",
        "&status=Failed&archive=0&limit=100",
        history.list(
            &HistoryQuery::new()
                .statuses([input::HistoryJobStatus::Failed])
                .limit(input::list_limit(100)?)
        )
    ),
    form_row!(
        "history_completed_status",
        HistoryList,
        "history",
        "40-history/10-history-status-completed.json",
        "&status=Completed&archive=0&limit=2",
        history.list(
            &HistoryQuery::new()
                .statuses([input::HistoryJobStatus::Completed])
                .limit(input::list_limit(2)?)
        )
    ),
    form_row!(
        "history_failed_only",
        HistoryList,
        "history",
        "40-history/11-history-failed-only.json",
        "&failed_only=1&archive=0&limit=100",
        history.list(
            &HistoryQuery::new()
                .failed_only()
                .limit(input::list_limit(100)?)
        )
    ),
    form_row!(
        "history_ids",
        HistoryList,
        "history",
        "40-history/12-history-nzo-ids.json",
        "&nzo_ids=21fa4072-b749-4915-ae7e-a5154de04456%2C2156828d-f499-479f-8eb7-ec1d0ac7af55%2CSABnzbd_nzo_doesnotexist&archive=0&limit=4294967295",
        history.list(&HistoryQuery::new().job_ids(input::NonEmpty::new([
            JobId::new("21fa4072-b749-4915-ae7e-a5154de04456")?,
            JobId::new("2156828d-f499-479f-8eb7-ec1d0ac7af55")?,
            JobId::new(UNKNOWN_JOB)?,
        ])?))
    ),
    form_row!(
        "history_post_processing",
        HistoryList,
        "history",
        "40-history/17-history-post-processing.json",
        "&status=Queued%2CRunning%2CCompleted%2CFailed&archive=0&limit=4",
        history.list(
            &HistoryQuery::new()
                .statuses(input::NonEmpty::new([
                    input::HistoryJobStatus::Waiting,
                    input::HistoryJobStatus::Running,
                    input::HistoryJobStatus::Completed,
                    input::HistoryJobStatus::Failed,
                ])?)
                .limit(input::list_limit(4)?)
        )
    ),
    form_row!(
        "history_archive",
        HistoryList,
        "history",
        "40-history/42-history-archive.json",
        "&archive=1&limit=4294967295",
        history.list(&HistoryQuery::new().archive())
    ),
    form_row!(
        "history_unchanged",
        HistoryListIfChanged,
        "history",
        "40-history/13-history-last-update-current.json",
        "&archive=0&limit=4294967295&last_history_update=164",
        history.list_if_changed(&HistoryQuery::new(), 164)
    ),
    form_row!(
        "history_changed",
        HistoryListIfChanged,
        "history",
        "40-history/14-history-last-update-stale.json",
        "&archive=0&limit=1&last_history_update=1",
        history.list_if_changed(&HistoryQuery::new().limit(input::list_limit(1)?), 1)
    ),
    Row {
        name: "version",
        call: Call::Version,
        credential: CredentialKind::ApiKey,
        form: "mode=version&output=json",
        capture: "00-fresh/01-version.json",
        upload: None,
        invoke: |client| {
            Box::pin(async move {
                client
                    .version()
                    .await
                    .map(|result| Value::from(result.version))
            })
        },
    },
    Row {
        name: "auth_api",
        call: Call::CheckCredential,
        credential: CredentialKind::NzbKey,
        form: "mode=auth&output=json&key=held%2Bkey%26suffix",
        capture: "10-gates/03-auth-key-api.json",
        upload: None,
        invoke: credential_reply,
    },
    Row {
        name: "auth_nzb",
        call: Call::CheckCredential,
        credential: CredentialKind::NzbKey,
        form: "mode=auth&output=json&key=held%2Bkey%26suffix",
        capture: "10-gates/04-auth-key-nzb.json",
        upload: None,
        invoke: credential_reply,
    },
    form_row!(
        "empty",
        QueueList,
        "queue",
        "00-fresh/03-queue-empty.json",
        "",
        queue.list(&QueueQuery::default())
    ),
    form_row!(
        "paused",
        QueueList,
        "queue",
        "30-queue/16-queue-paused.json",
        "",
        queue.list(&QueueQuery::new())
    ),
    form_row!(
        "page",
        QueueList,
        "queue",
        "30-queue/20-queue-limit.json",
        "&start=1&limit=2",
        queue.list(&QueueQuery::new().start(1).limit(input::list_limit(2)?))
    ),
    form_row!(
        "search",
        QueueList,
        "queue",
        "30-queue/21-queue-search.json",
        "&search=show",
        queue.list(&QueueQuery::new().search("show"))
    ),
    form_row!(
        "category",
        QueueList,
        "queue",
        "30-queue/22-queue-cat.json",
        "&cat=tv",
        queue.list(&QueueQuery::new().categories([input::CategoryFilter::new("tv")?]))
    ),
    form_row!(
        "priorities",
        QueueList,
        "queue",
        "30-queue/26-queue-priority-filter-list.json",
        "&priority=-1%2C2",
        queue.list(&QueueQuery::new().priorities(input::NonEmpty::new([
            input::Priority::Low,
            input::Priority::Force
        ])?))
    ),
    form_row!(
        "ids",
        QueueList,
        "queue",
        "30-queue/32-queue-nzo-ids.json",
        "&nzo_ids=21e8388e-5fe5-4ab2-b4a9-4197ae7724dc%2C3cea1fcb-146a-46e4-a3db-0a8fa1b03213",
        queue.list(&QueueQuery::new().job_ids(input::NonEmpty::new([
            JobId::new("21e8388e-5fe5-4ab2-b4a9-4197ae7724dc")?,
            JobId::new("3cea1fcb-146a-46e4-a3db-0a8fa1b03213")?,
        ])?))
    ),
    form_row!(
        "integer_priority",
        QueueList,
        "queue",
        "30-queue/43-queue-after-priority-minus-2.json",
        "&nzo_ids=3061944e-0660-481b-8bfe-984569d9b86b",
        queue.list(&QueueQuery::new().job_ids(input::NonEmpty::one(JobId::new(
            "3061944e-0660-481b-8bfe-984569d9b86b"
        )?)))
    ),
    form_row!(
        "downloading",
        QueueList,
        "queue",
        "30-queue/19-queue.json",
        "",
        queue.list(&QueueQuery::new())
    ),
    form_row!(
        "finish_action",
        QueueList,
        "queue",
        "30-queue/82-queue-finishaction.json",
        "&limit=1",
        queue.list(&QueueQuery::new().limit(input::list_limit(1)?))
    ),
    form_row!(
        "speed_limit",
        QueueList,
        "queue",
        "30-queue/86-queue-speedlimit.json",
        "&limit=1",
        queue.list(&QueueQuery::new().limit(input::list_limit(1)?))
    ),
    form_row!(
        "timed_pause",
        QueueList,
        "queue",
        "30-queue/87-queue-timed-pause.json",
        "&limit=1",
        queue.list(&QueueQuery::new().limit(input::list_limit(1)?))
    ),
    form_row!(
        "partway",
        QueueList,
        "queue",
        "35-files/02-queue-partway.json",
        "&nzo_ids=745397fa-4954-4481-aa0e-970db15ed158",
        queue.list(&QueueQuery::new().job_ids(input::NonEmpty::one(JobId::new(
            "745397fa-4954-4481-aa0e-970db15ed158"
        )?)))
    ),
    form_row!(
        "pause_queue",
        QueuePause,
        "pause",
        "30-queue/01-pause.json",
        "",
        queue.pause()
    ),
    form_row!(
        "resume_queue",
        QueueResume,
        "resume",
        "30-queue/18-resume.json",
        "",
        queue.resume()
    ),
    form_row!(
        "set_timed_pause",
        QueuePauseFor,
        "config",
        "60-config/55-set-pause.json",
        "&name=set_pause&value=10",
        queue.pause_for(Duration::from_secs(600).try_into()?)
    ),
    form_row!(
        "set_speed_limit",
        QueueSetSpeedLimit,
        "config",
        "60-config/49-speedlimit-bytes.json",
        "&name=speedlimit&value=204800",
        queue.set_speed_limit(204_800.try_into()?)
    ),
    form_row!(
        "set_speed_limit_percent",
        QueueSetSpeedLimitPercent,
        "config",
        "60-config/45-speedlimit-percent-sign.json",
        "&name=speedlimit&value=50%25",
        queue.set_speed_limit_percent(50.try_into()?)
    ),
    form_row!(
        "clear_speed_limit",
        QueueClearSpeedLimit,
        "config",
        "60-config/51-speedlimit-zero.json",
        "&name=speedlimit&value=0",
        queue.clear_speed_limit()
    ),
    form_row!(
        "sort_by_name",
        QueueSort,
        "queue",
        "30-queue/75-sort-name-desc.json",
        "&name=sort&sort=name&dir=desc",
        queue.sort(QueueSortKey::Name, SortDirection::Descending)
    ),
    form_row!(
        "sort_by_size",
        QueueSort,
        "queue",
        "30-queue/77-sort-size.json",
        "&name=sort&sort=size&dir=asc",
        queue.sort(QueueSortKey::Size, SortDirection::Ascending)
    ),
    form_row!(
        "sort_by_age",
        QueueSort,
        "queue",
        "30-queue/78-sort-avg-age.json",
        "&name=sort&sort=avg_age&dir=asc",
        queue.sort(QueueSortKey::Age, SortDirection::Ascending)
    ),
    form_row!(
        "sort_by_percentage_remaining",
        QueueSort,
        "queue",
        "30-queue/77-sort-size.json",
        "&name=sort&sort=remaining&dir=asc",
        queue.sort(QueueSortKey::PercentageRemaining, SortDirection::Ascending)
    ),
    form_row!(
        "sort_by_remaining_size",
        QueueSort,
        "queue",
        "30-queue/79-sort-remaining-bytes.json",
        "&name=sort&sort=remaining_bytes&dir=asc",
        queue.sort(QueueSortKey::RemainingSize, SortDirection::Ascending)
    ),
    form_row!(
        "finish_action_shut_down_instance",
        QueueSetOnFinishAction,
        "queue",
        "30-queue/81-complete-action.json",
        "&name=change_complete_action&value=shutdown_program",
        queue.set_on_finish_action(input::OnFinishAction::ShutDownInstance)
    ),
    form_row!(
        "finish_action_shut_down_machine",
        QueueSetOnFinishAction,
        "queue",
        "30-queue/81-complete-action.json",
        "&name=change_complete_action&value=shutdown_pc",
        queue.set_on_finish_action(input::OnFinishAction::ShutDownMachine)
    ),
    form_row!(
        "finish_action_hibernate_machine",
        QueueSetOnFinishAction,
        "queue",
        "30-queue/81-complete-action.json",
        "&name=change_complete_action&value=hibernate_pc",
        queue.set_on_finish_action(input::OnFinishAction::HibernateMachine)
    ),
    form_row!(
        "finish_action_standby_machine",
        QueueSetOnFinishAction,
        "queue",
        "30-queue/81-complete-action.json",
        "&name=change_complete_action&value=standby_pc",
        queue.set_on_finish_action(input::OnFinishAction::StandbyMachine)
    ),
    form_row!(
        "clear_finish_action",
        QueueClearOnFinishAction,
        "queue",
        "30-queue/85-complete-action-clear.json",
        "&name=change_complete_action&value=",
        queue.clear_on_finish_action()
    ),
    form_row!(
        "pause_jobs",
        QueuePauseJobs,
        "queue",
        "30-queue/37-queue-pause-jobs.json",
        "&name=pause&value=21e8388e-5fe5-4ab2-b4a9-4197ae7724dc%2C3cea1fcb-146a-46e4-a3db-0a8fa1b03213%2CSABnzbd_nzo_doesnotexist",
        queue.pause_jobs(&input::NonEmpty::new([
            JobId::new("21e8388e-5fe5-4ab2-b4a9-4197ae7724dc")?,
            JobId::new("3cea1fcb-146a-46e4-a3db-0a8fa1b03213")?,
            JobId::new(UNKNOWN_JOB)?
        ])?)
    ),
    form_row!(
        "resume_jobs",
        QueueResumeJobs,
        "queue",
        "30-queue/39-queue-resume-jobs.json",
        "&name=resume&value=21e8388e-5fe5-4ab2-b4a9-4197ae7724dc%2C3cea1fcb-146a-46e4-a3db-0a8fa1b03213",
        queue.resume_jobs(&input::NonEmpty::new([
            JobId::new("21e8388e-5fe5-4ab2-b4a9-4197ae7724dc")?,
            JobId::new("3cea1fcb-146a-46e4-a3db-0a8fa1b03213")?
        ])?)
    ),
    form_row!(
        "resume_unknown_job",
        QueueResumeJobs,
        "queue",
        "20-errors/43-queue-resume-unknown.json",
        "&name=resume&value=SABnzbd_nzo_doesnotexist",
        queue.resume_jobs(&input::NonEmpty::one(JobId::new(UNKNOWN_JOB)?))
    ),
    form_row!(
        "delete_with_files",
        QueueDelete,
        "queue",
        "30-queue/91-delete.json",
        "&name=delete&value=3cea1fcb-146a-46e4-a3db-0a8fa1b03213&del_files=1",
        queue
            .delete(
                &input::NonEmpty::one(JobId::new("3cea1fcb-146a-46e4-a3db-0a8fa1b03213")?),
                &DeleteOptions::new().delete_files()
            )
            .deleted_job_ids
    ),
    form_row!(
        "delete_mixed",
        QueueDelete,
        "queue",
        "30-queue/92-delete-mixed.json",
        "&name=delete&value=8a2c60ee-c893-4beb-9b6b-551263b03c90%2CSABnzbd_nzo_doesnotexist",
        queue
            .delete(
                &input::NonEmpty::new([
                    JobId::new("8a2c60ee-c893-4beb-9b6b-551263b03c90")?,
                    JobId::new(UNKNOWN_JOB)?
                ])?,
                &DeleteOptions::default()
            )
            .deleted_job_ids
    ),
    form_row!(
        "delete_unknown",
        QueueDelete,
        "queue",
        "20-errors/39-queue-delete-unknown.json",
        "&name=delete&value=SABnzbd_nzo_doesnotexist",
        queue
            .delete(
                &input::NonEmpty::one(JobId::new(UNKNOWN_JOB)?),
                &DeleteOptions::new()
            )
            .deleted_job_ids
    ),
    form_row!(
        "purge_search",
        QueueDeleteAll,
        "queue",
        "30-queue/93-purge-search.json",
        "&name=purge&search=golf",
        queue
            .delete_all(&QueueDeleteAll::new().search(input::NonBlank::new("golf")?))
            .deleted_job_ids
    ),
    form_row!(
        "purge",
        QueueDeleteAll,
        "queue",
        "30-queue/95-purge.json",
        "&name=purge",
        queue.delete_all(&QueueDeleteAll::default()).deleted_job_ids
    ),
    form_row!(
        "purge_empty",
        QueueDeleteAll,
        "queue",
        "30-queue/96-purge-empty.json",
        "&name=purge",
        queue.delete_all(&QueueDeleteAll::new()).deleted_job_ids
    ),
    form_row!(
        "job_files",
        QueueFiles,
        "get_files",
        "35-files/01-get-files-partway.json",
        "&value=745397fa-4954-4481-aa0e-970db15ed158",
        queue
            .files(&JobId::new("745397fa-4954-4481-aa0e-970db15ed158")?)
            .job_files
    ),
    form_row!(
        "job_files_unknown",
        QueueFiles,
        "get_files",
        "20-errors/49-get-files-unknown.json",
        "&value=SABnzbd_nzo_doesnotexist",
        queue.files(&JobId::new(UNKNOWN_JOB)?).job_files
    ),
    form_row!(
        "delete_job_files",
        QueueDeleteFiles,
        "queue",
        "30-queue/72-delete-nzf.json",
        "&name=delete_nzf&value=f9838c8a-1f92-4f4f-842e-732ceba7bf34&value2=SABnzbd_nzf_dypa2z05",
        queue
            .delete_files(
                &JobId::new(PACK_JOB)?,
                &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_dypa2z05")?)
            )
            .deleted_job_file_ids
    ),
    form_row!(
        "delete_job_files_mixed",
        QueueDeleteFiles,
        "queue",
        "30-queue/73-delete-nzf-mixed.json",
        "&name=delete_nzf&value=f9838c8a-1f92-4f4f-842e-732ceba7bf34&value2=SABnzbd_nzf_l0ca5y79%2CSABnzbd_nzf_nope",
        queue
            .delete_files(
                &JobId::new(PACK_JOB)?,
                &input::NonEmpty::new([
                    JobFileId::new("SABnzbd_nzf_l0ca5y79")?,
                    JobFileId::new(UNKNOWN_FILE)?
                ])?
            )
            .deleted_job_file_ids
    ),
    form_row!(
        "delete_job_files_unknown",
        QueueDeleteFiles,
        "queue",
        "20-errors/40-queue-delete-nzf-unknown.json",
        "&name=delete_nzf&value=SABnzbd_nzo_doesnotexist&value2=SABnzbd_nzf_nope",
        queue
            .delete_files(
                &JobId::new(UNKNOWN_JOB)?,
                &input::NonEmpty::one(JobFileId::new(UNKNOWN_FILE)?)
            )
            .deleted_job_file_ids
    ),
    form_row!(
        "move_job_files_bottom",
        QueueMoveFiles,
        "move_nzf_bulk",
        "30-queue/67-move-nzf-bulk-bottom.json",
        "&name=bottom&value=f9838c8a-1f92-4f4f-842e-732ceba7bf34&nzf_ids=SABnzbd_nzf_tn3vi0lh",
        queue.move_files(
            &JobId::new(PACK_JOB)?,
            &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_tn3vi0lh")?),
            FileMove::Bottom
        )
    ),
    form_row!(
        "move_job_files_top",
        QueueMoveFiles,
        "move_nzf_bulk",
        "30-queue/68-move-nzf-bulk-top.json",
        "&name=top&value=f9838c8a-1f92-4f4f-842e-732ceba7bf34&nzf_ids=SABnzbd_nzf_f8v_1528%2CSABnzbd_nzf_l0ca5y79",
        queue.move_files(
            &JobId::new(PACK_JOB)?,
            &input::NonEmpty::new([
                JobFileId::new("SABnzbd_nzf_f8v_1528")?,
                JobFileId::new("SABnzbd_nzf_l0ca5y79")?
            ])?,
            FileMove::Top
        )
    ),
    form_row!(
        "move_job_files_down",
        QueueMoveFiles,
        "move_nzf_bulk",
        "30-queue/69-move-nzf-bulk-down.json",
        "&name=down&value=f9838c8a-1f92-4f4f-842e-732ceba7bf34&nzf_ids=SABnzbd_nzf_f8v_1528&size=1",
        queue.move_files(
            &JobId::new(PACK_JOB)?,
            &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_f8v_1528")?),
            FileMove::Down(NonZeroU32::MIN)
        )
    ),
    form_row!(
        "move_job_files_up",
        QueueMoveFiles,
        "move_nzf_bulk",
        "30-queue/70-move-nzf-bulk-up.json",
        "&name=up&value=f9838c8a-1f92-4f4f-842e-732ceba7bf34&nzf_ids=SABnzbd_nzf_f8v_1528&size=1",
        queue.move_files(
            &JobId::new(PACK_JOB)?,
            &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_f8v_1528")?),
            FileMove::Up(NonZeroU32::MIN)
        )
    ),
    form_row!(
        "move_job_files_unknown",
        QueueMoveFiles,
        "move_nzf_bulk",
        "20-errors/50-move-nzf-bulk-unknown.json",
        "&name=top&value=SABnzbd_nzo_doesnotexist&nzf_ids=SABnzbd_nzf_nope",
        queue.move_files(
            &JobId::new(UNKNOWN_JOB)?,
            &input::NonEmpty::one(JobFileId::new(UNKNOWN_FILE)?),
            FileMove::Top
        )
    ),
    form_row!(
        "change_job_priority_low",
        QueueSetPriority,
        "queue",
        "30-queue/50-priority-several.json",
        "&name=priority&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=-1",
        queue
            .set_priority(&JobId::new(CHANGED_JOB)?, input::Priority::Low)
            .position
    ),
    form_row!(
        "change_job_priority_normal",
        QueueSetPriority,
        "queue",
        "30-queue/50-priority-several.json",
        "&name=priority&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=0",
        queue
            .set_priority(&JobId::new(CHANGED_JOB)?, input::Priority::Normal)
            .position
    ),
    form_row!(
        "change_job_priority_high",
        QueueSetPriority,
        "queue",
        "30-queue/40-priority.json",
        "&name=priority&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=1",
        queue
            .set_priority(&JobId::new(CHANGED_JOB)?, input::Priority::High)
            .position
    ),
    form_row!(
        "change_job_priority_force",
        QueueSetPriority,
        "queue",
        "30-queue/40-priority.json",
        "&name=priority&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=2",
        queue
            .set_priority(&JobId::new(CHANGED_JOB)?, input::Priority::Force)
            .position
    ),
    form_row!(
        "stop_job",
        QueueStop,
        "queue",
        "30-queue/89-priority-stop.json",
        "&name=priority&value=d2f0ceca-dfb6-4247-ae12-a837fa6ea7ed&value2=-4",
        queue.stop(&JobId::new("d2f0ceca-dfb6-4247-ae12-a837fa6ea7ed")?)
    ),
    form_row!(
        "move_job_to_top",
        QueueMoveJob,
        "switch",
        "30-queue/57-switch-index.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=0",
        queue.move_job(&JobId::new(CHANGED_JOB)?, 0).position
    ),
    form_row!(
        "move_job_to_index",
        QueueMoveJob,
        "switch",
        "30-queue/56-switch.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=4",
        queue.move_job(&JobId::new(CHANGED_JOB)?, 4).position
    ),
    form_row!(
        "rename_job",
        QueueRename,
        "queue",
        "30-queue/51-rename.json",
        "&name=rename&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=Rig.Renamed",
        queue.rename(
            &JobId::new(CHANGED_JOB)?,
            &input::NonBlank::new("Rig.Renamed")?,
            None
        )
    ),
    form_row!(
        "rename_job_with_password",
        QueueRename,
        "queue",
        "30-queue/52-rename-with-password.json",
        "&name=rename&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=Rig.Renamed.Again&value3=pw-in-value3",
        queue.rename(
            &JobId::new(CHANGED_JOB)?,
            &input::NonBlank::new("Rig.Renamed.Again")?,
            Some("pw-in-value3")
        )
    ),
    form_row!(
        "change_job_category",
        QueueSetCategory,
        "change_cat",
        "30-queue/59-change-cat.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=movies",
        queue.set_category(
            &JobId::new(CHANGED_JOB)?,
            &input::CategoryName::named("movies")?
        )
    ),
    form_row!(
        "change_job_category_to_default",
        QueueSetCategory,
        "change_cat",
        "30-queue/59-change-cat.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=*",
        queue.set_category(&JobId::new(CHANGED_JOB)?, &input::CategoryName::DEFAULT)
    ),
    form_row!(
        "change_job_to_unknown_category",
        QueueSetCategory,
        "change_cat",
        "30-queue/60-change-cat-unknown-category.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=nope",
        queue.set_category(
            &JobId::new(CHANGED_JOB)?,
            &input::CategoryName::named("nope")?
        )
    ),
    form_row!(
        "change_job_script",
        QueueSetScript,
        "change_script",
        "30-queue/62-change-script.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=sleep.sh",
        queue.set_script(
            &JobId::new(CHANGED_JOB)?,
            &input::ScriptChoice::Named(input::ScriptName::new("sleep.sh")?)
        )
    ),
    form_row!(
        "remove_job_script",
        QueueSetScript,
        "change_script",
        "30-queue/62-change-script.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=None",
        queue.set_script(&JobId::new(CHANGED_JOB)?, &input::ScriptChoice::NoScript)
    ),
    form_row!(
        "change_job_post_processing_to_download_only",
        QueueSetPostProcessingLevel,
        "change_opts",
        "30-queue/64-change-opts.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=0",
        queue.set_post_processing_level(
            &JobId::new(CHANGED_JOB)?,
            input::PostProcessingLevel::DownloadOnly
        )
    ),
    form_row!(
        "change_job_post_processing_to_repair",
        QueueSetPostProcessingLevel,
        "change_opts",
        "30-queue/64-change-opts.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=1",
        queue.set_post_processing_level(
            &JobId::new(CHANGED_JOB)?,
            input::PostProcessingLevel::Repair
        )
    ),
    form_row!(
        "change_job_post_processing_to_unpack",
        QueueSetPostProcessingLevel,
        "change_opts",
        "30-queue/64-change-opts.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=2",
        queue.set_post_processing_level(
            &JobId::new(CHANGED_JOB)?,
            input::PostProcessingLevel::Unpack
        )
    ),
    form_row!(
        "change_job_post_processing_to_delete",
        QueueSetPostProcessingLevel,
        "change_opts",
        "30-queue/64-change-opts.json",
        "&value=3061944e-0660-481b-8bfe-984569d9b86b&value2=3",
        queue.set_post_processing_level(
            &JobId::new(CHANGED_JOB)?,
            input::PostProcessingLevel::Delete
        )
    ),
];

// A binary probe catches accidental text conversion or trimming. The live suite
// sends the actual NZBs and archive.
const UPLOAD_BYTES: &[u8] = b"\x00\xff\r\n";

#[derive(Debug)]
struct UploadBody {
    mode: &'static str,
    file_name: &'static str,
    fields: &'static [(&'static str, &'static str)],
}

impl UploadBody {
    fn expected(&self) -> RequestBody {
        RequestBody::upload(self.mode, KEY, self.fields, self.file_name, UPLOAD_BYTES)
    }
}

macro_rules! upload_row {
    ($name:literal, $capture:literal, $file:literal, $credential:ident, $fields:expr, $options:expr) => {
        Row {
            name: $name,
            call: Call::QueueAddUpload,
            credential: CredentialKind::$credential,
            form: "",
            capture: $capture,
            upload: Some(UploadBody {
                mode: "addfile",
                file_name: $file,
                fields: $fields,
            }),
            invoke: |client| {
                Box::pin(async move {
                    let upload = NzbUpload::new($file, UPLOAD_BYTES)?;
                    Ok(serde_json::json!(
                        client.queue().add_upload(&upload, &$options).await?.job_ids
                    ))
                })
            },
        }
    };
}

const ADD_ROWS: &[Row] = &[
    upload_row!(
        "add_upload",
        "30-queue/02-addfile.json",
        "slow-alpha.nzb",
        ApiKey,
        &[],
        AddOptions::new()
    ),
    upload_row!(
        "add_upload_options",
        "30-queue/03-addfile-options.json",
        "slow-bravo.nzb",
        ApiKey,
        &[
            ("nzbname", "Rig.Show.S01E02.1080p.WEB-RIG"),
            ("cat", "tv"),
            ("script", "ok.sh"),
            ("priority", "1"),
            ("pp", "3")
        ],
        AddOptions::new()
            .name("Rig.Show.S01E02.1080p.WEB-RIG")
            .category(input::CategoryName::named("tv")?)
            .script(input::ScriptChoice::Named(input::ScriptName::new("ok.sh")?))
            .priority(input::Priority::High)
            .post_processing_level(input::PostProcessingLevel::Delete)
    ),
    upload_row!(
        "add_upload_embedded_password",
        "30-queue/04-addfile-password.json",
        "slow-charlie.nzb",
        ApiKey,
        &[("nzbname", "Rig.Secret{{hunter2}}")],
        AddOptions::new().name("Rig.Secret{{hunter2}}")
    ),
    upload_row!(
        "add_upload_paused",
        "30-queue/05-addfile-paused.json",
        "slow-delta.nzb",
        ApiKey,
        &[("nzbname", "Rig.Added.Paused"), ("priority", "-2")],
        AddOptions::new().name("Rig.Added.Paused").paused()
    ),
    upload_row!(
        "add_upload_force",
        "30-queue/06-addfile-force.json",
        "slow-hotel.nzb",
        ApiKey,
        &[("nzbname", "Rig.Forced"), ("priority", "2")],
        AddOptions::new()
            .name("Rig.Forced")
            .priority(input::Priority::Force)
    ),
    upload_row!(
        "add_upload_nzb_key",
        "30-queue/07-addfile-nzb-key.json",
        "slow-echo.nzb",
        NzbKey,
        &[],
        AddOptions::new()
    ),
    upload_row!(
        "add_upload_archive",
        "30-queue/08-addfile-zip.json",
        "bundle.zip",
        ApiKey,
        &[],
        AddOptions::new()
    ),
    upload_row!(
        "add_upload_duplicate",
        "30-queue/13-addfile-duplicate.json",
        "slow-alpha.nzb",
        ApiKey,
        &[],
        AddOptions::new()
    ),
    upload_row!(
        "add_upload_too_large",
        "30-queue/14-addfile-too-large.json",
        "slow-echo.nzb",
        ApiKey,
        &[("nzbname", "Rig.Too.Large")],
        AddOptions::new().name("Rig.Too.Large")
    ),
    upload_row!(
        "add_upload_propagating",
        "30-queue/15-addfile-propagating.json",
        "fresh.nzb",
        ApiKey,
        &[("nzbname", "Rig.Fresh")],
        AddOptions::new().name("Rig.Fresh")
    ),
    upload_row!(
        "add_upload_other_extension",
        "20-errors/78-addfile-wrong-extension.json",
        "small.txt",
        ApiKey,
        &[],
        AddOptions::new()
    ),
    form_row!(NzbKey;
        "add_path",
        QueueAddPath,
        "addlocalfile",
        "30-queue/09-addlocalfile.json",
        "&nzbname=Rig.Pack&cat=movies&name=%2Fnzb%2Fpack-slow.nzb",
        queue.add_path(
            &input::NonBlank::new("/nzb/pack-slow.nzb")?,
            &AddOptions::new()
                .category(input::CategoryName::named("movies")?)
                .name("Rig.Pack")
        ).job_ids
    ),
    form_row!(NzbKey;
        "add_url",
        QueueAddUrl,
        "addurl",
        "30-queue/10-addurl.json",
        "&nzbname=Rig.From.Url&name=http%3A%2F%2Ffakenews%3A8000%2Fnzb%2Fslow-foxtrot.nzb",
        queue.add_url(
            &input::NzbUrl::new("http://fakenews:8000/nzb/slow-foxtrot.nzb")?,
            &AddOptions::new().name("Rig.From.Url")
        ).job_ids
    ),
    form_row!(NzbKey;
        "add_url_slow",
        QueueAddUrl,
        "addurl",
        "30-queue/12-addurl-slow.json",
        "&name=http%3A%2F%2Ffakenews%3A8000%2Fslow%2F600%2Fslow-golf.nzb%3Fapikey%3Drig-indexer-secret",
        queue.add_url(
            &input::NzbUrl::new(
                "http://fakenews:8000/slow/600/slow-golf.nzb?apikey=rig-indexer-secret"
            )?,
            &AddOptions::new()
        ).job_ids
    ),
    form_row!(NzbKey;
        "add_url_password_no_script",
        QueueAddUrl,
        "addurl",
        "30-queue/10-addurl.json",
        "&password=pass%2Bword%26&script=None&name=https%3A%2F%2Fhost%2Fjob.nzb",
        queue.add_url(
            &input::NzbUrl::new("https://host/job.nzb")?,
            &AddOptions::new()
                .password("pass+word&")
                .script(input::ScriptChoice::NoScript)
        ).job_ids
    ),
    form_row!(NzbKey;
        "add_url_low_download_only",
        QueueAddUrl,
        "addurl",
        "30-queue/10-addurl.json",
        "&cat=*&priority=-1&pp=0&name=https%3A%2F%2Fhost%2Fjob.nzb",
        queue.add_url(
            &input::NzbUrl::new("https://host/job.nzb")?,
            &AddOptions::new()
                .category(input::CategoryName::DEFAULT)
                .priority(input::Priority::Low)
                .post_processing_level(input::PostProcessingLevel::DownloadOnly)
        ).job_ids
    ),
    form_row!(NzbKey;
        "add_url_normal_repair",
        QueueAddUrl,
        "addurl",
        "30-queue/10-addurl.json",
        "&priority=0&pp=1&name=https%3A%2F%2Fhost%2Fjob.nzb",
        queue.add_url(
            &input::NzbUrl::new("https://host/job.nzb")?,
            &AddOptions::new()
                .priority(input::Priority::Normal)
                .post_processing_level(input::PostProcessingLevel::Repair)
        ).job_ids
    ),
    form_row!(NzbKey;
        "add_url_unpack",
        QueueAddUrl,
        "addurl",
        "30-queue/10-addurl.json",
        "&pp=2&name=https%3A%2F%2Fhost%2Fjob.nzb",
        queue.add_url(
            &input::NzbUrl::new("https://host/job.nzb")?,
            &AddOptions::new().post_processing_level(input::PostProcessingLevel::Unpack)
        ).job_ids
    ),
];

async fn default_category_delete_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let captured = capture("65-config-resets/13-del-config-category-star.json")?;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(captured))
        .expect(0)
        .mount(&server)
        .await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    assert!(
        matches!(async { client.instance_config().delete_category(&input::ConfigEntryName::new("*")?.try_into()?).await }.await, Err(Error::InvalidInput(e)) if e.message() == "the default category cannot be deleted")
    );
    assert!(
        server
            .received_requests()
            .await
            .is_some_and(|rows| rows.is_empty())
    );
    Ok(())
}

async fn check_request_row(row: &'static Row) -> Result<(), String> {
    let server = MockServer::start().await;
    let uri = server.uri();
    let request = Mock::given(method("POST"))
        .and(path("/prefix/api"))
        .and(header("accept-encoding", "gzip"));
    let (request, expected_body) = match &row.upload {
        Some(upload) => (
            request.and(upload.expected()),
            format!("multipart upload {upload:?}"),
        ),
        None => (
            request
                .and(body_bytes(row.form))
                .and(header("content-type", "application/x-www-form-urlencoded")),
            format!("form {}", row.form),
        ),
    };
    let bytes = if row.capture.starts_with("hand-written/") {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(row.capture),
        )
    } else {
        capture(row.capture)
    };
    let bytes = bytes.map_err(|error| format!("read reply {}: {error}", row.capture))?;
    let response = ResponseTemplate::new(200).set_body_bytes(bytes);
    let response = if row.call == Call::InstanceLog {
        // The capture stores the text compressed. Serve it with its encoding.
        response
            .insert_header("content-encoding", "gzip")
            .insert_header("content-type", "text/html; charset=utf-8")
    } else {
        response
    };
    request
        .and(header(
            "user-agent",
            concat!("test/1 sabnzbd-rs/", env!("CARGO_PKG_VERSION")),
        ))
        .respond_with(response)
        .named(expected_body)
        .expect(1)
        .mount(&server)
        .await;
    let credential = match row.credential {
        CredentialKind::ApiKey => Credential::api_key(KEY),
        CredentialKind::NzbKey => Credential::nzb_key(KEY),
        other => return Err(format!("unhandled test credential {other:?}")),
    };
    let client = SabnzbdClient::builder(format!("{uri}/prefix/api/"), credential)
        .user_agent_product("test/1")
        .build()
        .map_err(|error| format!("build client: {error}"))?;
    let decoded = (row.invoke)(&client).await;
    // Report an unmatched request before the client's resulting HTTP error.
    server.verify().await;
    let decoded = decoded.map_err(|error| format!("invoke client: {error}"))?;
    let requests = server
        .received_requests()
        .await
        .ok_or("mock server did not record requests")?;
    let [received] = requests.as_slice() else {
        return Err(format!("expected one request, got {}", requests.len()));
    };
    assert_eq!(received.url.query(), None);
    assert_no_held_key(received.url.as_str());
    insta::assert_json_snapshot!(row.name, decoded);
    Ok(())
}

#[tokio::test]
async fn request_table() {
    let mut failures = Vec::new();
    if let Err(error) =
        tokio::spawn(async { default_category_delete_is_refused().await.unwrap() }).await
    {
        failures.push(format!("default_category_delete_is_refused: {error}"));
    }
    for call in Call::ALL {
        if !ROWS.iter().chain(ADD_ROWS).any(|row| row.call == *call) {
            failures.push(format!("missing row for {call}"));
        }
    }
    for row in ROWS.iter().chain(ADD_ROWS) {
        // Await each task in order so a row panic becomes a failure for that row.
        let reason = match tokio::spawn(check_request_row(row)).await {
            Ok(Ok(())) => continue,
            Ok(Err(reason)) => reason,
            Err(error) => error.to_string(),
        };
        failures.push(format!("{} ({:?}): {reason}", row.name, row.call));
    }

    assert!(
        failures.is_empty(),
        "request table had {} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn config_object_call_facts() {
    for (call, label) in [
        (Call::InstanceConfigSaveServer, "set_config"),
        (Call::InstanceConfigSaveCategory, "set_config"),
        (Call::InstanceConfigSaveRssFeed, "set_config"),
        (Call::InstanceConfigSaveSorter, "set_config"),
        (Call::InstanceConfigDeleteServer, "del_config"),
        (Call::InstanceConfigDeleteCategory, "del_config"),
        (Call::InstanceConfigDeleteRssFeed, "del_config"),
        (Call::InstanceConfigDeleteSorter, "del_config"),
    ] {
        assert_eq!(call.label(), label);
        assert!(call.is_dangerous());
        assert!(!call.is_read());
        assert!(!call.allows_nzb_key());
    }
}

#[test]
fn instance_call_facts() {
    for (call, label, read, dangerous) in [
        (Call::InstanceConfigGet, "get_config", true, false),
        (Call::InstanceConfigSet, "set_config", false, true),
        (
            Call::InstanceConfigResetToDefault,
            "set_config_default",
            false,
            true,
        ),
        (
            Call::InstanceConfigRegenerateApiKey,
            "config/set_apikey",
            false,
            true,
        ),
        (
            Call::InstanceConfigRegenerateNzbKey,
            "config/set_nzbkey",
            false,
            true,
        ),
        (
            Call::InstanceConfigRegenerateCertificates,
            "config/regenerate_certs",
            false,
            true,
        ),
        (
            Call::InstanceConfigCreateBackup,
            "config/create_backup",
            false,
            false,
        ),
        (
            Call::InstanceConfigDeleteLogs,
            "config/purge_log_files",
            false,
            false,
        ),
        (Call::InstanceStatus, "status", true, false),
        (Call::InstanceTestPerformance, "status", false, false),
        (Call::InstanceWarnings, "warnings", true, false),
        (Call::InstanceClearWarnings, "warnings/clear", false, false),
        (Call::InstanceLog, "showlog", true, false),
        (Call::InstanceCategories, "get_cats", true, false),
        (Call::InstanceScripts, "get_scripts", true, false),
        (Call::InstanceTranslate, "translate", true, false),
        (Call::InstancePausePostProcessing, "pause_pp", false, false),
        (
            Call::InstanceResumePostProcessing,
            "resume_pp",
            false,
            false,
        ),
        (Call::InstanceReadRssFeeds, "rss_now", false, false),
        (Call::InstanceScanWatchedFolder, "watched_now", false, false),
        (Call::InstanceResetQuota, "reset_quota", false, false),
        (Call::InstanceShutDown, "shutdown", false, true),
        (Call::InstanceRestart, "restart", false, true),
        (
            Call::InstanceRestartAndRepairQueue,
            "restart_repair",
            false,
            true,
        ),
    ] {
        assert_eq!(call.label(), label);
        assert_eq!(call.is_read(), read);
        assert_eq!(call.is_dangerous(), dangerous);
        assert!(!call.allows_nzb_key());
    }
}

#[test]
fn history_read_call_facts() {
    for call in [Call::HistoryList, Call::HistoryListIfChanged] {
        assert_eq!(call.label(), "history");
        assert!(call.is_read());
        assert!(!call.is_dangerous());
        assert!(!call.allows_nzb_key());
    }
}

#[test]
fn history_write_call_facts() {
    for (call, label, dangerous) in [
        (Call::HistoryDelete, "history/delete", true),
        (Call::HistoryDeleteAll, "history/delete", true),
        (Call::HistoryArchive, "history/delete", true),
        (Call::HistoryArchiveAll, "history/delete", true),
        (
            Call::HistoryMarkCompleted,
            "history/mark_as_completed",
            true,
        ),
        (Call::HistoryRetry, "retry", false),
        (Call::HistoryRetryAll, "retry_all", false),
        (Call::HistoryAbortPostProcessing, "cancel_pp", false),
    ] {
        assert_eq!(call.label(), label);
        assert!(!call.is_read());
        assert_eq!(call.is_dangerous(), dangerous);
        assert!(!call.allows_nzb_key());
    }
}

#[test]
fn call_catalog_counts() {
    let calls = Call::ALL;
    let unique: std::collections::HashSet<_> = calls.iter().copied().collect();
    assert_eq!(calls.len(), 79);
    assert_eq!(unique.len(), calls.len());
    assert_eq!(calls.iter().filter(|call| call.is_read()).count(), 15);
    assert_eq!(calls.iter().filter(|call| call.is_dangerous()).count(), 27);
    assert_eq!(calls.iter().filter(|call| call.allows_nzb_key()).count(), 5);
}

// The order is written out by hand so that a reordered or dropped call fails.
const EXPECTED_CALL_ORDER: [Call; 79] = [
    Call::Version,
    Call::CheckCredential,
    Call::QueueList,
    Call::QueueAddUrl,
    Call::QueueAddUpload,
    Call::QueueAddPath,
    Call::QueuePause,
    Call::QueueResume,
    Call::QueuePauseFor,
    Call::QueueSetSpeedLimit,
    Call::QueueSetSpeedLimitPercent,
    Call::QueueClearSpeedLimit,
    Call::QueueSort,
    Call::QueueSetOnFinishAction,
    Call::QueueClearOnFinishAction,
    Call::QueuePauseJobs,
    Call::QueueResumeJobs,
    Call::QueueSetPriority,
    Call::QueueStop,
    Call::QueueMoveJob,
    Call::QueueRename,
    Call::QueueSetCategory,
    Call::QueueSetScript,
    Call::QueueSetPostProcessingLevel,
    Call::QueueDelete,
    Call::QueueDeleteAll,
    Call::QueueFiles,
    Call::QueueDeleteFiles,
    Call::QueueMoveFiles,
    Call::HistoryList,
    Call::HistoryListIfChanged,
    Call::HistoryDelete,
    Call::HistoryDeleteAll,
    Call::HistoryArchive,
    Call::HistoryArchiveAll,
    Call::HistoryMarkCompleted,
    Call::HistoryRetry,
    Call::HistoryRetryAll,
    Call::HistoryAbortPostProcessing,
    Call::InstanceStatus,
    Call::InstanceTestPerformance,
    Call::InstanceWarnings,
    Call::InstanceClearWarnings,
    Call::InstanceLog,
    Call::InstanceCategories,
    Call::InstanceScripts,
    Call::InstanceTranslate,
    Call::InstancePausePostProcessing,
    Call::InstanceResumePostProcessing,
    Call::InstanceReadRssFeeds,
    Call::InstanceScanWatchedFolder,
    Call::InstanceResetQuota,
    Call::InstanceShutDown,
    Call::InstanceRestart,
    Call::InstanceRestartAndRepairQueue,
    Call::InstanceConfigGet,
    Call::InstanceConfigSet,
    Call::InstanceConfigSaveServer,
    Call::InstanceConfigSaveCategory,
    Call::InstanceConfigSaveRssFeed,
    Call::InstanceConfigSaveSorter,
    Call::InstanceConfigDeleteServer,
    Call::InstanceConfigDeleteCategory,
    Call::InstanceConfigDeleteRssFeed,
    Call::InstanceConfigDeleteSorter,
    Call::InstanceConfigResetToDefault,
    Call::InstanceConfigRegenerateApiKey,
    Call::InstanceConfigRegenerateNzbKey,
    Call::InstanceConfigRegenerateCertificates,
    Call::InstanceConfigCreateBackup,
    Call::InstanceConfigDeleteLogs,
    Call::ServersStatistics,
    Call::ServersTest,
    Call::ServersUnblock,
    Call::ServersDisconnect,
    Call::OrphanedJobsDelete,
    Call::OrphanedJobsDeleteAll,
    Call::OrphanedJobsRetry,
    Call::OrphanedJobsRetryAll,
];

#[test]
fn call_catalog_iteration_order() {
    assert_eq!(Call::ALL, EXPECTED_CALL_ORDER.as_slice());
}

#[test]
fn call_facts_and_credential_access() {
    fn client_contract<T: Send + Sync + Clone>() {}
    fn error_contract<T: std::error::Error + Send + Sync + 'static>() {}
    client_contract::<SabnzbdClient>();
    error_contract::<Error>();
    for (call, label) in [(Call::Version, "version"), (Call::CheckCredential, "auth")] {
        assert!(call.is_read());
        assert!(!call.is_dangerous());
        assert!(call.allows_nzb_key());
        assert_eq!(call.label(), label);
        assert!(Call::ALL.contains(&call));
    }
    for (credential, kind) in [
        (Credential::api_key(KEY), CredentialKind::ApiKey),
        (Credential::nzb_key(KEY), CredentialKind::NzbKey),
    ] {
        assert_eq!(credential.kind(), kind);
        assert_eq!(credential.expose(), KEY);
        assert!(format!("{credential:?}").contains("********"));
        assert!(!format!("{credential:?}").contains(KEY));
    }
}

#[test]
fn queue_add_call_facts() {
    for (call, label) in [
        (Call::QueueAddUrl, "addurl"),
        (Call::QueueAddUpload, "addfile"),
        (Call::QueueAddPath, "addlocalfile"),
    ] {
        assert_eq!(call.label(), label);
        assert!(!call.is_read());
        assert!(!call.is_dangerous());
        assert!(call.allows_nzb_key());
    }
}

#[test]
fn queue_control_call_facts() {
    for (call, label) in [
        (Call::QueuePause, "pause"),
        (Call::QueueResume, "resume"),
        (Call::QueuePauseFor, "config/set_pause"),
        (Call::QueueSetSpeedLimit, "config/speedlimit"),
        (Call::QueueSetSpeedLimitPercent, "config/speedlimit"),
        (Call::QueueClearSpeedLimit, "config/speedlimit"),
        (Call::QueueSort, "queue/sort"),
        (Call::QueueSetOnFinishAction, "queue/change_complete_action"),
        (
            Call::QueueClearOnFinishAction,
            "queue/change_complete_action",
        ),
        (Call::QueuePauseJobs, "queue/pause"),
        (Call::QueueResumeJobs, "queue/resume"),
    ] {
        assert_eq!(call.label(), label);
        assert!(!call.is_read());
        assert_eq!(call.is_dangerous(), call == Call::QueueSetOnFinishAction);
        assert!(!call.allows_nzb_key());
    }
}

#[test]
fn queue_job_change_call_facts() {
    for (call, label) in [
        (Call::QueueSetPriority, "queue/priority"),
        (Call::QueueStop, "queue/priority"),
        (Call::QueueMoveJob, "switch"),
        (Call::QueueRename, "queue/rename"),
        (Call::QueueSetCategory, "change_cat"),
        (Call::QueueSetScript, "change_script"),
        (Call::QueueSetPostProcessingLevel, "change_opts"),
    ] {
        assert_eq!(call.label(), label);
        assert!(!call.is_read());
        assert!(!call.is_dangerous());
        assert!(!call.allows_nzb_key());
    }
}

#[test]
fn queue_deletion_and_file_call_facts() {
    for (call, label, read, dangerous) in [
        (Call::QueueDelete, "queue/delete", false, true),
        (Call::QueueDeleteAll, "queue/purge", false, true),
        (Call::QueueFiles, "get_files", true, false),
        (Call::QueueDeleteFiles, "queue/delete_nzf", false, true),
        (Call::QueueMoveFiles, "move_nzf_bulk", false, false),
    ] {
        assert_eq!(call.label(), label);
        assert_eq!(call.is_read(), read);
        assert_eq!(call.is_dangerous(), dangerous);
        assert!(!call.allows_nzb_key());
    }
}

#[test]
fn builder_refuses_invalid_addresses_and_blank_keys() {
    for url in [
        "not a url",
        "ftp://host",
        "http://",
        "https://host/?",
        "http://host/#",
        "http://held-key@host",
        "http://:held-key@host",
        "http://@host",
    ] {
        let Err(Error::LocalConfig(error @ LocalConfigError::InvalidBaseUrl { .. })) =
            SabnzbdClient::builder(url, Credential::api_key(KEY)).build()
        else {
            panic!("accepted or misclassified an invalid base URL");
        };
        assert!(!error.to_string().contains("held-key"));
    }
    for key in ["", " \n\t"] {
        assert!(matches!(
            SabnzbdClient::builder("http://localhost", Credential::nzb_key(key)).build(),
            Err(Error::LocalConfig(LocalConfigError::EmptyKey { .. }))
        ));
    }
}

#[test]
fn builder_refuses_zero_timeouts() {
    let new_builder = || SabnzbdClient::builder("http://localhost", Credential::api_key(KEY));
    for (name, builder) in [
        (
            "request_timeout",
            new_builder().request_timeout(Duration::ZERO),
        ),
        (
            "connect_timeout",
            new_builder().connect_timeout(Duration::ZERO),
        ),
    ] {
        let Err(error) = builder.build() else {
            panic!("builder accepted zero for {name}");
        };
        assert!(
            matches!(&error, Error::LocalConfig(LocalConfigError::InvalidValue { setting, layer: "builder", .. }) if setting == name),
            "{error:?}"
        );
    }
}

#[test]
fn builder_accepts_positive_subsecond_timeouts() {
    let timeout = Duration::from_millis(500);
    SabnzbdClient::builder("http://localhost", Credential::api_key(KEY))
        .request_timeout(timeout)
        .connect_timeout(timeout)
        .build()
        .unwrap();
}

#[test]
fn server_and_orphan_call_facts() {
    for (call, label, read, dangerous) in [
        (Call::ServersStatistics, "server_stats", true, false),
        (Call::ServersTest, "config/test_server", true, false),
        (Call::ServersUnblock, "status/unblock_server", false, false),
        (Call::ServersDisconnect, "disconnect", false, false),
        (
            Call::OrphanedJobsDelete,
            "status/delete_orphan",
            false,
            true,
        ),
        (
            Call::OrphanedJobsDeleteAll,
            "status/delete_all_orphan",
            false,
            true,
        ),
        (Call::OrphanedJobsRetry, "status/add_orphan", false, false),
        (
            Call::OrphanedJobsRetryAll,
            "status/add_all_orphan",
            false,
            false,
        ),
    ] {
        assert_eq!(call.label(), label);
        assert_eq!(call.is_read(), read);
        assert_eq!(call.is_dangerous(), dangerous);
        assert!(!call.allows_nzb_key());
    }
}

#[tokio::test]
async fn one_upload_can_be_sent_twice() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let upload_body = UploadBody {
        mode: "addfile",
        file_name: "small.nzb",
        fields: &[("cat", "tv")],
    };
    let captured = capture("30-queue/02-addfile.json")?;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(upload_body.expected())
        .respond_with(ResponseTemplate::new(200).set_body_bytes(captured))
        .expect(2)
        .mount(&server)
        .await;

    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    let upload = NzbUpload::new("small.nzb", UPLOAD_BYTES)?;
    let options = AddOptions::new().category(input::CategoryName::named("tv")?);
    let queue = client.queue();
    queue.add_upload(&upload, &options).await?;
    queue.add_upload(&upload, &options).await?;

    // UploadBody matches the same complete body for both requests after
    // accounting for the independently generated multipart boundaries.
    server.verify().await;
    Ok(())
}

#[tokio::test]
async fn single_list_entry_with_a_comma_preserves_its_form_value()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_bytes("mode=set_config&output=json&apikey=held%2Bkey%26suffix&section=misc&keyword=unwanted_extensions&value=exe%2C+com"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(capture("60-config/22-set-config-list.json")?))
        .expect(1)
        .mount(&server)
        .await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    let change = sabnzbd_core::WritableSetting::new(Section::Misc, "unwanted_extensions")?
        .change(vec!["exe, com"])?;
    client.instance_config().set(change).await?;
    Ok(())
}
