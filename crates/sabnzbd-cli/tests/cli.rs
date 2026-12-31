//! In-process CLI behavioral tests against `sabnzbd_cli::App`.

use predicates::prelude::{Predicate, PredicateBooleanExt};
use predicates::str::contains;
use sabnzbd_cli::{App, Io};
use sabnzbd_core::env::MapEnv;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io;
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

/// The stored value is hidden, so it cannot be compared with the one that was sent.
#[tokio::test]
async fn a_stored_secret_is_printed_masked_without_a_warning() {
    let file = config_file("secret", "pw\n");
    let server = replying(200, r#"{"config":{"misc":{"email_pwd":"**********"}}}"#).await;
    instance(&server)
        .args(["instance-config", "set", "misc", "email_pwd", "--yes"])
        .arg("--value-file")
        .arg(&file)
        .run()
        .await
        .code(0)
        .stdout("Stored value: **********\n")
        .stderr("");
    std::fs::remove_file(file).unwrap();
}

#[tokio::test]
async fn an_empty_password_file_sends_an_empty_password() {
    let file = config_file("empty-secret", "\n");
    let server = replying(200, r#"{"value":{"result":true,"message":"Connected"}}"#).await;
    instance(&server)
        .args(["servers", "test", "--host", "news.test", "--password-file"])
        .arg(&file)
        .run()
        .await
        .code(0)
        .stderr("");
    let requests = server.received_requests().await.unwrap();
    let form = String::from_utf8_lossy(&requests[0].body);
    assert!(form.ends_with("&password="), "{form}");
    std::fs::remove_file(file).unwrap();
}

#[tokio::test]
async fn a_secret_file_is_sent_without_its_line_end() {
    let file = config_file("secret", " pass+word& \t\r\n");
    for (args, field) in [
        (
            "instance-config set misc email_pwd --yes --value-file",
            "value",
        ),
        (
            "instance-config save-server news --yes --password-file",
            "password",
        ),
        ("servers test --host news.test --password-file", "password"),
        (
            "instance-config save-indexer mine --yes --indexer-key-file",
            "api_key",
        ),
        (
            "indexers test --url indexer.test --indexer-key-file",
            "api_key",
        ),
    ] {
        // Only the request matters here, so the reply fits none of the commands.
        let server = replying(200, r#"{"status":true}"#).await;
        instance(&server)
            .args(args.split(' '))
            .arg(&file)
            .run()
            .await;
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1, "{args}");
        let form = String::from_utf8_lossy(&requests[0].body);
        assert!(
            form.ends_with(&format!("&{field}=+pass%2Bword%26")),
            "{args}: {form}"
        );
    }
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
        ("indexers", "save-indexer"),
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

#[tokio::test]
async fn named_instance_config_writes_reject_csv_unconfirmed_and_invalid_names() {
    let server = MockServer::start().await;
    for command in [
        "save-server",
        "save-category",
        "save-rss-feed",
        "save-sorter",
        "save-indexer",
        "delete-server",
        "delete-category",
        "delete-rss-feed",
        "delete-sorter",
        "delete-indexer",
    ] {
        let name = "entry";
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
        ("save-indexer", &["--enabled", "--no-enabled"]),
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
async fn an_indexer_search_needs_text_or_a_category() {
    let server = MockServer::start().await;
    for (args, message) in [
        (&["search"][..], "<TEXT>"),
        (&["search", " "], "expected nonblank text"),
        (&["search", "--category", "TV"], "invalid value"),
        (&["test"], "--url"),
    ] {
        let mut command = vec!["indexers"];
        command.extend(args);
        assert_usage_error(&server, &command, message).await;
    }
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

const TEST_KEY: &str = "cli-configured-key-41d";
const VERSION: &str = r#"{"version":"5.1.3"}"#;

#[tokio::test]
async fn local_config_show_names_the_source_of_each_setting() {
    let config = config_file(
        "show-layers",
        &format!("api_key='{TEST_KEY}'\n[http]\nrequest_timeout_secs=45\n[log]\nlevel='error'\n"),
    );
    let show = async |format: &str| {
        let assertion = cli()
            .current_dir(config.parent().unwrap())
            .env("SABNZBD_BASE_URL", "http://ignored.example")
            .env("SABNZBD_HTTP_CONNECT_TIMEOUT_SECS", "17")
            .arg("--config")
            .arg(config.file_name().unwrap())
            .args([
                "--base-url",
                "http://localhost/sabnzbd/",
                "--output",
                format,
            ])
            .args(["local-config", "show"])
            .run()
            .await
            .code(0)
            .stderr("");
        let name = config.file_name().unwrap().to_str().unwrap();
        String::from_utf8_lossy(&assertion.get_output().stdout).replace(name, "config.toml")
    };
    assert_eq!(
        show("csv").await,
        "\
setting,value,source
config_file,config.toml,flag
credential,api_key,file
base_url,http://localhost/sabnzbd/,flag
http.request_timeout_secs,45,file
http.connect_timeout_secs,17,environment
http.ca_cert_file,,default
http.danger_accept_invalid_certs,false,default
log.level,error,file
"
    );
    let table = show("table").await;
    assert!(
        table.starts_with("+--") && table.contains("| Setting ") && !table.contains(TEST_KEY),
        "{table}"
    );
    let json: serde_json::Value = serde_json::from_str(&show("json").await).unwrap();
    assert_eq!(json["settings"].as_array().unwrap().len(), 8);
    assert_eq!(
        json["settings"][3],
        serde_json::json!({
            "setting": "http.request_timeout_secs", "value": 45, "source": "file"
        })
    );
    std::fs::remove_file(config).unwrap();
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

/// A server that gives every request the same reply.
async fn replying(status: u16, body: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn requests_name_the_cli_and_its_version() {
    let server = replying(200, VERSION).await;
    instance(&server).arg("version").run().await.success();
    let requests = server.received_requests().await.unwrap();
    let agent = requests[0].headers["user-agent"].to_str().unwrap();
    let product = concat!("sabnzbd-cli/", env!("CARGO_PKG_VERSION"), " sabnzbd-rs/");
    assert!(agent.starts_with(product), "{agent}");
}

#[tokio::test]
async fn instance_errors_have_hints_and_exit_codes() {
    for (http, body, code, text) in [
        (
            200,
            r#"{"status":false,"error":"expects one parameter"}"#,
            1,
            "instance refused auth: expects one parameter",
        ),
        (
            403,
            "API Key Required",
            1,
            "access denied with api key: key required\nhint: run sabnzbd check-credential and sabnzbd local-config show",
        ),
        (
            200,
            r#"{"auth":"badkey"}"#,
            1,
            "access denied with api key: key incorrect\nhint: run sabnzbd check-credential and sabnzbd local-config show",
        ),
        (
            403,
            "External internet access denied - https://sabnzbd.org/access-denied",
            1,
            "access denied with api key: external access denied",
        ),
        (
            403,
            "Access denied - Hostname verification failed: https://sabnzbd.org/hostname-check",
            1,
            "access denied with api key: hostname verification failed\nhint: use SABnzbd's IP address in the base URL, or add this host name to host_whitelist in SABnzbd under Config > Special",
        ),
        (
            200,
            r#"{"status":false,"error":"not implemented"}"#,
            1,
            "instance does not support auth",
        ),
        (
            200,
            r#"{"status":false,"error":"Configuration locked"}"#,
            1,
            "instance configuration locked",
        ),
        (
            200,
            r#"{"status":false,"error":"item does not exist"}"#,
            1,
            "job not found",
        ),
        (
            200,
            VERSION,
            4,
            "could not decode auth reply: missing field auth",
        ),
    ] {
        let server = replying(http, body).await;
        instance(&server)
            .arg("check-credential")
            .run()
            .await
            .code(code)
            .stdout("")
            .stderr(format!("sabnzbd: {text}\n"));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn oversized_gzip_reply_exits_with_unknown_outcome() {
    // A gzip version reply padded past the 64 MiB limit.
    let gzip = include_bytes!("../../sabnzbd-core/tests/tracer/oversized-version.json.gz");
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
        // A proxy sends these statuses. SABnzbd does not.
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
    // A redirect from a proxy. Its location contains a credential.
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
    let server = replying(200, VERSION).await;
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

    let server = replying(200, VERSION).await;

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
        let response = ResponseTemplate::new(200).set_delay(Duration::from_hours(1));
        Mock::given(method("POST"))
            .and(path("/api"))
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

#[tokio::test]
async fn add_uploads_a_file_or_standard_input() {
    let file = config_file("add", NZB);
    let path = file.to_str().unwrap();
    let file_name = file.file_name().unwrap().to_str().unwrap();
    for (source, name, sent_as) in [(path, "Renamed", file_name), ("-", "Piped", "Piped.nzb")] {
        let server = replying(200, r#"{"status":true,"nzo_ids":["job-1"]}"#).await;
        instance(&server)
            .env_remove("SABNZBD_API_KEY")
            .env("SABNZBD_NZB_KEY", TEST_KEY)
            .args(["add", source, "--name", name, "--category", "tv"])
            .write_stdin(NZB)
            .run()
            .await
            .code(0)
            .stdout("SABnzbd reported job ID job-1.\n")
            .stderr("");
        let fields = [("mode", "addfile"), ("nzbname", name), ("cat", "tv")];
        assert_uploaded(&server, &fields, sent_as).await;
    }
    std::fs::remove_file(file).unwrap();
}

const NZB: &str = "<nzb><!-- a small file --></nzb>";

/// Checks the one multipart request the server received. The exact body is tested in core.
async fn assert_uploaded(server: &MockServer, fields: &[(&str, &str)], file_name: &str) {
    let requests = server.received_requests().await.unwrap_or_default();
    let bodies: Vec<_> = requests
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body))
        .collect();
    assert_eq!(bodies.len(), 1);
    let body = bodies.concat();
    for (name, value) in fields {
        let field = format!("name=\"{name}\"\r\n\r\n{value}\r\n");
        assert!(body.contains(&field), "{field}: {body}");
    }
    let upload = format!("name=\"nzbfile\"; filename=\"{file_name}\"\r\n\r\n{NZB}\r\n");
    assert!(body.contains(&upload), "{upload}: {body}");
}

#[tokio::test]
async fn add_rejects_invalid_sources_and_options_without_requests() {
    let server = MockServer::start().await;
    for (args, diagnostic) in [
        (
            &["http://host/job.nzb", "--on-instance"][..],
            "--on-instance requires a path",
        ),
        (
            &["HTTPS://host/job.nzb", "--on-instance"],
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
        assert_usage_error(&server, &[&["queue"], args].concat(), diagnostic).await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

const CHANGED_JOB: &str = "3061944e-0660-481b-8bfe-984569d9b86b";
const MOVE_FILES_JOB: &str = "f9838c8a-1f92-4f4f-842e-732ceba7bf34";
const MOVE_FILE: &str = "SABnzbd_nzf_f8v_1528";

const DELETE_JOB: &str = "3cea1fcb-146a-46e4-a3db-0a8fa1b03213";
const FILE_JOB: &str = "f9838c8a-1f92-4f4f-842e-732ceba7bf34";
const DELETE_FILE: &str = "SABnzbd_nzf_dypa2z05";
/// The config file does not exist, so the refusal comes before it is read.
async fn assert_needs_confirmation(
    server: &MockServer,
    group: &str,
    args: &[&str],
    description: &str,
) {
    instance(server)
        .env("SABNZBD_YES", "true")
        .args(["--config", "/nonexistent/sabnzbd/config.toml", group])
        .args(args)
        .run()
        .await
        .code(2)
        .stdout("")
        .stderr(format!(
            "sabnzbd: would {description}; confirmation required\nhint: rerun with --yes\n"
        ));
}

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
        assert_needs_confirmation(&server, "queue", args, &description).await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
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
        assert_usage_error(&server, &[&["queue"], args, &["--yes"]].concat(), error).await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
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
        assert_usage_error(&server, &["queue", "set-speed-limit-percent", value], error).await;
    }
    assert!(server.received_requests().await.unwrap().is_empty());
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
const HISTORY_MARKED_JOB: &str = "ff497d1d-73fc-4241-92f0-0953b5fdb061";

#[tokio::test]
async fn history_retry_uploads_the_file_and_password() {
    let file = config_file("retry", NZB);
    let server = replying(200, r#"{"status":true,"nzo_id":"job-2"}"#).await;
    instance(&server)
        .args([
            "history",
            "retry",
            "job-1",
            "--password",
            "pass+word&",
            "--nzb",
        ])
        .arg(&file)
        .run()
        .await
        .code(0)
        .stdout("Retried as job job-2.\n")
        .stderr("");
    let fields = [
        ("mode", "retry"),
        ("value", "job-1"),
        ("password", "pass+word&"),
    ];
    let file_name = file.file_name().unwrap().to_str().unwrap();
    assert_uploaded(&server, &fields, file_name).await;
    std::fs::remove_file(file).unwrap();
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
        assert_needs_confirmation(&server, "history", args, &description).await;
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
        assert_usage_error(&server, &[&["history"], args].concat(), diagnostic).await;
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
async fn instance_log_prints_windows_line_endings_as_newlines() {
    let server = replying(200, "one\r\ntwo\r\n").await;
    instance(&server)
        .args(["instance", "log"])
        .run()
        .await
        .code(0)
        .stdout("one\ntwo\n");
}

#[tokio::test]
async fn a_script_log_refused_by_an_older_instance_names_the_version_it_needs() {
    let server = MockServer::start().await;
    let refusal = r#"{"status":false,"error":"not implemented"}"#;
    let json = ResponseTemplate::new(200).set_body_raw(refusal, "application/json;charset=UTF-8");
    Mock::given(method("POST"))
        .respond_with(json)
        .mount(&server)
        .await;
    instance(&server)
        .args(["history", "script-log", "a"])
        .run()
        .await
        .code(1)
        .stdout("")
        .stderr("sabnzbd: instance does not support scriptlog\nhint: script logs need SABnzbd 5.2 or later\n");
}

#[tokio::test]
async fn indexer_commands_refused_by_an_older_instance_name_the_version_they_need() {
    for (args, refusal, call) in [
        (
            "instance-config save-indexer mine --yes",
            "Config item does not exist",
            "set_config",
        ),
        (
            "instance-config delete-indexer mine --yes",
            "not implemented",
            "del_config",
        ),
        ("indexers search show", "not implemented", "nzbsearch"),
        ("indexers categories", "not implemented", "nzbsearch/caps"),
        (
            "indexers test --url indexer.test",
            "not implemented",
            "config/test_indexer",
        ),
    ] {
        let reply = format!(r#"{{"status":false,"error":"{refusal}"}}"#);
        let server = replying(200, &reply).await;
        let hint = "hint: indexers need SABnzbd 5.2 or later";
        instance(&server)
            .args(args.split(' '))
            .run()
            .await
            .code(1)
            .stdout("")
            .stderr(format!(
                "sabnzbd: instance does not support {call}\n{hint}\n"
            ));
    }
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
async fn flags_choose_the_base_url_key_and_output() {
    let server = replying(200, r#"{"auth":"apikey"}"#).await;
    cli()
        .args(["--base-url", &server.uri(), "--api-key", TEST_KEY])
        .args(["-o", "json", "check-credential"])
        .run()
        .await
        .code(0)
        .stdout("{\n  \"credential\": \"api_key\"\n}\n")
        .stderr("");
    let requests = server.received_requests().await.unwrap();
    let form = String::from_utf8_lossy(&requests[0].body);
    assert_eq!(form, format!("mode=auth&output=json&key={TEST_KEY}"));
}
