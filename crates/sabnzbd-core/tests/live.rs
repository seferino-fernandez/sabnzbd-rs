//! Core's opt-in suite against the disposable `SABnzbd` rig. Run with `just integration`.

#[path = "live/config_objects.rs"]
mod config_objects;
#[path = "live/config_upkeep.rs"]
mod config_upkeep;
#[path = "live/history_writes.rs"]
mod history_writes;
#[path = "live/instance_controls.rs"]
mod instance_controls;
#[path = "live/rig.rs"]
mod rig;
#[path = "live/server_and_orphan_jobs.rs"]
mod server_and_orphan_jobs;
#[path = "live/wait.rs"]
mod wait;

use history_writes::{
    abort_history_post_processing, archive_all_history_jobs, archive_history_job,
    delete_all_history_jobs, delete_history_job, mark_history_completed, retry_all_history_jobs,
    retry_history_job,
};
use rig::{Rig, Stage};
use sabnzbd_core::input;
use sabnzbd_core::{
    AddOptions, Call, CategoryName, CredentialKind, DeleteOptions, Error, FileMove, HistoryHandle,
    HistoryJob, HistoryJobStatus, HistoryQuery, JobId, MiscSettings, NzbUpload, OnFinishAction,
    PostProcessingLevel, Priority, QueueDeleteAll, QueueHandle, QueueJob, QueueJobStatus,
    QueueQuery, QueueSortKey, SabnzbdClient, Section, SortDirection, StatusOptions,
    WritableSetting,
};
use std::{
    collections::{HashMap, HashSet},
    future::{Future, poll_fn},
    num::NonZeroUsize,
    panic::{AssertUnwindSafe, catch_unwind},
    pin::pin,
    task::Poll,
    time::Duration,
};
use wait::{HISTORY_TIMEOUT, history_poll, wait_for};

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

async fn reads_whole_config_and_each_section(client: &SabnzbdClient) -> rig::Result<()> {
    use sabnzbd_core::{InstanceConfigQuery, Section};
    let handle = client.instance_config();
    let whole = serde_json::to_value(handle.get(&InstanceConfigQuery::new()).await?)?;
    assert_eq!(
        whole
            .as_object()
            .ok_or("expected configuration object")?
            .len(),
        14
    );
    for section in [
        Section::Misc,
        Section::Logging,
        Section::Ncenter,
        Section::Acenter,
        Section::Ntfosd,
        Section::Prowl,
        Section::Pushover,
        Section::Pushbullet,
        Section::Apprise,
        Section::Nscript,
        Section::Servers,
        Section::Categories,
        Section::Rss,
        Section::Sorters,
    ] {
        let read = serde_json::to_value(
            handle
                .get(&InstanceConfigQuery::new().section(section))
                .await?,
        )?;
        assert_eq!(read.as_object().ok_or("expected section object")?.len(), 1);
        assert_eq!(
            read.get(section.as_str())
                .ok_or("missing requested section")?,
            whole
                .get(section.as_str())
                .ok_or("missing section in whole config")?
        );
    }
    Ok(())
}

type LiveArm = (Call, &'static [Call]);

const RUN: &[LiveArm] = &[
    (Call::InstanceConfigGet, &[]),
    (Call::Version, &[]),
    (Call::CheckCredential, &[]),
    (Call::QueueList, &[]),
    (Call::QueueAddUrl, &[]),
    (Call::QueueAddUpload, &[]),
    (Call::QueueAddPath, &[]),
    (Call::QueuePause, &[]),
    (Call::QueuePauseFor, &[]),
    (Call::QueueResume, &[]),
    (Call::QueueSetSpeedLimit, &[]),
    (Call::QueueSetSpeedLimitPercent, &[]),
    (Call::QueueClearSpeedLimit, &[]),
    // The paused pack prevents the queue from finishing with an action set.
    (Call::QueueSetOnFinishAction, &[Call::QueueAddPath]),
    (Call::QueueClearOnFinishAction, &[]),
    // The sort expects exactly the paused pack and the job it adds.
    (
        Call::QueueSort,
        &[Call::QueueAddPath, Call::QueueAddUrl, Call::QueueAddUpload],
    ),
    (Call::QueueMoveJob, &[Call::QueueSort]),
    (
        Call::QueueResumeJobs,
        &[Call::QueueAddPath, Call::QueueSort],
    ),
    (
        Call::QueuePauseJobs,
        &[Call::QueueAddPath, Call::QueueSort, Call::QueueResumeJobs],
    ),
    (
        Call::QueueSetPriority,
        &[Call::QueueAddPath, Call::QueuePauseJobs],
    ),
    (Call::QueueRename, &[Call::QueueAddPath]),
    (Call::QueueSetScript, &[Call::QueueAddPath]),
    (Call::QueueSetPostProcessingLevel, &[Call::QueueAddPath]),
    // The category overwrites the priority, script and post-processing level.
    (
        Call::QueueSetCategory,
        &[
            Call::QueueAddPath,
            Call::QueueSetPriority,
            Call::QueueSetScript,
            Call::QueueSetPostProcessingLevel,
        ],
    ),
    (Call::QueueStop, &[]),
    (Call::QueueFiles, &[Call::QueueAddPath]),
    (Call::QueueMoveFiles, &[Call::QueueAddPath]),
    (Call::QueueDeleteFiles, &[Call::QueueAddPath]),
    (Call::QueueDelete, &[]),
    // Bulk deletion expects the pack and no other jobs after filtered deletion.
    (
        Call::QueueDeleteAll,
        &[
            Call::QueueAddPath,
            Call::QueuePauseJobs,
            Call::QueueStop,
            Call::QueueDelete,
        ],
    ),
    (Call::InstanceStatus, &[]),
    (Call::InstanceWarnings, &[]),
    (Call::InstanceClearWarnings, &[Call::InstanceWarnings]),
    // History retry exercises can leave orphan folders from failed jobs.
    (Call::OrphanedJobsRetry, &[]),
    (Call::OrphanedJobsRetryAll, &[Call::OrphanedJobsRetry]),
    (Call::OrphanedJobsDelete, &[]),
    (Call::OrphanedJobsDeleteAll, &[]),
    // The category exercise leaves the queue resumed so history fixtures can download.
    (Call::HistoryList, &[Call::QueueSetCategory]),
    (Call::HistoryListIfChanged, &[Call::HistoryList]),
    // HistoryList enables the news server, which starts disabled.
    (Call::HistoryRetry, &[Call::HistoryList]),
    (Call::HistoryRetryAll, &[Call::HistoryList, Call::QueueStop]),
    (Call::HistoryAbortPostProcessing, &[Call::HistoryList]),
    (Call::HistoryMarkCompleted, &[Call::HistoryList]),
    (Call::HistoryArchive, &[Call::HistoryList]),
    (Call::HistoryArchiveAll, &[Call::HistoryList]),
    (
        Call::HistoryDelete,
        &[Call::HistoryList, Call::HistoryArchive],
    ),
    // The bulk deletion check needs a job in the archive.
    (
        Call::HistoryDeleteAll,
        &[Call::HistoryList, Call::HistoryArchiveAll],
    ),
    (Call::InstanceLog, &[]),
    (Call::InstanceCategories, &[]),
    (Call::InstanceScripts, &[]),
    (Call::InstanceTranslate, &[]),
    (Call::InstancePausePostProcessing, &[]),
    (Call::InstanceResumePostProcessing, &[]),
    (Call::InstanceReadRssFeeds, &[]),
    (Call::InstanceScanWatchedFolder, &[]),
    (Call::InstanceResetQuota, &[]),
    // The seeded history downloads give the server nonzero statistics.
    (Call::ServersStatistics, &[Call::HistoryList]),
    (Call::ServersTest, &[]),
    (Call::ServersUnblock, &[Call::HistoryList]),
    (Call::ServersDisconnect, &[]),
    (Call::InstanceConfigSet, &[]),
    (Call::InstanceConfigResetToDefault, &[]),
    (Call::InstanceConfigSaveServer, &[]),
    (
        Call::InstanceConfigDeleteServer,
        &[Call::InstanceConfigSaveServer],
    ),
    (Call::InstanceConfigSaveCategory, &[]),
    (
        Call::InstanceConfigDeleteCategory,
        &[Call::InstanceConfigSaveCategory],
    ),
    (Call::InstanceConfigSaveRssFeed, &[]),
    (
        Call::InstanceConfigDeleteRssFeed,
        &[Call::InstanceConfigSaveRssFeed],
    ),
    (Call::InstanceConfigSaveSorter, &[]),
    (
        Call::InstanceConfigDeleteSorter,
        &[Call::InstanceConfigSaveSorter],
    ),
    (Call::InstanceConfigCreateBackup, &[]),
    (Call::InstanceConfigDeleteLogs, &[]),
    (Call::InstanceConfigRegenerateCertificates, &[]),
    (Call::InstanceConfigRegenerateNzbKey, &[]),
];
const RUN_LAST: &[LiveArm] = &[
    (Call::InstanceConfigRegenerateApiKey, &[]),
    // Lifecycle exercises use the rotated API key and require a running instance.
    (
        Call::InstanceRestart,
        &[Call::InstanceConfigRegenerateApiKey],
    ),
    (
        Call::InstanceRestartAndRepairQueue,
        &[Call::InstanceConfigRegenerateApiKey, Call::InstanceRestart],
    ),
    (
        Call::InstanceShutDown,
        &[
            Call::InstanceConfigRegenerateApiKey,
            Call::InstanceRestartAndRepairQueue,
        ],
    ),
];
const SKIPPED: &[(Call, &str)] = &[(
    Call::InstanceTestPerformance,
    "permanently skipped because it writes up to 480 MiB per folder and downloads from sabnzbd.org",
)];

fn ordered_calls<'a, T>(run: &'a [T], run_last: &'a [T]) -> impl Iterator<Item = &'a T> {
    run.iter().chain(run_last)
}

#[test]
fn live_schedule_covers_catalog_skipping_only_performance() {
    assert_eq!(
        SKIPPED.iter().map(|&(call, _)| call).collect::<Vec<_>>(),
        [Call::InstanceTestPerformance]
    );
    let mut accounted = HashSet::new();
    for &(call, _) in ordered_calls(RUN, RUN_LAST) {
        record_live_call(&mut accounted, call).unwrap();
    }
    assert_live_call_coverage(accounted);
}

#[test]
fn live_dependencies_name_earlier_arms() {
    let mut earlier = HashSet::new();
    for &(call, needs) in ordered_calls(RUN, RUN_LAST) {
        for dependency in needs {
            assert!(
                earlier.contains(dependency),
                "{call:?} depends on {dependency:?}, which must be scheduled earlier"
            );
        }
        earlier.insert(call);
    }
}

#[test]
#[ignore = "runs with just integration to check the live suite's call order"]
fn last_calls_follow_all_ordinary_calls() {
    let run = ["ordinary first", "ordinary second"];
    let run_last = ["last first", "last second"];
    assert_eq!(
        ordered_calls(&run, &run_last).copied().collect::<Vec<_>>(),
        [
            "ordinary first",
            "ordinary second",
            "last first",
            "last second"
        ]
    );
}

#[tokio::test]
#[ignore = "exercises Call::ALL against the live rig, with destructive calls last"]
#[expect(
    clippy::too_many_lines,
    reason = "the exhaustive live dispatch runs against one rig and keeps each call next to its exercise"
)]
async fn all_calls_run_or_have_a_reason() -> rig::Result<()> {
    let mut rig = Rig::load(Stage::Http)?;
    let client = rig.builder().await?.build()?;
    let handle = client.queue();
    let mut pack_job = None;
    let mut sort_job = None;
    run_live_schedule(async |call| {
        let pack = || pack_job.as_ref().ok_or("expected a queued pack");
        match call {
            Call::Version => check_version(&client).await?,
            Call::CheckCredential => check_api_key(&client).await?,
            Call::QueueList => check_initial_queue(&client).await?,
            Call::QueueAddUrl => add_url_queues_a_placeholder(&handle).await?,
            Call::QueueAddUpload => add_upload_with_nzb_key(&rig, &handle).await?,
            Call::QueueAddPath => {
                pack_job = Some(add_paused_path(&handle, "/nzb/pack-slow.nzb", "Live Pack").await?);
            }
            Call::QueuePause => check_queue_pause(&handle, true).await?,
            Call::QueueResume => check_queue_pause(&handle, false).await?,
            Call::QueuePauseFor => check_timed_pause(&handle).await?,
            Call::QueueSetSpeedLimit => check_speed_limit(&handle, Some(204_800)).await?,
            Call::QueueSetSpeedLimitPercent => check_speed_limit_percent(&client).await?,
            Call::QueueClearSpeedLimit => check_speed_limit(&handle, None).await?,
            Call::QueueSetOnFinishAction => {
                check_finish_action(
                    &handle,
                    Some((
                        input::OnFinishAction::HibernateMachine,
                        OnFinishAction::HibernateMachine,
                    )),
                )
                .await?;
            }
            Call::QueueClearOnFinishAction => check_finish_action(&handle, None).await?,
            Call::QueueSort => sort_job = Some(sort_queue(&handle, pack()?).await?),
            Call::QueueMoveJob => {
                move_job_to_top(&handle, sort_job.as_ref().ok_or("expected a second job")?).await?;
            }
            Call::QueueResumeJobs => {
                let sorted = sort_job.as_ref().ok_or("expected a second job")?;
                resume_queue_jobs(&handle, pack()?, sorted).await?;
            }
            Call::QueuePauseJobs => {
                let sorted = sort_job.take().ok_or("expected a second job")?;
                pause_queue_jobs(&handle, pack()?, sorted).await?;
            }
            Call::QueueSetPriority => change_job_priority(&handle, pack()?).await?,
            Call::QueueRename => rename_job(&handle, pack()?).await?,
            Call::QueueSetScript => change_job_script(&rig, &handle, pack()?).await?,
            Call::QueueSetPostProcessingLevel => {
                change_job_post_processing(&handle, pack()?).await?;
            }
            Call::QueueSetCategory => change_job_category(&handle, pack()?).await?,
            Call::QueueStop => stop_job(&handle).await?,
            Call::QueueFiles => read_job_files(&handle, pack()?).await?,
            Call::QueueMoveFiles => move_job_files(&handle, pack()?).await?,
            Call::QueueDeleteFiles => delete_job_files(&handle, pack()?).await?,
            Call::QueueDelete => delete_queue_job(&handle).await?,
            Call::QueueDeleteAll => purge_queue(&handle, pack()?).await?,
            Call::HistoryList => history_default_limit_lists_every_job(&rig, &client).await?,
            Call::HistoryListIfChanged => {
                history_poll_returns_none_for_current_counter(&client).await?;
            }
            Call::HistoryRetry => retry_history_job(&rig, &client).await?,
            Call::HistoryRetryAll => retry_all_history_jobs(&client).await?,
            Call::HistoryAbortPostProcessing => {
                abort_history_post_processing(&rig, &client).await?;
            }
            Call::HistoryMarkCompleted => mark_history_completed(&rig, &client).await?,
            Call::HistoryArchive => archive_history_job(&client).await?,
            Call::HistoryArchiveAll => archive_all_history_jobs(&client).await?,
            Call::HistoryDelete => delete_history_job(&client).await?,
            Call::HistoryDeleteAll => delete_all_history_jobs(&rig, &client).await?,
            Call::InstanceStatus => instance_status_with_and_without_dashboard(&client).await?,
            Call::InstanceWarnings => instance_reads_logged_warning(&client).await?,
            Call::InstanceClearWarnings => instance_clears_warnings(&client).await?,
            Call::InstanceLog => instance_controls::reads_log(&client).await?,
            Call::InstanceCategories => instance_controls::lists_categories(&client).await?,
            Call::InstanceScripts => instance_controls::lists_scripts(&rig, &client).await?,
            Call::InstanceTranslate => instance_controls::translates(&client).await?,
            Call::InstancePausePostProcessing => {
                instance_controls::pauses_post_processing(&client).await?;
            }
            Call::InstanceResumePostProcessing => {
                instance_controls::resumes_post_processing(&client).await?;
            }
            Call::InstanceReadRssFeeds => instance_controls::reads_rss_feeds(&rig, &client).await?,
            Call::InstanceScanWatchedFolder => {
                instance_controls::scans_watched_folder(&rig, &client).await?;
            }
            Call::InstanceResetQuota => instance_controls::resets_quota(&client).await?,
            Call::InstanceConfigGet => reads_whole_config_and_each_section(&client).await?,
            Call::InstanceConfigSet => config_upkeep::changes_stored_settings(&client).await?,
            Call::InstanceConfigSaveServer => {
                config_objects::saves_server(&client).await?;
                config_objects::probe_server_passwords(&rig, &client).await?;
            }
            Call::InstanceConfigDeleteServer => config_objects::deletes_server(&client).await?,
            Call::InstanceConfigSaveCategory => config_objects::saves_category(&client).await?,
            Call::InstanceConfigDeleteCategory => config_objects::deletes_category(&client).await?,
            Call::InstanceConfigSaveRssFeed => config_objects::saves_rss_feed(&client).await?,
            Call::InstanceConfigDeleteRssFeed => config_objects::deletes_rss_feed(&client).await?,
            Call::InstanceConfigSaveSorter => config_objects::saves_sorter(&client).await?,
            Call::InstanceConfigDeleteSorter => config_objects::deletes_sorter(&client).await?,
            Call::InstanceConfigResetToDefault => {
                config_upkeep::resets_misc_settings(&client).await?;
            }
            Call::InstanceConfigCreateBackup => {
                config_upkeep::creates_config_backup(&rig, &client).await?;
            }
            Call::InstanceConfigDeleteLogs => config_upkeep::deletes_log_files(&client).await?,
            Call::InstanceConfigRegenerateCertificates => {
                config_upkeep::regenerates_certificates(&rig, &client).await?;
            }
            Call::InstanceConfigRegenerateNzbKey => {
                config_upkeep::regenerates_nzb_key(&rig, &client).await?;
            }
            Call::InstanceConfigRegenerateApiKey => {
                config_upkeep::regenerates_api_key(&mut rig, &client).await?;
            }
            Call::ServersStatistics => {
                server_and_orphan_jobs::reads_server_statistics(&client).await?;
            }
            Call::ServersTest => server_and_orphan_jobs::tests_news_servers(&rig, &client).await?,
            Call::ServersUnblock => {
                server_and_orphan_jobs::unblocks_configured_server(&client).await?;
            }
            Call::ServersDisconnect => {
                server_and_orphan_jobs::disconnects_news_servers(&client).await?;
            }
            Call::OrphanedJobsRetry => server_and_orphan_jobs::retries_one_orphan(&client).await?,
            Call::OrphanedJobsRetryAll => {
                server_and_orphan_jobs::retries_all_orphans(&client).await?;
            }
            Call::OrphanedJobsDelete => server_and_orphan_jobs::deletes_one_orphan(&client).await?,
            Call::OrphanedJobsDeleteAll => {
                server_and_orphan_jobs::deletes_all_orphans(&client).await?;
            }
            Call::InstanceRestart => instance_controls::restarts(&rig).await?,
            Call::InstanceRestartAndRepairQueue => {
                instance_controls::restarts_with_queue_repair(&rig).await?;
            }
            Call::InstanceShutDown => instance_controls::shuts_down(&rig).await?,
            Call::InstanceTestPerformance => {
                return Err("performance test must stay skipped".into());
            }
            other => return Err(format!("missing live exercise for {other}").into()),
        }
        Ok(())
    })
    .await
}

async fn run_live_schedule(
    mut exercise: impl AsyncFnMut(Call) -> rig::Result<()>,
) -> rig::Result<()> {
    let mut accounted = HashSet::new();
    let mut failed_prerequisites = HashMap::<Call, Vec<Call>>::new();
    let mut report = Vec::new();
    for &(call, needs) in ordered_calls(RUN, RUN_LAST) {
        record_live_call(&mut accounted, call)?;
        let mut blockers = Vec::new();
        for failed in needs
            .iter()
            .filter_map(|dependency| failed_prerequisites.get(dependency))
            .flatten()
        {
            if !blockers.contains(failed) {
                blockers.push(*failed);
            }
        }
        if !blockers.is_empty() {
            report.push(format!(
                "{call:?} skipped: failed prerequisites {blockers:?}"
            ));
            failed_prerequisites.insert(call, blockers);
        } else if let Err(error) = catch_arm_failure(exercise(call)).await {
            report.push(format!("{call:?} failed: {error}"));
            failed_prerequisites.insert(call, vec![call]);
        }
    }
    assert_live_call_coverage(accounted);
    if report.is_empty() {
        Ok(())
    } else {
        Err(format!("live suite failures:\n{}", report.join("\n")).into())
    }
}

async fn catch_arm_failure(arm: impl Future<Output = rig::Result<()>>) -> rig::Result<()> {
    let mut arm = pin!(arm);
    // If an assertion panics, drop the arm after that poll and continue with the schedule.
    poll_fn(
        |cx| match catch_unwind(AssertUnwindSafe(|| arm.as_mut().poll(cx))) {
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

async fn instance_status_with_and_without_dashboard(client: &SabnzbdClient) -> rig::Result<()> {
    let instance = client.instance();
    let status = instance.status(&StatusOptions::new()).await?;
    assert!(status.dashboard.is_some());
    assert_eq!(status.version, client.version().await?.version);
    assert!(status.process_id > 0);
    assert_eq!(status.processor_score, None);
    assert_eq!(status.temporary_folder_speed_bytes_per_second, None);
    assert_eq!(status.completed_folder_speed_bytes_per_second, None);
    assert_eq!(status.internet_speed_bytes_per_second, None);

    let skipped = instance
        .status(&StatusOptions::new().skip_dashboard())
        .await?;
    assert!(skipped.dashboard.is_none());
    assert_eq!(skipped.process_id, status.process_id);
    Ok(())
}

async fn instance_reads_logged_warning(client: &SabnzbdClient) -> rig::Result<()> {
    let upload = NzbUpload::new("live-status-invalid.nzb", b"invalid NZB".to_vec())?;
    let rejected = client.queue().add_upload(&upload, &AddOptions::new()).await;
    assert!(
        matches!(rejected, Err(Error::InstanceFailure(_))),
        "{rejected:?}"
    );
    let warnings = client.instance().warnings().await?.warnings;
    assert!(
        warnings
            .iter()
            .any(|warning| warning.text.contains("live-status-invalid.nzb"))
    );
    Ok(())
}

async fn instance_clears_warnings(client: &SabnzbdClient) -> rig::Result<()> {
    let instance = client.instance();
    assert_ne!(instance.warnings().await?.warnings.len(), 0);
    instance.clear_warnings().await?;
    assert_eq!(
        instance.warnings().await?.warnings,
        [] as [sabnzbd_core::Warning; 0]
    );
    Ok(())
}

async fn check_version(client: &SabnzbdClient) -> rig::Result<()> {
    if client.version().await?.version.is_empty() {
        return Err("the rig returned an empty version".into());
    }
    Ok(())
}

async fn check_api_key(client: &SabnzbdClient) -> rig::Result<()> {
    let kind = client.check_credential().await?.credential;
    if kind != CredentialKind::ApiKey {
        return Err(format!("expected an API key, got {kind:?}").into());
    }
    Ok(())
}

fn record_live_call(accounted: &mut HashSet<Call>, call: Call) -> rig::Result<()> {
    if !accounted.insert(call) {
        return Err(format!("duplicate live exercise for {call}").into());
    }
    Ok(())
}

fn assert_live_call_coverage(mut accounted: HashSet<Call>) {
    for &(call, reason) in SKIPPED {
        assert!(!reason.trim().is_empty(), "missing skip reason for {call}");
        assert!(accounted.insert(call), "duplicate coverage for {call}");
    }
    for call in Call::ALL {
        assert!(
            accounted.contains(call),
            "{call} has no live exercise or skip reason"
        );
    }
}

async fn history_default_limit_lists_every_job(
    rig: &Rig,
    client: &SabnzbdClient,
) -> rig::Result<()> {
    rig.cap_history().await?;
    rig.enable_news_server().await?;
    let history = client.history();
    let baseline = history.list(&HistoryQuery::new()).await?;
    let added = seed_completed_history(client).await?;
    let complete = history.list(&HistoryQuery::new()).await?;
    assert_eq!(complete.jobs.len(), usize::try_from(complete.job_count)?);
    assert_ne!(complete.change_counter, baseline.change_counter);
    for id in added {
        assert!(complete.jobs.iter().any(|job| job.id == id));
    }
    assert_eq!(
        history
            .list(&HistoryQuery::new().limit(std::num::NonZeroU32::MIN))
            .await?
            .jobs
            .len(),
        1
    );
    assert_eq!(
        history.list(&HistoryQuery::new().archive()).await?.jobs,
        [] as [HistoryJob; 0]
    );
    Ok(())
}

async fn seed_completed_history(client: &SabnzbdClient) -> rig::Result<Vec<JobId>> {
    let mut added = Vec::new();
    for (path, name) in [
        ("/nzb/tiny-01.nzb", "Live History Tiny"),
        ("/nzb/small.nzb", "Live History Small"),
    ] {
        added.extend(
            client
                .queue()
                .add_path(
                    &input::NonBlank::new(path)?,
                    &AddOptions::new()
                        .name(name)
                        .script(input::ScriptChoice::NoScript),
                )
                .await?
                .job_ids,
        );
    }
    assert_eq!(added.len(), 2);
    wait_for_completed_history(&client.history(), &added).await?;
    Ok(added)
}

async fn wait_for_completed_history(
    history: &HistoryHandle<'_>,
    added: &[JobId],
) -> rig::Result<()> {
    let query = HistoryQuery::new()
        .statuses([input::HistoryJobStatus::Completed])
        .job_ids(input::NonEmpty::new(added.iter().cloned())?);
    wait_for(
        "the two seeded jobs to complete and post-processing to drain",
        history_poll(HISTORY_TIMEOUT),
        None,
        async |last| {
            let listed = history.list(&query).await?;
            *last = Some((listed.jobs.len(), listed.post_processing_jobs));
            if listed.jobs.len() == added.len() && listed.post_processing_jobs == 0 {
                assert!(
                    listed
                        .jobs
                        .iter()
                        .all(|job| job.status == HistoryJobStatus::Completed)
                );
                Ok(Some(()))
            } else {
                Ok(None)
            }
        },
        async |last| match last {
            Some((jobs, post_processing)) => format!(
                "listed {jobs} of {} jobs; post-processing count was {post_processing}",
                added.len()
            ),
            None => "no history reply received".to_owned(),
        },
    )
    .await
}

async fn history_poll_returns_none_for_current_counter(client: &SabnzbdClient) -> rig::Result<()> {
    let history = client.history();
    let query = HistoryQuery::new().search("Live History");
    let current = history.list(&query).await?;
    assert_eq!(current.jobs.len(), 2);
    let changed = history.list_if_changed(&query, 0).await?;
    assert_eq!(changed.as_ref(), Some(&current));
    assert_eq!(
        history
            .list_if_changed(&query, current.change_counter)
            .await?,
        None
    );
    Ok(())
}

async fn check_initial_queue(client: &SabnzbdClient) -> rig::Result<()> {
    let queue = client.queue().list(&QueueQuery::default()).await?;
    assert_eq!(queue.version, client.version().await?.version);
    assert!(
        queue.jobs.is_empty(),
        "the fresh rig starts with an empty queue"
    );
    Ok(())
}

async fn check_queue_pause(queue: &QueueHandle<'_>, paused: bool) -> rig::Result<()> {
    if paused {
        queue.pause().await?;
    } else {
        queue.resume().await?;
    }
    assert_eq!(queue.list(&QueueQuery::new()).await?.paused, paused);
    Ok(())
}

async fn check_timed_pause(queue: &QueueHandle<'_>) -> rig::Result<()> {
    let duration = Duration::from_secs(300);
    queue.pause_for(duration.try_into()?).await?;
    let after = queue.list(&QueueQuery::new()).await?;
    assert!(after.paused);
    let remaining = after
        .pause_time_left
        .ok_or("timed pause did not appear in the queue")?;
    assert!(remaining > Duration::from_secs(240) && remaining <= duration);
    Ok(())
}

async fn check_speed_limit(queue: &QueueHandle<'_>, rate: Option<u64>) -> rig::Result<()> {
    if let Some(bytes_per_second) = rate {
        queue.set_speed_limit(bytes_per_second.try_into()?).await?;
    } else {
        queue.clear_speed_limit().await?;
    }
    assert_eq!(
        queue
            .list(&QueueQuery::new())
            .await?
            .speed_limit_bytes_per_second,
        rate
    );
    Ok(())
}

#[expect(
    clippy::print_stderr,
    reason = "the live run must report each rate received from the instance"
)]
async fn check_speed_limit_percent(client: &SabnzbdClient) -> rig::Result<()> {
    let queue = client.queue();
    let config = client.instance_config();
    let restore_bandwidth = MiscSettings::new(["bandwidth_max"])?;
    config
        .set(WritableSetting::new(Section::Misc, "bandwidth_max")?.change("10M")?)
        .await?;

    let readings = async {
        let mut readings = Vec::new();
        for percent in [50, 1, 100] {
            queue.set_speed_limit_percent(percent.try_into()?).await?;
            let rate = queue
                .list(&QueueQuery::new())
                .await?
                .speed_limit_bytes_per_second;
            eprintln!("SABnzbd reported {rate:?} bytes per second at {percent}% of 10 MiB/s");
            readings.push(rate);
        }
        Ok::<_, Box<dyn std::error::Error>>(readings)
    }
    .await;

    let cleared = queue.clear_speed_limit().await;
    let restored = config.reset_to_default(&restore_bandwidth).await;
    assert_eq!(
        readings?,
        [Some(5_242_880), Some(104_857), Some(10_485_760)]
    );
    cleared?;
    restored?;
    Ok(())
}

async fn check_finish_action(
    queue: &QueueHandle<'_>,
    action: Option<(input::OnFinishAction, OnFinishAction)>,
) -> rig::Result<()> {
    if let Some((action, _)) = &action {
        // The paused pack keeps the disposable queue from finishing.
        queue.set_on_finish_action(*action).await?;
    } else {
        queue.clear_on_finish_action().await?;
    }
    assert_eq!(
        queue.list(&QueueQuery::new()).await?.on_finish_action,
        action.map(|(_, expected)| expected)
    );
    Ok(())
}

async fn resume_queue_jobs(
    queue: &QueueHandle<'_>,
    pack: &JobId,
    extra: &JobId,
) -> rig::Result<()> {
    // Keep the jobs from downloading while their slot status changes.
    queue.pause().await?;
    let ids = [pack.clone(), extra.clone()];
    queue
        .resume_jobs(&input::NonEmpty::new(ids.iter().cloned())?)
        .await?;
    check_job_statuses(queue, ids, QueueJobStatus::Waiting).await
}

async fn pause_queue_jobs(queue: &QueueHandle<'_>, pack: &JobId, extra: JobId) -> rig::Result<()> {
    let ids = [pack.clone(), extra.clone()];
    let mut selection = ids.to_vec();
    selection.push(JobId::new("SABnzbd_nzo_doesnotexist")?);
    queue
        .pause_jobs(&input::NonEmpty::new(selection.iter().cloned())?)
        .await?;
    check_job_statuses(queue, ids, QueueJobStatus::Paused).await?;
    let remove = [extra];
    assert_eq!(
        queue
            .delete(
                &input::NonEmpty::new(remove.iter().cloned())?,
                &DeleteOptions::new().delete_files()
            )
            .await?
            .deleted_job_ids,
        remove
    );
    queue.resume().await?;
    Ok(())
}

async fn sort_queue(queue: &QueueHandle<'_>, pack: &JobId) -> rig::Result<JobId> {
    let second = add_paused_path(queue, "/nzb/slow-bravo.nzb", "Live Bravo").await?;
    let all_jobs = QueueQuery::new();
    queue
        .sort(QueueSortKey::Name, SortDirection::Ascending)
        .await?;
    let ascending = queue.list(&all_jobs).await?;
    assert!(ascending.jobs.iter().map(|job| &job.id).eq([&second, pack]));
    queue
        .sort(QueueSortKey::Name, SortDirection::Descending)
        .await?;
    let descending = queue.list(&all_jobs).await?;
    assert!(
        descending
            .jobs
            .iter()
            .map(|job| &job.id)
            .eq([pack, &second])
    );
    Ok(second)
}

async fn check_job_statuses(
    queue: &QueueHandle<'_>,
    ids: [JobId; 2],
    status: QueueJobStatus,
) -> rig::Result<()> {
    let after = queue
        .list(&QueueQuery::new().job_ids(input::NonEmpty::new(ids)?))
        .await?;
    assert_eq!(after.jobs.len(), 2);
    for job in after.jobs {
        assert_eq!(job.status, status, "job {}", job.name);
    }
    Ok(())
}

async fn add_url_queues_a_placeholder(queue: &QueueHandle<'_>) -> rig::Result<()> {
    for (url, name) in [
        ("http://fakenews:8000/slow/600/slow-foxtrot.nzb", "Live URL"),
        (
            "HTTP://fakenews:8000/slow/600/slow-golf.nzb",
            "Live uppercase URL",
        ),
    ] {
        #[expect(
            clippy::print_stderr,
            reason = "the opt-in live rig reports the instance's addurl answer for each fixture"
        )]
        let ids = {
            let result = queue
                .add_url(&input::NzbUrl::new(url)?, &AddOptions::new().name(name))
                .await;
            eprintln!("SABnzbd addurl for {url}: {result:?}");
            result?.job_ids
        };
        assert_eq!(ids.len(), 1, "{url}");
        let reply = queue
            .list(&QueueQuery::new().job_ids(input::NonEmpty::new(ids.clone())?))
            .await?;
        let [job] = reply.jobs.as_slice() else {
            return Err(format!("expected one URL placeholder for {url}").into());
        };
        assert_eq!(job.status, QueueJobStatus::Grabbing, "{url}");
        assert_eq!(
            queue
                .delete(
                    &input::NonEmpty::new(ids.iter().cloned())?,
                    &DeleteOptions::new().delete_files()
                )
                .await?
                .deleted_job_ids,
            ids
        );
    }
    Ok(())
}

async fn add_upload_with_nzb_key(rig: &Rig, queue: &QueueHandle<'_>) -> rig::Result<()> {
    let client = rig.nzb_key_builder().await?.build()?;
    assert_eq!(
        client.check_credential().await?.credential,
        CredentialKind::NzbKey
    );
    let options = AddOptions::new()
        .paused()
        .script(input::ScriptChoice::NoScript);
    let upload = rig.upload("small.nzb", "small.txt")?;
    let ids = client
        .queue()
        .add_upload(&upload, &options.clone().password("live-password"))
        .await?
        .job_ids;
    assert_eq!(ids.len(), 1);
    let reply = queue
        .list(&QueueQuery::new().job_ids(input::NonEmpty::new(ids.clone())?))
        .await?;
    let [job] = reply.jobs.as_slice() else {
        return Err("expected one uploaded job".into());
    };
    assert_eq!(job.status, QueueJobStatus::Paused);
    assert_eq!(job.password.as_deref(), Some("live-password"));
    assert_eq!(
        queue
            .delete(
                &input::NonEmpty::new(ids.iter().cloned())?,
                &DeleteOptions::new().delete_files()
            )
            .await?
            .deleted_job_ids,
        ids
    );

    let archive = rig.upload("bundle.zip", "bundle.zip")?;
    let archive_ids = client.queue().add_upload(&archive, &options).await?.job_ids;
    assert_eq!(archive_ids.len(), 2);
    assert_eq!(
        queue
            .delete(
                &input::NonEmpty::new(archive_ids.iter().cloned())?,
                &DeleteOptions::new().delete_files()
            )
            .await?
            .deleted_job_ids,
        archive_ids
    );
    Ok(())
}

async fn add_paused_path(queue: &QueueHandle<'_>, path: &str, name: &str) -> rig::Result<JobId> {
    let ids = queue
        .add_path(
            &input::NonBlank::new(path)?,
            &AddOptions::new().name(name).paused(),
        )
        .await?
        .job_ids;
    let [id] = <[JobId; 1]>::try_from(ids).map_err(|_ids| "the rig did not add exactly one job")?;
    let reply = queue
        .list(&QueueQuery::new().job_ids(input::NonEmpty::one(id.clone())))
        .await?;
    let [job] = reply.jobs.as_slice() else {
        return Err("expected one job added by path".into());
    };
    assert_eq!(job.name, name);
    assert_eq!(job.status, QueueJobStatus::Paused);
    Ok(id)
}

async fn queued_job(queue: &QueueHandle<'_>, id: &JobId) -> rig::Result<QueueJob> {
    let jobs = queue
        .list(&QueueQuery::new().job_ids(input::NonEmpty::one(id.clone())))
        .await?
        .jobs;
    let [job] = <[QueueJob; 1]>::try_from(jobs).map_err(|_jobs| "expected one queued job")?;
    assert_eq!(&job.id, id);
    Ok(job)
}

async fn move_job_to_top(queue: &QueueHandle<'_>, id: &JobId) -> rig::Result<()> {
    let query = QueueQuery::new();
    let before = queue.list(&query).await?;
    assert_eq!(before.jobs.get(1).map(|job| &job.id), Some(id));
    assert_eq!(queue.move_job(id, 0).await?.position, 0);
    let after = queue.list(&query).await?;
    assert_eq!(
        after.jobs.first().map(|job| (&job.id, job.position)),
        Some((id, 0))
    );
    Ok(())
}

async fn change_job_priority(queue: &QueueHandle<'_>, id: &JobId) -> rig::Result<()> {
    queue.pause().await?;
    assert_eq!(queued_job(queue, id).await?.status, QueueJobStatus::Paused);
    let position = queue.set_priority(id, input::Priority::Low).await?.position;
    let job = queued_job(queue, id).await?;
    assert_eq!(job.position, position);
    assert_eq!(job.priority, Priority::Low);
    assert_eq!(job.status, QueueJobStatus::Waiting);
    Ok(())
}

async fn rename_job(queue: &QueueHandle<'_>, id: &JobId) -> rig::Result<()> {
    queue
        .rename(
            id,
            &input::NonBlank::new("Live Renamed Pack")?,
            Some("live-renamed-password"),
        )
        .await?;
    let job = queued_job(queue, id).await?;
    assert_eq!(job.name, "Live Renamed Pack");
    assert_eq!(job.password.as_deref(), Some("live-renamed-password"));
    Ok(())
}

async fn change_job_script(rig: &Rig, queue: &QueueHandle<'_>, id: &JobId) -> rig::Result<()> {
    rig.enable_scripts().await?;
    queue
        .set_script(
            id,
            &input::ScriptChoice::Named(input::ScriptName::new("ok.sh")?),
        )
        .await?;
    assert_eq!(
        queued_job(queue, id).await?.script.as_deref(),
        Some("ok.sh")
    );
    queue.set_script(id, &input::ScriptChoice::NoScript).await?;
    assert_eq!(queued_job(queue, id).await?.script, None);
    queue
        .set_script(
            id,
            &input::ScriptChoice::Named(input::ScriptName::new("ok.sh")?),
        )
        .await?;
    assert_eq!(
        queued_job(queue, id).await?.script.as_deref(),
        Some("ok.sh")
    );
    Ok(())
}

async fn change_job_post_processing(queue: &QueueHandle<'_>, id: &JobId) -> rig::Result<()> {
    queue
        .set_post_processing_level(id, input::PostProcessingLevel::Repair)
        .await?;
    assert_eq!(
        queued_job(queue, id).await?.post_processing_level,
        PostProcessingLevel::Repair
    );
    Ok(())
}

async fn change_job_category(queue: &QueueHandle<'_>, id: &JobId) -> rig::Result<()> {
    let movies = input::CategoryName::named("movies")?;
    queue.set_category(id, &movies).await?;
    let job = queued_job(queue, id).await?;
    assert_eq!(job.category, Some(CategoryName::Named("movies".into())));
    assert_eq!(job.priority, Priority::Normal);
    assert_eq!(job.post_processing_level, PostProcessingLevel::Delete);
    assert_eq!(job.script, None);
    queue.pause_jobs(&input::NonEmpty::one(id.clone())).await?;
    queue.resume().await?;
    Ok(())
}

async fn stop_job(queue: &QueueHandle<'_>) -> rig::Result<()> {
    let job = add_paused_path(queue, "/nzb/slow-hotel.nzb", "Live Stop").await?;
    queue.stop(&job).await?;
    let after = queue
        .list(&QueueQuery::new().job_ids(input::NonEmpty::one(job)))
        .await?;
    assert_eq!(after.jobs, [] as [QueueJob; 0]);
    Ok(())
}

async fn read_job_files(queue: &QueueHandle<'_>, job: &JobId) -> rig::Result<()> {
    let files = queue.files(job).await?.job_files;
    assert_eq!(files.len(), 4);
    assert!(files.iter().any(|file| file.name == "pack.7z"));
    let page = queue.files_page(job, 1, NonZeroUsize::MIN).await?;
    assert_eq!((page.job_files.len(), page.total), (1, 4));
    let matching = queue
        .list(&QueueQuery::new().job_ids(input::NonEmpty::one(job.clone())))
        .await?;
    assert!(matching.jobs.iter().map(|slot| &slot.id).eq([job]));
    Ok(())
}

async fn move_job_files(queue: &QueueHandle<'_>, job: &JobId) -> rig::Result<()> {
    let files = queue.files(job).await?.job_files;
    let (first, rest) = files.split_first().ok_or("pack has no files to move")?;
    queue
        .move_files(
            job,
            &input::NonEmpty::one(first.id.clone()),
            FileMove::Bottom,
        )
        .await?;
    let after = queue.files(job).await?.job_files;
    assert_eq!(
        after.iter().map(|file| &file.id).collect::<Vec<_>>(),
        rest.iter()
            .chain([first])
            .map(|file| &file.id)
            .collect::<Vec<_>>(),
    );
    Ok(())
}

async fn delete_job_files(queue: &QueueHandle<'_>, job: &JobId) -> rig::Result<()> {
    let files = queue.files(job).await?.job_files;
    let (removed, remaining) = files.split_first().ok_or("pack has no files to delete")?;
    let selection = std::slice::from_ref(&removed.id);
    assert_eq!(
        queue
            .delete_files(job, &input::NonEmpty::new(selection.iter().cloned())?)
            .await?
            .deleted_job_file_ids,
        selection
    );
    let after = queue.files(job).await?.job_files;
    assert_eq!(
        after.iter().map(|file| &file.id).collect::<Vec<_>>(),
        remaining.iter().map(|file| &file.id).collect::<Vec<_>>(),
    );
    Ok(())
}

async fn delete_queue_job(queue: &QueueHandle<'_>) -> rig::Result<()> {
    let job = add_paused_path(queue, "/nzb/small.nzb", "Live Select Delete").await?;
    let selection = std::slice::from_ref(&job);
    let query = QueueQuery::new().job_ids(input::NonEmpty::one(job.clone()));
    assert_eq!(queue.list(&query).await?.jobs.len(), 1);
    assert_eq!(
        queue
            .delete(
                &input::NonEmpty::new(selection.iter().cloned())?,
                &DeleteOptions::new().delete_files()
            )
            .await?
            .deleted_job_ids,
        selection
    );
    assert_eq!(queue.list(&query).await?.jobs, [] as [QueueJob; 0]);
    Ok(())
}

async fn purge_queue(queue: &QueueHandle<'_>, pack_job: &JobId) -> rig::Result<()> {
    let filtered = add_paused_path(queue, "/nzb/fresh.nzb", "Live Filtered Purge").await?;
    assert_eq!(
        queue
            .delete_all(&QueueDeleteAll::new().search(input::NonBlank::new("Filtered Purge")?))
            .await?
            .deleted_job_ids,
        [filtered]
    );
    let after = queue.list(&QueueQuery::new()).await?;
    assert_eq!(
        after.jobs.iter().map(|slot| &slot.id).collect::<Vec<_>>(),
        [pack_job]
    );
    assert_eq!(
        queue
            .delete_all(&QueueDeleteAll::new())
            .await?
            .deleted_job_ids,
        std::slice::from_ref(pack_job)
    );
    assert_eq!(
        queue.list(&QueueQuery::new()).await?.jobs,
        [] as [QueueJob; 0]
    );
    assert_eq!(
        queue
            .delete_all(&QueueDeleteAll::new())
            .await?
            .deleted_job_ids,
        [] as [JobId; 0]
    );
    Ok(())
}
