//! What the client makes of HTTP statuses, redirects, large replies and unreadable fields.

use crate::support::{KEY, client, server_for};
use sabnzbd_core::{
    AccessDeniedReason, Call, Credential, CredentialKind, Error, SabnzbdClient, VersionResult,
};
use wiremock::ResponseTemplate;

async fn version(reply: ResponseTemplate) -> Result<VersionResult, Error> {
    let server = server_for(reply).await;
    client(&server.uri())?.version().await
}

async fn check_credential(reply: &str) -> Result<CredentialKind, Error> {
    let server = server_for(ResponseTemplate::new(200).set_body_string(reply)).await;
    let checked = client(&server.uri())?.check_credential().await?;
    Ok(checked.credential)
}

#[tokio::test]
async fn a_reply_that_holds_the_key_text_is_returned_as_sent() {
    let reply = ResponseTemplate::new(200).set_body_string(r#"{"version":"5.1.3"}"#);
    let server = server_for(reply).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key("5.1"))
        .build()
        .unwrap();
    assert_eq!(client.version().await.unwrap().version, "5.1.3");
}

#[tokio::test]
async fn the_instance_names_the_kind_of_the_key() {
    for (reply, kind) in [
        (r#"{"auth":"apikey"}"#, CredentialKind::ApiKey),
        (r#"{"auth":"nzbkey"}"#, CredentialKind::NzbKey),
    ] {
        assert_eq!(check_credential(reply).await.unwrap(), kind);
    }
    assert!(matches!(
        check_credential(r#"{"auth":"badkey"}"#).await,
        Err(Error::AccessDenied {
            reason: AccessDeniedReason::KeyIncorrect,
            ..
        })
    ));
}

#[tokio::test]
async fn an_unreadable_version_or_key_kind_is_named() {
    let mut errors = Vec::new();
    for (reply, message) in [
        (
            r#"{"version":{"password":"secret"}}"#,
            "invalid field version",
        ),
        (r#"["5.1.3"]"#, "invalid field version"),
        ("{}", "missing field version"),
    ] {
        let reply = ResponseTemplate::new(200).set_body_string(reply);
        let error = version(reply).await.unwrap_err();
        errors.push((error, Call::Version, message));
    }
    for (reply, message) in [
        (r#"{"auth":["secret"]}"#, "invalid field auth"),
        (r#"{"auth":"other"}"#, "invalid field auth"),
        ("{}", "missing field auth"),
    ] {
        let error = check_credential(reply).await.unwrap_err();
        errors.push((error, Call::CheckCredential, message));
    }
    for (error, expected, message) in errors {
        assert!(error.outcome_unknown());
        let Error::Deserialization { call, source, .. } = error else {
            panic!("expected {message}, got {error}");
        };
        assert_eq!((call, source.message()), (expected, message));
    }
}

#[tokio::test]
async fn an_http_error_is_reported_before_the_body_is_read() {
    for (status, may_have_run) in [
        (201, true),
        (400, false),
        (401, false),
        (404, false),
        (405, false),
        (408, true),
        (413, false),
        (429, true),
        (500, true),
        (502, true),
        (503, true),
    ] {
        let reply = ResponseTemplate::new(status).set_body_string(r#"{"version":{}}"#);
        let error = version(reply).await.unwrap_err();
        assert_eq!(error.outcome_unknown(), may_have_run, "HTTP {status}");
        assert!(
            matches!(error, Error::UnexpectedHttpStatus { status: actual, .. } if status == actual)
        );
    }
}

/// The texts of all refusals are tested in `src/transport.rs`.
#[tokio::test]
async fn http_403_says_which_key_was_refused_and_why() {
    for (body, expected, hint) in [
        (
            "API Key Required",
            AccessDeniedReason::KeyRequired,
            "nzb key",
        ),
        ("", AccessDeniedReason::NotStated, "version()"),
    ] {
        let reply = ResponseTemplate::new(403).set_body_string(body);
        let error = version(reply).await.unwrap_err();
        assert!(!error.outcome_unknown());
        assert!(error.to_string().contains(hint), "{error}");
        assert!(
            matches!(&error, Error::AccessDenied { reason, kind: CredentialKind::NzbKey, .. } if *reason == expected),
            "{error}"
        );
    }
}

#[tokio::test]
async fn a_redirect_is_not_followed_and_its_location_is_masked_and_cut() {
    let start = "https://host/";
    let long = format!("{start}{}", "a".repeat(9000));
    let cut = format!("{start}{}", "a".repeat(8192 - start.len()));
    for (location, expected) in [
        (
            "/other?apikey=held%2Bkey%26suffix".to_owned(),
            "/other?apikey=********",
        ),
        (
            format!("https://user:pass@host:8443/{KEY}/jane@example?i=42&r=token#anchor"),
            "https://********@host:8443/********/jane@example?i=********&r=********#anchor",
        ),
        (
            "https://host/held%2Bkey%26suffix".to_owned(),
            sabnzbd_core::MASKED_VALUE,
        ),
        (long, &cut),
    ] {
        let reply = ResponseTemplate::new(307).insert_header("location", location);
        let error = version(reply).await.unwrap_err();
        assert!(!error.outcome_unknown());
        assert_eq!(
            error.to_string(),
            format!("redirected (http 307) to {expected}")
        );
        assert!(
            matches!(&error, Error::Redirected { status: 307, location: Some(url), .. } if url == expected)
        );
    }
}

/// The compressed reply is a version object followed by spaces, 64 MiB plus one byte in total.
#[tokio::test]
async fn a_reply_over_64_mib_is_refused_also_when_it_was_compressed() {
    let compressed = include_bytes!("oversized-version.json.gz").as_slice();
    for reply in [
        ResponseTemplate::new(200).set_body_bytes(vec![b'x'; 67_108_865]),
        ResponseTemplate::new(200)
            .insert_header("content-encoding", "gzip")
            .set_body_bytes(compressed),
    ] {
        let error = version(reply).await.unwrap_err();
        assert!(matches!(
            error,
            Error::ReplyTooLarge {
                call: Call::Version,
                limit: 67_108_864,
                ..
            }
        ));
        assert!(error.outcome_unknown());
        assert_eq!(
            error.to_string(),
            "version reply exceeds the 67108864 byte limit"
        );
    }
}
