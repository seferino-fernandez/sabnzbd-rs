mod calls;
mod record;

use record::{Record, indexed};
use sabnzbd_core::{Credential, Error, MASKED_VALUE, SabnzbdClient};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, fmt::Debug};
use wiremock::{Mock, MockServer, matchers::method};

type Check<T> = Result<T, Box<dyn std::error::Error>>;

struct Rendered {
    json: String,
    debug: String,
}

fn render<T: Debug + Serialize>(value: &T) -> Check<Rendered> {
    Ok(Rendered {
        json: serde_json::to_string(value)?,
        debug: format!("{value:?}"),
    })
}

fn round_trip<T: Debug + Serialize + DeserializeOwned + PartialEq>(value: &T) -> Check<Rendered> {
    let output = render(value)?;
    if &serde_json::from_str::<T>(&output.json)? != value {
        return Err("decoded model changed on a JSON round trip".into());
    }
    Ok(output)
}

fn credential(value: &Credential) -> Check<Rendered> {
    Ok(Rendered {
        json: serde_json::to_string(&value.kind())?,
        debug: format!("{value:?}"),
    })
}

fn reasons() -> Check<BTreeMap<&'static str, &'static str>> {
    let mut entries = BTreeMap::new();
    for line in include_str!("captures/reasons.txt").lines() {
        let (id, reason) = line
            .split_once(" | ")
            .ok_or("reason entry needs an ID and reason")?;
        if reason.trim().is_empty() || entries.insert(id, reason).is_some() {
            return Err(format!("{id}: invalid reason list entry").into());
        }
    }
    Ok(entries)
}

#[derive(Deserialize)]
struct Rig {
    settings: BTreeMap<String, BTreeMap<String, String>>,
    other: OtherSecrets,
}

#[derive(Deserialize)]
struct OtherSecrets {
    server_password: String,
}

#[tokio::test]
async fn every_capture_is_accounted_for() {
    let root = sabnzbd_test_support::captures();
    let rows = indexed(root).unwrap();
    let mut skips = reasons().unwrap();
    let rig: Rig =
        serde_json::from_str(include_str!("../../../../rig/secret-values.json")).unwrap();
    let secrets: Vec<_> = rig
        .settings
        .values()
        .flat_map(BTreeMap::values)
        .chain([&rig.other.server_password])
        .map(String::as_str)
        .collect();
    let key = &rig.settings["misc"]["api_key"];
    let server = MockServer::start().await;
    let client = SabnzbdClient::builder(server.uri(), Credential::api_key(key.as_str()))
        .build()
        .unwrap();
    for (id, label) in &rows {
        let (record, response) =
            Record::read(root, id, label).unwrap_or_else(|e| panic!("{id}: {e}"));
        if skips.remove(id.as_str()).is_some() {
            continue;
        }
        let _mock = Mock::given(method("POST"))
            .respond_with(response)
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        let decoded = calls::decode(&client, &record).await;
        let public_error = decoded.as_ref().err().map(|failure| {
            failure
                .downcast_ref::<Error>()
                .unwrap_or_else(|| panic!("{id}: {failure}"))
        });
        assert!(
            record.expected.accepts(public_error),
            "{id}: expected {:?}, got {public_error:?}",
            record.expected
        );
        let debug = match decoded {
            Ok(output) => {
                // SABnzbd withholds a password as ten asterisks. Core adds no mask of its own.
                assert!(
                    !output.json.replace("**********", "").contains(MASKED_VALUE),
                    "{id}: decoded {label} was masked"
                );
                output.debug
            }
            Err(error) => format!("{error} {error:?}"),
        };
        assert!(
            secrets.iter().all(|secret| !debug.contains(secret)),
            "{id}: {label} exposes a rig secret in an error or in debug output"
        );
    }
    assert!(
        skips.is_empty(),
        "stale reason list IDs: {:?}",
        skips.keys()
    );
    assert_eq!(
        rows.len(),
        482,
        "size of the pinned SABnzbd 5.1.3 capture set"
    );
}
