//! Replies that end early or never start, sent over a plain socket.

use super::calls;
use crate::support::KEY;
use sabnzbd_core::{AccessDeniedReason, Call, Credential, Error, SabnzbdClient};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::TcpListener,
};

/// The calls after which `SABnzbd` can stop before its reply is complete.
const STOPPING_CALLS: [Call; 3] = [
    Call::InstanceShutDown,
    Call::InstanceRestart,
    Call::InstanceRestartAndRepairQueue,
];

type PeerResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Reads one request, writes `reply` and closes the connection.
async fn raw_peer(
    reply: String,
) -> PeerResult<(SabnzbdClient, tokio::task::JoinHandle<PeerResult<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let client = SabnzbdClient::builder(url, Credential::api_key(KEY)).build()?;
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        let mut length = None;
        loop {
            if stream.read_line(&mut line).await? == 0 {
                return Err("request ended before its headers".into());
            }
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.strip_prefix("content-length: ") {
                length = Some(value.trim().parse()?);
            }
            line.clear();
        }
        stream
            .read_exact(&mut vec![0; length.ok_or("expected Content-Length")?])
            .await?;
        stream.get_mut().write_all(reply.as_bytes()).await?;
        stream.get_mut().shutdown().await?;
        Ok(())
    });
    Ok((client, peer))
}

#[tokio::test]
async fn only_a_stopping_call_accepts_a_reply_that_is_cut_short() {
    let reply = "HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":";
    for call in STOPPING_CALLS {
        let (client, peer) = raw_peer(reply.to_owned()).await.unwrap();
        (calls::row(call).unwrap().invoke)(&client)
            .await
            .unwrap_or_else(|error| panic!("{call}: {error}"));
        peer.await.unwrap().unwrap();
    }
    let (client, peer) = raw_peer(reply.to_owned()).await.unwrap();
    assert!(matches!(
        (calls::row(Call::InstanceResetQuota).unwrap().invoke)(&client).await,
        Err(Error::Transport(_))
    ));
    peer.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_stopping_call_reports_a_connection_closed_before_the_reply() {
    for call in STOPPING_CALLS {
        let (client, peer) = raw_peer(String::new()).await.unwrap();
        let error = (calls::row(call).unwrap().invoke)(&client)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Transport(_)), "{call}: {error}");
        assert!(error.outcome_unknown());
        peer.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn a_stopping_call_checks_a_complete_reply() {
    for call in STOPPING_CALLS {
        let invoke = calls::row(call).unwrap().invoke;
        let refusal = r#"{"status":false,"error":"not implemented"}"#;
        let refused = invoke(&calls::serve(refusal).await.unwrap().1).await;
        assert!(
            matches!(refused, Err(Error::Unsupported { call: failed, .. }) if failed == call),
            "{call}"
        );
        let unreadable = invoke(&calls::serve(r#"{"value":"Paused"}"#).await.unwrap().1).await;
        assert!(
            matches!(unreadable, Err(Error::Deserialization { call: failed, .. }) if failed == call),
            "{call}"
        );
    }
}

/// The peer closes without the final chunk. The text is already longer than any that `SABnzbd`
/// sends.
#[tokio::test]
async fn a_long_refusal_is_reported_without_waiting_for_its_end() {
    let body = "x".repeat(8 * 1024 + 1);
    let reply = format!(
        "HTTP/1.1 403 Forbidden\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n",
        body.len()
    );
    let (client, peer) = raw_peer(reply).await.unwrap();
    assert!(matches!(
        client.version().await,
        Err(Error::AccessDenied {
            reason: AccessDeniedReason::Unrecognized,
            ..
        })
    ));
    peer.await.unwrap().unwrap();
}
