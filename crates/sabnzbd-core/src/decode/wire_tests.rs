use super::{ReplyEnum, WireObject, WireValue, stored_size_bytes};
use crate::{CategoryName, MASKED_VALUE};
use jiff::{SignedDuration, Timestamp, civil::Date};
use std::time::Duration;

fn parse_value(bytes: &[u8]) -> WireValue<'_> {
    WireValue::parse(bytes).expect("valid test JSON")
}

fn parse_object(bytes: &[u8]) -> WireObject<'_> {
    parse_value(bytes).as_object().expect("root JSON object")
}

#[test]
fn parse_reports_json_syntax_error_with_line_and_column() {
    let error = WireValue::parse(br#"{"status":false,"error":"unclosed"#)
        .err()
        .expect("syntax error");
    assert_eq!(error.line(), 1);
    assert_eq!(error.column(), 33);
}

#[test]
fn object_array_rows_and_tuple2_reject_wrong_shapes() {
    assert!(parse_value(b"[1, 2]").as_object().is_none());
    assert_eq!(parse_value(b"false").object("queue").err(), Some("queue"));
    assert!(parse_value(b"false").is_false());
    assert!(parse_value(b"null").is_null());
    assert!(parse_value(b"[]").is_empty_array());
    assert!(!parse_value(b"[1]").is_empty_array());
    assert!(!parse_value(b"{}").is_empty_array());

    let obj =
        parse_object(br#"{"pair":["OK",["id1"]],"short":["OK"],"obj":{},"rows":[{"n":1},2]}"#);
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
    for raw in [
        b"null".as_slice(),
        b"false".as_slice(),
        br#""""#.as_slice(),
        br#""None""#.as_slice(),
        br#""-""#.as_slice(),
    ] {
        assert!(
            parse_value(raw).is_absent(),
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
            !parse_value(raw).is_absent(),
            "expected present for {}",
            String::from_utf8_lossy(raw)
        );
    }
}

#[test]
fn free_text_may_be_a_word_that_means_absent_elsewhere() {
    let obj = parse_object(
        br#"{"none": "None", "dash": "-", "empty": "", "null": null, "false": false, "number": 1}"#,
    );
    for (key, expected) in [
        ("none", Ok(Some("None".to_owned()))),
        ("dash", Ok(Some("-".to_owned()))),
        ("empty", Ok(None)),
        ("null", Ok(None)),
        ("false", Ok(None)),
        ("missing", Ok(None)),
        ("number", Err("number")),
    ] {
        assert_eq!(obj.optional_free_text(key), expected, "{key}");
    }
}

#[test]
fn an_object_with_a_repeated_member_is_refused() {
    assert!(
        parse_value(br#"{"paused": true, "paused": false}"#)
            .as_object()
            .is_none()
    );
    let outer = parse_object(br#"{"queue": {"paused": true, "p\u0061used": false}}"#);
    assert_eq!(outer.object("queue").err(), Some("queue"));
}

#[test]
fn numeric_and_boolean_scalars_decode_mixed_wire_encodings() {
    let obj = parse_object(
        br#"{
            "bt": true, "bf": false, "b1": 1, "b0": 0, "bs1": "1", "bs0": "0", "bbad": "yes",
            "u": "42", "s": -1, "c": 7
        }"#,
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
}

#[test]
fn position_reads_a_volume_with_or_without_its_total() {
    for (raw, expected) in [
        (r#""03/12""#, Some((3, Some(12)))),
        (r#""3""#, Some((3, None))),
        (r#""0""#, Some((0, None))),
        (r#""3/""#, None),
        (r#""unknown""#, None),
    ] {
        assert_eq!(parse_value(raw.as_bytes()).position(), expected, "{raw}");
    }
}

#[test]
fn exact_bytes_preserves_integers_above_f64_precision_and_rejects_fractions() {
    let obj = parse_object(
        br#"{
            "big_num": 9007199254740993,
            "big_str": "18446744073709551615",
            "sci": 1.5e6,
            "absent": "",
            "frac": 12.5,
            "bool_true": true
        }"#,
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
    let obj = parse_object(
        br#"{
            "mb": "1.5",
            "size": "2.5 GB",
            "timeleft": "1:02:03:04",
            "pause_zero": "0",
            "pause_neg": "-5",
            "pause_mmss": "12:34",
            "ts": 1700000000,
            "ts_zero": "0",
            "bad_time": "99:99"
        }"#,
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
    assert_eq!(
        obj.timestamp("ts"),
        Ok(Some(Timestamp::from_second(1_700_000_000).unwrap()))
    );
    assert_eq!(obj.timestamp("ts_zero"), Ok(None));
    assert_eq!(obj.time_left("bad_time"), Err("bad_time"));
}

#[test]
fn age_is_signed_because_a_date_can_be_ahead_of_the_instance() {
    for (raw, expected) in [
        (r#""4h""#, Ok(Some(SignedDuration::from_hours(4)))),
        (r#""0m""#, Ok(Some(SignedDuration::ZERO))),
        (r#""-2d""#, Ok(Some(SignedDuration::from_hours(-48)))),
        ("0", Ok(None)),
        (r#""-""#, Ok(None)),
        (r#""--2d""#, Err("avg_age")),
        (r#""-2""#, Err("avg_age")),
    ] {
        let value = parse_value(raw.as_bytes());
        assert_eq!(value.age("avg_age"), expected, "{raw}");
    }
}

#[test]
fn stored_sizes_read_as_the_instance_reads_them() {
    for (text, expected) in [
        ("100G", 107_374_182_400),
        ("up to 5 M", 5_242_880),
        ("unlimited", 0),
        ("", 0),
        ("-1", 0),
        ("99999999999999999999", u64::MAX),
        ("99999999P", u64::MAX),
    ] {
        assert_eq!(stored_size_bytes(text), expected, "{text}");
    }
}

#[test]
fn only_a_signed_size_may_be_below_zero() {
    for (raw, signed, unsigned) in [
        (r#""2.5 GB""#, Some(2_684_354_560), Some(2_684_354_560)),
        (r#""-110 KB""#, Some(-112_640), None),
        (r#""0 B""#, Some(0), Some(0)),
        (r#""--110 KB""#, None, None),
        (r#""-""#, None, None),
    ] {
        let value = parse_value(raw.as_bytes());
        assert_eq!(value.signed_size_bytes(), signed, "{raw}");
        assert_eq!(value.size_bytes(), unsigned, "{raw}");
    }
}

#[test]
fn text_accessors_return_what_the_instance_sent() {
    let url = "https://user:pw@example.com/feed?apikey=123&r=x y";
    let obj = parse_object(
        br#"{
            "text": "password=hunter2 https:\/\/user:pw@example.com/a?token=abc",
            "url": "https://user:pw@example.com/feed?apikey=123&r=x y",
            "list": ["token=abc", ""],
            "patterns": " a , apikey=123 , ",
            "absent": "None",
            "not_text": 123
        }"#,
    );

    assert_eq!(
        obj.text("text").as_deref(),
        Ok("password=hunter2 https://user:pw@example.com/a?token=abc")
    );
    assert_eq!(obj.optional_text("url"), Ok(Some(url.to_owned())));
    assert_eq!(
        obj.text_list("list"),
        Ok(vec!["token=abc".to_owned(), String::new()])
    );
    assert_eq!(
        obj.comma_patterns("patterns"),
        Ok(vec!["a".to_owned(), "apikey=123".to_owned()])
    );
    assert_eq!(obj.optional_text("absent"), Ok(None));
    assert_eq!(obj.optional_text("missing"), Ok(None));
    assert_eq!(obj.text("not_text"), Err("not_text"));
    assert_eq!(
        obj.field("not_text").unwrap().text_scalar("not_text"),
        Ok("123".to_owned())
    );
}

#[test]
fn typed_text_accessors_keep_unknown_text() {
    #[derive(Debug, PartialEq, Eq)]
    enum SampleEnum {
        Known,
        Other(String),
    }
    impl ReplyEnum for SampleEnum {
        fn known(text: &str) -> Option<Self> {
            (text == "ok").then_some(Self::Known)
        }
        fn unrecognized(text: String) -> Self {
            Self::Other(text)
        }
    }

    let obj = parse_object(
        br#"{
            "secret": "raw-server-password",
            "cat_default": "*",
            "cat_named": "tv-apikey=123",
            "enum_known": "ok",
            "enum_unknown": "state-apikey=123"
        }"#,
    );

    let secret = obj.field("secret").unwrap().secret("secret").unwrap();
    assert_eq!(secret.expose(), Some("raw-server-password"));
    assert_eq!(format!("{secret:?}"), MASKED_VALUE);

    assert_eq!(obj.category_name("cat_default"), Ok(CategoryName::Default));
    assert_eq!(
        obj.category_name("cat_named"),
        Ok(CategoryName::Named("tv-apikey=123".to_owned()))
    );

    assert_eq!(
        obj.reply_enum::<SampleEnum>("enum_known"),
        Ok(SampleEnum::Known)
    );
    assert_eq!(
        obj.reply_enum::<SampleEnum>("enum_unknown"),
        Ok(SampleEnum::Other("state-apikey=123".to_owned()))
    );
}

#[test]
fn dynamic_map_helpers_keep_or_parse_keys() {
    let obj = parse_object(
        br#"{
            "servers": {"news.example": 10},
            "daily": {"2026-04-01": 512, "2026-04-02": "1024"},
            "bad_daily": {"not-a-date": 1},
            "rss": {"filter2": ["a"], "filter0": ["b"], "other": "x", "filterbad": "y"},
            "min_size": "1.5M"
        }"#,
    );

    let servers = obj.object("servers").unwrap();
    let entries: Vec<_> = servers
        .entries()
        .map(|(name, value)| (name, value.unsigned()))
        .collect();
    assert_eq!(entries, [("news.example", Some(10))]);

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

    assert_eq!(obj.stored_size_bytes("min_size"), Ok(1_572_864));
}
