use crate::support::{KEY, client, server_for};
use sabnzbd_core::Error;
use wiremock::ResponseTemplate;

#[tokio::test]
async fn a_redirect_is_reported_once_with_a_safe_location() {
    let header_value = include_str!("../hand-written/redirect-location.txt").trim_end();
    let server =
        server_for(ResponseTemplate::new(307).insert_header("location", header_value)).await;
    let error = client(&server.uri())
        .unwrap()
        .check_credential()
        .await
        .unwrap_err();
    assert!(!error.outcome_unknown());
    assert!(
        matches!(&error, Error::Redirected { status: 307, location: Some(location), .. } if location == "/other?apikey=********"),
        "{error:?}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn absolute_redirect_masks_user_info_arbitrary_query_and_held_key() {
    let location = format!("https://user:pass@host:8443/{KEY}/jane@example?i=42&r=token#anchor");
    let server = server_for(ResponseTemplate::new(302).insert_header("location", location)).await;
    let error = client(&server.uri()).unwrap().version().await.unwrap_err();
    let expected = "https://********@host:8443/********/jane@example?i=********&r=********#anchor";
    assert!(matches!(&error, Error::Redirected { location: Some(url), .. } if url == expected));
    assert_eq!(
        error.to_string(),
        format!("redirected (http 302) to {expected}")
    );
}

#[tokio::test]
async fn redirect_location_caps_length_at_8kib_and_redacts_encoded_credential() {
    let long_location = format!("https://host/{}", "a".repeat(9000));
    let long_server =
        server_for(ResponseTemplate::new(302).insert_header("location", long_location)).await;
    let long_error = client(&long_server.uri())
        .unwrap()
        .version()
        .await
        .unwrap_err();
    let Error::Redirected {
        location: Some(capped_url),
        ..
    } = long_error
    else {
        panic!("expected redirect with location");
    };
    assert_eq!(capped_url.len(), 8192);

    let encoded_key = KEY.replace('+', "%2B").replace('&', "%26");
    let encoded_server = server_for(
        ResponseTemplate::new(302).insert_header("location", format!("https://host/{encoded_key}")),
    )
    .await;
    let encoded_error = client(&encoded_server.uri())
        .unwrap()
        .version()
        .await
        .unwrap_err();
    assert!(
        matches!(&encoded_error, Error::Redirected { location: Some(redacted_url), .. } if redacted_url == sabnzbd_core::MASKED_VALUE),
        "{encoded_error:?}"
    );
}
