use super::rig::{Live, Result};
use sabnzbd_core::{
    Secret, ServerTest,
    input::{CertificateVerification, NonBlank},
};

pub(super) async fn reads_statistics(live: &Live<'_>) -> Result<()> {
    let statistics = live.client.servers().statistics().await?;
    assert!(statistics.servers.contains_key("fakenews"));
    Ok(())
}

/// The news server refuses only the password that the rig stores for `saved-password`.
pub(super) async fn tests(live: &Live<'_>) -> Result<()> {
    let servers = live.client.servers();
    let test = ServerTest::new(NonBlank::new("fakenews")?)
        .port(1119)
        .username("rig-user")
        .connections(1)
        .tls(false)
        .certificate_verification(CertificateVerification::Strict)
        .tls_ciphers("HIGH")
        .articles_per_request(1);
    let saved = test
        .clone()
        .saved_password_of(NonBlank::new("saved-password")?);
    let rejected = servers.test(&saved).await?;
    assert_eq!(
        (rejected.passed, rejected.message.as_deref()),
        (false, Some("481 authentication failed"))
    );
    let given = test.password(Secret::from("valid-for-rig").try_into()?);
    let accepted = servers.test(&given).await?;
    assert!(accepted.passed, "{accepted:?}");
    Ok(())
}

pub(super) async fn unblocks(live: &Live<'_>) -> Result<()> {
    let server = NonBlank::new("fakenews")?;
    Ok(live.client.servers().unblock(&server).await?)
}

pub(super) async fn disconnects(live: &Live<'_>) -> Result<()> {
    Ok(live.client.servers().disconnect().await?)
}
