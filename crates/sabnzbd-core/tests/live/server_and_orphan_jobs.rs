use super::{
    add_paused_path,
    rig::{Result, Rig},
};
use sabnzbd_core::input;
use sabnzbd_core::{
    DeleteOptions, JobId, Queue, QueueHandle, QueueQuery, SabnzbdClient, ServerTest, StatusOptions,
};
use std::collections::BTreeSet;

const ALPHA: &str = "/nzb/slow-alpha.nzb";
const BRAVO: &str = "/nzb/slow-bravo.nzb";

pub(super) async fn reads_server_statistics(client: &SabnzbdClient) -> Result<()> {
    let statistics = client.servers().statistics().await?;
    let fakenews = statistics
        .servers
        .get("fakenews")
        .ok_or("missing configured server")?;
    assert!(fakenews.total_bytes > 0);
    assert!(statistics.total_bytes >= fakenews.total_bytes);
    assert!(fakenews.articles_tried.values().any(|&count| count > 0));
    Ok(())
}

pub(super) async fn tests_news_servers(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    rig.configure_test_password().await?;
    let test = ServerTest::new(input::NonBlank::new("fakenews")?)
        .port(1119)
        .username("rig-user")
        .connections(1)
        .tls(false)
        .certificate_verification(input::CertificateVerification::Strict)
        .tls_ciphers("HIGH")
        .articles_per_request(1);
    let servers = client.servers();
    let rejected = servers
        .test(
            &test
                .clone()
                .saved_password_of(input::NonBlank::new("saved-password-test")?),
        )
        .await?;
    assert!(!rejected.passed);
    assert_eq!(
        rejected.message.as_deref(),
        Some("481 authentication failed")
    );
    let accepted = servers
        .test(&test.password(sabnzbd_core::Secret::from("valid-for-rig").try_into()?))
        .await?;
    assert!(accepted.passed, "{accepted:?}");

    // The HTTP listener accepts TCP but waits silently for a request.
    // The NNTP client waits for the server greeting.
    let silent = servers
        .test(&ServerTest::new(input::NonBlank::new("fakenews")?).port(8000))
        .await?;
    assert!(!silent.passed);
    assert!(silent.message.is_some());
    Ok(())
}

pub(super) async fn unblocks_configured_server(client: &SabnzbdClient) -> Result<()> {
    let stats = client.servers().statistics().await?;
    let name = stats
        .servers
        .get_key_value("fakenews")
        .ok_or("missing configured server")?
        .0;
    client
        .servers()
        .unblock(&input::NonBlank::new(name)?)
        .await?;
    Ok(())
}

pub(super) async fn disconnects_news_servers(client: &SabnzbdClient) -> Result<()> {
    client.servers().disconnect().await?;
    Ok(())
}

pub(super) async fn retries_one_orphan(client: &SabnzbdClient) -> Result<()> {
    let baseline = orphan_folders(client).await?;
    retry_orphans(client, &baseline, &[(ALPHA, "Live.Orphan.Retry")], false).await
}

pub(super) async fn retries_all_orphans(client: &SabnzbdClient) -> Result<()> {
    let baseline = orphan_folders(client).await?;
    assert!(
        baseline.is_empty(),
        "unexpected orphan folders: {baseline:?}"
    );
    retry_orphans(
        client,
        &baseline,
        &[
            (ALPHA, "Live.Orphan.Retry.A"),
            (BRAVO, "Live.Orphan.Retry.B"),
        ],
        true,
    )
    .await
}

pub(super) async fn deletes_one_orphan(client: &SabnzbdClient) -> Result<()> {
    let baseline = orphan_folders(client).await?;
    let (_, folders) = seed_orphans(client, &baseline, &[(ALPHA, "Live.Orphan.Delete")]).await?;
    let folder = folders.first().ok_or("missing orphaned folder")?;
    client
        .orphaned_jobs()
        .delete(&input::NonBlank::new(folder)?)
        .await?;
    assert_eq!(orphan_folders(client).await?, baseline);
    Ok(())
}

pub(super) async fn deletes_all_orphans(client: &SabnzbdClient) -> Result<()> {
    let baseline = orphan_folders(client).await?;
    seed_orphans(
        client,
        &baseline,
        &[
            (ALPHA, "Live.Orphan.Delete.A"),
            (BRAVO, "Live.Orphan.Delete.B"),
        ],
    )
    .await?;
    client.orphaned_jobs().delete_all().await?;
    assert!(orphan_folders(client).await?.is_empty());
    Ok(())
}

async fn orphan_folders(client: &SabnzbdClient) -> Result<BTreeSet<String>> {
    Ok(client
        .instance()
        .status(&StatusOptions::new().skip_dashboard())
        .await?
        .orphaned_jobs
        .into_iter()
        .collect())
}

async fn seed_orphans(
    client: &SabnzbdClient,
    baseline: &BTreeSet<String>,
    jobs: &[(&str, &str)],
) -> Result<(Vec<JobId>, Vec<String>)> {
    let queue = client.queue();
    let mut ids = Vec::new();
    for (path, name) in jobs {
        ids.push(add_paused_path(&queue, path, name).await?);
    }
    assert_eq!(
        queue
            .delete(
                &input::NonEmpty::new(ids.iter().cloned())?,
                &DeleteOptions::new()
            )
            .await?
            .deleted_job_ids,
        ids
    );
    let after = orphan_folders(client).await?;
    let folders: Vec<String> = after.difference(baseline).cloned().collect();
    assert_eq!(
        folders.len(),
        ids.len(),
        "orphan folders after queue deletion: {after:?}"
    );
    Ok((ids, folders))
}

async fn retry_orphans(
    client: &SabnzbdClient,
    baseline: &BTreeSet<String>,
    jobs: &[(&str, &str)],
    all: bool,
) -> Result<()> {
    let queue = client.queue();
    let before = queue.list(&QueueQuery::new()).await?;
    queue.pause().await?;
    let (old_ids, folders) = seed_orphans(client, baseline, jobs).await?;
    if all {
        client.orphaned_jobs().retry_all().await?;
    } else {
        let folder = folders.first().ok_or("missing orphaned folder")?;
        client
            .orphaned_jobs()
            .retry(&input::NonBlank::new(folder)?)
            .await?;
    }
    assert_eq!(&orphan_folders(client).await?, baseline);
    check_then_remove_retried_jobs(&queue, &before, &old_ids).await?;
    if !before.paused {
        queue.resume().await?;
    }
    Ok(())
}

async fn check_then_remove_retried_jobs(
    queue: &QueueHandle<'_>,
    before: &Queue,
    old_ids: &[JobId],
) -> Result<()> {
    let queue_before: BTreeSet<_> = before.jobs.iter().map(|job| job.id.as_str()).collect();
    let new_ids: Vec<_> = queue
        .list(&QueueQuery::new())
        .await?
        .jobs
        .into_iter()
        .map(|job| job.id)
        .filter(|id| !queue_before.contains(id.as_str()))
        .collect();
    assert_eq!(new_ids.len(), old_ids.len());
    assert!(new_ids.iter().all(|id| !old_ids.contains(id)));
    assert_eq!(
        queue
            .delete(
                &input::NonEmpty::new(new_ids.iter().cloned())?,
                &DeleteOptions::new().delete_files()
            )
            .await?
            .deleted_job_ids,
        new_ids
    );
    Ok(())
}
