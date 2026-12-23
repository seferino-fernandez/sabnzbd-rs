//! Capture-backed HTTP fixtures shared by the core and adapter test suites.

#[cfg(test)]
mod tests;

use sabnzbd_core::{Credential, Error, SabnzbdClient};
use std::{future::Future, io, path::Path, pin::Pin};
use wiremock::{
    Match, Mock, MockServer, Request, ResponseTemplate,
    matchers::{method, path},
};

/// The rig's tiny NZB, for file, symlink and stdin uploads.
pub const TINY_NZB_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/tiny.nzb");
/// The bytes at [`TINY_NZB_PATH`].
pub const TINY_NZB: &[u8] = include_bytes!("../fixtures/tiny.nzb");

/// Directory of recorded HTTP exchanges.
pub fn captures() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../captures"))
}

/// Reads a recorded body without changing its bytes.
///
/// # Errors
/// Returns the filesystem error when the capture cannot be read.
pub fn capture(name: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    std::fs::read(captures().join(name))
}

/// Serves a recorded JSON reply.
///
/// # Errors
/// Returns the filesystem error when the capture cannot be read.
pub fn json_reply(name: &str) -> io::Result<ResponseTemplate> {
    Ok(ResponseTemplate::new(200).set_body_raw(capture(name)?, "application/json"))
}

/// A direct public client invocation with test inputs.
pub type CoreCall = fn(SabnzbdClient) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send>>;

/// Construct a [`CoreCall`] for a table of adapter examples.
#[macro_export]
macro_rules! core_call {
    ($client:ident, $call:expr) => {{
        let invoke: $crate::CoreCall = |$client| Box::pin(async move { ($call).await.map(|_| ()) });
        invoke
    }};
}

/// Whole request bytes with only the multipart delimiter allowed to vary.
#[derive(Clone, Debug)]
pub struct RequestBody(Body);

#[derive(Clone, Debug)]
enum Body {
    Form(Vec<u8>),
    Multipart(Vec<Vec<u8>>),
}

fn boundary(request: &Request) -> Option<&str> {
    request
        .headers
        .get("content-type")?
        .to_str()
        .ok()?
        .strip_prefix("multipart/form-data; boundary=")
}

impl RequestBody {
    fn recorded(request: &Request) -> io::Result<Self> {
        let Some(boundary) = boundary(request) else {
            return Ok(Self(Body::Form(request.body.clone())));
        };
        let open = format!("--{boundary}\r\n");
        let close = format!("--{boundary}--\r\n");
        let content = request
            .body
            .strip_prefix(open.as_bytes())
            .and_then(|bytes| bytes.strip_suffix(close.as_bytes()))
            .ok_or_else(|| io::Error::other("incomplete reference multipart body"))?;
        let mut parts = Vec::new();
        let mut part = Vec::new();
        for line in content.split_inclusive(|&byte| byte == b'\n') {
            if line == open.as_bytes() {
                parts.push(std::mem::take(&mut part));
            } else {
                part.extend_from_slice(line);
            }
        }
        parts.push(part);
        Ok(Self(Body::Multipart(parts)))
    }

    /// Pins the complete multipart body of a row in core's request table.
    pub fn upload(
        mode: &str,
        key: &str,
        fields: &[(&str, &str)],
        filename: &str,
        file: &[u8],
    ) -> Self {
        let mut parts: Vec<_> = [("mode", mode), ("output", "json"), ("apikey", key)]
            .into_iter()
            .chain(fields.iter().copied())
            .map(|(name, value)| {
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                    .into_bytes()
            })
            .collect();
        let mut upload = format!(
            "Content-Disposition: form-data; name=\"nzbfile\"; filename=\"{filename}\"\r\n\r\n"
        )
        .into_bytes();
        upload.extend_from_slice(file);
        upload.extend_from_slice(b"\r\n");
        parts.push(upload);
        Self(Body::Multipart(parts))
    }
}

impl Match for RequestBody {
    fn matches(&self, request: &Request) -> bool {
        match (&self.0, boundary(request)) {
            (Body::Form(expected), None) => *expected == request.body,
            (Body::Multipart(parts), Some(boundary)) => {
                let open = format!("--{boundary}\r\n");
                let close = format!("--{boundary}--\r\n");
                let mut remaining = request.body.as_slice();
                for part in parts {
                    let Some(rest) = remaining
                        .strip_prefix(open.as_bytes())
                        .and_then(|bytes| bytes.strip_prefix(part.as_slice()))
                    else {
                        return false;
                    };
                    remaining = rest;
                }
                remaining == close.as_bytes()
            }
            _ => false,
        }
    }
}

/// Records one direct core request on the same upstream used by the adapter.
/// The dedicated path keeps reference traffic out of adapter mock expectations.
///
/// # Errors
/// Reports a client setup error or an invocation that did not send exactly one request.
pub async fn reference_body<F, Fut>(
    server: &MockServer,
    credential: Credential,
    reply: ResponseTemplate,
    invoke: F,
) -> io::Result<RequestBody>
where
    F: FnOnce(SabnzbdClient) -> Fut,
    Fut: Future<Output = Result<(), Error>>,
{
    let client = SabnzbdClient::builder(format!("{}/reference", server.uri()), credential)
        .build()
        .map_err(io::Error::other)?;
    let probe = Mock::given(method("POST"))
        .and(path("/reference/api"))
        .respond_with(reply)
        .mount_as_scoped(server)
        .await;
    let result = invoke(client).await;
    only_body(&probe.received_requests().await, &result)
}

fn only_body(requests: &[Request], result: &Result<(), Error>) -> io::Result<RequestBody> {
    // Some test cases deliberately serve a refusal or a malformed reply.
    match requests {
        [request] => RequestBody::recorded(request),
        requests => Err(io::Error::other(format!(
            "expected one direct core request, got {} ({result:?})",
            requests.len()
        ))),
    }
}

/// Builds an adapter mock matching the body recorded from its equivalent core call.
///
/// # Errors
/// Reports client setup and reference request recording errors.
pub async fn mock_for<F, Fut>(
    server: &MockServer,
    credential: Credential,
    reply: ResponseTemplate,
    invoke: F,
) -> io::Result<Mock>
where
    F: FnOnce(SabnzbdClient) -> Fut,
    Fut: Future<Output = Result<(), Error>>,
{
    let body = reference_body(server, credential, reply.clone(), invoke).await?;
    Ok(Mock::given(method("POST"))
        .and(path("/api"))
        .and(body)
        .respond_with(reply))
}

/// Starts a mock with the captured reply and matches the adapter against a direct core request.
///
/// # Errors
/// Reports capture, client or request-recording errors.
pub async fn capture_instance<F, Fut>(
    credential: Credential,
    file: &str,
    times: u64,
    invoke: F,
) -> io::Result<MockServer>
where
    F: FnOnce(SabnzbdClient) -> Fut,
    Fut: Future<Output = Result<(), Error>>,
{
    let reply = json_reply(file)?;
    let (server, client) = instance_for(credential, reply.clone())
        .await
        .map_err(io::Error::other)?;
    let result = invoke(client).await;
    let requests = server
        .received_requests()
        .await
        .ok_or_else(|| io::Error::other("request recording is disabled"))?;
    let expected = only_body(&requests, &result)?;
    server.verify().await;
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(expected)
        .respond_with(reply)
        .expect(times)
        .mount(&server)
        .await;
    Ok(server)
}

/// Starts an upstream serving one response to exactly one POST.
pub async fn server_for(response: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(response)
        .expect(1)
        .mount(&server)
        .await;
    server
}

/// Starts the upstream and builds a public client with the caller's test credential.
///
/// # Errors
/// Returns the client configuration error if the client cannot be built.
pub async fn instance_for(
    credential: Credential,
    reply: ResponseTemplate,
) -> Result<(MockServer, SabnzbdClient), Error> {
    let server = server_for(reply).await;
    let client = SabnzbdClient::builder(server.uri(), credential).build()?;
    Ok((server, client))
}
