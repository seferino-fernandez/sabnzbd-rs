//! The one test harness for calling MCP tools.
//!
//! Every tool test calls through [`ServerHandler::call_tool`], the path a real
//! request takes, so argument checks, destructive-tool
//! confirmation and the response budget apply exactly as they do in
//! production.

use super::AppTools;
use super::request_tests::{TOOL_CASES, ToolCase};
use crate::config::{ConfirmDestructive, McpConfig};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ClientCapabilities, JsonObject,
    NumberOrString, ProtocolVersion, Tool,
};
use rmcp::service::{RequestContext, serve_directly};
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use sabnzbd_core::{Call, Config, Credential, SabnzbdClientBuilder};
use serde_json::{Value, json};
use wiremock::matchers::{any, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A small file to upload, and its contents.
pub(crate) const NZB_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/tiny.nzb");
pub(crate) const NZB: &str = include_str!("../../tests/tiny.nzb");

/// The API key every test client sends in the form.
pub(crate) const TEST_API_KEY: &str = "test-key";

/// The [`ToolCase`] for `call`.
pub(crate) fn tool_case(call: Call) -> &'static ToolCase {
    TOOL_CASES
        .iter()
        .find(|case| case.call == call)
        .unwrap_or_else(|| panic!("no tool case for {call:?}"))
}

/// Valid JSON arguments for calling the tool bound to `call`.
pub(crate) fn valid_arguments(call: Call) -> Value {
    if call == Call::QueueAddUpload {
        return json!({"local_path": NZB_PATH});
    }
    serde_json::from_str(tool_case(call).arguments).unwrap()
}

/// An instance that gives every request the same reply.
pub(crate) async fn replying(reply: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(200).set_body_string(reply))
        .mount(&server)
        .await;
    server
}

/// Calls tool `name` once, without asking for confirmation, against an instance that gives
/// `reply`. Returns the request body and the result.
pub(crate) async fn run_tool(
    name: &str,
    arguments: Value,
    reply: &str,
) -> (String, CallToolResult) {
    let server = replying(reply).await;
    let tools = tools_for(&server).with_confirm_destructive(ConfirmDestructive::Off);
    let result = call_tool(&tools, name, arguments).await;
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1, "{name}: {result:?}");
    let body = String::from_utf8_lossy(&requests[0].body).into_owned();
    (body, result)
}

/// An upstream that fails the test if any request reaches it.
pub(crate) async fn untouched_upstream() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    server
}

/// Tools talking to the upstream mocked by `server`, with API key
/// [`TEST_API_KEY`], the default budget and confirmation on: the production
/// defaults.
pub(crate) fn tools_for(server: &MockServer) -> AppTools {
    tools_at(server.uri(), McpConfig::default().max_response_bytes)
}

/// Tools talking to the upstream at `base_url`. Building them performs no
/// I/O, so tests that never call a tool can pass any URL, such as
/// `Config::default().base_url`.
pub(crate) fn tools_at(base_url: String, max_response_bytes: usize) -> AppTools {
    tools_in_mode(
        base_url,
        Credential::api_key(TEST_API_KEY),
        &McpConfig {
            max_response_bytes,
            ..McpConfig::default()
        },
    )
}

pub(crate) fn tools_in_mode(
    base_url: String,
    credential: Credential,
    settings: &McpConfig,
) -> AppTools {
    let mut config = Config::default();
    config.base_url = base_url;
    config.credential = Some(credential);
    let client = SabnzbdClientBuilder::try_from(config)
        .unwrap()
        .build()
        .expect("test client builds");
    AppTools::new(client, settings.tool_options())
}

/// A request context for a tool call. The caller has no elicitation capability
/// unless [`confirmable`] marks it. The connection serving the peer closes on
/// return.
pub(crate) fn context(tools: &AppTools) -> RequestContext<RoleServer> {
    let (server_transport, _client_transport) = tokio::io::duplex(4096);
    let running = serve_directly::<RoleServer, _, _, _, _>(tools.clone(), server_transport, None);
    RequestContext::new(NumberOrString::Number(1), running.peer().clone())
}

/// Marks `context` as coming from a client that can answer a confirmation:
/// protocol 2026-07-28 with form elicitation.
pub(crate) fn confirmable(mut context: RequestContext<RoleServer>) -> RequestContext<RoleServer> {
    context
        .meta
        .set_protocol_version(ProtocolVersion::V_2026_07_28);
    context
        .meta
        .set_client_capabilities(ClientCapabilities::builder().enable_elicitation().build());
    context
}

/// `arguments` as the object a tool call carries.
pub(crate) fn arguments(arguments: Value) -> JsonObject {
    let Value::Object(object) = arguments else {
        panic!("tool arguments are an object");
    };
    object
}

/// Calls tool `name` with `arguments` through `context`.
pub(crate) async fn call_in(
    tools: &AppTools,
    name: &str,
    arguments: Value,
    context: RequestContext<RoleServer>,
) -> Result<CallToolResponse, McpError> {
    ServerHandler::call_tool(
        tools,
        CallToolRequestParams::new(name.to_string()).with_arguments(self::arguments(arguments)),
        context,
    )
    .await
}

/// Calls tool `name` through [`ServerHandler::call_tool`].
pub(crate) async fn call(
    tools: &AppTools,
    name: &str,
    arguments: Value,
) -> Result<CallToolResponse, McpError> {
    call_in(tools, name, arguments, context(tools)).await
}

/// Calls tool `name` and returns its result, panicking on a protocol error or a
/// response that is not complete.
pub(crate) async fn call_tool(tools: &AppTools, name: &str, arguments: Value) -> CallToolResult {
    complete(call(tools, name, arguments).await)
}

/// Calls dangerous tool `name` with a confirmable context and returns the
/// confirmation prompt message.
pub(crate) async fn confirmation_prompt(tools: &AppTools, name: &str, arguments: Value) -> String {
    let response = call_in(tools, name, arguments, confirmable(context(tools)))
        .await
        .unwrap();
    let CallToolResponse::InputRequired(result) = response else {
        panic!("expected confirmation for {name}, got {response:?}");
    };
    serde_json::to_value(result)
        .unwrap()
        .pointer("/inputRequests/confirm/params/message")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing confirmation message for {name}"))
        .to_owned()
}

/// Lists every advertised tool via [`ServerHandler::list_tools`].
pub(crate) async fn listed_tools(tools: &AppTools) -> Vec<Tool> {
    ServerHandler::list_tools(tools, None, context(tools))
        .await
        .expect("tools/list succeeds")
        .tools
}

/// The result a [`call`] completed with, panicking on a protocol error or a
/// response that is not complete.
pub(crate) fn complete(response: Result<CallToolResponse, McpError>) -> CallToolResult {
    let response = response.unwrap_or_else(|error| panic!("tools/call is answered: {error:?}"));
    if let CallToolResponse::Complete(result) = response {
        result
    } else {
        panic!("expected a complete response, got {response:?}")
    }
}

/// Asserts that `result` did not fail as a tool error.
pub(crate) fn assert_succeeded(result: &CallToolResult, label: &str) {
    assert_ne!(result.is_error, Some(true), "{label}: {result:?}");
}

/// Parses the JSON object returned in a successful plain-text tool result and
/// asserts that `structured_content` is absent.
pub(crate) fn structured(result: CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "tool call failed: {result:?}");
    assert!(
        result.structured_content.is_none(),
        "tool result must not carry structured_content: {result:?}"
    );
    let mut blocks = result.content.into_iter();
    let block = blocks.next().expect("expected one text block");
    assert!(blocks.next().is_none(), "expected exactly one text block");
    let text = block.as_text().expect("expected text content block");
    serde_json::from_str(&text.text).expect("tool text content must be valid JSON")
}

/// Asserts that `result` is a single-block tool error with no structured
/// content and returns its text.
pub(crate) fn error_text(result: &CallToolResult) -> &str {
    assert_eq!(
        result.is_error,
        Some(true),
        "expected tool error: {result:?}"
    );
    assert!(
        result.structured_content.is_none(),
        "tool error must omit structured content: {result:?}"
    );
    assert_eq!(
        result.content.len(),
        1,
        "expected one error block: {result:?}"
    );
    first_text(result)
}

/// Calls `name` and asserts that it returns a single-block tool error,
/// returning its text.
pub(crate) async fn call_error(tools: &AppTools, name: &str, arguments: Value) -> String {
    let result = call_tool(tools, name, arguments).await;
    error_text(&result).to_owned()
}

/// Calls `name` with a confirmable context and asserts that it returns a
/// single-block tool error (before prompting), returning its text.
pub(crate) async fn confirmable_error(tools: &AppTools, name: &str, arguments: Value) -> String {
    let result = complete(call_in(tools, name, arguments, confirmable(context(tools))).await);
    error_text(&result).to_owned()
}

/// The text of a result's first content block.
pub(crate) fn first_text(result: &CallToolResult) -> &str {
    result
        .content
        .first()
        .and_then(|content| content.as_text())
        .map_or("", |text| text.text.as_str())
}

/// Number of HTTP requests `server` has received so far.
pub(crate) async fn request_count(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .expect("request recording is on")
        .len()
}

/// Asserts that `server` received no request at all.
pub(crate) async fn assert_no_requests(server: &MockServer) {
    let requests = server
        .received_requests()
        .await
        .expect("request recording is on");
    assert!(
        requests.is_empty(),
        "expected no upstream request, got {requests:?}"
    );
}

/// Asserts that a multipart `body` holds these fields and [`NZB`] under `file_name`. The exact
/// body is tested in core.
pub(crate) fn assert_uploaded(body: &str, file_name: &str, fields: &[(&str, &str)]) {
    for (name, value) in fields {
        let field = format!("name=\"{name}\"\r\n\r\n{value}\r\n");
        assert!(body.contains(&field), "{field}: {body}");
    }
    let file = format!("name=\"nzbfile\"; filename=\"{file_name}\"\r\n\r\n{NZB}\r\n");
    assert!(body.contains(&file), "{file}: {body}");
}
