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

/// The news server refuses the password `wrong` and accepts any other, or none at all. So a refusal
/// shows that the instance used the password it was given, or the one saved for the named server.
pub(super) async fn tests(live: &Live<'_>) -> Result<()> {
    let test = ServerTest::new(NonBlank::new("fakenews")?)
        .port(1119)
        .username("rig-user")
        .connections(1)
        .tls(false)
        .certificate_verification(CertificateVerification::Strict)
        .tls_ciphers("HIGH")
        .articles_per_request(1);
    for refused in [
        test.clone().password(Secret::from("wrong").try_into()?),
        test.saved_password_of(NonBlank::new("saved-password")?),
    ] {
        let result = live.client.servers().test(&refused).await?;
        assert_eq!(
            (result.passed, result.message.as_deref()),
            (false, Some("481 authentication failed"))
        );
    }
    Ok(())
}

pub(super) async fn unblocks(live: &Live<'_>) -> Result<()> {
    let server = NonBlank::new("fakenews")?;
    Ok(live.client.servers().unblock(&server).await?)
}

pub(super) async fn disconnects(live: &Live<'_>) -> Result<()> {
    Ok(live.client.servers().disconnect().await?)
}
