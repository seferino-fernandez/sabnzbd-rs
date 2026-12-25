use super::{
    history::failed_job,
    orphaned_jobs,
    rig::{Live, Result},
};
use sabnzbd_core::{
    AddOptions, CategoryName, CredentialKind, DeleteOptions, FileMove, JobFileId, JobId,
    MiscSettings, OnFinishAction, PostProcessingLevel, Priority, QueueDeleteAll, QueueJob,
    QueueJobStatus, QueueQuery, QueueSortKey, Section, SortDirection, WritableSetting,
    input::{self, NonBlank, NonEmpty},
};
use std::{
    num::{NonZeroU32, NonZeroUsize},
    slice,
    time::Duration,
};

/// Adds a job that stays in the queue. The rig enables no news server, so nothing downloads.
pub(super) async fn add_paused(live: &Live<'_>, name: &str) -> Result<JobId> {
    let added = live
        .client
        .queue()
        .add_path(
            &NonBlank::new("/nzb/gone-2.nzb")?,
            &AddOptions::new().name(name).paused(),
        )
        .await?;
    let [id] = <[JobId; 1]>::try_from(added.job_ids).map_err(|ids| format!("added {ids:?}"))?;
    Ok(id)
}

pub(super) async fn queued_job(live: &Live<'_>, id: &JobId) -> Result<QueueJob> {
    let jobs = jobs_by_id(live, slice::from_ref(id)).await?;
    let [job] = <[QueueJob; 1]>::try_from(jobs).map_err(|jobs| format!("listed {jobs:?}"))?;
    Ok(job)
}

async fn jobs_by_id(live: &Live<'_>, ids: &[JobId]) -> Result<Vec<QueueJob>> {
    let query = QueueQuery::new().job_ids(NonEmpty::new(ids.iter().cloned())?);
    Ok(live.client.queue().list(&query).await?.jobs)
}

async fn statuses(live: &Live<'_>, ids: &[JobId]) -> Result<Vec<QueueJobStatus>> {
    let jobs = jobs_by_id(live, ids).await?;
    Ok(jobs.into_iter().map(|job| job.status).collect())
}

/// Returns the jobs' names in queue order.
async fn names(live: &Live<'_>, query: QueueQuery) -> Result<Vec<String>> {
    let queue = live.client.queue().list(&query).await?;
    Ok(queue.jobs.into_iter().map(|job| job.name).collect())
}

/// Returns the job's position in the whole queue. A filtered listing counts only its own jobs.
async fn position(live: &Live<'_>, id: &JobId) -> Result<u32> {
    let queue = live.client.queue().list(&QueueQuery::new()).await?;
    let job = queue.jobs.into_iter().find(|job| &job.id == id);
    Ok(job.ok_or("the job is not in the queue")?.position)
}

pub(super) async fn lists(live: &Live<'_>) -> Result<()> {
    add_paused(live, "Live.List.One").await?;
    add_paused(live, "Live.List.Two").await?;
    let both = QueueQuery::new().search("Live.List");
    assert_eq!(
        names(live, both.clone()).await?,
        ["Live.List.One", "Live.List.Two"]
    );
    assert_eq!(
        names(live, both.limit(NonZeroU32::MIN)).await?,
        ["Live.List.One"]
    );
    Ok(())
}

pub(super) async fn adds_url(live: &Live<'_>) -> Result<()> {
    let queue = live.client.queue();
    // The address answers after ten minutes, so the job is still being fetched when it is listed.
    let url = input::NzbUrl::new("HTTP://fakenews:8000/slow/600/slow-golf.nzb")?;
    let ids = queue
        .add_url(&url, &AddOptions::new().name("Live.Url"))
        .await?
        .job_ids;
    let listed = statuses(live, &ids).await?;
    queue
        .delete(&NonEmpty::new(ids)?, &DeleteOptions::new())
        .await?;
    assert_eq!(listed, [QueueJobStatus::Grabbing]);
    Ok(())
}

pub(super) async fn adds_uploads(live: &Live<'_>) -> Result<()> {
    let client = live.rig.nzb_key_builder().await?.build()?;
    assert_eq!(
        client.check_credential().await?.credential,
        CredentialKind::NzbKey
    );
    let options = AddOptions::new().paused().password("live-password");
    let nzb = live.rig.upload("small.nzb", "small.txt")?;
    let added = client.queue().add_upload(&nzb, &options).await?.job_ids;
    let [id] = added.as_slice() else {
        return Err(format!("added {added:?}").into());
    };
    let job = queued_job(live, id).await?;
    assert_eq!(job.status, QueueJobStatus::Paused);
    assert_eq!(job.password.as_deref(), Some("live-password"));

    let archive = live.rig.upload("bundle.zip", "bundle.zip")?;
    let unpacked = client.queue().add_upload(&archive, &options).await?.job_ids;
    assert_eq!(unpacked.len(), 2);
    Ok(())
}

pub(super) async fn adds_path(live: &Live<'_>) -> Result<()> {
    let id = add_paused(live, "Live.Path").await?;
    let job = queued_job(live, &id).await?;
    assert_eq!(job.name, "Live.Path");
    assert_eq!(job.status, QueueJobStatus::Paused);
    Ok(())
}

async fn is_paused(live: &Live<'_>) -> Result<bool> {
    Ok(live.client.queue().list(&QueueQuery::new()).await?.paused)
}

pub(super) async fn pauses(live: &Live<'_>) -> Result<()> {
    live.client.queue().pause().await?;
    assert!(is_paused(live).await?);
    Ok(())
}

pub(super) async fn resumes(live: &Live<'_>) -> Result<()> {
    live.client.queue().pause().await?;
    live.client.queue().resume().await?;
    assert!(!is_paused(live).await?);
    Ok(())
}

pub(super) async fn pauses_for(live: &Live<'_>) -> Result<()> {
    let queue = live.client.queue();
    let duration = Duration::from_mins(5);
    queue.pause_for(duration.try_into()?).await?;
    let left = queue.list(&QueueQuery::new()).await?.pause_time_left;
    queue.resume().await?;
    let remaining = left.ok_or("the queue has no timed pause")?;
    assert!(remaining > Duration::from_mins(4) && remaining <= duration);
    Ok(())
}

async fn speed_limit(live: &Live<'_>) -> Result<Option<u64>> {
    let queue = live.client.queue().list(&QueueQuery::new()).await?;
    Ok(queue.speed_limit_bytes_per_second)
}

pub(super) async fn sets_speed_limit(live: &Live<'_>) -> Result<()> {
    live.client
        .queue()
        .set_speed_limit(204_800.try_into()?)
        .await?;
    assert_eq!(speed_limit(live).await?, Some(204_800));
    Ok(())
}

pub(super) async fn sets_speed_limit_percent(live: &Live<'_>) -> Result<()> {
    let config = live.client.instance_config();
    config
        .set(WritableSetting::new(Section::Misc, "bandwidth_max")?.change("10M")?)
        .await?;
    live.client
        .queue()
        .set_speed_limit_percent(50.try_into()?)
        .await?;
    let limit = speed_limit(live).await?;
    config
        .reset_to_default(&MiscSettings::new(["bandwidth_max"])?)
        .await?;
    assert_eq!(limit, Some(5 * 1024 * 1024));
    Ok(())
}

pub(super) async fn clears_speed_limit(live: &Live<'_>) -> Result<()> {
    let queue = live.client.queue();
    queue.set_speed_limit(204_800.try_into()?).await?;
    queue.clear_speed_limit().await?;
    assert_eq!(speed_limit(live).await?, None);
    Ok(())
}

pub(super) async fn sorts(live: &Live<'_>) -> Result<()> {
    let queue = live.client.queue();
    add_paused(live, "Live.Sort.B").await?;
    add_paused(live, "Live.Sort.A").await?;
    let query = QueueQuery::new().search("Live.Sort");
    queue
        .sort(QueueSortKey::Name, SortDirection::Ascending)
        .await?;
    assert_eq!(
        names(live, query.clone()).await?,
        ["Live.Sort.A", "Live.Sort.B"]
    );
    queue
        .sort(QueueSortKey::Name, SortDirection::Descending)
        .await?;
    assert_eq!(names(live, query).await?, ["Live.Sort.B", "Live.Sort.A"]);
    Ok(())
}

/// Sets and clears the action at once, because the instance runs it when its queue empties.
async fn set_then_clear_on_finish_action(live: &Live<'_>) -> Result<[Option<OnFinishAction>; 2]> {
    let queue = live.client.queue();
    queue
        .set_on_finish_action(input::OnFinishAction::HibernateMachine)
        .await?;
    let set = queue.list(&QueueQuery::new()).await?.on_finish_action;
    queue.clear_on_finish_action().await?;
    let cleared = queue.list(&QueueQuery::new()).await?.on_finish_action;
    Ok([set, cleared])
}

pub(super) async fn sets_on_finish_action(live: &Live<'_>) -> Result<()> {
    let [set, _] = set_then_clear_on_finish_action(live).await?;
    assert_eq!(set, Some(OnFinishAction::HibernateMachine));
    Ok(())
}

pub(super) async fn clears_on_finish_action(live: &Live<'_>) -> Result<()> {
    let [_, cleared] = set_then_clear_on_finish_action(live).await?;
    assert_eq!(cleared, None);
    Ok(())
}

pub(super) async fn pauses_jobs(live: &Live<'_>) -> Result<()> {
    let queue = live.client.queue();
    let ids = [
        add_paused(live, "Live.Pause.One").await?,
        add_paused(live, "Live.Pause.Two").await?,
    ];
    let selection = NonEmpty::new(ids.iter().cloned())?;
    queue.resume_jobs(&selection).await?;
    queue.pause_jobs(&selection).await?;
    assert_eq!(
        statuses(live, &ids).await?,
        [QueueJobStatus::Paused, QueueJobStatus::Paused]
    );
    Ok(())
}

pub(super) async fn resumes_jobs(live: &Live<'_>) -> Result<()> {
    let ids = [
        add_paused(live, "Live.Resume.One").await?,
        add_paused(live, "Live.Resume.Two").await?,
    ];
    live.client
        .queue()
        .resume_jobs(&NonEmpty::new(ids.iter().cloned())?)
        .await?;
    let resumed = statuses(live, &ids).await?;
    assert_eq!(resumed.len(), 2);
    assert!(!resumed.contains(&QueueJobStatus::Paused), "{resumed:?}");
    Ok(())
}

pub(super) async fn sets_priority(live: &Live<'_>) -> Result<()> {
    let id = add_paused(live, "Live.Priority").await?;
    let moved = live
        .client
        .queue()
        .set_priority(&id, input::Priority::Low)
        .await?;
    assert_eq!(queued_job(live, &id).await?.priority, Priority::Low);
    assert_eq!(position(live, &id).await?, moved.position);
    Ok(())
}

pub(super) async fn stops(live: &Live<'_>) -> Result<()> {
    let job = failed_job(live, "Live.Stop").await?;
    assert_eq!(jobs_by_id(live, &[job.id]).await?, [] as [QueueJob; 0]);
    Ok(())
}

pub(super) async fn moves_job(live: &Live<'_>) -> Result<()> {
    add_paused(live, "Live.Move.One").await?;
    let id = add_paused(live, "Live.Move.Two").await?;
    assert_ne!(position(live, &id).await?, 0);
    assert_eq!(live.client.queue().move_job(&id, 0).await?.position, 0);
    assert_eq!(position(live, &id).await?, 0);
    Ok(())
}

pub(super) async fn renames(live: &Live<'_>) -> Result<()> {
    let id = add_paused(live, "Live.Rename").await?;
    live.client
        .queue()
        .rename(
            &id,
            &NonBlank::new("Live.Renamed")?,
            Some("renamed-password"),
        )
        .await?;
    let job = queued_job(live, &id).await?;
    assert_eq!(job.name, "Live.Renamed");
    assert_eq!(job.password.as_deref(), Some("renamed-password"));
    Ok(())
}

pub(super) async fn sets_category(live: &Live<'_>) -> Result<()> {
    let id = add_paused(live, "Live.Category").await?;
    live.client
        .queue()
        .set_category(&id, &input::CategoryName::named("movies")?)
        .await?;
    assert_eq!(
        queued_job(live, &id).await?.category,
        Some(CategoryName::Named("movies".into()))
    );
    Ok(())
}

pub(super) async fn sets_script(live: &Live<'_>) -> Result<()> {
    let id = add_paused(live, "Live.Script").await?;
    let script = input::ScriptChoice::Named(input::ScriptName::new("ok.sh")?);
    live.client.queue().set_script(&id, &script).await?;
    assert_eq!(
        queued_job(live, &id).await?.script.as_deref(),
        Some("ok.sh")
    );
    Ok(())
}

pub(super) async fn sets_post_processing_level(live: &Live<'_>) -> Result<()> {
    let id = add_paused(live, "Live.Level").await?;
    live.client
        .queue()
        .set_post_processing_level(&id, input::PostProcessingLevel::Repair)
        .await?;
    assert_eq!(
        queued_job(live, &id).await?.post_processing_level,
        PostProcessingLevel::Repair
    );
    Ok(())
}

pub(super) async fn deletes(live: &Live<'_>) -> Result<()> {
    let ids = [
        add_paused(live, "Live.Delete.One").await?,
        add_paused(live, "Live.Delete.Two").await?,
    ];
    let deleted = live
        .client
        .queue()
        .delete(
            &NonEmpty::new(ids.iter().cloned())?,
            &DeleteOptions::new().delete_files(),
        )
        .await?
        .deleted_job_ids;
    assert_eq!(deleted, ids);
    assert_eq!(jobs_by_id(live, &ids).await?, [] as [QueueJob; 0]);
    // Without `del_files`, the folders stay as orphaned jobs.
    assert!(!orphaned_jobs::is_listed(live, "Live.Delete.One").await?);
    Ok(())
}

pub(super) async fn deletes_all(live: &Live<'_>) -> Result<()> {
    let queue = live.client.queue();
    let matching = add_paused(live, "Live.Purge.One").await?;
    let other = add_paused(live, "Live.Purge.Two").await?;
    let filter = QueueDeleteAll::new().search(NonBlank::new("Live.Purge.One")?);
    assert_eq!(queue.delete_all(&filter).await?.deleted_job_ids, [matching]);
    let deleted = queue
        .delete_all(&QueueDeleteAll::new())
        .await?
        .deleted_job_ids;
    assert!(deleted.contains(&other));
    assert_eq!(names(live, QueueQuery::new()).await?, [] as [String; 0]);
    Ok(())
}

pub(super) async fn lists_files(live: &Live<'_>) -> Result<()> {
    let queue = live.client.queue();
    let id = add_paused(live, "Live.Files").await?;
    let files = queue.files(&id).await?.job_files;
    assert!(
        files.iter().any(|file| file.name == "tiny.bin"),
        "{files:?}"
    );
    let page = queue.files_page(&id, 1, NonZeroUsize::MIN).await?;
    assert_eq!((page.job_files.len(), page.total), (1, files.len()));
    Ok(())
}

async fn file_ids(live: &Live<'_>, id: &JobId) -> Result<Vec<JobFileId>> {
    let files = live.client.queue().files(id).await?.job_files;
    Ok(files.into_iter().map(|file| file.id).collect())
}

/// Adds a job and returns its ID and the IDs of its two files.
async fn add_two_files(live: &Live<'_>, name: &str) -> Result<(JobId, [JobFileId; 2])> {
    let id = add_paused(live, name).await?;
    let files = <[JobFileId; 2]>::try_from(file_ids(live, &id).await?)
        .map_err(|files| format!("expected two files, got {files:?}"))?;
    Ok((id, files))
}

pub(super) async fn deletes_files(live: &Live<'_>) -> Result<()> {
    let (id, [first, second]) = add_two_files(live, "Live.Files.Delete").await?;
    let deleted = live
        .client
        .queue()
        .delete_files(&id, &NonEmpty::one(first.clone()))
        .await?
        .deleted_job_file_ids;
    assert_eq!(deleted, [first]);
    assert_eq!(file_ids(live, &id).await?, [second]);
    Ok(())
}

pub(super) async fn moves_files(live: &Live<'_>) -> Result<()> {
    let (id, [first, second]) = add_two_files(live, "Live.Files.Move").await?;
    live.client
        .queue()
        .move_files(&id, &NonEmpty::one(first.clone()), FileMove::Bottom)
        .await?;
    assert_eq!(file_ids(live, &id).await?, [second, first]);
    Ok(())
}
