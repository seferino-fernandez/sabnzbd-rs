use sabnzbd_core::{Credential, Error, SabnzbdClient};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

pub(super) const KEY: &str = "held+key&suffix";

/// Starts a server that answers exactly one request.
pub(super) async fn server_for(reply: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(reply)
        .expect(1)
        .mount(&server)
        .await;
    server
}

pub(super) fn client(url: &str) -> Result<SabnzbdClient, Error> {
    SabnzbdClient::builder(url, Credential::nzb_key(KEY)).build()
}
