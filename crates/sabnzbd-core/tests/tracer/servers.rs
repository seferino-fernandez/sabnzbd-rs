use crate::support::{KEY, capture, server_for};
use jiff::civil::Date;
use sabnzbd_core::input;
use sabnzbd_core::{
    Call, CertificateVerification, Credential, Error, NotFoundKind, Outcome, SabnzbdClient,
    ServerStatistics, ServerTest,
};
use std::{future::Future, pin::Pin};
use wiremock::{MockServer, ResponseTemplate};

fn api_client(server: &MockServer) -> Result<SabnzbdClient, Error> {
    SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()
}

type Refusal<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

#[tokio::test]
async fn server_and_orphan_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let client = api_client(&server).unwrap();
    let servers = client.servers();
    let jobs = client.orphaned_jobs();
    for blank in ["", " \t\n"] {
        let cases: [(&str, Refusal<'_>); 5] = [
            (
                "host",
                Box::pin(async {
                    servers
                        .test(&ServerTest::new(input::NonBlank::new(blank)?))
                        .await
                        .map(drop)
                }),
            ),
            (
                "server",
                Box::pin(async {
                    servers
                        .test(
                            &ServerTest::new(input::NonBlank::new("news")?)
                                .saved_password_of(input::NonBlank::new(blank)?),
                        )
                        .await
                        .map(drop)
                }),
            ),
            (
                "name",
                Box::pin(async { servers.unblock(&input::NonBlank::new(blank)?).await }),
            ),
            (
                "folder",
                Box::pin(async { jobs.delete(&input::NonBlank::new(blank)?).await }),
            ),
            (
                "folder",
                Box::pin(async { jobs.retry(&input::NonBlank::new(blank)?).await }),
            ),
        ];
        for (field, call) in cases {
            assert!(
                matches!(call.await, Err(Error::InvalidInput(input)) if input.message() == "expected nonblank text")
            );
            assert!(
                server.received_requests().await.unwrap().is_empty(),
                "{field}"
            );
        }
    }
    let withheld: sabnzbd_core::Secret = serde_json::from_str(r#""**********""#).unwrap();
    for (secret, expected) in [
        (
            sabnzbd_core::Secret::from("*"),
            "an all-asterisk password cannot be used",
        ),
        (
            sabnzbd_core::Secret::from("**********"),
            "an all-asterisk password cannot be used",
        ),
        (withheld, "expected an available secret"),
    ] {
        let result = async {
            let password: sabnzbd_core::ServerPassword = secret.try_into()?;
            let password: input::ServerPassword = password;
            servers
                .test(&ServerTest::new(input::NonBlank::new("news")?).password(password))
                .await
        }
        .await;
        assert!(matches!(result, Err(Error::InvalidInput(input)) if input.message() == expected));
        assert!(
            server.received_requests().await.unwrap().is_empty(),
            "{expected}"
        );
    }
}

#[tokio::test]
async fn server_test_sends_space_padded_asterisks_verbatim() {
    let server = server_for(
        ResponseTemplate::new(200)
            .set_body_bytes(capture("60-config/60-test-server.json").unwrap()),
    )
    .await;
    let password = sabnzbd_core::Secret::from(" ********** ")
        .try_into()
        .unwrap();
    api_client(&server)
        .unwrap()
        .servers()
        .test(&ServerTest::new(input::NonBlank::new("news").unwrap()).password(password))
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    let [request] = requests.as_slice() else {
        panic!("expected one server test")
    };
    let supplied = url::form_urlencoded::parse(&request.body).find(|(key, _)| key == "password");
    assert_eq!(
        supplied.as_ref().map(|(_, value)| value.as_ref()),
        Some(" ********** ")
    );
}

#[tokio::test]
async fn server_and_orphan_calls_refuse_nzb_keys() {
    let server = MockServer::start().await;
    let client = crate::support::client(&server.uri()).unwrap();
    let servers = client.servers();
    let jobs = client.orphaned_jobs();
    for (result, call) in [
        (
            servers.statistics().await.map(drop),
            Call::ServersStatistics,
        ),
        (
            servers
                .test(&ServerTest::new(input::NonBlank::new("news").unwrap()))
                .await
                .map(drop),
            Call::ServersTest,
        ),
        (
            servers
                .unblock(&input::NonBlank::new("news").unwrap())
                .await,
            Call::ServersUnblock,
        ),
        (servers.disconnect().await, Call::ServersDisconnect),
        (
            jobs.delete(&input::NonBlank::new("folder").unwrap()).await,
            Call::OrphanedJobsDelete,
        ),
        (jobs.delete_all().await, Call::OrphanedJobsDeleteAll),
        (
            jobs.retry(&input::NonBlank::new("folder").unwrap()).await,
            Call::OrphanedJobsRetry,
        ),
        (jobs.retry_all().await, Call::OrphanedJobsRetryAll),
    ] {
        assert!(
            matches!(result, Err(Error::NzbKeyNotAllowed { call: refused, .. }) if refused == call)
        );
        assert!(
            server.received_requests().await.unwrap().is_empty(),
            "{call:?}"
        );
    }
}

#[tokio::test]
async fn server_test_reports_config_lock_before_outcome() {
    let response = ResponseTemplate::new(200)
        .set_body_bytes(capture("90-config-locked/08-config-test-server.json").unwrap());
    let server = server_for(response).await;
    let result = api_client(&server)
        .unwrap()
        .servers()
        .test(&ServerTest::new(input::NonBlank::new("fakenews").unwrap()).port(1119))
        .await;
    assert!(matches!(result, Err(Error::InstanceConfigLocked)));
}

#[tokio::test]
async fn orphaned_single_folder_calls_report_job_not_found() {
    for (retry, fixture) in [
        (false, "20-errors/58-status-delete-orphan-traversal.json"),
        (true, "20-errors/32-status-add-orphan-no-value.json"),
    ] {
        let response = ResponseTemplate::new(200).set_body_bytes(capture(fixture).unwrap());
        let server = server_for(response).await;
        let client = api_client(&server).unwrap();
        let jobs = client.orphaned_jobs();
        let result = if retry {
            jobs.retry(&input::NonBlank::new("../outside").unwrap())
                .await
        } else {
            jobs.delete(&input::NonBlank::new("../outside").unwrap())
                .await
        };
        assert!(matches!(
            result,
            Err(Error::NotFound {
                what: NotFoundKind::Job,
                ..
            })
        ));
    }
}

#[tokio::test]
async fn server_statistics_decodes_articles_success_and_articles_failed() {
    let captured = capture("50-status/08-server-stats.json").unwrap();
    // Hand-written alternate reply for the upstream field rename and numeric strings.
    let renamed = include_bytes!("../hand-written/server-statistics-articles-failed.json");
    let mut decoded = Vec::new();
    for raw in [captured.as_slice(), renamed.as_slice()] {
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(raw)).await;
        let model = api_client(&server)
            .unwrap()
            .servers()
            .statistics()
            .await
            .unwrap();
        let date: Date = "2026-11-22".parse().unwrap();
        assert_eq!(
            model.servers.keys().collect::<Vec<_>>(),
            ["deadnews", "fakenews"]
        );
        assert_eq!(model.servers["fakenews"].daily_bytes[&date], 3_725_147);
        assert_eq!(model.servers["fakenews"].articles_tried[&date], 106);
        assert_eq!(model.servers["fakenews"].articles_failed[&date], 22);
        let json = serde_json::to_value(&model).unwrap();
        assert_eq!(
            json["servers"]["fakenews"]["articles_failed"]["2026-11-22"],
            22
        );
        assert_eq!(
            serde_json::from_value::<ServerStatistics>(json).unwrap(),
            model
        );
        decoded.push(model);
    }
    let [original, alternate] = decoded.as_slice() else {
        panic!("expected both statistics replies")
    };
    assert_eq!(original, alternate);
}

#[tokio::test]
async fn server_statistics_decodes_each_period_independently() {
    // Hand-written reply follows the root and server object shape of captures/50-status/08-server-stats.json.
    let reply = include_bytes!("../hand-written/server-statistics-distinct-periods.json");
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(reply.as_slice())).await;
    let model = api_client(&server)
        .unwrap()
        .servers()
        .statistics()
        .await
        .unwrap();

    assert_eq!(model.total_bytes, 101);
    assert_eq!(model.day_bytes, 202);
    assert_eq!(model.week_bytes, 303);
    assert_eq!(model.month_bytes, 404);

    let news = &model.servers["fakenews"];
    assert_eq!(news.total_bytes, 1001);
    assert_eq!(news.day_bytes, 2002);
    assert_eq!(news.week_bytes, 3003);
    assert_eq!(news.month_bytes, 4004);
}

#[tokio::test]
async fn failed_server_test_returns_the_message_as_sent() {
    // Hand-written reply with credentials in a message the news server can influence.
    let reply = include_bytes!("../hand-written/server-test-message-credentials.json");
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(reply.as_slice())).await;
    let options = ServerTest::new(input::NonBlank::new("news").unwrap()).password(
        sabnzbd_core::Secret::from("supplied-secret")
            .try_into()
            .unwrap(),
    );
    assert!(!format!("{options:?}").contains("supplied-secret"));
    let model = api_client(&server)
        .unwrap()
        .servers()
        .test(&options)
        .await
        .unwrap();
    assert!(!model.passed);
    assert_eq!(
        model.message.as_deref(),
        Some(
            "password=server-password supplied by held+key&suffix at https://host/news?key=hidden"
        )
    );
    let json = serde_json::to_value(&model).unwrap();
    assert_eq!(serde_json::from_value::<Outcome>(json).unwrap(), model);
}

#[test]
fn certificate_verification_uses_plain_json_strings() {
    for (wire, expected, json) in [
        ("DISABLED", CertificateVerification::Disabled, "disabled"),
        ("Minimal", CertificateVerification::Minimal, "minimal"),
        ("medium", CertificateVerification::Medium, "medium"),
        ("sTrIcT", CertificateVerification::Strict, "strict"),
        (
            "future",
            CertificateVerification::Unrecognized("future".into()),
            "future",
        ),
    ] {
        let parsed: CertificateVerification =
            serde_json::from_value(serde_json::json!(wire)).unwrap();
        assert_eq!(parsed, expected);
        let encoded = serde_json::to_value(parsed).unwrap();
        assert_eq!(encoded, json);
        assert_eq!(
            serde_json::from_value::<CertificateVerification>(encoded).unwrap(),
            expected
        );
    }
}
