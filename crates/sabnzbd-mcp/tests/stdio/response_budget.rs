//! The response budget through the real stdio tool handler.

use super::{call_once, instance, received};

use anyhow::{Context as _, ensure};
use serde_json::{Value, json};
use wiremock::MockServer;

const QUEUE: &str = "sabnzbd_list_queue";
const HISTORY: &str = "sabnzbd_list_history";
const SEARCH: &str = "sabnzbd_search_indexers";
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
    let server = queue_instance(20, &name).await;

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
    let slot = json!({
        "nzo_id": "ce9603e3-b881-47d8-89c2-9e068a7ca602", "name": name, "nzb_name": name,
        "status": "Completed", "category": "movies", "pp": "D", "script": "sleep.sh",
        "url": "https://indexer.test/api?t=get&id=0123456789abcdef", "url_info": "", "report": "",
        "storage": "/config/Downloads/complete/Show/Show.mkv",
        "path": "/config/Downloads/incomplete/Show", "bytes": 1_073_741_824, "completed": 1_795_384_977,
        "time_added": 1_795_384_971, "download_time": 60, "postproc_time": 10,
        "duplicate_key": "show/1/1", "md5sum": "c3bed20f7d1c9692548a1a9ef9dc61ad",
        "password": "", "fail_message": "", "script_line": "", "action_line": "", "loaded": false,
        "archive": false, "retry": 0,
        "stage_log": [{"name": "Unpack", "actions": ["x".repeat(2_000)]}]
    });
    let reply = json!({"history": {
        "slots": vec![slot; 20], "noofslots": 20, "ppslots": 0, "last_history_update": 164,
        "day_size": "1 GB", "week_size": "1 GB", "month_size": "1 GB", "total_size": "1 GB",
        "version": "5.1.3"
    }});
    let server = instance(200, reply.to_string()).await;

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
async fn default_search_page_fits_in_25000_text_bytes() -> anyhow::Result<()> {
    let hash = "0123456789abcdef0123456789abcdef";
    let result = json!({
        "title": "x".repeat(100), "baselink": "indexer.test", "size_str": "12.3 GB",
        "url": format!("https://api.indexer.test/api?t=get&id={hash}&apikey={hash}"),
        "details_url": format!("https://indexer.test/details/{hash}"),
        "age": "1103d", "category": "TV > HD", "password": false
    });
    let reply = json!({"nzbsearch": {
        "query": "x", "results": vec![result; 100], "total": 100, "total_available": 5000
    }});
    let server = instance(200, reply.to_string()).await;

    let response = call(&server, None, SEARCH, json!({"text": "x"})).await?;
    let text = result_text(successful_result(&response)?)?;
    let page: Value = serde_json::from_str(text)?;
    let count = page["results"].as_array().map(Vec::len);
    ensure!(count == Some(50), "expected 50 results, got {count:?}");
    let size = text.len();
    ensure!(size <= 25_000, "default search page is {size} bytes");
    Ok(())
}

#[tokio::test]
async fn oversized_queue_fails_at_default_budget_and_a_higher_budget_allows_it()
-> anyhow::Result<()> {
    let name = "é".repeat(200);
    let server = queue_instance(160, &name).await;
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
async fn budget_boundary_counts_utf8_text_bytes() -> anyhow::Result<()> {
    let name = "é".repeat(140);
    let server = queue_instance(1, &name).await;
    let args = json!({"limit":1});

    let baseline = call(&server, None, QUEUE, args.clone()).await?;
    let full = successful_result(&baseline)?;
    let text = result_text(full)?;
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
    ensure!(
        received(&server).await?.is_empty(),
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

/// An instance with `page_size` queue jobs named `name`.
async fn queue_instance(page_size: usize, name: &str) -> MockServer {
    let job = json!({
        "nzo_id": "d2f0ceca-dfb6-4247-ae12-a837fa6ea7ed", "index": 0, "filename": name,
        "status": "Downloading", "priority": "Normal", "unpackopts": "3", "cat": "movies",
        "script": "sleep.sh", "password": "", "labels": [], "mb": "1024.00", "mbleft": "512.00",
        "mbmissing": "0.00", "percentage": "50", "direct_unpack": null, "timeleft": "0:10:00",
        "avg_age": "1103d", "time_added": 1_795_384_950
    });
    let reply = json!({"queue": {
        "slots": vec![job; page_size], "noofslots": page_size, "noofslots_total": page_size,
        "version": "5.1.3", "status": "Downloading", "paused": false, "paused_all": false,
        "pause_int": "0", "kbpersec": "1024.00", "speedlimit_abs": "", "mb": "1024.00",
        "mbleft": "512.00", "timeleft": "0:10:00", "diskspace1": "1200.00", "diskspace2": "1200.00",
        "diskspacetotal1": "1861.00", "diskspacetotal2": "1861.00", "have_quota": false,
        "quota": "", "left_quota": "", "cache_art": "4", "cache_size": "128 KB",
        "have_warnings": "0", "finishaction": null
    }});
    instance(200, reply.to_string()).await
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

/// The result of one unconfirmed write.
async fn large_write(tool: &str, arguments: Value, reply: Value) -> anyhow::Result<Value> {
    let server = instance(200, reply.to_string()).await;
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
