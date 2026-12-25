//! Form elicitation for dangerous tools. Modern clients carry a sealed,
//! single-use request state between rounds. Legacy clients answer a peer
//! request within the same five-minute limit.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::config::ConfirmDestructive;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, CancelledNotificationParam,
    ClientResult, ContentBlock, ElicitRequest, ElicitRequestParams, ElicitResult,
    ElicitationAction, ElicitationSchema, InputRequest, InputRequiredResult, JsonObject,
    ProtocolVersion, RequestStateCodec, SealOptions, ServerRequest,
};
use rmcp::service::{PeerRequestOptions, RequestContext};
use rmcp::{ErrorData, RoleServer, ServiceError};
use serde_json::{Value, json};
use uuid::Uuid;

/// The sealing key, drawn once per process. A restart invalidates every
/// pending confirmation, which only costs the client one more round.
static SEAL_KEY: OnceLock<[u8; 32]> = OnceLock::new();

/// The start of the clock that dates sealed states. The replay protection uses
/// the same clock, so a change of the system time cannot revive a spent state.
static CLOCK_START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// The input-request key, and the boolean field the user sets to confirm.
const CONFIRM_KEY: &str = "confirm";

/// How long a pending confirmation stays valid.
const SEAL_TTL: Duration = Duration::from_secs(300);

/// The error every unusable `requestState` gets, without saying why.
const STALE_STATE: &str = "stale or invalid confirmation state; call the tool again";

/// The error a replayed `requestState` gets.
const SPENT_STATE: &str = "confirmation already used; call the tool again";

/// The most spent confirmation IDs remembered at once.
const MAX_CONSUMED: usize = 4096;

/// The confirmation rounds already answered or replaced, by sealed-state ID.
///
/// Live IDs cannot be evicted early: doing so would make a replay possible.
#[derive(Debug, Default)]
pub(crate) struct ConsumedConfirmations(Mutex<Consumed>);

#[derive(Debug, Default)]
struct Consumed {
    ids: HashSet<String>,
    /// `(forget_at, id)`, oldest first.
    order: VecDeque<(Instant, String)>,
}

impl ConsumedConfirmations {
    /// Spends `id` once, while retaining every live spent state.
    fn consume_at(&self, id: &str, now: Instant) -> Result<(), ErrorData> {
        // A panic elsewhere cannot leave the set inconsistent: every update
        // below completes or never starts, so a poisoned lock is still usable.
        let mut consumed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while consumed
            .order
            .front()
            .is_some_and(|(forget_at, _)| *forget_at <= now)
        {
            consumed.forget_oldest();
        }
        if consumed.ids.contains(id) {
            return Err(ErrorData::invalid_params(SPENT_STATE, None));
        }
        if consumed.order.len() >= MAX_CONSUMED {
            return Err(ErrorData::internal_error(
                "too many recent confirmations; try again later",
                None,
            ));
        }
        let forget_at = now.checked_add(SEAL_TTL).unwrap_or(now);
        consumed.ids.insert(id.to_owned());
        consumed.order.push_back((forget_at, id.to_owned()));
        Ok(())
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ids
            .len()
    }
}

impl Consumed {
    fn forget_oldest(&mut self) {
        if let Some((_, id)) = self.order.pop_front() {
            self.ids.remove(&id);
        }
    }
}

fn codec() -> Result<RequestStateCodec, ErrorData> {
    let key = SEAL_KEY.get_or_init(|| {
        let first = *Uuid::new_v4().as_bytes();
        let second = *Uuid::new_v4().as_bytes();
        let mut key = [0_u8; 32];
        for (slot, byte) in key.iter_mut().zip(first.into_iter().chain(second)) {
            *slot = byte;
        }
        key
    });
    RequestStateCodec::try_new(key.to_vec()).map_err(|_error| {
        ErrorData::internal_error("failed to initialize confirmation state", None)
    })
}

/// Choose the exchange from the configured policy, negotiated revision, and form capability.
pub(super) async fn gate(
    policy: ConfirmDestructive,
    request: &CallToolRequestParams,
    prompt: impl FnOnce() -> String,
    verified: Option<Verdict>,
    context: &RequestContext<RoleServer>,
) -> Result<Option<CallToolResponse>, ErrorData> {
    if policy == ConfirmDestructive::Off {
        return Ok(None);
    }
    let version = context.protocol_version();
    let form = context
        .client_capabilities()
        .and_then(|caps| caps.elicitation)
        .is_some_and(|cap| cap.form.is_some() || cap.url.is_none());
    let modern = version >= Some(ProtocolVersion::V_2026_07_28);
    let required = || {
        tool_error(
            "confirmation_required: confirm_destructive=require requires a client with form elicitation",
        )
    };
    // A modern answer is bound to arguments validated before the first prompt.
    if modern && let Some(verdict) = verified {
        return Ok(if form || policy == ConfirmDestructive::Auto {
            verdict.refusal()
        } else {
            Some(required())
        });
    }
    if !form || version < Some(ProtocolVersion::V_2025_06_18) {
        return Ok(match policy {
            ConfirmDestructive::Require => Some(required()),
            ConfirmDestructive::Auto | ConfirmDestructive::Off => None,
        });
    }
    let message = prompt();
    if modern {
        let params = confirmation_form(message)?;
        return Ok(Some(confirmation_request(request, params)?.into()));
    }
    let verdict = match ask(confirmation_form(message)?, context).await {
        Ok(answer) => answer_verdict(&answer),
        Err(ServiceError::Cancelled { .. }) => Verdict::Declined("the call was cancelled".into()),
        Err(ServiceError::Timeout { .. }) => Verdict::Declined("confirmation timed out".into()),
        Err(error) => {
            tracing::warn!(cause = %failure_cause(&error), "could not ask the user to confirm");
            Verdict::Declined("client did not return a confirmation".into())
        }
    };
    Ok(verdict.refusal())
}

/// Sends the form to a legacy client and waits for the answer. When the client cancels the call,
/// the form is withdrawn, so that it does not stay open, and an answer no longer counts.
async fn ask(
    form: ElicitRequestParams,
    context: &RequestContext<RoleServer>,
) -> Result<ElicitResult, ServiceError> {
    let cancelled = || Some("the call was cancelled".to_owned());
    // Messages to the client have no fixed order. The withdrawal could overtake a form sent now.
    if context.ct.is_cancelled() {
        return Err(ServiceError::Cancelled {
            reason: cancelled(),
        });
    }
    let request = context
        .peer
        .send_request_with_option(
            ServerRequest::ElicitRequest(ElicitRequest::new(form)),
            PeerRequestOptions::with_timeout(SEAL_TTL),
        )
        .await?;
    let id = request.id.clone();
    let reply = tokio::select! {
        // The cancellation wins over an answer that arrives with it.
        biased;
        () = context.ct.cancelled() => {
            context
                .peer
                .notify_cancelled(CancelledNotificationParam::new(Some(id), cancelled()))
                .await?;
            return Err(ServiceError::Cancelled {
                reason: cancelled(),
            });
        }
        reply = request.await_response() => reply?,
    };
    if let ClientResult::ElicitResult(answer) = reply {
        Ok(answer)
    } else {
        Err(ServiceError::UnexpectedResponse)
    }
}

/// Says why a confirmation request failed, without the text of a client's error.
fn failure_cause(error: &ServiceError) -> Cow<'static, str> {
    if let ServiceError::McpError(refusal) = error {
        format!("the client answered with error {}", refusal.code.0).into()
    } else if matches!(error, ServiceError::UnexpectedResponse) {
        "the client's answer was not a form result".into()
    } else if matches!(
        error,
        ServiceError::TransportSend(_) | ServiceError::TransportClosed
    ) {
        "the connection to the client failed".into()
    } else {
        "the request to the client failed".into()
    }
}

/// Quotes up to ten IDs for a confirmation prompt, summarizing any remainder.
pub(super) fn format_ids<'a>(ids: impl ExactSizeIterator<Item = &'a str>) -> String {
    let remaining = ids.len().saturating_sub(10);
    let listed = ids
        .take(10)
        .map(|id| format!("{id:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    match remaining {
        0 => listed,
        more => format!("{listed} and {more} more"),
    }
}

fn tool_error(message: impl Into<String>) -> CallToolResponse {
    CallToolResult::error(vec![ContentBlock::text(message.into())]).into()
}

fn confirmation_form(message: String) -> Result<ElicitRequestParams, ErrorData> {
    let requested_schema = ElicitationSchema::builder()
        .required_bool_with(CONFIRM_KEY, |builder| {
            builder
                .title("Confirm")
                .description("Confirm this operation.")
        })
        .build()
        .map_err(|error| ErrorData::internal_error(error, None))?;
    Ok(ElicitRequestParams::FormElicitationParams {
        meta: None,
        message,
        requested_schema,
    })
}

fn confirmation_request(
    request: &CallToolRequestParams,
    params: ElicitRequestParams,
) -> Result<InputRequiredResult, ErrorData> {
    confirmation_request_sealed_for(request, params, SEAL_TTL)
}

fn confirmation_request_sealed_for(
    request: &CallToolRequestParams,
    params: ElicitRequestParams,
    ttl: Duration,
) -> Result<InputRequiredResult, ErrorData> {
    let elicitation = InputRequest::Elicitation(ElicitRequest::new(params));
    let input_requests = BTreeMap::from([(CONFIRM_KEY.to_string(), elicitation)]);
    let sealed = codec()?
        .seal_json_with(
            &json!({
                "id": Uuid::new_v4().to_string(),
                "sealed_at": CLOCK_START.elapsed(),
                "tool": request.name,
                "args": request.arguments,
            }),
            &SealOptions::new()
                .ttl(ttl)
                .associated_data(request.name.as_bytes()),
        )
        .map_err(|_error| ErrorData::internal_error("failed to seal confirmation state", None))?;

    Ok(InputRequiredResult::new(Some(input_requests), Some(sealed)))
}

/// What the user answered to a confirmation request.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// The user accepted with `confirm: true`; run the tool.
    Confirmed,
    /// Anything else, with the reason; refuse the call.
    Declined(String),
}

impl Verdict {
    fn refusal(self) -> Option<CallToolResponse> {
        match self {
            Self::Confirmed => None,
            Self::Declined(reason) => Some(tool_error(format!("confirmation_declined: {reason}"))),
        }
    }
}

/// Authenticate and spend the state before acting on any answer. An absent
/// answer starts a fresh round and retires the previous state as well.
pub(super) fn verify_confirmation(
    sealed: &str,
    request: &CallToolRequestParams,
    consumed: &ConsumedConfirmations,
) -> Result<Option<Verdict>, ErrorData> {
    verify_confirmation_at(sealed, request, consumed, Instant::now())
}

fn verify_confirmation_at(
    sealed: &str,
    request: &CallToolRequestParams,
    consumed: &ConsumedConfirmations,
    now: Instant,
) -> Result<Option<Verdict>, ErrorData> {
    let stale = || ErrorData::invalid_params(STALE_STATE, None);
    let state = codec()?
        .open_json_with::<Value>(sealed, request.name.as_bytes())
        .map_err(|_error| stale())?;
    let state = state.as_object().ok_or_else(stale)?;
    let id = state.get("id").and_then(Value::as_str).ok_or_else(stale)?;
    let sealed_at = state.get("sealed_at").cloned().ok_or_else(stale)?;
    let sealed_at = serde_json::from_value::<Duration>(sealed_at).map_err(|_error| stale())?;
    if now.duration_since(*CLOCK_START).saturating_sub(sealed_at) >= SEAL_TTL {
        return Err(stale());
    }
    let sealed_arguments = state.get("args").cloned().ok_or_else(stale)?;
    let sealed_arguments =
        serde_json::from_value::<Option<JsonObject>>(sealed_arguments).map_err(|_error| stale())?;
    if sealed_arguments != request.arguments {
        return Err(ErrorData::invalid_params(
            "arguments changed between confirmation rounds",
            None,
        ));
    }

    consumed.consume_at(id, now)?;
    request
        .input_responses
        .as_ref()
        .and_then(|responses| responses.get(CONFIRM_KEY))
        .map(|response| {
            let answer =
                serde_json::from_value::<ElicitResult>(response.clone()).map_err(|_error| {
                    ErrorData::invalid_params("invalid confirmation response", None)
                })?;
            Ok(answer_verdict(&answer))
        })
        .transpose()
}

fn answer_verdict(elicitation: &ElicitResult) -> Verdict {
    let confirmed = elicitation
        .content
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|content| content.get(CONFIRM_KEY))
        .and_then(Value::as_bool)
        == Some(true);

    match elicitation.action {
        ElicitationAction::Accept if confirmed => Verdict::Confirmed,
        ElicitationAction::Accept => {
            Verdict::Declined("accept response did not confirm the operation".to_string())
        }
        ElicitationAction::Decline => {
            Verdict::Declined("client returned the decline action".to_string())
        }
        ElicitationAction::Cancel => {
            Verdict::Declined("client returned the cancel action".to_string())
        }
        _ => Verdict::Declined("client returned an unsupported elicitation action".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &'static str, arguments: Value, response: Value) -> CallToolRequestParams {
        let Value::Object(arguments) = arguments else {
            panic!("arguments are an object");
        };
        CallToolRequestParams::new(name)
            .with_arguments(arguments)
            .with_input_responses(BTreeMap::from([(CONFIRM_KEY.to_string(), response)]))
    }

    fn sealed_for(request: &CallToolRequestParams) -> String {
        confirmation_request(request, confirmation_form("Confirm?".into()).unwrap())
            .expect("confirmation request builds")
            .request_state
            .expect("confirmation state is present")
    }

    fn accept(confirm: bool) -> Value {
        json!({"action": "accept", "content": {"confirm": confirm}})
    }

    #[test]
    fn seal_and_verify_accept_round_trip() {
        let request = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let sealed = sealed_for(&request);

        assert_eq!(
            verify_confirmation(&sealed, &request, &ConsumedConfirmations::default())
                .expect("confirmation verifies"),
            Some(Verdict::Confirmed)
        );
    }

    #[test]
    fn declined_and_cancelled_actions_are_declined() {
        for (action, reason) in [("decline", "decline"), ("cancel", "cancel")] {
            let request = request(
                "sabnzbd_delete_queue_jobs",
                json!({"job_ids": ["seven"]}),
                json!({ "action": action }),
            );
            let sealed = sealed_for(&request);

            assert!(
                matches!(
                    verify_confirmation(&sealed, &request, &ConsumedConfirmations::default()).expect("confirmation verifies"),
                    Some(Verdict::Declined(text)) if text.contains(reason)
                ),
                "{action}"
            );
        }
    }

    #[test]
    fn false_confirmation_is_declined() {
        let request = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(false),
        );
        let sealed = sealed_for(&request);

        assert!(matches!(
            verify_confirmation(&sealed, &request, &ConsumedConfirmations::default()).expect("confirmation verifies"),
            Some(Verdict::Declined(reason)) if reason.contains("accept")
        ));
    }

    #[test]
    fn tampered_sealed_state_is_rejected() {
        let request = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let mut sealed = sealed_for(&request);
        sealed.push('x');

        let error = verify_confirmation(&sealed, &request, &ConsumedConfirmations::default())
            .expect_err("tampered state must be rejected");
        assert_eq!(error.message, STALE_STATE);
    }

    #[test]
    fn state_sealed_for_a_different_tool_is_rejected() {
        let original = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let retry = request(
            "sabnzbd_list_queue",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );

        let error = verify_confirmation(
            &sealed_for(&original),
            &retry,
            &ConsumedConfirmations::default(),
        )
        .expect_err("state must be bound to its tool name");
        assert_eq!(error.message, STALE_STATE);
    }

    #[test]
    fn changed_arguments_are_rejected() {
        let original = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let retry = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["eight"]}),
            accept(true),
        );

        let error = verify_confirmation(
            &sealed_for(&original),
            &retry,
            &ConsumedConfirmations::default(),
        )
        .expect_err("changed arguments must be rejected");
        assert_eq!(
            error.message,
            "arguments changed between confirmation rounds"
        );
    }

    #[test]
    fn missing_confirmation_response_requests_a_fresh_round() {
        let original = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let retry = CallToolRequestParams::new("sabnzbd_delete_queue_jobs")
            .with_arguments(original.arguments.clone().unwrap_or_default());

        let answer = verify_confirmation(
            &sealed_for(&original),
            &retry,
            &ConsumedConfirmations::default(),
        )
        .unwrap();
        assert_eq!(answer, None);
    }

    #[test]
    fn confirmation_request_asks_for_a_required_boolean() {
        let request = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let result = confirmation_request(&request, confirmation_form("Confirm?".into()).unwrap())
            .expect("confirmation request builds");
        let wire = serde_json::to_value(&result).expect("result serializes");
        let elicitation = &wire["inputRequests"][CONFIRM_KEY];
        assert_eq!(elicitation["method"], "elicitation/create", "{wire}");
        assert_eq!(elicitation["params"]["mode"], "form", "{wire}");
        let schema = &elicitation["params"]["requestedSchema"];
        assert_eq!(
            schema["properties"][CONFIRM_KEY]["type"], "boolean",
            "{wire}"
        );
        assert_eq!(schema["required"], json!([CONFIRM_KEY]), "{wire}");
    }

    #[test]
    fn accepted_and_declined_states_are_spent() {
        let consumed = ConsumedConfirmations::default();
        let declined = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            json!({"action": "decline"}),
        );
        let accepted = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let sealed = sealed_for(&accepted);

        assert!(matches!(
            verify_confirmation(&sealed, &declined, &consumed),
            Ok(Some(Verdict::Declined(_)))
        ));
        assert_eq!(consumed.len(), 1);
        let replay = verify_confirmation(&sealed, &accepted, &consumed)
            .expect_err("a spent state must be refused");
        assert_eq!(replay.message, SPENT_STATE);

        let fresh = sealed_for(&accepted);
        assert_eq!(
            verify_confirmation(&fresh, &accepted, &consumed).expect("a new state verifies"),
            Some(Verdict::Confirmed),
            "each sealed state has its own ID"
        );
    }

    /// The system clock still accepts this state. Its own age must refuse it,
    /// since the replay protection forgets it at the same moment.
    #[test]
    fn a_spent_state_expires_before_it_is_forgotten() {
        let consumed = ConsumedConfirmations::default();
        let request = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let sealed = sealed_for(&request);
        let now = Instant::now();
        let refused = |at| {
            verify_confirmation_at(&sealed, &request, &consumed, at)
                .unwrap_err()
                .message
        };

        verify_confirmation_at(&sealed, &request, &consumed, now).unwrap();
        assert_eq!(refused(now + SEAL_TTL / 2), SPENT_STATE);
        assert_eq!(refused(now + SEAL_TTL), STALE_STATE);
    }

    #[test]
    fn failure_causes_leave_out_the_clients_text() {
        let refusal = ServiceError::McpError(ErrorData::internal_error("private text", None));
        assert_eq!(
            failure_cause(&refusal),
            "the client answered with error -32603"
        );
    }

    #[test]
    fn ids_are_quoted_and_escaped() {
        assert_eq!(
            format_ids(["one", "two\nJobs: none"].into_iter()),
            r#""one", "two\nJobs: none""#
        );
    }

    #[test]
    fn consumed_ids_are_forgotten_after_the_ttl() {
        let consumed = ConsumedConfirmations::default();
        let start = Instant::now();
        consumed.consume_at("a", start).unwrap();
        assert!(consumed.consume_at("a", start + SEAL_TTL / 2).is_err());
        consumed.consume_at("b", start + SEAL_TTL).unwrap();
        assert_eq!(consumed.len(), 1, "\"a\" is pruned on the next insert");
        consumed.consume_at("a", start + SEAL_TTL).unwrap();
    }

    #[test]
    fn full_replay_cache_keeps_unexpired_states() {
        let consumed = ConsumedConfirmations::default();
        let now = Instant::now();
        for index in 0..MAX_CONSUMED {
            consumed.consume_at(&index.to_string(), now).unwrap();
        }
        assert_eq!(consumed.len(), MAX_CONSUMED);
        assert!(consumed.consume_at(&MAX_CONSUMED.to_string(), now).is_err());
        assert_eq!(
            consumed.consume_at("0", now).unwrap_err().message,
            SPENT_STATE
        );
        consumed.consume_at("new", now + SEAL_TTL).unwrap();
    }

    #[test]
    fn a_poisoned_lock_still_records_consumption() {
        let consumed = ConsumedConfirmations::default();
        let now = Instant::now();
        consumed.consume_at("before", now).unwrap();
        std::thread::scope(|scope| {
            let poisoner = scope.spawn(|| {
                let _guard = consumed.0.lock().unwrap();
                panic!("poison the lock");
            });
            assert!(poisoner.join().is_err());
        });
        assert!(consumed.0.is_poisoned());
        assert!(consumed.consume_at("before", now).is_err());
        consumed.consume_at("after", now).unwrap();
    }

    /// A state sealed with a short TTL is refused once it passes, through the
    /// same sealing path the production TTL takes.
    #[test]
    fn expired_state_is_rejected() {
        let request = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let sealed = confirmation_request_sealed_for(
            &request,
            confirmation_form("Confirm?".into()).unwrap(),
            Duration::from_millis(1),
        )
        .expect("confirmation request builds")
        .request_state
        .expect("confirmation state is present");
        std::thread::sleep(Duration::from_millis(20));

        let error = verify_confirmation(&sealed, &request, &ConsumedConfirmations::default())
            .expect_err("an expired state must be rejected");
        assert_eq!(error.message, STALE_STATE);
    }

    /// The production state expires [`SEAL_TTL`] after sealing. rmcp's `rs1`
    /// state is `rs1.<body>.<tag>`, its body starting with the big-endian
    /// expiry in Unix milliseconds; authenticated, not encrypted, so readable.
    #[test]
    fn production_state_expires_after_the_seal_ttl() {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;

        assert_eq!(SEAL_TTL, Duration::from_secs(300));
        let unix_ms = || {
            i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap()
        };
        let request = request(
            "sabnzbd_delete_queue_jobs",
            json!({"job_ids": ["seven"]}),
            accept(true),
        );
        let before = unix_ms();
        let sealed = sealed_for(&request);
        let after = unix_ms();

        let mut parts = sealed.split('.');
        assert_eq!(parts.next(), Some("rs1"), "{sealed}");
        let body = URL_SAFE_NO_PAD.decode(parts.next().unwrap()).unwrap();
        let expiry = i64::from_be_bytes(body[..8].try_into().unwrap());
        let ttl_ms = i64::try_from(SEAL_TTL.as_millis()).unwrap();
        assert!(
            (before + ttl_ms..=after + ttl_ms).contains(&expiry),
            "expiry {expiry} is not {ttl_ms} ms after sealing ({before}..={after})"
        );
    }
}
