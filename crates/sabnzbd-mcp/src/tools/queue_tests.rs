use rmcp::ServerHandler as _;
use sabnzbd_core::{Call, Priority, input};
use serde_json::{Value, json};
use wiremock::MockServer;

use super::test_support::{
    assert_no_requests, assert_succeeded, call_error, call_tool, confirmable_error,
    confirmation_prompt, replying, run_tool, tool_case, tools_for, untouched_upstream,
};

const DELETED: &str = "8a2c60ee-c893-4beb-9b6b-551263b03c90";

#[tokio::test]
async fn invalid_filters_and_paging_are_refused_locally() {
    let server = MockServer::start().await;
    let tools = tools_for(&server);
    for (arguments, field) in [
        (json!({"categories":["default"]}), "categories"),
        (json!({"job_ids":["all"]}), "job_ids"),
        (json!({"job_ids":[]}), "job_ids"),
        (json!({"limit":0}), "limit"),
    ] {
        let message = call_error(&tools, "sabnzbd_list_queue", arguments).await;
        assert!(message.contains(&format!("{field}:")), "{message}");
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn empty_queue_listing_filters_are_refused_locally() {
    let server = MockServer::start().await;
    let tools = tools_for(&server);
    for field in ["categories", "priorities"] {
        let message = call_error(&tools, "sabnzbd_list_queue", json!({field: []})).await;
        assert_eq!(
            message,
            format!("failed to deserialize parameters: {field}: expected at least one value")
        );
        assert_no_requests(&server).await;
    }
}

#[tokio::test]
async fn other_arguments_become_form_fields() {
    const ACCEPTED: &str = r#"{"status":true}"#;
    for (name, args, reply, expected) in [
        (
            "sabnzbd_list_queue",
            json!({
                "search": "Show", "categories": ["tv", "*"],
                "priorities": ["low", "normal", "high", "force"], "job_ids": ["one", "two"],
                "start": 2, "limit": 4
            }),
            tool_case(Call::QueueList).reply,
            "&search=Show&cat=tv%2C*&priority=-1%2C0%2C1%2C2&nzo_ids=one%2Ctwo&start=2&limit=4",
        ),
        (
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["one"], "delete_files": true}),
            r#"{"status":true,"nzo_ids":[]}"#,
            "&name=delete&value=one&del_files=1",
        ),
        (
            "sabnzbd_sort_queue",
            json!({"key": "name", "descending": true}),
            ACCEPTED,
            "&name=sort&sort=name&dir=desc",
        ),
        (
            "sabnzbd_set_job_category",
            json!({"job_id": "one", "default_category": true}),
            ACCEPTED,
            "&value=one&value2=*",
        ),
        (
            "sabnzbd_set_job_category",
            json!({"job_id": "one", "category": "*"}),
            ACCEPTED,
            "&value=one&value2=*",
        ),
        (
            "sabnzbd_set_job_script",
            json!({"job_id": "one", "no_script": true}),
            ACCEPTED,
            "&value=one&value2=None",
        ),
    ] {
        let (form, result) = run_tool(name, args, reply).await;
        assert_succeeded(&result, name);
        let fields = form.split_once("&apikey=test-key").unwrap().1;
        assert_eq!(fields, expected, "{name}");
    }
}

#[tokio::test]
async fn priority_choices_match_the_values_core_accepts() {
    let server = replying(tool_case(Call::QueueList).reply).await;
    let tools = tools_for(&server);
    let tool = tools.get_tool("sabnzbd_list_queue").unwrap();
    let schema = Value::Object((*tool.input_schema).clone());
    let choices = schema["$defs"]["Priority"]["enum"].as_array().unwrap();
    let known = schemars::schema_for!(Priority);
    let labels = known
        .get("description")
        .and_then(Value::as_str)
        .unwrap()
        .strip_prefix("Known values: ")
        .unwrap()
        .trim_end_matches('.');
    let mut accepted = Vec::new();
    for value in labels.split(", ").chain(["unknown_priority"]) {
        let allowed = serde_json::from_value::<input::Priority>(json!(value)).is_ok();
        let result = call_tool(&tools, "sabnzbd_list_queue", json!({"priorities":[value]})).await;
        assert_eq!(result.is_error, Some(!allowed), "{value}");
        if allowed {
            accepted.push(json!(value));
        }
    }
    assert_eq!(&accepted, choices);
}

#[tokio::test]
async fn queue_write_exactly_one_of_refuses_both_or_neither_without_sending() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    for (name, field, value, flag) in [
        (
            "sabnzbd_set_job_category",
            "category",
            "movies",
            "default_category",
        ),
        ("sabnzbd_set_job_script", "script", "sleep.sh", "no_script"),
    ] {
        for args in [
            json!({"job_id": DELETED}),
            json!({"job_id": DELETED, (flag): false}),
            json!({"job_id": DELETED, (flag): true, (field): value}),
        ] {
            let message = call_error(&tools, name, args).await;
            assert_eq!(
                message,
                format!("expected exactly one of {field} and {flag} set to true")
            );
            assert_no_requests(&server).await;
        }
    }
}

#[tokio::test]
async fn queue_write_rejects_out_of_range_or_invalid_arguments_without_sending() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    for (name, args, field) in [
        ("sabnzbd_pause_queue_for", json!({"minutes": 0}), "minutes"),
        (
            "sabnzbd_pause_queue_for",
            json!({"minutes": u64::MAX}),
            "minutes",
        ),
        (
            "sabnzbd_set_speed_limit",
            json!({"bytes_per_second": 100}),
            "bytes_per_second",
        ),
        ("sabnzbd_set_speed_limit_percent", json!({}), "percent"),
        (
            "sabnzbd_set_speed_limit_percent",
            json!({"percent": 0}),
            "percent",
        ),
        (
            "sabnzbd_set_speed_limit_percent",
            json!({"percent": 101}),
            "percent",
        ),
        (
            "sabnzbd_move_job",
            json!({"job_id": DELETED, "position": -1}),
            "-1",
        ),
        ("sabnzbd_pause_jobs", json!({"job_ids": []}), "job_ids"),
        ("sabnzbd_resume_jobs", json!({"job_ids": []}), "job_ids"),
        ("sabnzbd_sort_queue", json!({"key": "avg_age"}), "avg_age"),
        (
            "sabnzbd_set_job_priority",
            json!({"job_id": DELETED, "priority": "repair"}),
            "repair",
        ),
        (
            "sabnzbd_set_job_post_processing_level",
            json!({"job_id": DELETED, "post_processing_level": "unknown"}),
            "unknown",
        ),
        (
            "sabnzbd_rename_job",
            json!({"job_id": DELETED, "name": " "}),
            "name",
        ),
        (
            "sabnzbd_set_job_script",
            json!({"job_id": DELETED, "script": " "}),
            "script",
        ),
    ] {
        let message = call_error(&tools, name, args).await;
        assert!(message.contains(field), "{name}: {message}");
        assert_no_requests(&server).await;
    }
}

#[tokio::test]
async fn invalid_job_selections_fail_before_confirmation() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    for ids in [
        json!([]),
        json!([""]),
        json!(["  "]),
        json!(["valid", "all"]),
        json!(["a,b"]),
    ] {
        let message =
            confirmable_error(&tools, "sabnzbd_delete_queue_jobs", json!({"job_ids":ids})).await;
        assert!(
            message.starts_with("failed to deserialize parameters: job_ids:"),
            "{message}"
        );
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn invalid_delete_all_queue_jobs_arguments_fail_before_confirmation() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    for (args, field) in [
        (json!({"search":42}), "failed to deserialize parameters:"),
        (json!({"delete_files":false}), "delete_files"),
    ] {
        let message = confirmable_error(&tools, "sabnzbd_delete_all_queue_jobs", args).await;
        assert!(message.contains(field), "{message}");
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn delete_all_queue_jobs_prompts_before_sending() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    for (args, expected) in [
        (
            json!({"search":"golf\n\"1\""}),
            "Delete every job in the queue whose name contains \"golf\\n\\\"1\\\"\", and what they have downloaded so far? This cannot be undone.",
        ),
        (
            json!({}),
            "Delete every job in the queue, and what they have downloaded so far? This cannot be undone.",
        ),
    ] {
        assert_eq!(
            confirmation_prompt(&tools, "sabnzbd_delete_all_queue_jobs", args).await,
            expected
        );
    }
    assert_no_requests(&server).await;
}
