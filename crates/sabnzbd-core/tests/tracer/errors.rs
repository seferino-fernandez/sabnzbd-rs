use crate::support::{KEY, assert_no_held_key, capture, client, server_for};
use sabnzbd_core::{AccessDeniedReason, Call, CredentialKind, Error, NotFoundKind};
use wiremock::ResponseTemplate;

async fn version_reply(status: u16, body: Vec<u8>) -> Result<sabnzbd_core::VersionResult, Error> {
    let (_server, client) = sabnzbd_test_support::instance_for(
        sabnzbd_core::Credential::nzb_key(KEY),
        ResponseTemplate::new(status).set_body_bytes(body),
    )
    .await?;
    client.version().await
}

macro_rules! fixed_failure {
    ($name:ident, $capture:literal, $pattern:pat) => {
        #[tokio::test]
        async fn $name() {
            let error = version_reply(200, capture($capture).unwrap())
                .await
                .unwrap_err();
            assert!(!error.outcome_unknown());
            assert!(matches!(error, $pattern), "{error}");
        }
    };
}

fixed_failure!(
    locked,
    "90-config-locked/02-set-config.json",
    Error::InstanceConfigLocked
);
fixed_failure!(
    job_missing,
    "20-errors/51-retry-unknown.json",
    Error::NotFound {
        what: NotFoundKind::Job,
        ..
    }
);
fixed_failure!(
    setting_missing,
    "20-errors/64-set-config-unknown-section.json",
    Error::NotFound {
        what: NotFoundKind::Setting,
        ..
    }
);
fixed_failure!(
    path_missing,
    "20-errors/73-addlocalfile-missing-file.json",
    Error::NotFound {
        what: NotFoundKind::NzbPath,
        ..
    }
);
fixed_failure!(
    unsupported,
    "20-errors/01-unknown-mode.json",
    Error::Unsupported {
        call: Call::Version,
        ..
    }
);

fn assert_denied(error: &Error, expected: AccessDeniedReason) {
    assert!(!error.outcome_unknown());
    assert!(error.to_string().contains("nzb key"));
    if expected == AccessDeniedReason::NotStated {
        assert!(error.to_string().contains("version()"));
    }
    assert!(
        matches!(error, Error::AccessDenied { reason, kind: CredentialKind::NzbKey, .. } if *reason == expected)
    );
}

#[tokio::test]
async fn key_required() {
    assert_denied(
        &version_reply(403, capture("10-gates/07-empty-key.html").unwrap())
            .await
            .unwrap_err(),
        AccessDeniedReason::KeyRequired,
    );
}

#[tokio::test]
async fn key_incorrect() {
    assert_denied(
        &version_reply(403, capture("10-gates/08-wrong-key.html").unwrap())
            .await
            .unwrap_err(),
        AccessDeniedReason::KeyIncorrect,
    );
}

#[tokio::test]
async fn hostname_refused() {
    assert_denied(
        &version_reply(
            403,
            capture("10-gates/24-host-not-whitelisted.html").unwrap(),
        )
        .await
        .unwrap_err(),
        AccessDeniedReason::HostnameVerificationFailed,
    );
}

#[tokio::test]
async fn external_access_refused() {
    assert_denied(
        &version_reply(403, capture("10-gates/29-forwarded-external.html").unwrap())
            .await
            .unwrap_err(),
        AccessDeniedReason::ExternalAccessDenied,
    );
}

#[tokio::test]
async fn other_denials() {
    assert_denied(
        &version_reply(403, Vec::new()).await.unwrap_err(),
        AccessDeniedReason::NotStated,
    );
    // The trailing newline makes this a different body from the fixed denial.
    assert_denied(
        &version_reply(
            403,
            include_bytes!("../hand-written/unknown-denial.txt").to_vec(),
        )
        .await
        .unwrap_err(),
        AccessDeniedReason::NotStated,
    );
}

#[tokio::test]
async fn bad_candidate_key() {
    let server = server_for(
        ResponseTemplate::new(200)
            .set_body_bytes(capture("10-gates/05-auth-key-bad.json").unwrap()),
    )
    .await;
    let error = client(&server.uri())
        .unwrap()
        .check_credential()
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        Error::AccessDenied {
            reason: AccessDeniedReason::KeyIncorrect,
            ..
        }
    ));
}

#[tokio::test]
async fn unknown_refusals_redact_before_applying_the_byte_bound() {
    let fixture = include_str!("../hand-written/refusal.json");
    let long = fixture.replace("refusal:", &format!("{} refusal:", "é".repeat(4200)));
    for body in [fixture, long.as_str()] {
        let error = version_reply(200, body.as_bytes().to_vec())
            .await
            .unwrap_err();
        let text = error.to_string();
        assert_no_held_key(&text);
        assert!(!text.contains("unrelated-secret"));
        let Error::InstanceFailure(detail) = error else {
            panic!("expected instance refusal");
        };
        assert_eq!(detail.call(), Call::Version);
        let message = detail.message().unwrap();
        if body == fixture {
            assert_eq!(
                message,
                "refusal: ********; password=******** see https://********@host:8080/path?id=********&i=********"
            );
        } else {
            assert_eq!(message.len(), 8192);
        }
    }
    let error = version_reply(200, capture("20-errors/75-addurl-not-http.json").unwrap())
        .await
        .unwrap_err();
    assert!(matches!(error, Error::InstanceFailure(detail) if detail.message().is_none()));
}

#[tokio::test]
async fn http_status_precedes_body_decoding() {
    let invalid = include_bytes!("../hand-written/bad-version.json");
    for (status, acted) in [(404, false), (201, true), (400, false), (503, true)] {
        let error = version_reply(status, invalid.to_vec()).await.unwrap_err();
        assert_eq!(error.outcome_unknown(), acted);
        assert!(
            matches!(error, Error::UnexpectedHttpStatus { status: actual, .. } if status == actual)
        );
    }
}

#[tokio::test]
async fn http_status_determines_whether_the_instance_outcome_unknown() {
    for (status, acted) in [
        (400, false),
        (401, false),
        (404, false),
        (405, false),
        (408, true),
        (413, false),
        (429, true),
        (500, true),
        (502, true),
    ] {
        let error = version_reply(status, Vec::new()).await.unwrap_err();
        assert_eq!(error.outcome_unknown(), acted, "HTTP {status}");
    }
}

fn assert_decode_error(error: &Error, expected_call: Call, message: &str) {
    assert!(error.outcome_unknown());
    let actual = if let Error::Deserialization { call, source, .. } = error {
        Some((*call, source.message()))
    } else {
        None
    };
    assert_eq!(actual, Some((expected_call, message)), "{error}");
}

fn assert_oversized_version_reply(error: &Error) {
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

#[tokio::test]
async fn oversized_plain_reply_is_refused() {
    let error = version_reply(200, vec![b'x'; 67_108_865])
        .await
        .unwrap_err();
    assert_oversized_version_reply(&error);
}

#[tokio::test]
async fn oversized_gzip_reply_is_refused_after_decoding() {
    // A version object followed by spaces, 64 MiB plus one byte in total.
    let gzip = include_bytes!("../hand-written/oversized-version.json.gz");
    let server = server_for(
        ResponseTemplate::new(200)
            .insert_header("content-encoding", "gzip")
            .set_body_bytes(gzip.as_slice()),
    )
    .await;
    let error = client(&server.uri()).unwrap().version().await.unwrap_err();
    assert_oversized_version_reply(&error);
}

#[tokio::test]
async fn version_decode_errors_name_the_field() {
    for (body, message) in [
        (
            include_str!("../hand-written/bad-version.json"),
            "invalid field version",
        ),
        (
            include_str!("../hand-written/version-array.json"),
            "invalid field version",
        ),
        (
            include_str!("../hand-written/missing-reply-field.json"),
            "missing field version",
        ),
    ] {
        let error = version_reply(200, body.as_bytes().to_vec())
            .await
            .unwrap_err();
        assert_decode_error(&error, Call::Version, message);
    }
}

#[tokio::test]
async fn credential_decode_errors_name_the_field() {
    for (body, message) in [
        (
            include_str!("../hand-written/bad-auth.json"),
            "invalid field auth",
        ),
        (
            include_str!("../hand-written/auth-array.json"),
            "invalid field auth",
        ),
        (
            include_str!("../hand-written/missing-reply-field.json"),
            "missing field auth",
        ),
    ] {
        let server = server_for(ResponseTemplate::new(200).set_body_string(body)).await;
        let error = client(&server.uri())
            .unwrap()
            .check_credential()
            .await
            .unwrap_err();
        assert_decode_error(&error, Call::CheckCredential, message);
    }
}

#[tokio::test]
async fn delete_files_without_status_names_the_missing_flag() {
    use sabnzbd_core::{Credential, JobFileId, JobId, SabnzbdClient, input::NonEmpty};

    let body = include_str!("../hand-written/delete-files-missing-status.json");
    let server = server_for(ResponseTemplate::new(200).set_body_string(body)).await;
    let error = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap()
        .queue()
        .delete_files(
            &JobId::new("job").unwrap(),
            &NonEmpty::one(JobFileId::new("file").unwrap()),
        )
        .await
        .unwrap_err();
    assert_decode_error(&error, Call::QueueDeleteFiles, "missing field status");
}

#[tokio::test]
async fn non_json_reply_reports_the_parser_position() {
    let error = version_reply(200, capture("10-gates/07-empty-key.html").unwrap())
        .await
        .unwrap_err();
    // The body has no JSON field. The diagnostic carries only the parser position.
    assert_decode_error(&error, Call::Version, "invalid json at line 1 column 1");
}
