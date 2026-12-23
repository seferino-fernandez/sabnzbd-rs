use super::{ReplyEnum, WireObject, WireValue};
use crate::{CategoryName, Credential, MASKED_VALUE, redact::Redactor};
use jiff::{Timestamp, civil::Date};
use std::time::Duration;

fn cred() -> Credential {
    Credential::api_key("super-secret-api-key")
}

fn parse_value<'a>(bytes: &'a [u8], cred: &'a Credential) -> WireValue<'a> {
    WireValue::parse(bytes, Redactor::new(cred)).expect("valid test JSON")
}

fn parse_object<'a>(bytes: &'a [u8], cred: &'a Credential) -> WireObject<'a> {
    parse_value(bytes, cred)
        .as_object()
        .expect("root JSON object")
}

#[test]
fn parse_reports_json_syntax_error_with_line_and_column() {
    let credential = cred();
    let error = WireValue::parse(
        br#"{"status":false,"error":"unclosed"#,
        Redactor::new(&credential),
    )
    .err()
    .expect("syntax error");
    assert_eq!(error.line(), 1);
    assert_eq!(error.column(), 33);
}

#[test]
fn object_array_rows_and_tuple2_reject_wrong_shapes() {
    let credential = cred();

    assert!(parse_value(b"[1, 2]", &credential).as_object().is_none());
    assert_eq!(
        parse_value(b"false", &credential).object("queue").err(),
        Some("queue")
    );
    assert!(parse_value(b"false", &credential).is_false());
    assert!(parse_value(b"null", &credential).is_null());
    assert!(parse_value(b"[]", &credential).is_empty_array());
    assert!(!parse_value(b"[1]", &credential).is_empty_array());
    assert!(!parse_value(b"{}", &credential).is_empty_array());

    let obj = parse_object(
        br#"{"pair":["OK",["id1"]],"short":["OK"],"obj":{},"rows":[{"n":1},2]}"#,
        &credential,
    );
    assert_eq!(obj.field("missing").err(), Some("missing"));
    let (first, second) = obj.field("pair").unwrap().tuple2("pair").unwrap();
    assert!(first.is_string("OK"));
    assert!(!first.is_string("ERR"));
    assert_eq!(second.array("pair").unwrap().len(), 1);
    assert_eq!(
        obj.field("short").unwrap().tuple2("short").err(),
        Some("short")
    );
    assert_eq!(obj.field("obj").unwrap().array("obj").err(), Some("obj"));
    assert_eq!(obj.rows("rows", |row| row.count("n")).err(), Some("rows"));
}

#[test]
fn absence_sentinels_cover_null_false_and_placeholder_strings() {
    let credential = cred();
    for raw in [
        b"null".as_slice(),
        b"false".as_slice(),
        br#""""#.as_slice(),
        br#""None""#.as_slice(),
        br#""-""#.as_slice(),
    ] {
        assert!(
            parse_value(raw, &credential).is_absent(),
            "expected absent for {}",
            String::from_utf8_lossy(raw)
        );
    }

    for raw in [
        b"true".as_slice(),
        b"0".as_slice(),
        br#""0""#.as_slice(),
        br#""value""#.as_slice(),
        b"{}".as_slice(),
        b"[]".as_slice(),
    ] {
        assert!(
            !parse_value(raw, &credential).is_absent(),
            "expected present for {}",
            String::from_utf8_lossy(raw)
        );
    }
}

#[test]
fn numeric_boolean_and_ratio_scalars_decode_mixed_wire_encodings() {
    let credential = cred();
    let obj = parse_object(
        br#"{
            "bt": true, "bf": false, "b1": 1, "b0": 0, "bs1": "1", "bs0": "0", "bbad": "yes",
            "u": "42", "s": -1, "c": 7, "ratio": "3/12", "bad_ratio": "3"
        }"#,
        &credential,
    );

    assert_eq!(obj.boolean("bt"), Ok(true));
    assert_eq!(obj.boolean("bf"), Ok(false));
    assert_eq!(obj.boolean("b1"), Ok(true));
    assert_eq!(obj.boolean("b0"), Ok(false));
    assert_eq!(obj.boolean("bs1"), Ok(true));
    assert_eq!(obj.boolean("bs0"), Ok(false));
    assert_eq!(obj.boolean("bbad"), Err("bbad"));
    assert_eq!(obj.boolean("missing"), Err("missing"));

    assert_eq!(obj.unsigned("u"), Ok(42));
    assert_eq!(obj.signed("s"), Ok(-1));
    assert_eq!(obj.count("c"), Ok(7));
    assert_eq!(obj.field("ratio").unwrap().ratio(), Some((3, 12)));
    assert_eq!(obj.field("bad_ratio").unwrap().ratio(), None);
}

#[test]
fn exact_bytes_preserves_integers_above_f64_precision_and_rejects_fractions() {
    let credential = cred();
    let obj = parse_object(
        br#"{
            "big_num": 9007199254740993,
            "big_str": "18446744073709551615",
            "sci": 1.5e6,
            "absent": "",
            "frac": 12.5,
            "bool_true": true
        }"#,
        &credential,
    );

    assert_eq!(obj.exact_bytes("big_num"), Ok(Some(9_007_199_254_740_993)));
    assert_eq!(obj.exact_bytes("big_str"), Ok(Some(u64::MAX)));
    assert_eq!(obj.exact_bytes("sci"), Ok(Some(1_500_000)));
    assert_eq!(obj.exact_bytes("absent"), Ok(None));
    assert_eq!(obj.exact_bytes("missing"), Ok(None));
    assert_eq!(obj.exact_bytes("frac"), Err("frac"));
    assert_eq!(obj.exact_bytes("bool_true"), Err("bool_true"));
}

#[test]
fn scaled_size_and_temporal_parsers_handle_sabnzbd_formats() {
    let credential = cred();
    let obj = parse_object(
        br#"{
            "mb": "1.5",
            "size": "2.5 GB",
            "timeleft": "1:02:03:04",
            "pause_zero": "0",
            "pause_neg": "-5",
            "pause_mmss": "12:34",
            "age": "4h",
            "age_zero": 0,
            "ts": 1700000000,
            "ts_zero": "0",
            "bad_time": "99:99"
        }"#,
        &credential,
    );

    assert_eq!(obj.scaled_bytes("mb", 1 << 20), Ok(1_572_864));
    assert_eq!(obj.size_bytes("size"), Ok(2_684_354_560));
    assert_eq!(
        obj.time_left("timeleft"),
        Ok(Duration::from_secs(86_400 + 2 * 3600 + 3 * 60 + 4))
    );
    assert_eq!(obj.pause("pause_zero"), Ok(None));
    assert_eq!(obj.pause("pause_neg"), Ok(Some(Duration::ZERO)));
    assert_eq!(
        obj.pause("pause_mmss"),
        Ok(Some(Duration::from_secs(12 * 60 + 34)))
    );
    assert_eq!(obj.pause("missing"), Ok(None));
    assert_eq!(obj.age("age"), Ok(Some(Duration::from_hours(4))));
    assert_eq!(obj.age("age_zero"), Ok(None));
    assert_eq!(
        obj.timestamp("ts"),
        Ok(Some(Timestamp::from_second(1_700_000_000).unwrap()))
    );
    assert_eq!(obj.timestamp("ts_zero"), Ok(None));
    assert_eq!(obj.time_left("bad_time"), Err("bad_time"));
}

#[test]
fn text_and_url_accessors_apply_redaction_rules_at_read_time() {
    let credential = cred();
    let obj = parse_object(
        br#"{
            "plain": "key=super-secret-api-key https://user:pw@example.com/a?token=abc",
            "instance": "password=hunter2 with super-secret-api-key",
            "url": "https://user:pw@example.com/feed?apikey=123&r=xyz",
            "error": "failed with password=hunter2 and super-secret-api-key",
            "patterns": " a , super-secret-api-key , ",
            "absent": "None",
            "not_text": 123
        }"#,
        &credential,
    );

    assert_eq!(
        obj.plain_text("plain").unwrap(),
        format!("key={MASKED_VALUE} https://{MASKED_VALUE}@example.com/a?token={MASKED_VALUE}")
    );
    assert_eq!(
        obj.instance_text("instance").unwrap(),
        format!("password={MASKED_VALUE} with {MASKED_VALUE}")
    );
    assert_eq!(
        obj.optional_url_text("url").unwrap().as_deref(),
        Some(
            format!(
                "https://{MASKED_VALUE}@example.com/feed?apikey={MASKED_VALUE}&r={MASKED_VALUE}"
            )
            .as_str()
        )
    );
    let redacted_url = obj.field("url").unwrap().redacted_url("url").unwrap();
    assert_eq!(
        redacted_url.expose(),
        "https://user:pw@example.com/feed?apikey=123&r=xyz"
    );
    assert_eq!(
        format!("{redacted_url:?}"),
        format!(
            "{:?}",
            format!(
                "https://{MASKED_VALUE}@example.com/feed?apikey={MASKED_VALUE}&r={MASKED_VALUE}"
            )
        )
    );
    assert_eq!(
        obj.field("error").unwrap().error_message("error").unwrap(),
        format!("failed with password={MASKED_VALUE} and {MASKED_VALUE}")
    );
    assert_eq!(
        obj.comma_patterns("patterns").unwrap(),
        vec!["a".to_owned(), MASKED_VALUE.to_owned()]
    );
    assert_eq!(obj.optional_plain_text("absent"), Ok(None));
    assert_eq!(obj.optional_plain_text("missing"), Ok(None));
    assert_eq!(obj.plain_text("not_text"), Err("not_text"));
    assert_eq!(
        obj.field("not_text").unwrap().plain_text_scalar("not_text"),
        Ok("123".to_owned())
    );
}

#[test]
fn typed_text_accessors_apply_redaction_rules_at_read_time() {
    #[derive(Debug, PartialEq, Eq)]
    enum SampleEnum {
        Known,
        Other(String),
    }
    impl ReplyEnum for SampleEnum {
        fn known(text: &str) -> Option<Self> {
            (text == "ok").then_some(Self::Known)
        }
        fn unrecognized(safe: String) -> Self {
            Self::Other(safe)
        }
    }

    let credential = cred();
    let obj = parse_object(
        br#"{
            "secret": "raw-server-password",
            "cat_default": "*",
            "cat_named": "tv-super-secret-api-key",
            "enum_known": "ok",
            "enum_unknown": "state-super-secret-api-key"
        }"#,
        &credential,
    );

    let secret = obj.field("secret").unwrap().secret("secret").unwrap();
    assert_eq!(secret.expose(), Some("raw-server-password"));
    assert_eq!(format!("{secret:?}"), MASKED_VALUE);

    assert_eq!(obj.category_name("cat_default"), Ok(CategoryName::Default));
    assert_eq!(
        obj.category_name("cat_named"),
        Ok(CategoryName::Named(format!("tv-{MASKED_VALUE}")))
    );

    assert_eq!(
        obj.reply_enum::<SampleEnum>("enum_known"),
        Ok(SampleEnum::Known)
    );
    assert_eq!(
        obj.reply_enum::<SampleEnum>("enum_unknown"),
        Ok(SampleEnum::Other(format!("state-{MASKED_VALUE}")))
    );
}

#[test]
fn dynamic_map_helpers_redact_or_parse_keys_without_exposing_raw_names() {
    let credential = cred();
    let obj = parse_object(
        br#"{
            "servers": {"news.super-secret-api-key.example": 10},
            "daily": {"2026-04-01": 512, "2026-04-02": "1024"},
            "bad_daily": {"not-a-date": 1},
            "rss": {"filter2": ["a"], "filter0": ["b"], "other": "x", "filterbad": "y"},
            "min_size": "1.5M"
        }"#,
        &credential,
    );

    let servers = obj.object("servers").unwrap().plain_text_entries();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].0, format!("news.{MASKED_VALUE}.example"));
    assert_eq!(servers[0].1.unsigned(), Some(10));

    let daily = obj
        .object("daily")
        .unwrap()
        .date_map("daily", WireValue::unsigned)
        .unwrap();
    assert_eq!(daily.get(&Date::constant(2026, 4, 1)), Some(&512));
    assert_eq!(daily.get(&Date::constant(2026, 4, 2)), Some(&1024));
    assert_eq!(
        obj.object("bad_daily")
            .unwrap()
            .date_map("bad_daily", WireValue::unsigned),
        Err("bad_daily")
    );

    let filters = obj.object("rss").unwrap().numbered_entries("filter");
    assert_eq!(filters.len(), 2);
    assert_eq!(filters[0].0, 0);
    assert_eq!(filters[1].0, 2);

    assert_eq!(obj.truncated_size_bytes("min_size"), Ok(1_572_864));
}
