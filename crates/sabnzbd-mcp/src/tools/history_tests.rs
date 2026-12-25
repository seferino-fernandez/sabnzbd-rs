use super::test_support::TEST_API_KEY;
use rmcp::ServerHandler as _;
use rmcp::handler::server::common::schema_for_output;
use sabnzbd_core::{
    Config, Credential, DeleteOptions, History, HistoryBulkFilter, HistoryQuery, JobId, NzbUpload,
    RetryOptions, input,
};
use sabnzbd_test_support::{
    TINY_NZB, TINY_NZB_PATH, capture, capture_instance, core_call, mock_for, server_for,
};
use serde_json::{Value, json};
use wiremock::{MockServer, ResponseTemplate};

use super::{
    schema::close_object_schemas,
    test_support::{
        assert_no_requests, assert_succeeded, call_error, call_tool, confirmable_error,
        confirmation_prompt, mount_capture, structured, tools_at, tools_for, untouched_upstream,
    },
};
use crate::config::ConfirmDestructive;

const LIST: &str = "sabnzbd_list_history";
const RETRY: &str = "sabnzbd_retry_history_job";

#[test]
fn history_schema_only_relaxes_core_stage_log_requirement() {
    let tools = tools_at(Config::default().base_url, 65_536);
    let tool = tools.get_tool(LIST).unwrap();
    assert!(tool.output_schema.is_none());
    let mut advertised = json!(schema_for_output::<super::history::ProjectedHistory>());
    close_object_schemas(&mut advertised);
    let required = advertised["$defs"]["HistoryJob"]["required"]
        .as_array_mut()
        .unwrap();
    assert!(!required.iter().any(|field| field == "stage_log"));

    let mut core = json!(schema_for_output::<History>());
    close_object_schemas(&mut core);
    let core_required = core["$defs"]["HistoryJob"]["required"].as_array().unwrap();
    let position = core_required
        .iter()
        .position(|field| field == "stage_log")
        .unwrap();
    required.insert(position, json!("stage_log"));
    assert_eq!(advertised, core);
}

#[tokio::test]
async fn history_filters_and_stage_log_switch_preserve_core_values() {
    const JOB: &str = "ce9603e3-b881-47d8-89c2-9e068a7ca602";
    let server = MockServer::start().await;
    let tools = tools_for(&server);
    for (invoke, file, count) in [
        (
            core_call!(
                c,
                c.history().list(
                    &HistoryQuery::new()
                        .search("Tiny*")
                        .categories([input::CategoryFilter::new("tv")?])
                        .statuses(input::NonEmpty::new([
                            input::HistoryJobStatus::Completed,
                            input::HistoryJobStatus::Failed
                        ])?)
                        .job_ids(input::NonEmpty::new([JobId::new(
                            "ce9603e3-b881-47d8-89c2-9e068a7ca602"
                        )?])?)
                        .start(0)
                        .archive()
                        .limit(input::list_limit(5)?)
                )
            ),
            "40-history/42-history-archive.json",
            2,
        ),
        (
            core_call!(
                c,
                c.history().list(
                    &HistoryQuery::new()
                        .failed_only()
                        .limit(input::list_limit(20)?)
                )
            ),
            "40-history/11-history-failed-only.json",
            1,
        ),
    ] {
        mount_capture(&server, invoke, file, count).await;
    }

    let args = json!({"archive":true,"search":"Tiny*","categories":["tv"],"statuses":["completed","failed"],"job_ids":[JOB],"start":0,"limit":5});
    let without = structured(call_tool(&tools, LIST, args.clone()).await);
    let mut with_args = args;
    with_args["include_stage_log"] = json!(true);
    let mut with = structured(call_tool(&tools, LIST, with_args).await);
    let archived_jobs = with["jobs"].as_array_mut().unwrap();
    assert_eq!(archived_jobs.len(), 1);
    for job in archived_jobs {
        let log = job.as_object_mut().unwrap().remove("stage_log").unwrap();
        assert!(log.as_array().is_some_and(|entries| !entries.is_empty()));
        assert_eq!(job["archived"], true);
    }
    assert_eq!(without, with);

    let failed_only = structured(call_tool(&tools, LIST, json!({"failed_only":true})).await);
    let failed_jobs = failed_only["jobs"].as_array().unwrap();
    assert_eq!(failed_jobs.len(), 4);
    assert!(failed_jobs.iter().all(|job| job["status"] == "failed"));
}

#[tokio::test]
async fn history_reads_stage_logs_only_when_asked() {
    // Edited capture: captures/40-history/04-history-page.json. Replace one stage log with a
    // string, which core cannot read, to show which calls read it.
    let mut reply: Value =
        serde_json::from_slice(&capture("40-history/04-history-page.json").unwrap()).unwrap();
    *reply.pointer_mut("/history/slots/0/stage_log").unwrap() = json!("unreadable");
    let reply = ResponseTemplate::new(200).set_body_json(reply);

    let without = server_for(reply.clone()).await;
    assert_succeeded(
        &call_tool(&tools_for(&without), LIST, json!({})).await,
        LIST,
    );

    let with = server_for(reply).await;
    let args = json!({"include_stage_log": true});
    let message = call_error(&tools_for(&with), LIST, args).await;
    assert!(message.contains("stage_log"), "{message}");
}

#[tokio::test]
async fn history_rejects_conflicting_filters_and_invalid_upload_paths_locally() {
    let server = MockServer::start().await;
    let tools = tools_for(&server);
    for (name, args, field) in [
        (
            LIST,
            json!({"failed_only":true,"statuses":["failed"]}),
            "statuses and failed_only",
        ),
        (
            LIST,
            json!({"statuses":["unrecognized"]}),
            "unknown variant",
        ),
        (
            RETRY,
            json!({"job_id":"2156828d-f499-479f-8eb7-ec1d0ac7af55","nzb_local_path":"tiny.nzb"}),
            "nzb_local_path",
        ),
    ] {
        let message = call_error(&tools, name, args).await;
        assert!(message.contains(field), "{message}");
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn history_bulk_filters_select_all_failed_or_completed() {
    for (args, file, filter) in [
        (
            json!({}),
            "40-history/52-delete-all.json",
            HistoryBulkFilter::new(),
        ),
        (
            json!({"only":"failed"}),
            "40-history/48-delete-failed.json",
            HistoryBulkFilter::new().failed_only(),
        ),
        (
            json!({"only":"completed","search":"Tiny.1"}),
            "40-history/49-delete-completed-search.json",
            HistoryBulkFilter::new()
                .completed_only()
                .search(input::NonBlank::new("Tiny.1").unwrap()),
        ),
    ] {
        let key = || Credential::api_key(TEST_API_KEY);
        let archive_filter = filter.clone();
        let archiver = capture_instance(key(), file, 1, |c| async move {
            c.history().archive_all(&archive_filter).await
        })
        .await
        .unwrap();
        let deleter = capture_instance(key(), file, 1, |c| async move {
            c.history().delete_all(&filter, &DeleteOptions::new()).await
        })
        .await
        .unwrap();
        for (tool, server) in [
            ("sabnzbd_archive_all_history_jobs", archiver),
            ("sabnzbd_delete_all_history_jobs", deleter),
        ] {
            let tools = tools_for(&server).with_confirm_destructive(ConfirmDestructive::Off);
            let result = call_tool(&tools, tool, args.clone()).await;
            assert_eq!(result.is_error, Some(false), "{tool} {args}: {result:?}");
            assert_eq!(structured(result), json!({}));
            assert_eq!(server.received_requests().await.unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn history_retry_with_replacement_sends_multipart_and_returns_the_new_id() {
    let job = "ff497d1d-73fc-4241-92f0-0953b5fdb061";
    let upload = TINY_NZB_PATH;
    let server = capture_instance(
        Credential::api_key(TEST_API_KEY),
        "40-history/32-retry-with-nzb.json",
        1,
        |c| async move {
            c.history()
                .retry(
                    &JobId::new(job)?,
                    &RetryOptions::new()
                        .nzb(NzbUpload::new("tiny.nzb", TINY_NZB)?)
                        .password("archive-pass"),
                )
                .await
                .map(|_| ())
        },
    )
    .await
    .unwrap();
    let tools = tools_for(&server);
    let args = json!({"job_id":job,"nzb_local_path":upload,"password":"archive-pass"});
    let result = call_tool(&tools, RETRY, args).await;
    assert_eq!(result.is_error, Some(false));
    assert_eq!(
        structured(result),
        json!({"job_id":"8ab2b2f1-1cc6-45bd-898e-ad6e2f16eb25"})
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn empty_history_listing_filters_are_refused_locally() {
    let server = MockServer::start().await;
    let tools = tools_for(&server);
    for field in ["categories", "statuses"] {
        let message = call_error(&tools, LIST, json!({field: []})).await;
        assert_eq!(
            message,
            format!("failed to deserialize parameters: {field}: expected at least one value")
        );
        assert_no_requests(&server).await;
    }
}

#[tokio::test]
async fn retry_all_returns_successful_outcome_when_some_jobs_fail() {
    let server = MockServer::start().await;
    // Keep the captured retry_all reply shape and IDs; replacing one successful
    // status entry with null is the sole change and represents one failed retry.
    let mut reply: Value =
        serde_json::from_slice(&capture("40-history/36-retry-all.json").unwrap())
            .expect("retry_all capture is valid JSON");
    reply["status"][0] = Value::Null;
    mock_for(
        &server,
        Credential::api_key(TEST_API_KEY),
        ResponseTemplate::new(200).set_body_json(reply),
        core_call!(c, c.history().retry_all()),
    )
    .await
    .unwrap()
    .expect(1)
    .mount(&server)
    .await;

    let tools = tools_for(&server);
    let result = call_tool(&tools, "sabnzbd_retry_all_history_jobs", json!({})).await;

    assert_succeeded(&result, "sabnzbd_retry_all_history_jobs");
    assert_eq!(
        structured(result),
        json!({
            "job_ids": [
                "7a8371d0-dec0-4725-8ae1-2489f982fda9",
                "80490aa4-9793-4eeb-8c6e-5dba92991f64"
            ],
            "job_count": 2, "failed": 1
        })
    );
}

#[tokio::test]
async fn history_writes_validate_arguments_before_confirmation() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    for name in [
        "sabnzbd_delete_history_jobs",
        "sabnzbd_archive_history_jobs",
        "sabnzbd_mark_history_jobs_completed",
    ] {
        for ids in [
            json!([]),
            json!([" "]),
            json!(["a,b"]),
            json!(["completed"]),
        ] {
            let message = confirmable_error(&tools, name, json!({"job_ids": ids})).await;
            assert!(message.contains("job_id"), "{name}: {message}");
        }
    }
    for (name, args, field) in [
        (
            "sabnzbd_delete_all_history_jobs",
            json!({"only":"all"}),
            "unknown variant",
        ),
        (
            "sabnzbd_delete_all_history_jobs",
            json!({"delete_files":"true"}),
            "expected a boolean",
        ),
        (
            "sabnzbd_archive_all_history_jobs",
            json!({"search":42}),
            "expected a string",
        ),
        (
            "sabnzbd_archive_all_history_jobs",
            json!({"delete_files":true}),
            "delete_files",
        ),
        (
            "sabnzbd_archive_all_history_jobs",
            json!({"only":"waiting"}),
            "unknown variant",
        ),
    ] {
        let message = confirmable_error(&tools, name, args).await;
        assert!(message.contains(field), "{name}: {message}");
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn history_writes_prompt_with_the_effects_before_sending() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    for (name, args, expected) in [
        (
            "sabnzbd_delete_history_jobs",
            json!({"job_ids":["one"]}),
            "Delete 1 history job, from the history or the archive? This cannot be undone.\nJobs: \"one\"",
        ),
        (
            "sabnzbd_delete_history_jobs",
            json!({"job_ids":["one","two"],"delete_files":true}),
            "Delete 2 history jobs, from the history or the archive, and what failed jobs among them left in the temporary folder? This cannot be undone.\nJobs: \"one\", \"two\"",
        ),
        (
            "sabnzbd_delete_all_history_jobs",
            json!({"only":"failed","search":"Tiny\n\"*\"","delete_files":true}),
            "Delete every failed history job whose name matches \"Tiny\\n\\\"*\\\"\", in the history and the archive, and what failed jobs left in the temporary folder? This cannot be undone.",
        ),
        (
            "sabnzbd_delete_all_history_jobs",
            json!({"only":"completed","delete_files":true}),
            "Delete every completed history job, in the history and the archive? This cannot be undone.",
        ),
        (
            "sabnzbd_delete_all_history_jobs",
            json!({}),
            "Delete every history job, in the history and the archive? This cannot be undone.",
        ),
        (
            "sabnzbd_archive_history_jobs",
            json!({"job_ids":["one"]}),
            "Archive 1 history job? Nothing here moves a job back out of the archive, and on an instance with its archive disabled this deletes them for good. This cannot be undone.\nJobs: \"one\"",
        ),
        (
            "sabnzbd_archive_all_history_jobs",
            json!({"only":"completed","search":"Tiny.1"}),
            "Archive every completed history job whose name matches \"Tiny.1\"? Nothing here moves a job back out of the archive, and on an instance with its archive disabled this deletes them for good. This cannot be undone.",
        ),
        (
            "sabnzbd_archive_all_history_jobs",
            json!({}),
            "Archive every history job? Nothing here moves a job back out of the archive, and on an instance with its archive disabled this deletes them for good. This cannot be undone.",
        ),
        (
            "sabnzbd_mark_history_jobs_completed",
            json!({"job_ids": (1..=12).map(|id| id.to_string()).collect::<Vec<_>>()}),
            "Mark 12 history jobs as completed? This deletes each job's folder in the temporary folder, so they can no longer be retried. This cannot be undone.\nJobs: \"1\", \"2\", \"3\", \"4\", \"5\", \"6\", \"7\", \"8\", \"9\", \"10\" and 2 more",
        ),
    ] {
        assert_eq!(
            confirmation_prompt(&tools, name, args).await,
            expected,
            "{name}"
        );
    }
    assert_no_requests(&server).await;
}
