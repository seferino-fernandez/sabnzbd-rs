use super::calls;
use crate::support::{KEY, assert_no_held_key, capture};
use sabnzbd_core::input;
use sabnzbd_core::{
    Call, Credential, CredentialKind, Error, LocalConfigError, SabnzbdClient, StatusOptions,
};
use serde_json::Value;
use std::{future::Future, pin::Pin, time::Duration};

use wiremock::matchers::{body_bytes, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

type Reply<'a> = Pin<Box<dyn Future<Output = Result<Value, Error>> + Send + 'a>>;

struct Row {
    name: &'static str,
    call: Call,
    credential: CredentialKind,
    form: &'static str,
    capture: &'static str,
    invoke: fn(&SabnzbdClient) -> Reply<'_>,
}

fn credential_reply(client: &SabnzbdClient) -> Reply<'_> {
    Box::pin(async move {
        Ok(serde_json::json!(
            client.check_credential().await?.credential
        ))
    })
}

macro_rules! form_row {
    ($name:literal, $call:ident, $mode:literal, $capture:literal, $form:literal, $handle:ident.$method:ident($($arg:expr),*) $(.$field:ident)?) => {
        form_row!(ApiKey; $name, $call, $mode, $capture, $form, $handle.$method($($arg),*) $(.$field)?)
    };
    ($credential:ident; $name:literal, $call:ident, $mode:literal, $capture:literal, $form:literal, $handle:ident.$method:ident($($arg:expr),*) $(.$field:ident)?) => {
        Row {
            name: $name,
            call: Call::$call,
            credential: CredentialKind::$credential,
            form: concat!("mode=", $mode, "&output=json&apikey=held%2Bkey%26suffix", $form),
            capture: $capture,
            invoke: |client| {
                Box::pin(async move {
                    Ok(serde_json::json!(client.$handle().$method($($arg),*).await? $(.$field)?))
                })
            },
        }
    };
}

const ROWS: &[Row] = &[
    form_row!(
        "instance_status",
        InstanceStatus,
        "status",
        "50-status/01-status.json",
        "",
        instance.status(&StatusOptions::default())
    ),
    form_row!(
        "instance_status_skip_dashboard",
        InstanceStatus,
        "status",
        "50-status/02-status-skip-dashboard.json",
        "&skip_dashboard=1",
        instance.status(&StatusOptions::new().skip_dashboard())
    ),
    form_row!(
        "instance_test_performance",
        InstanceTestPerformance,
        "status",
        "50-status/07-status-calculate-performance.json",
        "&calculate_performance=1",
        instance.test_performance()
    ),
    form_row!(
        "instance_status_orphans_after_performance",
        InstanceStatus,
        "status",
        "50-status/13-status-orphans.json",
        "&skip_dashboard=1",
        instance.status(&StatusOptions::new().skip_dashboard())
    ),
    form_row!(
        "instance_warnings",
        InstanceWarnings,
        "warnings",
        "50-status/09-warnings.json",
        "",
        instance.warnings().warnings
    ),
    form_row!(
        "instance_clear_warnings",
        InstanceClearWarnings,
        "warnings",
        "50-status/11-warnings-clear.json",
        "&name=clear",
        instance.clear_warnings()
    ),
    form_row!(
        "instance_warnings_after_clear",
        InstanceWarnings,
        "warnings",
        "50-status/12-warnings-after-clear.json",
        "",
        instance.warnings().warnings
    ),
    form_row!(
        "instance_log",
        InstanceLog,
        "showlog",
        "70-control/05-showlog.html.gz",
        "",
        instance.log().log
    ),
    form_row!(
        "instance_categories",
        InstanceCategories,
        "get_cats",
        "70-control/03-get-cats.json",
        "",
        instance.categories().categories
    ),
    form_row!(
        "instance_scripts",
        InstanceScripts,
        "get_scripts",
        "70-control/04-get-scripts.json",
        "",
        instance.scripts().scripts
    ),
    form_row!(
        "instance_scripts_without_folder",
        InstanceScripts,
        "get_scripts",
        "00-fresh/11-get-scripts.json",
        "",
        instance.scripts().scripts
    ),
    form_row!(
        "instance_translate",
        InstanceTranslate,
        "translate",
        "70-control/01-translate.json",
        "&value=Paused",
        instance.translate(&input::NonBlank::new("Paused")?)
    ),
    form_row!(
        "instance_translate_unknown",
        InstanceTranslate,
        "translate",
        "70-control/02-translate-unknown.json",
        "&value=No+such+phrase",
        instance.translate(&input::NonBlank::new("No such phrase")?)
    ),
    form_row!(
        "instance_pause_post_processing",
        InstancePausePostProcessing,
        "pause_pp",
        "70-control/28-pause-pp.json",
        "",
        instance.pause_post_processing()
    ),
    form_row!(
        "instance_resume_post_processing",
        InstanceResumePostProcessing,
        "resume_pp",
        "70-control/29-resume-pp.json",
        "",
        instance.resume_post_processing()
    ),
    form_row!(
        "instance_read_rss_feeds",
        InstanceReadRssFeeds,
        "rss_now",
        "70-control/24-rss-now.json",
        "",
        instance.read_rss_feeds()
    ),
    form_row!(
        "instance_scan_watched_folder",
        InstanceScanWatchedFolder,
        "watched_now",
        "70-control/25-watched-now.json",
        "",
        instance.scan_watched_folder()
    ),
    form_row!(
        "instance_reset_quota",
        InstanceResetQuota,
        "reset_quota",
        "70-control/27-reset-quota.json",
        "",
        instance.reset_quota()
    ),
    form_row!(
        "instance_shut_down",
        InstanceShutDown,
        "shutdown",
        "70-control/34-shutdown.json",
        "",
        instance.shut_down()
    ),
    form_row!(
        "instance_restart",
        InstanceRestart,
        "restart",
        "70-control/30-restart.json",
        "",
        instance.restart()
    ),
    form_row!(
        "instance_restart_and_repair_queue",
        InstanceRestartAndRepairQueue,
        "restart_repair",
        "70-control/32-restart-repair.json",
        "",
        instance.restart_and_repair_queue()
    ),
    Row {
        name: "version",
        call: Call::Version,
        credential: CredentialKind::ApiKey,
        form: "mode=version&output=json",
        capture: "00-fresh/01-version.json",
        invoke: |client| {
            Box::pin(async move {
                client
                    .version()
                    .await
                    .map(|result| Value::from(result.version))
            })
        },
    },
    Row {
        name: "auth_api",
        call: Call::CheckCredential,
        credential: CredentialKind::NzbKey,
        form: "mode=auth&output=json&key=held%2Bkey%26suffix",
        capture: "10-gates/03-auth-key-api.json",
        invoke: credential_reply,
    },
    Row {
        name: "auth_nzb",
        call: Call::CheckCredential,
        credential: CredentialKind::NzbKey,
        form: "mode=auth&output=json&key=held%2Bkey%26suffix",
        capture: "10-gates/04-auth-key-nzb.json",
        invoke: credential_reply,
    },
];

async fn check_request_row(row: &'static Row) -> Result<(), String> {
    let server = MockServer::start().await;
    let uri = server.uri();
    let request = Mock::given(method("POST"))
        .and(path("/prefix/api"))
        .and(header("accept-encoding", "gzip"));
    let request = request
        .and(body_bytes(row.form))
        .and(header("content-type", "application/x-www-form-urlencoded"));
    let bytes = if row.capture.starts_with("hand-written/") {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(row.capture),
        )
    } else {
        capture(row.capture)
    };
    let bytes = bytes.map_err(|error| format!("read reply {}: {error}", row.capture))?;
    let response = ResponseTemplate::new(200).set_body_bytes(bytes);
    let response = if row.call == Call::InstanceLog {
        // The capture stores the text compressed. Serve it with its encoding.
        response
            .insert_header("content-encoding", "gzip")
            .insert_header("content-type", "text/html; charset=utf-8")
    } else {
        response
    };
    request
        .and(header(
            "user-agent",
            concat!("test/1 sabnzbd-rs/", env!("CARGO_PKG_VERSION")),
        ))
        .respond_with(response)
        .named(format!("form {}", row.form))
        .expect(1)
        .mount(&server)
        .await;
    let credential = match row.credential {
        CredentialKind::ApiKey => Credential::api_key(KEY),
        CredentialKind::NzbKey => Credential::nzb_key(KEY),
        other => return Err(format!("unhandled test credential {other:?}")),
    };
    let client = SabnzbdClient::builder(format!("{uri}/prefix/api/"), credential)
        .user_agent_product("test/1")
        .build()
        .map_err(|error| format!("build client: {error}"))?;
    let decoded = (row.invoke)(&client).await;
    // Report an unmatched request before the client's resulting HTTP error.
    server.verify().await;
    let decoded = decoded.map_err(|error| format!("invoke client: {error}"))?;
    let requests = server
        .received_requests()
        .await
        .ok_or("mock server did not record requests")?;
    let [received] = requests.as_slice() else {
        return Err(format!("expected one request, got {}", requests.len()));
    };
    assert_eq!(received.url.query(), None);
    assert_no_held_key(received.url.as_str());
    insta::assert_json_snapshot!(row.name, decoded);
    Ok(())
}

#[tokio::test]
async fn request_table() {
    let mut failures = Vec::new();
    for call in Call::ALL {
        // The calls that moved to one row each. Uploads have their own test there.
        let moved =
            calls::ROWS.iter().any(|row| row.call == *call) || *call == Call::QueueAddUpload;
        if !moved && !ROWS.iter().any(|row| row.call == *call) {
            failures.push(format!("missing row for {call}"));
        }
    }
    for row in ROWS {
        // Await each task in order so a row panic becomes a failure for that row.
        let reason = match tokio::spawn(check_request_row(row)).await {
            Ok(Ok(())) => continue,
            Ok(Err(reason)) => reason,
            Err(error) => error.to_string(),
        };
        failures.push(format!("{} ({:?}): {reason}", row.name, row.call));
    }

    assert!(
        failures.is_empty(),
        "request table had {} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn a_credential_hides_its_key_in_debug_output() {
    fn client_contract<T: Send + Sync + Clone>() {}
    fn error_contract<T: std::error::Error + Send + Sync + 'static>() {}
    client_contract::<SabnzbdClient>();
    error_contract::<Error>();
    for (credential, kind) in [
        (Credential::api_key(KEY), CredentialKind::ApiKey),
        (Credential::nzb_key(KEY), CredentialKind::NzbKey),
    ] {
        assert_eq!(credential.kind(), kind);
        assert_eq!(credential.expose(), KEY);
        assert!(format!("{credential:?}").contains("********"));
        assert!(!format!("{credential:?}").contains(KEY));
    }
}

#[test]
fn builder_refuses_invalid_addresses_and_blank_keys() {
    for url in [
        "not a url",
        "ftp://host",
        "http://",
        "https://host/?",
        "http://host/#",
        "http://held-key@host",
        "http://:held-key@host",
        "http://@host",
    ] {
        let Err(Error::LocalConfig(error @ LocalConfigError::InvalidBaseUrl { .. })) =
            SabnzbdClient::builder(url, Credential::api_key(KEY)).build()
        else {
            panic!("accepted or misclassified an invalid base URL");
        };
        assert!(!error.to_string().contains("held-key"));
    }
    for key in ["", " \n\t"] {
        assert!(matches!(
            SabnzbdClient::builder("http://localhost", Credential::nzb_key(key)).build(),
            Err(Error::LocalConfig(LocalConfigError::EmptyKey { .. }))
        ));
    }
}

#[test]
fn builder_refuses_zero_timeouts() {
    let new_builder = || SabnzbdClient::builder("http://localhost", Credential::api_key(KEY));
    for (name, builder) in [
        (
            "request_timeout",
            new_builder().request_timeout(Duration::ZERO),
        ),
        (
            "connect_timeout",
            new_builder().connect_timeout(Duration::ZERO),
        ),
    ] {
        let Err(error) = builder.build() else {
            panic!("builder accepted zero for {name}");
        };
        assert!(
            matches!(&error, Error::LocalConfig(LocalConfigError::InvalidValue { setting, layer: "builder", .. }) if setting == name),
            "{error:?}"
        );
    }
}

#[test]
fn builder_accepts_positive_subsecond_timeouts() {
    let timeout = Duration::from_millis(500);
    SabnzbdClient::builder("http://localhost", Credential::api_key(KEY))
        .request_timeout(timeout)
        .connect_timeout(timeout)
        .build()
        .unwrap();
}
