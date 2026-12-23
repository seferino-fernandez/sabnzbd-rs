//! Offline replies from an instance using the `SABnzbd` 5.1.3 Simplified Chinese catalog.
//!
//! Core matches five HTTP 200 errors. In `sabnzbd/api.py`, `_api_set_config`
//! returns the literal constants for `Configuration locked` and `Config item does not exist`,
//! `_api_retry` for `item does not exist`, `_api_addlocalfile` for `file does not exist`,
//! and `_api_undefined` for `not implemented`. `report` copies the constant to `error`.
//! The four HTTP 403 bodies also come from constants in `sabnzbd/interface.py`.
//! `secured_expose.internal_wrap` returns `_MSG_ACCESS_DENIED` or `_MSG_ACCESS_DENIED_HOSTNAME`,
//! and `check_apikey` returns `_MSG_APIKEY_REQUIRED` or `_MSG_APIKEY_INCORRECT`.
//! The latter function translates the separately logged diagnostic.

use sabnzbd_core::{
    Credential, Error, HistoryJobStatus, HistoryQuery, InstanceConfigQuery, Priority,
    QueueJobStatus, QueueQuery, QueueStatus, SabnzbdClient, Section, ServerTest, SettingValue,
    StatusOptions, WarningLevel,
};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

async fn reply(body: &'static str) -> Result<(MockServer, SabnzbdClient), Error> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .expect(1)
        .mount(&server)
        .await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key("test-key")).build()?;
    Ok((server, client))
}

/// At 5.1.3 `sabnzbd/nzb/object.py::NzbObject.labels` translates all eight label
/// templates (`DUPLICATE`, `ALTERNATIVE`, `ENCRYPTED`, `TOO LARGE`, `INCOMPLETE`,
/// `UNWANTED`, `WAIT %s sec` and `PROPAGATING %s min`). `sabnzbd/urlgrabber.py::add_url`
/// translates the placeholder job name. `sabnzbd/api.py::build_queue` returns these
/// alongside raw `Status` and `INTERFACE_PRIORITIES` values from `sabnzbd/constants.py`.
/// The `TT` entries in `sabnzbd/skintext.py::SKIN_TEXT` mark template strings:
/// `sabnzbd/lang.py::set_language` makes `TT` an identity function, and
/// `sabnzbd/api.py::Ttemplate` translates those strings for the UI.
#[tokio::test]
async fn non_english_queue_preserves_labels_and_fetch_name() {
    let (_server, client) = reply(include_str!("hand-written/queue-zh-CN.json"))
        .await
        .unwrap();
    let queue = client.queue().list(&QueueQuery::default()).await.unwrap();
    let [paused, delayed, fetching] = queue.jobs.as_slice() else {
        panic!("expected three queue jobs");
    };
    assert_eq!(queue.status, QueueStatus::Idle);
    assert_eq!(paused.status, QueueJobStatus::Paused);
    assert_eq!(
        paused.labels,
        ["*重复*", "*加密*", "*太大*", "*不完整*", "不需要"]
    );
    assert_eq!(delayed.priority, Priority::High);
    assert_eq!(delayed.status, QueueJobStatus::Propagating);
    assert_eq!(delayed.labels, ["备选", "传播延迟生效，等待 2 分钟"]);
    assert_eq!(
        fetching.name,
        "正在尝试从 https://news.example/job 装取 NZB"
    );
    assert_eq!(fetching.labels, ["*等待* 9 秒"]);
}

/// At 5.1.3 `sabnzbd/postproc.py::process_job` writes translated action lines,
/// stage actions, failure messages and fallback script last lines.
/// `sabnzbd/api.py::add_active_history` exposes the current action and stage log.
/// `sabnzbd/database.py::build_history_info` stores the original NZB filename
/// (including the translated fetch placeholder when `urlgrabber.add_url` sends a
/// duplicate straight to history), final name, failure message, stages and script line.
/// `sabnzbd/nzb/object.py::NzbObject.handle_duplicate_action` supplies the translated failure reason.
/// Stage names and history status come from `sabnzbd/constants.py::STAGES` and `Status`.
#[tokio::test]
async fn non_english_history_preserves_progress_and_failure_text() {
    let (_server, client) = reply(include_str!("hand-written/history-zh-CN.json"))
        .await
        .unwrap();
    let history = client
        .history()
        .list(&HistoryQuery::default())
        .await
        .unwrap();
    let [active, failed] = history.jobs.as_slice() else {
        panic!("expected an active job and a failed job");
    };
    assert_eq!(active.status, HistoryJobStatus::Running);
    assert_eq!(
        active.action_line.as_deref(),
        Some("正在执行脚本: finish.sh")
    );
    let [stage] = active.stage_log.as_slice() else {
        panic!("expected a single script stage");
    };
    assert_eq!(stage.stage, "Script");
    assert_eq!(stage.lines, ["正在执行用户脚本 finish.sh"]);
    assert_eq!(failed.status, HistoryJobStatus::Failed);
    assert_eq!(
        failed.nzb_name,
        "正在尝试从 https://news.example/job 装取 NZB"
    );
    assert_eq!(failed.failure_message.as_deref(), Some("重复的 NZB 文件"));
    assert_eq!(failed.script_last_line.as_deref(), Some("脚本退出代码为 1"));
}

/// At 5.1.3 `sabnzbd/api.py::build_header` reads the configured language and
/// `lang.is_rtl`; uptime and file/job ages use `sabnzbd/misc.py::calc_age` with
/// its fixed unit suffixes. `build_status` returns logged warning text and server
/// warning/error text, including its translated address-resolution warning and
/// the error from `sabnzbd/downloader.py::Downloader.maybe_block_server`.
#[tokio::test]
async fn non_english_status_preserves_locale_and_server_diagnostics() {
    let (_server, client) = reply(include_str!("hand-written/status-zh-CN.json"))
        .await
        .unwrap();
    let status = client
        .instance()
        .status(&StatusOptions::new().skip_dashboard())
        .await
        .unwrap();
    assert_eq!(status.language, "zh_CN");
    assert!(!status.right_to_left);
    assert_eq!(status.uptime.as_secs(), 360);
    assert_eq!(status.warnings[0].text, "没有活动的服务器！");
    let server = &status.servers[0];
    assert_eq!(server.warning.as_deref(), Some("正在解析地址"));
    assert_eq!(
        server.error.as_deref(),
        Some("无法连接到服务器 news.example [服务器名无法解析]")
    );
}

/// At 5.1.3 `sabnzbd/downloader.py::Downloader.run` logs the translated warning.
/// `SABnzbd.py::GUIHandler.emit` keeps its text and Python level name for
/// `sabnzbd/api.py::_api_warnings`.
#[tokio::test]
async fn non_english_warning_preserves_text_and_level() {
    let (_server, client) = reply(include_str!("hand-written/warnings-zh-CN.json"))
        .await
        .unwrap();
    let warnings = client.instance().warnings().await.unwrap().warnings;
    assert_eq!(warnings[0].level, WarningLevel::Warning);
    assert_eq!(warnings[0].text, "没有活动的服务器！");
}

/// At 5.1.3 `sabnzbd/api.py::_api_showlog` streams localized messages in the file log.
/// The hand-written line uses `po/main/zh_CN.po`, msgid `There are no active servers!`,
/// from `sabnzbd/downloader.py::Downloader.run`.
#[tokio::test]
async fn non_english_log_preserves_the_logged_message() {
    let (_server, client) = reply(include_str!("hand-written/log-zh-CN.txt"))
        .await
        .unwrap();
    let log = client.instance().log().await.unwrap().log;
    assert_eq!(
        log,
        "2026-11-22 22:02:26,000::WARNING::[downloader:579] 没有活动的服务器！\n"
    );
}

/// At 5.1.3 `sabnzbd/api.py::_api_translate` wraps the translation of the requested text in `value`.
#[tokio::test]
async fn non_english_translate_returns_the_catalog_text() {
    let (_server, client) = reply(include_str!("hand-written/translate-zh-CN.json"))
        .await
        .unwrap();
    assert_eq!(
        client
            .instance()
            .translate(&sabnzbd_core::input::NonBlank::new("Download").unwrap())
            .await
            .unwrap(),
        "下载"
    );
}

/// At 5.1.3 `sabnzbd/api.py::_api_config_test_server` returns the boolean and
/// translated diagnostic from `test_nntp_server_dict`. A failed test is an `Outcome`.
#[tokio::test]
async fn non_english_server_test_returns_a_failed_outcome_with_its_message() {
    let (_server, client) = reply(include_str!("hand-written/server-test-zh-CN.json"))
        .await
        .unwrap();
    let outcome = client
        .servers()
        .test(&ServerTest::new(
            sabnzbd_core::input::NonBlank::new("news.example").unwrap(),
        ))
        .await
        .unwrap();
    assert!(!outcome.passed);
    assert_eq!(outcome.message.as_deref(), Some("服务器需要用户名与密码。"));
}

/// At 5.1.3 `sabnzbd/misc.py::convert_sorter_settings` gives migrated series,
/// date and movie sorters translated names. `sabnzbd/config.py::get_dconfig`
/// returns the stored names.
#[tokio::test]
async fn non_english_config_preserves_the_migrated_sorter_name() {
    let (_server, client) = reply(include_str!("hand-written/sorters-zh-CN.json"))
        .await
        .unwrap();
    let query = InstanceConfigQuery::new().section(Section::Sorters);
    let config = client.instance_config().get(&query).await.unwrap();
    assert_eq!(config.sorters.unwrap()[0].name, "TV 排序");
}

/// At 5.1.3 `sabnzbd/config.py::get_dconfig` returns the stored `misc.language`
/// code used by `sabnzbd/cfg.py::guard_language` to select the catalog.
#[tokio::test]
async fn non_english_config_preserves_the_language_code() {
    let (_server, client) = reply(include_str!("hand-written/language-zh-CN.json"))
        .await
        .unwrap();
    let query = InstanceConfigQuery::new()
        .section(Section::Misc)
        .name("language");
    let config = client.instance_config().get(&query).await.unwrap();
    assert_eq!(
        config.misc.unwrap().get("language"),
        Some(&SettingValue::Text("zh_CN".into()))
    );
}
