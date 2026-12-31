//! Inspect request events with a dedicated process-wide subscriber.
mod support;
use sabnzbd_core::{Credential, Error, SabnzbdClient};
use std::{error::Error as _, sync::Arc, time::Duration};
use support::{KEY, client, server_for};
use wiremock::ResponseTemplate;

#[track_caller]
fn assert_no_held_key(text: &str) {
    for form in [KEY, "held%2Bkey%26suffix"] {
        assert!(!text.contains(form), "found held test credential {form}");
    }
}

#[tokio::test]
async fn trace_has_one_event_for_each_request_even_without_headers() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .without_time()
        .with_ansi(false)
        .with_writer(Arc::new(file.as_file().try_clone().unwrap()))
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let refusal =
        r#"{"status":false,"error":"refusal: held+key&suffix; password=unrelated-secret"}"#;
    let server = server_for(ResponseTemplate::new(200).set_body_string(refusal)).await;
    let refused = client(&server.uri())
        .unwrap()
        .check_credential()
        .await
        .unwrap_err();
    assert!(matches!(refused, Error::InstanceFailure(_)));

    let slow = server_for(
        ResponseTemplate::new(200)
            .set_body_string(r#"{"auth":"apikey"}"#)
            .set_delay(Duration::from_secs(5)),
    )
    .await;
    let impatient = SabnzbdClient::builder(slow.uri(), Credential::api_key(KEY))
        .request_timeout(Duration::from_millis(300))
        .build()
        .unwrap();
    let error = impatient.check_credential().await.unwrap_err();
    assert!(
        matches!(&error, Error::Transport(detail) if detail.is_timeout() && !detail.is_connect())
    );
    assert!(error.outcome_unknown());
    let text = error.to_string();
    assert!(text.contains(&slow.uri()));
    assert_no_held_key(&text);
    assert_no_held_key(&error.source().unwrap().to_string());
    assert_eq!(slow.received_requests().await.unwrap().len(), 1);
    assert_no_held_key(&format!("{refused:?}"));
    let logs = std::fs::read_to_string(file.path()).unwrap();
    assert_no_held_key(&logs);
    assert!(!logs.contains("unrelated-secret"));
    assert!(!logs.contains("refusal:"));
    let events: Vec<_> = logs
        .lines()
        .filter(|line| line.contains("sabnzbd_core::"))
        .collect();
    assert_eq!(events.len(), 2, "{logs}");
    for line in &events {
        assert!(
            line.contains("DEBUG")
                && line.contains("call=\"auth\"")
                && line.contains("elapsed_ms="),
            "{line}"
        );
    }
    assert!(events[0].contains("status=200"));
    assert!(!events[1].contains("status="));
}
