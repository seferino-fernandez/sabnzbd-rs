//! Core's opt-in suite against the disposable `SABnzbd` rig. Run with `just integration`.
//!
//! Each call has one check, which shows that `SABnzbd` accepts the request the client sends.
//! `SABnzbd` refuses a mode it does not know, so the reply is enough for a call without arguments.
//! It can ignore an argument it does not know, so the other checks also read back what the call
//! changed. No check waits for `SABnzbd` to finish the work a call gave it.

#[path = "live/history.rs"]
mod history;
#[path = "live/instance.rs"]
mod instance;
#[path = "live/instance_config.rs"]
mod instance_config;
#[path = "live/orphaned_jobs.rs"]
mod orphaned_jobs;
#[path = "live/queue.rs"]
mod queue;
#[path = "live/rig.rs"]
mod rig;
#[path = "live/servers.rs"]
mod servers;

use rig::{Live, Result, Rig, Stage};
use sabnzbd_core::{Call, CredentialKind, Error};
use std::{
    future::{Future, poll_fn},
    panic::{AssertUnwindSafe, catch_unwind},
    pin::{Pin, pin},
    task::Poll,
};

#[tokio::test]
#[ignore = "requires the state created by just integration"]
async fn refuses_non_loopback_address() {
    let rig = Rig::load(Stage::Http).unwrap();
    let outside = "192.0.2.1:8080".parse().unwrap();
    let error = rig.with_address(outside).builder().await.err().unwrap();
    assert_eq!(error.to_string(), "live suite requires a loopback address");
}

#[tokio::test]
#[ignore = "requires the live rig's marker endpoint"]
async fn refuses_missing_marker() {
    let rig = Rig::load(Stage::Http).unwrap().with_missing_marker();
    let error = rig.builder().await.err().unwrap();
    assert_eq!(
        error.to_string(),
        "listener did not serve this rig's marker"
    );
}

#[tokio::test]
#[ignore = "just integration supplies unusable maintainer settings and a real rig key"]
async fn ignores_maintainer_url_and_key() {
    assert_eq!(
        std::env::var("SABNZBD_BASE_URL").unwrap(),
        "invalid-live-test-url"
    );
    assert_eq!(
        std::env::var("SABNZBD_API_KEY").unwrap(),
        "invalid-live-test-key"
    );
    let rig = Rig::load(Stage::Http).unwrap();
    let client = rig.builder().await.unwrap().build().unwrap();
    assert_eq!(
        client.check_credential().await.unwrap().credential,
        CredentialKind::ApiKey
    );
}

#[tokio::test]
#[ignore = "requires the live rig's HTTPS listener and generated server.cert"]
async fn https_checks_all_three_trust_settings() {
    let rig = Rig::load(Stage::Https).unwrap();
    let default = rig.builder().await.unwrap().build().unwrap();
    let error = default.version().await.unwrap_err();
    assert!(matches!(error, Error::Transport(detail) if detail.is_connect()));

    let trusted = rig
        .builder()
        .await
        .unwrap()
        .trusted_certificate_pem(rig.certificate().unwrap())
        .build()
        .unwrap();
    let version = trusted.version().await.unwrap().version;
    assert_ne!(version, "");
    let unverified = rig
        .builder()
        .await
        .unwrap()
        .danger_accept_invalid_certificates(true)
        .build()
        .unwrap();
    assert_eq!(unverified.version().await.unwrap().version, version);
}

type Check = for<'a> fn(&'a Live<'a>) -> Pin<Box<dyn Future<Output = Result<()>> + 'a>>;

macro_rules! check {
    ($check:path) => {
        |live| Box::pin($check(live))
    };
}

/// Calls that end the running process, so they follow every other call.
const LAST: &[Call] = &[
    Call::InstanceRestart,
    Call::InstanceRestartAndRepairQueue,
    Call::InstanceShutDown,
];

/// Returns the call's check, or the reason it has none.
#[expect(
    clippy::too_many_lines,
    reason = "one line per call keeps the whole catalog in one place"
)]
fn check_for(call: Call) -> std::result::Result<Check, &'static str> {
    let check: Check = match call {
        Call::Version => check!(instance::reads_version),
        Call::CheckCredential => check!(instance::checks_credential),
        Call::QueueList => check!(queue::lists),
        Call::QueueAddUrl => check!(queue::adds_url),
        Call::QueueAddUpload => check!(queue::adds_uploads),
        Call::QueueAddPath => check!(queue::adds_path),
        Call::QueuePause => check!(queue::pauses),
        Call::QueueResume => check!(queue::resumes),
        Call::QueuePauseFor => check!(queue::pauses_for),
        Call::QueueSetSpeedLimit => check!(queue::sets_speed_limit),
        Call::QueueSetSpeedLimitPercent => check!(queue::sets_speed_limit_percent),
        Call::QueueClearSpeedLimit => check!(queue::clears_speed_limit),
        Call::QueueSort => check!(queue::sorts),
        Call::QueueSetOnFinishAction => check!(queue::sets_on_finish_action),
        Call::QueueClearOnFinishAction => check!(queue::clears_on_finish_action),
        Call::QueuePauseJobs => check!(queue::pauses_jobs),
        Call::QueueResumeJobs => check!(queue::resumes_jobs),
        Call::QueueSetPriority => check!(queue::sets_priority),
        Call::QueueStop => check!(queue::stops),
        Call::QueueMoveJob => check!(queue::moves_job),
        Call::QueueRename => check!(queue::renames),
        Call::QueueSetCategory => check!(queue::sets_category),
        Call::QueueSetScript => check!(queue::sets_script),
        Call::QueueSetPostProcessingLevel => check!(queue::sets_post_processing_level),
        Call::QueueDelete => check!(queue::deletes),
        Call::QueueDeleteAll => check!(queue::deletes_all),
        Call::QueueFiles => check!(queue::lists_files),
        Call::QueueDeleteFiles => check!(queue::deletes_files),
        Call::QueueMoveFiles => check!(queue::moves_files),
        Call::HistoryList => check!(history::lists),
        Call::HistoryListIfChanged => check!(history::lists_if_changed),
        Call::HistoryDelete => check!(history::deletes),
        Call::HistoryDeleteAll => check!(history::deletes_all),
        Call::HistoryArchive => check!(history::archives),
        Call::HistoryArchiveAll => check!(history::archives_all),
        Call::HistoryMarkCompleted => check!(history::marks_completed),
        Call::HistoryRetry => check!(history::retries),
        Call::HistoryRetryAll => check!(history::retries_all),
        Call::HistoryAbortPostProcessing => check!(history::aborts_post_processing),
        Call::InstanceStatus => check!(instance::reads_status),
        Call::InstanceTestPerformance => {
            return Err("writes up to 480 MiB per folder and downloads from sabnzbd.org");
        }
        Call::InstanceWarnings => check!(instance::reads_warnings),
        Call::InstanceClearWarnings => check!(instance::clears_warnings),
        Call::InstanceLog => check!(instance::reads_log),
        Call::InstanceCategories => check!(instance::lists_categories),
        Call::InstanceScripts => check!(instance::lists_scripts),
        Call::InstanceTranslate => check!(instance::translates),
        Call::InstancePausePostProcessing => check!(instance::pauses_post_processing),
        Call::InstanceResumePostProcessing => check!(instance::resumes_post_processing),
        Call::InstanceReadRssFeeds => check!(instance::reads_rss_feeds),
        Call::InstanceScanWatchedFolder => check!(instance::scans_watched_folder),
        Call::InstanceResetQuota => check!(instance::resets_quota),
        Call::InstanceShutDown => check!(instance::shuts_down),
        Call::InstanceRestart => check!(instance::restarts),
        Call::InstanceRestartAndRepairQueue => check!(instance::restarts_and_repairs_queue),
        Call::InstanceConfigGet => check!(instance_config::gets),
        Call::InstanceConfigSet => check!(instance_config::sets),
        Call::InstanceConfigSaveServer => check!(instance_config::saves_server),
        Call::InstanceConfigSaveCategory => check!(instance_config::saves_category),
        Call::InstanceConfigSaveRssFeed => check!(instance_config::saves_rss_feed),
        Call::InstanceConfigSaveSorter => check!(instance_config::saves_sorter),
        Call::InstanceConfigDeleteServer => check!(instance_config::deletes_server),
        Call::InstanceConfigDeleteCategory => check!(instance_config::deletes_category),
        Call::InstanceConfigDeleteRssFeed => check!(instance_config::deletes_rss_feed),
        Call::InstanceConfigDeleteSorter => check!(instance_config::deletes_sorter),
        Call::InstanceConfigResetToDefault => check!(instance_config::resets_to_default),
        Call::InstanceConfigRegenerateApiKey => check!(instance_config::regenerates_api_key),
        Call::InstanceConfigRegenerateNzbKey => check!(instance_config::regenerates_nzb_key),
        Call::InstanceConfigRegenerateCertificates => {
            check!(instance_config::regenerates_certificates)
        }
        Call::InstanceConfigCreateBackup => check!(instance_config::creates_backup),
        Call::InstanceConfigDeleteLogs => check!(instance_config::deletes_logs),
        Call::ServersStatistics => check!(servers::reads_statistics),
        Call::ServersTest => check!(servers::tests),
        Call::ServersUnblock => check!(servers::unblocks),
        Call::ServersDisconnect => check!(servers::disconnects),
        Call::OrphanedJobsDelete => check!(orphaned_jobs::deletes),
        Call::OrphanedJobsDeleteAll => check!(orphaned_jobs::deletes_all),
        Call::OrphanedJobsRetry => check!(orphaned_jobs::retries),
        Call::OrphanedJobsRetryAll => check!(orphaned_jobs::retries_all),
        _ => return Err("add a live check for this call"),
    };
    Ok(check)
}

#[test]
fn every_call_but_the_performance_test_has_a_check() {
    let unchecked: Vec<_> = Call::ALL
        .iter()
        .filter_map(|&call| check_for(call).err().map(|reason| (call, reason)))
        .collect();
    assert_eq!(
        unchecked.iter().map(|&(call, _)| call).collect::<Vec<_>>(),
        [Call::InstanceTestPerformance],
        "{unchecked:?}"
    );
}

#[tokio::test]
#[ignore = "sends every call to the live rig, and shuts it down last"]
async fn instance_accepts_every_call() -> Result<()> {
    let rig = Rig::load(Stage::Http)?;
    let mut failures = Vec::new();
    let earlier = Call::ALL.iter().filter(|call| !LAST.contains(call));
    for &call in earlier.chain(LAST) {
        let Ok(check) = check_for(call) else {
            continue;
        };
        // Every check connects anew: a restart drops open connections, and a new API key replaces
        // the old one.
        let outcome = async { check(&Live::connect(&rig).await?).await };
        if let Err(error) = catch_panic(outcome).await {
            failures.push(format!("{call:?}: {error}"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("live suite failures:\n{}", failures.join("\n")).into())
    }
}

/// Turns a failed assertion into an error, so that one failure does not hide the rest.
async fn catch_panic(check: impl Future<Output = Result<()>>) -> Result<()> {
    let mut check = pin!(check);
    poll_fn(
        |cx| match catch_unwind(AssertUnwindSafe(|| check.as_mut().poll(cx))) {
            Ok(polled) => polled,
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("assertion panicked without a text message");
                Poll::Ready(Err(message.into()))
            }
        },
    )
    .await
}
