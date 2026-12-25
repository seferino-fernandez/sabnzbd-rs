//! What the real binary writes to its log.

use super::{Subprocess, call_and_read_logs, handshake, server_command};
use anyhow::ensure;
use sabnzbd_core::{Credential, InstanceConfigQuery, Section};
use sabnzbd_test_support::{capture_instance, core_call};
use serde_json::json;
use std::time::Duration;
use tokio::{io::AsyncWriteExt as _, process::Command};

const KEY: &str = "log-test-key";
/// The instance's own API key in the capture.
const INSTANCE_KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[tokio::test]
async fn tool_results_stay_out_of_the_log_with_the_most_verbose_flag() -> anyhow::Result<()> {
    keys_stay_out_of_the_log(|command| command.arg("-vv")).await
}

#[tokio::test]
async fn tool_results_stay_out_of_the_log_when_rust_log_asks_for_everything() -> anyhow::Result<()>
{
    keys_stay_out_of_the_log(|command| command.env("RUST_LOG", "trace")).await
}

#[tokio::test]
async fn a_blank_rust_log_keeps_the_default_level() -> anyhow::Result<()> {
    keys_stay_out_of_the_log(|command| command.env("RUST_LOG", "")).await
}

#[tokio::test]
async fn an_unreadable_message_stays_out_of_the_log() -> anyhow::Result<()> {
    let config = tempfile::NamedTempFile::new()?;
    let server = wiremock::MockServer::start().await;
    let mut command = server_command(&server, config.path(), KEY);
    command.env("RUST_LOG", "trace");
    let Subprocess {
        mut child,
        mut stdin,
        mut stdout,
        logs,
    } = Subprocess::spawn(command)?;
    tokio::time::timeout(Duration::from_secs(15), async {
        handshake(&mut stdin, &mut stdout, "2025-11-25", &json!({})).await?;
        // A backslash must be escaped in JSON.
        stdin
            .write_all(br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"arguments":{"password":"C:\downloads"}}}"#)
            .await?;
        stdin.write_all(b"\n").await?;
        drop(stdin);
        child.wait().await?;
        let logs = logs.await??;
        ensure!(logs.contains("sabnzbd-mcp starting"), "{logs}");
        ensure!(!logs.contains("downloads"), "an argument reached the log: {logs}");
        Ok(())
    })
    .await?
}

#[tokio::test]
async fn a_first_message_that_is_not_a_request_stays_out_of_the_error() -> anyhow::Result<()> {
    let config = tempfile::NamedTempFile::new()?;
    let server = wiremock::MockServer::start().await;
    let Subprocess {
        mut child,
        mut stdin,
        stdout: _stdout,
        logs,
    } = Subprocess::spawn(server_command(&server, config.path(), KEY))?;
    tokio::time::timeout(Duration::from_secs(15), async {
        stdin
            .write_all(br#"{"jsonrpc":"2.0","id":1,"result":{"password":"sentinel"}}"#)
            .await?;
        stdin.write_all(b"\n").await?;
        ensure!(!child.wait().await?.success(), "the server accepted it");
        let logs = logs.await??;
        ensure!(logs.contains("first message was not a request"), "{logs}");
        ensure!(!logs.contains("sentinel"), "{logs}");
        Ok(())
    })
    .await?
}

async fn keys_stay_out_of_the_log(
    configure: fn(&mut Command) -> &mut Command,
) -> anyhow::Result<()> {
    let server = capture_instance(
        Credential::api_key(KEY),
        "60-config/01-get-config-misc.json",
        1,
        core_call!(
            c,
            c.instance_config()
                .get(&InstanceConfigQuery::new().section(Section::Misc))
        ),
    )
    .await?;
    let config = tempfile::NamedTempFile::new()?;
    let mut command = server_command(&server, config.path(), KEY);
    configure(&mut command);
    let (response, logs) = call_and_read_logs(
        command,
        "sabnzbd_get_instance_config",
        json!({"section": "misc"}),
    )
    .await?;
    ensure!(response.to_string().contains(INSTANCE_KEY), "{response}");
    ensure!(logs.contains("call_tool"), "no tool call logged: {logs}");
    ensure!(
        !logs.contains(INSTANCE_KEY) && !logs.contains(KEY),
        "a key reached the log: {logs}"
    );
    Ok(())
}
