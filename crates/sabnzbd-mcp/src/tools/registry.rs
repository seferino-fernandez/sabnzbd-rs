//! Decode-once typed tool registry and single-pass dispatch.

use std::any::TypeId;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::config::ConfirmDestructive;
use rmcp::ErrorData as McpError;
use rmcp::RoleServer;
use rmcp::handler::server::common::schema_for_type;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, IntoContents,
    JsonObject, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use sabnzbd_core::{Call, SabnzbdClient};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::{DeserializeOwned, IntoDeserializer};
use serde_json::{Map, Value};

use super::budget::{self, Narrowing};
use super::confirm::{self, ConsumedConfirmations, Verdict};
use super::error::ToolError;
use super::schema::{close_object_map, compact_input_definitions};

/// Empty parameter object for zero-argument tools.
#[derive(Debug, Default, serde::Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct EmptyParams {}

/// Metadata for one MCP tool. Read-only and destructive hints are derived from
/// `call` when the tool is registered.
#[derive(Clone, Copy)]
pub(super) struct ToolSpec {
    pub(super) call: Call,
    pub(super) name: &'static str,
    pub(super) title: &'static str,
    pub(super) description: &'static str,
    pub(super) idempotent: bool,
    pub(super) open_world: bool,
    pub(super) narrowing: Option<Narrowing>,
}

impl ToolSpec {
    pub(super) const fn new(
        call: Call,
        name: &'static str,
        title: &'static str,
        description: &'static str,
    ) -> Self {
        Self {
            call,
            name,
            title,
            description,
            idempotent: true,
            open_world: false,
            narrowing: None,
        }
    }

    pub(super) const fn non_idempotent(mut self) -> Self {
        self.idempotent = false;
        self
    }

    pub(super) const fn open_world(mut self) -> Self {
        self.open_world = true;
        self
    }

    pub(super) const fn narrowing(mut self, narrowing: Narrowing) -> Self {
        self.narrowing = Some(narrowing);
        self
    }
}

/// Async tool handler taking the shared API client and already-decoded params.
pub(super) trait ToolHandler<'a, P, R>: Send + Sync + 'static {
    type Future: Future<Output = Result<R, ToolError>> + Send + 'a;
    fn call(&self, client: &'a SabnzbdClient, params: P) -> Self::Future;
}

impl<'a, F, Fut, P, R> ToolHandler<'a, P, R> for F
where
    F: Fn(&'a SabnzbdClient, P) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<R, ToolError>> + Send + 'a,
{
    type Future = Fut;

    fn call(&self, client: &'a SabnzbdClient, params: P) -> Self::Future {
        (self)(client, params)
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
type PromptFn<P> = Arc<dyn Fn(&P) -> String + Send + Sync>;

type DispatchFn = dyn for<'a> Fn(
        CallToolRequestParams,
        Option<Verdict>,
        &'a CallContext<'a>,
    ) -> BoxFuture<'a, Result<CallToolResponse, McpError>>
    + Send
    + Sync;

/// Per-call runtime inputs passed into [`ToolRegistry::call`].
pub(super) struct CallContext<'a> {
    pub(super) client: &'a SabnzbdClient,
    pub(super) confirm_destructive: ConfirmDestructive,
    pub(super) max_response_bytes: usize,
    pub(super) consumed: &'a ConsumedConfirmations,
    pub(super) request_context: &'a RequestContext<RoleServer>,
}

#[derive(Clone)]
pub(super) struct RegisteredTool {
    pub(super) call: Call,
    pub(super) attr: Tool,
    pub(super) narrowing: Option<Narrowing>,
    #[cfg(test)]
    pub(super) confirms: bool,
    dispatch: Arc<DispatchFn>,
}

impl RegisteredTool {
    pub(super) fn available(&self, read_only: bool, api_key: bool) -> bool {
        (!read_only || self.call.is_read()) && (api_key || self.call.allows_nzb_key())
    }
}

#[derive(Clone, Default)]
pub(super) struct ToolRegistry {
    tools: BTreeMap<Cow<'static, str>, RegisteredTool>,
}

impl ToolRegistry {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn register<P, R, F>(&mut self, spec: ToolSpec, handler: F)
    where
        P: DeserializeOwned + JsonSchema + Send + Sync + 'static,
        R: Serialize + Send + 'static,
        F: for<'a> ToolHandler<'a, P, R>,
    {
        assert!(
            !spec.call.is_dangerous(),
            "{}: dangerous call {:?} must be registered with register_confirming",
            spec.name,
            spec.call
        );
        self.insert::<P, R, F>(spec, None, handler);
    }

    pub(super) fn register_confirming<P, R, F, C>(&mut self, spec: ToolSpec, confirm: C, handler: F)
    where
        P: DeserializeOwned + JsonSchema + Send + Sync + 'static,
        R: Serialize + Send + 'static,
        F: for<'a> ToolHandler<'a, P, R>,
        C: Fn(&P) -> String + Send + Sync + 'static,
    {
        assert!(
            spec.call.is_dangerous(),
            "{}: non-dangerous call {:?} must be registered with register",
            spec.name,
            spec.call
        );
        self.insert::<P, R, F>(spec, Some(Arc::new(confirm)), handler);
    }

    fn insert<P, R, F>(&mut self, spec: ToolSpec, confirm: Option<PromptFn<P>>, handler: F)
    where
        P: DeserializeOwned + JsonSchema + Send + Sync + 'static,
        R: Serialize + Send + 'static,
        F: for<'a> ToolHandler<'a, P, R>,
    {
        assert!(
            spec.narrowing.is_none() || spec.call.is_read(),
            "{}: only read calls may declare narrowing arguments",
            spec.name
        );

        let mut input_schema = build_input_schema::<P>();
        compact_input_definitions(&mut input_schema);
        close_object_map(&mut input_schema);

        let mut annotations = ToolAnnotations::new()
            .read_only(spec.call.is_read())
            .destructive(spec.call.is_dangerous())
            .idempotent(spec.idempotent)
            .open_world(spec.open_world);
        annotations.title = None;

        let attr = Tool::new(spec.name, spec.description, Arc::new(input_schema))
            .with_title(spec.title)
            .with_annotations(annotations);

        let call = spec.call;
        let narrowing = spec.narrowing;
        #[cfg(test)]
        let confirms = confirm.is_some();
        let handler = Arc::new(handler);

        let dispatch: Arc<DispatchFn> = Arc::new(move |request, verified, ctx| {
            let handler = Arc::clone(&handler);
            let confirm = confirm.clone();
            Box::pin(async move {
                let params = match decode_params::<P>(request.arguments.clone()) {
                    Ok(params) => params,
                    Err(message) => {
                        return Ok(CallToolResult::error(vec![ContentBlock::text(message)]).into());
                    }
                };

                if call.is_dangerous()
                    && ctx.confirm_destructive != ConfirmDestructive::Off
                    && let Some(build_prompt) = confirm
                    && let Some(early) = confirm::gate(
                        ctx.confirm_destructive,
                        &request,
                        || build_prompt(&params),
                        verified,
                        ctx.request_context,
                    )
                    .await?
                {
                    return Ok(early);
                }

                Ok(match handler.call(ctx.client, params).await {
                    Ok(output) => encode_output(output)?.into(),
                    Err(error) => CallToolResult::error(error.into_contents()).into(),
                })
            })
        });

        let entry = RegisteredTool {
            call,
            attr,
            narrowing,
            #[cfg(test)]
            confirms,
            dispatch,
        };
        let replaced = self.tools.insert(Cow::Borrowed(spec.name), entry);
        assert!(
            replaced.is_none(),
            "duplicate tool registration: {}",
            spec.name
        );
    }

    pub(super) fn filter(mut self, read_only: bool, api_key: bool) -> Self {
        self.tools
            .retain(|_, entry| entry.available(read_only, api_key));
        self
    }

    pub(super) fn list_all(&self) -> Vec<Tool> {
        self.tools
            .values()
            .map(|entry| entry.attr.clone())
            .collect()
    }

    pub(super) fn get(&self, name: &str) -> Option<&RegisteredTool> {
        self.tools.get(name)
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = &RegisteredTool> {
        self.tools.values()
    }

    pub(super) async fn call(
        &self,
        request: CallToolRequestParams,
        ctx: CallContext<'_>,
    ) -> Result<CallToolResponse, McpError> {
        let Some(entry) = self.tools.get(request.name.as_ref()) else {
            return Err(McpError::invalid_params("tool not found", None));
        };

        let verified = match request.request_state.as_deref() {
            Some(sealed) => confirm::verify_confirmation(sealed, &request, ctx.consumed)?,
            None => None,
        };

        let response = (entry.dispatch)(request, verified, &ctx).await?;

        Ok(if entry.call.is_read() {
            budget::enforce(response, ctx.max_response_bytes, entry.narrowing)
        } else {
            response
        })
    }
}

fn build_input_schema<P: JsonSchema + 'static>() -> JsonObject {
    if TypeId::of::<P>() == TypeId::of::<EmptyParams>() {
        let mut map = Map::new();
        map.insert("type".to_owned(), Value::String("object".to_owned()));
        map.insert("properties".to_owned(), Value::Object(Map::new()));
        return map;
    }
    let mut map = (*schema_for_type::<P>()).clone();
    map.remove("title");
    map
}

fn encode_output<R: Serialize + 'static>(output: R) -> Result<CallToolResult, McpError> {
    let text = if TypeId::of::<R>() == TypeId::of::<()>() {
        "{}".to_owned()
    } else {
        serde_json::to_string(&output).map_err(|error| {
            McpError::internal_error(format!("failed to serialize tool response: {error}"), None)
        })?
    };
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

/// Decodes a tool's top-level argument object once, prefixing value
/// deserialization errors with `<field>: ` while preserving serde's
/// `unknown field` and `missing field` diagnostics intact.
pub(super) fn decode_params<P: DeserializeOwned>(
    arguments: Option<JsonObject>,
) -> Result<P, String> {
    P::deserialize(FieldTrackingDeserializer::new(
        arguments.unwrap_or_default(),
    ))
    .map_err(|error| format!("failed to deserialize parameters: {error}"))
}

struct FieldTrackingDeserializer {
    map: JsonObject,
}

impl FieldTrackingDeserializer {
    fn new(map: JsonObject) -> Self {
        Self { map }
    }
}

impl<'de> serde::Deserializer<'de> for FieldTrackingDeserializer {
    type Error = DecodeError;

    fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::Visitor<'de>,
    {
        visitor.visit_map(FieldTrackingMapAccess::new(self.map))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

struct FieldTrackingMapAccess {
    entries: serde_json::map::IntoIter,
    current_key: Option<String>,
    current_value: Option<Value>,
}

impl FieldTrackingMapAccess {
    fn new(map: JsonObject) -> Self {
        Self {
            entries: map.into_iter(),
            current_key: None,
            current_value: None,
        }
    }
}

impl<'de> serde::de::MapAccess<'de> for FieldTrackingMapAccess {
    type Error = DecodeError;

    fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error>
    where
        K: serde::de::DeserializeSeed<'de>,
    {
        let Some((key, value)) = self.entries.next() else {
            return Ok(None);
        };
        let decoded = seed.deserialize(key.clone().into_deserializer())?;
        self.current_key = Some(key);
        self.current_value = Some(value);
        Ok(Some(decoded))
    }

    fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value, Self::Error>
    where
        V: serde::de::DeserializeSeed<'de>,
    {
        let key = self
            .current_key
            .take()
            .ok_or_else(|| serde::de::Error::custom("missing map key"))?;
        let value = self
            .current_value
            .take()
            .ok_or_else(|| serde::de::Error::custom("missing map value"))?;
        seed.deserialize(value)
            .map_err(|error| DecodeError(format!("{key}: {error}")))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.entries.len())
    }
}

#[derive(Debug)]
struct DecodeError(String);

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DecodeError {}

impl serde::de::Error for DecodeError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::{arguments, confirmable, context, tools_at};
    use sabnzbd_core::{Config, Credential, SabnzbdClientBuilder, input::NonBlank};
    use serde::{Deserialize, Serialize};
    use serde_json::json;
    use std::num::NonZeroU32;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Debug, PartialEq, Eq, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct NestedInner {
        x: u32,
    }

    #[derive(Debug, PartialEq, Eq, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct SampleParams {
        search: NonBlank,
        #[serde(default)]
        days: Option<NonZeroU32>,
        #[serde(default)]
        nested: Option<NestedInner>,
    }

    #[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
    struct SampleOutput {
        echo: String,
    }

    fn dummy_client() -> SabnzbdClient {
        let mut config = Config::default();
        config.credential = Some(Credential::api_key("test-key"));
        SabnzbdClientBuilder::try_from(config)
            .unwrap()
            .build()
            .unwrap()
    }

    #[test]
    fn decode_params_prefixes_value_errors_with_field_name() {
        let search_err =
            decode_params::<SampleParams>(Some(arguments(json!({"search": "   "})))).unwrap_err();
        assert_eq!(
            search_err,
            "failed to deserialize parameters: search: expected nonblank text"
        );

        let days_err =
            decode_params::<SampleParams>(Some(arguments(json!({"search": "ok", "days": 0}))))
                .unwrap_err();
        assert!(
            days_err.starts_with("failed to deserialize parameters: days: "),
            "{days_err}"
        );
    }

    #[test]
    fn decode_params_keeps_missing_and_unknown_field_diagnostics_unprefixed() {
        let missing = decode_params::<SampleParams>(Some(arguments(json!({})))).unwrap_err();
        assert_eq!(
            missing,
            "failed to deserialize parameters: missing field `search`"
        );

        let unknown =
            decode_params::<SampleParams>(Some(arguments(json!({"search": "ok", "bogus": 1}))))
                .unwrap_err();
        assert_eq!(
            unknown,
            "failed to deserialize parameters: unknown field `bogus`, expected one of `search`, `days`, `nested`"
        );
    }

    #[test]
    fn decode_params_rejects_nested_unknown_fields_with_top_level_prefix() {
        let err = decode_params::<SampleParams>(Some(arguments(
            json!({"search": "ok", "nested": {"x": 1, "extra": true}}),
        )))
        .unwrap_err();
        assert_eq!(
            err,
            "failed to deserialize parameters: nested: unknown field `extra`, expected `x`"
        );
    }

    #[test]
    fn decode_params_empty_params_accepts_none_and_empty_and_rejects_extra_keys() {
        decode_params::<EmptyParams>(None).unwrap();
        decode_params::<EmptyParams>(Some(Map::new())).unwrap();
        let err = decode_params::<EmptyParams>(Some(arguments(json!({"extra": 1})))).unwrap_err();
        assert_eq!(
            err,
            "failed to deserialize parameters: unknown field `extra`, there are no fields"
        );
    }

    fn call_ctx<'a>(
        client: &'a SabnzbdClient,
        consumed: &'a ConsumedConfirmations,
        request_context: &'a RequestContext<RoleServer>,
    ) -> CallContext<'a> {
        CallContext {
            client,
            confirm_destructive: ConfirmDestructive::Require,
            max_response_bytes: 1024,
            consumed,
            request_context,
        }
    }

    fn dangerous_test_registry() -> (ToolRegistry, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let prompt_calls = Arc::new(AtomicUsize::new(0));
        let handler_calls = Arc::new(AtomicUsize::new(0));

        let prompt_counter = Arc::clone(&prompt_calls);
        let handler_counter = Arc::clone(&handler_calls);

        let mut registry = ToolRegistry::new();
        registry.register_confirming(
            ToolSpec::new(
                Call::QueueDelete,
                "sabnzbd_test_danger",
                "Danger",
                "Dangerous test tool.",
            ),
            move |params: &SampleParams| {
                prompt_counter.fetch_add(1, Ordering::SeqCst);
                format!("Delete {}?", params.search.as_str())
            },
            move |_client: &SabnzbdClient, params: SampleParams| {
                let handler_counter = Arc::clone(&handler_counter);
                async move {
                    handler_counter.fetch_add(1, Ordering::SeqCst);
                    Ok(SampleOutput {
                        echo: params.search.as_str().to_owned(),
                    })
                }
            },
        );
        (registry, prompt_calls, handler_calls)
    }

    #[test]
    fn empty_params_input_schema_omits_dollar_schema_and_omits_output_schema() {
        async fn unit_handler(_: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
            Ok(())
        }

        let mut registry = ToolRegistry::new();
        registry.register(
            ToolSpec::new(Call::QueuePause, "sabnzbd_test_unit", "Unit", "Unit tool."),
            unit_handler,
        );
        let tool = &registry.get("sabnzbd_test_unit").unwrap().attr;
        assert_eq!(
            Value::Object((*tool.input_schema).clone()),
            json!({
                "additionalProperties": false,
                "properties": {},
                "required": [],
                "type": "object"
            })
        );
        assert!(tool.output_schema.is_none());
    }

    #[tokio::test]
    async fn unit_handler_returns_empty_plain_text_json_object() {
        async fn unit_handler(_: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
            Ok(())
        }

        let mut registry = ToolRegistry::new();
        registry.register(
            ToolSpec::new(Call::QueuePause, "sabnzbd_test_unit", "Unit", "Unit tool."),
            unit_handler,
        );
        let client = dummy_client();
        let tools = tools_at(Config::default().base_url, 1024);
        let consumed = ConsumedConfirmations::default();
        let request_context = context(&tools);
        let response = registry
            .call(
                CallToolRequestParams::new("sabnzbd_test_unit").with_arguments(Map::new()),
                call_ctx(&client, &consumed, &request_context),
            )
            .await
            .unwrap();
        let CallToolResponse::Complete(result) = response else {
            panic!("expected complete response");
        };
        assert_eq!(result.is_error, Some(false));
        assert!(result.structured_content.is_none());
        assert_eq!(result.content[0].as_text().unwrap().text, "{}");
    }

    #[tokio::test]
    async fn dangerous_tool_validates_nested_params_and_state_before_prompting() {
        let (registry, prompt_calls, handler_calls) = dangerous_test_registry();
        let client = dummy_client();
        let tools = tools_at(Config::default().base_url, 1024);
        let consumed = ConsumedConfirmations::default();

        // Nested unknown field fails BEFORE confirmation (even without elicitation capability).
        let stdio_ctx = context(&tools);
        let response = registry
            .call(
                CallToolRequestParams::new("sabnzbd_test_danger").with_arguments(arguments(
                    json!({"search": "alpha", "nested": {"x": 1, "bogus": 2}}),
                )),
                call_ctx(&client, &consumed, &stdio_ctx),
            )
            .await
            .unwrap();
        let CallToolResponse::Complete(result) = response else {
            panic!("expected tool error");
        };
        assert_eq!(result.is_error, Some(true));
        assert_eq!(
            result.content[0].as_text().unwrap().text,
            "failed to deserialize parameters: nested: unknown field `bogus`, expected `x`"
        );
        assert_eq!(prompt_calls.load(Ordering::SeqCst), 0);
        assert_eq!(handler_calls.load(Ordering::SeqCst), 0);

        // Tampered request_state fails with McpError::invalid_params BEFORE decoding.
        let confirm_ctx = confirmable(context(&tools));
        let err = registry
            .call(
                CallToolRequestParams::new("sabnzbd_test_danger")
                    .with_arguments(arguments(json!({"search": ""})))
                    .with_request_state("tampered"),
                call_ctx(&client, &consumed, &confirm_ctx),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(prompt_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn dangerous_tool_prompts_once_and_runs_after_confirmation() {
        let (registry, prompt_calls, handler_calls) = dangerous_test_registry();
        let client = dummy_client();
        let tools = tools_at(Config::default().base_url, 1024);
        let consumed = ConsumedConfirmations::default();
        let valid_args = arguments(json!({"search": "alpha"}));

        let round1_ctx = confirmable(context(&tools));
        let round1 = registry
            .call(
                CallToolRequestParams::new("sabnzbd_test_danger")
                    .with_arguments(valid_args.clone()),
                call_ctx(&client, &consumed, &round1_ctx),
            )
            .await
            .unwrap();
        let CallToolResponse::InputRequired(input_req) = round1 else {
            panic!("expected input required");
        };
        assert_eq!(prompt_calls.load(Ordering::SeqCst), 1);
        assert_eq!(handler_calls.load(Ordering::SeqCst), 0);

        let round2_ctx = confirmable(context(&tools));
        let round2 = registry
            .call(
                CallToolRequestParams::new("sabnzbd_test_danger")
                    .with_arguments(valid_args)
                    .with_request_state(input_req.request_state.unwrap())
                    .with_input_responses(BTreeMap::from([(
                        "confirm".to_owned(),
                        json!({"action": "accept", "content": {"confirm": true}}),
                    )])),
                call_ctx(&client, &consumed, &round2_ctx),
            )
            .await
            .unwrap();
        let CallToolResponse::Complete(result) = round2 else {
            panic!("expected complete response");
        };
        assert_eq!(result.is_error, Some(false));
        assert!(result.structured_content.is_none());
        assert_eq!(
            serde_json::from_str::<Value>(&result.content[0].as_text().unwrap().text).unwrap(),
            json!({"echo": "alpha"})
        );
        assert_eq!(prompt_calls.load(Ordering::SeqCst), 1);
        assert_eq!(handler_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn unknown_and_filtered_tools_return_identical_invalid_params_error() {
        async fn write_handler(_: &SabnzbdClient, _: EmptyParams) -> Result<(), ToolError> {
            Ok(())
        }

        let mut registry = ToolRegistry::new();
        registry.register(
            ToolSpec::new(
                Call::QueuePause,
                "sabnzbd_test_write",
                "Write",
                "Write tool.",
            ),
            write_handler,
        );
        let read_only = registry.filter(true, true);
        let client = dummy_client();
        let tools = tools_at(Config::default().base_url, 1024);
        let consumed = ConsumedConfirmations::default();
        let req_ctx = context(&tools);

        let unknown = read_only
            .call(
                CallToolRequestParams::new("unknown"),
                call_ctx(&client, &consumed, &req_ctx),
            )
            .await
            .unwrap_err();
        let hidden = read_only
            .call(
                CallToolRequestParams::new("sabnzbd_test_write"),
                call_ctx(&client, &consumed, &req_ctx),
            )
            .await
            .unwrap_err();
        assert_eq!(unknown.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(hidden, unknown);
    }
}
