use super::{Body, RequestBody, TINY_NZB};
use std::io;
use wiremock::{
    Match, Request,
    http::{HeaderMap, HeaderValue, Method},
};

const BOUNDARY: &str = "upload-boundary";
const OTHER_BOUNDARY: &str = "another-upload-boundary";
const VERSION_FORM: &[u8] = b"mode=version&output=json";

fn request(content_type: HeaderValue, body: Vec<u8>) -> Request {
    let mut headers = HeaderMap::new();
    headers.insert("content-type", content_type);
    Request {
        url: "http://localhost/api".parse().expect("valid test URL"),
        method: Method::POST,
        headers,
        body,
    }
}

fn form_request(body: &[u8]) -> Request {
    request(
        HeaderValue::from_static("application/x-www-form-urlencoded"),
        body.to_vec(),
    )
}

fn multipart_content_type(boundary: &str) -> HeaderValue {
    format!("multipart/form-data; boundary={boundary}")
        .parse()
        .expect("valid multipart content type")
}

fn multipart_request(boundary: &str, parts: &[&[u8]]) -> Request {
    let mut body = Vec::new();
    let delimiter = format!("--{boundary}\r\n");
    for part in parts {
        body.extend_from_slice(delimiter.as_bytes());
        body.extend_from_slice(part);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    request(multipart_content_type(boundary), body)
}

fn upload_parts() -> [Vec<u8>; 5] {
    [
        b"Content-Disposition: form-data; name=\"mode\"\r\n\r\naddfile".to_vec(),
        b"Content-Disposition: form-data; name=\"output\"\r\n\r\njson".to_vec(),
        b"Content-Disposition: form-data; name=\"apikey\"\r\n\r\nheld+key&suffix".to_vec(),
        b"Content-Disposition: form-data; name=\"cat\"\r\n\r\ntv".to_vec(),
        [
            b"Content-Disposition: form-data; name=\"nzbfile\"; filename=\"tiny.nzb\"\r\n\r\n",
            TINY_NZB,
        ]
        .concat(),
    ]
}

#[test]
fn matches_identical_form_and_rejects_different_form() {
    let expected = RequestBody(Body::Form(VERSION_FORM.to_vec()));
    assert!(expected.matches(&form_request(VERSION_FORM)));
    assert!(!expected.matches(&form_request(
        b"mode=auth&output=json&key=held%2Bkey%26suffix"
    )));
}

#[test]
fn matches_identical_multipart_under_either_declared_boundary() {
    let parts = upload_parts();
    let parts = parts.each_ref().map(Vec::as_slice);
    let expected = RequestBody::recorded(&multipart_request(BOUNDARY, &parts))
        .expect("record complete multipart reference");

    assert!(expected.matches(&multipart_request(BOUNDARY, &parts)));
    assert!(expected.matches(&multipart_request(OTHER_BOUNDARY, &parts)));
}

#[test]
fn rejects_changed_extra_and_missing_multipart_parts() {
    let parts = upload_parts();
    let [mode, output, key, category, file] = parts.each_ref().map(Vec::as_slice);
    let expected = RequestBody::recorded(&multipart_request(
        BOUNDARY,
        &[mode, output, key, category, file],
    ))
    .expect("record complete multipart reference");
    let changed = b"Content-Disposition: form-data; name=\"cat\"\r\n\r\nmovies";
    let extra = b"Content-Disposition: form-data; name=\"priority\"\r\n\r\n0";

    let cases: [(&str, &[&[u8]]); 3] = [
        ("changed category", &[mode, output, key, changed, file]),
        (
            "extra trailing part",
            &[mode, output, key, category, file, extra],
        ),
        ("missing category", &[mode, output, key, file]),
    ];
    for (case, candidate_parts) in cases {
        assert!(
            !expected.matches(&multipart_request(BOUNDARY, candidate_parts)),
            "{case}"
        );
    }
}

#[test]
fn rejects_cross_format_matches_in_both_directions() {
    let form = form_request(VERSION_FORM);
    let parts = upload_parts();
    let upload = multipart_request(BOUNDARY, &parts.each_ref().map(Vec::as_slice));
    let expected_form = RequestBody::recorded(&form).expect("record form reference");
    let expected_upload =
        RequestBody::recorded(&upload).expect("record complete multipart reference");

    assert!(!expected_form.matches(&upload));
    assert!(!expected_upload.matches(&form));
}

#[test]
fn rejects_delimiters_that_disagree_with_the_declared_boundary() {
    let parts = upload_parts();
    let mut upload = multipart_request(BOUNDARY, &parts.each_ref().map(Vec::as_slice));
    let expected = RequestBody::recorded(&upload).expect("record complete multipart reference");

    upload
        .headers
        .insert("content-type", multipart_content_type(OTHER_BOUNDARY));

    assert!(!expected.matches(&upload));
}

#[test]
fn records_form_bytes() {
    let recorded = RequestBody::recorded(&form_request(VERSION_FORM)).expect("record form");
    assert!(matches!(recorded.0, Body::Form(bytes) if bytes == VERSION_FORM));
}

#[test]
fn records_multipart_parts_in_wire_order_without_delimiters() {
    let parts = upload_parts();
    let upload = multipart_request(BOUNDARY, &parts.each_ref().map(Vec::as_slice));
    let recorded = RequestBody::recorded(&upload).expect("record complete multipart body");
    let expected = parts.map(|mut part| {
        part.extend_from_slice(b"\r\n");
        part
    });

    assert!(matches!(recorded.0, Body::Multipart(actual) if actual == expected));
}

#[test]
fn recording_requires_a_closing_multipart_delimiter() {
    let incomplete = request(
        multipart_content_type(BOUNDARY),
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"mode\"\r\n\r\naddfile\r\n")
            .into_bytes(),
    );

    let error = RequestBody::recorded(&incomplete).expect_err("missing closing delimiter");
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.to_string(), "incomplete reference multipart body");
}
