use super::rig::{Live, Result, wait_for};
use sabnzbd_core::{
    AddOptions, CategoryName, CredentialKind, Error, NzbUpload, QueueQuery, StatusOptions, Warning,
    input::NonBlank,
};
use std::time::Duration;

pub(super) async fn reads_version(live: &Live<'_>) -> Result<()> {
    assert_ne!(live.client.version().await?.version, "");
    Ok(())
}

pub(super) async fn checks_credential(live: &Live<'_>) -> Result<()> {
    assert_eq!(
        live.client.check_credential().await?.credential,
        CredentialKind::ApiKey
    );
    Ok(())
}

pub(super) async fn reads_status(live: &Live<'_>) -> Result<()> {
    let instance = live.client.instance();
    let full = instance.status(&StatusOptions::new()).await?;
    assert!(full.dashboard.is_some());
    let skipped = instance
        .status(&StatusOptions::new().skip_dashboard())
        .await?;
    assert!(skipped.dashboard.is_none());
    Ok(())
}

/// Makes the instance log a warning, by uploading a file it cannot read.
async fn cause_warning(live: &Live<'_>, file_name: &str) -> Result<()> {
    let upload = NzbUpload::new(file_name, b"invalid NZB".to_vec())?;
    let rejected = live
        .client
        .queue()
        .add_upload(&upload, &AddOptions::new())
        .await;
    assert!(
        matches!(rejected, Err(Error::InstanceFailure(_))),
        "{rejected:?}"
    );
    Ok(())
}

pub(super) async fn reads_warnings(live: &Live<'_>) -> Result<()> {
    cause_warning(live, "live-warning.nzb").await?;
    let warnings = live.client.instance().warnings().await?.warnings;
    assert!(
        warnings
            .iter()
            .any(|warning| warning.text.contains("live-warning.nzb"))
    );
    Ok(())
}

pub(super) async fn clears_warnings(live: &Live<'_>) -> Result<()> {
    let instance = live.client.instance();
    cause_warning(live, "live-warning-cleared.nzb").await?;
    instance.clear_warnings().await?;
    assert_eq!(instance.warnings().await?.warnings, [] as [Warning; 0]);
    Ok(())
}

pub(super) async fn reads_log(live: &Live<'_>) -> Result<()> {
    let log = live.client.instance().log().await?.log;
    assert!(log.contains("SABnzbd version: "));
    Ok(())
}

pub(super) async fn lists_categories(live: &Live<'_>) -> Result<()> {
    let categories = live.client.instance().categories().await?.categories;
    assert!(categories.contains(&CategoryName::Default));
    Ok(())
}

pub(super) async fn lists_scripts(live: &Live<'_>) -> Result<()> {
    let scripts = live.client.instance().scripts().await?.scripts;
    assert_eq!(scripts, ["ok.sh", "sleep.sh"]);
    Ok(())
}

pub(super) async fn translates(live: &Live<'_>) -> Result<()> {
    let text = NonBlank::new("Paused")?;
    assert_eq!(live.client.instance().translate(&text).await?, "Paused");
    Ok(())
}

pub(super) async fn pauses_post_processing(live: &Live<'_>) -> Result<()> {
    Ok(live.client.instance().pause_post_processing().await?)
}

pub(super) async fn resumes_post_processing(live: &Live<'_>) -> Result<()> {
    Ok(live.client.instance().resume_post_processing().await?)
}

pub(super) async fn reads_rss_feeds(live: &Live<'_>) -> Result<()> {
    Ok(live.client.instance().read_rss_feeds().await?)
}

pub(super) async fn scans_watched_folder(live: &Live<'_>) -> Result<()> {
    Ok(live.client.instance().scan_watched_folder().await?)
}

pub(super) async fn resets_quota(live: &Live<'_>) -> Result<()> {
    Ok(live.client.instance().reset_quota().await?)
}

pub(super) async fn restarts(live: &Live<'_>) -> Result<()> {
    live.client.queue().pause().await?;
    live.client.instance().restart().await?;
    // The new process starts with the queue running.
    wait_for_new_process(live, false).await
}

pub(super) async fn restarts_and_repairs_queue(live: &Live<'_>) -> Result<()> {
    live.client.queue().resume().await?;
    live.client.instance().restart_and_repair_queue().await?;
    // A process that repairs the queue starts with it paused.
    wait_for_new_process(live, true).await
}

/// Waits until the next check can connect. The queue starts out in the state the old process was
/// not in, which tells the two apart.
async fn wait_for_new_process(live: &Live<'_>, starts_paused: bool) -> Result<()> {
    wait_for("SABnzbd to start again", async || {
        Ok(match queue_is_paused(live).await {
            Ok(paused) if paused == starts_paused => Ok(()),
            Ok(_) => Err("the old process still answers".to_owned()),
            Err(error) => Err(error.to_string()),
        })
    })
    .await
}

async fn queue_is_paused(live: &Live<'_>) -> Result<bool> {
    // The relay can hold a request open while `SABnzbd` is down.
    let client = live
        .rig
        .builder()
        .await?
        .request_timeout(Duration::from_secs(3))
        .build()?;
    Ok(client.queue().list(&QueueQuery::new()).await?.paused)
}

pub(super) async fn shuts_down(live: &Live<'_>) -> Result<()> {
    match live.client.instance().shut_down().await {
        // The process can exit before the relay delivers its reply. A refusal would be a reply.
        Err(error @ Error::Transport(_)) if error.outcome_unknown() => Ok(()),
        result => Ok(result?),
    }
}
