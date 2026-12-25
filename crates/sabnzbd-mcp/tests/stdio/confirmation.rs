//! Confirmation exchanges through the real stdio binary.
use super::{handshake, request};
use anyhow::{Context as _, ensure};
use serde_json::{Map, Value, json};
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer};

const MODERN: &str = "2026-07-28";
const JOB: &str = "8a2c60ee-c893-4beb-9b6b-551263b03c90";

struct Session {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    params: Map<String, Value>,
    upstream: MockServer,
}

impl Session {
    async fn start(version: &str, capabilities: Value, confirm: &str) -> anyhow::Result<Self> {
        let upstream = MockServer::start().await;
        let capture = sabnzbd_test_support::json_reply("30-queue/92-delete-mixed.json")?;
        Mock::given(method("POST"))
            .and(path("/api"))
            .respond_with(capture)
            .mount(&upstream)
            .await;
        let config = tempfile::NamedTempFile::new()?;
        let mut child = Command::new(env!("CARGO_BIN_EXE_sabnzbd-mcp"))
            .env_clear()
            .env("SABNZBD_API_KEY", "stdio-test-key")
            .env("SABNZBD_MCP_CONFIRM_DESTRUCTIVE", confirm)
            .arg("--config")
            .arg(config.path())
            .arg("--base-url")
            .arg(upstream.uri())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child.stdin.take().context("missing stdin")?;
        let mut output = BufReader::new(child.stdout.take().context("missing stdout")?);
        let mut params = handshake(&mut input, &mut output, version, &capabilities)
            .await?
            .as_object()
            .context("handshake parameters")?
            .clone();
        params.insert("name".into(), json!("sabnzbd_delete_queue_jobs"));
        params.insert("arguments".into(), json!({"job_ids":[JOB]}));
        Ok(Self {
            child,
            input,
            output,
            params,
            upstream,
        })
    }

    async fn send(&mut self, message: &Value) -> anyhow::Result<Value> {
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .await?;
        let mut line = String::new();
        self.output.read_line(&mut line).await?;
        Ok(serde_json::from_str(&line)?)
    }

    async fn call(&mut self, id: u32) -> anyhow::Result<Value> {
        self.send(&json!({"jsonrpc":"2.0", "id":id, "method":"tools/call", "params": self.params}))
            .await
    }

    async fn count(&self) -> anyhow::Result<usize> {
        Ok(self
            .upstream
            .received_requests()
            .await
            .context("request recording is enabled")?
            .len())
    }

    async fn finish(mut self) -> anyhow::Result<()> {
        drop(self.input);
        assert!(self.child.wait().await?.success());
        Ok(())
    }
}

fn check_form(prompt: &Value, message: &str) -> anyhow::Result<()> {
    ensure!(
        prompt.get("method") == Some(&json!("elicitation/create")),
        "{prompt}"
    );
    ensure!(
        prompt.pointer("/params/message") == Some(&json!(message)),
        "{prompt}"
    );
    let schema = prompt
        .pointer("/params/requestedSchema")
        .context("missing form schema")?;
    ensure!(
        schema.get("required") == Some(&json!(["confirm"])),
        "{schema}"
    );
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .context("missing properties")?;
    ensure!(properties.len() == 1, "{schema}");
    let field = properties.get("confirm").context("missing confirm field")?;
    ensure!(field.get("type") == Some(&json!("boolean")), "{field}");
    for key in ["title", "description"] {
        let text = field
            .get(key)
            .and_then(Value::as_str)
            .context("missing field text")?
            .to_lowercase();
        ensure!(
            text.contains("confirm") && !text.contains("sabnzbd_"),
            "{text}"
        );
    }
    Ok(())
}

fn refusal<'a>(result: &'a Value, prefix: &str) -> anyhow::Result<&'a str> {
    ensure!(
        result.get("isError") == Some(&Value::Bool(true)),
        "{result}"
    );
    ensure!(result.get("structuredContent").is_none(), "{result}");
    let content = result
        .get("content")
        .and_then(Value::as_array)
        .context("missing content")?;
    ensure!(content.len() == 1, "{result}");
    let text = result
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .context("missing error text")?;
    ensure!(text.starts_with(prefix), "{result}");
    Ok(text)
}

fn assert_deleted(result: &Value) {
    let expected = json!({"deleted_job_count":1,"deleted_job_ids":[JOB],"not_found_job_count":0,"not_found_job_ids":[]});
    assert!(result.get("structuredContent").is_none(), "{result}");
    assert_eq!(
        result.get("content"),
        Some(&json!([{"type":"text","text":expected.to_string()}]))
    );
}

async fn answer_prompt(
    session: &mut Session,
    id: u32,
    version: &str,
    message: &str,
    answer: Value,
) -> anyhow::Result<Value> {
    let first = session.call(id).await?;
    ensure!(
        session.count().await? == 0,
        "request sent before confirmation"
    );
    if version == MODERN {
        ensure!(first.get("id") == Some(&json!(id)), "{first}");
        let result = first
            .get("result")
            .context("missing input-required result")?;
        ensure!(
            result.get("resultType") == Some(&json!("input_required")),
            "{result}"
        );
        check_form(
            result
                .pointer("/inputRequests/confirm")
                .context("missing elicitation")?,
            message,
        )?;
        let state = result
            .get("requestState")
            .and_then(Value::as_str)
            .context("missing sealed state")?;
        let mut params = session.params.clone();
        params.insert("requestState".into(), json!(state));
        params.insert("inputResponses".into(), json!({"confirm": answer}));
        request(&mut session.input, &mut session.output,
            json!({"jsonrpc":"2.0","method":"tools/call","id":id.saturating_add(1),"params":params})).await
    } else {
        check_form(&first, message)?;
        let prompt_id = first.get("id").context("missing elicitation id")?;
        let complete = session
            .send(&json!({"jsonrpc":"2.0","id":prompt_id,"result":answer}))
            .await?;
        ensure!(complete.get("id") == Some(&json!(id)), "{complete}");
        complete
            .get("result")
            .cloned()
            .context("missing tools/call result")
    }
}

async fn exchange_confirmation(version: &str) -> anyhow::Result<()> {
    let caps = if version == "2025-06-18" {
        json!({"elicitation":{}})
    } else {
        json!({"elicitation":{"form":{}}})
    };
    let mut session = Session::start(version, caps, "auto").await?;
    for (id, (accept, answer)) in (2..).step_by(2).zip([
        (false, json!({"action":"decline"})),
        (false, json!({"action":"cancel"})),
        (false, json!({"action":"accept","content":{}})),
        (true, json!({"action":"accept","content":{"confirm":true}})),
    ]) {
        session.params.insert(
            "arguments".into(),
            json!({"job_ids":[JOB],"delete_files":accept}),
        );
        let message = if accept {
            format!(
                "Delete 1 queue job and what they have downloaded so far? This cannot be undone.\nJobs: \"{JOB}\""
            )
        } else {
            format!(
                "Delete 1 queue job? What they have downloaded so far stays in the temporary folder. This cannot be undone.\nJobs: \"{JOB}\""
            )
        };
        let result = answer_prompt(&mut session, id, version, &message, answer).await?;
        if accept {
            assert_deleted(&result);
        } else {
            refusal(&result, "confirmation_declined:")?;
        }
        assert_eq!(session.count().await?, usize::from(accept));
    }
    session.finish().await
}

#[tokio::test]
async fn confirmation_on_2025_06_18() -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(15), exchange_confirmation("2025-06-18")).await?
}

#[tokio::test]
async fn confirmation_on_2025_11_25() -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(15), exchange_confirmation("2025-11-25")).await?
}

#[tokio::test]
async fn confirmation_on_2026_07_28() -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(15), exchange_confirmation(MODERN)).await?
}

#[tokio::test]
async fn unanswered_retry_gets_fresh_state_and_runs_once() -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(15), async {
        let mut session = Session::start(MODERN, json!({"elicitation":{}}), "auto").await?;
        let first = session.call(2).await?;
        let old = first
            .pointer("/result/requestState")
            .and_then(Value::as_str)
            .context("missing initial state")?;
        session.params.insert("requestState".into(), json!(old));
        let second = session.call(3).await?;
        ensure!(
            second.pointer("/result/resultType") == Some(&json!("input_required")),
            "{second}"
        );
        ensure!(
            first.pointer("/result/inputRequests") == second.pointer("/result/inputRequests"),
            "{second}"
        );
        let fresh = second
            .pointer("/result/requestState")
            .and_then(Value::as_str)
            .context("missing fresh state")?;
        ensure!(old != fresh && session.count().await? == 0, "{second}");
        session.params.insert("requestState".into(), json!(fresh));
        session.params.insert(
            "inputResponses".into(),
            json!({"confirm":{"action":"accept","content":{"confirm":true}}}),
        );
        assert_deleted(
            session
                .call(4)
                .await?
                .get("result")
                .context("missing delete result")?,
        );
        let replay = session.call(5).await?;
        ensure!(
            replay.get("id") == Some(&json!(5))
                && replay.pointer("/error/code") == Some(&json!(-32602)),
            "{replay}"
        );
        ensure!(session.count().await? == 1, "expected exactly one deletion");
        session.finish().await
    })
    .await?
}

/// An answer that arrives after the client cancelled the call must not run it.
#[tokio::test]
async fn cancelled_call_does_not_run_when_the_answer_arrives_late() -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(15), async {
        let mut session =
            Session::start("2025-11-25", json!({"elicitation":{"form":{}}}), "auto").await?;
        let prompt = session.call(2).await?;
        let prompt_id = prompt.get("id").context("missing elicitation id")?;
        let withdrawn = session
            .send(&json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}))
            .await?;
        ensure!(
            withdrawn.get("method") == Some(&json!("notifications/cancelled"))
                && withdrawn.pointer("/params/requestId") == Some(prompt_id),
            "{withdrawn}"
        );
        let late = json!({"jsonrpc":"2.0","id":prompt_id,"result":{"action":"accept","content":{"confirm":true}}});
        session
            .input
            .write_all(format!("{late}\n").as_bytes())
            .await?;
        // The next call is answered after the late answer was read.
        session.params.insert("name".into(), json!("sabnzbd_get_version"));
        session.params.insert("arguments".into(), json!({}));
        let next = session.call(3).await?;
        ensure!(next.get("id") == Some(&json!(3)), "{next}");
        for sent in session
            .upstream
            .received_requests()
            .await
            .context("request recording is enabled")?
        {
            let body = String::from_utf8(sent.body)?;
            ensure!(body.contains("mode=version"), "{body}");
        }
        session.finish().await
    })
    .await?
}

async fn without_elicitation(version: &str, policy: &str) -> anyhow::Result<()> {
    let mut session = Session::start(version, json!({}), policy).await?;
    let response = session.call(2).await?;
    let result = response.get("result").context("missing tool result")?;
    if policy == "require" {
        let text = refusal(result, "confirmation_required:")?;
        ensure!(text.contains("confirm_destructive"), "{text}");
    } else {
        assert_deleted(result);
    }
    ensure!(
        session.count().await? == usize::from(policy != "require"),
        "{result}"
    );
    session.finish().await
}

#[tokio::test]
async fn no_elicitation_follows_three_way_confirm_destructive_policy() -> anyhow::Result<()> {
    for version in ["2025-11-25", MODERN] {
        for policy in ["auto", "require", "off"] {
            tokio::time::timeout(
                Duration::from_secs(15),
                without_elicitation(version, policy),
            )
            .await??;
        }
    }
    Ok(())
}
