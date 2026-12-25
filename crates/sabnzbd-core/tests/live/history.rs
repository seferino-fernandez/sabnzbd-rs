use super::{
    orphaned_jobs,
    queue::{add_paused, queued_job},
    rig::{Live, Result, wait_for},
};
use sabnzbd_core::{
    DeleteOptions, HistoryBulkFilter, HistoryJob, HistoryJobStatus, HistoryQuery, JobId,
    RetryOptions,
    input::{NonBlank, NonEmpty},
};
use std::num::NonZeroU32;

/// Puts a job in history as failed, by stopping it before anything is downloaded.
pub(super) async fn failed_job(live: &Live<'_>, name: &str) -> Result<HistoryJob> {
    let id = add_paused(live, name).await?;
    live.client.queue().stop(&id).await?;
    wait_for("the stopped job to fail", async || {
        // `SABnzbd` 5.1.3 can miss that a job is waiting for post-processing. This call makes it
        // look again.
        live.client.instance().resume_post_processing().await?;
        let listed = live.client.history().list(&by_id(&id)).await?;
        Ok(match <[HistoryJob; 1]>::try_from(listed.jobs) {
            Ok([job])
                if job.status == HistoryJobStatus::Failed && listed.post_processing_jobs == 0 =>
            {
                Ok(job)
            }
            Ok([job]) => Err(format!("{:?}", job.status)),
            Err(jobs) => Err(format!("{} jobs in history", jobs.len())),
        })
    })
    .await
}

fn by_id(id: &JobId) -> HistoryQuery {
    HistoryQuery::new().job_ids(NonEmpty::one(id.clone()))
}

async fn ids(live: &Live<'_>, query: HistoryQuery) -> Result<Vec<JobId>> {
    let history = live.client.history().list(&query).await?;
    Ok(history.jobs.into_iter().map(|job| job.id).collect())
}

async fn is_listed(live: &Live<'_>, id: &JobId) -> Result<bool> {
    Ok(!ids(live, by_id(id)).await?.is_empty())
}

async fn is_archived(live: &Live<'_>, id: &JobId) -> Result<bool> {
    Ok(!ids(live, by_id(id).archive()).await?.is_empty())
}

pub(super) async fn lists(live: &Live<'_>) -> Result<()> {
    let first = failed_job(live, "Live.History.One").await?.id;
    let second = failed_job(live, "Live.History.Two").await?.id;
    // The rig sets `history_limit` to 1, which the instance applies when a request has no limit.
    let all = ids(live, HistoryQuery::new()).await?;
    assert!(all.contains(&first) && all.contains(&second), "{all:?}");
    let limited = ids(live, HistoryQuery::new().limit(NonZeroU32::MIN)).await?;
    assert_eq!(limited.len(), 1);
    let found = ids(live, HistoryQuery::new().search("Live.History.One")).await?;
    assert_eq!(found, [first]);
    Ok(())
}

pub(super) async fn lists_if_changed(live: &Live<'_>) -> Result<()> {
    let history = live.client.history();
    failed_job(live, "Live.History.Changed").await?;
    let query = HistoryQuery::new();
    let current = history.list(&query).await?;
    let unchanged = history
        .list_if_changed(&query, current.change_counter)
        .await?;
    assert_eq!(unchanged, None);
    assert_eq!(history.list_if_changed(&query, 0).await?, Some(current));
    Ok(())
}

pub(super) async fn deletes(live: &Live<'_>) -> Result<()> {
    let id = failed_job(live, "Live.History.Delete").await?.id;
    live.client
        .history()
        .delete(
            &NonEmpty::one(id.clone()),
            &DeleteOptions::new().delete_files(),
        )
        .await?;
    assert!(!is_listed(live, &id).await?);
    assert!(!is_archived(live, &id).await?);
    // Without `del_files`, the folder stays as an orphaned job.
    assert!(!orphaned_jobs::is_listed(live, "Live.History.Delete").await?);
    Ok(())
}

pub(super) async fn deletes_all(live: &Live<'_>) -> Result<()> {
    let history = live.client.history();
    let matching = failed_job(live, "Live.History.Purge.One").await?.id;
    let other = failed_job(live, "Live.History.Purge.Two").await?.id;
    let filter = HistoryBulkFilter::new()
        .failed_only()
        .search(NonBlank::new("Live.History.Purge.One")?);
    history
        .delete_all(&filter, &DeleteOptions::new().delete_files())
        .await?;
    assert!(!is_listed(live, &matching).await?);
    assert!(is_listed(live, &other).await?);
    history
        .delete_all(&HistoryBulkFilter::new(), &DeleteOptions::new())
        .await?;
    assert_eq!(ids(live, HistoryQuery::new()).await?, [] as [JobId; 0]);
    Ok(())
}

pub(super) async fn archives(live: &Live<'_>) -> Result<()> {
    let id = failed_job(live, "Live.History.Archive").await?.id;
    live.client
        .history()
        .archive(&NonEmpty::one(id.clone()))
        .await?;
    assert!(!is_listed(live, &id).await?);
    assert!(is_archived(live, &id).await?);
    Ok(())
}

pub(super) async fn archives_all(live: &Live<'_>) -> Result<()> {
    let history = live.client.history();
    let id = failed_job(live, "Live.History.Archive.All").await?.id;
    history.mark_completed(&NonEmpty::one(id.clone())).await?;
    let filter = HistoryBulkFilter::new()
        .completed_only()
        .search(NonBlank::new("Live.History.Archive.All")?);
    history.archive_all(&filter).await?;
    assert!(!is_listed(live, &id).await?);
    assert!(is_archived(live, &id).await?);
    Ok(())
}

pub(super) async fn marks_completed(live: &Live<'_>) -> Result<()> {
    let id = failed_job(live, "Live.History.Complete").await?.id;
    let history = live.client.history();
    history.mark_completed(&NonEmpty::one(id.clone())).await?;
    let jobs = history.list(&by_id(&id)).await?.jobs;
    assert_eq!(jobs.len(), 1);
    assert!(
        jobs.iter()
            .all(|job| job.status == HistoryJobStatus::Completed)
    );
    Ok(())
}

pub(super) async fn retries(live: &Live<'_>) -> Result<()> {
    let history = live.client.history();
    let plain = failed_job(live, "Live.Retry").await?.id;
    let retried = history.retry(&plain, &RetryOptions::new()).await?.job_id;
    queued_job(live, &retried).await?;
    assert!(!is_listed(live, &plain).await?);

    let replaced = failed_job(live, "Live.Retry.Upload").await?.id;
    let options = RetryOptions::new()
        .nzb(live.rig.upload("small.nzb", "small.nzb")?)
        .password("retry-password");
    let job = queued_job(live, &history.retry(&replaced, &options).await?.job_id).await?;
    assert_eq!(job.password.as_deref(), Some("retry-password"));
    let files = live.client.queue().files(&job.id).await?.job_files;
    assert!(
        files
            .iter()
            .map(|file| file.name.as_str())
            .eq(["small.bin"])
    );
    Ok(())
}

pub(super) async fn retries_all(live: &Live<'_>) -> Result<()> {
    let id = failed_job(live, "Live.Retry.All").await?.id;
    let retried = live.client.history().retry_all().await?.job_ids;
    assert!(!is_listed(live, &id).await?);
    assert_ne!(retried, [] as [JobId; 0]);
    for job in &retried {
        queued_job(live, job).await?;
    }
    Ok(())
}

pub(super) async fn aborts_post_processing(live: &Live<'_>) -> Result<()> {
    let instance = live.client.instance();
    let history = live.client.history();
    let id = add_paused(live, "Live.Abort").await?;
    instance.pause_post_processing().await?;
    live.client.queue().stop(&id).await?;
    wait_for("the job to wait for post-processing", async || {
        let waiting = by_id(&id);
        Ok(match history.list(&waiting).await?.post_processing_jobs {
            0 => Err("no job in post-processing".to_owned()),
            _ => Ok(()),
        })
    })
    .await?;
    // The instance refuses a job that is not in post-processing.
    history.abort_post_processing(&id).await?;
    instance.resume_post_processing().await?;
    Ok(())
}
