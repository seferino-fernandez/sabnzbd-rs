//! What the real binary writes to its log.

use super::{call_and_read_logs, server_command};
use anyhow::ensure;
use sabnzbd_core::{Credential, InstanceConfigQuery, Section};
use sabnzbd_test_support::{capture_instance, core_call};
use serde_json::json;
use tokio::process::Command;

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
