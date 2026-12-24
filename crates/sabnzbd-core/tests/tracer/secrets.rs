use crate::support::{capture, server_for};
use sabnzbd_core::{Credential, MASKED_VALUE, SabnzbdClient, Secret};
use serde_json::Value;
use wiremock::ResponseTemplate;

#[test]
fn captured_secrets_serialize_as_sent_and_stay_out_of_debug_output() {
    let reply: Value =
        serde_json::from_slice(&capture("60-config/01-get-config-misc.json").unwrap()).unwrap();
    let rig: Value =
        serde_json::from_str(include_str!("../../../../rig/secret-values.json")).unwrap();
    let key: Secret = serde_json::from_value(reply["config"]["misc"]["api_key"].clone()).unwrap();
    assert_eq!(key.expose().unwrap(), rig["settings"]["misc"]["api_key"]);
    let withheld: Secret =
        serde_json::from_value(reply["config"]["misc"]["email_pwd"].clone()).unwrap();
    assert_eq!(withheld.expose(), None);
    for (secret, sent) in [
        (key, &reply["config"]["misc"]["api_key"]),
        (withheld, &reply["config"]["misc"]["email_pwd"]),
    ] {
        assert_eq!(format!("{secret:?}"), MASKED_VALUE);
        let saved = serde_json::to_value(&secret).unwrap();
        assert_eq!(&saved, sent);
        assert_eq!(serde_json::from_value::<Secret>(saved).unwrap(), secret);
    }
    let supplied = Secret::from("**********");
    assert_eq!(supplied.expose(), Some("**********"));
    let unset: Option<Secret> = serde_json::from_value(Value::Null).unwrap();
    assert_eq!(serde_json::to_value(unset).unwrap(), Value::Null);
}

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
