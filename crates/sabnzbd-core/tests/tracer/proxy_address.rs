use crate::support::{KEY, capture, server_for};
use sabnzbd_core::{Credential, SabnzbdClient, StatusOptions};
use serde_json::Value;
use wiremock::ResponseTemplate;

#[tokio::test]
async fn dashboard_returns_the_proxy_address_as_sent() {
    let address = "socks5://user:password@host:1080?token=two words";
    // Hand-written proxy field. The three captured dashboard replies
    // have a null proxy. The other fields come from the fresh instance.
    let mut reply: Value =
        serde_json::from_slice(&capture("00-fresh/05-status.json").unwrap()).unwrap();
    reply["status"]["active_socks5_proxy"] = address.into();
    let server = server_for(ResponseTemplate::new(200).set_body_json(reply)).await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(KEY))
        .build()
        .unwrap();
    let status = client
        .instance()
        .status(&StatusOptions::new())
        .await
        .unwrap();
    assert_eq!(
        status.dashboard.unwrap().socks5_proxy.as_deref(),
        Some(address)
    );
}
