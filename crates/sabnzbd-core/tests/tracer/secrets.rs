use crate::support::{capture, server_for};
use sabnzbd_core::{Credential, SabnzbdClient};
use wiremock::ResponseTemplate;

#[tokio::test]
async fn a_reply_that_holds_the_key_text_is_returned_as_sent() {
    let server = server_for(
        ResponseTemplate::new(200).set_body_bytes(capture("00-fresh/01-version.json").unwrap()),
    )
    .await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key("5.1"))
        .build()
        .unwrap();
    assert_eq!(client.version().await.unwrap().version, "5.1.3");
}
