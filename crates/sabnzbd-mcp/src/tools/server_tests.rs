use super::AppTools;
use crate::config::{ConfirmDestructive, McpConfig};
use crate::tools::schema::close_object_schemas;
use crate::tools::test_support::{
    TOOL_CASES, arguments as call_arguments, assert_no_requests, assert_succeeded, call,
    call_error, call_in, call_tool, complete, confirmable, context, error_text, first_text,
    listed_tools, request_count, structured, tool_case, tools_at, tools_for, tools_in_mode,
    untouched_upstream, upstream, valid_arguments,
};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ClientCapabilities, ElicitationCapability,
    ProtocolVersion, Tool, UrlElicitationCapability,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use sabnzbd_core::{Call, Config, Credential, CredentialKind, QueueSortKey, Section, input};
use sabnzbd_test_support::json_reply;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use wiremock::Match;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DELETED: &str = "8a2c60ee-c893-4beb-9b6b-551263b03c90";
const MISSING: &str = "SABnzbd_nzo_doesnotexist";

fn all_tool_names(tools: &AppTools) -> Vec<String> {
    tools
        .registry()
        .list_all()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect()
}

fn registered_tools() -> Vec<Tool> {
    tools_at(Config::default().base_url, 1024 * 1024)
        .registry()
        .list_all()
}

#[test]
fn every_listed_tool_schema_is_closed() {
    for tool in registered_tools() {
        let mut v = Value::Object((*tool.input_schema).clone());
        let advertised = v.clone();
        close_object_schemas(&mut v);
        assert_eq!(v, advertised, "{} must be closed at startup", tool.name);
        assert_eq!(
            v["additionalProperties"],
            Value::Bool(false),
            "tool {} root schema must be closed",
            tool.name
        );
        // Every advertised tool's root schema must declare `required`
        // explicitly (either `[]` for all-optional/no-arg tools or a
        // populated array), so deterministic scanners don't flag a missing
        // `required` key.
        let required = v
            .get("required")
            .unwrap_or_else(|| panic!("tool {} root schema must declare `required`", tool.name));
        assert!(
            required.is_array(),
            "tool {} root `required` must be an array, got {required}",
            tool.name
        );
    }
}

#[test]
fn every_listed_tool_omits_output_schema_for_plain_text_results() {
    for tool in registered_tools() {
        assert!(
            tool.output_schema.is_none(),
            "tool {} must omit output_schema when returning plain-text CallToolResult",
            tool.name
        );
    }
}

#[test]
fn closed_input_choices_match_the_core_inputs() {
    fn choices<T: JsonSchema + DeserializeOwned>() -> Value {
        let schema = json!(schemars::schema_for!(T));
        let values = schema.get("enum").cloned().unwrap_or_else(|| {
            Value::Array(
                schema["oneOf"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|variant| variant["const"].clone())
                    .collect(),
            )
        });
        for value in values.as_array().unwrap() {
            serde_json::from_value::<T>(value.clone()).unwrap();
        }
        values
    }

    let mut checked = 0;
    for tool in registered_tools() {
        for (argument, property) in tool.input_schema["properties"].as_object().unwrap() {
            let choice = property.get("items").unwrap_or(property);
            let choice = choice.pointer("/anyOf/0").unwrap_or(choice);
            let choices_schema =
                choice
                    .get("$ref")
                    .and_then(Value::as_str)
                    .map_or(choice, |reference| {
                        &tool.input_schema["$defs"][reference.strip_prefix("#/$defs/").unwrap()]
                    });
            let expected = match argument.as_str() {
                "priority" | "priorities" => choices::<input::Priority>(),
                "post_processing_level" => choices::<input::PostProcessingLevel>(),
                "statuses" => choices::<input::HistoryJobStatus>(),
                "only" => choices::<input::HistorySelection>(),
                "key" => choices::<QueueSortKey>(),
                "to" => choices::<input::FileEnd>(),
                "section" => choices::<Section>(),
                _ => {
                    assert!(
                        choices_schema.get("enum").is_none()
                            && choices_schema.get("oneOf").is_none(),
                        "unmapped closed argument {} {argument}",
                        tool.name
                    );
                    continue;
                }
            };
            assert_eq!(choices_schema["enum"], expected, "{} {argument}", tool.name);
            checked += 1;
        }
    }
    assert_eq!(checked, 15, "one check per closed tool argument");
}

const INSTANCE_ADMINISTRATION: &str = concat!(
    "Instance administration. A regenerated API key would land in the model's context ",
    "and break connected automation clients at once; a model could clear warnings the user has not read",
);

// Core calls intentionally not offered as MCP tools.
const NOT_OFFERED: &[(Call, &str)] = &[
    (Call::QueueSetOnFinishAction, INSTANCE_ADMINISTRATION),
    (Call::QueueClearOnFinishAction, INSTANCE_ADMINISTRATION),
    (Call::InstanceShutDown, INSTANCE_ADMINISTRATION),
    (Call::InstanceRestart, INSTANCE_ADMINISTRATION),
    (Call::InstanceRestartAndRepairQueue, INSTANCE_ADMINISTRATION),
    (Call::InstanceClearWarnings, INSTANCE_ADMINISTRATION),
    (Call::InstanceResetQuota, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigSet, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigResetToDefault, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigSaveServer, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigSaveCategory, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigSaveRssFeed, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigSaveSorter, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigDeleteServer, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigDeleteCategory, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigDeleteRssFeed, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigDeleteSorter, INSTANCE_ADMINISTRATION),
    (
        Call::InstanceConfigRegenerateApiKey,
        INSTANCE_ADMINISTRATION,
    ),
    (
        Call::InstanceConfigRegenerateNzbKey,
        INSTANCE_ADMINISTRATION,
    ),
    (
        Call::InstanceConfigRegenerateCertificates,
        INSTANCE_ADMINISTRATION,
    ),
    (Call::InstanceConfigCreateBackup, INSTANCE_ADMINISTRATION),
    (Call::InstanceConfigDeleteLogs, INSTANCE_ADMINISTRATION),
    (
        Call::InstanceTestPerformance,
        "Cost: it writes up to 480 MiB to each of two folders and downloads up to 500 MiB",
    ),
    (
        Call::InstanceLog,
        "Size and exposure: a whole log file with a copy of the instance config",
    ),
    (Call::ServersTest, "It needs a server password as input"),
    (Call::ServersDisconnect, "Troubleshooting only"),
    (
        Call::InstanceTranslate,
        "It translates UI text for a program",
    ),
    (
        Call::HistoryListIfChanged,
        "It needs a change counter carried between calls",
    ),
];

#[test]
fn every_core_call_has_exactly_one_placement() {
    let mut placements = HashSet::new();
    for &(call, reason) in NOT_OFFERED {
        assert!(!reason.is_empty(), "missing reason for excluding {call:?}");
    }
    for call in super::all_tools()
        .entries()
        .map(|entry| entry.call)
        .chain(NOT_OFFERED.iter().map(|&(call, _)| call))
    {
        assert!(placements.insert(call), "duplicate placement for {call:?}");
    }
    for &call in Call::ALL {
        assert!(placements.contains(&call), "missing placement for {call:?}");
    }
}

#[test]
fn tool_annotations_are_complete() {
    let tools = tools_at(Config::default().base_url, 1024);
    let names: Vec<_> = tools
        .registry()
        .list_all()
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    assert!(names.is_sorted());
    for entry in tools.registry().entries() {
        let call = entry.call;
        let tool = tools.get_tool(&entry.attr.name).unwrap();
        assert!(tool.name.starts_with("sabnzbd_") && tool.name.len() < 64);
        assert!(
            tool.name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        );
        assert!(tool.title.as_deref().is_some_and(|t| !t.is_empty()));
        assert_eq!(entry.confirms, call.is_dangerous());
        let hints = tool.annotations.unwrap();
        assert!(hints.title.is_none());
        assert_eq!(hints.read_only_hint, Some(call.is_read()));
        assert_eq!(hints.destructive_hint, Some(call.is_dangerous()));
        let non_idempotent = matches!(
            call,
            Call::QueueAddUrl
                | Call::QueueAddUpload
                | Call::QueueAddPath
                | Call::QueueStop
                | Call::QueueMoveFiles
                | Call::HistoryRetry
                | Call::HistoryRetryAll
                | Call::HistoryAbortPostProcessing
                | Call::InstanceReadRssFeeds
                | Call::InstanceScanWatchedFolder
                | Call::OrphanedJobsRetry
                | Call::OrphanedJobsRetryAll
        );
        assert_eq!(hints.idempotent_hint, Some(!non_idempotent));
        let open_world = matches!(
            call,
            Call::QueueAddUrl | Call::InstanceStatus | Call::InstanceReadRssFeeds
        );
        assert_eq!(hints.open_world_hint, Some(open_world));
    }
}

/// Pins the advertised protocol version. `ProtocolVersion::LATEST` follows
/// the SDK and may move past what this server implements, so this server
/// names its version explicitly.
#[test]
fn advertises_current_protocol_version() {
    let tools = tools_at(Config::default().base_url, 1024 * 1024);
    assert_eq!(
        tools.get_info().protocol_version,
        ProtocolVersion::V_2026_07_28
    );
}

/// The server must identify itself, not the SDK. `Implementation::default()`
/// and `from_build_env()` both expand `env!` inside rmcp, so they report
/// `"rmcp"` at rmcp's version.
#[test]
fn identifies_itself_rather_than_the_sdk() {
    let tools = tools_at(Config::default().base_url, 1024 * 1024);
    let server_info = tools.get_info().server_info;

    assert_eq!(server_info.name, env!("CARGO_PKG_NAME"));
    assert_eq!(server_info.version, env!("CARGO_PKG_VERSION"));
    assert_ne!(
        server_info.name, "rmcp",
        "server_info must not report the SDK's identity"
    );
}

/// Every listed tool rejects an argument key its input schema does not
/// declare, before any request reaches the upstream, both for a client
/// that could confirm (so a confirmation prompt cannot stand in for the
/// error) and for one without elicitation. The list comes from `tools/list`,
/// so a new tool whose params accept unknown keys fails here without this
/// test being edited.
#[tokio::test]
async fn every_listed_tool_rejects_an_unknown_key_without_contacting_the_upstream() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    let listed = listed_tools(&tools).await;
    assert_eq!(listed.len(), TOOL_CASES.len());

    for tool in &listed {
        let name = tool.name.as_ref();
        let call = tools.registry().get(name).unwrap().call;
        let mut arguments = valid_arguments(call);
        arguments["unexpected_key"] = json!(true);
        for (label, req_ctx) in [
            ("default", context(&tools)),
            ("confirmable", confirmable(context(&tools))),
        ] {
            let result = complete(call_in(&tools, name, arguments.clone(), req_ctx).await);
            let text = first_text(&result);
            assert_eq!(result.is_error, Some(true), "{name} {label}: {result:?}");
            assert!(
                text.starts_with("failed to deserialize parameters: ")
                    && text.contains("unknown field `unexpected_key`"),
                "{name} {label}: {text}"
            );
        }
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn zero_argument_tool_rejects_any_key_but_accepts_empty_or_absent_arguments() {
    let (server, _) = upstream().await;
    let tools = tools_for(&server);

    let result = call_tool(&tools, "sabnzbd_get_version", json!({ "foo": 1 })).await;
    assert_eq!(
        first_text(&result),
        "failed to deserialize parameters: unknown field `foo`, there are no fields"
    );
    assert_no_requests(&server).await;

    let empty = call_tool(&tools, "sabnzbd_get_version", json!({})).await;
    let absent = complete(
        ServerHandler::call_tool(
            &tools,
            CallToolRequestParams::new("sabnzbd_get_version"),
            context(&tools),
        )
        .await,
    );
    assert_succeeded(&empty, "empty arguments");
    assert_succeeded(&absent, "absent arguments");
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn unknown_key_message_lists_the_declared_fields() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);

    for (name, arguments, expected) in [
        (
            "sabnzbd_delete_queue_jobs",
            json!({ "job_ids": [DELETED], "ID": 1 }),
            "unknown field `ID`, expected `job_ids` or `delete_files`",
        ),
        (
            "sabnzbd_list_queue",
            json!({ "pageSize": 500 }),
            "unknown field `pageSize`, expected one of `search`, `categories`, `priorities`, `job_ids`, `start`, `limit`",
        ),
    ] {
        let result = call_tool(&tools, name, arguments).await;
        assert_eq!(
            first_text(&result),
            format!("failed to deserialize parameters: {expected}"),
            "{name}"
        );
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn core_failures_preserve_the_chain_and_uncertainty() {
    for (file, status, mime, expected) in [
        (
            "10-gates/35-extra-path-segment.html",
            404,
            "text/html",
            "unexpected http status 404",
        ),
        (
            "10-gates/21-mode-twice-in-query.html",
            500,
            "text/html",
            "unexpected http status 500. The instance may have acted, and a listing shows whether it did.",
        ),
        (
            "10-gates/03-auth-key-api.json",
            200,
            "application/json",
            "could not decode version reply: missing field version. The instance may have acted, and a listing shows whether it did.",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_raw(sabnzbd_test_support::capture(file).unwrap(), mime),
            )
            .expect(1)
            .mount(&server)
            .await;
        let message = call_error(&tools_for(&server), "sabnzbd_get_version", json!({})).await;
        assert_eq!(message, expected);
    }
}

/// The first round of a confirmable destructive call: its `requestState`,
/// with nothing sent upstream.
async fn first_round(tools: &AppTools, server: &MockServer, arguments: &Value) -> String {
    let response = call_in(
        tools,
        "sabnzbd_delete_queue_jobs",
        arguments.clone(),
        confirmable(context(tools)),
    )
    .await
    .expect("first round succeeds");
    let CallToolResponse::InputRequired(result) = response else {
        panic!("expected an input-required response, got {response:?}");
    };
    let input_requests = result.input_requests.as_ref().expect("input requests");
    assert!(input_requests.contains_key("confirm"), "{input_requests:?}");
    assert_no_requests(server).await;
    result
        .request_state
        .expect("input-required result contains requestState")
}

/// The retry of a confirmation round with `state`, `arguments` and the
/// elicitation `response`.
async fn retry(
    tools: &AppTools,
    arguments: Value,
    state: String,
    response: Value,
) -> Result<CallToolResponse, McpError> {
    ServerHandler::call_tool(
        tools,
        CallToolRequestParams::new("sabnzbd_delete_queue_jobs")
            .with_arguments(call_arguments(arguments))
            .with_request_state(state)
            .with_input_responses(BTreeMap::from([("confirm".to_string(), response)])),
        confirmable(context(tools)),
    )
    .await
}

/// Every dangerous tool prompts capable clients and refuses incapable ones
/// without reaching upstream; every non-dangerous tool runs directly.
#[tokio::test]
async fn dangerous_tools_require_confirmation_and_non_dangerous_tools_run_directly() {
    let (server, _) = upstream().await;
    let tools = tools_for(&server);
    let mut non_dangerous = 0;

    for entry in tools.registry().entries() {
        let name = entry.attr.name.as_ref();
        let args = valid_arguments(entry.call);
        if entry.call.is_dangerous() {
            let prompt = call_in(&tools, name, args.clone(), confirmable(context(&tools)))
                .await
                .unwrap_or_else(|error| panic!("{name}: expected confirmation prompt: {error:?}"));
            let CallToolResponse::InputRequired(result) = prompt else {
                panic!("{name}: expected input-required response, got {prompt:?}");
            };
            assert!(
                result
                    .input_requests
                    .as_ref()
                    .is_some_and(|requests| requests.contains_key("confirm")),
                "{name}: missing confirm input request"
            );
            assert!(
                result.request_state.is_some(),
                "{name}: missing sealed request_state"
            );

            let required_tools = tools
                .clone()
                .with_confirm_destructive(ConfirmDestructive::Require);
            let required = call_error(&required_tools, name, args).await;
            assert!(
                required.starts_with("confirmation_required:"),
                "{name}: {required}"
            );
        } else {
            let result = complete(call_in(&tools, name, args, confirmable(context(&tools))).await);
            assert_succeeded(&result, name);
            non_dangerous += 1;
        }
    }
    assert_eq!(request_count(&server).await, non_dangerous);
}

#[tokio::test]
async fn confirmed_destructive_tool_executes_upstream_once() {
    let (server, _) = upstream().await;
    let tools = tools_for(&server);
    let arguments = json!({ "job_ids": [DELETED, MISSING] });

    let state = first_round(&tools, &server, &arguments).await;
    let result = complete(
        retry(
            &tools,
            arguments,
            state,
            json!({ "action": "accept", "content": { "confirm": true } }),
        )
        .await,
    );

    assert_succeeded(&result, "confirmed retry");
    assert_eq!(
        structured(result),
        json!({ "deleted_job_count": 1, "deleted_job_ids": [DELETED], "not_found_job_count": 1, "not_found_job_ids": [MISSING] })
    );
    assert_eq!(request_count(&server).await, 1);
}

/// An accepted confirmation is spent: replaying it, even through another
/// handle on the same handler, is refused and the upstream sees exactly
/// one deletion request.
#[tokio::test]
async fn replayed_confirmation_runs_the_tool_once() {
    let (server, _) = upstream().await;
    let tools = tools_for(&server);
    let arguments = json!({ "job_ids": [DELETED, MISSING] });
    let accept = json!({ "action": "accept", "content": { "confirm": true } });

    let state = first_round(&tools, &server, &arguments).await;
    let first = complete(retry(&tools, arguments.clone(), state.clone(), accept.clone()).await);
    assert_succeeded(&first, "first confirmed retry");
    for handle in [
        tools.clone(),
        tools
            .clone()
            .with_confirm_destructive(ConfirmDestructive::Require),
    ] {
        let replay = retry(&handle, arguments.clone(), state.clone(), accept.clone())
            .await
            .expect_err("a replayed confirmation is a protocol error");
        assert_eq!(
            replay.message,
            "confirmation already used; call the tool again"
        );
    }

    assert_eq!(request_count(&server).await, 1);
}

/// The params are decoded before the prompt, so a mistyped argument fails
/// as rmcp would fail it, without asking the user or calling upstream.
#[tokio::test]
async fn mistyped_params_fail_before_the_confirmation_prompt() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);

    for arguments in [json!({ "job_ids": "x" }), json!({})] {
        let response = call_in(
            &tools,
            "sabnzbd_delete_queue_jobs",
            arguments.clone(),
            confirmable(context(&tools)),
        )
        .await
        .expect("tools/call is answered");
        let CallToolResponse::Complete(result) = response else {
            panic!("{arguments}: expected a tool error, not {response:?}");
        };
        assert_eq!(result.is_error, Some(true), "{arguments}: {result:?}");
        assert!(
            first_text(&result).starts_with("failed to deserialize parameters: "),
            "{arguments}: {result:?}"
        );
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn declined_cancelled_or_unconfirmed_retries_are_refused_without_contacting_the_upstream() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    let arguments = json!({ "job_ids": [DELETED, MISSING] });

    for (response, reason) in [
        (
            json!({ "action": "decline" }),
            "client returned the decline action",
        ),
        (
            json!({ "action": "cancel" }),
            "client returned the cancel action",
        ),
        (
            json!({ "action": "accept", "content": { "confirm": false } }),
            "accept response did not confirm the operation",
        ),
    ] {
        let state = first_round(&tools, &server, &arguments).await;
        let result = complete(retry(&tools, arguments.clone(), state, response).await);
        assert_eq!(result.is_error, Some(true), "{result:?}");
        assert_eq!(
            first_text(&result),
            format!("confirmation_declined: {reason}")
        );
    }
    assert_no_requests(&server).await;
}

#[tokio::test]
async fn retry_with_changed_arguments_or_stale_state_is_refused() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    let accept = json!({ "action": "accept", "content": { "confirm": true } });

    let state = first_round(&tools, &server, &json!({ "job_ids": [DELETED, MISSING] })).await;
    let changed = retry(
        &tools,
        json!({ "job_ids": [MISSING] }),
        state.clone(),
        accept.clone(),
    )
    .await
    .expect_err("changed arguments are a protocol error");
    assert_eq!(
        changed.message,
        "arguments changed between confirmation rounds"
    );

    let stale = retry(
        &tools,
        json!({ "job_ids": [DELETED, MISSING] }),
        format!("{state}x"),
        accept,
    )
    .await
    .expect_err("tampered state is a protocol error");
    assert_eq!(
        stale.message,
        "stale or invalid confirmation state; call the tool again"
    );
    assert_no_requests(&server).await;
}

/// A client with no usable form runs a dangerous tool unasked, unless the policy is `require`.
#[tokio::test]
async fn policy_decides_for_clients_that_cannot_be_asked() {
    let (server, _) = upstream().await;
    let url_only = {
        let mut ctx = confirmable(context(&tools_for(&server)));
        let mut capabilities = ClientCapabilities::default();
        capabilities.elicitation =
            Some(ElicitationCapability::new().with_url(UrlElicitationCapability::new()));
        ctx.meta.set_client_capabilities(capabilities);
        ctx
    };
    let tools = tools_for(&server);
    let no_elicitation = {
        let mut ctx = context(&tools);
        ctx.meta.set_protocol_version(ProtocolVersion::V_2026_07_28);
        ctx.meta
            .set_client_capabilities(ClientCapabilities::default());
        ctx
    };
    let legacy = {
        let mut ctx = confirmable(context(&tools));
        ctx.meta.set_protocol_version(ProtocolVersion::V_2025_03_26);
        ctx
    };

    let require = tools
        .clone()
        .with_confirm_destructive(ConfirmDestructive::Require);
    for (label, case_tools, req_ctx, should_refuse) in [
        (
            "require + url-only elicitation",
            require.clone(),
            url_only,
            true,
        ),
        (
            "require + no elicitation",
            require.clone(),
            no_elicitation,
            true,
        ),
        ("require + 2025-03-26", require, legacy, true),
        (
            "auto + no elicitation runs directly",
            tools.clone(),
            context(&tools),
            false,
        ),
        (
            "confirm_destructive = off",
            tools
                .clone()
                .with_confirm_destructive(ConfirmDestructive::Off),
            confirmable(context(&tools)),
            false,
        ),
    ] {
        let result = complete(
            call_in(
                &case_tools,
                "sabnzbd_delete_queue_jobs",
                json!({ "job_ids": [DELETED, MISSING] }),
                req_ctx,
            )
            .await,
        );
        if should_refuse {
            assert_eq!(result.is_error, Some(true), "{label}");
            assert!(first_text(&result).starts_with("confirmation_required:"));
            assert!(first_text(&result).contains("confirm_destructive"));
        } else {
            assert_succeeded(&result, label);
        }
    }
    assert_eq!(request_count(&server).await, 2);
}

/// A call from a 2025-11-25 client that can show a form: its connection, context and client end.
fn legacy_call(
    tools: &AppTools,
) -> (
    rmcp::service::RunningService<RoleServer, AppTools>,
    RequestContext<RoleServer>,
    tokio::io::DuplexStream,
) {
    let (transport, client) = tokio::io::duplex(4096);
    let service =
        rmcp::service::serve_directly::<RoleServer, _, _, _, _>(tools.clone(), transport, None);
    let mut ctx = confirmable(RequestContext::new(
        rmcp::model::NumberOrString::Number(1),
        service.peer().clone(),
    ));
    ctx.meta.set_protocol_version(ProtocolVersion::V_2025_11_25);
    (service, ctx, client)
}

#[tokio::test(start_paused = true)]
async fn unanswered_legacy_elicitation_is_declined_after_five_minutes() {
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt as _, BufReader};

    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    let (_service, ctx, client) = legacy_call(&tools);
    let name = "sabnzbd_delete_queue_jobs";
    let pending = call_in(&tools, name, valid_arguments(Call::QueueDelete), ctx);
    tokio::pin!(pending);

    let mut lines = BufReader::new(client).lines();
    tokio::select! {
        result = &mut pending => panic!("call completed before elicitation: {result:?}"),
        line = lines.next_line() => {
            let message: Value = serde_json::from_str(&line.unwrap().unwrap()).unwrap();
            assert_eq!(message["method"], "elicitation/create");
        }
    }
    tokio::time::advance(Duration::from_secs(299)).await;
    tokio::select! {
        biased;
        result = &mut pending => panic!("call completed early: {result:?}"),
        () = tokio::task::yield_now() => {}
    }
    tokio::time::advance(Duration::from_secs(1)).await;
    let result = complete(
        tokio::time::timeout(Duration::from_millis(1), pending)
            .await
            .unwrap(),
    );
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        first_text(&result),
        "confirmation_declined: confirmation timed out"
    );
    assert_no_requests(&server).await;
}

/// The messages to a client have no fixed order, so the withdrawal of a form could overtake it.
#[tokio::test]
async fn a_call_cancelled_before_the_question_sends_no_form() {
    use tokio::io::AsyncReadExt as _;

    let server = untouched_upstream().await;
    let tools = tools_for(&server);
    let (service, ctx, mut client) = legacy_call(&tools);
    ctx.ct.cancel();
    let name = "sabnzbd_delete_queue_jobs";
    let result = complete(call_in(&tools, name, valid_arguments(Call::QueueDelete), ctx).await);
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        first_text(&result),
        "confirmation_declined: the call was cancelled"
    );
    service.cancel().await.unwrap();
    let mut sent = String::new();
    client.read_to_string(&mut sent).await.unwrap();
    assert_eq!(sent, "");
    assert_no_requests(&server).await;
}

#[test]
fn with_confirm_destructive_leaves_the_original_handle_untouched() {
    let tools = tools_at(Config::default().base_url, 1024);
    let shared = tools.clone();
    let off = shared
        .clone()
        .with_confirm_destructive(ConfirmDestructive::Off);
    assert_eq!(tools.confirm_destructive, ConfirmDestructive::Auto);
    assert_eq!(shared.confirm_destructive, ConfirmDestructive::Auto);
    assert_eq!(off.confirm_destructive, ConfirmDestructive::Off);
    assert!(tools.shares_state_with(&shared));
    assert!(!tools.shares_state_with(&off));
}

#[tokio::test]
async fn list_and_get_tool_share_the_schemas_closed_at_construction() {
    let server = untouched_upstream().await;
    let tools = tools_for(&server);

    let listed = listed_tools(&tools).await;
    assert_eq!(listed, tools.registry().list_all());
    for tool in &listed {
        let fetched = ServerHandler::get_tool(&tools, &tool.name)
            .unwrap_or_else(|| panic!("{} is fetchable", tool.name));
        assert_eq!(*tool, fetched);
        assert!(Arc::ptr_eq(&tool.input_schema, &fetched.input_schema));
        assert!(tool.output_schema.is_none());
        assert!(fetched.output_schema.is_none());
        assert_eq!(
            tool.input_schema.get("additionalProperties"),
            Some(&Value::Bool(false)),
            "{}",
            tool.name
        );
    }
}

#[tokio::test]
async fn instance_and_orphaned_job_catalogue_in_read_only_mode() {
    let tools = tools_in_mode(
        Config::default().base_url,
        Credential::api_key("key"),
        &McpConfig {
            read_only: true,
            ..McpConfig::default()
        },
    );
    let listed = listed_tools(&tools).await;
    let names: Vec<_> = listed.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(
        names,
        [
            "sabnzbd_check_credential",
            "sabnzbd_get_instance_config",
            "sabnzbd_get_instance_status",
            "sabnzbd_get_server_statistics",
            "sabnzbd_get_version",
            "sabnzbd_list_categories",
            "sabnzbd_list_history",
            "sabnzbd_list_job_files",
            "sabnzbd_list_queue",
            "sabnzbd_list_scripts",
            "sabnzbd_list_warnings",
        ]
    );
}

fn assert_counted_id_lists(body: &Value, tool: &str) {
    if let Some(object) = body.as_object() {
        for (name, field) in object {
            if let Some(prefix) = name.strip_suffix("_ids") {
                let count = format!("{prefix}_count");
                let ids = field.as_array().unwrap_or_else(|| panic!("{tool}.{name}"));
                assert!(ids.len() <= 100, "{tool}.{name}");
                assert!(
                    object.get(&count).is_some_and(Value::is_u64),
                    "{tool}.{count}"
                );
            }
        }
    }
}

#[test]
fn narrowing_arguments_are_advertised_input_properties() {
    let tools = tools_at(Config::default().base_url, 1);
    for entry in tools.registry().entries() {
        let Some(narrowing) = entry.narrowing else {
            continue;
        };
        let properties = entry
            .attr
            .input_schema
            .get("properties")
            .and_then(Value::as_object);
        for argument in narrowing.arguments() {
            assert!(
                properties.is_some_and(|fields| fields.contains_key(argument)),
                "{}: narrowing argument {argument:?} is absent from the input schema",
                entry.attr.name
            );
        }
    }
}

// Written out by hand because clients see this text.
fn expected_overflow_guidance() -> HashMap<Call, &'static str> {
    const NO_NARROWING: &str =
        "This tool has no narrowing arguments. The operator can raise max_response_bytes.";
    HashMap::from([
        (
            Call::QueueList,
            "Narrow the result with limit, start, and the filters search, categories, priorities, job_ids.",
        ),
        (
            Call::HistoryList,
            "Narrow the result with limit, start, include_stage_log, and the filters search, categories, statuses, failed_only, job_ids.",
        ),
        (Call::QueueFiles, "Narrow the result with limit and start."),
        (
            Call::InstanceConfigGet,
            "Narrow the result with section and name.",
        ),
        (Call::ServersStatistics, "Narrow the result with days."),
        (Call::Version, NO_NARROWING),
        (Call::CheckCredential, NO_NARROWING),
        (Call::InstanceStatus, NO_NARROWING),
        (Call::InstanceWarnings, NO_NARROWING),
        (Call::InstanceCategories, NO_NARROWING),
        (Call::InstanceScripts, NO_NARROWING),
    ])
}

#[tokio::test]
async fn budget_errors_give_each_reads_narrowing_and_writes_keep_their_counted_ids() {
    let (server, _) = upstream().await;
    let tools = tools_at(server.uri(), 1).with_confirm_destructive(ConfirmDestructive::Off);
    let mut expected = expected_overflow_guidance();
    for entry in tools.registry().entries() {
        let name = entry.attr.name.as_ref();
        let result = call_tool(&tools, name, valid_arguments(entry.call)).await;
        if entry.call.is_read() {
            let guidance = expected
                .remove(&entry.call)
                .unwrap_or_else(|| panic!("missing overflow guidance for {name}"));
            let text = error_text(&result);
            assert!(text.starts_with("response_too_large: "), "{name}: {text}");
            assert!(
                text.ends_with(&format!("budget is 1 bytes. {guidance}")),
                "{name}: {text}"
            );
        } else {
            assert_succeeded(&result, name);
            assert!(first_text(&result).len() > 1, "{name}");
            assert_counted_id_lists(&structured(result), name);
        }
    }
    assert!(
        expected.is_empty(),
        "unused overflow guidance: {expected:?}"
    );
}

#[tokio::test]
async fn capture_results_match_the_compact_text_and_snapshots() {
    let (server, bodies) = upstream().await;
    let tools = tools_for(&server).with_confirm_destructive(ConfirmDestructive::Off);
    for (index, entry) in tools.registry().entries().enumerate() {
        let name = entry.attr.name.as_ref();
        let result = call_tool(&tools, name, valid_arguments(entry.call)).await;
        let requests = server
            .received_requests()
            .await
            .expect("request recording is on");
        assert_eq!(
            requests.len(),
            index + 1,
            "{name}: expected one upstream request"
        );
        let request = requests.last().expect("one request was just recorded");
        assert_eq!(request.method.as_str(), "POST", "{name}: upstream method");
        assert_eq!(request.url.path(), "/api", "{name}: upstream path");
        assert!(
            bodies[&entry.call].matches(request),
            "{name}: request differs from core"
        );
        assert_succeeded(&result, name);
        let text = first_text(&result).to_owned();
        let body = structured(result);
        assert!(body.is_object());
        assert_eq!(
            text.len(),
            body.to_string().len(),
            "{name}: text is not compact JSON"
        );
        insta::assert_json_snapshot!(name, body);
    }
}

// CLI snapshots are produced by the actual commands with --output json.
// The third column lists MCP-only summary fields.
const CLI_RESULTS: &[(Call, &str, &[&str])] = &[
    (Call::Version, "version", &[]),
    (Call::CheckCredential, "api_key", &[]),
    (Call::QueueList, "queue_list", &[]),
    (Call::QueueFiles, "queue_files", &["total"]),
    (Call::QueueAddUrl, "add", &["job_count"]),
    (Call::QueueAddPath, "add_instance_path", &["job_count"]),
    (Call::QueueAddUpload, "add_upload", &["job_count"]),
    (Call::QueuePause, "queue_pause", &[]),
    (Call::QueueResume, "queue_resume", &[]),
    (Call::QueuePauseFor, "queue_pause_for", &[]),
    (Call::QueueSetSpeedLimit, "queue_set_speed_limit", &[]),
    (
        Call::QueueSetSpeedLimitPercent,
        "queue_set_speed_limit_percent",
        &[],
    ),
    (Call::QueueClearSpeedLimit, "queue_clear_speed_limit", &[]),
    (Call::QueueSort, "queue_sort", &[]),
    (Call::QueuePauseJobs, "queue_pause_jobs", &[]),
    (Call::QueueResumeJobs, "queue_resume_jobs", &[]),
    (Call::QueueSetPriority, "queue_set_priority", &[]),
    (Call::QueueStop, "queue_stop", &[]),
    (Call::QueueMoveJob, "queue_move_job", &[]),
    (Call::QueueRename, "queue_rename", &[]),
    (Call::QueueSetCategory, "queue_set_category", &[]),
    (Call::QueueSetScript, "queue_set_script", &[]),
    (
        Call::QueueSetPostProcessingLevel,
        "queue_set_post_processing_level",
        &[],
    ),
    (Call::QueueMoveFiles, "queue_move_files", &[]),
    (
        Call::QueueDelete,
        "queue_delete",
        &["deleted_job_count", "not_found_job_count"],
    ),
    (
        Call::QueueDeleteAll,
        "queue_delete_all",
        &["deleted_job_count"],
    ),
    (
        Call::QueueDeleteFiles,
        "queue_delete_files",
        &["deleted_job_file_count", "not_found_job_file_count"],
    ),
    (Call::HistoryList, "history_list", &[]),
    (Call::HistoryRetry, "history_retry", &[]),
    (Call::HistoryRetryAll, "history_retry_all", &["job_count"]),
    (
        Call::HistoryAbortPostProcessing,
        "history_abort_post_processing",
        &[],
    ),
    (Call::HistoryDelete, "history_delete", &[]),
    (Call::HistoryDeleteAll, "history_delete_all", &[]),
    (Call::HistoryArchive, "history_archive", &[]),
    (Call::HistoryArchiveAll, "history_archive_all", &[]),
    (Call::HistoryMarkCompleted, "history_mark_completed", &[]),
    (Call::InstanceStatus, "instance_status", &[]),
    (Call::InstanceWarnings, "instance_warnings", &[]),
    (Call::InstanceCategories, "instance_categories", &[]),
    (Call::InstanceScripts, "instance_scripts", &[]),
    (
        Call::InstancePausePostProcessing,
        "instance_pause_post_processing",
        &[],
    ),
    (
        Call::InstanceResumePostProcessing,
        "instance_resume_post_processing",
        &[],
    ),
    (Call::InstanceReadRssFeeds, "instance_read_rss_feeds", &[]),
    (
        Call::InstanceScanWatchedFolder,
        "instance_scan_watched_folder",
        &[],
    ),
    (Call::ServersStatistics, "servers_statistics", &[]),
    (Call::ServersUnblock, "servers_unblock", &[]),
    (Call::OrphanedJobsRetry, "orphaned_jobs_retry", &[]),
    (Call::OrphanedJobsRetryAll, "orphaned_jobs_retry_all", &[]),
    (Call::OrphanedJobsDelete, "orphaned_jobs_delete", &[]),
    (Call::OrphanedJobsDeleteAll, "orphaned_jobs_delete_all", &[]),
    (Call::InstanceConfigGet, "instance_config_get_whole", &[]),
];

fn cli_result(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../sabnzbd-cli/tests/snapshots")
        .join(format!("cli__{name}_json.snap"));
    let snapshot =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(snapshot.split_once("\n---\n").unwrap().1).unwrap()
}

fn result_keys(value: &Value, prefix: &str, keys: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields {
                let path = format!("{prefix}/{key}");
                keys.insert(path.clone());
                result_keys(field, &path, keys);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                result_keys(item, &format!("{prefix}[{index}]"), keys);
            }
        }
        Value::Number(_) | Value::String(_) | Value::Bool(_) | Value::Null => {}
    }
}

#[tokio::test]
async fn every_shared_call_has_the_same_result_keys_as_cli_json() {
    let server = MockServer::start().await;
    let tools =
        tools_at(server.uri(), usize::MAX).with_confirm_destructive(ConfirmDestructive::Off);
    for entry in tools.registry().entries() {
        let name = entry.attr.name.as_ref();
        let mut args = valid_arguments(entry.call);
        // Compare like selections. Default MCP results omit dashboard, jobs[].stage_log,
        // daily_bytes, articles_tried and articles_failed to stay within the response budget.
        let reply = match name {
            "sabnzbd_get_instance_status" => {
                args = json!({"include_dashboard": true});
                "00-fresh/05-status.json"
            }
            "sabnzbd_list_history" => {
                args = json!({"include_stage_log": true});
                tool_case(entry.call).reply
            }
            "sabnzbd_get_server_statistics" => {
                args = json!({"days": u32::MAX});
                tool_case(entry.call).reply
            }
            "sabnzbd_list_job_files" => {
                args.as_object_mut().unwrap().remove("start");
                args.as_object_mut().unwrap().remove("limit");
                tool_case(entry.call).reply
            }
            "sabnzbd_get_instance_config" => {
                args = json!({});
                "60-config/32-get-config-after-creates.json"
            }
            "sabnzbd_list_queue" => "35-files/02-queue-partway.json",
            "sabnzbd_add_nzb_upload" => "30-queue/07-addfile-nzb-key.json",
            _ => tool_case(entry.call).reply,
        };
        let _reply = Mock::given(method("POST"))
            .respond_with(json_reply(reply).unwrap())
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let result = call_tool(&tools, name, args).await;
        assert_succeeded(&result, name);
        let mut mcp = structured(result);
        // The MCP paging total and the counts accompanying capped ID lists are
        // the only extra keys. Require each one before comparing the remainder.
        let &(_, snapshot, extra) = CLI_RESULTS
            .iter()
            .find(|(call, _, _)| *call == entry.call)
            .unwrap_or_else(|| panic!("no CLI result for registered tool {name}"));
        let fields = mcp
            .as_object_mut()
            .expect("MCP structured result is an object");
        for key in extra {
            assert!(
                fields.remove(*key).is_some_and(|count| count.is_u64()),
                "{name}: {key}"
            );
        }
        let cli = cli_result(snapshot);
        assert!(cli.is_object(), "{name}: CLI JSON must be an object");
        let mut actual = BTreeSet::new();
        let mut expected = BTreeSet::new();
        result_keys(&mcp, "", &mut actual);
        result_keys(&cli, "", &mut expected);
        assert_eq!(actual, expected, "{name}");
    }
}

/// The prefix every tool name carries.
const TOOL_PREFIX: &str = "sabnzbd_";

fn registered_tool_names() -> BTreeSet<String> {
    all_tool_names(&tools_at(Config::default().base_url, 1024))
        .into_iter()
        .collect()
}

/// Every word in `text` that starts with [`TOOL_PREFIX`], where a word is
/// a maximal run of `[a-z0-9_]`. The bare prefix, as prose naming it,
/// is not a tool name.
fn mentioned_words(text: &str) -> Vec<&str> {
    text.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .filter(|word| word.starts_with(TOOL_PREFIX) && *word != TOOL_PREFIX)
        .collect()
}

/// Asserts that `text` names every registered tool exactly once and
/// nothing else that looks like a tool name.
fn assert_names_every_tool_once(document: &str, text: &str) {
    let mentioned = mentioned_words(text);
    let registered = registered_tool_names();
    for name in &registered {
        let count = mentioned.iter().filter(|word| **word == name).count();
        assert_eq!(count, 1, "{document} must name {name} exactly once");
    }
    let unknown: Vec<&&str> = mentioned
        .iter()
        .filter(|word| !registered.contains(**word))
        .collect();
    assert!(
        unknown.is_empty(),
        "{document} names tools that are not registered: {unknown:?}"
    );
}

#[test]
fn mentioned_words_split_on_markdown_and_punctuation() {
    assert_eq!(
        mentioned_words("`sabnzbd_a`: see **sabnzbd_b_2**, (sabnzbd_c). SABNZBD_ENV, `sabnzbd_`"),
        ["sabnzbd_a", "sabnzbd_b_2", "sabnzbd_c"]
    );
}

#[test]
fn argument_descriptions_and_tool_references_match_the_catalogue() {
    let tools = tools_at(Config::default().base_url, 1024);
    for tool in tools.registry().list_all() {
        let properties = tool
            .input_schema
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten();
        let descriptions = properties
            .map(|(_, schema)| schema["description"].as_str().unwrap())
            .chain([tool.description.as_deref().unwrap()]);
        for description in descriptions {
            assert!(!description.is_empty() && description.chars().count() < 1000);
            for name in mentioned_words(description) {
                assert!(
                    tools.registry().get(name).is_some(),
                    "{} mentions {name}",
                    tool.name
                );
            }
        }
    }
}

#[test]
fn tool_descriptions_have_one_to_four_sentences() {
    let tools = tools_at(Config::default().base_url, 1024);
    for tool in tools.registry().list_all() {
        let description = tool.description.as_deref().unwrap().trim();
        // Count punctuation at word boundaries, leaving version numbers like 5.1.3 intact.
        let sentences = description
            .split_whitespace()
            .filter(|word| word.ends_with(['.', '!', '?']))
            .count();
        assert!(
            description.ends_with(['.', '!', '?']) && (1..=4).contains(&sentences),
            "{}: {description}",
            tool.name
        );
    }
}

fn assert_terms_in_same_sentence(subject: &str, description: &str, terms: &[&str]) {
    // Sentence punctuation followed by whitespace leaves versions such as 5.1.3 intact.
    let sentences = description
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['!', '?'], ".");
    assert!(
        sentences.split(". ").any(|sentence| {
            let words: Vec<_> = sentence
                .split(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '_' | ',' | '/'))
                .map(|word| word.trim_matches(','))
                .collect();
            terms
                .iter()
                .all(|term| words.iter().any(|word| word.eq_ignore_ascii_case(term)))
        }),
        "{subject} must mention {terms:?} in one sentence: {description}"
    );
}

#[test]
fn argument_descriptions_identify_the_source_listing() {
    let tools = tools_at(Config::default().base_url, 1024);
    for tool in tools.registry().list_all() {
        for (argument, schema) in tool.input_schema["properties"].as_object().unwrap() {
            let description = schema["description"].as_str().unwrap();
            if matches!(argument.as_str(), "job_id" | "job_ids") {
                assert_job_id_source(&tool.name, argument, description);
                continue;
            }
            let add = tool.name.starts_with("sabnzbd_add_nzb_");
            let terms: &[_] = match argument.as_str() {
                "category" if add => &["category", "name", "list"],
                "categories" if tool.name == "sabnzbd_list_history" => {
                    &["category", "names", "sabnzbd_list_categories"]
                }
                "category" | "categories" => &["category", "name", "sabnzbd_list_categories"],
                "script" if add => &["script", "name", "list"],
                "script" => &["script", "name", "sabnzbd_list_scripts"],
                "file_ids" => &["ids", "job", "files", "sabnzbd_list_job_files"],
                _ => continue,
            };
            assert_terms_in_same_sentence(&format!("{}.{argument}", tool.name), description, terms);
        }
    }
}

fn assert_job_id_source(tool: &str, argument: &str, description: &str) {
    let history = tool.contains("history") || tool == "sabnzbd_abort_post_processing";
    let (kind, listing) = if history {
        ("history", "sabnzbd_list_history")
    } else {
        ("queue", "sabnzbd_list_queue")
    };
    let id = if argument == "job_id" { "id" } else { "ids" };
    assert_terms_in_same_sentence(
        &format!("{tool}.{argument}"),
        description,
        &[kind, id, listing],
    );
    assert!(
        mentioned_words(description)
            .iter()
            .all(|&name| name == listing),
        "{tool}.{argument} must name only {listing}: {description}"
    );
}

fn check_description(tools: &AppTools, name: &str, argument: Option<&str>, terms: &[&str]) {
    let tool = tools.get_tool(&format!("sabnzbd_{name}")).unwrap();
    let description = match argument {
        Some(key) => tool.input_schema["properties"][key]["description"].as_str(),
        None => tool.description.as_deref(),
    };
    assert_terms_in_same_sentence(&format!("{name} {argument:?}"), description.unwrap(), terms);
}

#[test]
fn descriptions_explain_filters_counts_and_settings() {
    let tools = tools_at(Config::default().base_url, 1024);
    let check = |name, argument, terms: &[&str]| check_description(&tools, name, argument, terms);
    for argument in [None, Some("bytes_per_second")] {
        check(
            "set_speed_limit",
            argument,
            &["SABnzbd", "M", "1,048,576", "bytes", "5", "MB/s", "5242880"],
        );
    }
    check("list_queue", None, &["search", "substring", "job", "name"]);
    check(
        "list_queue",
        None,
        &[
            "count",
            "jobs_matching_search",
            "category",
            "priority",
            "filters",
            "limit",
        ],
    );
    check("list_history", None, &["instance", "count", "job_count"]);
    check(
        "list_history",
        None,
        &["search", "asterisks", "spaces", "wildcards"],
    );
    check("list_history", None, &["failed_only", "statuses", "failed"]);
    for argument in [None, Some("server")] {
        check(
            "unblock_server",
            argument,
            &[
                "configuration",
                "name",
                "sabnzbd_get_instance_config",
                "section",
                "servers",
            ],
        );
        check(
            "unblock_server",
            argument,
            &["instance", "status", "display", "name"],
        );
    }
    check(
        "get_instance_status",
        None,
        &["instance", "status", "folders"],
    );
    check(
        "get_instance_status",
        None,
        &["sabnzbd_get_instance_config", "settings", "folders"],
    );
    check(
        "get_instance_config",
        None,
        &["sabnzbd_get_instance_status", "settings", "folders"],
    );
    check("get_instance_config", None, &["section", "everything"]);
    check("get_server_statistics", None, &["days", "figures"]);
    check(
        "get_server_statistics",
        None,
        &["window", "newest", "day", "server", "figures"],
    );
    check(
        "get_server_statistics",
        None,
        &["idle", "days", "7", "week"],
    );
}

#[test]
fn descriptions_explain_what_deletion_and_archiving_remove() {
    let tools = tools_at(Config::default().base_url, 1024);
    let check = |name, terms: &[&str]| check_description(&tools, name, None, terms);
    check(
        "delete_queue_jobs",
        &["delete_files", "downloaded", "temporary", "folder"],
    );
    for name in ["delete_history_jobs", "delete_all_history_jobs"] {
        check(
            name,
            &[
                "delete_files",
                "failed",
                "temporary",
                "completed",
                "folder",
                "files",
            ],
        );
    }
    check("delete_all_history_jobs", &["only", "history", "archive"]);
    check(
        "delete_all_history_jobs",
        &["only", "completed", "delete_files"],
    );
    for name in ["archive_history_jobs", "archive_all_history_jobs"] {
        check(name, &["archive", "disabled", "permanently"]);
        check(
            name,
            &[
                "disable_archive",
                "section",
                "misc",
                "sabnzbd_get_instance_config",
            ],
        );
    }
}

#[test]
fn instructions_fit_and_name_no_tool_in_every_mode() {
    for (read_only, key, snapshot) in [
        (false, Credential::api_key("key"), "instructions_full"),
        (true, Credential::api_key("key"), "instructions_read_only"),
        (false, Credential::nzb_key("key"), "instructions_nzb_key"),
        (
            true,
            Credential::nzb_key("key"),
            "instructions_read_only_nzb_key",
        ),
    ] {
        let tools = tools_in_mode(
            Config::default().base_url,
            key,
            &McpConfig {
                read_only,
                ..McpConfig::default()
            },
        );
        let instructions = tools.get_info().instructions.unwrap();
        insta::assert_snapshot!(snapshot, instructions);
        assert!(!instructions.contains(TOOL_PREFIX));
        assert!(instructions.chars().count() < 2000);
    }
}

#[tokio::test]
async fn restricted_catalogues_filter_declared_calls_and_hide_routes() {
    let server = untouched_upstream().await;
    let full = tools_for(&server);
    for (read_only, key) in [
        (true, Credential::api_key("key")),
        (false, Credential::nzb_key("key")),
        (true, Credential::nzb_key("key")),
    ] {
        let api_key = key.kind() == CredentialKind::ApiKey;
        let (expected, hidden): (Vec<_>, _) =
            full.advertised.tools.iter().cloned().partition(|tool| {
                let entry = full.registry().get(&tool.name).unwrap();
                let call = entry.call;
                let name = entry.attr.name.as_ref();
                let hints = tool.annotations.as_ref().unwrap();
                assert_eq!(hints.read_only_hint, Some(call.is_read()), "{name}");
                assert_eq!(hints.destructive_hint, Some(call.is_dangerous()), "{name}");
                assert_eq!(entry.confirms, call.is_dangerous(), "{name}");
                (!read_only || call.is_read()) && (api_key || call.allows_nzb_key())
            });
        let tools = tools_in_mode(
            server.uri(),
            key,
            &McpConfig {
                read_only,
                ..McpConfig::default()
            },
        );
        let listed = tools.list_tools(None, context(&tools)).await.unwrap();
        assert_eq!(listed.tools, expected);
        let unknown = call(&tools, "unknown", json!({})).await.unwrap_err();
        for tool in hidden {
            assert!(tools.get_tool(&tool.name).is_none());
            let error = call(
                &tools,
                &tool.name,
                valid_arguments(full.registry().get(&tool.name).unwrap().call),
            )
            .await
            .unwrap_err();
            assert_eq!(error, unknown);
        }
    }
    assert_no_requests(&server).await;
}

/// The crate README, whose `## Tools` section tables every tool.
const README: &str = include_str!("../../README.md");

/// The README's `## Tools` section: the body after its heading,
/// up to the next `## ` heading.
fn readme_tools_section() -> &'static str {
    let (_, rest) = README
        .split_once("\n## Tools\n")
        .expect("README has a `## Tools` section");
    rest.split_once("\n## ")
        .map_or(rest, |(section, _)| section)
}

#[test]
fn readme_tool_table_matches_the_registered_tools() {
    let section = readme_tools_section();
    assert_names_every_tool_once("README.md `## Tools`", section);

    let snapshot = include_str!("../../tests/snapshots/stdio__tool_catalogue.snap");
    let (_, json) = snapshot.split_once("\n---\n").unwrap();
    let catalogue: Value = serde_json::from_str(json).unwrap();
    let listed = catalogue["tools"].as_array().unwrap();
    let rows: Vec<_> = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect();
    let calls: BTreeMap<_, _> = super::all_tools()
        .entries()
        .map(|entry| (entry.attr.name.clone(), entry.call))
        .collect();
    assert_eq!(rows.len(), 51);
    assert_eq!(listed.len(), rows.len());
    assert_eq!(calls.len(), rows.len());
    let yes_no = |value| if value { "Yes" } else { "No" };
    for (line, tool) in rows.into_iter().zip(listed) {
        let columns: Vec<_> = line.trim_matches('|').split('|').map(str::trim).collect();
        let [name, description, read, dangerous] = columns.as_slice() else {
            panic!("expected four cells in tool row: {line}");
        };
        let name = name.trim_matches('`');
        assert!(!description.is_empty(), "missing description for {name}");
        assert_eq!(tool["name"], name);
        let call = calls[name];
        assert_eq!(tool["annotations"]["readOnlyHint"], call.is_read());
        assert_eq!(tool["annotations"]["destructiveHint"], call.is_dangerous());
        assert_eq!(*read, yes_no(call.is_read()), "README read cell for {name}");
        assert_eq!(
            *dangerous,
            yes_no(call.is_dangerous()),
            "README dangerous cell for {name}"
        );
    }
}
