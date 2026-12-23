//! MCP server CLI smoke tests via `assert_cmd`.

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;

#[test]
fn help_lists_verbosity_flags() {
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(contains("--verbose").and(contains("--quiet")));
}

#[test]
fn completions_generates_static_script() {
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .args(["completions", "bash"])
        .assert()
        .success()
        .stdout(contains("sabnzbd-mcp"));
}

#[test]
fn completions_succeeds_with_closed_stdout() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_sabnzbd-mcp"))
        .env_clear()
        .args(["completions", "zsh"])
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn completions_generates_nushell_script() {
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .args(["completions", "nushell"])
        .assert()
        .success()
        .stdout(contains("export extern sabnzbd-mcp"));
}

#[test]
fn man_generates_pages() {
    let dir = std::env::temp_dir().join(format!("sabnzbd-mcp-man-test-{}", std::process::id()));
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .env("SABNZBD_CONFIG", dir.join("absent.toml"))
        .args(["man", dir.to_str().unwrap()])
        .assert()
        .success();
    assert!(dir.join("sabnzbd-mcp.1").exists());
    assert!(dir.join("sabnzbd-mcp-completions.1").exists());
    assert!(dir.join("sabnzbd-mcp-man.1").exists());
}

#[test]
fn man_fails_when_a_page_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sabnzbd-mcp.1")).unwrap();
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .arg("man")
        .arg(dir.path())
        .assert()
        .code(1);
}

#[test]
fn dynamic_completion_registration() {
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .env("SABNZBD_MCP_COMPLETE", "bash")
        .assert()
        .success()
        .stdout(
            contains("SABNZBD_MCP_COMPLETE=")
                .and(contains("-F _clap_complete_sabnzbd_mcp sabnzbd-mcp")),
        );
}

#[test]
fn dynamic_completion_registration_handles_a_closed_reader() {
    use clap_complete::env::{EnvCompleter as _, Zsh};
    use std::process::Command;

    const BIN: &str = env!("CARGO_BIN_EXE_sabnzbd-mcp");
    const VAR: &str = "SABNZBD_MCP_COMPLETE";
    let mut command = Command::new(BIN);
    command.env_clear().env(VAR, "zsh");

    let mut expected = Vec::new();
    Zsh.write_registration(VAR, "sabnzbd-mcp", "sabnzbd-mcp", BIN, &mut expected)
        .unwrap();
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.stdout, expected);

    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let closed_output = command.stdout(writer).output().unwrap();
    let stderr = String::from_utf8_lossy(&closed_output.stderr);
    assert_eq!(closed_output.status.code(), Some(0), "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[cfg(target_os = "linux")]
#[test]
fn dynamic_completion_reports_other_stdout_errors() {
    use std::{fs::OpenOptions, process::Command};

    let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sabnzbd-mcp"))
        .env_clear()
        .env("SABNZBD_MCP_COMPLETE", "bash")
        .env("_CLAP_COMPLETE_INDEX", "1")
        .args(["--", "sabnzbd-mcp", "comp"])
        .stdout(full)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.code().is_some_and(|code| code != 0),
        "{stderr}"
    );
    assert!(stderr.contains("No space left on device"), "{stderr}");
}

#[test]
fn missing_explicit_config_file_is_an_error() {
    let missing = std::env::temp_dir().join(format!(
        "sabnzbd-mcp-missing-config-{}/config.toml",
        std::process::id()
    ));
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .arg("--config")
        .arg(&missing)
        .write_stdin("")
        .assert()
        .code(1)
        .stderr(contains(format!(
            "config file {} does not exist",
            missing.display()
        )));
}

#[test]
fn missing_env_config_file_is_an_error_naming_the_variable() {
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .env("SABNZBD_CONFIG", "/nonexistent/sabnzbd/config.toml")
        .write_stdin("")
        .assert()
        .code(1)
        .stderr(contains(
            "config file /nonexistent/sabnzbd/config.toml set by SABNZBD_CONFIG does not exist",
        ));
}

#[test]
fn version_names_the_binary() {
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .arg("--version")
        .assert()
        .success()
        .stdout(concat!("sabnzbd-mcp ", env!("CARGO_PKG_VERSION"), "\n"))
        .stderr("");
}

#[test]
fn missing_credential_exits_before_serving_with_one_diagnostic() {
    let config = tempfile::NamedTempFile::new().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_sabnzbd-mcp"))
        .env_clear()
        .arg("--config")
        .arg(config.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout.as_slice(), b"");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(
        stderr.starts_with("sabnzbd-mcp: ") && stderr.contains("credential"),
        "{stderr}"
    );
}

#[test]
fn refused_command_line_exits_two() {
    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .arg("--transport")
        .assert()
        .code(2);
}

#[test]
fn help_lists_the_environment_in_spec_order() {
    let output = Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    let (_, section) = help.split_once("Environment variables:\n").unwrap();
    let expected = sabnzbd_core::local_config_settings()
        .iter()
        .flat_map(|s| std::iter::once(s.environment).chain(s.environment_indirect))
        .chain([
            "SABNZBD_MCP_READ_ONLY",
            "SABNZBD_MCP_CONFIRM_DESTRUCTIVE",
            "SABNZBD_MCP_MAX_RESPONSE_BYTES",
            "SABNZBD_MCP_COMPLETE",
            "SABNZBD_CONFIG",
            "RUST_LOG",
            "NO_COLOR",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
        ]);
    assert!(section.split_whitespace().eq(expected), "{section}");
}

#[test]
fn invalid_mcp_file_settings_stop_startup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    for (setting, diagnostic) in [
        (
            "read_onli = 'hidden-value'",
            "mcp.read_onli: unknown setting".into(),
        ),
        (
            "read_only = 'invalid'",
            format!("{}: line 2, column 13", path.display()),
        ),
    ] {
        std::fs::write(&path, format!("[mcp]\n{setting}\n")).unwrap();
        Command::cargo_bin("sabnzbd-mcp")
            .unwrap()
            .env_clear()
            .env("SABNZBD_API_KEY", "test-key")
            .arg("--config")
            .arg(&path)
            .write_stdin("")
            .assert()
            .code(1)
            .stdout("")
            .stderr(contains(diagnostic).and(contains("hidden-value").not()));
    }
}

#[cfg(unix)]
#[test]
fn startup_reads_the_local_config_once() {
    use std::{fs, io::Write as _, time::Duration};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );

    let writer_path = path.clone();
    let writer = std::thread::spawn(move || {
        // Opening the FIFO waits for the server's first read. Remove the
        // directory entry before sending EOF so a second read must fail.
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&writer_path)
            .unwrap();
        fs::remove_file(&writer_path).unwrap();
        file.write_all(b"api_key = 'test-key'\n[mcp]\nread_only = true\n")
            .unwrap();
    });

    Command::cargo_bin("sabnzbd-mcp")
        .unwrap()
        .env_clear()
        .arg("--config")
        .arg(&path)
        .write_stdin("")
        .timeout(Duration::from_secs(10))
        .assert()
        .code(0);
    assert!(!path.exists(), "the server must open the FIFO");
    writer.join().unwrap();
}
