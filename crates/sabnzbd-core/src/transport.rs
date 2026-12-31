mod reply;

pub(crate) use reply::{DecodeError, ReplyId};
use reply::{PositionShape, RefusalMode};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Response, StatusCode, header::LOCATION};
use std::{error, io, time::Instant};
use url::Url;

use crate::decode::WireObject;
use crate::form::FormParams;
use crate::redact::Redactor;
use crate::{AccessDeniedReason, Call, Credential, CredentialKind, Error, JobId, TransportError};

const REPLY_LIMIT: usize = 64 * 1024 * 1024;

/// Own the route, credential, reserved form fields, and reply decoding together
/// so handles never reach into credentials, duplicate parameters, or mix form
/// and multipart bodies. Reads and writes each send a single POST, with no
/// retry, redirect or verification read.
pub(crate) struct Transport {
    base: Url,
    endpoint: Url,
    http: Client,
    credential: Credential,
}

/// Exclusive body attached to an outgoing call.
pub(crate) enum RequestBody<'a> {
    Empty,
    Form(&'a FormParams),
    Multipart(Box<MultipartBody>),
}

pub(crate) struct MultipartBody {
    parameters: FormParams,
    file: Part,
}

impl RequestBody<'_> {
    pub(crate) fn multipart(parameters: FormParams, file: Part) -> Self {
        Self::Multipart(Box::new(MultipartBody { parameters, file }))
    }
}

pub(crate) struct NoBody;

pub(crate) struct WithBody<'a>(RequestBody<'a>);

pub(crate) trait IntoRequestBody<'a> {
    fn into_request_body(self) -> RequestBody<'a>;
}

impl IntoRequestBody<'_> for NoBody {
    fn into_request_body(self) -> RequestBody<'static> {
        RequestBody::Empty
    }
}

impl<'a> IntoRequestBody<'a> for WithBody<'a> {
    fn into_request_body(self) -> RequestBody<'a> {
        self.0
    }
}

/// Fluent builder for one call over [`Transport`].
pub(crate) struct CallRequest<'a, B = NoBody> {
    transport: &'a Transport,
    call: Call,
    body: B,
}

impl<'a> CallRequest<'a, NoBody> {
    pub(crate) const fn form(self, parameters: &'a FormParams) -> CallRequest<'a, WithBody<'a>> {
        CallRequest {
            transport: self.transport,
            call: self.call,
            body: WithBody(RequestBody::Form(parameters)),
        }
    }

    pub(crate) fn multipart(
        self,
        parameters: FormParams,
        file: Part,
    ) -> CallRequest<'a, WithBody<'a>> {
        CallRequest {
            transport: self.transport,
            call: self.call,
            body: WithBody(RequestBody::multipart(parameters, file)),
        }
    }

    pub(crate) fn body(self, body: RequestBody<'a>) -> CallRequest<'a, WithBody<'a>> {
        CallRequest {
            transport: self.transport,
            call: self.call,
            body: WithBody(body),
        }
    }
}

impl<'a, B: IntoRequestBody<'a>> CallRequest<'a, B> {
    /// Decodes a JSON reply object under `field` and maps domain/field errors.
    pub(crate) async fn decode<T, E>(
        self,
        field: &'static str,
        convert: impl FnOnce(&WireObject<'_>) -> Result<T, E>,
    ) -> Result<T, Error>
    where
        E: Into<DecodeError>,
    {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::parse_body(call, &bytes, field, &transport.credential)?.decode(convert)
    }

    /// Decodes a JSON reply object under `field` and also requires `status: true`.
    pub(crate) async fn decode_with_status<T, E>(
        self,
        field: &'static str,
        convert: impl FnOnce(&WireObject<'_>) -> Result<T, E>,
    ) -> Result<T, Error>
    where
        E: Into<DecodeError>,
    {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::parse_body(call, &bytes, field, &transport.credential)?.decode_with_status(convert)
    }

    /// Expects a standard `status: true` acknowledgment.
    pub(crate) async fn ack(self) -> Result<(), Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::acknowledged(call, &bytes, RefusalMode::Standard, &transport.credential)
    }

    /// Expects `status: true`, treating silent `status: false` as `NotFound(Job)`.
    pub(crate) async fn job_ack(self) -> Result<(), Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::acknowledged(
            call,
            &bytes,
            RefusalMode::JobNotFoundOnSilentFalse,
            &transport.credential,
        )
    }

    /// Expects `nzo_ids` and `status: true`, discarding the echoed IDs.
    pub(crate) async fn echo_ids(self) -> Result<(), Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::echo_ids(call, &bytes, &transport.credential)
    }

    /// Expects `nzo_ids` and `status: true` for add calls (bare `false` root is a refusal).
    pub(crate) async fn add_ids(self) -> Result<Vec<JobId>, Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::ids(
            call,
            &bytes,
            RefusalMode::AllowBareFalseRoot,
            &transport.credential,
        )
    }

    /// Expects `nzo_ids`/`nzf_ids` and `status: true` (or silent false with an empty array).
    pub(crate) async fn delete_ids<T: ReplyId>(self) -> Result<Vec<T>, Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::ids(
            call,
            &bytes,
            RefusalMode::EmptyArrayOnSilentFalse,
            &transport.credential,
        )
    }

    /// Expects a top-level `position` field (`-1` means `NotFound(Job)`).
    pub(crate) async fn position(self) -> Result<u32, Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::position(call, &bytes, PositionShape::Flat, &transport.credential)
    }

    /// Expects a nested `result.position` field (`-1` means `NotFound(Job)`).
    pub(crate) async fn nested_position(self) -> Result<u32, Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::position(call, &bytes, PositionShape::Nested, &transport.credential)
    }

    /// Reads plain-text UTF-8 log output.
    pub(crate) async fn log(self) -> Result<String, Error> {
        let transport = self.transport;
        let call = self.call;
        let bytes = transport
            .send_bytes(call, self.body.into_request_body())
            .await?;
        reply::log(call, bytes, &transport.credential)
    }

    /// After HTTP 200, a lifecycle call may take down its own response stream.
    pub(crate) async fn lifecycle(self) -> Result<(), Error> {
        let transport = self.transport;
        let call = self.call;
        transport
            .send_request(
                call,
                self.body.into_request_body(),
                async |response| match read_body(response, REPLY_LIMIT).await {
                    Ok(bytes) => reply::acknowledged(
                        call,
                        &bytes,
                        RefusalMode::Standard,
                        &transport.credential,
                    ),
                    Err(BodyError::Read(error)) if body_was_cut_short(&error) => Ok(()),
                    Err(error) => Err(transport.reply_body_error(call, error)),
                },
            )
            .await
    }
}

impl Transport {
    pub(crate) const fn new(
        base: Url,
        endpoint: Url,
        http: Client,
        credential: Credential,
    ) -> Self {
        Self {
            base,
            endpoint,
            http,
            credential,
        }
    }

    pub(crate) const fn credential_kind(&self) -> CredentialKind {
        self.credential.kind()
    }

    pub(crate) fn redacted_base_url(&self) -> String {
        Redactor::new(&self.credential).error_url(self.base.as_str())
    }

    pub(crate) const fn call(&self, call: Call) -> CallRequest<'_, NoBody> {
        CallRequest {
            transport: self,
            call,
            body: NoBody,
        }
    }

    /// Refuses a call that the held key cannot make, before anything is sent.
    pub(crate) fn check_key_allows(&self, call: Call) -> Result<(), Error> {
        if self.credential.kind() == CredentialKind::NzbKey && !call.allows_nzb_key() {
            return Err(Error::NzbKeyNotAllowed { call });
        }
        Ok(())
    }

    async fn send_bytes(&self, call: Call, body: RequestBody<'_>) -> Result<Vec<u8>, Error> {
        self.send_request(call, body, async |response| {
            read_body(response, REPLY_LIMIT)
                .await
                .map_err(|error| self.reply_body_error(call, error))
        })
        .await
    }

    async fn send_request<T>(
        &self,
        call: Call,
        body: RequestBody<'_>,
        read: impl AsyncFnOnce(Response) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.check_key_allows(call)?;
        let mut reserved = self.reserved_form_fields(call);
        let start = Instant::now();
        let request = self.http.post(self.endpoint.clone());
        let request = match body {
            RequestBody::Empty => request.form(&reserved),
            RequestBody::Form(parameters) => {
                reserved.extend(
                    parameters
                        .pairs()
                        .iter()
                        .map(|(name, value)| (*name, value.as_str())),
                );
                request.form(&reserved)
            }
            RequestBody::Multipart(upload) => {
                let fields = reserved
                    .into_iter()
                    .map(|(name, value)| (name, value.to_owned()));
                let form = fields
                    .chain(upload.parameters.into_pairs())
                    .fold(Form::new(), |form, (name, value)| form.text(name, value));
                request.multipart(form.part("nzbfile", upload.file))
            }
        };
        let response = request.send().await;
        let status = response.as_ref().ok().map(|reply| reply.status().as_u16());
        let result = async {
            let response = response.map_err(|error| self.transport_error(error))?;
            read(self.check_http_status(response).await?).await
        }
        .await;
        tracing::debug!(
            call = call.label(),
            status,
            elapsed_ms = start.elapsed().as_millis(),
            "sabnzbd request"
        );
        result
    }

    fn reserved_form_fields(&self, call: Call) -> Vec<(&'static str, &str)> {
        let route = call.wire_route();
        let mut form = vec![("mode", route.mode), ("output", "json")];
        if let Some(field) = call.auth().field() {
            form.push((field, self.credential.expose()));
        }
        if let Some(action) = route.action {
            form.push(("name", action));
        }
        form
    }

    fn transport_error(&self, error: reqwest::Error) -> Error {
        Error::Transport(TransportError::from_request(
            self.redacted_base_url(),
            error,
        ))
    }

    fn reply_body_error(&self, call: Call, error: BodyError) -> Error {
        match error {
            BodyError::Read(error) => self.transport_error(error),
            BodyError::TooLarge => Error::ReplyTooLarge {
                call,
                limit: REPLY_LIMIT as u64,
            },
        }
    }

    async fn check_http_status(&self, response: Response) -> Result<Response, Error> {
        let status = response.status();
        if status.is_redirection() {
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(|text| Redactor::new(&self.credential).redirect_url(text));
            return Err(Error::Redirected {
                status: status.as_u16(),
                location,
            });
        }
        if status == StatusCode::OK {
            return Ok(response);
        }
        if status == StatusCode::FORBIDDEN {
            let limit = DENIAL_TEXTS
                .iter()
                .map(|(text, _)| text.len())
                .max()
                .unwrap_or_default();
            let reason = match read_body(response, limit).await {
                Ok(bytes) => denial_reason(&bytes),
                Err(BodyError::TooLarge) => AccessDeniedReason::NotStated,
                Err(BodyError::Read(error)) => return Err(self.transport_error(error)),
            };
            return Err(Error::denied(&self.credential, reason));
        }
        Err(Error::UnexpectedHttpStatus {
            status: status.as_u16(),
        })
    }
}

#[derive(Debug)]
enum BodyError {
    Read(reqwest::Error),
    TooLarge,
}

async fn read_body(mut response: Response, limit: usize) -> Result<Vec<u8>, BodyError> {
    // reqwest's length hint describes the decoded body and is absent for gzip.
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(BodyError::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(BodyError::Read)? {
        let Some(needed) = body
            .len()
            .checked_add(chunk.len())
            .filter(|&size| size <= limit)
        else {
            return Err(BodyError::TooLarge);
        };
        if needed > body.capacity() {
            let capacity = needed.max(body.capacity().saturating_mul(2)).min(limit);
            body.reserve_exact(capacity.saturating_sub(body.len()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn body_was_cut_short(response_error: &reqwest::Error) -> bool {
    std::iter::successors(error::Error::source(response_error), |cause| cause.source()).any(
        |cause| {
            cause.downcast_ref::<io::Error>().is_some_and(|io_error| {
                matches!(
                    io_error.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                )
            })
        },
    )
}

const DENIAL_TEXTS: [(&[u8], AccessDeniedReason); 4] = [
    (b"API Key Required", AccessDeniedReason::KeyRequired),
    (b"API Key Incorrect", AccessDeniedReason::KeyIncorrect),
    (
        b"External internet access denied - https://sabnzbd.org/access-denied",
        AccessDeniedReason::ExternalAccessDenied,
    ),
    (
        b"Access denied - Hostname verification failed: https://sabnzbd.org/hostname-check",
        AccessDeniedReason::HostnameVerificationFailed,
    ),
];

fn denial_reason(bytes: &[u8]) -> AccessDeniedReason {
    DENIAL_TEXTS
        .into_iter()
        .find_map(|(text, reason)| (bytes == text).then_some(reason))
        .unwrap_or(AccessDeniedReason::NotStated)
}

#[cfg(test)]
mod tests {
    use super::{BodyError, read_body};
    use tokio::{
        io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
        net::TcpListener,
    };

    async fn chunked_response(last_chunk: &[u8]) -> reqwest::Response {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (response, ()) = tokio::join!(client.get(url).send(), async {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            loop {
                assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                line.clear();
            }
            let mut reply =
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n".to_vec();
            reply.extend_from_slice(last_chunk);
            stream.get_mut().write_all(&reply).await.unwrap();
        });
        response.unwrap()
    }

    #[tokio::test]
    async fn decoded_body_limit_includes_the_last_allowed_byte() {
        let exact = chunked_response(b"1\r\nc\r\n0\r\n\r\n").await;
        assert_eq!(read_body(exact, 3).await.unwrap(), b"abc");

        let over = chunked_response(b"2\r\ncd\r\n0\r\n\r\n").await;
        assert!(matches!(read_body(over, 3).await, Err(BodyError::TooLarge)));
    }
}
