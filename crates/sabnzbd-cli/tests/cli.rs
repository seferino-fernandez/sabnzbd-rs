//! In-process CLI behavioral tests against `sabnzbd_cli::App`.

use anyhow::{Context as _, Result};
use predicates::prelude::{Predicate, PredicateBooleanExt};
use predicates::str::contains;
use sabnzbd_cli::{App, Io};
use sabnzbd_core::env::MapEnv;
use sabnzbd_core::{
    AddOptions, CategoryChanges, Credential, DeleteOptions, FileMove, HistoryBulkFilter,
    HistoryQuery, InstanceConfigQuery, JobFileId, JobId, NzbUpload, QueueDeleteAll, QueueQuery,
    QueueSortKey, RetryOptions, RssFeedChanges, Secret, Section, ServerChanges, ServerQuota,
    ServerTest, SortDirection, SorterChanges, StatusOptions, input,
};
use sabnzbd_test_support::{
    CoreCall, TINY_NZB, TINY_NZB_PATH, capture, capture_instance, core_call, mock_for,
    reference_body,
};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

struct CliRun {
    args: Vec<OsString>,
    env: BTreeMap<String, String>,
    io: Io,
}

/// The config file of a test that names none, so that `sabnzbd-core`'s platform
/// `dirs::config_dir()` lookup never reads the developer's personal config.
const EMPTY_CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/empty-config.toml");

impl CliRun {
    fn new() -> Self {
        Self {
            args: vec![OsString::from("sabnzbd")],
            env: BTreeMap::from([
                ("TZ".into(), "UTC".into()),
                ("HOME".into(), "/nonexistent/sabnzbd-cli-tests".into()),
                (
                    "XDG_CONFIG_HOME".into(),
                    "/nonexistent/sabnzbd-cli-tests".into(),
                ),
                ("SABNZBD_CONFIG".into(), EMPTY_CONFIG.into()),
            ]),
            io: Io::in_memory(),
        }
    }

    fn arg(&mut self, arg: impl AsRef<OsStr>) -> &mut Self {
        self.args.push(arg.as_ref().to_os_string());
        self
    }

    fn args<I, S>(&mut self, args: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        for arg in args {
            self.args.push(arg.as_ref().to_os_string());
        }
        self
    }

    fn env(&mut self, key: impl Into<String>, value: impl AsRef<OsStr>) -> &mut Self {
        let value = value.as_ref().to_string_lossy().into_owned();
        self.env.insert(key.into(), value);
        self
    }

    fn env_remove(&mut self, key: &str) -> &mut Self {
        self.env.remove(key);
        self
    }

    fn map_io(&mut self, update: impl FnOnce(Io) -> Io) -> &mut Self {
        let io = std::mem::replace(&mut self.io, Io::in_memory());
        self.io = update(io);
        self
    }

    fn current_dir(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.map_io(|io| io.with_current_dir(path))
    }

    fn write_stdin(&mut self, bytes: impl Into<Vec<u8>>) -> &mut Self {
        self.map_io(|io| io.with_stdin(bytes))
    }

    fn stdin_tty(&mut self, is_tty: bool) -> &mut Self {
        self.map_io(|io| io.with_stdin_tty(is_tty))
    }

    fn stdout_writer(&mut self, writer: impl io::Write + Send + 'static) -> &mut Self {
        self.map_io(|io| io.with_stdout_writer(writer))
    }

    async fn run(&mut self) -> RunAssert {
        let env = self
            .env
            .iter()
            .fold(MapEnv::new(), |map, (k, v)| map.with(k, v));
        let status = App.run(self.args.clone(), &env, &mut self.io).await;
        RunAssert {
            code: status.code(),
            output: RunOutput {
                stdout: self.io.stdout_bytes().to_vec(),
                stderr: self.io.stderr_bytes(),
            },
        }
    }
}

struct RunOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

struct RunAssert {
    code: u8,
    output: RunOutput,
}

impl RunAssert {
    fn code(self, expected: u8) -> Self {
        assert_eq!(
            self.code,
            expected,
            "unexpected exit code\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&self.output.stdout),
            String::from_utf8_lossy(&self.output.stderr),
        );
        self
    }

    fn success(self) -> Self {
        self.code(0)
    }

    fn stdout(self, expected: impl TextCheck) -> Self {
        let actual = String::from_utf8_lossy(&self.output.stdout);
        expected.check("stdout", &actual);
        self
    }

    fn stderr(self, expected: impl TextCheck) -> Self {
        let actual = String::from_utf8_lossy(&self.output.stderr);
        expected.check("stderr", &actual);
        self
    }

    fn get_output(&self) -> &RunOutput {
        &self.output
    }
}

trait TextCheck {
    fn check(self, stream: &str, actual: &str);
}

impl TextCheck for &str {
    fn check(self, stream: &str, actual: &str) {
        assert_eq!(actual, self, "unexpected {stream}");
    }
}

impl TextCheck for String {
    fn check(self, stream: &str, actual: &str) {
        assert_eq!(actual, self, "unexpected {stream}");
    }
}

fn check_predicate<P: Predicate<str>>(predicate: &P, stream: &str, actual: &str) {
    assert!(
        predicate.eval(actual),
        "unexpected {stream}: {actual:?} did not match {predicate}"
    );
}

impl TextCheck for predicates::str::ContainsPredicate {
    fn check(self, stream: &str, actual: &str) {
        check_predicate(&self, stream, actual);
    }
}

impl<A: Predicate<str>, B: Predicate<str>> TextCheck
    for predicates::boolean::AndPredicate<A, B, str>
{
    fn check(self, stream: &str, actual: &str) {
        check_predicate(&self, stream, actual);
    }
}

impl<A: Predicate<str>> TextCheck for predicates::boolean::NotPredicate<A, str> {
    fn check(self, stream: &str, actual: &str) {
        check_predicate(&self, stream, actual);
    }
}

fn unique_temp_path(label: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("sabnzbd-cli-{label}-{}-{seq}", std::process::id()))
}

fn cli() -> CliRun {
    CliRun::new()
}

#[tokio::test]
async fn rendered_servers_and_orphaned_jobs_help() {
    for (group, commands) in [
        (
            "servers",
            &["statistics", "test", "unblock", "disconnect"][..],
        ),
        ("orphaned-jobs", &["retry", "delete"][..]),
    ] {
        let name = group.replace('-', "_");
        assert_command_help(&name, &[group, "--help"])
            .await
            .unwrap();
        assert_command_help(&format!("{name}_help"), &[group, "help", "help"])
            .await
            .unwrap();
        for command in commands {
            assert_command_help(&format!("{name}_{command}"), &[group, command, "--help"])
                .await
                .unwrap();
        }
    }
}

const CONFIG_SAVES: [(&str, CoreCall, &str, &str); 4] = [
    (
        "save-server",
        core_call!(
            c,
            c.instance_config().save_server(
                &input::ConfigEntryName::new("backup")?,
                &ServerChanges::new()
            )
        ),
        "backup",
        "60-config/26-set-config-server-create.json",
    ),
    (
        "save-category",
        core_call!(
            c,
            c.instance_config().save_category(
                &input::ConfigEntryName::new("anime")?,
                &CategoryChanges::new()
            )
        ),
        "anime",
        "60-config/29-set-config-category-create.json",
    ),
    (
        "save-rss-feed",
        core_call!(
            c,
            c.instance_config().save_rss_feed(
                &input::ConfigEntryName::new("rigfeed")?,
                &RssFeedChanges::new()
            )
        ),
        "rigfeed",
        "60-config/30-set-config-rss-create.json",
    ),
    (
        "save-sorter",
        core_call!(
            c,
            c.instance_config().save_sorter(
                &input::ConfigEntryName::new("rigsort")?,
                &SorterChanges::new()
            )
        ),
        "rigsort",
        "60-config/31-set-config-sorter-create.json",
    ),
];

const CONFIG_DELETES: [(&str, CoreCall, &str, &str); 4] = [
    (
        "delete-server",
        core_call!(
            c,
            c.instance_config()
                .delete_server(&input::ConfigEntryName::new("backup")?)
        ),
        "backup",
        "60-config/36-del-config-servers.json",
    ),
    (
        "delete-category",
        core_call!(
            c,
            c.instance_config()
                .delete_category(&input::ConfigEntryName::new("anime")?.try_into()?)
        ),
        "anime",
        "60-config/37-del-config-categories.json",
    ),
    (
        "delete-rss-feed",
        core_call!(
            c,
            c.instance_config()
                .delete_rss_feed(&input::ConfigEntryName::new("rigfeed")?)
        ),
        "rigfeed",
        "60-config/38-del-config-rss.json",
    ),
    (
        "delete-sorter",
        core_call!(
            c,
            c.instance_config()
                .delete_sorter(&input::ConfigEntryName::new("rigsort")?)
        ),
        "rigsort",
        "60-config/39-del-config-sorters.json",
    ),
];

#[tokio::test]
async fn rendered_instance_config_help_for_each_command() {
    let group = "instance-config";
    assert_command_help("instance_config", &[group, "--help"])
        .await
        .unwrap();
    assert_command_help("instance_config_help", &[group, "help", "help"])
        .await
        .unwrap();
    for command in [
        "get",
        "set",
        "reset-to-default",
        "regenerate",
        "create-backup",
        "delete-logs",
    ]
    .into_iter()
    .chain(
        CONFIG_SAVES
            .into_iter()
            .chain(CONFIG_DELETES)
            .map(|(command, ..)| command),
    ) {
        assert_command_help(
            &format!("instance_config_{}", command.replace('-', "_")),
            &[group, command, "--help"],
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn instance_config_get_snapshots_whole_section_and_named_queries() {
    for (name, scope, invoke, reply) in [
        (
            "whole",
            &[][..],
            core_call!(c, c.instance_config().get(&InstanceConfigQuery::new())),
            "60-config/32-get-config-after-creates.json",
        ),
        (
            "section",
            &["categories"][..],
            core_call!(
                c,
                c.instance_config()
                    .get(&InstanceConfigQuery::new().section(Section::Categories))
            ),
            "60-config/12-get-config-categories.json",
        ),
        (
            "named",
            &["servers", "quotanews"][..],
            core_call!(
                c,
                c.instance_config().get(
                    &InstanceConfigQuery::new()
                        .section(Section::Servers)
                        .name("quotanews")
                )
            ),
            "65-config-resets/05-get-config-server-after-save-without-quota.json",
        ),
        (
            "secret",
            &["misc", "api_key"][..],
            core_call!(
                c,
                c.instance_config().get(
                    &InstanceConfigQuery::new()
                        .section(Section::Misc)
                        .name("api_key")
                )
            ),
            "60-config/15-get-config-keyword.json",
        ),
        (
            "empty",
            &["rss"][..],
            core_call!(
                c,
                c.instance_config()
                    .get(&InstanceConfigQuery::new().section(Section::Rss))
            ),
            "60-config/13-get-config-rss.json",
        ),
    ] {
        let server = command_instance(invoke, reply, 3).await.unwrap();
        let mut args = vec!["instance-config", "get"];
        args.extend(scope);
        assert_command_outputs(
            &server,
            &args,
            &format!("instance_config_get_{name}"),
            &["table", "json", "csv"],
            0,
        )
        .await
        .unwrap();
    }
}

const CONFIG_WRITES: &[(&str, &[&str], CoreCall, &str)] = &[
    (
        "set_list",
        &["set", "misc", "unwanted_extensions", "exe, com", "--yes"],
        core_call!(
            c,
            c.instance_config().set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "unwanted_extensions")?
                    .change(vec!["exe", "com"])?
            )
        ),
        "60-config/22-set-config-list.json",
    ),
    (
        "reset_to_default",
        &["reset-to-default", "history_limit", "bandwidth_max", "-y"],
        core_call!(
            c,
            c.instance_config()
                .reset_to_default(&sabnzbd_core::MiscSettings::new([
                    "history_limit",
                    "bandwidth_max"
                ])?)
        ),
        "60-config/34-set-config-default.json",
    ),
    (
        "regenerate_api_key",
        &["regenerate", "api-key", "--yes"],
        core_call!(c, c.instance_config().regenerate_api_key()),
        "60-config/70-set-apikey.json",
    ),
    (
        "regenerate_nzb_key",
        &["regenerate", "nzb-key", "--yes"],
        core_call!(c, c.instance_config().regenerate_nzb_key()),
        "60-config/68-set-nzbkey.json",
    ),
    (
        "regenerate_certificates",
        &["regenerate", "certificates", "--yes"],
        core_call!(c, c.instance_config().regenerate_certificates()),
        "60-config/67-regenerate-certs.json",
    ),
    (
        "create_backup",
        &["create-backup"],
        core_call!(c, c.instance_config().create_backup()),
        "60-config/65-create-backup.json",
    ),
    (
        "delete_logs",
        &["delete-logs"],
        core_call!(c, c.instance_config().delete_logs()),
        "60-config/66-purge-log-files.json",
    ),
];

#[tokio::test]
async fn instance_config_writes_snapshot_each_variant() {
    for &(name, args, invoke, reply) in CONFIG_WRITES {
        let server = command_instance(invoke, reply, 2).await.unwrap();
        let mut command = vec!["instance-config"];
        command.extend(args);
        assert_command_outputs(
            &server,
            &command,
            &format!("instance_config_{name}"),
            &["table", "json"],
            0,
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn instance_config_set_warns_when_a_different_value_was_stored() {
    let server = command_instance(
        core_call!(
            c,
            c.instance_config().set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "history_limit")?.change(-5)?
            )
        ),
        "20-errors/67-set-config-out-of-range.json",
        2,
    )
    .await
    .unwrap();
    let args = "instance-config set misc history_limit -5 --yes --output";
    for format in ["table", "json"] {
        let output = instance(&server)
            .args(args.split(' ').chain([format]))
            .run()
            .await
            .success()
            .stderr(not_stored_as_given("history_limit"));
        let stdout = std::str::from_utf8(&output.get_output().stdout).unwrap();
        insta::assert_snapshot!(format!("instance_config_set_{format}"), stdout);
    }
}

fn not_stored_as_given(setting: &str) -> String {
    format!(
        "sabnzbd: warning: SABnzbd did not store {setting} as given. It adjusts or refuses some values without an error.\n"
    )
}

#[tokio::test]
async fn instance_config_set_passes_a_trimmed_secret_file_and_prints_the_stored_value() {
    let file = config_file("instance-config-secret", "rig-secret \t\r\n");
    let server = command_instance(
        core_call!(
            c,
            c.instance_config().set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "email_pwd")?
                    .change(Secret::from("rig-secret"))?
            )
        ),
        "60-config/23-set-config-password.json",
        2,
    )
    .await
    .unwrap();
    let args = [
        "instance-config",
        "set",
        "misc",
        "email_pwd",
        "--yes",
        "--value-file",
        file.to_str().unwrap(),
    ];
    assert_command_outputs(
        &server,
        &args,
        "instance_config_set_secret",
        &["table", "json"],
        0,
    )
    .await
    .unwrap();
    std::fs::remove_file(file).unwrap();
}

#[tokio::test]
async fn instance_config_rejects_invalid_inputs_without_requests() {
    let server = MockServer::start().await;
    let usage = async |args: &[&str], message: &str| {
        let mut command = vec!["instance-config"];
        command.extend(args);
        assert_usage_error(&server, &command, message).await;
    };
    usage(&["get", "history_limit"], "invalid value").await;
    usage(
        &["set", "misc", "history_limit", "--yes"],
        "<VALUE|--value-file <FILE>>",
    )
    .await;
    usage(
        &[
            "set",
            "misc",
            "history_limit",
            "25",
            "--value-file",
            "value",
            "--yes",
        ],
        "cannot be used with",
    )
    .await;
    usage(&["reset-to-default", "--yes"], "<SETTING>").await;
    usage(&["regenerate", "api_key", "--yes"], "invalid value").await;
    for (section, save) in [
        ("servers", "save-server"),
        ("categories", "save-category"),
        ("rss", "save-rss-feed"),
        ("sorters", "save-sorter"),
    ] {
        usage(
            &["set", section, "name", "value", "--yes"],
            &format!("hint: use sabnzbd instance-config {save}"),
        )
        .await;
    }
    for (file, message) in [
        (
            "-",
            "invalid value '-' for '--value-file <FILE>': requires a local file path",
        ),
        (
            "/nonexistent/sabnzbd-cli-tests/value",
            "could not read the file for --value-file",
        ),
    ] {
        usage(
            &["set", "misc", "email_pwd", "--value-file", file, "--yes"],
            message,
        )
        .await;
    }
    usage(
        &["set", "misc", "email_pwd", "plain-text", "--yes"],
        "this setting requires a secret",
    )
    .await;
    let file = config_file("instance-config-non-secret", "25");
    usage(
        &[
            "set",
            "misc",
            "history_limit",
            "--value-file",
            file.to_str().unwrap(),
            "--yes",
        ],
        "this setting does not take a secret",
    )
    .await;
    std::fs::remove_file(file).unwrap();
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn instance_config_guards_dangerous_calls_and_refuses_csv_for_writes() {
    let server = MockServer::start().await;
    for (args, action) in [
        (
            &["set", "misc", "history_limit", "25"][..],
            r#"replace misc setting "history_limit""#,
        ),
        (
            &["reset-to-default", "history_limit", "bandwidth_max"],
            r#"replace misc settings "history_limit", "bandwidth_max" with their defaults"#,
        ),
        (
            &["regenerate", "api-key"],
            "replace the API key and invalidate the current key",
        ),
        (
            &["regenerate", "nzb-key"],
            "replace the NZB key and invalidate the current NZB key",
        ),
        (
            &["regenerate", "certificates"],
            "replace the HTTPS certificates if possible",
        ),
    ] {
        let prompt = format!("would {action}; confirmation required\nhint: rerun with --yes");
        let mut command = vec![
            "--config",
            "/nonexistent/sabnzbd-cli-tests/config",
            "instance-config",
        ];
        command.extend(args);
        assert_usage_error(&server, &command, &prompt).await;
        command.extend(["--yes", "--output", "csv"]);
        assert_usage_error(&server, &command, "hint: use --output json").await;
    }
    for call in ["create-backup", "delete-logs"] {
        assert_usage_error(
            &server,
            &["instance-config", call, "--yes"],
            "unexpected argument",
        )
        .await;
        assert_usage_error(
            &server,
            &["instance-config", call, "--output", "csv"],
            "hint: use --output json",
        )
        .await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

const SAVE_BACKUP_SERVER: CoreCall = core_call!(
    c,
    c.instance_config().save_server(
        &input::ConfigEntryName::new("backup")?,
        &ServerChanges::new()
            .display_name("backup")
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
);

#[tokio::test]
async fn instance_config_save_server_snapshots_the_stored_model() {
    let password = config_file("save-server-password", "rig-password \t\r\n");
    let (_, _, name, reply) = CONFIG_SAVES[0];
    let server = command_instance(SAVE_BACKUP_SERVER, reply, 2)
        .await
        .unwrap();
    let args = [
        "instance-config",
        "save-server",
        name,
        "--yes",
        "--display-name",
        "backup",
        "--host",
        "fakenews",
        "--port",
        "563",
        "--timeout",
        "60",
        "--username",
        "rig-user",
        "--password-file",
        password.to_str().unwrap(),
        "--connections",
        "4",
        "--tls",
        "--certificate-verification",
        "strict",
        "--tls-ciphers",
        "",
        "--no-enabled",
        "--no-required",
        "--no-optional",
        "--articles-per-request",
        "2",
        "--retention",
        "3000",
        "--account-expiration-date",
        "",
        "--quota",
        "100G",
        "--priority",
        "2",
        "--notes",
        "",
    ];
    assert_command_outputs(
        &server,
        &args,
        "instance_config_save_server",
        &["table", "json"],
        0,
    )
    .await
    .unwrap();
    std::fs::remove_file(password).unwrap();
}

const NAMED_CONFIG_SAVES: &[(&str, &[&str], CoreCall)] = &[
    (
        "AniME",
        &[
            "--order",
            "0",
            "--post-processing",
            "unpack",
            "--script",
            "ok.sh",
            "--folder",
            "Anime",
            "--indexer-category",
            "Anime*",
            "--indexer-category",
            "TV > Anime",
            "--priority",
            "high",
        ],
        core_call!(
            c,
            c.instance_config().save_category(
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
    ),
    (
        "rigfeed",
        &[
            "--url",
            "http://fakenews:8000/nzb/feed.xml",
            "--category",
            "tv",
            "--post-processing",
            "delete",
            "--no-script",
            "--priority",
            "high",
            "--no-enabled",
        ],
        core_call!(
            c,
            c.instance_config().save_rss_feed(
                &input::ConfigEntryName::new("rigfeed")?,
                &RssFeedChanges::new()
                    .urls(vec!["http://fakenews:8000/nzb/feed.xml".into()])
                    .category(input::CategoryName::named("tv")?)
                    .post_processing_level(input::PostProcessingLevel::Delete)
                    .script(input::ScriptChoice::NoScript)
                    .priority(input::Priority::High)
                    .enabled(false)
            )
        ),
    ),
    (
        "rigsort",
        &[
            "--order",
            "0",
            "--min-size",
            "50M",
            "--multipart-label",
            "",
            "--sort-string",
            "%sn/Season %s/%sn - S%0sE%0e.%ext",
            "--category",
            "tv",
            "--job-type",
            "tv",
            "--active",
        ],
        core_call!(
            c,
            c.instance_config().save_sorter(
                &input::ConfigEntryName::new("rigsort")?,
                &SorterChanges::new()
                    .order(0)
                    .min_size_bytes(52_428_800)
                    .multipart_label("")
                    .sort_string("%sn/Season %s/%sn - S%0sE%0e.%ext")
                    .categories(vec![input::CategoryName::named("tv")?])
                    .job_types(vec![input::SorterJobType::Tv])
                    .active(true)
            )
        ),
    ),
];

#[tokio::test]
async fn instance_config_save_snapshots_category_feed_and_sorter() {
    for ((command, _, _, reply), (name, options, invoke)) in CONFIG_SAVES
        .into_iter()
        .skip(1)
        .zip(NAMED_CONFIG_SAVES.iter().copied())
    {
        let server = command_instance(invoke, reply, 2).await.unwrap();
        let mut args = vec!["instance-config", command, name, "--yes"];
        args.extend_from_slice(options);
        assert_command_outputs(
            &server,
            &args,
            &format!("instance_config_{}", command.replace('-', "_")),
            &["table", "json"],
            0,
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn instance_config_saves_without_settings_send_only_the_name() {
    for (command, invoke, name, reply) in CONFIG_SAVES {
        let server = command_instance(invoke, reply, 1).await.unwrap();
        instance(&server)
            .args(["instance-config", command, name, "-y"])
            .run()
            .await
            .code(0)
            .stderr("");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn instance_config_delete_snapshots_each_acceptance() {
    for (command, invoke, name, reply) in CONFIG_DELETES {
        let server = command_instance(invoke, reply, 2).await.unwrap();
        assert_command_outputs(
            &server,
            &["instance-config", command, name, "--yes"],
            &format!("instance_config_{}", command.replace('-', "_")),
            &["table", "json"],
            0,
        )
        .await
        .unwrap();
    }
}

const CONFIG_REPLACEMENTS: &[(&str, &str, &[&str], CoreCall, &str)] = &[
    (
        "save-server",
        "quotanews",
        &["--quota", "107374182400"],
        core_call!(
            c,
            c.instance_config().save_server(
                &input::ConfigEntryName::new("quotanews")?,
                &ServerChanges::new().quota(ServerQuota::from(107_374_182_400))
            )
        ),
        "65-config-resets/07-set-config-server-same-amount-other-spelling.json",
    ),
    (
        "save-server",
        "quotanews",
        &[
            "--no-quota",
            "--no-tls",
            "--enabled",
            "--required",
            "--optional",
        ],
        core_call!(
            c,
            c.instance_config().save_server(
                &input::ConfigEntryName::new("quotanews")?,
                &ServerChanges::new()
                    .tls(false)
                    .enabled(true)
                    .required(true)
                    .optional(true)
                    .remove_quota()
            )
        ),
        "65-config-resets/09-set-config-server-quota-cleared.json",
    ),
    (
        "save-category",
        "anime",
        &["--no-script"],
        core_call!(
            c,
            c.instance_config().save_category(
                &input::ConfigEntryName::new("anime")?,
                &CategoryChanges::new().script(input::ScriptChoice::NoScript)
            )
        ),
        CONFIG_SAVES[1].3,
    ),
    (
        "save-rss-feed",
        "rigfeed",
        &[
            "--url",
            "https://feed.test/a?key=one",
            "--url",
            "https://feed.test/b",
            "--category",
            "*",
            "--script",
            "ok.sh",
            "--enabled",
        ],
        core_call!(
            c,
            c.instance_config().save_rss_feed(
                &input::ConfigEntryName::new("rigfeed")?,
                &RssFeedChanges::new()
                    .urls(vec![
                        "https://feed.test/a?key=one".into(),
                        "https://feed.test/b".into()
                    ])
                    .enabled(true)
                    .script(input::ScriptChoice::Named(input::ScriptName::new("ok.sh")?))
                    .category(input::CategoryName::DEFAULT)
            )
        ),
        CONFIG_SAVES[2].3,
    ),
    (
        "save-sorter",
        "rigsort",
        &[
            "--category",
            "tv",
            "--category",
            "*",
            "--job-type",
            "all",
            "--job-type",
            "tv",
            "--job-type",
            "date",
            "--job-type",
            "movie",
            "--job-type",
            "unknown",
            "--no-active",
        ],
        core_call!(
            c,
            c.instance_config().save_sorter(
                &input::ConfigEntryName::new("rigsort")?,
                &SorterChanges::new()
                    .categories(vec![
                        input::CategoryName::named("tv")?,
                        input::CategoryName::DEFAULT
                    ])
                    .active(false)
                    .job_types(vec![
                        input::SorterJobType::All,
                        input::SorterJobType::Tv,
                        input::SorterJobType::Date,
                        input::SorterJobType::Movie,
                        input::SorterJobType::Unknown
                    ])
            )
        ),
        CONFIG_SAVES[3].3,
    ),
];

#[tokio::test]
async fn instance_config_saves_send_exact_replacements() {
    for &(command, name, options, invoke, reply) in CONFIG_REPLACEMENTS {
        let server = command_instance(invoke, reply, 1).await.unwrap();
        instance(&server)
            .args(["instance-config", command, name, "--yes"])
            .args(options)
            .run()
            .await
            .code(0)
            .stderr("");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn named_instance_config_writes_reject_csv_unconfirmed_and_invalid_names() {
    let server = MockServer::start().await;
    for (command, _, name, _) in CONFIG_SAVES.into_iter().chain(CONFIG_DELETES) {
        assert_usage_error(
            &server,
            &["instance-config", command, name],
            &format!("{name}\"; confirmation required\nhint: rerun with --yes"),
        )
        .await;
        assert_usage_error(
            &server,
            &["instance-config", command, name, "--yes", "--output", "csv"],
            "hint: use --output json",
        )
        .await;
        assert_usage_error(
            &server,
            &["instance-config", command, "bad[name", "--yes"],
            "expected a nonblank name without square brackets",
        )
        .await;
    }
    assert_usage_error(
        &server,
        &["instance-config", "delete-category", "*", "--yes"],
        "the default category cannot be deleted",
    )
    .await;
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn instance_config_saves_validate_settings_before_sending() {
    let server = MockServer::start().await;
    for (command, options) in [
        ("save-server", &["--tls", "--no-tls"][..]),
        ("save-server", &["--enabled", "--no-enabled"]),
        ("save-server", &["--required", "--no-required"]),
        ("save-server", &["--optional", "--no-optional"]),
        ("save-server", &["--quota", "100G", "--no-quota"]),
        ("save-category", &["--script", "ok.sh", "--no-script"]),
        ("save-rss-feed", &["--script", "ok.sh", "--no-script"]),
        ("save-rss-feed", &["--enabled", "--no-enabled"]),
        ("save-sorter", &["--active", "--no-active"]),
    ] {
        let mut args = vec!["instance-config", command, "entry", "--yes"];
        args.extend_from_slice(options);
        assert_usage_error(&server, &args, "cannot be used with").await;
    }
    for (command, options, error) in [
        ("save-server", &["--priority", "100"][..], "0..=99"),
        (
            "save-server",
            &["--password", "word"],
            "unexpected argument",
        ),
        (
            "save-server",
            &["--password-file", "-"],
            "requires a local file",
        ),
        (
            "save-server",
            &["--password-file", "/nonexistent/password"],
            "could not read",
        ),
        (
            "save-server",
            &["--quota", "invalid"],
            "expected a leading number",
        ),
        (
            "save-sorter",
            &["--min-size", "1.5M"],
            "expected a whole number of bytes",
        ),
    ] {
        let mut args = vec!["instance-config", command, "entry", "--yes"];
        args.extend_from_slice(options);
        assert_usage_error(&server, &args, error).await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn server_statistics_snapshots_each_format() {
    for (name, reply) in [
        ("servers_statistics", "50-status/08-server-stats.json"),
        ("servers_statistics_empty", "00-fresh/08-server-stats.json"),
    ] {
        let server = command_instance(core_call!(c, c.servers().statistics()), reply, 3)
            .await
            .unwrap();
        assert_command_outputs(
            &server,
            &["servers", "statistics"],
            name,
            &["table", "json", "csv"],
            0,
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn server_statistics_csv_keeps_each_period_distinct() {
    // Hand-written: the recorded 50-status/08-server-stats.json has equal period totals.
    // Distinct totals let the CSV test tell the periods apart.
    let reply = r#"{"total":1000,"month":900,"week":800,"day":700,"servers":{"alpha":{"total":400,"month":300,"week":200,"day":100,"daily":{},"articles_tried":{},"articles_success":{}},"beta":{"total":40,"month":30,"week":20,"day":10,"daily":{},"articles_tried":{},"articles_success":{}}}}"#;
    let server = MockServer::start().await;
    mock_for(
        &server,
        Credential::api_key(TEST_KEY),
        ResponseTemplate::new(200).set_body_string(reply),
        core_call!(c, c.servers().statistics()),
    )
    .await
    .unwrap()
    .expect(1)
    .mount(&server)
    .await;

    instance(&server)
        .args(["servers", "statistics", "--output", "csv"])
        .run()
        .await
        .success()
        .stdout(contains(
            "name,total_bytes,month_bytes,week_bytes,day_bytes\n",
        ))
        .stdout(contains("alpha,400,300,200,100\n"))
        .stdout(contains("beta,40,30,20,10\n"));
}

#[tokio::test]
async fn server_test_prints_the_outcome_and_exits_three_on_failure() {
    for (name, flags, invoke, reply, code) in [
        (
            "servers_test",
            &[
                "--host", "fakenews", "--port", "1119", "--server", "fakenews",
            ][..],
            core_call!(
                c,
                c.servers().test(
                    &ServerTest::new(input::NonBlank::new("fakenews")?)
                        .port(1119)
                        .saved_password_of(input::NonBlank::new("fakenews")?)
                )
            ),
            "60-config/61-test-server-by-name.json",
            0,
        ),
        (
            "servers_test_failed",
            &["--host", "127.0.0.1", "--port", "119"][..],
            core_call!(
                c,
                c.servers()
                    .test(&ServerTest::new(input::NonBlank::new("127.0.0.1")?).port(119))
            ),
            "60-config/62-test-server-unreachable.json",
            3,
        ),
    ] {
        let server = command_instance(invoke, reply, 2).await.unwrap();
        let mut args = vec!["servers", "test"];
        args.extend(flags);
        assert_command_outputs(&server, &args, name, &["table", "json"], code)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn server_test_passes_connection_settings_and_password_file_contents() {
    let dir = std::env::temp_dir().join(format!("sabnzbd-test-password-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, contents, password) in [
        ("trimmed", " pass+word& \t\r\n", " pass+word&"),
        ("empty", "", ""),
    ] {
        let password_file = dir.join(file);
        std::fs::write(&password_file, contents).unwrap();
        let server = capture_instance(
            Credential::api_key(TEST_KEY),
            "60-config/60-test-server.json",
            1,
            |c| async move {
                c.servers()
                    .test(
                        &ServerTest::new(input::NonBlank::new("fakenews")?)
                            .port(1119)
                            .username("rig-user")
                            .password(Secret::from(password).try_into()?)
                            .connections(1)
                            .tls(true)
                            .certificate_verification(input::CertificateVerification::Strict)
                            .tls_ciphers("HIGH:!aNULL")
                            .articles_per_request(4),
                    )
                    .await
                    .map(|_| ())
            },
        )
        .await
        .unwrap();
        instance(&server)
            .args([
                "servers",
                "test",
                "--host",
                "fakenews",
                "--port",
                "1119",
                "--username",
                "rig-user",
                "--connections",
                "1",
                "--tls",
                "--certificate-verification",
                "strict",
                "--tls-ciphers",
                "HIGH:!aNULL",
                "--articles-per-request",
                "4",
                "--password-file",
            ])
            .arg(&password_file)
            .args(["--output", "json"])
            .run()
            .await
            .code(0)
            .stderr("")
            .stdout(contains("Connection Successful!"));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        std::fs::remove_file(password_file).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}

#[tokio::test]
async fn server_and_orphaned_job_writes_snapshot_each_variant() {
    for (name, args, invoke, reply) in [
        (
            "servers_unblock",
            &["servers", "unblock", "deadnews"][..],
            core_call!(c, c.servers().unblock(&input::NonBlank::new("deadnews")?)),
            "50-status/05-unblock-server.json",
        ),
        (
            "servers_disconnect",
            &["servers", "disconnect"],
            core_call!(c, c.servers().disconnect()),
            "70-control/26-disconnect.json",
        ),
        (
            "orphaned_jobs_retry",
            &["orphaned-jobs", "retry", "Rig.Status.Job"],
            core_call!(
                c,
                c.orphaned_jobs()
                    .retry(&input::NonBlank::new("Rig.Status.Job")?)
            ),
            "50-status/14-add-orphan.json",
        ),
        (
            "orphaned_jobs_retry_all",
            &["orphaned-jobs", "retry", "--all"],
            core_call!(c, c.orphaned_jobs().retry_all()),
            "50-status/21-add-all-orphan.json",
        ),
        (
            "orphaned_jobs_delete",
            &["orphaned-jobs", "delete", "Rig.Orphan.Other", "--yes"],
            core_call!(
                c,
                c.orphaned_jobs()
                    .delete(&input::NonBlank::new("Rig.Orphan.Other")?)
            ),
            "50-status/19-delete-orphan.json",
        ),
        (
            "orphaned_jobs_delete_all",
            &["orphaned-jobs", "delete", "--all", "-y"],
            core_call!(c, c.orphaned_jobs().delete_all()),
            "50-status/23-delete-all-orphan.json",
        ),
    ] {
        let server = command_instance(invoke, reply, 2).await.unwrap();
        assert_command_outputs(&server, args, name, &["table", "json"], 0)
            .await
            .unwrap();
    }
}

async fn assert_command_outputs(
    server: &MockServer,
    args: &[&str],
    name: &str,
    formats: &[&str],
    code: u8,
) -> Result<(), std::str::Utf8Error> {
    for format in formats {
        let assertion = instance(server)
            .args(args)
            .args(["--output", format])
            .run()
            .await
            .code(code)
            .stderr("");
        let stdout = std::str::from_utf8(&assertion.get_output().stdout)?;
        insta::assert_snapshot!(format!("{name}_{format}"), stdout);
    }
    assert_eq!(
        server
            .received_requests()
            .await
            .map(|requests| requests.len()),
        Some(formats.len())
    );
    Ok(())
}

#[tokio::test]
async fn servers_reject_invalid_arguments_without_requests() {
    let server = MockServer::start().await;
    let usage =
        async |args: &[&str], message: &str| assert_usage_error(&server, args, message).await;
    usage(&["servers", "test", "--server", "fakenews"], "--host").await;
    for flag in ["--ssl", "--password"] {
        usage(
            &["servers", "test", "--host", "fakenews", flag],
            "unexpected argument",
        )
        .await;
    }
    usage(
        &[
            "servers",
            "test",
            "--host",
            "fakenews",
            "--server",
            "fakenews",
            "--password-file",
            "secret",
        ],
        "cannot be used with",
    )
    .await;
    usage(
        &[
            "--config",
            "/nonexistent/sabnzbd-cli-tests/config",
            "servers",
            "test",
            "--host",
            "fakenews",
            "--password-file",
            "-",
        ],
        "invalid value '-' for '--password-file <FILE>': requires a local file path",
    )
    .await;
    usage(
        &[
            "servers",
            "test",
            "--host",
            "fakenews",
            "--password-file",
            "/nonexistent/sabnzbd-cli-tests/password",
        ],
        "could not read the file for --password-file",
    )
    .await;
    usage(&["servers", "unblock"], "<SERVER>").await;
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn orphaned_jobs_require_a_target_and_confirm_deletions() {
    let server = MockServer::start().await;
    let usage =
        async |args: &[&str], message: &str| assert_usage_error(&server, args, message).await;
    usage(&["orphaned-jobs", "list"], "unrecognized subcommand").await;
    usage(
        &["orphaned-jobs", "retry", "--all", "--yes"],
        "unexpected argument",
    )
    .await;
    for (command, confirm) in [("retry", &[][..]), ("delete", &["--yes"][..])] {
        let mut args = vec!["orphaned-jobs", command];
        args.extend(confirm);
        usage(&args, "<FOLDER>").await;
        args.extend(["Rig.Orphan.Other", "--all"]);
        usage(&args, "cannot be used with").await;
    }
    for (target, message) in [
        (
            "Rig.Orphan.Other",
            "would delete orphaned job \"Rig.Orphan.Other\" and its files",
        ),
        ("--all", "would delete all orphaned jobs and their files"),
    ] {
        usage(
            &[
                "--config",
                "/nonexistent/sabnzbd-cli-tests/config",
                "orphaned-jobs",
                "delete",
                target,
            ],
            message,
        )
        .await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn server_and_orphaned_job_commands_without_rows_reject_csv() {
    let server = MockServer::start().await;
    for args in [
        &["servers", "test", "--host", "fakenews"][..],
        &["servers", "unblock", "deadnews"],
        &["servers", "disconnect"],
        &["orphaned-jobs", "retry", "--all"],
        &["orphaned-jobs", "delete", "--all", "--yes"],
    ] {
        let mut args = args.to_vec();
        args.extend(["--output", "csv"]);
        assert_usage_error(&server, &args, "hint: use --output json").await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

async fn assert_usage_error(server: &MockServer, args: &[&str], message: &str) {
    instance(server)
        .args(args)
        .run()
        .await
        .code(2)
        .stdout("")
        .stderr(contains(message));
}

#[tokio::test]
async fn help_lists_subcommands() {
    cli()
        .arg("--help")
        .run()
        .await
        .code(0)
        .stderr("")
        .stdout(contains("version").and(contains("check-credential")));
}

#[tokio::test]
async fn completions_generates_static_script() {
    cli()
        .args(["completions", "bash"])
        .run()
        .await
        .code(0)
        .stderr("")
        .stdout(contains("sabnzbd"));
}

#[tokio::test]
async fn unprefixed_complete_does_not_take_over_version() {
    cli()
        .env("COMPLETE", "bash")
        .args(["--config", "/nonexistent/sabnzbd/config.toml", "version"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains(
            "config file /nonexistent/sabnzbd/config.toml does not exist",
        ));
}

#[tokio::test]
async fn dynamic_completion_registration() {
    cli()
        .env("SABNZBD_COMPLETE", "bash")
        .run()
        .await
        .code(0)
        .stderr("")
        .stdout(contains("SABNZBD_COMPLETE=").and(contains("-F _clap_complete_sabnzbd sabnzbd")));
}

#[tokio::test]
async fn completions_generates_nushell_script() {
    cli()
        .args(["completions", "nushell"])
        .run()
        .await
        .code(0)
        .stderr("")
        .stdout(contains("export extern sabnzbd"));
}

#[tokio::test]
async fn man_generates_pages() {
    let dir = unique_temp_path("man-test");
    cli()
        .env("SABNZBD_CONFIG", dir.join("absent.toml"))
        .args(["man", dir.to_str().unwrap()])
        .run()
        .await
        .code(0)
        .stderr("");
    let man = std::fs::read_to_string(dir.join("sabnzbd.1")).unwrap();
    let help = cli().arg("--help").run().await.success();
    let help = std::str::from_utf8(&help.get_output().stdout).unwrap();
    let exit_table = |text: &str| {
        let (_, after_heading) = text.split_once("Exit codes:").unwrap();
        after_heading
            .lines()
            .skip_while(|line| line.trim().is_empty() || line.starts_with('.'))
            .take_while(|line| line.trim_start().starts_with(|c: char| c.is_ascii_digit()))
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    let rows = exit_table(help);
    assert_eq!(rows.len(), 5);
    assert_eq!(exit_table(&man), rows, "{man}");
    assert!(dir.join("sabnzbd-check-credential.1").exists());
    assert!(dir.join("sabnzbd-status.1").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn short_root_help_shows_examples_without_the_reference_tables() {
    let help = cli().arg("-h").run().await.success().stderr("");
    let help = std::str::from_utf8(&help.get_output().stdout).unwrap();
    let (_, examples) = help.split_once("Examples:\n").unwrap();
    assert!((2..=3).contains(&examples.lines().count()), "{help}");
    assert!(!help.contains("Environment variables:"));
    assert!(!help.contains("Exit codes:"));
    assert!(!help.contains("Output formats:"));
}

#[tokio::test]
async fn man_fails_when_a_page_cannot_be_written() {
    let dir = unique_temp_path("man-blocked");
    let blocked_page = dir.join("sabnzbd.1");
    std::fs::create_dir_all(&blocked_page).unwrap();
    cli()
        .arg("man")
        .arg(&dir)
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains("sabnzbd: "));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn completions_and_man_reject_structured_output() {
    for format in ["json", "csv"] {
        for command in [["completions", "zsh"], ["man", "unused"]] {
            cli()
                .args(command)
                .args(["--output", format])
                .run()
                .await
                .code(2)
                .stdout("")
                .stderr(contains("--output"));
        }
    }
}

#[tokio::test]
async fn help_lists_verbosity_flags() {
    cli()
        .arg("--help")
        .run()
        .await
        .code(0)
        .stderr("")
        .stdout(contains("--verbose").and(contains("--quiet")));
}

#[tokio::test]
async fn verbosity_flag_parses() {
    // Completions short-circuit before any client.
    for args in [["-v", "completions", "bash"], ["completions", "bash", "-v"]] {
        cli().args(args).run().await.code(0).stderr("");
    }
}

/// Writes `contents` to a per-test config file under the temp dir and returns
/// its path, so no test reads the real user config.
#[expect(
    clippy::unwrap_used,
    reason = "the test-owned temp config write must succeed"
)]
fn config_file(test: &str, contents: &str) -> PathBuf {
    let path = unique_temp_path(test).with_extension("toml");
    std::fs::write(&path, contents).unwrap();
    path
}

#[tokio::test]
async fn missing_api_key_errors_clearly() {
    // A missing credential is rejected during loading.
    let config = config_file("missing-api-key", "");
    cli()
        .env("SABNZBD_CONFIG", &config)
        .args(["version"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains(
            "no credential configured\nhint: set SABNZBD_API_KEY or api_key",
        ));
    std::fs::remove_file(&config).unwrap();
}

#[tokio::test]
async fn missing_explicit_config_file_errors_naming_the_path() {
    cli()
        .args(["--config", "/nonexistent/sabnzbd/config.toml", "version"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains(
            "config file /nonexistent/sabnzbd/config.toml does not exist",
        ));
}

#[tokio::test]
async fn missing_env_config_file_errors_naming_the_variable() {
    cli()
        .env("SABNZBD_CONFIG", "/nonexistent/sabnzbd/config.toml")
        .args(["version"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains(
            "config file /nonexistent/sabnzbd/config.toml set by SABNZBD_CONFIG does not exist",
        ));
}

#[tokio::test]
async fn invalid_env_value_errors_naming_the_variable() {
    let config = config_file("invalid-env", "");
    cli()
        .env("SABNZBD_CONFIG", &config)
        .env("SABNZBD_HTTP_REQUEST_TIMEOUT_SECS", "soon")
        .args(["version"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains(
            "environment setting SABNZBD_HTTP_REQUEST_TIMEOUT_SECS: invalid value",
        ));
    std::fs::remove_file(&config).unwrap();
}

#[tokio::test]
async fn toml_error_does_not_echo_a_secret() {
    let config = config_file("toml-secret", "api_key = \"SENTINEL-SECRET\" junk\n");
    cli()
        .env("SABNZBD_CONFIG", &config)
        .args(["version"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains("line 1, column").and(contains("SENTINEL").not()));
    std::fs::remove_file(&config).unwrap();
}

#[tokio::test]
async fn toml_error_keeps_expected_equals_in_stderr() {
    let config = config_file("toml-missing-equals", "this is not toml\n");
    cli()
        .arg("--config")
        .arg(&config)
        .arg("version")
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(
            contains("line 1, column 6")
                .and(contains("expected `=`"))
                .and(contains("this is not toml").not()),
        );
    std::fs::remove_file(config).unwrap();
}

#[tokio::test]
async fn invalid_log_level_warns_and_falls_back_to_error() {
    let config = config_file(
        "invalid-log-level",
        "api_key='k'\nbase_url='http://127.0.0.1:1'\n[log]\nlevel = \"loud\"\n",
    );
    cli()
        .env("SABNZBD_CONFIG", &config)
        .args(["version"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(
            contains("sabnzbd: warning: ignoring invalid log level \"loud\"")
                .and(contains("using error"))
                .and(contains("connection failed")),
        );
    std::fs::remove_file(&config).unwrap();
}

#[tokio::test]
async fn binary_version_line() {
    cli()
        .arg("--version")
        .run()
        .await
        .code(0)
        .stderr("")
        .stdout(concat!("sabnzbd ", env!("CARGO_PKG_VERSION"), "\n"));
}

#[tokio::test]
async fn removed_commands_and_flags_are_usage_errors() {
    for args in [
        &["item"][..],
        &["version", "--page", "1"],
        &["--page-size", "5", "version"],
        &["--no-color", "version"],
    ] {
        cli()
            .args(args)
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains("error:"));
    }
}

#[tokio::test]
async fn csv_refusal_precedes_config_and_network() {
    let good = config_file("valid-before-csv", "api_key='test'\n");
    for args in [
        &["version"][..],
        &["check-credential"],
        &["add", "/nonexistent/job.nzb"],
    ] {
        for path in [
            &good,
            std::path::Path::new("/nonexistent/sabnzbd/config.toml"),
        ] {
            cli()
                .arg("--config")
                .arg(path)
                .args(args)
                .args(["--output", "csv"])
                .run()
                .await
                .code(2)
                .stdout("")
                .stderr(
                    "sabnzbd: this command has no rows for --output csv\nhint: use --output json\n",
                );
        }
    }
    std::fs::remove_file(good).unwrap();
}

#[tokio::test]
async fn local_config_failure_precedes_named_file_reads() {
    for args in [
        &["add", "/nonexistent/job.nzb"][..],
        &[
            "instance-config",
            "set",
            "misc",
            "email_pwd",
            "--value-file",
            "/nonexistent/value",
            "--yes",
        ],
        &[
            "instance-config",
            "save-server",
            "my-server",
            "--password-file",
            "/nonexistent/password",
            "--yes",
        ],
        &[
            "servers",
            "test",
            "--host",
            "server.example.com",
            "--password-file",
            "/nonexistent/password",
        ],
        &[
            "history",
            "retry",
            HISTORY_FAILED_JOB,
            "--nzb",
            "/nonexistent/replacement.nzb",
        ],
        &["add", "-", "--name", "Episode"],
    ] {
        cli()
            .args(["--config", "/nonexistent/sabnzbd/config.toml"])
            .args(args)
            .write_stdin("")
            .run()
            .await
            .code(1)
            .stdout("")
            .stderr(contains(
                "config file /nonexistent/sabnzbd/config.toml does not exist",
            ));
    }
}

#[tokio::test]
async fn named_file_argument_refusals_precede_local_config() {
    for (args, diagnostic) in [
        (&["add", "-"][..], "add - requires --name"),
        (
            &["add", "https://example.com/job.nzb", "--on-instance"],
            "--on-instance requires a path on the instance",
        ),
        (
            &[
                "instance-config",
                "set",
                "servers",
                "name",
                "value",
                "--yes",
            ],
            "hint: use sabnzbd instance-config save-server",
        ),
        (
            &[
                "instance-config",
                "set",
                "misc",
                "email_pwd",
                "--value-file",
                "-",
                "--yes",
            ],
            "invalid value '-' for '--value-file <FILE>': requires a local file path",
        ),
        (
            &[
                "instance-config",
                "save-server",
                "my-server",
                "--password-file",
                "-",
                "--yes",
            ],
            "invalid value '-' for '--password-file <FILE>': requires a local file path",
        ),
        (
            &[
                "servers",
                "test",
                "--host",
                "server.example.com",
                "--password-file",
                "-",
            ],
            "invalid value '-' for '--password-file <FILE>': requires a local file path",
        ),
        (
            &["history", "retry", HISTORY_FAILED_JOB, "--nzb", "-"],
            "invalid value '-' for '--nzb <FILE>': requires a local file path",
        ),
    ] {
        cli()
            .args(["--config", "/nonexistent/sabnzbd/config.toml"])
            .args(args)
            .write_stdin("")
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains(diagnostic));
    }
}

#[tokio::test]
async fn rendered_help_for_each_command() {
    for (name, args) in [
        ("root", &["--help"][..]),
        ("help", &["help", "help"]),
        ("add", &["add", "--help"]),
        ("version", &["version", "--help"]),
        ("check_credential", &["check-credential", "--help"]),
        ("queue", &["queue", "--help"]),
        ("queue_help", &["queue", "help", "help"]),
        ("queue_list", &["queue", "list", "--help"]),
        ("queue_files", &["queue", "files", "--help"]),
        ("queue_pause", &["queue", "pause", "--help"]),
        ("queue_resume", &["queue", "resume", "--help"]),
        ("queue_pause_jobs", &["queue", "pause-jobs", "--help"]),
        ("queue_resume_jobs", &["queue", "resume-jobs", "--help"]),
        ("queue_stop", &["queue", "stop", "--help"]),
        ("queue_set_priority", &["queue", "set-priority", "--help"]),
        ("queue_set_category", &["queue", "set-category", "--help"]),
        ("queue_set_script", &["queue", "set-script", "--help"]),
        (
            "queue_set_post_processing_level",
            &["queue", "set-post-processing-level", "--help"],
        ),
        ("queue_move_job", &["queue", "move-job", "--help"]),
        ("queue_rename", &["queue", "rename", "--help"]),
        ("queue_sort", &["queue", "sort", "--help"]),
        (
            "queue_set_speed_limit",
            &["queue", "set-speed-limit", "--help"],
        ),
        (
            "queue_set_speed_limit_percent",
            &["queue", "set-speed-limit-percent", "--help"],
        ),
        (
            "queue_clear_speed_limit",
            &["queue", "clear-speed-limit", "--help"],
        ),
        (
            "queue_clear_on_finish_action",
            &["queue", "clear-on-finish-action", "--help"],
        ),
        ("queue_move_files", &["queue", "move-files", "--help"]),
        ("queue_delete", &["queue", "delete", "--help"]),
        ("queue_delete_files", &["queue", "delete-files", "--help"]),
        (
            "queue_set_on_finish_action",
            &["queue", "set-on-finish-action", "--help"],
        ),
        ("history", &["history", "--help"]),
        ("history_help", &["history", "help", "help"]),
        ("history_list", &["history", "list", "--help"]),
        ("history_retry", &["history", "retry", "--help"]),
        (
            "history_abort_post_processing",
            &["history", "abort-post-processing", "--help"],
        ),
        ("history_delete", &["history", "delete", "--help"]),
        ("history_archive", &["history", "archive", "--help"]),
        (
            "history_mark_completed",
            &["history", "mark-completed", "--help"],
        ),
        ("local_config", &["local-config", "--help"]),
        ("local_config_help", &["local-config", "help", "help"]),
        ("local_config_show", &["local-config", "show", "--help"]),
        ("completions", &["completions", "--help"]),
        ("man", &["man", "--help"]),
    ] {
        assert_command_help(name, args).await.unwrap();
    }
}

#[tokio::test]
async fn rendered_instance_help_for_each_command() {
    assert_command_help("instance", &["instance", "--help"])
        .await
        .unwrap();
    assert_command_help("instance_help", &["instance", "help", "help"])
        .await
        .unwrap();
    for command in [
        "status",
        "warnings",
        "clear-warnings",
        "log",
        "categories",
        "scripts",
        "test-performance",
        "pause-post-processing",
        "resume-post-processing",
        "read-rss-feeds",
        "scan-watched-folder",
        "reset-quota",
        "shut-down",
        "restart",
    ] {
        let name = format!("instance_{}", command.replace('-', "_"));
        assert_command_help(&name, &["instance", command, "--help"])
            .await
            .unwrap();
    }
}

async fn assert_command_help(name: &str, args: &[&str]) -> Result<(), std::str::Utf8Error> {
    let assertion = cli().args(args).run().await.code(0).stderr("");
    let stdout = std::str::from_utf8(&assertion.get_output().stdout)?;
    insta::assert_snapshot!(format!("help_{name}"), stdout);
    Ok(())
}

const TEST_KEY: &str = "cli-configured-key-41d";

#[tokio::test]
async fn local_config_show_snapshots_every_format_without_requests() {
    let server = MockServer::start().await;
    let address = server.address();
    let base_url = format!("http://{}:{:05}/sabnzbd/", address.ip(), address.port());
    let dir = unique_temp_path("show-layers");
    std::fs::create_dir(&dir).unwrap();
    let config = "config.toml";
    std::fs::write(
        dir.join(config),
        format!("api_key='{TEST_KEY}'\n[http]\nrequest_timeout_secs=45\n[log]\nlevel='error'\n"),
    )
    .unwrap();
    for format in ["table", "json", "csv"] {
        let assertion = cli()
            .current_dir(&dir)
            .env("SABNZBD_BASE_URL", "http://ignored.example")
            .env("SABNZBD_HTTP_CONNECT_TIMEOUT_SECS", "17")
            .arg("--config")
            .arg(config)
            .args([
                "local-config",
                "show",
                "--base-url",
                &base_url,
                "--output",
                format,
            ])
            .run()
            .await
            .code(0)
            .stderr("");
        let stdout = std::str::from_utf8(&assertion.get_output().stdout).unwrap();
        assert!(stdout.contains(&base_url));
        assert!(stdout.contains(config));
        assert!(!stdout.contains(TEST_KEY));
        let stable = stdout.replace(&base_url, "http://127.0.0.1:12345/sabnzbd/");
        insta::assert_snapshot!(format!("local_config_show_{format}"), stable);
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    std::fs::remove_file(dir.join(config)).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[tokio::test]
async fn local_config_show_masks_base_url_in_every_format() {
    let config = config_file(
        "show-base-url-secrets",
        &format!(
            "base_url='https://user:sentinel-password@host/path?token=sentinel-token'\napi_key='{TEST_KEY}'"
        ),
    );
    for format in ["table", "json", "csv"] {
        cli()
            .env("SABNZBD_CONFIG", &config)
            .args(["local-config", "show", "--output", format])
            .run()
            .await
            .code(0)
            .stderr("")
            .stdout(
                contains("https://********@host/path?token=********")
                    .and(contains("sentinel-password").not())
                    .and(contains("sentinel-token").not()),
            );
    }
    std::fs::remove_file(config).unwrap();
}

#[tokio::test]
async fn local_config_show_works_without_a_client() {
    let key_file = config_file("show-nzb-key", TEST_KEY);
    let absent = key_file.with_extension("missing.pem");
    let assertion = cli()
        .env("SABNZBD_NZB_KEY_FILE", &key_file)
        .env("SABNZBD_HTTP_CA_CERT_FILE", &absent)
        .args(["local-config", "show", "--output", "json"])
        .run()
        .await
        .code(0)
        .stderr("");
    let stdout = &assertion.get_output().stdout;
    assert!(!String::from_utf8_lossy(stdout).contains(TEST_KEY));
    let report: serde_json::Value = serde_json::from_slice(stdout).unwrap();
    let rows = report["settings"].as_array().unwrap();
    assert_eq!(
        rows[1],
        serde_json::json!({
            "setting": "credential", "value": "nzb_key", "source": "_FILE environment"
        })
    );
    assert!(rows.contains(&serde_json::json!({
        "setting": "http.ca_cert_file", "value": absent, "source": "environment"
    })));
    assert!(rows.contains(&serde_json::json!({
        "setting": "log.level", "value": "error", "source": "default"
    })));
    std::fs::remove_file(key_file).unwrap();
}

#[tokio::test]
async fn local_config_show_prints_the_certificate_path_relative_to_the_config() {
    let dir = unique_temp_path("show-cert");
    let config_dir = dir.join("settings");
    std::fs::create_dir_all(&config_dir).unwrap();
    let relative_config = std::path::Path::new("settings").join("config.toml");
    std::fs::write(
        dir.join(&relative_config),
        format!("api_key='{TEST_KEY}'\n[http]\nca_cert_file='ca.pem'"),
    )
    .unwrap();

    let assertion = cli()
        .current_dir(&dir)
        .arg("--config")
        .arg(&relative_config)
        .args(["local-config", "show", "--output", "json"])
        .run()
        .await
        .code(0)
        .stderr("");
    let report: serde_json::Value = serde_json::from_slice(&assertion.get_output().stdout).unwrap();
    let rows = report["settings"].as_array().unwrap();
    assert!(rows.contains(&serde_json::json!({
        "setting": "http.ca_cert_file",
        "value": std::path::Path::new("settings").join("ca.pem"),
        "source": "file"
    })));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn local_config_show_reports_config_errors_before_output() {
    cli()
        .args(["local-config", "show", "--output", "json"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains(
            "no credential configured\nhint: set SABNZBD_API_KEY or api_key",
        ));
    cli()
        .args([
            "local-config",
            "show",
            "--config",
            "/nonexistent/sabnzbd/config.toml",
        ])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains(
            "config file /nonexistent/sabnzbd/config.toml does not exist",
        ));
}

#[tokio::test]
async fn local_config_show_tolerates_only_the_declared_adapter_table() {
    let path = config_file("adapter-table", "[mcp]\nread_only = true");
    cli()
        .env("SABNZBD_API_KEY", TEST_KEY)
        .arg("--config")
        .arg(&path)
        .args(["local-config", "show"])
        .run()
        .await
        .code(0)
        .stderr("");

    std::fs::write(
        &path,
        "[mcp]\nread_only = true\n[mcq]\nkey = 'hidden-value'",
    )
    .unwrap();
    cli()
        .env("SABNZBD_API_KEY", TEST_KEY)
        .arg("--config")
        .arg(&path)
        .args(["local-config", "show"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains("mcq").and(contains("hidden-value").not()));
    std::fs::remove_file(path).unwrap();
}

fn instance(server: &MockServer) -> CliRun {
    let mut command = cli();
    command
        .env("SABNZBD_BASE_URL", server.uri())
        .env("SABNZBD_API_KEY", TEST_KEY);
    command
}

#[tokio::test]
async fn captured_instance_results_in_table_and_json() {
    use wiremock::matchers::header_regex;
    for (command, invoke, file, suffix) in [
        (
            "version",
            core_call!(c, c.version()),
            "00-fresh/01-version.json",
            "version",
        ),
        (
            "check-credential",
            core_call!(c, c.check_credential()),
            "10-gates/03-auth-key-api.json",
            "api_key",
        ),
        (
            "check-credential",
            core_call!(c, c.check_credential()),
            "10-gates/04-auth-key-nzb.json",
            "nzb_key",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api"))
            .and(
                reference_body(
                    &server,
                    Credential::api_key(TEST_KEY),
                    sabnzbd_test_support::json_reply(file).unwrap(),
                    invoke,
                )
                .await
                .unwrap(),
            )
            .and(header_regex(
                "user-agent",
                &format!(
                    r"^sabnzbd-cli/{} sabnzbd-rs/",
                    env!("CARGO_PKG_VERSION").replace('.', r"\.")
                ),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(capture(file).unwrap()))
            .expect(2)
            .mount(&server)
            .await;
        for format in ["table", "json"] {
            let mut invocation = instance(&server);
            invocation.env("COMPLETE", "bash");
            if format == "table" {
                invocation.arg(command);
            } else {
                invocation.args(["--output", format, command]);
            }
            let assertion = invocation.run().await.code(0).stderr("");
            insta::assert_snapshot!(
                format!("{suffix}_{format}"),
                std::str::from_utf8(&assertion.get_output().stdout).unwrap()
            );
        }
    }
}

#[tokio::test]
async fn instance_errors_preserve_chains_hints_and_exit_codes() {
    let cases = [
        (
            200,
            "20-errors/12-addurl-no-name.json",
            1,
            "instance refused auth: expects one parameter",
        ),
        (
            403,
            "10-gates/06-missing-key.html",
            1,
            "access denied with api key: key required\nhint: run sabnzbd check-credential and sabnzbd local-config show",
        ),
        (
            200,
            "10-gates/05-auth-key-bad.json",
            1,
            "access denied with api key: key incorrect\nhint: run sabnzbd check-credential and sabnzbd local-config show",
        ),
        (
            403,
            "10-gates/29-forwarded-external.html",
            1,
            "access denied with api key: external access denied",
        ),
        (
            403,
            "10-gates/24-host-not-whitelisted.html",
            1,
            "access denied with api key: hostname verification failed\nhint: use SABnzbd's IP address in the base URL, or add this host name to host_whitelist in SABnzbd under Config > Special",
        ),
        (
            200,
            "20-errors/01-unknown-mode.json",
            1,
            "instance does not support auth",
        ),
        (
            200,
            "90-config-locked/02-set-config.json",
            1,
            "instance configuration locked",
        ),
        (
            200,
            "20-errors/31-status-delete-orphan-no-value.json",
            1,
            "job not found",
        ),
        (
            200,
            "00-fresh/01-version.json",
            4,
            "could not decode auth reply: missing field auth",
        ),
    ];
    for (http, file, code, text) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api"))
            .respond_with(ResponseTemplate::new(http).set_body_bytes(capture(file).unwrap()))
            .expect(1)
            .mount(&server)
            .await;
        instance(&server)
            .arg("check-credential")
            .run()
            .await
            .code(code)
            .stdout("")
            .stderr(format!("sabnzbd: {text}\n"));
    }
}

#[tokio::test]
async fn oversized_gzip_reply_exits_with_unknown_outcome() {
    // Hand-written: a gzip version reply padded past the 64 MiB limit.
    let gzip = include_bytes!("../../sabnzbd-core/tests/hand-written/oversized-version.json.gz");
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-encoding", "gzip")
                .set_body_bytes(gzip.as_slice()),
        )
        .expect(1)
        .mount(&server)
        .await;
    instance(&server)
        .arg("version")
        .run()
        .await
        .code(4)
        .stdout("")
        .stderr("sabnzbd: version reply exceeds the 67108864 byte limit\n");
}

#[tokio::test]
async fn refusals_show_the_stated_reason() {
    for (body, text) in [
        (
            "External internet access denied - https://sabnzbd.org/access-denied - X-Forwarded-For received from 172.18.0.5, which is not in xff_trusted_hosts",
            "external access denied: X-Forwarded-For received from 172.18.0.5, which is not in xff_trusted_hosts",
        ),
        (
            "<html><body>403 Forbidden</body></html>",
            "refused with an unrecognized reply, possibly from a proxy",
        ),
        // SABnzbd sends an empty 403 when API warnings are off.
        (
            "",
            "check the key, external access and hostname verification; try version()\nhint: run sabnzbd version, which needs no key; if that is refused too, SABnzbd is refusing your address or host name",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(403).set_body_string(body))
            .expect(1)
            .mount(&server)
            .await;
        instance(&server)
            .arg("version")
            .run()
            .await
            .code(1)
            .stdout("")
            .stderr(format!("sabnzbd: access denied with api key: {text}\n"));
    }
}

#[tokio::test]
async fn http_429_exits_one_and_500_exits_four() {
    for (status, code) in [(429, 1), (500, 4)] {
        let server = MockServer::start().await;
        // Hand-written proxy failure: SABnzbd does not send these statuses.
        Mock::given(method("POST"))
            .and(path("/api"))
            .respond_with(ResponseTemplate::new(status).set_body_string(format!(
                "upstream failure {TEST_KEY} https://backend.internal/?password=query-secret"
            )))
            .expect(1)
            .mount(&server)
            .await;
        let assertion = instance(&server)
            .args(["version", "-vvv"])
            .run()
            .await
            .code(code)
            .stdout("")
            .stderr(contains(format!(
                "sabnzbd: unexpected http status {status}\n"
            )));
        let stderr = String::from_utf8_lossy(&assertion.get_output().stderr);
        for secret in [TEST_KEY, "query-secret", "backend.internal"] {
            assert!(!stderr.contains(secret));
        }
    }
}

#[tokio::test]
async fn a_missing_path_suggests_checking_the_base_url() {
    let server = MockServer::start().await;
    // SABnzbd 5.1 answers a path it does not know with a 404. From 5.2 on it redirects.
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    instance(&server)
        .arg("version")
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr("sabnzbd: unexpected http status 404\nhint: the base URL may be wrong; run sabnzbd local-config show to see it\n");
}

#[tokio::test]
async fn redirect_is_not_followed_and_its_location_is_redacted() {
    let server = MockServer::start().await;
    // Hand-written intermediary redirect. Its location contains a credential.
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "location",
            "https://elsewhere.example/x?password=secret-value",
        ))
        .expect(1)
        .mount(&server)
        .await;
    instance(&server)
        .arg("version")
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(
            "sabnzbd: redirected (http 302) to https://elsewhere.example/x?password=********\nhint: the base URL may be wrong; run sabnzbd local-config show to see it\n",
        );
}

#[tokio::test]
async fn connect_failure_prints_the_whole_chain_and_base_url_hint() {
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    cli()
        .env("SABNZBD_API_KEY", TEST_KEY)
        .args(["version", "--base-url", &format!("http://{address}")])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(
            contains(format!(
                "sabnzbd: connection failed for http://{address}/: error sending request:"
            ))
            .and(contains(
                "hint: run sabnzbd local-config show to see the base URL in use",
            )),
        );
}

#[tokio::test]
async fn startup_diagnostics_keep_credentials_out_of_logs() {
    let config = config_file(TEST_KEY, "");
    let address = format!("https://user:password@localhost/{TEST_KEY}?key=query-secret");
    let assertion = cli()
        .arg("--config")
        .arg(&config)
        .env("SABNZBD_API_KEY", TEST_KEY)
        .args(["version", "-vv", "--base-url", &address])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr(contains("starting command").and(contains("invalid base url")));
    let stderr = String::from_utf8_lossy(&assertion.get_output().stderr);
    for secret in [TEST_KEY, "password", "query-secret"] {
        assert!(!stderr.contains(secret), "{stderr}");
    }
    std::fs::remove_file(config).unwrap();
}

#[tokio::test]
async fn logging_ladder_and_precedence() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_bytes(capture("00-fresh/01-version.json").unwrap()),
        )
        .mount(&server)
        .await;
    let config = config_file("log-ladder", "[log]\nlevel='debug'\n");
    for (flags, file, env, rust, warn, info, debug) in [
        ("", false, None, None, false, false, false),
        ("-v", false, None, None, true, false, false),
        ("-vv", false, None, None, true, true, false),
        ("-vvv", false, None, None, true, true, true),
        ("-vvvv", false, None, None, true, true, true),
        ("-q", false, None, None, false, false, false),
        ("", true, None, None, true, true, true),
        ("", true, Some("info"), None, true, true, false),
        ("-q", true, Some("debug"), None, false, false, false),
        ("-vv", false, None, Some(" "), true, true, false),
        (
            "-q",
            true,
            Some("loud"),
            Some("sabnzbd=info,sabnzbd_core=debug"),
            true,
            true,
            true,
        ),
    ] {
        let mut invocation = instance(&server);
        invocation
            .env("SABNZBD_HTTP_DANGER_ACCEPT_INVALID_CERTS", "true")
            .arg("version");
        if !flags.is_empty() {
            invocation.arg(flags);
        }
        if file {
            invocation.arg("--config").arg(&config);
        }
        if let Some(env) = env {
            invocation.env("SABNZBD_LOG_LEVEL", env);
        }
        if let Some(rust) = rust {
            invocation.env("RUST_LOG", rust);
        }
        let assertion = invocation.run().await.code(0).stdout(contains("5.1.3"));
        let stderr = String::from_utf8_lossy(&assertion.get_output().stderr);
        assert_eq!(
            stderr.contains("accepts invalid TLS certificates"),
            warn,
            "{stderr}"
        );
        assert_eq!(
            stderr.matches("starting command").count(),
            usize::from(info),
            "{stderr}"
        );
        assert_eq!(stderr.contains("sabnzbd request"), debug, "{stderr}");
        assert!(
            !stderr.contains('\x1b') && !stderr.contains("ignoring invalid"),
            "{stderr}"
        );
        if info {
            assert!(stderr.contains(&server.uri()));
        }
        if file && info {
            assert!(stderr.contains(config.to_str().unwrap()));
        }
    }
    std::fs::remove_file(config).unwrap();
}

#[tokio::test]
async fn stdout_broken_pipe_succeeds_and_other_write_error_exits_one() {
    struct FailingWriter(io::ErrorKind);

    impl io::Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(self.0, "simulated stdout failure"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::new(self.0, "simulated stdout failure"))
        }
    }

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_bytes(capture("00-fresh/01-version.json").unwrap()),
        )
        .expect(2)
        .mount(&server)
        .await;

    for args in [
        &["completions", "bash"][..],
        &["--version"],
        &["--help"],
        &["version", "--output", "json"],
        &["local-config", "show", "--output", "csv"],
    ] {
        for (kind, expected_code) in [
            (io::ErrorKind::BrokenPipe, 0),
            (io::ErrorKind::WriteZero, 1),
        ] {
            let mut invocation = instance(&server);
            invocation.args(args).stdout_writer(FailingWriter(kind));
            let assertion = invocation.run().await.code(expected_code);
            if expected_code == 0 {
                assertion.stderr("");
            } else {
                assertion.stderr(contains("sabnzbd: "));
            }
        }
    }
}

#[tokio::test]
async fn performance_client_times_out_at_the_effective_request_deadline() {
    for (configured_secs, expected_secs) in [(30, 600), (900, 900)] {
        let server = MockServer::start().await;
        let (request_seen, request_arrival) = std::sync::mpsc::channel();
        let reply =
            sabnzbd_test_support::json_reply("50-status/07-status-calculate-performance.json")
                .unwrap();
        let expected_body = reference_body(
            &server,
            Credential::api_key("test-key"),
            reply.clone(),
            core_call!(c, c.instance().test_performance()),
        )
        .await
        .unwrap();
        let response = reply.set_delay(Duration::from_hours(1));
        Mock::given(method("POST"))
            .and(path("/api"))
            .and(expected_body)
            .respond_with(move |_: &wiremock::Request| {
                request_seen.send(()).unwrap();
                response.clone()
            })
            .mount(&server)
            .await;

        let expected = Duration::from_secs(expected_secs);
        let mut invocation = cli();
        invocation
            .env("SABNZBD_BASE_URL", server.uri())
            .env("SABNZBD_API_KEY", "test-key")
            .env(
                "SABNZBD_HTTP_REQUEST_TIMEOUT_SECS",
                configured_secs.to_string(),
            )
            .args(["instance", "test-performance", "--output", "json"]);

        tokio::time::pause();
        // Keep virtual time stationary until the HTTP request reaches the mock.
        let wait_for_request = tokio::task::spawn_blocking(move || {
            request_arrival.recv_timeout(Duration::from_secs(5))
        });
        let started = tokio::time::Instant::now();
        let result = tokio::time::timeout(
            expected.checked_add(Duration::from_secs(1)).unwrap(),
            invocation.run(),
        )
        .await;
        let elapsed = started.elapsed();
        tokio::time::resume();

        wait_for_request.await.unwrap().unwrap();
        result
            .unwrap()
            .code(4)
            .stdout("")
            .stderr(contains("timed out"));
        assert!(
            elapsed.abs_diff(expected) <= Duration::from_millis(1),
            "configured {configured_secs}s: expected {expected:?}, got {elapsed:?}"
        );
    }
}

async fn command_instance(invoke: CoreCall, file: &str, requests: u64) -> io::Result<MockServer> {
    capture_instance(Credential::api_key(TEST_KEY), file, requests, invoke).await
}

/// Like [`command_instance`], but answers with a capture the test has edited.
async fn edited_instance(
    invoke: CoreCall,
    reply: serde_json::Value,
    requests: u64,
) -> Result<MockServer> {
    let server = MockServer::start().await;
    let reply = ResponseTemplate::new(200).set_body_json(reply);
    mock_for(&server, Credential::api_key(TEST_KEY), reply, invoke)
        .await?
        .expect(requests)
        .mount(&server)
        .await;
    Ok(server)
}

const ADD_SOURCES: &[(&[&str], CoreCall, &str, bool)] = &[
    (
        &["http://fakenews:8000/nzb/slow-foxtrot.nzb"],
        core_call!(
            c,
            c.queue().add_url(
                &input::NzbUrl::new("http://fakenews:8000/nzb/slow-foxtrot.nzb")?,
                &AddOptions::new()
            )
        ),
        "30-queue/10-addurl.json",
        true,
    ),
    (
        &[
            "https://host/job.nzb",
            "--password",
            "pass+word&",
            "--no-script",
        ],
        core_call!(
            c,
            c.queue().add_url(
                &input::NzbUrl::new("https://host/job.nzb")?,
                &AddOptions::new()
                    .password("pass+word&")
                    .script(input::ScriptChoice::NoScript)
            )
        ),
        "30-queue/10-addurl.json",
        false,
    ),
    (
        &[
            "/nzb/pack-slow.nzb",
            "--on-instance",
            "--category",
            "movies",
            "--name",
            "Rig.Pack",
        ],
        core_call!(
            c,
            c.queue().add_path(
                &input::NonBlank::new("/nzb/pack-slow.nzb")?,
                &AddOptions::new()
                    .category(input::CategoryName::named("movies")?)
                    .name("Rig.Pack")
            )
        ),
        "30-queue/09-addlocalfile.json",
        false,
    ),
];

#[tokio::test]
async fn add_url_and_instance_path_send_the_selected_form() {
    for &(args, invoke, file, snapshot) in ADD_SOURCES {
        let formats: &[&str] = if snapshot {
            &["table", "json"]
        } else {
            &["json"]
        };
        let server = capture_instance(
            Credential::nzb_key(TEST_KEY),
            file,
            formats.len() as u64,
            invoke,
        )
        .await
        .unwrap();
        for format in formats {
            let result = instance(&server)
                .env_remove("SABNZBD_API_KEY")
                .env("SABNZBD_NZB_KEY", TEST_KEY)
                .arg("add")
                .args(args)
                .args(["--output", format])
                .run()
                .await
                .code(0)
                .stderr("");
            if snapshot {
                let stdout = std::str::from_utf8(&result.get_output().stdout).unwrap();
                insta::assert_snapshot!(format!("add_{format}"), stdout);
            } else if args.contains(&"--on-instance") {
                let stdout = std::str::from_utf8(&result.get_output().stdout).unwrap();
                insta::assert_snapshot!("add_instance_path_json", stdout);
            }
        }
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            formats.len()
        );
    }
}

#[tokio::test]
async fn add_routes_uppercase_https_as_a_url() {
    let url = "HTTPS://example.test/a.nzb";
    let server = command_instance(
        core_call!(
            c,
            c.queue().add_url(
                &input::NzbUrl::new("HTTPS://example.test/a.nzb")?,
                &AddOptions::new()
            )
        ),
        "30-queue/10-addurl.json",
        1,
    )
    .await
    .unwrap();
    instance(&server)
        .args(["add", url])
        .run()
        .await
        .code(0)
        .stderr("");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    instance(&server)
        .args(["add", url, "--on-instance"])
        .run()
        .await
        .code(2)
        .stdout("")
        .stderr(contains("--on-instance requires a path on the instance"));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn add_file_and_stdin_upload_the_expected_name_bytes_and_options() {
    let fixture_path = TINY_NZB_PATH;
    for (args, stdin, filename, options, reply) in [
        (
            &[
                fixture_path,
                "--name",
                "Renamed",
                "--category",
                "*",
                "--priority",
                "high",
                "--script",
                "ok.sh",
                "--post-processing",
                "delete",
            ][..],
            false,
            "tiny.nzb",
            AddOptions::new()
                .name("Renamed")
                .category(input::CategoryName::DEFAULT)
                .script(input::ScriptChoice::Named(
                    input::ScriptName::new("ok.sh").unwrap(),
                ))
                .priority(input::Priority::High)
                .post_processing_level(input::PostProcessingLevel::Delete),
            "30-queue/03-addfile-options.json",
        ),
        (
            &[
                "-",
                "--name",
                "From Stdin",
                "--paused",
                "--post-processing",
                "download-only",
            ],
            true,
            "From Stdin.nzb",
            AddOptions::new()
                .name("From Stdin")
                .paused()
                .post_processing_level(input::PostProcessingLevel::DownloadOnly),
            "30-queue/05-addfile-paused.json",
        ),
        (
            &[fixture_path],
            false,
            "tiny.nzb",
            AddOptions::new(),
            "30-queue/07-addfile-nzb-key.json",
        ),
    ] {
        let server = capture_instance(Credential::nzb_key(TEST_KEY), reply, 1, |c| async move {
            c.queue()
                .add_upload(&NzbUpload::new(filename, TINY_NZB)?, &options)
                .await
                .map(|_| ())
        })
        .await
        .unwrap();
        let mut command = instance(&server);
        command
            .env_remove("SABNZBD_API_KEY")
            .env("SABNZBD_NZB_KEY", TEST_KEY)
            .arg("add")
            .args(args);
        if stdin {
            command.write_stdin(TINY_NZB);
        }
        if args == [fixture_path] {
            command.args(["--output", "json"]);
        }
        let assertion = command.run().await.code(0).stderr("");
        if args == [fixture_path] {
            let stdout = std::str::from_utf8(&assertion.get_output().stdout).unwrap();
            insta::assert_snapshot!("add_upload_json", stdout);
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn add_rejects_invalid_sources_and_options_without_requests() {
    let server = MockServer::start().await;
    for (args, diagnostic) in [
        (
            &["http://host/job.nzb", "--on-instance"][..],
            "--on-instance requires a path",
        ),
        (&["-", "--on-instance"], "--on-instance requires a path"),
        (&["-"], "add - requires --name"),
        (&["-", "--name", "Empty"], "expected nonempty file contents"),
        (&["/nonexistent/job.nzb"], "cannot read NZB file"),
        (
            &["job.nzb", "--paused", "--priority", "force"],
            "cannot be used with",
        ),
        (
            &["job.nzb", "--no-script", "--script", "ok.sh"],
            "cannot be used with",
        ),
        (&["job.nzb", "--priority", "repair"], "invalid value"),
        (
            &["job.nzb", "--post-processing", "download_only"],
            "invalid value",
        ),
        (
            &["/nzb/job.nzb", "--on-instance", "--script", "None"],
            "expected a name other than None or Default",
        ),
    ] {
        instance(&server)
            .arg("add")
            .args(args)
            .write_stdin("")
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains(diagnostic));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn add_rejects_terminal_stdin_before_loading_config() {
    cli()
        .args([
            "--config",
            "/nonexistent/sabnzbd/config.toml",
            "add",
            "-",
            "--name",
            "Episode",
        ])
        .stdin_tty(true)
        .run()
        .await
        .code(2)
        .stdout("")
        .stderr(contains("standard input is a terminal"));
}

#[tokio::test]
async fn add_reports_a_missing_instance_path() {
    let server = command_instance(
        core_call!(
            c,
            c.queue()
                .add_path(&input::NonBlank::new("/nzb/nope.nzb")?, &AddOptions::new())
        ),
        "20-errors/73-addlocalfile-missing-file.json",
        1,
    )
    .await
    .unwrap();
    instance(&server)
        .args(["add", "/nzb/nope.nzb", "--on-instance"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr("sabnzbd: nzb path not found\n");
}

const PACK_JOB: &str = "745397fa-4954-4481-aa0e-970db15ed158";

#[tokio::test]
async fn queue_list_and_files_snapshot_every_format() {
    for (name, invoke, file, args) in [
        (
            "queue_list",
            core_call!(
                c,
                c.queue()
                    .list(&QueueQuery::new().limit(input::list_limit(50)?))
            ),
            "35-files/02-queue-partway.json",
            vec!["queue", "list"],
        ),
        (
            "queue_files",
            core_call!(c, c.queue().files(&JobId::new(PACK_JOB)?)),
            "35-files/01-get-files-partway.json",
            vec!["queue", "files", PACK_JOB],
        ),
    ] {
        let server = command_instance(invoke, file, 3).await.unwrap();
        for format in ["table", "json", "csv"] {
            let assertion = instance(&server)
                .env("TZ", "America/Phoenix")
                .args(&args)
                .args(["--output", format])
                .run()
                .await
                .code(0)
                .stderr("");
            insta::assert_snapshot!(
                format!("{name}_{format}"),
                std::str::from_utf8(&assertion.get_output().stdout).unwrap()
            );
        }
    }
}

#[tokio::test]
async fn queue_table_escapes_instance_control_characters() {
    // Edited reply: 35-files/02-queue-partway.json. Replace the first job's filename
    // and the queue status with strings containing control characters to test table escaping.
    let mut reply: serde_json::Value =
        serde_json::from_slice(&capture("35-files/02-queue-partway.json").unwrap()).unwrap();
    *reply.pointer_mut("/queue/slots/0/filename").unwrap() =
        serde_json::json!("Rig\x1b.Pack\r.Files\x07");
    *reply.pointer_mut("/queue/status").unwrap() = serde_json::json!("Status\u{85}");
    let server = edited_instance(
        core_call!(
            c,
            c.queue()
                .list(&QueueQuery::new().limit(input::list_limit(50)?))
        ),
        reply,
        1,
    )
    .await
    .unwrap();

    let output = instance(&server)
        .args(["queue", "list", "--output", "table"])
        .run()
        .await
        .success()
        .stderr("");
    let stdout = std::str::from_utf8(&output.get_output().stdout).unwrap();
    assert!(stdout.chars().all(|c| c == '\n' || !c.is_control()));
    assert!(stdout.contains(r"Rig\u{1b}.Pack\u{d}.Files\u{7}"));
    assert!(stdout.contains(r"Queue: Status\u{85} |"));
}

#[tokio::test]
async fn add_table_escapes_instance_job_id() {
    // Edited reply: 30-queue/10-addurl.json. Replace the first returned job ID with
    // a string containing control characters to test escaping in the add confirmation.
    let mut reply: serde_json::Value =
        serde_json::from_slice(&capture("30-queue/10-addurl.json").unwrap()).unwrap();
    *reply.pointer_mut("/nzo_ids/0").unwrap() =
        serde_json::json!("job\x1b-id\r-added\x07-\x7f-\u{85}");
    let (args, invoke, _, _) = ADD_SOURCES[0];
    let server = edited_instance(invoke, reply, 1).await.unwrap();

    let output = instance(&server)
        .arg("add")
        .args(args)
        .run()
        .await
        .success()
        .stderr("");
    let stdout = std::str::from_utf8(&output.get_output().stdout).unwrap();
    assert!(stdout.chars().all(|c| c == '\n' || !c.is_control()));
    assert_eq!(
        stdout,
        "SABnzbd reported job ID job\\u{1b}-id\\u{d}-added\\u{7}-\\u{7f}-\\u{85}.\n"
    );
}

#[tokio::test]
async fn history_retry_table_escapes_instance_job_id() {
    // Edited reply: 40-history/29-retry.json. Replace the returned job ID with
    // a string containing control characters to test escaping in the retry confirmation.
    let mut reply: serde_json::Value =
        serde_json::from_slice(&capture("40-history/29-retry.json").unwrap()).unwrap();
    *reply.pointer_mut("/nzo_id").unwrap() = serde_json::json!("job\x1b-id\r-retried\x07");
    let server = edited_instance(
        core_call!(
            c,
            c.history()
                .retry(&JobId::new(HISTORY_FAILED_JOB)?, &RetryOptions::new())
        ),
        reply,
        1,
    )
    .await
    .unwrap();

    let output = instance(&server)
        .args(["history", "retry", HISTORY_FAILED_JOB])
        .run()
        .await
        .success()
        .stderr("");
    let stdout = std::str::from_utf8(&output.get_output().stdout).unwrap();
    assert!(stdout.chars().all(|c| c == '\n' || !c.is_control()));
    assert_eq!(
        stdout,
        "Retried as job job\\u{1b}-id\\u{d}-retried\\u{7}.\n"
    );
}

#[tokio::test]
async fn instance_config_set_table_escapes_stored_value() {
    // Edited reply: 60-config/22-set-config-list.json. Replace the first unwanted
    // extension with a string containing control characters to test escaping of the stored value.
    let mut reply: serde_json::Value =
        serde_json::from_slice(&capture("60-config/22-set-config-list.json").unwrap()).unwrap();
    *reply
        .pointer_mut("/config/misc/unwanted_extensions/0")
        .unwrap() = serde_json::json!("e\x1bx\re\x07");
    let server = edited_instance(
        core_call!(
            c,
            c.instance_config().set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "unwanted_extensions")?
                    .change(vec!["exe", "com"])?
            )
        ),
        reply,
        1,
    )
    .await
    .unwrap();

    let output = instance(&server)
        .args([
            "instance-config",
            "set",
            "misc",
            "unwanted_extensions",
            "exe, com",
            "--yes",
        ])
        .run()
        .await
        .success()
        .stderr(not_stored_as_given("unwanted_extensions"));
    let stdout = std::str::from_utf8(&output.get_output().stdout).unwrap();
    assert!(stdout.chars().all(|c| c == '\n' || !c.is_control()));
    assert_eq!(stdout, "Stored value: e\\u{1b}x\\u{d}e\\u{7},com\n");
}

#[tokio::test]
async fn queue_list_forwards_filters_and_explicit_paging() {
    let server = command_instance(
        core_call!(
            c,
            c.queue().list(
                &QueueQuery::new()
                    .search("Rig")
                    .categories(input::NonEmpty::new([
                        input::CategoryFilter::new("*")?,
                        input::CategoryFilter::new("tv")?
                    ])?)
                    .priorities(input::NonEmpty::new([
                        input::Priority::Low,
                        input::Priority::Force
                    ])?)
                    .job_ids(input::NonEmpty::new([
                        JobId::new("one")?,
                        JobId::new("two")?
                    ])?)
                    .start(1)
                    .limit(input::list_limit(2)?)
            )
        ),
        "20-errors/55-queue-nzo-ids-unknown.json",
        1,
    )
    .await
    .unwrap();
    instance(&server)
        .args([
            "queue",
            "list",
            "--search",
            "Rig",
            "--category",
            "*",
            "--category",
            "tv",
            "--priority",
            "low",
            "--priority",
            "force",
            "--job",
            "one",
            "--job",
            "two",
            "--start",
            "1",
            "--limit",
            "2",
        ])
        .run()
        .await
        .code(0)
        .stderr("");
}

#[tokio::test]
async fn queue_commands_reject_invalid_input_without_requests() {
    let server = MockServer::start().await;
    for (args, diagnostic) in [
        (
            &["list", "--search", "a", "--search", "b"][..],
            "cannot be used multiple times",
        ),
        (&["list", "--limit", "1", "--all"], "cannot be used with"),
        (&["list", "--limit", "0"], "expected a positive limit"),
        (&["list", "--priority", "repair"], "invalid value"),
        (
            &["list", "--category", "tv,movies"],
            "cannot contain a comma",
        ),
        (
            &["list", "--job", "one,two"],
            "expected one nonempty job id",
        ),
        (&["files", "all"], "expected one nonempty job id"),
    ] {
        instance(&server)
            .arg("queue")
            .args(args)
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains(diagnostic));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_short_queue_page_does_not_report_truncation() {
    // The capture supplies two of fourteen jobs. A default limit of 50 did not cut it short.
    let file = "30-queue/20-queue-limit.json";
    for (invoke, flags) in [
        (
            core_call!(
                c,
                c.queue()
                    .list(&QueueQuery::new().start(1).limit(input::list_limit(50)?))
            ),
            vec![],
        ),
        (
            core_call!(
                c,
                c.queue()
                    .list(&QueueQuery::new().start(1).limit(input::list_limit(2)?))
            ),
            vec!["--limit", "2"],
        ),
        (
            core_call!(c, c.queue().list(&QueueQuery::new().start(1))),
            vec!["--all"],
        ),
    ] {
        let server = command_instance(invoke, file, 1).await.unwrap();
        instance(&server)
            .args(["queue", "list", "-q", "--start", "1", "--output", "csv"])
            .args(flags)
            .run()
            .await
            .code(0)
            .stderr("");
    }
}

#[tokio::test]
async fn a_cut_short_queue_listing_reports_truncation_in_quiet_mode() -> Result<()> {
    // Edited reply: 30-queue/20-queue-limit.json. Repeat jobs with distinct IDs
    // to fill the default page and raise the match total to leave one job beyond it.
    let reply = full_default_page("30-queue/20-queue-limit.json", "queue")?;
    assert_quiet_listing_notice(
        "queue",
        reply,
        core_call!(
            c,
            c.queue()
                .list(&QueueQuery::new().limit(input::list_limit(50)?))
        ),
        core_call!(c, c.queue().list(&QueueQuery::new())),
    )
    .await
}

#[tokio::test]
async fn a_cut_short_history_listing_reports_truncation_in_quiet_mode() -> Result<()> {
    // Edited reply: 40-history/04-history-page.json. Repeat jobs with distinct IDs
    // to fill the default page and raise the history total to leave one job beyond it.
    let reply = full_default_page("40-history/04-history-page.json", "history")?;
    assert_quiet_listing_notice(
        "history",
        reply,
        core_call!(
            c,
            c.history()
                .list(&HistoryQuery::new().limit(input::list_limit(50)?))
        ),
        core_call!(c, c.history().list(&HistoryQuery::new())),
    )
    .await
}

fn full_default_page(file: &str, group: &str) -> Result<serde_json::Value> {
    let mut reply: serde_json::Value = serde_json::from_slice(&capture(file)?)?;
    let listing = reply
        .get_mut(group)
        .and_then(serde_json::Value::as_object_mut)
        .with_context(|| format!("{file} is missing the {group} object"))?;
    let jobs = listing
        .get_mut("slots")
        .and_then(serde_json::Value::as_array_mut)
        .context("listing is missing its slots array")?;
    anyhow::ensure!(!jobs.is_empty(), "{file} has no jobs to repeat");
    *jobs = jobs
        .iter()
        .cycle()
        .take(50)
        .cloned()
        .enumerate()
        .map(|(index, mut job)| {
            let id = job.get_mut("nzo_id").context("job is missing its nzo_id")?;
            let captured_id = id.as_str().context("job nzo_id must be a string")?;
            *id = serde_json::json!(format!("{captured_id}-{index}"));
            Ok(job)
        })
        .collect::<Result<_>>()?;
    *listing
        .get_mut("noofslots")
        .context("listing is missing its noofslots total")? = serde_json::json!(51);
    Ok(reply)
}

async fn assert_quiet_listing_notice(
    group: &str,
    reply: serde_json::Value,
    limited: CoreCall,
    unlimited: CoreCall,
) -> Result<()> {
    let server = MockServer::start().await;
    let reply = ResponseTemplate::new(200).set_body_json(reply);
    for (invoke, times) in [(limited, 2), (unlimited, 1)] {
        mock_for(
            &server,
            Credential::api_key(TEST_KEY),
            reply.clone(),
            invoke,
        )
        .await?
        .expect(times)
        .mount(&server)
        .await;
    }
    for (flags, stderr) in [
        (
            &[][..],
            "sabnzbd: showed 50 of 51 jobs; use --all for the rest\n",
        ),
        (&["--limit", "50"], ""),
        (&["--all"], ""),
    ] {
        instance(&server)
            .args([group, "list", "-q"])
            .args(flags)
            .run()
            .await
            .success()
            .stderr(stderr);
    }
    Ok(())
}

#[tokio::test]
async fn empty_queue_listings_keep_their_headers() {
    for (invoke, file, args, heading) in [
        (
            core_call!(
                c,
                c.queue()
                    .list(&QueueQuery::new().limit(input::list_limit(50)?))
            ),
            "20-errors/55-queue-nzo-ids-unknown.json",
            vec!["list"],
            "Time left",
        ),
        (
            core_call!(c, c.queue().files(&JobId::new(MISSING_JOB)?)),
            "20-errors/49-get-files-unknown.json",
            vec!["files", MISSING_JOB],
            "Name",
        ),
    ] {
        let server = command_instance(invoke, file, 2).await.unwrap();
        let result = instance(&server)
            .arg("queue")
            .args(&args)
            .args(["--output", "csv"])
            .run()
            .await
            .code(0)
            .stderr("");
        let csv = std::str::from_utf8(&result.get_output().stdout).unwrap();
        assert_eq!(csv.lines().count(), 1);
        assert!(csv.starts_with("id,"));
        instance(&server)
            .arg("queue")
            .args(&args)
            .run()
            .await
            .code(0)
            .stderr("")
            .stdout(contains(heading));
    }
}

const CHANGED_JOB: &str = "3061944e-0660-481b-8bfe-984569d9b86b";
const MOVE_FILES_JOB: &str = "f9838c8a-1f92-4f4f-842e-732ceba7bf34";
const MOVE_FILE: &str = "SABnzbd_nzf_f8v_1528";

struct QueueWriteCase {
    args: &'static [&'static str],
    invoke: CoreCall,
    capture: &'static str,
}

const QUEUE_WRITES: &[QueueWriteCase] = &[
    QueueWriteCase {
        args: &["pause"],
        invoke: core_call!(c, c.queue().pause()),
        capture: "30-queue/01-pause.json",
    },
    QueueWriteCase {
        args: &["pause", "--for", "10m"],
        invoke: core_call!(c, c.queue().pause_for(Duration::from_secs(600).try_into()?)),
        capture: "60-config/55-set-pause.json",
    },
    QueueWriteCase {
        args: &["resume"],
        invoke: core_call!(c, c.queue().resume()),
        capture: "30-queue/18-resume.json",
    },
    QueueWriteCase {
        args: &[
            "pause-jobs",
            "21e8388e-5fe5-4ab2-b4a9-4197ae7724dc",
            DELETE_JOB,
            MISSING_JOB,
        ],
        invoke: core_call!(
            c,
            c.queue().pause_jobs(&input::NonEmpty::new([
                JobId::new("21e8388e-5fe5-4ab2-b4a9-4197ae7724dc")?,
                JobId::new(DELETE_JOB)?,
                JobId::new(MISSING_JOB)?
            ])?)
        ),
        capture: "30-queue/37-queue-pause-jobs.json",
    },
    QueueWriteCase {
        args: &[
            "resume-jobs",
            "21e8388e-5fe5-4ab2-b4a9-4197ae7724dc",
            DELETE_JOB,
        ],
        invoke: core_call!(
            c,
            c.queue().resume_jobs(&input::NonEmpty::new([
                JobId::new("21e8388e-5fe5-4ab2-b4a9-4197ae7724dc")?,
                JobId::new(DELETE_JOB)?
            ])?)
        ),
        capture: "30-queue/39-queue-resume-jobs.json",
    },
    QueueWriteCase {
        args: &["stop", "d2f0ceca-dfb6-4247-ae12-a837fa6ea7ed"],
        invoke: core_call!(
            c,
            c.queue()
                .stop(&JobId::new("d2f0ceca-dfb6-4247-ae12-a837fa6ea7ed")?)
        ),
        capture: "30-queue/89-priority-stop.json",
    },
    QueueWriteCase {
        args: &["set-priority", CHANGED_JOB, "high"],
        invoke: core_call!(
            c,
            c.queue()
                .set_priority(&JobId::new(CHANGED_JOB)?, input::Priority::High)
        ),
        capture: "30-queue/40-priority.json",
    },
    QueueWriteCase {
        args: &["set-category", CHANGED_JOB, "movies"],
        invoke: core_call!(
            c,
            c.queue().set_category(
                &JobId::new(CHANGED_JOB)?,
                &input::CategoryName::named("movies")?
            )
        ),
        capture: "30-queue/59-change-cat.json",
    },
    QueueWriteCase {
        args: &["set-script", CHANGED_JOB, "sleep.sh"],
        invoke: core_call!(
            c,
            c.queue().set_script(
                &JobId::new(CHANGED_JOB)?,
                &input::ScriptChoice::Named(input::ScriptName::new("sleep.sh")?)
            )
        ),
        capture: "30-queue/62-change-script.json",
    },
    QueueWriteCase {
        args: &["set-post-processing-level", CHANGED_JOB, "download-only"],
        invoke: core_call!(
            c,
            c.queue().set_post_processing_level(
                &JobId::new(CHANGED_JOB)?,
                input::PostProcessingLevel::DownloadOnly
            )
        ),
        capture: "30-queue/64-change-opts.json",
    },
    QueueWriteCase {
        args: &["move-job", CHANGED_JOB, "0"],
        invoke: core_call!(c, c.queue().move_job(&JobId::new(CHANGED_JOB)?, 0)),
        capture: "30-queue/57-switch-index.json",
    },
    QueueWriteCase {
        args: &[
            "rename",
            CHANGED_JOB,
            "Rig.Renamed.Again",
            "--password",
            "pw-in-value3",
        ],
        invoke: core_call!(
            c,
            c.queue().rename(
                &JobId::new(CHANGED_JOB)?,
                &input::NonBlank::new("Rig.Renamed.Again")?,
                Some("pw-in-value3")
            )
        ),
        capture: "30-queue/52-rename-with-password.json",
    },
    QueueWriteCase {
        args: &["sort", "size"],
        invoke: core_call!(
            c,
            c.queue().sort(QueueSortKey::Size, SortDirection::Ascending)
        ),
        capture: "30-queue/77-sort-size.json",
    },
    QueueWriteCase {
        args: &["set-speed-limit", "200K"],
        invoke: core_call!(c, c.queue().set_speed_limit(204_800.try_into()?)),
        capture: "60-config/49-speedlimit-bytes.json",
    },
    QueueWriteCase {
        args: &["set-speed-limit-percent", "50"],
        invoke: core_call!(c, c.queue().set_speed_limit_percent(50.try_into()?)),
        capture: "60-config/45-speedlimit-percent-sign.json",
    },
    QueueWriteCase {
        args: &["clear-speed-limit"],
        invoke: core_call!(c, c.queue().clear_speed_limit()),
        capture: "60-config/51-speedlimit-zero.json",
    },
    QueueWriteCase {
        args: &["clear-on-finish-action"],
        invoke: core_call!(c, c.queue().clear_on_finish_action()),
        capture: "30-queue/85-complete-action-clear.json",
    },
    QueueWriteCase {
        args: &[
            "move-files",
            MOVE_FILES_JOB,
            MOVE_FILE,
            "SABnzbd_nzf_l0ca5y79",
            "--to",
            "top",
        ],
        invoke: core_call!(
            c,
            c.queue().move_files(
                &JobId::new(MOVE_FILES_JOB)?,
                &input::NonEmpty::new([
                    JobFileId::new("SABnzbd_nzf_f8v_1528")?,
                    JobFileId::new("SABnzbd_nzf_l0ca5y79")?
                ])?,
                FileMove::Top
            )
        ),
        capture: "30-queue/68-move-nzf-bulk-top.json",
    },
];

#[tokio::test]
async fn queue_writes_snapshot_table_and_json_and_reject_csv_and_yes() {
    for case in QUEUE_WRITES {
        let server = command_instance(case.invoke, case.capture, 2)
            .await
            .unwrap();
        let name = if case.args.starts_with(&["pause", "--for"]) {
            "pause_for".to_owned()
        } else {
            case.args[0].replace('-', "_")
        };
        for format in ["table", "json"] {
            let assertion = instance(&server)
                .arg("queue")
                .args(case.args)
                .args(["--output", format])
                .run()
                .await
                .code(0)
                .stderr("");
            insta::assert_snapshot!(
                format!("queue_{name}_{format}"),
                std::str::from_utf8(&assertion.get_output().stdout).unwrap()
            );
        }
        instance(&server)
            .arg("queue")
            .args(case.args)
            .args(["--output", "csv"])
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(
                "sabnzbd: this command has no rows for --output csv\nhint: use --output json\n",
            );
        instance(&server)
            .arg("queue")
            .args(case.args)
            .arg("--yes")
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains("unexpected argument '--yes'"));
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
}

const DELETE_JOB: &str = "3cea1fcb-146a-46e4-a3db-0a8fa1b03213";
const FILE_JOB: &str = "f9838c8a-1f92-4f4f-842e-732ceba7bf34";
const DELETE_FILE: &str = "SABnzbd_nzf_dypa2z05";
const MISSING_JOB: &str = "SABnzbd_nzo_doesnotexist";
const MISSING_FILE: &str = "SABnzbd_nzf_nope";

#[tokio::test]
async fn dangerous_queue_commands_refuse_before_configuration_or_requests() {
    let server = MockServer::start().await;
    for (args, description) in [
        (
            &["delete", DELETE_JOB][..],
            format!("delete queue jobs {DELETE_JOB:?}"),
        ),
        (
            &["delete", DELETE_JOB, "--delete-files"],
            format!("delete queue jobs {DELETE_JOB:?} and their downloaded files"),
        ),
        (
            &["delete", "--all"],
            "delete all queue jobs and their downloaded files".into(),
        ),
        (
            &["delete", "--all", "--search", "golf\npack"],
            "delete all queue jobs matching \"golf\\npack\" and their downloaded files".into(),
        ),
        (
            &["delete-files", FILE_JOB, DELETE_FILE],
            format!("delete files {DELETE_FILE:?} from queue job {FILE_JOB:?}"),
        ),
        (
            &["set-on-finish-action", "hibernate-machine"],
            "schedule hibernate-machine for when the queue empties".into(),
        ),
    ] {
        instance(&server)
            .env("SABNZBD_YES", "true")
            .args(["--config", "/nonexistent/sabnzbd/config.toml", "queue"])
            .args(args)
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(format!(
                "sabnzbd: would {description}; confirmation required\nhint: rerun with --yes\n"
            ));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn dangerous_queue_commands_snapshot_table_and_json_and_reject_csv() {
    for (args, invoke, capture) in [
        (
            &["delete", DELETE_JOB, "--delete-files"][..],
            core_call!(
                c,
                c.queue().delete(
                    &input::NonEmpty::one(JobId::new(DELETE_JOB)?),
                    &DeleteOptions::new().delete_files()
                )
            ),
            "30-queue/91-delete.json",
        ),
        (
            &["delete-files", FILE_JOB, DELETE_FILE],
            core_call!(
                c,
                c.queue().delete_files(
                    &JobId::new(MOVE_FILES_JOB)?,
                    &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_dypa2z05")?)
                )
            ),
            "30-queue/72-delete-nzf.json",
        ),
        (
            &["set-on-finish-action", "hibernate-machine"],
            core_call!(
                c,
                c.queue()
                    .set_on_finish_action(input::OnFinishAction::HibernateMachine)
            ),
            "30-queue/81-complete-action.json",
        ),
    ] {
        let server = command_instance(invoke, capture, 2).await.unwrap();
        let name = args[0].replace('-', "_");
        for (format, confirmation) in [("table", "--yes"), ("json", "-y")] {
            let assertion = instance(&server)
                .arg("queue")
                .args(args)
                .args([confirmation, "--output", format])
                .run()
                .await
                .code(0)
                .stderr("");
            insta::assert_snapshot!(
                format!("queue_{name}_{format}"),
                std::str::from_utf8(&assertion.get_output().stdout).unwrap()
            );
        }
        instance(&server)
            .arg("queue")
            .args(args)
            .args(["--yes", "--output", "csv"])
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(
                "sabnzbd: this command has no rows for --output csv\nhint: use --output json\n",
            );
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
}

#[tokio::test]
async fn queue_delete_all_sends_purge_with_optional_search() {
    for (extra, invoke, capture, count) in [
        (
            &["--search", "golf"][..],
            core_call!(
                c,
                c.queue()
                    .delete_all(&QueueDeleteAll::new().search(input::NonBlank::new("golf")?))
            ),
            "30-queue/93-purge-search.json",
            2,
        ),
        (
            &[],
            core_call!(c, c.queue().delete_all(&QueueDeleteAll::new())),
            "30-queue/95-purge.json",
            8,
        ),
        (
            &[],
            core_call!(c, c.queue().delete_all(&QueueDeleteAll::new())),
            "30-queue/96-purge-empty.json",
            0,
        ),
    ] {
        let server = command_instance(invoke, capture, 1).await.unwrap();
        let output = instance(&server)
            .args(["queue", "delete", "--all", "--yes", "--output", "json"])
            .args(extra)
            .run()
            .await
            .code(0)
            .stderr("");
        let result: serde_json::Value =
            serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(result["deleted_job_ids"].as_array().unwrap().len(), count);
        if extra.is_empty() && count > 0 {
            insta::assert_json_snapshot!("queue_delete_all_json", result);
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn bulk_actions_refuse_blank_search_without_a_request() {
    let server = MockServer::start().await;
    for (domain, action, search) in [
        ("queue", "delete", ""),
        ("history", "delete", " "),
        ("history", "archive", ""),
        ("history", "archive", " "),
    ] {
        instance(&server)
            .args([domain, action, "--all", "--search", search, "--yes"])
            .run()
            .await
            .code(2)
            .stderr(contains("expected nonblank text"));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn queue_deletes_print_partial_and_empty_results_with_exit_one() {
    let job = "8a2c60ee-c893-4beb-9b6b-551263b03c90";
    let file = "SABnzbd_nzf_l0ca5y79";
    for (args, invoke, capture, key, deleted, missing) in [
        (
            &["delete", job, MISSING_JOB][..],
            core_call!(
                c,
                c.queue().delete(
                    &input::NonEmpty::new([
                        JobId::new("8a2c60ee-c893-4beb-9b6b-551263b03c90")?,
                        JobId::new(MISSING_JOB)?
                    ])?,
                    &DeleteOptions::default()
                )
            ),
            "30-queue/92-delete-mixed.json",
            "deleted_job_ids",
            &[job][..],
            format!("queue job IDs not found: {MISSING_JOB:?}"),
        ),
        (
            &["delete", MISSING_JOB],
            core_call!(
                c,
                c.queue().delete(
                    &input::NonEmpty::one(JobId::new(MISSING_JOB)?),
                    &DeleteOptions::new()
                )
            ),
            "20-errors/39-queue-delete-unknown.json",
            "deleted_job_ids",
            &[],
            format!("queue job IDs not found: {MISSING_JOB:?}"),
        ),
        (
            &["delete-files", FILE_JOB, file, MISSING_FILE],
            core_call!(
                c,
                c.queue().delete_files(
                    &JobId::new(MOVE_FILES_JOB)?,
                    &input::NonEmpty::new([
                        JobFileId::new("SABnzbd_nzf_l0ca5y79")?,
                        JobFileId::new("SABnzbd_nzf_nope")?
                    ])?
                )
            ),
            "30-queue/73-delete-nzf-mixed.json",
            "deleted_job_file_ids",
            &[file],
            format!("job file IDs not found: {MISSING_FILE:?}"),
        ),
        (
            &["delete-files", MISSING_JOB, MISSING_FILE],
            core_call!(
                c,
                c.queue().delete_files(
                    &JobId::new(MISSING_JOB)?,
                    &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_nope")?)
                )
            ),
            "20-errors/40-queue-delete-nzf-unknown.json",
            "deleted_job_file_ids",
            &[],
            format!("job file IDs not found: {MISSING_FILE:?}"),
        ),
    ] {
        let server = command_instance(invoke, capture, 1).await.unwrap();
        let assertion = instance(&server)
            .arg("queue")
            .args(args)
            .args(["--yes", "--output", "json"])
            .run()
            .await
            .code(1)
            .stderr(format!("sabnzbd: {missing}\n"));
        let result = serde_json::from_slice(&assertion.get_output().stdout).unwrap();
        assert_deleted_ids(&result, key, deleted);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

fn assert_deleted_ids(result: &serde_json::Value, key: &str, deleted: &[&str]) {
    let (missing_key, missing_id) = if key == "deleted_job_ids" {
        ("not_found_job_ids", MISSING_JOB)
    } else {
        ("not_found_job_file_ids", MISSING_FILE)
    };
    assert_eq!(
        result,
        &serde_json::json!({ key: deleted, missing_key: [missing_id] })
    );
}

#[tokio::test]
async fn invalid_dangerous_queue_selectors_send_nothing() {
    let server = MockServer::start().await;
    for (args, error) in [
        (&["delete"][..], "required arguments were not provided"),
        (&["delete", DELETE_JOB, "--all"], "cannot be used with"),
        (
            &["delete", "--all", "--delete-files"],
            "cannot be used with",
        ),
        (
            &["delete", DELETE_JOB, "--search", "golf"],
            "cannot be used with",
        ),
        (&["delete", "--search", "golf"], "--all"),
        (&["delete", "ALL"], "excluding bulk selectors"),
        (&["delete-files", FILE_JOB], "<FILE>"),
        (
            &["set-on-finish-action", "shut_down_instance"],
            "invalid value",
        ),
    ] {
        instance(&server)
            .arg("queue")
            .args(args)
            .arg("--yes")
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains(error));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn queue_on_finish_actions_send_the_selected_action() {
    for (action, expected) in [
        (
            "shut-down-instance",
            input::OnFinishAction::ShutDownInstance,
        ),
        ("shut-down-machine", input::OnFinishAction::ShutDownMachine),
        ("hibernate-machine", input::OnFinishAction::HibernateMachine),
        ("standby-machine", input::OnFinishAction::StandbyMachine),
    ] {
        let server = capture_instance(
            Credential::api_key(TEST_KEY),
            "30-queue/81-complete-action.json",
            1,
            |c| async move { c.queue().set_on_finish_action(expected).await },
        )
        .await
        .unwrap();
        instance(&server)
            .args(["queue", "set-on-finish-action", action, "--yes"])
            .run()
            .await
            .code(0)
            .stderr("");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn queue_pause_duration_and_speed_limit_grammars_send_whole_units() {
    for (value, minutes) in [("30m", 30), ("2h", 120), ("1h30m", 90), ("1h2h3m4m", 187)] {
        let server = capture_instance(
            Credential::api_key(TEST_KEY),
            "60-config/55-set-pause.json",
            1,
            |c| async move {
                c.queue()
                    .pause_for(Duration::from_mins(minutes).try_into()?)
                    .await
            },
        )
        .await
        .unwrap();
        instance(&server)
            .args(["queue", "pause", "--for", value])
            .run()
            .await
            .code(0)
            .stderr("");
    }
    for (value, bytes) in [
        ("101", 101_u64),
        ("200K", 204_800),
        ("200k", 204_800),
        ("2M", 2_097_152),
        ("2m", 2_097_152),
        ("2G", 2_147_483_648),
        ("2g", 2_147_483_648),
    ] {
        let server = capture_instance(
            Credential::api_key(TEST_KEY),
            "60-config/49-speedlimit-bytes.json",
            1,
            |c| async move { c.queue().set_speed_limit(bytes.try_into()?).await },
        )
        .await
        .unwrap();
        instance(&server)
            .args(["queue", "set-speed-limit", value])
            .run()
            .await
            .code(0)
            .stderr("");
    }
}

#[tokio::test]
async fn queue_speed_limit_percent_refuses_invalid_values_before_http() {
    let server = MockServer::start().await;
    for (value, error) in [
        ("0", "expected a percentage from 1 to 100"),
        ("101", "expected a percentage from 1 to 100"),
        ("256", "expected a percentage from 1 to 100"),
        ("50%", "expected a whole percentage"),
    ] {
        instance(&server)
            .args(["queue", "set-speed-limit-percent", value])
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains(error));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

const QUEUE_ALTERNATIVES: &[(&[&str], CoreCall, &str)] = &[
    (
        &["set-category", CHANGED_JOB, "--default"],
        core_call!(
            c,
            c.queue()
                .set_category(&JobId::new(CHANGED_JOB)?, &input::CategoryName::DEFAULT)
        ),
        "30-queue/59-change-cat.json",
    ),
    (
        &["set-category", CHANGED_JOB, "*"],
        core_call!(
            c,
            c.queue()
                .set_category(&JobId::new(CHANGED_JOB)?, &input::CategoryName::DEFAULT)
        ),
        "30-queue/59-change-cat.json",
    ),
    (
        &["set-script", CHANGED_JOB, "--no-script"],
        core_call!(
            c,
            c.queue()
                .set_script(&JobId::new(CHANGED_JOB)?, &input::ScriptChoice::NoScript)
        ),
        "30-queue/62-change-script.json",
    ),
    (
        &["sort", "name", "--descending"],
        core_call!(
            c,
            c.queue()
                .sort(QueueSortKey::Name, SortDirection::Descending)
        ),
        "30-queue/75-sort-name-desc.json",
    ),
    (
        &["rename", CHANGED_JOB, "Rig.Renamed"],
        core_call!(
            c,
            c.queue().rename(
                &JobId::new(CHANGED_JOB)?,
                &input::NonBlank::new("Rig.Renamed")?,
                None
            )
        ),
        "30-queue/51-rename.json",
    ),
    (
        &[
            "move-files",
            MOVE_FILES_JOB,
            "SABnzbd_nzf_tn3vi0lh",
            "--to",
            "bottom",
        ],
        core_call!(
            c,
            c.queue().move_files(
                &JobId::new(MOVE_FILES_JOB)?,
                &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_tn3vi0lh")?),
                FileMove::Bottom
            )
        ),
        "30-queue/67-move-nzf-bulk-bottom.json",
    ),
    (
        &["move-files", MOVE_FILES_JOB, MOVE_FILE, "--up", "1"],
        core_call!(
            c,
            c.queue().move_files(
                &JobId::new(MOVE_FILES_JOB)?,
                &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_f8v_1528")?),
                FileMove::Up(NonZeroU32::MIN)
            )
        ),
        "30-queue/70-move-nzf-bulk-up.json",
    ),
    (
        &["move-files", MOVE_FILES_JOB, MOVE_FILE, "--down", "1"],
        core_call!(
            c,
            c.queue().move_files(
                &JobId::new(MOVE_FILES_JOB)?,
                &input::NonEmpty::one(JobFileId::new("SABnzbd_nzf_f8v_1528")?),
                FileMove::Down(NonZeroU32::MIN)
            )
        ),
        "30-queue/69-move-nzf-bulk-down.json",
    ),
];

#[tokio::test]
async fn queue_write_alternatives_send_the_selected_form() {
    for &(args, invoke, capture) in QUEUE_ALTERNATIVES {
        let server = command_instance(invoke, capture, 1).await.unwrap();
        instance(&server)
            .arg("queue")
            .args(args)
            .args(["--output", "json"])
            .run()
            .await
            .code(0)
            .stdout("{}\n")
            .stderr("");
    }
}

#[tokio::test]
async fn invalid_queue_writes_send_nothing() {
    let server = MockServer::start().await;
    for args in [
        &["pause-jobs"][..],
        &["resume-jobs"],
        &["set-priority", CHANGED_JOB, "repair"],
        &["set-category", CHANGED_JOB],
        &["set-category", CHANGED_JOB, "movies", "--default"],
        &["set-script", CHANGED_JOB],
        &["set-script", CHANGED_JOB, "sleep.sh", "--no-script"],
        &["set-post-processing-level", CHANGED_JOB, "download_only"],
        &["move-files", MOVE_FILES_JOB, "--to", "top"],
        &["move-files", MOVE_FILES_JOB, MOVE_FILE],
        &["move-files", MOVE_FILES_JOB, MOVE_FILE, "--to", "sideways"],
        &[
            "move-files",
            MOVE_FILES_JOB,
            MOVE_FILE,
            "--to",
            "top",
            "--up",
            "1",
        ],
        &[
            "move-files",
            MOVE_FILES_JOB,
            MOVE_FILE,
            "--to",
            "bottom",
            "--down",
            "1",
        ],
        &[
            "move-files",
            MOVE_FILES_JOB,
            MOVE_FILE,
            "--up",
            "1",
            "--down",
            "1",
        ],
        &["move-files", MOVE_FILES_JOB, MOVE_FILE, "--down", "0"],
        &["sort", "percentage_remaining"],
        &["pause", "--for", "0m"],
        &["pause", "--for", "30"],
        &["pause", "--for", "1m2h"],
        &["pause", "--for", "1.5h"],
        &["pause", "--for", "1h 30m"],
        &["pause", "--for", "1H"],
        &["pause", "--for", "18446744073709551615h"],
        &["set-speed-limit", "100"],
        &["set-speed-limit", "1.5M"],
        &["set-speed-limit", "1MiB"],
        &["set-speed-limit", "+1K"],
        &["set-speed-limit", "18446744073709551615K"],
    ] {
        instance(&server)
            .arg("queue")
            .args(args)
            .run()
            .await
            .code(2)
            .stdout("");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

const HISTORY_FAILED_JOB: &str = "2156828d-f499-479f-8eb7-ec1d0ac7af55";
const HISTORY_ARCHIVED_JOB: &str = "ce9603e3-b881-47d8-89c2-9e068a7ca602";
const HISTORY_ACTIVE_JOB: &str = "abb107bb-e47c-4400-b73c-7abaccad0489";
const HISTORY_WAITING_JOB: &str = "02cdeca4-db87-42ba-8c65-6ac38aeaa550";
const HISTORY_MARKED_JOB: &str = "ff497d1d-73fc-4241-92f0-0953b5fdb061";
const HISTORY_DELETED_JOB: &str = "224dea1a-f84f-4960-8731-61a836706f36";
const HISTORY_COMPLETED_JOB: &str = "851f96e0-4fd6-42b1-b228-eb6bf53ef0c4";

#[tokio::test]
async fn history_list_snapshots_every_format() {
    let server = command_instance(
        core_call!(
            c,
            c.history()
                .list(&HistoryQuery::new().limit(input::list_limit(50)?))
        ),
        "40-history/04-history-page.json",
        3,
    )
    .await
    .unwrap();
    for format in ["table", "json", "csv"] {
        let assertion = instance(&server)
            .env("TZ", "America/Phoenix")
            .args(["history", "list", "-q", "--output", format])
            .run()
            .await
            .code(0)
            .stderr("");
        insta::assert_snapshot!(
            format!("history_list_{format}"),
            std::str::from_utf8(&assertion.get_output().stdout).unwrap()
        );
    }
}

#[tokio::test]
async fn history_list_reads_stage_logs_only_for_json() {
    // Edited reply: 40-history/04-history-page.json. Replace one stage log with a
    // string, which core cannot read, to show which formats read it.
    let mut reply: serde_json::Value =
        serde_json::from_slice(&capture("40-history/04-history-page.json").unwrap()).unwrap();
    *reply.pointer_mut("/history/slots/0/stage_log").unwrap() = serde_json::json!("unreadable");
    let server = edited_instance(
        core_call!(
            c,
            c.history()
                .list(&HistoryQuery::new().limit(input::list_limit(50)?))
        ),
        reply,
        3,
    )
    .await
    .unwrap();

    for (format, code) in [("table", 0), ("csv", 0), ("json", 4)] {
        instance(&server)
            .args(["history", "list", "-q", "--output", format])
            .run()
            .await
            .code(code);
    }
}

#[tokio::test]
async fn history_list_forwards_filters_and_paging() {
    for (flags, invoke, reply) in [
        (
            &[
                "--category",
                "*",
                "--category",
                "tv",
                "--job",
                HISTORY_WAITING_JOB,
                "--job",
                HISTORY_ACTIVE_JOB,
                "--search",
                "Rig *Pack",
                "--status",
                "quick-check",
                "--start",
                "2",
                "--limit",
                "3",
            ][..],
            core_call!(
                c,
                c.history().list(
                    &HistoryQuery::new()
                        .search("Rig *Pack")
                        .categories(input::NonEmpty::new([
                            input::CategoryFilter::new("*")?,
                            input::CategoryFilter::new("tv")?
                        ])?)
                        .statuses([input::HistoryJobStatus::QuickCheck])
                        .job_ids(input::NonEmpty::new([
                            JobId::new(HISTORY_WAITING_JOB)?,
                            JobId::new(HISTORY_ACTIVE_JOB)?
                        ])?)
                        .start(2)
                        .limit(input::list_limit(3)?)
                )
            ),
            "40-history/15-history-archive-empty.json",
        ),
        (
            &["--failed"],
            core_call!(
                c,
                c.history().list(
                    &HistoryQuery::new()
                        .failed_only()
                        .limit(input::list_limit(50)?)
                )
            ),
            "40-history/11-history-failed-only.json",
        ),
        (
            &["--archive", "--all", "--start", "0"],
            core_call!(c, c.history().list(&HistoryQuery::new().start(0).archive())),
            "40-history/42-history-archive.json",
        ),
    ] {
        let server = command_instance(invoke, reply, 1).await.unwrap();
        instance(&server)
            .args(["history", "list"])
            .args(flags)
            .run()
            .await
            .code(0)
            .stderr("");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn empty_history_listings_keep_their_headers() {
    let server = command_instance(
        core_call!(
            c,
            c.history()
                .list(&HistoryQuery::new().archive().limit(input::list_limit(50)?))
        ),
        "40-history/15-history-archive-empty.json",
        2,
    )
    .await
    .unwrap();
    for format in ["table", "csv"] {
        let assertion = instance(&server)
            .args(["history", "list", "--archive", "--output", format])
            .run()
            .await
            .code(0)
            .stderr("");
        insta::assert_snapshot!(
            format!("history_list_empty_{format}"),
            std::str::from_utf8(&assertion.get_output().stdout).unwrap()
        );
    }
}

const HISTORY_WRITES: &[(&str, &[&str], CoreCall, &str, bool)] = &[
    (
        "retry",
        &["retry", HISTORY_FAILED_JOB],
        core_call!(
            c,
            c.history()
                .retry(&JobId::new(HISTORY_FAILED_JOB)?, &RetryOptions::new())
        ),
        "40-history/29-retry.json",
        false,
    ),
    (
        "retry_all",
        &["retry", "--all"],
        core_call!(c, c.history().retry_all()),
        "40-history/36-retry-all.json",
        false,
    ),
    (
        "abort_post_processing",
        &["abort-post-processing", HISTORY_ACTIVE_JOB],
        core_call!(
            c,
            c.history()
                .abort_post_processing(&JobId::new(HISTORY_ACTIVE_JOB)?)
        ),
        "40-history/24-cancel-pp-first.json",
        false,
    ),
    (
        "delete",
        &[
            "delete",
            HISTORY_DELETED_JOB,
            HISTORY_COMPLETED_JOB,
            "--delete-files",
        ],
        core_call!(
            c,
            c.history().delete(
                &input::NonEmpty::new([
                    JobId::new(HISTORY_DELETED_JOB)?,
                    JobId::new(HISTORY_COMPLETED_JOB)?
                ])?,
                &DeleteOptions::new().delete_files()
            )
        ),
        "40-history/47-delete-several-with-files.json",
        true,
    ),
    (
        "delete_all",
        &["delete", "--all", "--delete-files"],
        core_call!(
            c,
            c.history().delete_all(
                &HistoryBulkFilter::new(),
                &DeleteOptions::new().delete_files()
            )
        ),
        "40-history/52-delete-all.json",
        true,
    ),
    (
        "archive",
        &["archive", HISTORY_ARCHIVED_JOB],
        core_call!(
            c,
            c.history()
                .archive(&input::NonEmpty::new([JobId::new(HISTORY_ARCHIVED_JOB)?])?)
        ),
        "40-history/41-delete.json",
        true,
    ),
    (
        "archive_all",
        &["archive", "--all", "--completed", "--search", "Tiny.1"],
        core_call!(
            c,
            c.history().archive_all(
                &HistoryBulkFilter::new()
                    .completed_only()
                    .search(input::NonBlank::new("Tiny.1")?)
            )
        ),
        "40-history/49-delete-completed-search.json",
        true,
    ),
    (
        "mark_completed",
        &["mark-completed", HISTORY_MARKED_JOB],
        core_call!(
            c,
            c.history()
                .mark_completed(&input::NonEmpty::new([JobId::new(HISTORY_MARKED_JOB)?])?)
        ),
        "40-history/39-mark-as-completed.json",
        true,
    ),
];

#[tokio::test]
async fn history_writes_snapshot_table_and_json_and_reject_csv() {
    for &(name, args, invoke, reply, dangerous) in HISTORY_WRITES {
        let server = command_instance(invoke, reply, 2).await.unwrap();
        assert_history_write_formats(&server, name, args, dangerous)
            .await
            .unwrap();
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
}

async fn assert_history_write_formats(
    server: &MockServer,
    name: &str,
    args: &[&str],
    dangerous: bool,
) -> Result<(), std::str::Utf8Error> {
    for (format, confirmation) in [("table", "--yes"), ("json", "-y"), ("csv", "--yes")] {
        let mut command = instance(server);
        command.arg("history").args(args).args(["--output", format]);
        if dangerous {
            command.arg(confirmation);
        }
        let assertion = command.run().await;
        if format == "csv" {
            assertion.code(2).stdout("").stderr(
                "sabnzbd: this command has no rows for --output csv\nhint: use --output json\n",
            );
        } else {
            let assertion = assertion.code(0).stderr("");
            let stdout = std::str::from_utf8(&assertion.get_output().stdout)?;
            insta::assert_snapshot!(format!("history_{name}_{format}"), stdout);
        }
    }
    Ok(())
}

#[tokio::test]
async fn history_bulk_removal_sends_the_selected_status_and_search() {
    for (command, args, invoke, reply) in [
        (
            "delete",
            &["--failed", "--search", "Tiny *&", "--delete-files"][..],
            core_call!(
                c,
                c.history().delete_all(
                    &HistoryBulkFilter::new()
                        .failed_only()
                        .search(input::NonBlank::new("Tiny *&")?),
                    &DeleteOptions::new().delete_files()
                )
            ),
            "40-history/48-delete-failed.json",
        ),
        (
            "delete",
            &["--completed", "--search", "Tiny.1", "--delete-files"],
            core_call!(
                c,
                c.history().delete_all(
                    &HistoryBulkFilter::new()
                        .completed_only()
                        .search(input::NonBlank::new("Tiny.1")?),
                    &DeleteOptions::new().delete_files()
                )
            ),
            "40-history/49-delete-completed-search.json",
        ),
        (
            "archive",
            &["--failed"],
            core_call!(
                c,
                c.history()
                    .archive_all(&HistoryBulkFilter::new().failed_only())
            ),
            "40-history/48-delete-failed.json",
        ),
        (
            "archive",
            &[],
            core_call!(c, c.history().archive_all(&HistoryBulkFilter::new())),
            "40-history/41-delete.json",
        ),
    ] {
        let server = command_instance(invoke, reply, 1).await.unwrap();
        instance(&server)
            .args(["history", command, "--all", "--yes", "--output", "json"])
            .args(args)
            .run()
            .await
            .code(0)
            .stdout("{}\n")
            .stderr("");
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn history_retry_upload_sends_the_file_and_password() {
    let password = "pass+word&";
    let server = capture_instance(
        Credential::api_key(TEST_KEY),
        "40-history/32-retry-with-nzb.json",
        1,
        |c| async move {
            c.history()
                .retry(
                    &JobId::new(HISTORY_FAILED_JOB)?,
                    &RetryOptions::new()
                        .nzb(NzbUpload::new("tiny.nzb", TINY_NZB)?)
                        .password(password),
                )
                .await
                .map(|_| ())
        },
    )
    .await
    .unwrap();
    let assertion = instance(&server)
        .args([
            "history",
            "retry",
            HISTORY_FAILED_JOB,
            "--nzb",
            TINY_NZB_PATH,
            "--password",
            password,
            "--output",
            "json",
        ])
        .run()
        .await
        .code(0)
        .stderr("");
    insta::assert_snapshot!(
        "history_retry_upload_json",
        std::str::from_utf8(&assertion.get_output().stdout).unwrap()
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn history_retry_and_abort_report_missing_jobs() {
    for (args, invoke, reply) in [
        (
            &["retry", HISTORY_COMPLETED_JOB][..],
            core_call!(
                c,
                c.history()
                    .retry(&JobId::new(HISTORY_COMPLETED_JOB)?, &RetryOptions::new())
            ),
            "40-history/28-retry-completed.json",
        ),
        (
            &["abort-post-processing", HISTORY_WAITING_JOB],
            core_call!(
                c,
                c.history()
                    .abort_post_processing(&JobId::new(HISTORY_WAITING_JOB)?)
            ),
            "40-history/22-cancel-pp-second.json",
        ),
    ] {
        let server = command_instance(invoke, reply, 1).await.unwrap();
        instance(&server)
            .arg("history")
            .args(args)
            .args(["--output", "json"])
            .run()
            .await
            .code(1)
            .stdout("")
            .stderr("sabnzbd: job not found\n");
    }
}

#[tokio::test]
async fn dangerous_history_commands_refuse_before_configuration_or_requests() {
    let server = MockServer::start().await;
    for (args, description) in [
        (
            &["delete", "--all", "--failed", "--search", "Tiny\n*", "--delete-files"][..],
            "permanently delete all failed history jobs matching \"Tiny\\n*\" and remove their files from the temporary folder".into(),
        ),
        (
            &["archive", HISTORY_ARCHIVED_JOB],
            format!("archive history jobs {HISTORY_ARCHIVED_JOB:?} (permanently delete if the archive is disabled)"),
        ),
        (
            &["mark-completed", HISTORY_MARKED_JOB],
            format!("mark history jobs {HISTORY_MARKED_JOB:?} as completed and remove their temporary folders"),
        ),
    ] {
        instance(&server)
            .args(["--config", "/nonexistent/sabnzbd/config.toml", "history"])
            .args(args)
            .run().await
            .code(2)
            .stdout("")
            .stderr(format!(
                "sabnzbd: would {description}; confirmation required\nhint: rerun with --yes\n"
            ));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn history_commands_reject_invalid_inputs_without_requests() {
    let server = MockServer::start().await;
    for (args, diagnostic) in [
        (
            &["list", "--search", "one", "--search", "two"][..],
            "cannot be used multiple times",
        ),
        (&["list", "--status", "quick_check"], "invalid value"),
        (
            &["list", "--status", "completed", "--status", "failed"],
            "cannot be used multiple times",
        ),
        (
            &["list", "--status", "completed", "--failed"],
            "cannot be used with",
        ),
        (&["list", "--limit", "1", "--all"], "cannot be used with"),
        (&["list", "--limit", "0"], "expected a positive limit"),
        (&["retry"], "required arguments"),
        (
            &["retry", HISTORY_FAILED_JOB, "--all"],
            "cannot be used with",
        ),
        (
            &["retry", "--all", "--nzb", "tiny.nzb"],
            "cannot be used with",
        ),
        (
            &["retry", "--all", "--password", "pass"],
            "cannot be used with",
        ),
        (
            &["retry", HISTORY_FAILED_JOB, "--nzb", "-"],
            "requires a local file path",
        ),
        (
            &[
                "retry",
                HISTORY_FAILED_JOB,
                "--nzb",
                "/nonexistent/replacement.nzb",
            ],
            "cannot read NZB file",
        ),
        (&["retry", "--all", "--yes"], "unexpected argument"),
        (
            &["abort-post-processing", HISTORY_ACTIVE_JOB, "--yes"],
            "unexpected argument",
        ),
        (
            &["archive", "--all", "--delete-files", "--yes"],
            "unexpected argument",
        ),
        (&["mark-completed", "--yes"], "required arguments"),
    ] {
        instance(&server)
            .arg("history")
            .args(args)
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains(diagnostic));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn history_bulk_selectors_reject_invalid_combinations_without_requests() {
    let server = MockServer::start().await;
    for command in ["delete", "archive"] {
        for flags in [
            &[][..],
            &[HISTORY_ARCHIVED_JOB, "--all"],
            &[HISTORY_ARCHIVED_JOB, "--failed"],
            &[HISTORY_ARCHIVED_JOB, "--completed"],
            &[HISTORY_ARCHIVED_JOB, "--search", "Tiny"],
            &["--all", "--failed", "--completed"],
        ] {
            instance(&server)
                .args(["history", command, "--yes"])
                .args(flags)
                .run()
                .await
                .code(2)
                .stdout("")
                .stderr(contains("error:"));
        }
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn instance_results_snapshot_each_supported_format() {
    for (args, name, invoke, reply, csv) in [
        (
            &["status"][..],
            "status",
            core_call!(c, c.instance().status(&StatusOptions::default())),
            "00-fresh/05-status.json",
            false,
        ),
        (
            &["status", "--skip-dashboard"],
            "status_skip_dashboard",
            core_call!(
                c,
                c.instance().status(&StatusOptions::new().skip_dashboard())
            ),
            "00-fresh/06-status-skip-dashboard.json",
            false,
        ),
        (
            &["test-performance"],
            "test_performance",
            core_call!(c, c.instance().test_performance()),
            "50-status/07-status-calculate-performance.json",
            false,
        ),
        (
            &["warnings"],
            "warnings",
            core_call!(c, c.instance().warnings()),
            "50-status/09-warnings.json",
            true,
        ),
        (
            &["warnings"],
            "warnings_empty",
            core_call!(c, c.instance().warnings()),
            "50-status/12-warnings-after-clear.json",
            true,
        ),
        (
            &["categories"],
            "categories",
            core_call!(c, c.instance().categories()),
            "70-control/03-get-cats.json",
            true,
        ),
        (
            &["scripts"],
            "scripts",
            core_call!(c, c.instance().scripts()),
            "70-control/04-get-scripts.json",
            true,
        ),
        (
            &["scripts"],
            "scripts_empty",
            core_call!(c, c.instance().scripts()),
            "00-fresh/11-get-scripts.json",
            true,
        ),
    ] {
        let formats = if csv {
            &["table", "json", "csv"][..]
        } else {
            &["table", "json"]
        };
        let server = command_instance(invoke, reply, formats.len() as u64)
            .await
            .unwrap();
        assert_instance_formats(&server, args, name, formats)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn instance_log_snapshots_the_capture() {
    let server = MockServer::start().await;
    mock_for(
        &server,
        Credential::api_key(TEST_KEY),
        ResponseTemplate::new(200)
            .insert_header("content-encoding", "gzip")
            .insert_header("content-type", "text/html; charset=utf-8")
            .set_body_bytes(capture("70-control/05-showlog.html.gz").unwrap()),
        core_call!(c, c.instance().log()),
    )
    .await
    .unwrap()
    .expect(2)
    .mount(&server)
    .await;
    assert_instance_formats(&server, &["log"], "log", &["table", "json"])
        .await
        .unwrap();
}

#[tokio::test]
async fn instance_log_prints_windows_line_endings_as_newlines() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("one\r\ntwo\r\n"))
        .mount(&server)
        .await;
    instance(&server)
        .args(["instance", "log"])
        .run()
        .await
        .code(0)
        .stdout("one\ntwo\n");
}

#[tokio::test]
async fn instance_writes_snapshot_acceptance_and_send_the_selected_call() {
    for (args, name, invoke, reply) in [
        (
            &["clear-warnings"][..],
            "clear_warnings",
            core_call!(c, c.instance().clear_warnings()),
            "50-status/11-warnings-clear.json",
        ),
        (
            &["pause-post-processing"],
            "pause_post_processing",
            core_call!(c, c.instance().pause_post_processing()),
            "70-control/28-pause-pp.json",
        ),
        (
            &["resume-post-processing"],
            "resume_post_processing",
            core_call!(c, c.instance().resume_post_processing()),
            "70-control/29-resume-pp.json",
        ),
        (
            &["read-rss-feeds"],
            "read_rss_feeds",
            core_call!(c, c.instance().read_rss_feeds()),
            "70-control/24-rss-now.json",
        ),
        (
            &["scan-watched-folder"],
            "scan_watched_folder",
            core_call!(c, c.instance().scan_watched_folder()),
            "70-control/25-watched-now.json",
        ),
        (
            &["reset-quota"],
            "reset_quota",
            core_call!(c, c.instance().reset_quota()),
            "70-control/27-reset-quota.json",
        ),
        (
            &["shut-down", "--yes"],
            "shut_down",
            core_call!(c, c.instance().shut_down()),
            "70-control/34-shutdown.json",
        ),
        (
            &["restart", "-y"],
            "restart",
            core_call!(c, c.instance().restart()),
            "70-control/30-restart.json",
        ),
        (
            &["restart", "--repair-queue", "--yes"],
            "restart_repair_queue",
            core_call!(c, c.instance().restart_and_repair_queue()),
            "70-control/32-restart-repair.json",
        ),
    ] {
        let server = command_instance(invoke, reply, 2).await.unwrap();
        assert_instance_formats(&server, args, name, &["table", "json"])
            .await
            .unwrap();
    }
}

async fn assert_instance_formats(
    server: &MockServer,
    args: &[&str],
    name: &str,
    formats: &[&str],
) -> Result<(), std::str::Utf8Error> {
    for format in formats {
        let assertion = instance(server)
            .arg("instance")
            .args(args)
            .args(["--output", format])
            .run()
            .await
            .code(0)
            .stderr("");
        let stdout = std::str::from_utf8(&assertion.get_output().stdout)?;
        insta::assert_snapshot!(format!("instance_{name}_{format}"), stdout);
    }
    Ok(())
}

#[tokio::test]
async fn instance_usage_errors_send_nothing() {
    let server = MockServer::start().await;
    let command = || {
        let mut command = instance(&server);
        command.args(["--config", "/nonexistent/sabnzbd/config.toml", "instance"]);
        command
    };
    for args in [
        &["status"][..],
        &["clear-warnings"],
        &["log"],
        &["test-performance"],
        &["pause-post-processing"],
        &["resume-post-processing"],
        &["read-rss-feeds"],
        &["scan-watched-folder"],
        &["reset-quota"],
        &["shut-down", "--yes"],
        &["restart", "--yes"],
        &["restart", "--repair-queue", "--yes"],
    ] {
        command()
            .args(args)
            .args(["--output", "csv"])
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(
                "sabnzbd: this command has no rows for --output csv\nhint: use --output json\n",
            );
    }
    for (args, action) in [
        (&["shut-down"][..], "shut down the instance"),
        (&["restart"], "restart the instance"),
        (
            &["restart", "--repair-queue"],
            "restart the instance and repair the queue",
        ),
    ] {
        command()
            .args(args)
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(format!(
                "sabnzbd: would {action}; confirmation required\nhint: rerun with --yes\n"
            ));
    }
    for name in ["clear-warnings", "reset-quota", "test-performance"] {
        command()
            .args([name, "--yes"])
            .run()
            .await
            .code(2)
            .stdout("")
            .stderr(contains("unexpected argument '--yes'"));
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn top_level_status_short_output_and_key_flags_work() {
    let server = command_instance(
        core_call!(
            c,
            c.instance().status(&StatusOptions::new().skip_dashboard())
        ),
        "00-fresh/06-status-skip-dashboard.json",
        1,
    )
    .await
    .unwrap();
    let assertion = cli()
        .args([
            "--base-url",
            &server.uri(),
            "--api-key",
            TEST_KEY,
            "-o",
            "json",
            "status",
            "--skip-dashboard",
        ])
        .run()
        .await
        .code(0)
        .stderr("");
    let parsed: serde_json::Value = serde_json::from_slice(&assertion.get_output().stdout).unwrap();
    assert!(parsed.is_object(), "{parsed}");
}
