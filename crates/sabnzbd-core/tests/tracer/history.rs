use crate::support::{KEY, capture, server_for};
use sabnzbd_core::input;
use sabnzbd_core::{
    Call, Credential, DeleteOptions, Error, History, HistoryBulkFilter, HistoryJobStatus,
    HistoryQuery, JobId, NotFoundKind, NzbUpload, PostProcessingLevel, RetryAllOutcome,
    RetryOptions, SabnzbdClient,
};
use serde_json::json;
use std::time::Duration;
use wiremock::{MockServer, ResponseTemplate};

#[tokio::test]
async fn history_delete_all_refuses_blank_search_without_a_request() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    for search in ["", " \t"] {
        let result = async {
            let filter = HistoryBulkFilter::new().search(input::NonBlank::new(search)?);
            client
                .history()
                .delete_all(&filter, &DeleteOptions::new())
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
async fn history_archive_all_refuses_blank_search_without_a_request() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    for search in ["", " \t"] {
        let result = async {
            let filter = HistoryBulkFilter::new().search(input::NonBlank::new(search)?);
            client.history().archive_all(&filter).await
        }
        .await;
        assert!(
            matches!(result, Err(Error::InvalidInput(input)) if input.message() == "expected nonblank text")
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn history_local_rules_send_nothing() {
    type QueryCase = fn() -> Result<HistoryQuery, sabnzbd_core::InvalidInput>;
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let cases: &[(QueryCase, &str)] = &[
        (
            || Ok(HistoryQuery::new().limit(input::list_limit(0)?)),
            "expected a positive limit",
        ),
        (
            || Ok(HistoryQuery::new().categories([input::CategoryFilter::new("a,b")?])),
            "a filter name cannot contain a comma",
        ),
        (
            || Ok(HistoryQuery::new().statuses(input::NonEmpty::new([])?)),
            "expected at least one value",
        ),
        (
            || Ok(HistoryQuery::new().categories(input::NonEmpty::new([])?)),
            "expected at least one value",
        ),
        (
            || Ok(HistoryQuery::new().job_ids(input::NonEmpty::new([])?)),
            "expected at least one value",
        ),
    ];
    for &(query, field) in cases {
        let Err(Error::InvalidInput(input)) =
            async { client.history().list(&query()?).await }.await
        else {
            panic!("expected invalid {field}");
        };
        assert_eq!(input.message(), field);
        let Err(Error::InvalidInput(poll_input)) =
            async { client.history().list_if_changed(&query()?, 1).await }.await
        else {
            panic!("expected invalid {field} when polling");
        };
        assert_eq!(poll_input.message(), field);
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    let nzb = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let query = HistoryQuery::new();
    assert!(matches!(
        nzb.history().list(&query).await,
        Err(Error::NzbKeyNotAllowed {
            call: Call::HistoryList,
            ..
        })
    ));
    assert!(matches!(
        nzb.history().list_if_changed(&query, 1).await,
        Err(Error::NzbKeyNotAllowed {
            call: Call::HistoryListIfChanged,
            ..
        })
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn history_query_last_setter_wins_between_statuses_and_failed_only() {
    let reply = capture("40-history/12-history-nzo-ids.json").unwrap();
    for (query, expected_status, expected_failed_only) in [
        (
            HistoryQuery::new()
                .failed_only()
                .statuses([input::HistoryJobStatus::Completed])
                .job_ids([JobId::new("SABnzbd_nzo_1").unwrap()]),
            Some("Completed"),
            None,
        ),
        (
            HistoryQuery::new()
                .statuses([input::HistoryJobStatus::Completed])
                .failed_only(),
            None,
            Some("1"),
        ),
    ] {
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(reply.clone())).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        client.history().list(&query).await.unwrap();
        let requests = server.received_requests().await.unwrap();
        let [request] = requests.as_slice() else {
            panic!("expected one history list request");
        };
        let params: Vec<(String, String)> = url::form_urlencoded::parse(&request.body)
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(
            params
                .iter()
                .find(|(k, _)| k == "status")
                .map(|(_, v)| v.as_str()),
            expected_status
        );
        assert_eq!(
            params
                .iter()
                .find(|(k, _)| k == "failed_only")
                .map(|(_, v)| v.as_str()),
            expected_failed_only
        );
    }
}

async fn history_reply(body: Vec<u8>) -> Result<History, Error> {
    history_reply_to(&HistoryQuery::new(), body).await
}

async fn history_reply_to(query: &HistoryQuery, body: Vec<u8>) -> Result<History, Error> {
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    client.history().list(query).await
}

#[tokio::test]
async fn history_write_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let api = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let history = api.history();
    for result in [
        async {
            history
                .delete(&input::NonEmpty::new([])?, &DeleteOptions::new())
                .await
        }
        .await,
        async { history.archive(&input::NonEmpty::new([])?).await }.await,
        async { history.mark_completed(&input::NonEmpty::new([])?).await }.await,
    ] {
        assert!(
            matches!(result, Err(Error::InvalidInput(input)) if input.message() == "expected at least one value")
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    for id in [" ", "all", "failed", "completed", "a,b"] {
        assert_eq!(
            JobId::new(id).unwrap_err().message(),
            "expected one nonempty job id, excluding bulk selectors"
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    for (file_name, bytes, field) in [
        (" ", b"nzb".as_slice(), "expected a file name"),
        (
            "retry.nzb",
            b"".as_slice(),
            "expected nonempty file contents",
        ),
    ] {
        assert_eq!(
            NzbUpload::new(file_name, bytes).unwrap_err().message(),
            field
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn history_writes_refuse_nzb_keys_without_sending() {
    let server = MockServer::start().await;
    let nzb = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let nzb_history = nzb.history();
    let job = JobId::new("first").unwrap();
    let jobs = input::NonEmpty::one(job.clone());
    for (call, result) in [
        (
            Call::HistoryDelete,
            nzb_history.delete(&jobs, &DeleteOptions::new()).await,
        ),
        (
            Call::HistoryDeleteAll,
            nzb_history
                .delete_all(&HistoryBulkFilter::new(), &DeleteOptions::new())
                .await,
        ),
        (Call::HistoryArchive, nzb_history.archive(&jobs).await),
        (
            Call::HistoryArchiveAll,
            nzb_history.archive_all(&HistoryBulkFilter::new()).await,
        ),
        (
            Call::HistoryMarkCompleted,
            nzb_history.mark_completed(&jobs).await,
        ),
        (
            Call::HistoryRetry,
            nzb_history
                .retry(&job, &RetryOptions::new())
                .await
                .map(drop),
        ),
        (
            Call::HistoryRetryAll,
            nzb_history.retry_all().await.map(drop),
        ),
        (
            Call::HistoryAbortPostProcessing,
            nzb_history.abort_post_processing(&job).await,
        ),
    ] {
        assert!(
            matches!(result, Err(Error::NzbKeyNotAllowed { call: refused, .. }) if refused == call)
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    let upload = NzbUpload::new("retry.nzb", b"nzb".as_slice()).unwrap();
    assert!(matches!(
        nzb_history
            .retry(&job, &RetryOptions::new().nzb(upload))
            .await,
        Err(Error::NzbKeyNotAllowed {
            call: Call::HistoryRetry,
            ..
        })
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn history_retry_and_abort_map_captured_not_found() {
    for (file, retry) in [
        ("20-errors/51-retry-unknown.json", true),
        ("40-history/28-retry-completed.json", true),
        ("20-errors/52-cancel-pp-unknown.json", false),
        ("40-history/22-cancel-pp-second.json", false),
    ] {
        let (_server, client) = sabnzbd_test_support::instance_for(
            Credential::api_key(KEY),
            sabnzbd_test_support::json_reply(file).unwrap(),
        )
        .await
        .unwrap();
        let history = client.history();
        let job = JobId::new("first").unwrap();
        let error = if retry {
            history.retry(&job, &RetryOptions::new()).await.unwrap_err()
        } else {
            history.abort_post_processing(&job).await.unwrap_err()
        };
        assert!(matches!(
            error,
            Error::NotFound {
                what: NotFoundKind::Job,
                ..
            }
        ));
    }
}

#[tokio::test]
async fn history_retry_all_counts_nulls_and_round_trips() {
    // Hand-written reply based on 40-history/36-retry-all, which has no null entries.
    let body = include_bytes!("../hand-written/history-retry-all-with-failures.json");
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body.as_slice())).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let outcome = client.history().retry_all().await.unwrap();
    let encoded = serde_json::to_value(&outcome).unwrap();
    assert_eq!(
        encoded,
        json!({
            "job_ids": ["bd31b267-2afa-4558-b0dc-ffccccb7914c", KEY],
            "failed": 2
        })
    );
    assert_eq!(
        serde_json::from_value::<RetryAllOutcome>(encoded).unwrap(),
        outcome
    );
}

#[tokio::test]
async fn history_retry_rejects_nested_reply_missing_the_id() {
    // Hand-written malformed variant of 40-history/33-retry-url.
    let body = include_bytes!("../hand-written/history-retry-empty-url-id.json");
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body.as_slice())).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let job = JobId::new("first").unwrap();
    assert!(matches!(
        client.history().retry(&job, &RetryOptions::new()).await,
        Err(Error::Deserialization { call: Call::HistoryRetry, source, .. })
            if source.message().contains("nzo_id")
    ));
}

#[tokio::test]
async fn history_writes_decode_alternate_status_flags() {
    // Hand-written alternatives to the captured boolean flags.
    let accepted = include_bytes!("../hand-written/history-delete-numeric-status.json");
    let retry = include_bytes!("../hand-written/history-retry-string-status.json");
    let refused = include_bytes!("../hand-written/history-abort-string-refusal.json");
    let client_for = |server: &MockServer| {
        SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap()
    };
    let job = JobId::new("first").unwrap();

    let delete_server =
        server_for(ResponseTemplate::new(200).set_body_bytes(accepted.as_slice())).await;
    client_for(&delete_server)
        .history()
        .delete(&input::NonEmpty::one(job.clone()), &DeleteOptions::new())
        .await
        .unwrap();

    let retry_server =
        server_for(ResponseTemplate::new(200).set_body_bytes(retry.as_slice())).await;
    let new_id = client_for(&retry_server)
        .history()
        .retry(&job, &RetryOptions::new())
        .await
        .unwrap()
        .job_id;
    assert_eq!(new_id.as_str(), "e66f36bd-04af-4be1-9383-ef341a1c1f64");

    let abort_server =
        server_for(ResponseTemplate::new(200).set_body_bytes(refused.as_slice())).await;
    assert!(matches!(
        client_for(&abort_server)
            .history()
            .abort_post_processing(&job)
            .await,
        Err(Error::NotFound {
            what: NotFoundKind::Job,
            ..
        })
    ));
}

#[tokio::test]
async fn history_captured_jobs_round_trip() {
    let body = capture("40-history/17-history-post-processing.json").unwrap();
    let captured: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let total = captured["history"]["total_size"].as_str().unwrap();
    let mebibytes = total.strip_suffix(" M").unwrap();
    let (whole, tenths) = mebibytes.split_once('.').unwrap();
    assert_eq!(tenths.len(), 1);
    let tenths_of_mib = format!("{whole}{tenths}").parse::<u64>().unwrap();
    let expected_total_bytes = (tenths_of_mib * (1 << 20) + 5) / 10;

    let history = history_reply(body).await.unwrap();
    assert_eq!(history.total_bytes, expected_total_bytes);
    assert_eq!(history.job_count, 25);
    assert_eq!(history.post_processing_jobs, 3);
    assert_eq!(history.jobs.len(), 4);
    let [first, second, running, failed] = history.jobs.as_slice() else {
        panic!("expected two waiting jobs, one running job and one failed job");
    };
    assert_eq!(first.status, HistoryJobStatus::Waiting);
    assert_eq!(second.status, HistoryJobStatus::Waiting);
    assert_eq!(running.status, HistoryJobStatus::Running);
    assert!(running.post_processing_active);
    assert!(
        running
            .stage_log
            .iter()
            .any(|entry| entry.stage == "Script")
    );
    assert_eq!(failed.status, HistoryJobStatus::Failed);
    assert_eq!(
        failed.post_processing_level,
        Some(PostProcessingLevel::DownloadOnly)
    );
    assert_eq!(failed.size_bytes, Some(0));
    assert!(failed.retryable);
    assert_eq!(
        history,
        serde_json::from_value(serde_json::to_value(&history).unwrap()).unwrap()
    );
}

#[tokio::test]
async fn a_password_or_script_line_that_looks_like_an_empty_marker_is_kept() {
    let body = include_bytes!("../hand-written/history-encodings-and-credentials.json");
    let mut reply = serde_json::from_slice::<serde_json::Value>(body).unwrap();
    let slot = &mut reply["history"]["slots"][0];
    slot["password"] = "None".into();
    slot["script_line"] = "-".into();
    let history = history_reply(serde_json::to_vec(&reply).unwrap())
        .await
        .unwrap();
    assert_eq!(history.jobs[0].password.as_deref(), Some("None"));
    assert_eq!(history.jobs[0].script_last_line.as_deref(), Some("-"));
}

#[tokio::test]
async fn history_decodes_encodings_and_returns_text_as_sent() {
    // Hand-written: captures have no history URL with query credentials, mixed-case status,
    // or exact size beyond the safe floating-point integer range.
    let body = include_bytes!("../hand-written/history-encodings-and-credentials.json");
    let history = history_reply(body.to_vec()).await.unwrap();
    assert_eq!(history.change_counter, u64::MAX);
    assert_eq!(history.total_bytes, 1536);
    assert_eq!(history.month_bytes, 1024);
    let [job, unknown] = history.jobs.as_slice() else {
        panic!("expected both the known and future status cases");
    };
    assert_eq!(job.status, HistoryJobStatus::QuickCheck);
    assert_eq!(
        job.post_processing_level,
        Some(PostProcessingLevel::DownloadOnly)
    );
    assert_eq!(job.size_bytes, Some(9_007_199_254_740_993));
    assert_eq!(job.download_time, Some(Duration::from_secs(10)));
    assert_eq!(job.post_processing_time, None);
    assert_eq!(job.completed_at.as_second(), 1_795_385_010);
    assert_eq!(job.added_at, None);
    assert_eq!(job.report, None);
    assert_eq!(job.completed_folder, None);
    assert_eq!(job.temporary_folder, None);
    assert!(job.archived);
    assert!(!job.post_processing_active);
    assert!(job.retryable);
    assert_eq!(
        job.name,
        "password=job https://example.org/nzb?key=url-secret"
    );
    assert_eq!(job.password.as_deref(), Some("job-password"));
    assert_eq!(
        job.failure_message.as_deref(),
        Some("password=failure-secret held+key&suffix")
    );
    assert_eq!(
        job.script_last_line.as_deref(),
        Some("apikey=script-secret")
    );
    assert_eq!(job.action_line.as_deref(), Some("token=action-secret"));
    assert_eq!(job.stage_log[0].lines, ["password=stage-secret", ""]);
    assert_eq!(
        job.source_url.as_deref(),
        Some("https://user:source-secret@example.org/nzb?key=url-secret")
    );
    assert_eq!(
        job.details_url.as_deref(),
        Some("/held+key&suffix/details?key=details-secret")
    );

    let saved = serde_json::to_value(&history).unwrap();
    let saved_job = &saved["jobs"][0];
    assert_eq!(saved_job["status"], "quick_check");
    assert_eq!(saved_job["download_time_seconds"], 10);
    assert_eq!(saved_job["post_processing_time_seconds"], json!(null));
    assert_eq!(
        saved_job["source_url"],
        "https://user:source-secret@example.org/nzb?key=url-secret"
    );
    assert_eq!(
        unknown.status,
        HistoryJobStatus::Unrecognized("Future state held+key&suffix".into())
    );
    assert_eq!(
        unknown.post_processing_level,
        Some(PostProcessingLevel::Unpack)
    );
    assert_eq!(unknown.size_bytes, Some(12));
    assert_eq!(unknown.post_processing_time, Some(Duration::from_secs(37)));
    assert_eq!(saved["jobs"][1]["status"], "Future state held+key&suffix");
    let restored: History = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), saved);
}

#[tokio::test]
async fn history_rejects_malformed_stage_log_and_unexpected_no_change() {
    // Hand-written: the instance replies in the captures only with string stage actions.
    let bad = include_bytes!("../hand-written/history-bad-stage-log.json");
    for (body, field) in [
        (bad.to_vec(), "stage_log.actions"),
        (
            capture("40-history/13-history-last-update-current.json").unwrap(),
            "history",
        ),
    ] {
        let Err(Error::Deserialization {
            call: Call::HistoryList,
            source,
            ..
        }) = history_reply(body).await
        else {
            panic!("expected deserialization error for {field}");
        };
        assert_eq!(source.message().split_whitespace().last(), Some(field));
    }
}

#[tokio::test]
async fn history_without_stage_logs_changes_nothing_else() {
    let body = capture("40-history/04-history-page.json").unwrap();
    let query = HistoryQuery::new().without_stage_logs();
    let mut expected = history_reply(body.clone()).await.unwrap();
    assert!(expected.jobs.iter().any(|job| !job.stage_log.is_empty()));
    for job in &mut expected.jobs {
        job.stage_log.clear();
    }
    assert_eq!(history_reply_to(&query, body).await.unwrap(), expected);

    // Hand-written: the instance replies in the captures only with string stage actions.
    let bad = include_bytes!("../hand-written/history-bad-stage-log.json");
    let skipped = history_reply_to(&query, bad.to_vec()).await.unwrap();
    assert!(skipped.jobs.iter().all(|job| job.stage_log.is_empty()));
}

#[tokio::test]
async fn history_bytes_preserve_all_significant_digits_in_an_exponent() {
    // Hand-written: no captured history job has a byte count above 2^53.
    let body = include_str!("../hand-written/history-encodings-and-credentials.json")
        .replace("9007199254740993.0", "1.8446744073709551615e19");
    let history = history_reply(body.into_bytes()).await.unwrap();
    assert_eq!(history.jobs[0].size_bytes, Some(u64::MAX));
}
