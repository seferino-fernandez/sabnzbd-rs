//! Tool errors through the real stdio binary.

use super::{call_once, instance, received};
use anyhow::ensure;
use serde_json::json;
use wiremock::MockServer;

#[tokio::test]
async fn bulk_actions_refuse_blank_search_without_a_request() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    for tool in [
        "sabnzbd_delete_all_queue_jobs",
        "sabnzbd_delete_all_history_jobs",
        "sabnzbd_archive_all_history_jobs",
    ] {
        for config in ["", "[mcp]\nconfirm_destructive = \"off\""] {
            for search in ["", " \t"] {
                let response = call_once(
                    &server,
                    config,
                    "tool-error-test-key",
                    tool,
                    json!({ "search": search }),
                )
                .await?;
                let result = &response["result"];
                ensure!(result["isError"] == true, "{response}");
                ensure!(
                    result["content"]
                        == json!([{
                            "type": "text",
                            "text": "failed to deserialize parameters: search: expected nonblank text"
                        }]),
                    "{response}"
                );
                let sent = received(&server).await?;
                ensure!(sent.is_empty(), "{tool} sent {sent:?}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn upstream_failure_is_one_tool_error_text_block() -> anyhow::Result<()> {
    let server = instance(500, "<html>").await;
    let response = call_once(
        &server,
        "",
        "tool-error-test-key",
        "sabnzbd_get_version",
        json!({}),
    )
    .await?;
    let result = &response["result"];
    ensure!(result["isError"] == true, "{response}");
    ensure!(result.get("structuredContent").is_none(), "{response}");
    ensure!(
        result["content"]
            == json!([{
                "type": "text",
                "text": "unexpected http status 500. The instance may have acted, and a listing shows whether it did."
            }]),
        "{response}"
    );
    Ok(())
}
