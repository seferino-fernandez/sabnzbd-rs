use crate::support::{KEY, capture, server_for};
use sabnzbd_core::{
    AccessDeniedReason, Call, Credential, Error, MASKED_VALUE, SabnzbdClient, StatusOptions,
    Warning, WarningLevel,
};
use serde_json::Value;
use std::{future::Future, pin::Pin};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::TcpListener,
};
use wiremock::{MockServer, ResponseTemplate};

#[tokio::test]
async fn instance_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let instance = client.instance();
    for (result, call) in [
        (
            instance.status(&StatusOptions::new()).await.map(drop),
            Call::InstanceStatus,
        ),
        (
            instance
                .status(&StatusOptions::new().skip_dashboard())
                .await
                .map(drop),
            Call::InstanceStatus,
        ),
        (
            instance.test_performance().await.map(drop),
            Call::InstanceTestPerformance,
        ),
        (instance.warnings().await.map(drop), Call::InstanceWarnings),
        (instance.clear_warnings().await, Call::InstanceClearWarnings),
        (instance.log().await.map(drop), Call::InstanceLog),
        (
            instance.categories().await.map(drop),
            Call::InstanceCategories,
        ),
        (instance.scripts().await.map(drop), Call::InstanceScripts),
        (
            instance
                .translate(&sabnzbd_core::input::NonBlank::new("Paused").unwrap())
                .await
                .map(drop),
            Call::InstanceTranslate,
        ),
        (
            instance.pause_post_processing().await,
            Call::InstancePausePostProcessing,
        ),
        (
            instance.resume_post_processing().await,
            Call::InstanceResumePostProcessing,
        ),
        (instance.read_rss_feeds().await, Call::InstanceReadRssFeeds),
        (
            instance.scan_watched_folder().await,
            Call::InstanceScanWatchedFolder,
        ),
        (instance.reset_quota().await, Call::InstanceResetQuota),
        (instance.shut_down().await, Call::InstanceShutDown),
        (instance.restart().await, Call::InstanceRestart),
        (
            instance.restart_and_repair_queue().await,
            Call::InstanceRestartAndRepairQueue,
        ),
    ] {
        assert!(
            matches!(result, Err(Error::NzbKeyNotAllowed { call: refused, .. }) if refused == call)
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn translate_refuses_blank_text_without_sending() {
    let server = MockServer::start().await;
    let client = api_client(&server.uri()).unwrap();
    for text in ["", " \t\n"] {
        let result = async {
            client
                .instance()
                .translate(&sabnzbd_core::input::NonBlank::new(text)?)
                .await
        }
        .await;
        assert!(
            matches!(result, Err(Error::InvalidInput(input)) if input.message() == "expected nonblank text")
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn captured_log_retains_sabnzbd_key_tails() {
    let response = ResponseTemplate::new(200)
        .insert_header("content-encoding", "gzip")
        .insert_header("content-type", "text/html; charset=utf-8")
        .set_body_bytes(capture("70-control/05-showlog.html.gz").unwrap());
    let server = server_for(response).await;
    let log = api_client(&server.uri())
        .unwrap()
        .instance()
        .log()
        .await
        .unwrap()
        .log;
    assert!(log.contains("SABnzbd version: 5.1.3"));
    assert!(log.contains("api_key = <HASH>17421d0"));
    assert!(log.contains("nzb_key = <HASH>c39a6b5"));
    let rig: Value =
        serde_json::from_str(include_str!("../../../../rig/secret-values.json")).unwrap();
    for secret in rig["settings"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|section| section.as_object().unwrap().values())
        .chain(rig["other"].as_object().unwrap().values())
        .filter_map(Value::as_str)
    {
        assert!(!log.contains(secret), "the log exposes a rig secret");
    }
}

#[tokio::test]
async fn log_applies_credential_url_and_free_text_masks() {
    let server = server_for(
        ResponseTemplate::new(200)
            .set_body_bytes(include_bytes!("../hand-written/instance-log.txt").as_slice()),
    )
    .await;
    let log = api_client(&server.uri())
        .unwrap()
        .instance()
        .log()
        .await
        .unwrap()
        .log;
    assert_eq!(
        log,
        format!(
            "NZB job password={MASKED_VALUE}\nkey is {MASKED_VALUE}\nhttps://{MASKED_VALUE}@example.test/log?item={MASKED_VALUE}\napi_key = {MASKED_VALUE}\nnzb_key = <HASH>xyz0123\n"
        )
    );
}

fn api_client(url: &str) -> Result<SabnzbdClient, Error> {
    SabnzbdClient::builder(url, Credential::api_key(KEY)).build()
}

type LifecycleReply<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

struct LifecycleCall {
    call: Call,
    invoke: fn(&SabnzbdClient) -> LifecycleReply<'_>,
}

const LIFECYCLE_CALLS: [LifecycleCall; 3] = [
    LifecycleCall {
        call: Call::InstanceShutDown,
        invoke: |client| Box::pin(async { client.instance().shut_down().await }),
    },
    LifecycleCall {
        call: Call::InstanceRestart,
        invoke: |client| Box::pin(async { client.instance().restart().await }),
    },
    LifecycleCall {
        call: Call::InstanceRestartAndRepairQueue,
        invoke: |client| Box::pin(async { client.instance().restart_and_repair_queue().await }),
    },
];

#[tokio::test]
async fn lifecycle_accepts_200_with_a_cut_short_body() {
    // Hand-written HTTP reply. Content-Length is longer than the body on the wire.
    let reply =
        include_str!("../hand-written/instance-incomplete-response.txt").replace('\n', "\r\n");
    for LifecycleCall { call, invoke } in LIFECYCLE_CALLS {
        let (client, peer) = lifecycle_peer(reply.clone()).await.unwrap();
        invoke(&client)
            .await
            .unwrap_or_else(|error| panic!("{call}: {error}"));
        peer.await.unwrap().unwrap();
    }
    let (client, peer) = lifecycle_peer(reply).await.unwrap();
    assert!(matches!(
        client.instance().reset_quota().await,
        Err(Error::Transport(_))
    ));
    peer.await.unwrap().unwrap();
}

#[tokio::test]
async fn lifecycle_reports_a_connection_lost_before_headers() {
    // Hand-built reply: the server reads the request and closes without writing.
    for LifecycleCall { call, invoke } in LIFECYCLE_CALLS {
        let (client, peer) = lifecycle_peer(String::new()).await.unwrap();
        let error = invoke(&client).await.unwrap_err();
        assert!(matches!(error, Error::Transport(_)), "{call}: {error}");
        assert!(error.outcome_unknown());
        peer.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn lifecycle_checks_complete_refusals_and_invalid_replies() {
    for LifecycleCall { call, invoke } in LIFECYCLE_CALLS {
        let refusal = capture("20-errors/01-unknown-mode.json").unwrap();
        let refusing_server = server_for(ResponseTemplate::new(200).set_body_bytes(refusal)).await;
        assert!(matches!(
            invoke(&api_client(&refusing_server.uri()).unwrap()).await,
            Err(Error::Unsupported { call: rejected, .. }) if rejected == call
        ));

        let body = capture("70-control/01-translate.json").unwrap();
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(body)).await;
        assert!(matches!(
            invoke(&api_client(&server.uri()).unwrap()).await,
            Err(Error::Deserialization { call: rejected, .. }) if rejected == call
        ));
    }
}

type PeerResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::test]
async fn oversized_denial_is_classified_without_waiting_for_the_end() {
    let mut body =
        String::from_utf8(capture("10-gates/24-host-not-whitelisted.html").unwrap()).unwrap();
    body.push('!');
    // The peer closes without the final chunk. The extra byte already rules out every fixed text.
    let reply = format!(
        "HTTP/1.1 403 Forbidden\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n",
        body.len()
    );
    let (client, peer) = lifecycle_peer(reply).await.unwrap();
    let error = client.version().await.unwrap_err();
    assert!(matches!(
        error,
        Error::AccessDenied {
            reason: AccessDeniedReason::NotStated,
            ..
        }
    ));
    peer.await.unwrap().unwrap();
}

async fn lifecycle_peer(
    reply: String,
) -> PeerResult<(SabnzbdClient, tokio::task::JoinHandle<PeerResult<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let client = api_client(&format!("http://{}", listener.local_addr()?))?;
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

async fn warning_reply(body: &'static [u8]) -> Result<Vec<Warning>, Error> {
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    client
        .instance()
        .warnings()
        .await
        .map(|result| result.warnings)
}

#[tokio::test]
async fn warnings_decode_severity_and_redact_instance_text() {
    let warnings = warning_reply(include_bytes!(
        "../hand-written/instance-warning-encodings.json"
    ))
    .await
    .unwrap();
    assert_eq!(warnings[0].level, WarningLevel::Warning);
    assert_eq!(warnings[0].logged_at.as_second(), 1_795_384_946);
    assert_eq!(warnings[0].origin, "interface.py444");
    assert_eq!(warnings[1].level, WarningLevel::Critical);
    assert_eq!(
        warnings[2].level,
        WarningLevel::Unrecognized("NOTICE".to_owned())
    );
    for secret in ["rig-warning-secret", "rig-url-secret", "us:pw", KEY] {
        assert!(
            !warnings[0].text.contains(secret),
            "{secret} remained in warning"
        );
    }
    assert!(warnings[0].text.contains("example.test/path?token="));
    let saved = serde_json::to_value(&warnings).unwrap();
    assert_eq!(saved[0]["level"], "warning");
    assert_eq!(saved[2]["level"], "NOTICE");
    assert_eq!(
        serde_json::from_value::<Vec<Warning>>(saved).unwrap(),
        warnings
    );
}

#[tokio::test]
async fn warnings_reject_malformed_timestamp_by_field() {
    let error = warning_reply(include_bytes!(
        "../hand-written/instance-warning-bad-time.json"
    ))
    .await
    .unwrap_err();
    let Error::Deserialization {
        call: Call::InstanceWarnings,
        source,
        ..
    } = error
    else {
        panic!("expected a warning timestamp decoding error");
    };
    assert_eq!(source.message(), "invalid or missing field time");
}
