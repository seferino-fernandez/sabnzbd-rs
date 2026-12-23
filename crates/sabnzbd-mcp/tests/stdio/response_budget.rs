//! The response budget through the real stdio tool handler.

use super::call_once;

use sabnzbd_core::{Credential, HistoryQuery, QueueQuery, input};
use sabnzbd_test_support::{capture, mock_for};

use anyhow::{Context as _, ensure};
use sabnzbd_core::MASKED_VALUE;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const QUEUE: &str = "sabnzbd_list_queue";
const HISTORY: &str = "sabnzbd_list_history";
const VERSION: &str = "sabnzbd_get_version";
const KEY: &str = "response-budget-test-credential-longer-than-the-mask";
const DEFAULT_BUDGET: usize = 65_536;
const QUEUE_HINT: &str =
    "Narrow the result with limit, start, and the filters search, categories, priorities, job_ids.";
const HISTORY_HINT: &str = "Narrow the result with limit, start, include_stage_log, and the filters search, categories, statuses, failed_only, job_ids.";
const OPERATOR_HINT: &str =
    "This tool has no narrowing arguments. The operator can raise max_response_bytes.";

#[tokio::test]
async fn default_queue_page_fits_in_25000_text_bytes() -> anyhow::Result<()> {
    let name = "é".repeat(200);
    let server = MockServer::start().await;
    mount_queue(&server, 20, &name, 1).await?;

    let response = call(&server, None, QUEUE, json!({})).await?;
    let result = successful_result(&response)?;
    let jobs = listed_jobs(result)?;
    ensure!(jobs.len() == 20, "expected 20 jobs, got {}", jobs.len());
    ensure!(
        jobs.iter().all(|job| job["name"] == name),
        "unexpected job names"
    );
    let text = result_text(result)?;
    ensure!(
        text.len() <= 25_000,
        "default queue page is {} bytes",
        text.len()
    );
    Ok(())
}

#[tokio::test]
async fn default_history_page_fits_in_25000_text_bytes_and_has_budget_guidance()
-> anyhow::Result<()> {
    let name = "x".repeat(200);
    let server = MockServer::start().await;
    let mut body: Value = serde_json::from_slice(&capture("40-history/04-history-page.json")?)?;
    let history = body["history"]
        .as_object_mut()
        .context("missing captured history")?;
    let mut captured_job = history["slots"]
        .as_array()
        .and_then(|slots| slots.first())
        .context("missing captured history job")?
        .clone();
    captured_job["name"] = json!(name);
    captured_job["nzb_name"] = json!(name);
    history.insert("slots".into(), json!(vec![captured_job; 20]));
    history.insert("noofslots".into(), json!(20));
    mock_for(
        &server,
        Credential::api_key(KEY),
        ResponseTemplate::new(200).set_body_json(body),
        |c| async move {
            c.history()
                .list(&HistoryQuery::new().limit(input::list_limit(20)?))
                .await
                .map(|_| ())
        },
    )
    .await?
    .expect(2)
    .mount(&server)
    .await;

    let response = call(&server, None, HISTORY, json!({})).await?;
    let result = successful_result(&response)?;
    let jobs = listed_jobs(result)?;
    ensure!(jobs.len() == 20, "expected 20 jobs, got {}", jobs.len());
    ensure!(
        jobs.iter().all(|job| job["name"] == name
            && job["nzb_name"] == name
            && job.get("stage_log").is_none()),
        "expected both 200-character names and no stage logs"
    );
    let size = result_text(result)?.len();
    ensure!(size <= 25_000, "default history page is {size} bytes");

    let budget = 1_000;
    let oversized = call(&server, Some(budget), HISTORY, json!({})).await?;
    check_overflow(&oversized, size, budget, HISTORY_HINT)
}

#[tokio::test]
async fn oversized_queue_fails_at_default_budget_and_a_higher_budget_allows_it()
-> anyhow::Result<()> {
    let name = "é".repeat(200);
    let server = MockServer::start().await;
    mount_queue(&server, 160, &name, 2).await?;
    let args = json!({"limit":160});

    let full = call(&server, Some(200_000), QUEUE, args.clone()).await?;
    let result = successful_result(&full)?;
    let size = result_text(result)?.len();
    ensure!(size > DEFAULT_BUDGET, "queue page is only {size} bytes");
    let jobs = listed_jobs(result)?;
    ensure!(jobs.len() == 160, "expected 160 jobs, got {}", jobs.len());

    let response = call(&server, None, QUEUE, args).await?;
    check_overflow(&response, size, DEFAULT_BUDGET, QUEUE_HINT)
}

#[tokio::test]
async fn budget_boundary_counts_redacted_utf8_text_bytes() -> anyhow::Result<()> {
    let name = format!("{} {KEY}", "é".repeat(140));
    let server = MockServer::start().await;
    mount_queue(&server, 1, &name, 3).await?;
    let args = json!({"limit":1});

    let baseline = call(&server, None, QUEUE, args.clone()).await?;
    let full = successful_result(&baseline)?;
    let text = result_text(full)?;
    ensure!(
        text.contains(&format!("{} {MASKED_VALUE}", "é".repeat(140))) && !text.contains(KEY),
        "expected the credential mask in the job name"
    );
    let size = text.len();
    ensure!(
        text.chars().count() < size,
        "the job name must exercise UTF-8 byte counting"
    );
    ensure!(
        full.to_string().len() > size,
        "the envelope must exceed the text budget"
    );

    let boundary = call(&server, Some(size), QUEUE, args.clone()).await?;
    let exact = successful_result(&boundary)?;
    ensure!(exact == full, "the result changed at the byte boundary");
    let below = size.checked_sub(1).context("empty result text")?;
    let response = call(&server, Some(below), QUEUE, args).await?;
    check_overflow(&response, size, below, QUEUE_HINT)
}

#[tokio::test]
async fn oversized_tool_error_is_replaced_with_operator_guidance() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    let arg = "unexpected".repeat(100);
    let args = json!({(arg.as_str()): true});
    let original = call(&server, None, VERSION, args.clone()).await?;
    let original = &original["result"];
    ensure!(original["isError"] == true, "{original}");
    let text = result_text(original)?;
    ensure!(
        text.contains(&arg),
        "the original error must name the argument"
    );

    let response = call(&server, Some(256), VERSION, args).await?;
    check_overflow(&response, text.len(), 256, OPERATOR_HINT)?;
    let upstream_requests = server
        .received_requests()
        .await
        .context("request recording is enabled")?;
    ensure!(
        upstream_requests.is_empty(),
        "the refused call reached SABnzbd"
    );
    Ok(())
}

#[test]
fn budget_below_the_floor_is_refused_at_startup() -> anyhow::Result<()> {
    let floor = format!(
        "response_too_large: result is {} bytes, budget is {} bytes. {HISTORY_HINT}",
        usize::MAX,
        usize::MAX - 1
    )
    .len();
    for (file_budget, env_budget) in [(1, None), (floor, Some(floor - 1))] {
        let config = tempfile::NamedTempFile::new()?;
        std::fs::write(
            config.path(),
            format!("[mcp]\nmax_response_bytes = {file_budget}"),
        )?;
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_sabnzbd-mcp"));
        command
            .env_clear()
            .env("SABNZBD_API_KEY", KEY)
            .arg("--config")
            .arg(config.path());
        if let Some(bytes) = env_budget {
            command.env("SABNZBD_MCP_MAX_RESPONSE_BYTES", bytes.to_string());
        }
        let output = command.output()?;
        ensure!(
            output.status.code() == Some(1),
            "unexpected exit {}",
            output.status
        );
        ensure!(
            output.stdout.is_empty(),
            "server wrote to stdout at startup"
        );
        let error = String::from_utf8(output.stderr)?;
        ensure!(
            error.contains("max_response_bytes")
                && error.contains(&format!("at least {floor} bytes")),
            "{error}"
        );
    }
    Ok(())
}

fn successful_result(response: &Value) -> anyhow::Result<&Value> {
    ensure!(response.get("error").is_none(), "{response}");
    let result = &response["result"];
    ensure!(result["isError"] == false, "{result}");
    ensure!(result.get("structuredContent").is_none(), "{result}");
    let parsed: Value = serde_json::from_str(result_text(result)?)?;
    ensure!(parsed.is_object(), "{result}");
    Ok(result)
}

fn listed_jobs(result: &Value) -> anyhow::Result<Vec<Value>> {
    let parsed: Value = serde_json::from_str(result_text(result)?)?;
    parsed
        .pointer("/jobs")
        .and_then(Value::as_array)
        .cloned()
        .context("missing listed jobs")
}

fn check_overflow(response: &Value, size: usize, budget: usize, hint: &str) -> anyhow::Result<()> {
    ensure!(response.get("error").is_none(), "{response}");
    let result = &response["result"];
    ensure!(result["isError"] == true, "{result}");
    ensure!(result.get("structuredContent").is_none(), "{result}");
    let text = result_text(result)?;
    ensure!(
        text == format!(
            "response_too_large: result is {size} bytes, budget is {budget} bytes. {hint}"
        ),
        "unexpected overflow error: {text}"
    );
    ensure!(text.len() <= budget, "overflow error exceeds its budget");
    Ok(())
}

fn result_text(result: &Value) -> anyhow::Result<&str> {
    let content = result["content"]
        .as_array()
        .context("missing content blocks")?;
    let [block] = content.as_slice() else {
        anyhow::bail!("expected one content block: {result}");
    };
    ensure!(block["type"] == "text", "{block}");
    ensure!(
        result
            .pointer("/_meta/anthropic~1maxResultSizeChars")
            .is_none(),
        "result has vendor size metadata"
    );
    block["text"].as_str().context("missing text")
}

async fn mount_queue(
    server: &MockServer,
    page_size: usize,
    name: &str,
    requests: u64,
) -> anyhow::Result<()> {
    let capture = capture("30-queue/19-queue.json")?;
    let mut body: Value = serde_json::from_slice(&capture)?;
    let queue = body
        .get_mut("queue")
        .and_then(Value::as_object_mut)
        .context("missing captured queue")?;
    let mut job = queue
        .get("slots")
        .and_then(Value::as_array)
        .and_then(|slots| slots.first())
        .and_then(Value::as_object)
        .context("missing captured queue job")?
        .clone();
    job.insert("filename".into(), json!(name));
    queue.insert("slots".into(), json!(vec![job; page_size]));
    for field in ["limit", "finish", "noofslots", "noofslots_total"] {
        queue.insert(field.into(), json!(page_size));
    }
    let limit = input::list_limit(u32::try_from(page_size)?)?;
    mock_for(
        server,
        Credential::api_key(KEY),
        ResponseTemplate::new(200).set_body_json(body),
        |c| async move {
            c.queue()
                .list(&QueueQuery::new().limit(limit))
                .await
                .map(|_| ())
        },
    )
    .await?
    .expect(requests)
    .mount(server)
    .await;
    Ok(())
}

async fn call(
    server: &MockServer,
    budget: Option<usize>,
    tool: &str,
    arguments: Value,
) -> anyhow::Result<Value> {
    let config = budget.map_or_else(String::new, |bytes| {
        format!("[mcp]\nmax_response_bytes = {bytes}\n")
    });
    call_once(server, &config, KEY, tool, arguments).await
}

// Hand-written large reply: the captures contain only small ID lists.
fn large_job_ids() -> Vec<String> {
    (0..2_000)
        .map(|index| format!("00000000-0000-4000-8000-{index:012}"))
        .collect()
}

#[tokio::test]
async fn delete_all_reports_every_deletion_and_the_first_100_ids() -> anyhow::Result<()> {
    let ids = large_job_ids();
    let result = large_write(
        "sabnzbd_delete_all_queue_jobs",
        json!({}),
        json!({"status":true,"nzo_ids":ids}),
    )
    .await?;
    ensure!(
        result
            == json!({
                "deleted_job_count":2000, "deleted_job_ids":ids[..100]
            }),
        "{result}"
    );
    Ok(())
}

#[tokio::test]
async fn retry_all_and_add_report_the_count_and_first_100_new_ids() -> anyhow::Result<()> {
    let ids = large_job_ids();
    let mut statuses: Vec<_> = ids.iter().map(Some).collect();
    statuses.push(None);
    let retry = large_write(
        "sabnzbd_retry_all_history_jobs",
        json!({}),
        json!({"status":statuses}),
    )
    .await?;
    ensure!(
        retry == json!({"job_count":2000, "job_ids":ids[..100], "failed":1}),
        "{retry}"
    );
    let add = large_write(
        "sabnzbd_add_nzb_instance_path",
        json!({"instance_path":"/nzb/pack.nzb"}),
        json!({"status":true,"nzo_ids":ids}),
    )
    .await?;
    ensure!(
        add == json!({"job_count":2000, "job_ids":ids[..100]}),
        "{add}"
    );
    Ok(())
}

#[tokio::test]
async fn delete_by_id_counts_deleted_and_missing_ids_before_capping_either_list()
-> anyhow::Result<()> {
    let deleted = large_job_ids();
    let missing: Vec<_> = (0..150).map(|index| format!("missing-{index}")).collect();
    let requested: Vec<_> = deleted.iter().chain(&missing).collect();
    let jobs = large_write(
        "sabnzbd_delete_queue_jobs",
        json!({"job_ids":requested}),
        json!({"status":true,"nzo_ids":deleted}),
    )
    .await?;
    ensure!(
        jobs == json!({"deleted_job_count":2000, "deleted_job_ids":deleted[..100],
        "not_found_job_count":150, "not_found_job_ids":missing[..100]}),
        "{jobs}"
    );
    let files = large_write(
        "sabnzbd_delete_job_files",
        json!({"job_id":"job", "file_ids":requested}),
        json!({"status":true,"nzf_ids":deleted}),
    )
    .await?;
    ensure!(
        files
            == json!({"deleted_job_file_count":2000, "deleted_job_file_ids":deleted[..100],
        "not_found_job_file_count":150, "not_found_job_file_ids":missing[..100]}),
        "{files}"
    );
    Ok(())
}

// Hand-written large replies exercise the captured wire shapes at a scale absent from the rig.
async fn large_write(tool: &str, arguments: Value, reply: Value) -> anyhow::Result<Value> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(200).set_body_json(reply))
        .expect(1)
        .mount(&server)
        .await;
    let response = call_once(
        &server,
        "[mcp]\nconfirm_destructive = \"off\"",
        KEY,
        tool,
        arguments,
    )
    .await?;
    Ok(serde_json::from_str(result_text(successful_result(
        &response,
    )?)?)?)
}
