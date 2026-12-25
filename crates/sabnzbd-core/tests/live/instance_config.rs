use super::rig::{Live, Result};
use sabnzbd_core::{
    Category, CategoryChanges, CategoryName, CredentialKind, InstanceConfig, InstanceConfigQuery,
    MiscSettings, RssFeed, RssFeedChanges, ScriptChoice, Section, Server, ServerChanges,
    ServerQuota, SettingValue, Sorter, SorterChanges, SorterJobType, WritableSetting,
    input::{self, ConfigEntryName},
};

async fn section(live: &Live<'_>, section: Section) -> Result<InstanceConfig> {
    let query = InstanceConfigQuery::new().section(section);
    Ok(live.client.instance_config().get(&query).await?)
}

async fn misc_setting(live: &Live<'_>, name: &str) -> Result<SettingValue> {
    let query = InstanceConfigQuery::new().section(Section::Misc).name(name);
    let config = live.client.instance_config().get(&query).await?;
    let settings = config.misc.ok_or("missing misc section")?;
    let value = settings.get(name).cloned();
    Ok(value.ok_or_else(|| format!("missing misc setting {name}"))?)
}

pub(super) async fn gets(live: &Live<'_>) -> Result<()> {
    let whole = live
        .client
        .instance_config()
        .get(&InstanceConfigQuery::new())
        .await?;
    assert!(whole.misc.is_some() && whole.servers.is_some());
    let servers = section(live, Section::Servers).await?;
    assert!(servers.misc.is_none() && servers.servers.is_some());
    assert_eq!(
        misc_setting(live, "history_limit").await?,
        SettingValue::Integer(1)
    );
    Ok(())
}

pub(super) async fn sets(live: &Live<'_>) -> Result<()> {
    let change = WritableSetting::new(Section::Misc, "rss_rate")?.change(90)?;
    let stored = live.client.instance_config().set(change).await?.value;
    assert_eq!(stored, SettingValue::Integer(90));
    assert_eq!(misc_setting(live, "rss_rate").await?, stored);
    Ok(())
}

pub(super) async fn resets_to_default(live: &Live<'_>) -> Result<()> {
    let config = live.client.instance_config();
    for change in [
        WritableSetting::new(Section::Misc, "rss_rate")?.change(120)?,
        WritableSetting::new(Section::Misc, "bandwidth_max")?.change("10M")?,
    ] {
        config.set(change).await?;
    }
    config
        .reset_to_default(&MiscSettings::new(["rss_rate", "bandwidth_max"])?)
        .await?;
    assert_eq!(
        misc_setting(live, "rss_rate").await?,
        SettingValue::Integer(60)
    );
    assert_eq!(
        misc_setting(live, "bandwidth_max").await?,
        SettingValue::Text(String::new())
    );
    Ok(())
}

async fn servers(live: &Live<'_>) -> Result<Vec<Server>> {
    let config = section(live, Section::Servers).await?;
    Ok(config.servers.ok_or("missing servers section")?)
}

async fn save_server(live: &Live<'_>, name: &ConfigEntryName) -> Result<Server> {
    let changes = ServerChanges::new()
        .host("fakenews")
        .enabled(false)
        .quota(ServerQuota::new("100G")?)
        .connections(2);
    Ok(live
        .client
        .instance_config()
        .save_server(name, &changes)
        .await?)
}

pub(super) async fn saves_server(live: &Live<'_>) -> Result<()> {
    let saved = save_server(live, &ConfigEntryName::new("live-server")?).await?;
    assert_eq!(saved.quota.as_ref().map(ServerQuota::as_str), Some("100G"));
    assert_eq!(saved.connections, 2);
    assert!(servers(live).await?.contains(&saved));
    Ok(())
}

pub(super) async fn deletes_server(live: &Live<'_>) -> Result<()> {
    let name = ConfigEntryName::new("live-server-deleted")?;
    let saved = save_server(live, &name).await?;
    live.client.instance_config().delete_server(&name).await?;
    assert!(!servers(live).await?.contains(&saved));
    Ok(())
}

async fn categories(live: &Live<'_>) -> Result<Vec<Category>> {
    let config = section(live, Section::Categories).await?;
    Ok(config.categories.ok_or("missing categories section")?)
}

async fn save_category(live: &Live<'_>, name: &ConfigEntryName) -> Result<Category> {
    let changes = CategoryChanges::new()
        .folder("live-folder")
        .script(input::ScriptChoice::NoScript)
        .indexer_categories(vec!["Live TV".into(), "Movies".into()]);
    Ok(live
        .client
        .instance_config()
        .save_category(name, &changes)
        .await?)
}

pub(super) async fn saves_category(live: &Live<'_>) -> Result<()> {
    let saved = save_category(live, &ConfigEntryName::new("LIVE-CATEGORY")?).await?;
    assert_eq!(saved.name, CategoryName::Named("live-category".into()));
    assert_eq!(saved.indexer_categories, ["Live TV", "Movies"]);
    assert_eq!(saved.script, Some(ScriptChoice::NoScript));
    assert!(categories(live).await?.contains(&saved));
    Ok(())
}

pub(super) async fn deletes_category(live: &Live<'_>) -> Result<()> {
    let name = ConfigEntryName::new("LIVE-CATEGORY-DELETED")?;
    let saved = save_category(live, &name).await?;
    live.client
        .instance_config()
        .delete_category(&name.try_into()?)
        .await?;
    assert!(!categories(live).await?.contains(&saved));
    Ok(())
}

async fn rss_feeds(live: &Live<'_>) -> Result<Vec<RssFeed>> {
    let config = section(live, Section::Rss).await?;
    Ok(config.rss.ok_or("missing rss section")?)
}

async fn save_rss_feed(live: &Live<'_>, name: &ConfigEntryName) -> Result<RssFeed> {
    let changes = RssFeedChanges::new().enabled(false).urls(vec![
        "http://fakenews:8000/first?key=one".into(),
        "http://fakenews:8000/second".into(),
    ]);
    Ok(live
        .client
        .instance_config()
        .save_rss_feed(name, &changes)
        .await?)
}

pub(super) async fn saves_rss_feed(live: &Live<'_>) -> Result<()> {
    let saved = save_rss_feed(live, &ConfigEntryName::new("live-feed")?).await?;
    assert_eq!(
        saved.urls,
        [
            "http://fakenews:8000/first?key=one",
            "http://fakenews:8000/second"
        ]
    );
    assert!(rss_feeds(live).await?.contains(&saved));
    Ok(())
}

pub(super) async fn deletes_rss_feed(live: &Live<'_>) -> Result<()> {
    let name = ConfigEntryName::new("live-feed-deleted")?;
    let saved = save_rss_feed(live, &name).await?;
    live.client.instance_config().delete_rss_feed(&name).await?;
    assert!(!rss_feeds(live).await?.contains(&saved));
    Ok(())
}

async fn sorters(live: &Live<'_>) -> Result<Vec<Sorter>> {
    let config = section(live, Section::Sorters).await?;
    Ok(config.sorters.ok_or("missing sorters section")?)
}

async fn save_sorter(live: &Live<'_>, name: &ConfigEntryName) -> Result<Sorter> {
    let changes = SorterChanges::new()
        .categories(vec![
            input::CategoryName::named("tv")?,
            input::CategoryName::named("movies")?,
        ])
        .job_types(vec![input::SorterJobType::Tv, input::SorterJobType::Movie])
        .min_size_bytes(4096)
        .sort_string("%sn");
    Ok(live
        .client
        .instance_config()
        .save_sorter(name, &changes)
        .await?)
}

pub(super) async fn saves_sorter(live: &Live<'_>) -> Result<()> {
    let saved = save_sorter(live, &ConfigEntryName::new("live-sorter")?).await?;
    assert_eq!(
        saved.categories,
        ["tv", "movies"].map(|name| CategoryName::Named(name.into()))
    );
    assert_eq!(saved.job_types, [SorterJobType::Tv, SorterJobType::Movie]);
    assert_eq!(saved.min_size_bytes, 4096);
    assert!(sorters(live).await?.contains(&saved));
    Ok(())
}

pub(super) async fn deletes_sorter(live: &Live<'_>) -> Result<()> {
    let name = ConfigEntryName::new("live-sorter-deleted")?;
    let saved = save_sorter(live, &name).await?;
    live.client.instance_config().delete_sorter(&name).await?;
    assert!(!sorters(live).await?.contains(&saved));
    Ok(())
}

pub(super) async fn regenerates_api_key(live: &Live<'_>) -> Result<()> {
    let key = live.client.instance_config().regenerate_api_key().await?;
    let client = live.rig.builder_for_credential(key).await?.build()?;
    assert_eq!(
        client.check_credential().await?.credential,
        CredentialKind::ApiKey
    );
    Ok(())
}

pub(super) async fn regenerates_nzb_key(live: &Live<'_>) -> Result<()> {
    let key = live.client.instance_config().regenerate_nzb_key().await?;
    let client = live.rig.builder_for_credential(key).await?.build()?;
    assert_eq!(
        client.check_credential().await?.credential,
        CredentialKind::NzbKey
    );
    Ok(())
}

pub(super) async fn regenerates_certificates(live: &Live<'_>) -> Result<()> {
    let config = live.client.instance_config();
    assert!(config.regenerate_certificates().await?.regenerated);
    Ok(())
}

pub(super) async fn creates_backup(live: &Live<'_>) -> Result<()> {
    assert!(live.client.instance_config().create_backup().await?.passed);
    Ok(())
}

pub(super) async fn deletes_logs(live: &Live<'_>) -> Result<()> {
    Ok(live.client.instance_config().delete_logs().await?)
}
