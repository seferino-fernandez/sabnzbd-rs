use crate::support::{KEY, capture, server_for};
use jiff::SignedDuration;
use sabnzbd_core::input;
use sabnzbd_core::{
    AddOptions, Call, CategoryName, Credential, DeleteOptions, Error, FileMove, JobFile, JobFileId,
    JobFileStatus, JobFilesPage, JobId, NotFoundKind, NzbUpload, OnFinishAction,
    PostProcessingLevel, Priority, Queue, QueueDeleteAll, QueueJobStatus, QueueQuery, QueueSortKey,
    QueueStatus, SabnzbdClient, SortDirection,
};
use serde_json::{Value, json};
use std::{future::Future, num::NonZeroUsize, pin::Pin, time::Duration};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_bytes, method, path},
};

#[tokio::test]
async fn queue_delete_all_refuses_blank_search_without_a_request() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    for search in ["", " \t"] {
        let result = async {
            let options = QueueDeleteAll::new().search(input::NonBlank::new(search)?);
            client.queue().delete_all(&options).await
        }
        .await;
        assert!(
            matches!(result, Err(Error::InvalidInput(input)) if input.message() == "expected nonblank text")
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn queue_control_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    for (result, field) in [
        (
            async { queue.pause_for(Duration::ZERO.try_into()?).await }.await,
            "expected a positive number of whole minutes",
        ),
        (
            async { queue.pause_for(Duration::from_secs(61).try_into()?).await }.await,
            "expected a positive number of whole minutes",
        ),
        (
            async { queue.pause_for(Duration::new(60, 1).try_into()?).await }.await,
            "expected a positive number of whole minutes",
        ),
        (
            async { queue.set_speed_limit(0.try_into()?).await }.await,
            "expected more than 100 bytes per second",
        ),
        (
            async { queue.set_speed_limit(100.try_into()?).await }.await,
            "expected more than 100 bytes per second",
        ),
        (
            async { queue.pause_jobs(&input::NonEmpty::new([])?).await }.await,
            "expected at least one value",
        ),
        (
            async { queue.resume_jobs(&input::NonEmpty::new([])?).await }.await,
            "expected at least one value",
        ),
    ] {
        assert!(matches!(result, Err(Error::InvalidInput(input)) if input.message() == field));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn nzb_key_cannot_control_the_queue() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    let jobs = [JobId::new("opaque-id").unwrap()];
    for (result, expected) in [
        (queue.pause().await, Call::QueuePause),
        (queue.resume().await, Call::QueueResume),
        (
            queue
                .pause_for(Duration::from_secs(60).try_into().unwrap())
                .await,
            Call::QueuePauseFor,
        ),
        (
            queue.set_speed_limit(101.try_into().unwrap()).await,
            Call::QueueSetSpeedLimit,
        ),
        (
            queue.set_speed_limit_percent(50.try_into().unwrap()).await,
            Call::QueueSetSpeedLimitPercent,
        ),
        (queue.clear_speed_limit().await, Call::QueueClearSpeedLimit),
        (
            queue
                .sort(QueueSortKey::Name, SortDirection::Ascending)
                .await,
            Call::QueueSort,
        ),
        (
            queue
                .set_on_finish_action(input::OnFinishAction::StandbyMachine)
                .await,
            Call::QueueSetOnFinishAction,
        ),
        (
            queue.clear_on_finish_action().await,
            Call::QueueClearOnFinishAction,
        ),
        (
            queue
                .pause_jobs(&input::NonEmpty::new(jobs.iter().cloned()).unwrap())
                .await,
            Call::QueuePauseJobs,
        ),
        (
            queue
                .resume_jobs(&input::NonEmpty::new(jobs.iter().cloned()).unwrap())
                .await,
            Call::QueueResumeJobs,
        ),
    ] {
        assert!(matches!(result, Err(Error::NzbKeyNotAllowed { call, .. }) if call == expected));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn queue_config_lock_refusals_use_captured_replies() {
    let server = MockServer::start().await;
    for (form, reply) in [
        (
            "mode=config&output=json&apikey=held%2Bkey%26suffix&name=set_pause&value=5",
            "90-config-locked/07-config-set-pause.json",
        ),
        (
            "mode=config&output=json&apikey=held%2Bkey%26suffix&name=speedlimit&value=204800",
            "90-config-locked/06-config-speedlimit.json",
        ),
        (
            "mode=config&output=json&apikey=held%2Bkey%26suffix&name=speedlimit&value=50%25",
            "90-config-locked/06-config-speedlimit.json",
        ),
        (
            "mode=config&output=json&apikey=held%2Bkey%26suffix&name=speedlimit&value=0",
            "90-config-locked/06-config-speedlimit.json",
        ),
    ] {
        Mock::given(method("POST"))
            .and(body_bytes(form))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(capture(reply).unwrap()))
            .expect(1)
            .mount(&server)
            .await;
    }
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    for result in [
        queue
            .pause_for(Duration::from_secs(300).try_into().unwrap())
            .await,
        queue.set_speed_limit(204_800.try_into().unwrap()).await,
        queue.set_speed_limit_percent(50.try_into().unwrap()).await,
        queue.clear_speed_limit().await,
    ] {
        assert!(matches!(result, Err(Error::InstanceConfigLocked)));
    }
}

async fn list_reply(body: &[u8], key: &str) -> Result<Queue, Error> {
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(key)).build()?;
    client.queue().list(&QueueQuery::default()).await
}

#[tokio::test]
async fn future_dates_and_an_overspent_quota_are_negative() {
    let future = list_reply(
        &capture("67-odd-values/01-queue-future-date.json").unwrap(),
        KEY,
    )
    .await
    .unwrap();
    let two_days_ahead = Some(SignedDuration::from_hours(-48));
    assert_eq!(future.jobs[0].average_age, two_days_ahead);
    let json = serde_json::to_value(&future).unwrap();
    assert_eq!(json["jobs"][0]["average_age_seconds"], -172_800);
    assert_eq!(serde_json::from_value::<Queue>(json).unwrap(), future);

    let overspent = list_reply(
        &capture("67-odd-values/03-queue-overspent-quota.json").unwrap(),
        KEY,
    )
    .await
    .unwrap();
    assert_eq!(overspent.quota_bytes, Some(100 * 1024));
    assert_eq!(overspent.quota_left_bytes, Some(-110 * 1024));
}

#[tokio::test]
async fn a_quota_setting_of_minus_one_follows_have_quota() {
    let mut reply = serde_json::from_slice::<Value>(NO_PAUSE).unwrap();
    reply["queue"]["quota"] = "-1 B".into();
    reply["queue"]["left_quota"] = "-3.0 MB".into();
    let queue = list_reply(&serde_json::to_vec(&reply).unwrap(), KEY)
        .await
        .unwrap();
    assert_eq!((queue.quota_bytes, queue.quota_left_bytes), (None, None));
}

const ENCODINGS: &[u8] = include_bytes!("../hand-written/queue-encodings.json");
const NO_PAUSE: &[u8] = include_bytes!("../hand-written/queue-no-pause.json");

#[tokio::test]
async fn numeric_boolean_and_absence_encodings() {
    let queue = list_reply(ENCODINGS, KEY).await.unwrap();
    assert!(queue.paused);
    assert!(!queue.all_paused);
    assert_eq!(queue.temporary_folder_free_bytes, 1_342_177_280);
    assert_eq!(
        queue.completed_folder_free_bytes,
        queue.temporary_folder_free_bytes
    );
    assert_eq!(queue.size_bytes, 2_621_440);
    assert_eq!(queue.size_left_bytes, queue.size_bytes);
    assert_eq!(queue.speed_bytes_per_second, 1280);
    assert_eq!(queue.speed_limit_bytes_per_second, None);
    assert_eq!(queue.pause_time_left, Some(Duration::ZERO));
    assert_eq!(queue.time_left.as_secs(), 93784);
    assert_eq!(queue.quota_bytes, Some(1_610_612_736));
    assert_eq!(queue.quota_left_bytes, Some(536_870_912));
    let first = &queue.jobs[0];
    assert_eq!(first.category, None);
    assert_eq!(first.script, None);
    assert_eq!(first.password, None);
    assert_eq!(first.average_age, None);
    assert_eq!(first.added_at, None);
    assert_eq!(first.time_left, Duration::ZERO);
    let second = &queue.jobs[1];
    assert_eq!(second.password.as_deref(), Some("None"));
    assert_eq!(second.script, None);
    assert_eq!(second.time_left.as_secs(), 97445);
    assert_eq!(second.average_age, Some(SignedDuration::from_hours(2)));
    assert_eq!(second.added_at.unwrap().to_string(), "1970-01-01T00:00:01Z");
    let idle = list_reply(NO_PAUSE, KEY).await.unwrap();
    assert!(idle.paused);
    assert!(!idle.all_paused);
    assert_eq!(idle.pause_time_left, None);
    assert_eq!(idle.quota_bytes, None);
    assert_eq!(idle.quota_left_bytes, None);
}

#[tokio::test]
async fn reply_enum_toolkit_names_are_case_insensitive() {
    let mut reply: Value = serde_json::from_slice(ENCODINGS).unwrap();
    reply["queue"]["slots"][1]["status"] = json!("Queued");
    for (status, job_status, priority, level, action) in [
        (
            "downloading",
            "waiting",
            "high",
            "download_only",
            "shut_down_instance",
        ),
        (
            "DOWNLOADING",
            "WAITING",
            "HIGH",
            "DOWNLOAD_ONLY",
            "SHUT_DOWN_INSTANCE",
        ),
        (
            "Downloading",
            "Waiting",
            "High",
            "Download_Only",
            "Shut_Down_Instance",
        ),
    ] {
        let raw_queue = &mut reply["queue"];
        raw_queue["status"] = json!(status);
        raw_queue["finishaction"] = json!(action);
        let raw_job = &mut raw_queue["slots"][0];
        raw_job["status"] = json!(job_status);
        raw_job["priority"] = json!(priority);
        raw_job["unpackopts"] = json!(level);

        let queue = list_reply(&serde_json::to_vec(&reply).unwrap(), KEY)
            .await
            .unwrap();
        assert_eq!(queue.status, QueueStatus::Downloading, "{status}");
        assert_eq!(
            queue.jobs[0].status,
            QueueJobStatus::Waiting,
            "{job_status}"
        );
        assert_eq!(queue.jobs[1].status, QueueJobStatus::Waiting, "Queued");
        assert_eq!(queue.jobs[0].priority, Priority::High, "{priority}");
        assert_eq!(
            queue.jobs[0].post_processing_level,
            PostProcessingLevel::DownloadOnly,
            "{level}"
        );
        assert_eq!(
            queue.on_finish_action,
            Some(OnFinishAction::ShutDownInstance),
            "{action}"
        );
    }
}

#[tokio::test]
async fn transient_states_labels_and_public_json_round_trip() {
    let queue = list_reply(ENCODINGS, KEY).await.unwrap();
    let first = &queue.jobs[0];
    assert_eq!(
        first.labels,
        [
            "DUPLICATE",
            "ENCRYPTED",
            "INCOMPLETE",
            "UNWANTED",
            "WAIT 9 sec"
        ]
    );
    assert_eq!(first.status, QueueJobStatus::Checking);
    assert_eq!(first.priority, Priority::Unrecognized("0".into()));
    assert_eq!(first.post_processing_level, PostProcessingLevel::Repair);
    let progress = first.direct_unpack.as_ref().unwrap();
    assert_eq!(
        (progress.current_volume, progress.total_volumes),
        (2, Some(11))
    );
    let second = &queue.jobs[1];
    let unmatched = second.direct_unpack.as_ref().unwrap();
    assert_eq!(
        (unmatched.current_volume, unmatched.total_volumes),
        (3, None)
    );
    assert_eq!(second.status, QueueJobStatus::Fetching);
    assert_eq!(second.priority, Priority::Repair);
    assert_eq!(second.post_processing_level, PostProcessingLevel::Unpack);
    let third = &queue.jobs[2];
    assert_eq!(
        third.status,
        QueueJobStatus::Unrecognized("New status".into())
    );
    assert_eq!(
        third.priority,
        Priority::Unrecognized("New priority".into())
    );
    assert_eq!(
        third.post_processing_level,
        PostProcessingLevel::Unrecognized("7".into())
    );
    let value = serde_json::to_value(&queue).unwrap();
    assert_eq!(value["pause_time_left_seconds"], 0);
    assert_eq!(value["on_finish_action"], "shut_down_instance");
    assert_eq!(value["jobs"][0]["time_left_seconds"], 0);
    assert_eq!(value["jobs"][0]["average_age_seconds"], Value::Null);
    assert_eq!(value["jobs"][1]["category"], "*");
    assert_eq!(value["jobs"][1]["post_processing_level"], "unpack");
    assert_eq!(
        value["jobs"][0]["direct_unpack"],
        json!({"current_volume":2,"total_volumes":11})
    );
    assert_eq!(
        value["jobs"][1]["direct_unpack"],
        json!({"current_volume":3,"total_volumes":null})
    );
    assert_eq!(value["jobs"][2]["direct_unpack"], Value::Null);
    assert_eq!(serde_json::from_value::<Queue>(value).unwrap(), queue);
    let unknown = list_reply(NO_PAUSE, KEY).await.unwrap();
    assert_eq!(
        unknown.status,
        QueueStatus::Unrecognized("Future status".into())
    );
    assert_eq!(
        unknown.on_finish_action,
        Some(OnFinishAction::Unrecognized("future_action".into()))
    );
    let unknown_json = serde_json::to_value(&unknown).unwrap();
    assert_eq!(unknown_json["status"], "Future status");
    assert_eq!(unknown_json["on_finish_action"], "future_action");
    assert_eq!(
        serde_json::from_value::<Queue>(unknown_json).unwrap(),
        unknown
    );
}

#[tokio::test]
async fn malformed_values_name_the_wire_field() {
    let rows: &[(&[u8], &str)] = &[
        (
            include_bytes!("../hand-written/queue-bad-bool.json"),
            "paused",
        ),
        (
            include_bytes!("../hand-written/queue-bad-number.json"),
            "kbpersec",
        ),
        (
            include_bytes!("../hand-written/queue-bad-optional.json"),
            "direct_unpack",
        ),
        (
            include_bytes!("../hand-written/queue-missing-count.json"),
            "noofslots",
        ),
        (
            include_bytes!("../hand-written/queue-bad-age.json"),
            "avg_age",
        ),
    ];
    for &(body, field) in rows {
        let Err(Error::Deserialization {
            call: Call::QueueList,
            source,
            ..
        }) = list_reply(body, KEY).await
        else {
            panic!("expected a decoding error for {field}");
        };
        assert_eq!(source.message().split_whitespace().last(), Some(field));
    }
}

#[tokio::test]
async fn local_rule_table_sends_nothing() {
    type QueryCase = fn() -> Result<QueueQuery, sabnzbd_core::InvalidInput>;
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();

    let cases: &[(QueryCase, &str)] = &[
        (
            || Ok(QueueQuery::new().limit(input::list_limit(0)?)),
            "expected a positive limit",
        ),
        (
            || Ok(QueueQuery::new().categories([input::CategoryFilter::new("a,b")?])),
            "a filter name cannot contain a comma",
        ),
        (
            || Ok(QueueQuery::new().categories(input::NonEmpty::new([])?)),
            "expected at least one value",
        ),
        (
            || Ok(QueueQuery::new().priorities(input::NonEmpty::new([])?)),
            "expected at least one value",
        ),
        (
            || Ok(QueueQuery::new().job_ids(input::NonEmpty::new([])?)),
            "expected at least one value",
        ),
    ];
    for &(query, field) in cases {
        let Err(Error::InvalidInput(input)) = async { client.queue().list(&query()?).await }.await
        else {
            panic!("expected invalid {field}")
        };
        assert_eq!(input.message(), field);
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    for name in ["", "*", "nOnE", "DEFAULT"] {
        let result = async {
            client
                .queue()
                .list(&QueueQuery::new().categories([input::CategoryFilter::new(
                    input::CategoryName::named(name)?.as_str(),
                )?]))
                .await
        }
        .await;
        assert!(
            matches!(result, Err(Error::InvalidInput(input)) if input.message() == "expected a name other than a default-category keyword")
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    for id in ["", "a,b", "all", "failed", "completed", "ALL", "All"] {
        let result = async {
            client
                .queue()
                .list(&QueueQuery::new().job_ids(input::NonEmpty::one(JobId::new(id)?)))
                .await
        }
        .await;
        assert!(server.received_requests().await.unwrap().is_empty(), "{id}");
        assert!(
            matches!(result, Err(Error::InvalidInput(input)) if input.message() == "expected one nonempty job id, excluding bulk selectors")
        );
        let error = serde_json::from_value::<JobId>(json!(id)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "expected one nonempty job id, excluding bulk selectors"
        );
    }
    let id: JobId = "opaque:ID".parse().unwrap();
    assert_eq!(JobId::try_from("opaque:ID".to_owned()).unwrap(), id);
    assert_eq!(JobId::try_from("opaque:ID").unwrap().as_str(), id.as_str());
}

#[tokio::test]
async fn queue_add_url_sends_uppercase_scheme_unchanged() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .and(body_bytes(
            "mode=addurl&output=json&apikey=held%2Bkey%26suffix&name=HTTPS%3A%2F%2Fexample.test%2Fa.nzb",
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_bytes(capture("30-queue/10-addurl.json").unwrap()),
        )
        .expect(1)
        .mount(&server)
        .await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let url = input::NzbUrl::new("HTTPS://example.test/a.nzb").unwrap();
    client
        .queue()
        .add_url(&url, &AddOptions::new())
        .await
        .unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn queue_add_inputs_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    let defaults = AddOptions::new();
    let assert_refused = async |result, field| {
        assert!(matches!(result, Err(Error::InvalidInput(input)) if input.message() == field));
        assert!(server.received_requests().await.unwrap().is_empty());
    };

    for url in ["ftp://example.test/a.nzb", "example.test/a.nzb", "", "  "] {
        assert_refused(
            async { queue.add_url(&input::NzbUrl::new(url)?, &defaults).await }.await,
            "expected a nonempty URL starting with http:// or https://",
        )
        .await;
    }
    for path in ["", " \t"] {
        assert_refused(
            async {
                queue
                    .add_path(&input::NonBlank::new(path)?, &defaults)
                    .await
            }
            .await,
            "expected nonblank text",
        )
        .await;
    }
    for (name, bytes, field) in [
        ("", b"nzb".as_slice(), "expected a file name"),
        (" \t", b"nzb".as_slice(), "expected a file name"),
        ("job.nzb", b"".as_slice(), "expected nonempty file contents"),
    ] {
        let result = async {
            let upload = NzbUpload::new(name, bytes)?;
            queue.add_upload(&upload, &defaults).await
        }
        .await;
        assert_refused(result, field).await;
    }
    assert_refused(
        async {
            let options = AddOptions::new().category(input::CategoryName::named("default")?);
            queue
                .add_path(&input::NonBlank::new("/nzb/job.nzb")?, &options)
                .await
        }
        .await,
        "expected a name other than a default-category keyword",
    )
    .await;
    for name in ["nOnE", "dEfAuLt", "", " \t"] {
        let options = input::ScriptName::new(name)
            .map(|name| AddOptions::new().script(input::ScriptChoice::Named(name)));
        assert_refused(
            async {
                queue
                    .add_path(&input::NonBlank::new("/nzb/job.nzb")?, &options?)
                    .await
            }
            .await,
            "expected a name other than None or Default",
        )
        .await;
    }
}

#[tokio::test]
async fn add_options_last_setter_wins_between_priority_and_paused() {
    let reply = capture("30-queue/09-addlocalfile.json").unwrap();
    for (options, expected_priority) in [
        (
            AddOptions::new().paused().priority(input::Priority::High),
            "1",
        ),
        (
            AddOptions::new().priority(input::Priority::High).paused(),
            "-2",
        ),
    ] {
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(reply.clone())).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        client
            .queue()
            .add_path(&input::NonBlank::new("/nzb/job.nzb").unwrap(), &options)
            .await
            .unwrap();
        let requests = server.received_requests().await.unwrap();
        let [request] = requests.as_slice() else {
            panic!("expected one add request");
        };
        let priorities: Vec<_> = url::form_urlencoded::parse(&request.body)
            .filter(|(key, _)| key == "priority")
            .map(|(_, value)| value.into_owned())
            .collect();
        assert_eq!(priorities, [expected_priority]);
    }
}

#[tokio::test]
async fn queue_add_refusals_report_instance_text_and_missing_path() {
    for (file, path, message) in [
        (
            "20-errors/73-addlocalfile-missing-file.json",
            "/nzb/nope.nzb",
            None,
        ),
        (
            "20-errors/74-addlocalfile-bad-extension.json",
            "/config/sabnzbd.ini",
            Some("no file given"),
        ),
    ] {
        let server =
            server_for(ResponseTemplate::new(200).set_body_bytes(capture(file).unwrap())).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let error = client
            .queue()
            .add_path(&input::NonBlank::new(path).unwrap(), &AddOptions::new())
            .await
            .unwrap_err();
        if let Some(message) = message {
            assert!(matches!(error, Error::InstanceFailure(detail)
                if detail.call() == Call::QueueAddPath && detail.message() == Some(message)));
        } else {
            assert!(matches!(
                error,
                Error::NotFound {
                    what: NotFoundKind::NzbPath,
                    ..
                }
            ));
        }
    }

    for reply in [
        capture("20-errors/76-addfile-garbage.json").unwrap(),
        capture("20-errors/77-addfile-empty-nzb.json").unwrap(),
        include_bytes!("../hand-written/add-bare-false.json").to_vec(),
    ] {
        let server = server_for(ResponseTemplate::new(200).set_body_bytes(reply)).await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let upload = NzbUpload::new("job.nzb", b"not an NZB".as_slice()).unwrap();
        let error = client
            .queue()
            .add_upload(&upload, &AddOptions::new())
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InstanceFailure(detail)
            if detail.call() == Call::QueueAddUpload && detail.message().is_none()));
    }
}

#[tokio::test]
async fn queue_delete_rejects_bulk_selectors_without_sending() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    let options = DeleteOptions::new();
    for id in [
        "all",
        "ALL",
        "All",
        "failed",
        "Failed",
        "FAILED",
        "completed",
        "COMPLETED",
        "cOmPlEtEd",
    ] {
        let result = async {
            queue
                .delete(&input::NonEmpty::one(JobId::new(id)?), &options)
                .await
        }
        .await;
        assert!(server.received_requests().await.unwrap().is_empty(), "{id}");
        let Err(Error::InvalidInput(input)) = result else {
            panic!("expected an invalid job id for {id}");
        };
        assert_eq!(
            input.to_string(),
            "expected one nonempty job id, excluding bulk selectors",
            "{id}"
        );
        assert_eq!(
            input.message(),
            "expected one nonempty job id, excluding bulk selectors",
            "{id}"
        );
        let error = serde_json::from_value::<JobId>(json!(id)).unwrap_err();
        assert_eq!(error.to_string(), input.to_string(), "{id}");
    }
}

#[tokio::test]
async fn queue_delete_and_job_file_inputs_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    let id = JobId::new("job").unwrap();
    for (result, field) in [
        (
            async {
                queue
                    .delete(&input::NonEmpty::new([])?, &DeleteOptions::new())
                    .await
                    .map(drop)
            }
            .await,
            "expected at least one value",
        ),
        (
            async {
                queue
                    .delete_files(&id, &input::NonEmpty::new([])?)
                    .await
                    .map(drop)
            }
            .await,
            "expected at least one value",
        ),
        (
            async {
                queue
                    .move_files(&id, &input::NonEmpty::new([])?, FileMove::Top)
                    .await
            }
            .await,
            "expected at least one value",
        ),
    ] {
        assert!(matches!(result, Err(Error::InvalidInput(input)) if input.message() == field));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    for text in ["", " \t", "a,b"] {
        let result = async {
            queue
                .delete_files(&id, &input::NonEmpty::one(JobFileId::new(text)?))
                .await
        }
        .await;
        assert!(
            matches!(result, Err(Error::InvalidInput(input)) if input.message() == "expected one nonempty file id")
        );
        let error = serde_json::from_value::<JobFileId>(json!(text)).unwrap_err();
        assert_eq!(error.to_string(), "expected one nonempty file id");
        assert!(server.received_requests().await.unwrap().is_empty());
    }
    let file_id: JobFileId = "opaque:ID".parse().unwrap();
    assert_eq!(
        JobFileId::try_from("opaque:ID".to_owned()).unwrap(),
        file_id
    );
    assert_eq!(
        JobFileId::try_from("opaque:ID").unwrap().as_str(),
        file_id.as_str()
    );
}

#[tokio::test]
async fn nzb_key_cannot_list_the_queue() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    assert!(Call::QueueList.is_read());
    assert!(!Call::QueueList.is_dangerous());
    assert!(!Call::QueueList.allows_nzb_key());
    assert_eq!(Call::QueueList.label(), "queue");
    assert!(matches!(
        client.queue().list(&QueueQuery::new()).await,
        Err(Error::NzbKeyNotAllowed {
            call: Call::QueueList,
            ..
        })
    ));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn nzb_key_cannot_delete_jobs_or_access_job_files() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    let job = JobId::new("job").unwrap();
    let file = [JobFileId::new("file").unwrap()];
    for (result, expected) in [
        (
            queue
                .delete(&input::NonEmpty::one(job.clone()), &DeleteOptions::new())
                .await
                .map(drop),
            Call::QueueDelete,
        ),
        (
            queue.delete_all(&QueueDeleteAll::new()).await.map(drop),
            Call::QueueDeleteAll,
        ),
        (queue.files(&job).await.map(drop), Call::QueueFiles),
        (
            queue
                .delete_files(&job, &input::NonEmpty::new(file.iter().cloned()).unwrap())
                .await
                .map(drop),
            Call::QueueDeleteFiles,
        ),
        (
            queue
                .move_files(
                    &job,
                    &input::NonEmpty::new(file.iter().cloned()).unwrap(),
                    FileMove::Top,
                )
                .await,
            Call::QueueMoveFiles,
        ),
    ] {
        assert!(matches!(result, Err(Error::NzbKeyNotAllowed { call, .. }) if call == expected));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

async fn files_reply(body: &[u8]) -> Result<Vec<JobFile>, Error> {
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    client
        .queue()
        .files(&JobId::new("job")?)
        .await
        .map(|result| result.job_files)
}

#[tokio::test]
async fn captured_job_files_round_trip_through_toolkit_json() {
    let capture = capture("35-files/01-get-files-partway.json").unwrap();
    let files = files_reply(&capture).await.unwrap();
    let [finished, active, queued, other_queued] = files.as_slice() else {
        panic!("expected four captured files");
    };
    assert_eq!(finished.status, JobFileStatus::Finished);
    assert_eq!(finished.size_bytes, 628);
    assert_eq!(finished.size_left_bytes, 0);
    assert_eq!(finished.age, Some(SignedDuration::from_hours(1103 * 24)));
    assert_eq!(finished.par2_set, None);
    assert_eq!(active.status, JobFileStatus::Active);
    assert_eq!(active.size_left_bytes, 681_574);
    for file in [queued, other_queued] {
        assert_eq!(file.status, JobFileStatus::Queued);
        assert_eq!(file.par2_set.as_deref(), Some("pack.7z"));
    }
    let saved = serde_json::to_value(&files).unwrap();
    assert_eq!(saved[0]["age_seconds"], 1103 * 86_400);
    assert_eq!(saved[0]["par2_set"], Value::Null);
    assert_eq!(
        serde_json::from_value::<Vec<JobFile>>(saved).unwrap(),
        files
    );
}

async fn files_page_reply(
    body: &[u8],
    start: usize,
    limit: NonZeroUsize,
) -> Result<JobFilesPage, Error> {
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY)).build()?;
    client
        .queue()
        .files_page(&JobId::new("job")?, start, limit)
        .await
}

#[tokio::test]
async fn files_page_returns_a_slice_and_counts_every_file() {
    let body = capture("35-files/01-get-files-partway.json").unwrap();
    let files = files_reply(&body).await.unwrap();
    for (start, limit, expected) in [
        (0, 100, &files[..]),
        (0, 1, &files[..1]),
        (1, 2, &files[1..3]),
        (3, 2, &files[3..]),
        (4, 1, &[]),
        (usize::MAX, usize::MAX, &[]),
    ] {
        let page = files_page_reply(&body, start, NonZeroUsize::new(limit).unwrap())
            .await
            .unwrap();
        assert_eq!(page.job_files, expected, "start {start}, limit {limit}");
        assert_eq!(page.total, files.len(), "start {start}, limit {limit}");
    }
}

#[tokio::test]
async fn files_page_reads_only_its_own_files() {
    // Edited capture: captures/35-files/01-get-files-partway.json. Break the last file.
    let mut reply: Value =
        serde_json::from_slice(&capture("35-files/01-get-files-partway.json").unwrap()).unwrap();
    *reply.pointer_mut("/files/3/bytes").unwrap() = json!("unreadable");
    let body = reply.to_string();
    let limit = NonZeroUsize::new(3).unwrap();
    let page = files_page_reply(body.as_bytes(), 0, limit).await.unwrap();
    assert_eq!((page.job_files.len(), page.total), (3, 4));
    let result = files_page_reply(body.as_bytes(), 1, limit).await;
    assert!(
        matches!(&result, Err(Error::Deserialization { source, .. }) if source.to_string().contains("field bytes")),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_malformed_file_list_is_an_invalid_field_in_both_reads() {
    // Hand-written: no captured reply has a malformed list.
    let body = br#"{"files": null}"#;
    for result in [
        files_reply(body).await.map(drop),
        files_page_reply(body, 0, NonZeroUsize::MIN).await.map(drop),
    ] {
        assert!(
            matches!(&result, Err(Error::Deserialization { source, .. }) if source.to_string() == "invalid field files"),
            "{result:?}"
        );
    }
}

#[tokio::test]
async fn job_file_status_normalizes_known_values_and_keeps_unknown_text() {
    let files = files_reply(include_bytes!("../hand-written/job-files-encodings.json"))
        .await
        .unwrap();
    let [active, unknown] = files.as_slice() else {
        panic!("expected both file encodings");
    };
    assert_eq!(active.status, JobFileStatus::Active);
    assert_eq!(active.size_bytes, 9_007_199_254_740_993);
    assert_eq!(active.age, None);
    assert_eq!(unknown.id.as_str(), "file-held+key&suffix");
    assert_eq!(
        unknown.name,
        "password=title https://example.test/file?key=hidden"
    );
    assert_eq!(
        unknown.status,
        JobFileStatus::Unrecognized("future held+key&suffix".into())
    );
    assert_eq!(unknown.par2_set.as_deref(), Some("set held+key&suffix"));
    let saved = serde_json::to_string(&files).unwrap();
    assert_eq!(serde_json::from_str::<Vec<JobFile>>(&saved).unwrap(), files);
}

#[tokio::test]
async fn job_file_bytes_preserve_all_significant_digits_in_an_exponent() {
    // Hand-written: no captured file has a byte count above 2^53.
    let body = include_str!("../hand-written/job-files-encodings.json")
        .replace("9007199254740993.0", "1.8446744073709551615e19");
    let files = files_reply(body.as_bytes()).await.unwrap();
    assert_eq!(files[0].size_bytes, u64::MAX);
}

#[tokio::test]
async fn job_file_bytes_reject_non_integral_sizes() {
    let result = files_reply(include_bytes!(
        "../hand-written/job-file-fractional-bytes.json"
    ))
    .await;
    let Err(Error::Deserialization {
        call: Call::QueueFiles,
        source,
        ..
    }) = result
    else {
        panic!("expected a file decoding error, got {result:?}");
    };
    assert!(source.to_string().contains("field bytes"));
}

#[tokio::test]
async fn purge_keeps_fixed_refusals_with_empty_id_lists() {
    let body = include_bytes!("../hand-written/queue-purge-unsupported.json");
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(body)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    assert!(matches!(
        client.queue().delete_all(&QueueDeleteAll::new()).await,
        Err(Error::Unsupported {
            call: Call::QueueDeleteAll,
            ..
        })
    ));
}

#[tokio::test]
async fn text_fields_are_returned_as_sent() {
    let queue = list_reply(
        include_bytes!("../hand-written/queue-credentials.json"),
        KEY,
    )
    .await
    .unwrap();
    let job = &queue.jobs[0];
    assert_eq!(queue.version, "version held+key&suffix");
    assert_eq!(job.id.as_str(), "job/held+key&suffix");
    assert_eq!(
        job.name,
        "password=title https://name:pass@host/path?x=query"
    );
    assert_eq!(
        job.category,
        Some(CategoryName::Named("cat held+key&suffix".into()))
    );
    assert_eq!(job.script.as_deref(), Some("script held+key&suffix"));
    assert_eq!(job.password.as_deref(), Some("job held+key&suffix"));
    assert_eq!(
        job.labels,
        ["server password=label-secret", "held+key&suffix"]
    );
    let saved = serde_json::to_value(&queue).unwrap();
    assert_eq!(saved["jobs"][0]["name"], job.name);
}

#[tokio::test]
async fn authenticated_request_sends_each_reserved_parameter_once() {
    let server = server_for(ResponseTemplate::new(200).set_body_bytes(NO_PAUSE)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    client
        .queue()
        .list(&QueueQuery::new().search("x&apikey=other&mode=auth&output=xml"))
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    let [request] = requests.as_slice() else {
        panic!("expected one queue request")
    };
    assert_eq!(request.url.query(), None);
    let form = url::form_urlencoded::parse(&request.body).collect::<Vec<_>>();
    for (key, expected) in [
        ("mode", "queue"),
        ("output", "json"),
        ("apikey", KEY),
        ("search", "x&apikey=other&mode=auth&output=xml"),
    ] {
        assert_eq!(
            form.iter()
                .filter(|(name, _)| name == key)
                .map(|(_, value)| value.as_ref())
                .collect::<Vec<_>>(),
            [expected]
        );
    }
}

#[tokio::test]
async fn queue_job_change_local_rules_send_nothing() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    let job = JobId::new("SABnzbd_nzo_doesnotexist").unwrap();
    let assert_refused = async |result, field| {
        assert!(matches!(result, Err(Error::InvalidInput(input)) if input.message() == field));
        assert!(server.received_requests().await.unwrap().is_empty());
    };
    for name in ["", " \t"] {
        assert_refused(
            async { queue.rename(&job, &input::NonBlank::new(name)?, None).await }.await,
            "expected nonblank text",
        )
        .await;
    }
    for script in ["", " \t", "nOnE", "dEfAuLt"] {
        assert_refused(
            async {
                queue
                    .set_script(
                        &job,
                        &input::ScriptChoice::Named(input::ScriptName::new(script)?),
                    )
                    .await
            }
            .await,
            "expected a name other than None or Default",
        )
        .await;
    }
    for category in ["", " \t", "*", "nOnE", "dEfAuLt"] {
        assert_refused(
            async {
                queue
                    .set_category(&job, &input::CategoryName::named(category)?)
                    .await
            }
            .await,
            "expected a name other than a default-category keyword",
        )
        .await;
    }
}

#[tokio::test]
async fn queue_job_changes_refuse_nzb_keys_without_sending() {
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key(KEY))
        .build()
        .unwrap();
    let queue = client.queue();
    let job = JobId::new("SABnzbd_nzo_doesnotexist").unwrap();
    for (result, expected) in [
        (
            queue
                .set_priority(&job, input::Priority::High)
                .await
                .map(drop),
            Call::QueueSetPriority,
        ),
        (queue.stop(&job).await, Call::QueueStop),
        (queue.move_job(&job, 0).await.map(drop), Call::QueueMoveJob),
        (
            queue
                .rename(&job, &input::NonBlank::new("New Name").unwrap(), None)
                .await,
            Call::QueueRename,
        ),
        (
            queue
                .set_category(&job, &input::CategoryName::DEFAULT)
                .await,
            Call::QueueSetCategory,
        ),
        (
            queue.set_script(&job, &input::ScriptChoice::NoScript).await,
            Call::QueueSetScript,
        ),
        (
            queue
                .set_post_processing_level(&job, input::PostProcessingLevel::Delete)
                .await,
            Call::QueueSetPostProcessingLevel,
        ),
    ] {
        assert!(matches!(result, Err(Error::NzbKeyNotAllowed { call, .. }) if call == expected));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

type JobChangeResult<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

struct JobChangeRefusal {
    call: Call,
    capture: &'static str,
    form: &'static str,
    not_found: bool,
    invoke: fn(&SabnzbdClient) -> JobChangeResult<'_>,
}

macro_rules! job_change_refusal {
    ($call:ident, $capture:literal, $form:literal, $not_found:literal, $method:ident($($arg:expr),*)) => {
        JobChangeRefusal {
            call: Call::$call,
            capture: concat!("20-errors/", $capture, ".json"),
            form: $form,
            not_found: $not_found,
            invoke: |client| Box::pin(async move {
                let job = JobId::new("SABnzbd_nzo_doesnotexist")?;
                client.queue().$method(&job, $($arg),*).await?;
                Ok(())
            }),
        }
    };
}

const JOB_CHANGE_REFUSALS: &[JobChangeRefusal] = &[
    job_change_refusal!(
        QueueSetPriority,
        "44-queue-priority-unknown",
        "&name=priority&value=SABnzbd_nzo_doesnotexist&value2=1",
        true,
        set_priority(input::Priority::High)
    ),
    job_change_refusal!(
        QueueMoveJob,
        "45-switch-unknown",
        "&value=SABnzbd_nzo_doesnotexist&value2=0",
        true,
        move_job(0)
    ),
    job_change_refusal!(
        QueueRename,
        "41-queue-rename-unknown",
        "&name=rename&value=SABnzbd_nzo_doesnotexist&value2=New+Name",
        true,
        rename(&input::NonBlank::new("New Name")?, None)
    ),
    job_change_refusal!(
        QueueSetCategory,
        "46-change-cat-unknown",
        "&value=SABnzbd_nzo_doesnotexist&value2=tv",
        true,
        set_category(&input::CategoryName::named("tv")?)
    ),
    job_change_refusal!(
        QueueSetScript,
        "47-change-script-unknown",
        "&value=SABnzbd_nzo_doesnotexist&value2=ok.sh",
        false,
        set_script(&input::ScriptChoice::Named(input::ScriptName::new(
            "ok.sh"
        )?))
    ),
    job_change_refusal!(
        QueueSetPostProcessingLevel,
        "48-change-opts-unknown",
        "&value=SABnzbd_nzo_doesnotexist&value2=3",
        false,
        set_post_processing_level(input::PostProcessingLevel::Delete)
    ),
    job_change_refusal!(
        QueueSetPostProcessingLevel,
        "29-change-opts-no-value2",
        "&value=SABnzbd_nzo_doesnotexist&value2=3",
        true,
        set_post_processing_level(input::PostProcessingLevel::Delete)
    ),
];

#[tokio::test]
async fn queue_job_change_refusals_use_captured_replies() {
    for row in JOB_CHANGE_REFUSALS {
        let call = row.call;
        let reply = row.capture;
        let server = MockServer::start().await;
        let mode = call.label().split('/').next().unwrap();
        Mock::given(method("POST"))
            .and(body_bytes(format!(
                "mode={mode}&output=json&apikey=held%2Bkey%26suffix{}",
                row.form
            )))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(capture(reply).unwrap()))
            .expect(1)
            .mount(&server)
            .await;
        let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
            .build()
            .unwrap();
        let error = (row.invoke)(&client).await.unwrap_err();
        if row.not_found {
            assert!(
                matches!(
                    error,
                    Error::NotFound {
                        what: NotFoundKind::Job,
                        ..
                    }
                ),
                "{reply}: {error}"
            );
        } else {
            assert!(
                matches!(error, Error::InstanceFailure(ref detail)
                    if detail.call() == call && detail.message().is_none()),
                "{reply}: {error}"
            );
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}
