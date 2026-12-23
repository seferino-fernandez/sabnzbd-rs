use crate::support::{capture, server_for};
use sabnzbd_core::{Credential, MASKED_VALUE, RedactedUrl, SabnzbdClient, Secret};
use serde_json::Value;
use wiremock::ResponseTemplate;

#[test]
fn captured_secrets_distinguish_withheld_unset_and_serialized_values() {
    let reply: Value =
        serde_json::from_slice(&capture("60-config/01-get-config-misc.json").unwrap()).unwrap();
    let rig: Value =
        serde_json::from_str(include_str!("../../../../rig/secret-values.json")).unwrap();
    let key: Secret = serde_json::from_value(reply["config"]["misc"]["api_key"].clone()).unwrap();
    assert_eq!(key.expose().unwrap(), rig["settings"]["misc"]["api_key"]);
    let withheld: Secret =
        serde_json::from_value(reply["config"]["misc"]["email_pwd"].clone()).unwrap();
    assert_eq!(withheld.expose(), None);
    let supplied = Secret::from("**********");
    assert_eq!(supplied.expose(), Some("**********"));
    assert_eq!(MASKED_VALUE, "********");
    for secret in [key, withheld, supplied] {
        assert_eq!(format!("{secret:?}"), MASKED_VALUE);
        let saved = serde_json::to_value(secret).unwrap();
        assert_eq!(saved, MASKED_VALUE);
        let restored: Secret = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.expose(), Some(MASKED_VALUE));
    }
    let unset: Option<Secret> = serde_json::from_value(Value::Null).unwrap();
    assert_eq!(serde_json::to_value(unset).unwrap(), Value::Null);
}

#[test]
fn captured_indexer_url_round_trips_only_in_redacted_form() {
    let reply: Value = serde_json::from_slice(&capture("30-queue/19-queue.json").unwrap()).unwrap();
    let rig: Value =
        serde_json::from_str(include_str!("../../../../rig/secret-values.json")).unwrap();
    let indexer_key = rig["other"]["url_key"].as_str().unwrap();
    let original = reply["queue"]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|slot| {
            slot["filename"]
                .as_str()?
                .strip_prefix("Trying to fetch NZB from ")
        })
        .find(|url| url.contains(indexer_key))
        .unwrap();
    let field = RedactedUrl::from(original.to_owned());
    let saved = serde_json::to_value(&field).unwrap();
    assert_eq!(field.expose(), original);
    assert_eq!(saved, original.replace(indexer_key, MASKED_VALUE));
    assert!(!format!("{field:?}").contains(indexer_key));
    let restored: RedactedUrl = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(restored.expose(), saved.as_str().unwrap());
}

#[tokio::test]
async fn version_masks_the_held_credential_in_the_captured_reply() {
    let server = server_for(
        ResponseTemplate::new(200).set_body_bytes(capture("00-fresh/01-version.json").unwrap()),
    )
    .await;
    let client = SabnzbdClient::builder(server.uri(), Credential::nzb_key("5.1"))
        .build()
        .unwrap();
    assert_eq!(client.version().await.unwrap().version, "********.3");
}
