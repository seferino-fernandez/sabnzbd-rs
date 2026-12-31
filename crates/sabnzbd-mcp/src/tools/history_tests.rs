use rmcp::ServerHandler as _;
use rmcp::handler::server::common::schema_for_output;
use sabnzbd_core::{Call, Config, History};
use serde_json::json;
use wiremock::MockServer;

use super::{
    schema::close_object_schemas,
    test_support::{
        NZB_PATH, assert_no_requests, assert_succeeded, assert_uploaded, call_error,
        confirmable_error, confirmation_prompt, error_text, run_tool, structured, tool_case,
        tools_at, tools_for, untouched_upstream,
    },
};

const LIST: &str = "sabnzbd_list_history";
const RETRY: &str = "sabnzbd_retry_history_job";
const SCRIPT_LOG: &str = "sabnzbd_get_script_log";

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
async fn history_filters_become_form_fields() {
    let reply = tool_case(Call::HistoryList).reply;
    for (arguments, expected) in [
        (
            json!({
                "archive": true, "search": "Tiny*", "categories": ["tv", "*"],
                "statuses": ["completed", "failed"], "job_ids": ["a", "b"], "start": 3, "limit": 5
            }),
            "&search=Tiny*&cat=tv%2C*&status=Completed%2CFailed&nzo_ids=a%2Cb&start=3&archive=1&limit=5",
        ),
        (
            json!({"failed_only": true}),
            "&failed_only=1&archive=0&limit=20",
        ),
    ] {
        let (form, _) = run_tool(LIST, arguments, reply).await;
        assert_eq!(
            form,
            format!("mode=history&output=json&apikey=test-key{expected}")
        );
    }
}

#[tokio::test]
async fn history_reads_stage_logs_only_when_asked() {
    let reply = tool_case(Call::HistoryList).reply;
    let args = json!({"include_stage_log": true});
    let (_, with) = run_tool(LIST, args.clone(), reply).await;
    let (_, without) = run_tool(LIST, json!({}), reply).await;
    let mut with = structured(with);
    let log = with["jobs"][0].as_object_mut().unwrap().remove("stage_log");
    assert_eq!(
        log,
        Some(json!([{"stage": "Unpack", "lines": ["No space"]}]))
    );
    assert_eq!(structured(without), with);

    // A log that core cannot read shows which calls read it.
    let unreadable = reply.replace(r#"["No space"]"#, "1");
    let (_, unread) = run_tool(LIST, json!({}), &unreadable).await;
    assert_succeeded(&unread, LIST);
    let (_, failed) = run_tool(LIST, args, &unreadable).await;
    let message = error_text(&failed);
    assert!(message.contains("stage_log"), "{message}");
}

#[tokio::test]
async fn a_script_log_page_is_the_end_of_the_log_unless_start_is_given() {
    let log: Vec<_> = (1..=101).map(|line| line.to_string()).collect();
    for (paging, start, end) in [
        (json!({}), 1, 101),
        (json!({"limit": 2}), 99, 101),
        (json!({"limit": 200}), 0, 101),
        (json!({"start": 0, "limit": 2}), 0, 2),
        (json!({"start": 100}), 100, 101),
        (json!({"start": 101}), 101, 101),
    ] {
        let mut arguments = paging.clone();
        arguments["job_id"] = json!("a");
        let (_, result) = run_tool(SCRIPT_LOG, arguments, &log.join("\n")).await;
        let page = json!({"line_count": 101, "start": start, "lines": log[start..end]});
        assert_eq!(structured(result), page, "{paging}");
    }
    let (_, empty) = run_tool(SCRIPT_LOG, json!({"job_id": "a"}), "").await;
    let page = json!({"line_count": 0, "start": 0, "lines": []});
    assert_eq!(structured(empty), page);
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
    for (args, value, search) in [
        (json!({}), "all", ""),
        (json!({"only": "failed"}), "failed", ""),
        (
            json!({"only": "completed", "search": "Tiny.1"}),
            "completed",
            "&search=Tiny.1",
        ),
    ] {
        for (tool, archive) in [
            ("sabnzbd_archive_all_history_jobs", 1),
            ("sabnzbd_delete_all_history_jobs", 0),
        ] {
            let (form, result) = run_tool(tool, args.clone(), r#"{"status":true}"#).await;
            assert_eq!(structured(result), json!({}));
            let expected = format!("&name=delete&value={value}&archive={archive}{search}");
            assert!(form.ends_with(&expected), "{tool} {args}: {form}");
        }
    }
}

#[tokio::test]
async fn history_retry_uploads_a_replacement_and_returns_the_new_id() {
    let reply = r#"{"status":true,"nzo_id":"job-2"}"#;
    let args = json!({"job_id": "job-1", "nzb_local_path": NZB_PATH, "password": "pw"});
    let (body, result) = run_tool(RETRY, args, reply).await;
    assert_uploaded(
        &body,
        "tiny.nzb",
        &[("mode", "retry"), ("value", "job-1"), ("password", "pw")],
    );
    assert_eq!(structured(result), json!({"job_id": "job-2"}));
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
