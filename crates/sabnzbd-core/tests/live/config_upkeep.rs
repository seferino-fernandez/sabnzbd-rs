use super::rig::{Result, Rig};
use sabnzbd_core::{
    AccessDeniedReason, CredentialKind, Error, InstanceConfigQuery, QueueQuery, SabnzbdClient,
    Secret, Section, SettingValue,
};

async fn misc_setting(client: &SabnzbdClient, name: &str) -> Result<SettingValue> {
    let config = client
        .instance_config()
        .get(&InstanceConfigQuery::new().section(Section::Misc).name(name))
        .await?;
    config
        .misc
        .and_then(|settings| settings.get(name).cloned())
        .ok_or_else(|| format!("missing misc setting {name}").into())
}

pub(super) async fn changes_stored_settings(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    let clamped = handle
        .set(sabnzbd_core::WritableSetting::new(Section::Misc, "history_limit")?.change("-5")?)
        .await?
        .value;
    assert_eq!(clamped, SettingValue::Integer(0));
    assert_eq!(misc_setting(client, "history_limit").await?, clamped);
    let stored = handle
        .set(
            sabnzbd_core::WritableSetting::new(Section::Misc, "email_pwd")?
                .change(Secret::from("live-rig-password"))?,
        )
        .await?
        .value;
    assert!(matches!(stored, SettingValue::Secret(Some(secret)) if secret.expose().is_none()));
    assert_eq!(
        handle
            .set(
                sabnzbd_core::WritableSetting::new(Section::Misc, "email_pwd")?
                    .change(Secret::from(""))?
            )
            .await?
            .value,
        SettingValue::Secret(None)
    );
    assert_eq!(
        misc_setting(client, "email_pwd").await?,
        SettingValue::Secret(None)
    );
    Ok(())
}

pub(super) async fn resets_misc_settings(client: &SabnzbdClient) -> Result<()> {
    let handle = client.instance_config();
    handle
        .set(sabnzbd_core::WritableSetting::new(Section::Misc, "history_limit")?.change(25)?)
        .await?;
    handle
        .set(sabnzbd_core::WritableSetting::new(Section::Misc, "bandwidth_max")?.change("10M")?)
        .await?;
    handle
        .reset_to_default(&sabnzbd_core::MiscSettings::new([
            "history_limit",
            "bandwidth_max",
        ])?)
        .await?;
    assert_eq!(
        misc_setting(client, "history_limit").await?,
        SettingValue::Integer(10)
    );
    assert_eq!(
        misc_setting(client, "bandwidth_max").await?,
        SettingValue::Text(String::new())
    );
    Ok(())
}

pub(super) async fn creates_config_backup(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let backup = client.instance_config().create_backup().await?;
    assert!(backup.passed);
    let path = backup
        .message
        .ok_or("the instance returned no backup path")?;
    assert!(rig.job_path_exists(&path)?);
    Ok(())
}

pub(super) async fn deletes_log_files(client: &SabnzbdClient) -> Result<()> {
    const STARTUP: &str = "Starting SABnzbd.py-";
    let instance = client.instance();
    assert!(instance.log().await?.log.contains(STARTUP));
    client.instance_config().delete_logs().await?;
    assert!(!instance.log().await?.log.contains(STARTUP));
    Ok(())
}

pub(super) async fn regenerates_certificates(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let previous = rig.certificate()?;
    assert!(
        client
            .instance_config()
            .regenerate_certificates()
            .await?
            .regenerated
    );
    assert!(rig.certificate()? != previous);
    Ok(())
}

pub(super) async fn regenerates_nzb_key(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    let old_client = rig.nzb_key_builder().await?.build()?;
    let key = client.instance_config().regenerate_nzb_key().await?;
    assert_eq!(key.kind(), CredentialKind::NzbKey);
    let replacement = rig.builder_for_credential(key).await?.build()?;
    assert_eq!(
        replacement.check_credential().await?.credential,
        CredentialKind::NzbKey
    );
    assert!(matches!(
        old_client.check_credential().await,
        Err(Error::AccessDenied {
            reason: AccessDeniedReason::KeyIncorrect,
            ..
        })
    ));
    Ok(())
}

pub(super) async fn regenerates_api_key(rig: &mut Rig, client: &SabnzbdClient) -> Result<()> {
    let key = client.instance_config().regenerate_api_key().await?;
    assert_eq!(key.kind(), CredentialKind::ApiKey);
    rig.set_api_credential(key);
    let replacement = rig.builder().await?.build()?;
    let query = QueueQuery::new().limit(std::num::NonZeroU32::MIN);
    replacement.queue().list(&query).await?;
    assert!(matches!(
        client.queue().list(&query).await,
        Err(Error::AccessDenied {
            reason: AccessDeniedReason::KeyIncorrect,
            ..
        })
    ));
    Ok(())
}
