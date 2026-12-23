use super::rig::{Result, Rig};
use sabnzbd_core::input;
use sabnzbd_core::{
    CategoryChanges, CategoryName, InstanceConfigQuery, RedactedUrl, RssFeedChanges, SabnzbdClient,
    ScriptChoice, Section, ServerChanges, ServerQuota, SorterChanges, SorterJobType,
};

pub(super) async fn saves_server(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    let saved = handle
        .save_server(
            &input::ConfigEntryName::new("live-server")?,
            &ServerChanges::new()
                .host("fakenews")
                .enabled(false)
                .quota(ServerQuota::new("100G")?)
                .connections(2),
        )
        .await?;
    assert_eq!(saved.quota.as_ref().map(ServerQuota::as_str), Some("100G"));
    assert_eq!(saved.connections, 2);
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Servers))
        .await?
        .servers
        .ok_or("missing servers section")?;
    assert!(section.contains(&saved));
    Ok(())
}

/// Start each probe with an empty password so a retained value is distinguishable
/// from a newly stored password even when the instance masks its replies.
#[expect(
    clippy::print_stdout,
    reason = "the live suite records the instance's reply for each fixed password probe"
)]
pub(super) async fn probe_server_passwords(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    let name = input::ConfigEntryName::new("live-mask-probe")?;
    let query = InstanceConfigQuery::new()
        .section(Section::Servers)
        .name(name.as_str());
    let (base, credential) = rig.verified_instance().await?;
    let raw = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(5))
        .build()?;
    for (password, expected) in [
        ("**********", ""),
        ("***", ""),
        (" ********** ", "**********"),
    ] {
        let empty = handle
            .save_server(
                &name,
                &ServerChanges::new()
                    .enabled(false)
                    .host("fakenews")
                    .password(sabnzbd_core::Secret::from("").try_into()?),
            )
            .await?;
        assert!(empty.password.is_none());
        let response = raw
            .post(format!("{base}/api"))
            .form(&[
                ("mode", "set_config"),
                ("output", "json"),
                ("apikey", credential.expose()),
                ("section", "servers"),
                ("name", name.as_str()),
                ("password", password),
            ])
            .send()
            .await?
            .error_for_status()?;
        let reply: serde_json::Value = serde_json::from_slice(&response.bytes().await?)?;
        let returned = reply
            .pointer("/config/servers/0/password")
            .and_then(serde_json::Value::as_str)
            .ok_or("missing probe password in save reply")?;
        let servers = handle
            .get(&query)
            .await?
            .servers
            .ok_or("missing servers section")?;
        let [saved] = servers.as_slice() else {
            return Err("expected one probe server".into());
        };
        assert_eq!(saved.name, name.as_str());
        let retained_empty = saved.password.is_none();
        handle.delete_server(&name).await?;
        println!(
            "mask probe {password:?}: save password={returned:?}, read retained empty={retained_empty}"
        );
        assert_eq!(returned, expected);
        assert_eq!(retained_empty, expected.is_empty());
    }
    Ok(())
}

pub(super) async fn deletes_server(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    handle
        .delete_server(&input::ConfigEntryName::new("live-server")?)
        .await?;
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Servers))
        .await?
        .servers
        .ok_or("missing servers section")?;
    assert!(section.iter().all(|entry| entry.name != "live-server"));
    Ok(())
}

pub(super) async fn saves_category(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    let saved = handle
        .save_category(
            &input::ConfigEntryName::new("LIVE-CATEGORY")?,
            &CategoryChanges::new()
                .folder("live-folder")
                .script(input::ScriptChoice::NoScript)
                .indexer_categories(vec!["Live TV".into(), "Movies".into()]),
        )
        .await?;
    assert_eq!(saved.name, CategoryName::Named("live-category".into()));
    assert_eq!(saved.indexer_categories, ["Live TV", "Movies"]);
    assert_eq!(saved.script, Some(ScriptChoice::NoScript));
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Categories))
        .await?
        .categories
        .ok_or("missing categories section")?;
    assert!(section.contains(&saved));
    Ok(())
}

pub(super) async fn deletes_category(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    handle
        .delete_category(&input::ConfigEntryName::new("LIVE-CATEGORY")?.try_into()?)
        .await?;
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Categories))
        .await?
        .categories
        .ok_or("missing categories section")?;
    let name = CategoryName::Named("live-category".into());
    assert!(section.iter().all(|entry| entry.name != name));
    Ok(())
}

pub(super) async fn saves_rss_feed(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    let saved = handle
        .save_rss_feed(
            &input::ConfigEntryName::new("live-rss-feed")?,
            &RssFeedChanges::new().enabled(false).urls(vec![
                RedactedUrl::from(String::from("http://fakenews:8000/first?key=one")),
                RedactedUrl::from(String::from("http://fakenews:8000/second")),
            ]),
        )
        .await?;
    assert_eq!(
        saved
            .urls
            .iter()
            .map(RedactedUrl::expose)
            .collect::<Vec<_>>(),
        [
            "http://fakenews:8000/first?key=one",
            "http://fakenews:8000/second"
        ]
    );
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Rss))
        .await?
        .rss
        .ok_or("missing rss section")?;
    assert!(section.contains(&saved));
    Ok(())
}

pub(super) async fn deletes_rss_feed(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    handle
        .delete_rss_feed(&input::ConfigEntryName::new("live-rss-feed")?)
        .await?;
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Rss))
        .await?
        .rss
        .ok_or("missing rss section")?;
    assert!(section.iter().all(|entry| entry.name != "live-rss-feed"));
    Ok(())
}

pub(super) async fn saves_sorter(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    let saved = handle
        .save_sorter(
            &input::ConfigEntryName::new("live-sorter")?,
            &SorterChanges::new()
                .categories(vec![
                    input::CategoryName::named("tv")?,
                    input::CategoryName::named("movies")?,
                ])
                .job_types(vec![input::SorterJobType::Tv, input::SorterJobType::Movie])
                .min_size_bytes(4096)
                .sort_string("%sn"),
        )
        .await?;
    assert_eq!(
        saved.categories,
        [
            CategoryName::Named("tv".into()),
            CategoryName::Named("movies".into()),
        ]
    );
    assert_eq!(saved.job_types, [SorterJobType::Tv, SorterJobType::Movie]);
    assert_eq!(saved.min_size_bytes, 4096);
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Sorters))
        .await?
        .sorters
        .ok_or("missing sorters section")?;
    assert!(section.contains(&saved));
    Ok(())
}

pub(super) async fn deletes_sorter(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    handle
        .delete_sorter(&input::ConfigEntryName::new("live-sorter")?)
        .await?;
    let section = handle
        .get(&InstanceConfigQuery::new().section(Section::Sorters))
        .await?
        .sorters
        .ok_or("missing sorters section")?;
    assert!(section.iter().all(|entry| entry.name != "live-sorter"));
    Ok(())
}
