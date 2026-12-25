use super::{
    queue::add_paused,
    rig::{Live, Result},
};
use sabnzbd_core::{
    DeleteOptions, QueueQuery, StatusOptions,
    input::{NonBlank, NonEmpty},
};

async fn folders(live: &Live<'_>) -> Result<Vec<String>> {
    let options = StatusOptions::new().skip_dashboard();
    Ok(live.client.instance().status(&options).await?.orphaned_jobs)
}

pub(super) async fn is_listed(live: &Live<'_>, folder: &str) -> Result<bool> {
    Ok(folders(live).await?.iter().any(|name| name == folder))
}

/// Deletes a queued job but not its files, which leaves its folder behind.
async fn orphan(live: &Live<'_>, name: &str) -> Result<NonBlank> {
    let id = add_paused(live, name).await?;
    live.client
        .queue()
        .delete(&NonEmpty::one(id), &DeleteOptions::new())
        .await?;
    assert!(is_listed(live, name).await?);
    Ok(NonBlank::new(name)?)
}

async fn is_queued(live: &Live<'_>, name: &str) -> Result<bool> {
    let query = QueueQuery::new().search(name);
    Ok(live.client.queue().list(&query).await?.jobs.len() == 1)
}

pub(super) async fn deletes(live: &Live<'_>) -> Result<()> {
    let folder = orphan(live, "Live.Orphan.Delete").await?;
    live.client.orphaned_jobs().delete(&folder).await?;
    assert!(!is_listed(live, "Live.Orphan.Delete").await?);
    Ok(())
}

pub(super) async fn deletes_all(live: &Live<'_>) -> Result<()> {
    orphan(live, "Live.Orphan.Delete.All").await?;
    live.client.orphaned_jobs().delete_all().await?;
    assert_eq!(folders(live).await?, [] as [String; 0]);
    Ok(())
}

pub(super) async fn retries(live: &Live<'_>) -> Result<()> {
    let folder = orphan(live, "Live.Orphan.Retry").await?;
    live.client.orphaned_jobs().retry(&folder).await?;
    assert!(!is_listed(live, "Live.Orphan.Retry").await?);
    assert!(is_queued(live, "Live.Orphan.Retry").await?);
    Ok(())
}

pub(super) async fn retries_all(live: &Live<'_>) -> Result<()> {
    orphan(live, "Live.Orphan.Everything").await?;
    live.client.orphaned_jobs().retry_all().await?;
    assert_eq!(folders(live).await?, [] as [String; 0]);
    assert!(is_queued(live, "Live.Orphan.Everything").await?);
    Ok(())
}
