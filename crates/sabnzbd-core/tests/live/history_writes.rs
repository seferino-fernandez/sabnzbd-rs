use super::{
    rig::{Result, Rig},
    wait::{ABORT_TIMEOUT, HISTORY_TIMEOUT, history_poll, wait_for},
};
use sabnzbd_core::input;
use sabnzbd_core::{
    AddOptions, DeleteOptions, HistoryBulkFilter, HistoryHandle, HistoryJob, HistoryJobStatus,
    HistoryQuery, JobId, QueueQuery, RetryOptions, SabnzbdClient,
};
use std::{slice, time::Duration};

pub(super) async fn retry_history_job(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    let failed = seed_failed(client, "/nzb/gone.nzb", "Live Retry Failed").await?;
    let retried = history
        .retry(&failed.id, &RetryOptions::new())
        .await?
        .job_id;
    assert_ne!(retried, failed.id);
    assert_missing(&history, &failed.id).await?;
    wait_for_status(client, &retried, HistoryJobStatus::Failed, HISTORY_TIMEOUT).await?;

    let failed_upload = seed_failed(client, "/nzb/gone-2.nzb", "Live Retry Upload").await?;
    let replacement = rig.upload("small.nzb", "small.nzb")?;
    let replaced = history
        .retry(
            &failed_upload.id,
            &RetryOptions::new().nzb(replacement).password("retry-pw"),
        )
        .await?
        .job_id;
    assert_ne!(replaced, failed_upload.id);
    assert_missing(&history, &failed_upload.id).await?;
    wait_for_status(
        client,
        &replaced,
        HistoryJobStatus::Completed,
        HISTORY_TIMEOUT,
    )
    .await?;
    Ok(())
}

pub(super) async fn retry_all_history_jobs(client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    // The queue stop check leaves a retryable 3 MiB download with slow articles.
    let stopped = named_job(&history, "Live Stop").await?;
    history
        .delete(
            &input::NonEmpty::new(slice::from_ref(&stopped.id).iter().cloned())?,
            &DeleteOptions::new().delete_files(),
        )
        .await?;
    assert_missing(&history, &stopped.id).await?;

    let failed = seed_failed(client, "/nzb/gone.nzb", "Live Retry All").await?;
    let outcome = history.retry_all().await?;
    assert_ne!(outcome.job_ids, [] as [JobId; 0]);
    assert!(!outcome.job_ids.contains(&failed.id));
    assert_missing(&history, &failed.id).await?;
    let mut saw_seeded_retry = false;
    for id in &outcome.job_ids {
        let job = wait_for_status(client, id, HistoryJobStatus::Failed, HISTORY_TIMEOUT).await?;
        if job.name == failed.name {
            saw_seeded_retry = true;
        }
    }
    assert!(saw_seeded_retry);
    Ok(())
}

pub(super) async fn abort_history_post_processing(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    rig.enable_scripts().await?;
    let history = client.history();
    let id = add_history_job(
        client,
        "/nzb/tiny-03.nzb",
        "Live History Abort",
        input::ScriptChoice::Named(input::ScriptName::new("sleep.sh")?),
    )
    .await?;
    wait_for_status(client, &id, HistoryJobStatus::Running, HISTORY_TIMEOUT).await?;
    history
        .delete(
            &input::NonEmpty::new(slice::from_ref(&id).iter().cloned())?,
            &DeleteOptions::new(),
        )
        .await?;
    assert_eq!(job(&history, &id).await?.status, HistoryJobStatus::Running);

    history.abort_post_processing(&id).await?;
    // The rig's shell script has a 90-second sleep. Its child can keep the output pipe open.
    let failed = wait_for_status(client, &id, HistoryJobStatus::Failed, ABORT_TIMEOUT).await?;
    assert_eq!(
        failed.failure_message.as_deref(),
        Some("Post-processing was aborted")
    );
    Ok(())
}

pub(super) async fn mark_history_completed(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    let failed = seed_failed(client, "/nzb/gone-2.nzb", "Live Mark Completed").await?;
    let temporary = failed.temporary_folder.ok_or("missing failed job folder")?;
    assert!(rig.job_path_exists(&temporary)?);

    history
        .mark_completed(&input::NonEmpty::new(
            slice::from_ref(&failed.id).iter().cloned(),
        )?)
        .await?;
    let completed = job(&history, &failed.id).await?;
    assert_eq!(completed.status, HistoryJobStatus::Completed);
    assert!(!completed.retryable);
    assert!(!rig.job_path_exists(&temporary)?);
    Ok(())
}

pub(super) async fn archive_history_job(client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    let id = named_job(&history, "Live History Tiny").await?.id;
    history
        .archive(&input::NonEmpty::new(slice::from_ref(&id).iter().cloned())?)
        .await?;
    assert_archived(&history, &id).await
}

pub(super) async fn archive_all_history_jobs(client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    let id = named_job(&history, "Live History Small").await?.id;
    history
        .archive_all(
            &HistoryBulkFilter::new()
                .completed_only()
                .search(input::NonBlank::new("Live*History*Small")?),
        )
        .await?;
    assert_archived(&history, &id).await
}

pub(super) async fn delete_history_job(client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    let archived = history
        .list(&HistoryQuery::new().archive().search("Live*History*Tiny"))
        .await?;
    let [job] = archived.jobs.as_slice() else {
        return Err("expected the archived tiny job".into());
    };
    history
        .delete(
            &input::NonEmpty::new(slice::from_ref(&job.id).iter().cloned())?,
            &DeleteOptions::new(),
        )
        .await?;
    assert_missing(&history, &job.id).await?;
    assert_eq!(
        history.list(&by_id(&job.id).archive()).await?.jobs,
        [] as [HistoryJob; 0]
    );
    Ok(())
}

pub(super) async fn delete_all_history_jobs(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    delete_failed_files(rig, client).await?;
    delete_completed_keeps_files(rig, client).await?;

    let history_query = HistoryQuery::new();
    let archive_query = HistoryQuery::new().archive();
    let empty = [] as [HistoryJob; 0];
    assert_ne!(history.list(&history_query).await?.jobs, empty);
    assert_ne!(history.list(&archive_query).await?.jobs, empty);
    history
        .delete_all(&HistoryBulkFilter::new(), &DeleteOptions::new())
        .await?;
    assert_eq!(history.list(&history_query).await?.jobs, empty);
    assert_eq!(history.list(&archive_query).await?.jobs, empty);
    Ok(())
}

async fn delete_failed_files(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    let failed = seed_failed(client, "/nzb/gone.nzb", "Live Delete Failed Files").await?;
    let temporary = failed.temporary_folder.ok_or("missing failed job folder")?;
    assert!(rig.job_path_exists(&temporary)?);
    history
        .delete_all(
            &HistoryBulkFilter::new()
                .failed_only()
                .search(input::NonBlank::new("Live*Delete*Failed*Files")?),
            &DeleteOptions::new().delete_files(),
        )
        .await?;
    assert_missing(&history, &failed.id).await?;
    assert!(!rig.job_path_exists(&temporary)?);
    Ok(())
}

async fn delete_completed_keeps_files(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let history = client.history();
    let id = add_history_job(
        client,
        "/nzb/tiny-02.nzb",
        "Live Delete Completed Files",
        input::ScriptChoice::NoScript,
    )
    .await?;
    let storage = wait_for_completed_folder(client, &id, HISTORY_TIMEOUT).await?;
    assert!(rig.job_path_exists(&storage)?);
    history
        .delete_all(
            &HistoryBulkFilter::new()
                .completed_only()
                .search(input::NonBlank::new("Live*Delete*Completed*Files")?),
            &DeleteOptions::new().delete_files(),
        )
        .await?;
    assert_missing(&history, &id).await?;
    assert!(rig.job_path_exists(&storage)?);
    Ok(())
}

async fn assert_archived(history: &HistoryHandle<'_>, id: &JobId) -> Result<()> {
    assert_missing(history, id).await?;
    let archived = history.list(&by_id(id).archive()).await?;
    let [job] = archived.jobs.as_slice() else {
        return Err("expected exactly one archived job".into());
    };
    assert_eq!(&job.id, id);
    assert!(job.archived);
    Ok(())
}

async fn assert_missing(history: &HistoryHandle<'_>, id: &JobId) -> Result<()> {
    assert_eq!(history.list(&by_id(id)).await?.jobs, [] as [HistoryJob; 0]);
    Ok(())
}

async fn named_job(history: &HistoryHandle<'_>, name: &str) -> Result<HistoryJob> {
    history
        .list(&HistoryQuery::new().search(name))
        .await?
        .jobs
        .into_iter()
        .find(|job| job.name == name)
        .ok_or_else(|| format!("missing job {name} in history").into())
}

async fn job(history: &HistoryHandle<'_>, id: &JobId) -> Result<HistoryJob> {
    history
        .list(&by_id(id))
        .await?
        .jobs
        .into_iter()
        .find(|job| &job.id == id)
        .ok_or_else(|| format!("missing job {} in history", id.as_str()).into())
}

async fn add_history_job(
    client: &SabnzbdClient,
    path: &str,
    name: &str,
    script: input::ScriptChoice,
) -> Result<JobId> {
    let jobs = client
        .queue()
        .add_path(
            &input::NonBlank::new(path)?,
            &AddOptions::new().name(name).script(script),
        )
        .await?
        .job_ids;
    let [id] = jobs.as_slice() else {
        return Err("expected one job from the rig NZB".into());
    };
    Ok(id.clone())
}

async fn seed_failed(client: &SabnzbdClient, path: &str, name: &str) -> Result<HistoryJob> {
    let id = add_history_job(client, path, name, input::ScriptChoice::NoScript).await?;
    wait_for_status(client, &id, HistoryJobStatus::Failed, HISTORY_TIMEOUT).await
}

fn by_id(id: &JobId) -> HistoryQuery {
    HistoryQuery::new().job_ids(input::NonEmpty::one(id.clone()))
}

async fn wait_for_status(
    client: &SabnzbdClient,
    id: &JobId,
    status: HistoryJobStatus,
    timeout: Duration,
) -> Result<HistoryJob> {
    let history = client.history();
    let query = by_id(id);
    wait_for(
        &format!("job {} to reach {status:?}", id.as_str()),
        history_poll(timeout),
        None,
        async |last_job| {
            let listed = history.list(&query).await?;
            if let Some(job) = listed.jobs.into_iter().find(|job| &job.id == id) {
                if job.status == status {
                    return Ok(Some(job));
                }
                *last_job = Some((job.name, job.status));
            }
            Ok(None)
        },
        async |last_job| location_diagnostic(client, &history, id, last_job).await,
    )
    .await
}

async fn wait_for_completed_folder(
    client: &SabnzbdClient,
    id: &JobId,
    timeout: Duration,
) -> Result<String> {
    let history = client.history();
    let query = by_id(id);
    wait_for(
        &format!("completed folder for job {}", id.as_str()),
        history_poll(timeout),
        None,
        async |last_job| {
            let listed = history.list(&query).await?;
            if let Some(job) = listed.jobs.into_iter().find(|job| &job.id == id) {
                if job.status == HistoryJobStatus::Completed
                    && let Some(folder) = job.completed_folder
                {
                    return Ok(Some(folder));
                }
                *last_job = Some((job.name, job.status));
            }
            Ok(None)
        },
        async |last_job| {
            let history_state = match history.list(&query).await {
                Ok(listed) => listed
                    .jobs
                    .into_iter()
                    .find(|job| &job.id == id)
                    .map(|job| (job.name, job.status)),
                Err(error) => {
                    return format!(
                        "last history record {last_job:?}; final history lookup failed: {error}"
                    );
                }
            };
            location_diagnostic(client, &history, id, history_state.or(last_job)).await
        },
    )
    .await
}

async fn location_diagnostic(
    client: &SabnzbdClient,
    history: &HistoryHandle<'_>,
    id: &JobId,
    last_job: Option<(String, HistoryJobStatus)>,
) -> String {
    if let Some(record) = last_job {
        return format!("last history record {record:?}");
    }

    let queued = match client
        .queue()
        .list(&QueueQuery::new().job_ids(input::NonEmpty::one(id.clone())))
        .await
    {
        Ok(queued) => queued,
        Err(error) => {
            return format!("job did not appear in history, queue lookup failed: {error}");
        }
    };
    if let Some(job) = queued.jobs.into_iter().find(|job| &job.id == id) {
        return format!(
            "job did not appear in history, queue status {:?}",
            job.status
        );
    }

    // The job may have moved from the queue to history after the last poll.
    let listed = match history.list(&by_id(id)).await {
        Ok(listed) => listed,
        Err(error) => {
            return format!("job was absent from the queue, history lookup failed: {error}");
        }
    };
    if let Some(job) = listed.jobs.into_iter().find(|job| &job.id == id) {
        return format!("history status after timeout {:?}", job.status);
    }
    "job was in neither history nor the queue".to_owned()
}
