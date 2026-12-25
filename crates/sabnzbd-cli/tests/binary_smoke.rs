//! OS-process smoke tests for the `sabnzbd` binary: broken pipes / SIGPIPE,
//! real PTY detection, real `argv[0]` dynamic completion, and basic process invocation.

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
#[cfg(target_os = "linux")]
use sabnzbd_test_support::capture;
#[cfg(target_os = "linux")]
use std::time::Duration;
#[cfg(target_os = "linux")]
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

const TEST_KEY: &str = "cli-configured-key-41d";

fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sabnzbd"));
    command
        .env_clear()
        .env("TZ", "UTC")
        .env("HOME", "/nonexistent/sabnzbd-cli-tests")
        .env("XDG_CONFIG_HOME", "/nonexistent/sabnzbd-cli-tests");
    command
}

#[test]
fn binary_version_help_and_exit_codes() {
    binary()
        .arg("--version")
        .assert()
        .code(0)
        .stderr("")
        .stdout(concat!("sabnzbd ", env!("CARGO_PKG_VERSION"), "\n"));

    binary().arg("--help").assert().code(0).stderr("").stdout(
        contains("version")
            .and(contains("queue"))
            .and(contains("history")),
    );

    binary()
        .args(["queue", "delete", "--all"])
        .assert()
        .code(2)
        .stdout("")
        .stderr(contains("confirmation required"));

    binary()
        .args(["--config", "/nonexistent/sabnzbd/config.toml", "version"])
        .assert()
        .code(1)
        .stdout("")
        .stderr(contains(
            "config file /nonexistent/sabnzbd/config.toml does not exist",
        ));
}

#[test]
fn dynamic_completion_registration_uses_real_argv0() {
    binary()
        .env("SABNZBD_COMPLETE", "bash")
        .assert()
        .code(0)
        .stderr("")
        .stdout(
            contains("SABNZBD_COMPLETE=")
                .and(contains("-F _clap_complete_sabnzbd sabnzbd"))
                .and(contains(env!("CARGO_BIN_EXE_sabnzbd"))),
        );
}

#[test]
fn completions_succeeds_with_closed_stdout() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_sabnzbd"))
        .env_clear()
        .env("TZ", "UTC")
        .args(["completions", "zsh"])
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[cfg(unix)]
#[test]
fn zsh_completions_succeed_in_a_pipe_to_true() {
    Command::new("bash")
        .env_clear()
        .env("TZ", "UTC")
        .env("SABNZBD_TEST_BINARY", env!("CARGO_BIN_EXE_sabnzbd"))
        .args([
            "-o",
            "pipefail",
            "-c",
            "\"$SABNZBD_TEST_BINARY\" completions zsh | true",
        ])
        .assert()
        .code(0)
        .stdout("")
        .stderr("");
}

#[cfg(target_os = "linux")]
#[test]
fn stdout_write_errors_exit_one() {
    for args in [&["completions", "bash"][..], &["--version"], &["--help"]] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_sabnzbd"))
            .env_clear()
            .env("TZ", "UTC")
            .args(args)
            .stdout(
                std::fs::File::options()
                    .write(true)
                    .open("/dev/full")
                    .unwrap(),
            )
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("sabnzbd: "));
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn data_output_handles_closed_and_failed_writes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_bytes(capture("00-fresh/01-version.json").unwrap()),
        )
        .expect(2)
        .mount(&server)
        .await;
    for args in [
        &["version", "--output", "json"][..],
        &["local-config", "show", "--output", "csv"][..],
    ] {
        let (reader, pipe) = std::io::pipe().unwrap();
        drop(reader);
        let full = std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .unwrap();
        for (writer, code) in [(std::process::Stdio::from(pipe), 0), (full.into(), 1)] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_sabnzbd"))
                .env_clear()
                .env("TZ", "UTC")
                .env("HOME", "/nonexistent/sabnzbd-cli-tests")
                .env("SABNZBD_BASE_URL", server.uri())
                .env("SABNZBD_API_KEY", TEST_KEY)
                .args(args)
                .stdout(writer)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(code));
            if code == 0 {
                assert_eq!(output.stderr, b"");
            } else {
                assert!(String::from_utf8_lossy(&output.stderr).starts_with("sabnzbd: "));
            }
        }
    }
}

#[test]
fn local_config_show_works_without_a_default_platform_file() {
    let key_file = std::env::temp_dir().join(format!(
        "sabnzbd-smoke-show-nzb-key-{}.txt",
        std::process::id()
    ));
    std::fs::write(&key_file, TEST_KEY).unwrap();
    let absent = key_file.with_extension("missing.pem");
    let assertion = binary()
        .env("SABNZBD_NZB_KEY_FILE", &key_file)
        .env("SABNZBD_HTTP_CA_CERT_FILE", &absent)
        .args(["local-config", "show", "--output", "json"])
        .assert()
        .code(0)
        .stderr("");
    let stdout = &assertion.get_output().stdout;
    assert!(!String::from_utf8_lossy(stdout).contains(TEST_KEY));
    let report: serde_json::Value = serde_json::from_slice(stdout).unwrap();
    let rows = report["settings"].as_array().unwrap();
    assert_eq!(
        rows[0],
        serde_json::json!({
            "setting": "config_file", "value": null, "source": "default"
        })
    );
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

#[cfg(target_os = "linux")]
#[test]
fn ctrl_c_ends_the_program_while_a_prompt_waits() {
    use std::{
        io::{Read as _, Write as _},
        process::{Command, Stdio},
        time::Instant,
    };

    let mut child = Command::new("script")
        .env_clear()
        .env("TZ", "UTC")
        .env("HOME", "/nonexistent/sabnzbd-cli-tests")
        .env("SABNZBD_API_KEY", TEST_KEY)
        .env("SABNZBD_TEST_BINARY", env!("CARGO_BIN_EXE_sabnzbd"))
        .args([
            "--quiet",
            "--return",
            "--command",
            "exec \"$SABNZBD_TEST_BINARY\" instance shut-down",
            "/dev/null",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut terminal = child.stdout.take().unwrap();
    let mut shown = Vec::new();
    let mut byte = [0];
    while !shown.ends_with(b"[y/N] ") {
        terminal.read_exact(&mut byte).unwrap();
        shown.extend(byte);
    }
    // The terminal turns this byte into SIGINT, as it does for a key press.
    let mut keyboard = child.stdin.take().unwrap();
    keyboard.write_all(b"\x03").unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("the prompt outlived Ctrl-C");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(130));
}

#[cfg(target_os = "linux")]
#[test]
fn add_rejects_terminal_stdin_before_loading_config() {
    // util-linux script gives the child a PTY even when the test itself runs in CI.
    Command::new("script")
        .env_clear()
        .env("TZ", "UTC")
        .env("SABNZBD_TEST_BINARY", env!("CARGO_BIN_EXE_sabnzbd"))
        .args([
            "--quiet",
            "--return",
            "--command",
            "exec \"$SABNZBD_TEST_BINARY\" --config /nonexistent/sabnzbd/config.toml add - --name Episode",
            "/dev/null",
        ])
        .write_stdin("")
        .timeout(Duration::from_secs(5))
        .assert()
        .code(2)
        .stderr("")
        .stdout(contains("standard input is a terminal"));
}
