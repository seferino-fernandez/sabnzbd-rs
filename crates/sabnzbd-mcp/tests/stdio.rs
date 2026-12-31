//! Protocol exchanges through the real binary's pipes, independent of the SDK.

use std::{path::Path, process::Stdio, time::Duration};

use anyhow::Context as _;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[path = "stdio/confirmation.rs"]
mod confirmation;
#[path = "stdio/log.rs"]
mod log;
#[path = "stdio/read_only.rs"]
mod read_only;
#[path = "stdio/response_budget.rs"]
mod response_budget;
#[path = "stdio/tool_errors.rs"]
mod tool_errors;

#[tokio::test]
async fn initialize_2025_06_18() -> anyhow::Result<()> {
    exchange("2025-06-18", Startup::Default).await
}

#[tokio::test]
async fn initialize_2025_11_25() -> anyhow::Result<()> {
    exchange("2025-11-25", Startup::Default).await
}

#[tokio::test]
async fn discover_2026_07_28_and_catalogue() -> anyhow::Result<()> {
    exchange("2026-07-28", Startup::Default).await
}

#[tokio::test]
async fn unprefixed_complete_does_not_take_over_stdio() -> anyhow::Result<()> {
    exchange("2025-11-25", Startup::UnprefixedComplete).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Startup {
    Default,
    UnprefixedComplete,
    NzbKey,
    ReadOnly,
    ReadOnlyNzbKey,
}

async fn request(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    message: Value,
) -> anyhow::Result<Value> {
    let response = exchange_message(stdin, stdout, message).await?;
    Ok(response
        .get("result")
        .with_context(|| format!("request failed: {response}"))?
        .clone())
}

async fn exchange_message(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    message: Value,
) -> anyhow::Result<Value> {
    stdin.write_all(format!("{message}\n").as_bytes()).await?;
    let mut line = String::new();
    stdout.read_line(&mut line).await?;
    let response: Value = serde_json::from_str(&line).context("invalid protocol response")?;
    assert_eq!(response.get("id"), message.get("id"));
    Ok(response)
}

/// An instance that gives every request the same reply.
async fn instance(status: u16, reply: impl Into<String>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(status).set_body_string(reply))
        .mount(&server)
        .await;
    server
}

/// The bodies of the requests an instance received.
async fn received(server: &MockServer) -> anyhow::Result<Vec<String>> {
    let requests = server
        .received_requests()
        .await
        .context("request recording is enabled")?;
    Ok(requests
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect())
}

async fn exchange(version: &str, startup: Startup) -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(15), exchange_inner(version, startup))
        .await
        .context("stdio exchange and EOF shutdown timed out")?
}

async fn exchange_inner(version: &str, startup: Startup) -> anyhow::Result<()> {
    let expected = json!({"version": "5.1.3"});
    let server = instance(200, expected.to_string()).await;
    let config = tempfile::NamedTempFile::new()?;
    let mut command = Command::new(env!("CARGO_BIN_EXE_sabnzbd-mcp"));
    command.env_clear();
    if startup == Startup::UnprefixedComplete {
        command.env("COMPLETE", "bash");
    }
    match startup {
        Startup::Default | Startup::UnprefixedComplete => {
            command.env("SABNZBD_API_KEY", "stdio-test-key");
        }
        Startup::NzbKey => {
            command.env("SABNZBD_NZB_KEY", "stdio-test-key");
        }
        Startup::ReadOnly => {
            command
                .arg("--read-only")
                .env("SABNZBD_API_KEY", "stdio-test-key");
        }
        Startup::ReadOnlyNzbKey => {
            command
                .arg("--read-only")
                .env("SABNZBD_NZB_KEY", "stdio-test-key")
                .env("SABNZBD_MCP_CONFIRM_DESTRUCTIVE", "off")
                .env("SABNZBD_MCP_UNKNOWN", "ignored");
        }
    }
    command
        .arg("-v")
        .arg("--config")
        .arg(config.path())
        .arg("--base-url")
        .arg(server.uri());
    let Subprocess {
        mut child,
        mut stdin,
        mut stdout,
        logs,
    } = Subprocess::spawn(command)?;
    let meta = handshake(&mut stdin, &mut stdout, version, &json!({})).await?;
    check_catalogue(&mut stdin, &mut stdout, version, &meta, startup).await?;
    check_call(&mut stdin, &mut stdout, &meta, &server, &expected).await?;
    drop(stdin);
    let mut remaining = String::new();
    stdout.read_to_string(&mut remaining).await?;
    assert!(remaining.is_empty(), "unexpected stdout: {remaining}");
    let status = child.wait().await?;
    let logs = logs.await??;
    assert!(status.success(), "{logs}");
    check_logs(&logs, startup);
    assert_eq!(received(&server).await?, ["mode=version&output=json"]);
    check_user_agent(&server).await
}

fn check_logs(logs: &str, startup: Startup) {
    let read_only = format!(
        "read_only={}",
        matches!(startup, Startup::ReadOnly | Startup::ReadOnlyNzbKey)
    );
    let confirmation = format!(
        "confirm_destructive={}",
        if startup == Startup::ReadOnlyNzbKey {
            "off"
        } else {
            "auto"
        }
    );
    assert!(
        logs.lines()
            .any(|line| line.contains("sabnzbd-mcp starting")
                && line.contains(&read_only)
                && line.contains(&confirmation)),
        "{logs}"
    );
    assert!(logs.contains("sabnzbd request"), "{logs}");
    assert!(logs.contains("call_tool"), "{logs}");
    assert!(
        !logs.contains('\x1b') && !logs.contains("stdio-test-key"),
        "{logs}"
    );
}

async fn check_user_agent(server: &MockServer) -> anyhow::Result<()> {
    let requests = server
        .received_requests()
        .await
        .context("request recording is enabled")?;
    let user_agent = requests
        .first()
        .context("version request missing")?
        .headers
        .get("user-agent")
        .context("missing User-Agent")?
        .to_str()?;
    assert!(
        user_agent.starts_with(concat!(
            "sabnzbd-mcp/",
            env!("CARGO_PKG_VERSION"),
            " sabnzbd-rs/"
        )),
        "{user_agent}"
    );
    Ok(())
}

async fn handshake(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    version: &str,
    capabilities: &Value,
) -> anyhow::Result<Value> {
    let modern = version == "2026-07-28";
    let info = json!({"name":"stdio-test","version":"0"});
    let meta = if modern {
        json!({"_meta":{
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientInfo": info,
            "io.modelcontextprotocol/clientCapabilities": capabilities
        }})
    } else {
        json!({})
    };
    let hello = if modern {
        request(
            stdin,
            stdout,
            json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":meta}),
        )
        .await?
    } else {
        let hello = request(
            stdin,
            stdout,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":version,"capabilities":capabilities,"clientInfo":info
            }}),
        )
        .await?;
        assert_eq!(hello.get("protocolVersion"), Some(&json!(version)));
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
            .await?;
        hello
    };
    let identity = if modern {
        hello.pointer("/_meta/io.modelcontextprotocol~1serverInfo")
    } else {
        hello.get("serverInfo")
    }
    .context("missing server identity")?;
    assert_eq!(identity.get("name"), Some(&json!("sabnzbd-mcp")));
    assert_eq!(
        identity.get("version"),
        Some(&json!(env!("CARGO_PKG_VERSION")))
    );
    assert_eq!(
        identity.get("description"),
        Some(&json!(env!("CARGO_PKG_DESCRIPTION")))
    );
    assert_eq!(hello.get("capabilities"), Some(&json!({"tools":{}})));
    if modern {
        assert!(
            hello
                .get("supportedVersions")
                .and_then(Value::as_array)
                .context("discover response lacks supportedVersions")?
                .contains(&json!(version))
        );
    }
    Ok(meta)
}

async fn check_catalogue(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    version: &str,
    meta: &Value,
    startup: Startup,
) -> anyhow::Result<()> {
    let list = request(
        stdin,
        stdout,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":meta}),
    )
    .await?;
    assert!(list.get("nextCursor").is_none());
    let tools = list
        .get("tools")
        .and_then(Value::as_array)
        .context("missing tools array")?;
    let names: Vec<_> = tools
        .iter()
        .map(|t| t.get("name").and_then(Value::as_str))
        .collect::<Option<_>>()
        .context("tool without a name")?;
    if startup == Startup::ReadOnlyNzbKey {
        assert_eq!(names, ["sabnzbd_check_credential", "sabnzbd_get_version"]);
        return Ok(());
    }
    if startup == Startup::ReadOnly {
        assert_eq!(
            names,
            [
                "sabnzbd_check_credential",
                "sabnzbd_get_instance_config",
                "sabnzbd_get_instance_status",
                "sabnzbd_get_script_log",
                "sabnzbd_get_server_statistics",
                "sabnzbd_get_version",
                "sabnzbd_list_categories",
                "sabnzbd_list_history",
                "sabnzbd_list_indexer_categories",
                "sabnzbd_list_job_files",
                "sabnzbd_list_queue",
                "sabnzbd_list_scripts",
                "sabnzbd_list_warnings",
                "sabnzbd_search_indexers",
            ]
        );
        return Ok(());
    }
    if startup == Startup::NzbKey {
        assert_eq!(
            names,
            [
                "sabnzbd_add_nzb_instance_path",
                "sabnzbd_add_nzb_upload",
                "sabnzbd_add_nzb_url",
                "sabnzbd_check_credential",
                "sabnzbd_get_version",
            ]
        );
    } else if version == "2026-07-28" {
        insta::assert_json_snapshot!("tool_catalogue", list);
    } else {
        let snapshot = include_str!("snapshots/stdio__tool_catalogue.snap");
        let (_, body) = snapshot
            .split_once("\n---\n")
            .context("missing catalogue snapshot body")?;
        let catalogue: Value = serde_json::from_str(body)?;
        let expected: Vec<_> = catalogue
            .get("tools")
            .and_then(Value::as_array)
            .context("missing snapshot tools")?
            .iter()
            .map(|tool| tool.get("name").and_then(Value::as_str))
            .collect::<Option<_>>()
            .context("snapshot tool without a name")?;
        assert_eq!(names, expected);
    }
    Ok(())
}

async fn check_call(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    meta: &Value,
    server: &MockServer,
    expected: &Value,
) -> anyhow::Result<()> {
    assert_eq!(received(server).await?, Vec::<String>::new());
    let mut params = meta
        .as_object()
        .context("expected request parameters")?
        .clone();
    params.insert("name".into(), json!("sabnzbd_get_version"));
    params.insert("arguments".into(), json!({}));
    let result = request(
        stdin,
        stdout,
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":params}),
    )
    .await?;
    assert!(result.get("structuredContent").is_none(), "{result}");
    assert_eq!(
        result.get("content"),
        Some(&json!([{"type":"text","text":expected.to_string()}]))
    );
    Ok(())
}

async fn call_once(
    server: &MockServer,
    toml: &str,
    key: &str,
    tool: &str,
    arguments: Value,
) -> anyhow::Result<Value> {
    let config = tempfile::NamedTempFile::new()?;
    std::fs::write(config.path(), toml)?;
    let command = server_command(server, config.path(), key);
    let (response, _logs) = call_and_read_logs(command, tool, arguments).await?;
    Ok(response)
}

/// Prepares the real binary with an empty environment except for `key`.
fn server_command(server: &MockServer, config: &Path, key: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sabnzbd-mcp"));
    command
        .env_clear()
        .env("SABNZBD_API_KEY", key)
        .arg("--config")
        .arg(config)
        .arg("--base-url")
        .arg(server.uri());
    command
}

/// Runs `command` for one tool call and returns the response and everything written to stderr.
async fn call_and_read_logs(
    command: Command,
    tool: &str,
    arguments: Value,
) -> anyhow::Result<(Value, String)> {
    tokio::time::timeout(Duration::from_secs(15), async {
        let Subprocess {
            mut child,
            mut stdin,
            mut stdout,
            logs,
        } = Subprocess::spawn(command)?;
        handshake(&mut stdin, &mut stdout, "2025-11-25", &json!({})).await?;
        let response = exchange_message(
            &mut stdin,
            &mut stdout,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
                "name":tool,"arguments":arguments
            }}),
        )
        .await?;
        drop(stdin);
        let status = child.wait().await?;
        let logs = logs.await??;
        anyhow::ensure!(
            status.success(),
            "MCP subprocess exited with {status}: {logs}"
        );
        Ok((response, logs))
    })
    .await
    .context("tool call and EOF shutdown timed out")?
}

/// A running server, its protocol pipes and its log.
struct Subprocess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    logs: JoinHandle<std::io::Result<String>>,
}

impl Subprocess {
    fn spawn(mut command: Command) -> anyhow::Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut stderr = child.stderr.take().context("missing subprocess stderr")?;
        Ok(Self {
            stdin: child.stdin.take().context("missing subprocess stdin")?,
            stdout: BufReader::new(child.stdout.take().context("missing subprocess stdout")?),
            // Read stderr concurrently so a verbose SDK cannot block the protocol pipe.
            logs: tokio::spawn(async move {
                let mut logs = String::new();
                stderr.read_to_string(&mut logs).await?;
                Ok(logs)
            }),
            child,
        })
    }
}
