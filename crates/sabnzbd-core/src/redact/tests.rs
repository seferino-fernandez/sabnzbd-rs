use std::borrow::Cow;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use super::free_text::{AUTHORIZATION_NAMES, COOKIE_NAMES};
use super::{MASKED_VALUE, Redactor, SENSITIVE_KEYWORDS};
use crate::{Credential, decode::WireValue};

fn instance_text(text: &str) -> Cow<'_, str> {
    Redactor::new(&Credential::api_key("test-held-key")).instance_text(text)
}

#[test]
fn quote_parity_holds_across_short_boundary_multibyte_and_long_inputs() {
    let redactor = Redactor::without_credential();

    // Odd count of the trailing quote (including it) leaves the closing quote
    // and trailing delimiter visible; even count masks the entire value.
    for (quote, other_a, other_b) in [('\'', '`', '"'), ('`', '\'', '"'), ('"', '\'', '`')] {
        let check = |prefix: &str, inner_quotes: usize, body: &str| {
            // Insert `inner_quotes` occurrences of `quote` inside `body`, plus
            // unrelated quotes (`other_a`, `other_b`) that must not flip parity.
            let mut payload = format!("x{other_a}{body}{other_b}");
            for _ in 0..inner_quotes {
                payload.push(quote);
                payload.push('z');
            }
            let input = format!("{prefix}token: {payload}{quote},");
            let expected = if inner_quotes.is_multiple_of(2) {
                format!("{prefix}token: ********{quote},")
            } else {
                format!("{prefix}token: ********")
            };
            assert_eq!(
                redactor.instance_text(&input),
                expected,
                "quote={quote:?} inner_quotes={inner_quotes} prefix_len={} payload_len={}",
                prefix.len(),
                payload.len(),
            );
        };

        // Short and multi-byte UTF-8 prefixes and payloads.
        for prefix in ["", "a ", "'`\" ", "é'🦀`界\" "] {
            for body in ["v", "é🦀界", "'`\""] {
                let safe_body = body.replace(quote, "m");
                for inner_quotes in 0..=4 {
                    check(prefix, inner_quotes, &safe_body);
                }
            }
        }

        check_block_boundary_quote_parity(redactor, quote, other_a, other_b);

        // Multi-KiB input with multi-byte UTF-8 and quotes across many blocks.
        let long_prefix = format!("{} ", "é'🦀`界\"x".repeat(1200));
        let long_body = format!("{}é🦀界", format!("a{other_a}b{other_b}").repeat(600));
        for inner_quotes in [0, 1, 2, 3] {
            check(&long_prefix, inner_quotes, &long_body);
        }
    }

    // Zero-copy preservation holds on quote-free and quote-heavy safe inputs,
    // including inputs that pass the free-text keyword check and exercise quote counting.
    let no_quotes = format!("token {}", "x".repeat(16 * 1024));
    let many_quotes = format!("token {}", "'`\"é🦀界".repeat(2048));
    for safe in [no_quotes.as_str(), many_quotes.as_str()] {
        assert!(
            matches!(redactor.instance_text(safe), Cow::Borrowed(borrowed) if borrowed == safe),
            "unchanged instance_text should stay borrowed"
        );
        assert!(
            matches!(redactor.log(safe), Cow::Borrowed(borrowed) if borrowed == safe),
            "unchanged log should stay borrowed"
        );
    }
}

fn check_block_boundary_quote_parity(
    redactor: Redactor<'_>,
    quote: char,
    other_a: char,
    other_b: char,
) {
    let mut hit_start_multiple = false;
    let mut hit_end_multiple = false;
    let key_prefix = " token: ";
    for value_start in [62_usize, 63, 64, 65, 66, 127, 128, 129] {
        let pad_len = value_start.saturating_sub(key_prefix.len());
        let prefix = format!(
            "{} ",
            "x'`\"".chars().cycle().take(pad_len).collect::<String>()
        );
        assert_eq!(prefix.len().saturating_add("token: ".len()), value_start);
        hit_start_multiple |= value_start.is_multiple_of(64);
        for value_len in [63_usize, 64, 65, 127, 128, 129] {
            for inner_quotes in [0_usize, 1, 2, 3] {
                let fill_len = value_len.saturating_sub(inner_quotes).saturating_sub(2);
                let mut payload = String::with_capacity(value_len);
                payload.push('x');
                payload.extend([other_a, other_b, 'a'].into_iter().cycle().take(fill_len));
                for _ in 0..inner_quotes {
                    payload.push(quote);
                }
                let input = format!("{prefix}token: {payload}{quote},");
                let value_end = value_start.saturating_add(payload.len()).saturating_add(1);
                assert_eq!(value_end, value_start.saturating_add(value_len));
                hit_end_multiple |= value_end.is_multiple_of(64);
                let expected = if inner_quotes.is_multiple_of(2) {
                    format!("{prefix}token: ********{quote},")
                } else {
                    format!("{prefix}token: ********")
                };
                assert_eq!(
                    redactor.instance_text(&input),
                    expected,
                    "quote={quote:?} value_start={value_start} value_end={value_end} inner_quotes={inner_quotes}",
                );
            }
        }
    }
    assert!(hit_start_multiple && hit_end_multiple);
}

#[test]
fn keywords_and_urls_in_text_fields() {
    for (input, expected) in [
        ("apikey=S", "apikey=********"),
        ("https://u:S@h", "https://********@h"),
        ("https://h/passkey/S/rss", "https://h/passkey/********/rss"),
        (r#"{"password":"S"}"#, r#"{"password":"********"}"#),
        ("note apikey=S", "note apikey=********"),
        (
            "https://example.invalid/apikey/S?passkey=S",
            "https://example.invalid/apikey/********?passkey=********",
        ),
        ("token: S", "token: ********"),
        ("Authorization:", "Authorization:"),
        ("next", "next"),
        ("password=S", "password=********"),
        ("keep this", "keep this"),
    ] {
        assert_eq!(instance_text(input), expected);
    }
}

#[test]
fn instance_text_redacts_every_sensitive_keyword_and_credential_header() {
    let redactor = Redactor::without_credential();
    for raw in SENSITIVE_KEYWORDS {
        let name = std::str::from_utf8(raw).expect("sensitive keywords are ASCII");
        let input = format!("{name}=secret-value");
        assert_eq!(
            redactor.instance_text(&input),
            format!("{name}=********"),
            "sensitive keyword {name:?} was not redacted"
        );
    }
    for header in AUTHORIZATION_NAMES {
        let bearer = format!("{header}: Bearer secret-value");
        assert_eq!(
            redactor.instance_text(&bearer),
            format!("{header}: Bearer ********"),
            "authorization header {header:?} was not redacted"
        );
        let pair = format!("{header}=secret-value");
        assert_eq!(
            redactor.instance_text(&pair),
            format!("{header}=********"),
            "authorization pair {header:?} was not redacted"
        );
    }
    for header in COOKIE_NAMES {
        let value = format!("{header}: sid=secret-value; Path=/");
        assert_eq!(
            redactor.instance_text(&value),
            format!("{header}: ********"),
            "cookie header {header:?} was not redacted"
        );
        let pair = format!("{header}=secret-value");
        assert_eq!(
            redactor.instance_text(&pair),
            format!("{header}=********"),
            "cookie pair {header:?} was not redacted"
        );
    }
}

#[test]
fn keyword_spellings_in_free_text() {
    for key in [
        "apikey",
        "apiKey",
        "API_KEY",
        "apitoken",
        "password",
        "passwordConfirmation",
        "sslCertPassword",
        "proxyPassword",
        "passkey",
        "secret",
        "token",
        "Authorization",
        "proxy-authorization",
        "client_secret",
        "access_token",
        "refresh_token",
        "X-Api-Key",
        "Api-Key",
        "x_api_key",
        "privateKey",
        "private_key",
        "sessionToken",
        "accessToken",
        "clientSecret",
        "apiKeys",
        "Cookie",
        "Set-Cookie",
        "credentials",
        "api%5Fkey",
    ] {
        assert_eq!(
            instance_text(&format!("{key}=S")),
            format!("{key}=********")
        );
    }
    for name in [
        "mytoken",
        "authtoken",
        "token_count",
        "keyboard",
        "secretary",
        "signatureVersion",
        "tokensUsed",
    ] {
        let text = format!("{name}=visible");
        assert_eq!(instance_text(&text), text);
    }
}

#[test]
fn plural_tokens_stay_readable_in_free_text() {
    for text in ["tokens used: 4096", "maxTokens=4096", "tokens=12"] {
        assert_eq!(instance_text(text), text);
    }
}

#[test]
fn signature_keys_are_sensitive() {
    assert_eq!(
        instance_text("X-Amz-Signature=S&X-Amz-Date=1"),
        "X-Amz-Signature=********&X-Amz-Date=1"
    );
}

#[test]
fn aws_style_compound_keys_are_sensitive() {
    for key in [
        "aws_secret_access_key",
        "AWS_SECRET_ACCESS_KEY",
        "accessKey",
        "passphrase",
        "db_passwd",
        "PWD",
    ] {
        assert_eq!(
            instance_text(&format!("{key}=sentinel-secret")),
            format!("{key}=********")
        );
    }
    assert_eq!(
        instance_text("AWS_SECRET_ACCESS_KEY=sentinel-secret passphrase: sentinel-secret"),
        "AWS_SECRET_ACCESS_KEY=******** passphrase: ********"
    );
    for visible in ["key=v", "pass=v", "auth=v", "aws_access_key_id=v"] {
        assert_eq!(instance_text(visible), visible);
    }
}

#[test]
fn scrubbing_masks_a_secret_holding_a_delimiter_whole() {
    for secret in ["hunter2&strandedtail", "hunter2 strandedtail"] {
        let credential = Credential::api_key(secret);
        let input = format!("rejected password={secret}");
        let redacted = Redactor::new(&credential).instance_text(&input);
        assert_eq!(redacted, "rejected password=********");
        assert!(!redacted.contains("strandedtail"));
    }
}

#[test]
fn scrubbing_masks_a_secret_in_unkeyed_text() {
    let credential = Credential::api_key("sentinel-secret");
    assert_eq!(
        Redactor::new(&credential).instance_text("the key is sentinel-secret"),
        "the key is ********"
    );
}

#[test]
fn redact_text_borrows_text_it_does_not_change() {
    for text in [
        "nothing to hide",
        "Some.Show.S01E01.1080p.WEB-DL",
        "2026-10-27T12:00:00Z",
        "token expired",
    ] {
        assert!(
            matches!(instance_text(text), Cow::Borrowed(_)),
            "{text:?} is borrowed"
        );
    }
}

fn timed<T>(redact: impl FnOnce() -> T) -> (Duration, T) {
    let start = Instant::now();
    let redacted = redact();
    (start.elapsed(), redacted)
}

const INPUT_SCALE: usize = 16;

fn assert_scales_linearly<T: ?Sized>(
    name: &str,
    small: &T,
    large: &T,
    mut sample: impl FnMut(&str, &T) -> Duration,
) {
    const MAX_ROUNDS: usize = 3;

    // A 16x input can take up to 64x as long before we flag it. Quadratic
    // work grows by about 256x. Alternate sizes and keep their minima.
    // If even the fastest large sample was delayed, retry with fresh
    // samples for both sizes so each round compares nearby measurements.
    for round in 1..=MAX_ROUNDS {
        let mut small_time = Duration::MAX;
        let mut large_time = Duration::MAX;
        for _ in 0..3 {
            small_time = small_time.min(sample(name, small));
            large_time = large_time.min(sample(name, large));
        }
        if large_time < small_time.saturating_mul(64) {
            return;
        }
        assert!(
            round < MAX_ROUNDS,
            "{name}: exceeded the 64x limit in all {MAX_ROUNDS} rounds. In the last round, \
                 the large input took {large_time:?} against {small_time:?} for the small input"
        );
    }
}

#[test]
fn free_text_redaction_is_linear_on_hostile_inputs() {
    let sample = |name: &str, input: &str| {
        // Exercise every free-text rule even if the keyword shortcut would skip them.
        let key = Credential::api_key("test-held-key");
        let (elapsed, redacted) = timed(|| Redactor::new(&key).log(input));
        assert_eq!(redacted, input, "{name} comes back unchanged");
        assert!(
            matches!(instance_text(input), Cow::Borrowed(_)),
            "{name} is borrowed"
        );
        elapsed
    };

    // Keep the URL count fixed so a rescan within each URL grows with its length.
    let spaced_urls = |url_len: usize| {
        let prefix = "https://h.invalid/";
        let url = format!("{prefix}{}", "a".repeat(url_len - prefix.len()));
        [url.as_str(); 16].join(" ")
    };
    let large_url_len = 4095;
    assert_scales_linearly(
        "A: 16 spaced 4 KiB URLs",
        spaced_urls(large_url_len / INPUT_SCALE).as_str(),
        spaced_urls(large_url_len).as_str(),
        sample,
    );

    let glued_url = format!("https://h.invalid/?q={}", "a".repeat(43));
    assert_scales_linearly(
        "B: 1,024 glued query URLs",
        glued_url.repeat(1024 / INPUT_SCALE).as_str(),
        glued_url.repeat(1024).as_str(),
        |name, input| {
            let key = Credential::api_key("test-held-key");
            let (elapsed, redacted) = timed(|| Redactor::new(&key).log(input));
            assert_eq!(redacted, "https://h.invalid/?q=********", "{name}");
            elapsed
        },
    );

    let url_before_words = |words| {
        format!(
            "https://h.invalid/{} {}",
            "a".repeat(200),
            "word ".repeat(words),
        )
    };
    assert_scales_linearly(
        "C: one URL before 64 KiB of words",
        url_before_words(13_107 / INPUT_SCALE).as_str(),
        url_before_words(13_107).as_str(),
        sample,
    );

    for (name, unit, count) in [
        ("D: 64 KiB of // authorities", "//a", 21_845),
        ("E: 64 KiB of percent-encoded keys", "%61%70%69=", 6_553),
        ("F: 64 KiB of single-quoted keys", "'tok':'", 9_362),
        ("G: 64 KiB of = separators", "a=", 32_768),
        ("H: 64 KiB of camelCase", "aBcDeF", 10_922),
        ("I: 64 KiB of colon-separated names", "aXy:", 16_384),
        ("I1: 64 KiB of encoded query pairs", "q=1%26a%3D", 6_553),
        ("I2: 64 KiB of encoded URLs", "u=https%3A%2F%2Fh%2F ", 3_120),
        (
            "I3: 64 KiB of @ paths without a colon",
            "https://h/@a ",
            5_041,
        ),
    ] {
        assert_scales_linearly(
            name,
            unit.repeat(count / INPUT_SCALE).as_str(),
            unit.repeat(count).as_str(),
            sample,
        );
    }
}

#[test]
fn free_text_redaction_is_linear_on_hostile_inputs_it_masks() {
    let sample = |name: &str, input: &str| {
        let (elapsed, redacted) = timed(|| instance_text(input));
        assert!(matches!(redacted, Cow::Owned(_)), "{name} is masked");
        elapsed
    };

    let slashes_before_one_at = |count| format!("{}@h", "//a:b".repeat(count));
    assert_scales_linearly(
        "K: 64 KiB of // before one @",
        slashes_before_one_at(13_107 / INPUT_SCALE).as_str(),
        slashes_before_one_at(13_107).as_str(),
        sample,
    );

    for (name, unit, count) in [
        (
            "L: 8,192 authorities with user information",
            "//u:p@h ",
            8_192,
        ),
        (
            "M: 64 KiB of Authorization headers",
            "Authorization: Basic ",
            3_120,
        ),
        ("N: 64 KiB of Cookie headers", "Cookie: a ", 6_553),
        (
            "O: 64 KiB of single-quoted sensitive keys",
            "'token':'",
            7_281,
        ),
        (
            "P: 64 KiB of double-quoted sensitive keys",
            "\"token\":\"",
            7_281,
        ),
        ("Q: 64 KiB of percent-encoded pairs", "api%5Fkey%3D", 5_461),
        ("R: 64 KiB of camelCase pairs", "accessToken=x ", 4_681),
        (
            "S: 64 KiB of nested encoded URLs",
            "?url=https%3A%2F%2Fh%2Fdl%3Fapikey%3Dtok_1 ",
            1_489,
        ),
        (
            "T: 64 KiB of encoded user information",
            "url=https%3A%2F%2Fu%3Atok_2%40h ",
            2_048,
        ),
        (
            "U: 64 KiB of one glued encoded token",
            "%3Ftoken%3Dt",
            5_461,
        ),
        (
            "V: 64 KiB of AWS signature headers",
            "Authorization: AWS4-HMAC-SHA256 ",
            1_985,
        ),
        (
            "W: 64 KiB of '-quoted keys before a \"",
            "'token'=a\"",
            6_553,
        ),
        ("X: 64 KiB of '-quoted keys before a '", "'token'=a'", 6_553),
        ("Y: 64 KiB of `-quoted keys before a `", "`token`=a`", 6_553),
        (
            "Z: 64 KiB of folded header lines",
            "Authorization: AWS4 x\n ",
            2_978,
        ),
    ] {
        assert_scales_linearly(
            name,
            unit.repeat(count / INPUT_SCALE).as_str(),
            unit.repeat(count).as_str(),
            sample,
        );
    }
}

#[test]
fn quoted_key_parity_scales_linearly() {
    // Counting quotes per key over the rest of the token would make these
    // grow with the square of their length.
    for (name, unit) in [
        ("'-quoted keys before a \"", "'token'=a\""),
        ("'-quoted keys before a '", "'token'=a'"),
        ("`-quoted keys before a `", "`token`=a`"),
    ] {
        assert_scales_linearly(
            name,
            unit.repeat(16_384 / INPUT_SCALE).as_str(),
            unit.repeat(16_384).as_str(),
            |_, input| {
                let (elapsed, redacted) = timed(|| instance_text(input));
                assert!(!redacted.is_empty());
                elapsed
            },
        );
    }
}

fn search_results(count: usize) -> Vec<[String; 5]> {
    (1..=count)
        .map(|release| {
            let download = format!(
                "http://sabnzbd:8080/1/download?apikey=k&link={}&file=Some.Show.S01E{release:02}",
                "A".repeat(600)
            );
            let trackers = (1..=15).fold(String::new(), |mut trackers, tracker| {
                write!(trackers, "&tr=http://tracker{tracker}.example:80/announce")
                    .expect("writing to a String cannot fail");
                trackers
            });
            [
                format!("Some.Show.S01E{release:02}.1080p.WEB-DL.x264-GROUP"),
                download.clone(),
                download,
                format!("https://tracker.example/details/{}", "A".repeat(600)),
                format!("magnet:?xt=urn:btih:{}&dn=x{trackers}", "f".repeat(40)),
            ]
        })
        .collect()
}

#[test]
fn search_sized_result_redacts_quickly() {
    let small = search_results(100 / INPUT_SCALE);
    let large = search_results(100);
    assert_scales_linearly("search results", &small, &large, |_, releases| {
        let count = releases.len();
        let (elapsed, fields) = timed(|| {
            releases
                .iter()
                .flatten()
                .map(|field| instance_text(field))
                .collect::<Vec<_>>()
        });
        let redacted = fields.join(" ");
        assert_eq!(redacted.matches("apikey=********").count(), 2 * count);
        assert!(!redacted.contains("apikey=k"));
        elapsed
    });
}

/// Instance-written text as returned to callers: case name, input and expected output.
const FREE_TEXT_CASES: &[(&str, &str, &str)] = &[
    (
        "redact_text_masks_a_pair_and_url_user_info",
        "rejected apikey=S and https://u:S@h",
        "rejected apikey=******** and https://********@h",
    ),
    (
        "url_query_value_after_a_sensitive_key_is_masked",
        "https://example.invalid/download?name=visible&ApiKey=sentinel-secret#fragment",
        "https://example.invalid/download?name=********&ApiKey=********#fragment",
    ),
    (
        "url_path_segments_after_a_sensitive_segment_are_masked",
        "https://example.invalid/Token/sentinel-secret/release?name=visible#fragment",
        "https://example.invalid/Token/********/********?name=********#fragment",
    ),
    (
        "query_name_containing_a_sensitive_key_keeps_its_spelling",
        "https://example.invalid/download?notapikey=visible#fragment",
        "https://example.invalid/download?notapikey=********#fragment",
    ),
    (
        "embedded_sensitive_query_url_preserves_delimited_diagnostic_prose",
        "request to \"https://example.invalid/check?name=visible&apiKey=sentinel-secret\" failed",
        "request to \"https://example.invalid/check?name=********&apiKey=********\" failed",
    ),
    (
        "embedded_sensitive_path_url_preserves_delimited_diagnostic_prose",
        "request to (https://example.invalid/token/sentinel-secret), failed",
        "request to (https://example.invalid/token/********), failed",
    ),
    (
        "ambiguous_matched_punctuation_stays_in_sensitive_url_token",
        "request to (https://example.invalid/token/sentinel-secret)continued failed",
        "request to (https://example.invalid/token/******** failed",
    ),
    (
        "mixed_http_url_redacts_legacy_sensitive_prefix_and_suffix",
        "ftp://legacy.invalid/token/legacy-prefix-secret/before https://example.invalid/check?apiKey=http-query-secret after ftp://legacy.invalid/token/legacy-suffix-secret",
        "ftp://legacy.invalid/token/********/******** https://example.invalid/check?apiKey=******** after ftp://legacy.invalid/token/********",
    ),
    (
        "multiple_case_insensitive_http_urls_redact_legacy_interstitial_content",
        "HTTPS://one.invalid/check?ApiKey=first-http-secret then ftp://legacy.invalid/token/legacy-middle-secret/middle HtTp://two.invalid/Token/second-http-secret",
        "HTTPS://one.invalid/check?ApiKey=******** then ftp://legacy.invalid/token/********/******** HtTp://two.invalid/Token/********",
    ),
    (
        "adjacent_quoted_mixed_case_query_urls_are_redacted_independently",
        "\"https://one.invalid?name=visible\",\"HtTpS://two.invalid/check?apiKey=adjacent-query-secret\" failed",
        "\"https://one.invalid?name=********\",\"HtTpS://two.invalid/check?apiKey=********\" failed",
    ),
    (
        "adjacent_matched_delimiter_path_urls_are_redacted_independently",
        "(https://one.invalid?name=visible);[HTTPS://two.invalid/token/adjacent-path-secret], failed",
        "(https://one.invalid?name=********);[HTTPS://two.invalid/token/********], failed",
    ),
    (
        "unquoted_url_glued_to_query_value_is_masked_with_it",
        "https://one.invalid/path?name=visible,https://two.invalid/check?apiKey=adjacent-query-secret failed",
        "https://one.invalid/path?name=******** failed",
    ),
    (
        "unquoted_path_url_glued_to_query_value_is_masked_with_it",
        "https://one.invalid/path?name=visible;HTTPS://two.invalid/token/adjacent-path-secret failed",
        "https://one.invalid/path?name=******** failed",
    ),
    (
        "nested_scheme_inside_sensitive_query_value_is_masked_as_one_value",
        "https://one.invalid?apiKey=prefixhttps://two.invalid?name=visible failed",
        "https://one.invalid?apiKey=******** failed",
    ),
    (
        "nested_scheme_inside_sensitive_path_value_masks_the_remaining_url",
        "https://one.invalid/token/prefixhttps://two.invalid?name=visible failed",
        "https://one.invalid/token/******** failed",
    ),
    (
        "unmatched_single_quote_stays_inside_a_sensitive_query_value",
        "request to https://example.invalid/check?apiKey=sentinel-secret'continued failed",
        "request to https://example.invalid/check?apiKey=******** failed",
    ),
    (
        "unmatched_double_quote_stays_inside_a_sensitive_query_value",
        "request to https://example.invalid/check?apiKey=sentinel-secret\"continued failed",
        "request to https://example.invalid/check?apiKey=******** failed",
    ),
    (
        "unmatched_backtick_stays_inside_a_sensitive_query_value",
        "request to https://example.invalid/check?apiKey=sentinel-secret`continued failed",
        "request to https://example.invalid/check?apiKey=******** failed",
    ),
    (
        "unmatched_less_than_sign_stays_inside_a_sensitive_query_value",
        "request to https://example.invalid/check?apiKey=sentinel-secret<continued failed",
        "request to https://example.invalid/check?apiKey=******** failed",
    ),
    (
        "unmatched_greater_than_sign_stays_inside_a_sensitive_query_value",
        "request to https://example.invalid/check?apiKey=sentinel-secret>continued failed",
        "request to https://example.invalid/check?apiKey=******** failed",
    ),
    (
        "unmatched_single_quote_stays_inside_a_sensitive_path_segment",
        "request to https://example.invalid/token/sentinel-secret'continued failed",
        "request to https://example.invalid/token/******** failed",
    ),
    (
        "unmatched_double_quote_stays_inside_a_sensitive_path_segment",
        "request to https://example.invalid/token/sentinel-secret\"continued failed",
        "request to https://example.invalid/token/******** failed",
    ),
    (
        "unmatched_backtick_stays_inside_a_sensitive_path_segment",
        "request to https://example.invalid/token/sentinel-secret`continued failed",
        "request to https://example.invalid/token/******** failed",
    ),
    (
        "unmatched_less_than_sign_stays_inside_a_sensitive_path_segment",
        "request to https://example.invalid/token/sentinel-secret<continued failed",
        "request to https://example.invalid/token/******** failed",
    ),
    (
        "unmatched_greater_than_sign_stays_inside_a_sensitive_path_segment",
        "request to https://example.invalid/token/sentinel-secret>continued failed",
        "request to https://example.invalid/token/******** failed",
    ),
    (
        "sensitive_key_after_a_question_mark_in_the_fragment_is_masked",
        "https://example.invalid/path#next?token=visible",
        "https://example.invalid/path#next?token=********",
    ),
    (
        "scheme_less_query_value_is_masked_without_dropping_the_rest_of_the_text",
        "[GET] /api/v1/system/status?apikey=(removed): 200.OK (3 ms)\nsecond line\nthird line",
        "[GET] /api/v1/system/status?apikey=******** 200.OK (3 ms)\nsecond line\nthird line",
    ),
    (
        "scheme_less_query_value_is_masked_and_the_prose_after_it_kept",
        "GET /api?apikey=SECRET1 returned 401 Unauthorized",
        "GET /api?apikey=******** returned 401 Unauthorized",
    ),
    (
        "scheme_less_query_value_is_masked_after_a_question_mark_on_an_earlier_line",
        "see ?x=1\nGET /api/v1/item?apikey=SECRET3&t=1",
        "see ?x=1\nGET /api/v1/item?apikey=********&t=1",
    ),
    (
        "scheme_less_query_value_is_masked_after_a_hash_on_an_earlier_line",
        "issue #12\nGET /api?apikey=SECRET4",
        "issue #12\nGET /api?apikey=********",
    ),
    (
        "scheme_less_query_value_is_masked_after_a_question_mark_on_the_same_line",
        "see ?x=1 then /api?apikey=SECRET5",
        "see ?x=1 then /api?apikey=********",
    ),
    (
        "scheme_less_path_segment_is_masked_after_an_earlier_question_mark",
        "what? GET /api/token/SECRET6",
        "what? GET /api/token/********",
    ),
    (
        "scheme_less_path_segment_is_masked_after_an_earlier_hash",
        "issue #12 GET /api/token/SECRET7",
        "issue #12 GET /api/token/********",
    ),
    (
        "scheme_less_path_segment_is_masked_and_the_prose_after_it_kept",
        "GET /api/token/SECRET8 failed for item Foo",
        "GET /api/token/******** failed for item Foo",
    ),
    (
        "scheme_less_query_value_before_an_http_url_is_masked_after_an_earlier_question_mark",
        "see ?x=1 /api?apikey=SECRET9 then https://example.invalid/ok",
        "see ?x=1 /api?apikey=******** then https://example.invalid/ok",
    ),
    (
        "http_url_query_value_is_masked_and_the_prose_after_it_kept",
        "GET https://h.invalid/api?apikey=SECRET10 returned 401",
        "GET https://h.invalid/api?apikey=******** returned 401",
    ),
    (
        "scheme_less_token_redaction_keeps_every_whitespace_character",
        " \tGET /api?apikey=SECRET1\r\n  /api/token/SECRET2\rnext\t\tline\n",
        " \tGET /api?apikey=********\r\n  /api/token/********\rnext\t\tline\n",
    ),
    (
        "sensitive_pair_after_whitespace_in_a_query_is_masked",
        "GET /api?q=a b&apikey=SECRETB1",
        "GET /api?q=a b&apikey=********",
    ),
    (
        "sensitive_pair_on_the_line_after_its_query_is_masked",
        "?x=1\n&apikey=SECRETB2",
        "?x=1\n&apikey=********",
    ),
    (
        "sensitive_pair_in_a_token_without_a_question_mark_is_masked",
        "see ?x=1 then GET /api&apikey=SECRETB3",
        "see ?x=1 then GET /api&apikey=********",
    ),
    (
        "sensitive_pair_before_a_later_question_mark_in_the_token_is_masked",
        "see ?a b&apikey=SECRETB4?y=1",
        "see ?a b&apikey=********",
    ),
    (
        "sensitive_pair_split_from_its_query_before_an_http_url_is_masked",
        "GET /api?q=a b&apikey=SECRETB5 then https://example.invalid/ok",
        "GET /api?q=a b&apikey=******** then https://example.invalid/ok",
    ),
    (
        "sensitive_pair_after_an_unencoded_space_in_a_search_query_is_masked",
        "GET /api/v1/search?query=hello world&apikey=SECRETB6&t=1",
        "GET /api/v1/search?query=hello world&apikey=********&t=1",
    ),
    (
        "sensitive_password_pair_split_from_its_query_is_masked",
        "?q=x y&password=SECRETB8",
        "?q=x y&password=********",
    ),
    (
        "question_mark_inside_a_split_off_sensitive_value_is_masked_with_it",
        "?q=a b&apikey=AB?SECRET",
        "?q=a b&apikey=********",
    ),
    (
        "question_mark_inside_a_split_off_password_is_masked_up_to_the_next_pair",
        "?q=a b&password=pa?SECRETss&t=1",
        "?q=a b&password=********&t=1",
    ),
    (
        "question_mark_inside_a_split_off_search_query_api_key_is_masked_with_it",
        "GET /api/v1/search?query=hello world&apikey=abc?SECRET",
        "GET /api/v1/search?query=hello world&apikey=********",
    ),
    (
        "split_off_sensitive_value_starting_with_a_question_mark_is_masked",
        "? &token=?SECRET",
        "? &token=********",
    ),
    (
        "sensitive_pairs_on_both_sides_of_a_hash_are_masked_and_the_fragment_kept",
        "a&apikey=S#frag&token=T",
        "a&apikey=********#frag&token=********",
    ),
    (
        "sensitive_pair_in_prose_is_masked_as_an_accepted_over_mask",
        "Q&A&token=notasecret",
        "Q&A&token=********",
    ),
    (
        "sensitive_pair_starting_a_token_is_masked",
        "apikey=SECRET&t=1",
        "apikey=********&t=1",
    ),
    (
        "both_sensitive_path_segments_after_other_free_text_are_masked",
        "GET token/apikey/SECRETA1",
        "GET token/********/********",
    ),
    (
        "both_sensitive_path_segments_in_a_path_are_masked",
        "/api/token/apikey/SECRETA2",
        "/api/token/********/********",
    ),
    (
        "sensitive_path_segment_ending_a_sensitive_pair_masks_the_next_pair_value",
        "a&apikey=k/token/&x=SECRETA3",
        "a&apikey=********&x=********",
    ),
    (
        "sensitive_path_segment_ending_a_leading_pair_masks_the_next_pair_with_it",
        "apikey=k/token/&SECRET=1",
        "apikey=********",
    ),
    (
        "sensitive_path_segment_ending_a_sensitive_value_masks_the_piece_after_it",
        "&token=/password/&SECRETA4",
        "&token=********",
    ),
    (
        "sensitive_path_segment_after_a_value_prefix_masks_the_piece_after_it",
        "a&token=x/apikey/&SECRETA5",
        "a&token=********",
    ),
    (
        "sensitive_pair_starting_the_free_text_is_masked",
        "apikey=SECRETB1&t=1",
        "apikey=********&t=1",
    ),
    (
        "sensitive_pair_after_free_text_ending_in_a_question_mark_is_masked",
        "what? apikey=SECRETB2",
        "what? apikey=********",
    ),
    (
        "sensitive_pair_inside_free_text_is_masked_and_the_rest_kept",
        "failed with apikey=SECRETB3 for item Foo",
        "failed with apikey=******** for item Foo",
    ),
    (
        "sensitive_key_spaced_from_its_equals_sign_is_masked",
        "apikey =SECRETB4",
        "apikey =********",
    ),
    (
        "sensitive_key_spaced_on_both_sides_of_its_equals_sign_is_masked",
        "apikey = SECRET",
        "apikey = ********",
    ),
    (
        "sensitive_header_name_spaced_on_both_sides_of_its_equals_sign_is_masked",
        "X-Api-Key = SECRET",
        "X-Api-Key = ********",
    ),
    (
        "sensitive_pair_after_an_html_escaped_ampersand_is_masked",
        "/api?x=1&amp;apikey=SECRETB5",
        "/api?x=1&amp;apikey=********",
    ),
    (
        "semicolon_inside_a_pair_value_after_an_html_escaped_ampersand_is_masked_with_it",
        "/api?x=1&amp;apikey=a;SECRET",
        "/api?x=1&amp;apikey=********",
    ),
    (
        "sensitive_pair_between_semicolons_is_masked_up_to_the_next_semicolon",
        "/api;apikey=SECRETB6;x=1",
        "/api;apikey=********;x=1",
    ),
    (
        "sensitive_pair_after_a_semicolon_in_a_query_is_masked",
        "/api?x=1;apikey=SECRETB7",
        "/api?x=1;apikey=********",
    ),
    (
        "sensitive_pair_introduced_by_a_semicolon_ends_at_the_next_semicolon",
        "/api;apikey=S;x=1",
        "/api;apikey=********;x=1",
    ),
    (
        "sensitive_pair_introduced_by_a_semicolon_after_a_query_runs_to_the_token_end",
        "/api?x=1;apikey=S",
        "/api?x=1;apikey=********",
    ),
    (
        "semicolon_inside_a_query_pair_value_is_masked_with_it",
        "?password=abc;def",
        "?password=********",
    ),
    (
        "semicolon_inside_a_leading_pair_value_is_masked_up_to_the_next_pair",
        "apikey=a;b&t=1",
        "apikey=********&t=1",
    ),
    (
        "semicolon_starting_a_query_pair_value_is_masked_with_it",
        "token?token=;:SECRET",
        "token?token=********",
    ),
    (
        "header_value_after_a_sensitive_header_name_is_masked",
        "X-Api-Key: SECRETC1",
        "X-Api-Key: ********",
    ),
    (
        "value_after_a_sensitive_key_and_colon_is_masked",
        "apikey: SECRETC2",
        "apikey: ********",
    ),
    (
        "authorization_credential_is_masked_and_its_scheme_kept",
        "Authorization: Bearer SECRETC3",
        "Authorization: Bearer ********",
    ),
    (
        "authorization_header_and_scheme_match_in_any_case",
        "authorization: bearer SECRET",
        "authorization: bearer ********",
    ),
    (
        "authorization_credential_after_basic_is_masked_and_the_scheme_kept",
        "Authorization: Basic SECRET",
        "Authorization: Basic ********",
    ),
    (
        "authorization_credential_after_digest_is_masked_and_the_scheme_kept",
        "Authorization: Digest SECRET",
        "Authorization: Digest ********",
    ),
    (
        "authorization_credential_after_token_is_masked_and_the_scheme_kept",
        "Authorization: token SECRET",
        "Authorization: token ********",
    ),
    (
        "authorization_value_without_a_scheme_is_masked",
        "Authorization: SECRET",
        "Authorization: ********",
    ),
    (
        "sensitive_header_name_pair_inside_free_text_is_masked",
        "header X-Api-Key=SECRETC4 rejected",
        "header X-Api-Key=******** rejected",
    ),
    (
        "sensitive_key_and_colon_in_one_token_is_masked",
        "apikey:SECRET",
        "apikey:********",
    ),
    (
        "sensitive_header_name_and_colon_in_one_token_is_masked_up_to_the_next_pair",
        "X-Api-Key:SECRET&t=1",
        "X-Api-Key:********&t=1",
    ),
    (
        "colon_after_a_sensitive_key_in_a_query_is_not_a_separator",
        "/api?apikey:x",
        "/api?apikey:x",
    ),
    (
        "compact_embedded_json_sensitive_value_is_masked",
        r#"{"apikey":"SECRETD1"}"#,
        r#"{"apikey":"********"}"#,
    ),
    (
        "spaced_embedded_json_sensitive_value_is_masked_and_the_rest_kept",
        r#"response body {"apiKey": "SECRETD2", "ok": false}"#,
        r#"response body {"apiKey": "********", "ok": false}"#,
    ),
    (
        "embedded_json_sensitive_value_with_an_escaped_quote_is_masked_whole",
        r#"{"apikey": "a\"SECRET", "ok": false}"#,
        r#"{"apikey": "********", "ok": false}"#,
    ),
    (
        "embedded_json_sensitive_value_ending_in_an_escaped_backslash_is_masked",
        r#"{"apikey": "S\\"}"#,
        r#"{"apikey": "********"}"#,
    ),
    (
        "embedded_json_escaped_backslash_before_a_quote_ends_the_masked_value",
        r#"{"apikey": "a\\"}, "ok": "S"}"#,
        r#"{"apikey": "********"}, "ok": "S"}"#,
    ),
    (
        "embedded_json_escaped_quote_inside_a_sensitive_value_is_masked_with_it",
        r#"{"apikey": "a\"b"}"#,
        r#"{"apikey": "********"}"#,
    ),
    (
        "embedded_json_quote_after_three_backslashes_is_masked_with_the_value",
        r#"{"apikey": "a\\\"SECRET"}"#,
        r#"{"apikey": "********"}"#,
    ),
    (
        "embedded_json_sensitive_key_matches_in_any_case",
        r#"response {"Token": "SECRET"} rejected"#,
        r#"response {"Token": "********"} rejected"#,
    ),
    (
        "unterminated_embedded_json_sensitive_value_is_masked",
        r#"{"apikey": "SECRET"#,
        r#"{"apikey": "********"#,
    ),
    (
        "non_string_embedded_json_sensitive_value_is_masked",
        r#"{"apikey": 12345}"#,
        r#"{"apikey": ********}"#,
    ),
    (
        "sensitive_pair_after_a_second_question_mark_in_a_token_is_masked",
        "/a?x=1,/b?apikey=SECRETE1",
        "/a?x=1,/b?apikey=********",
    ),
    (
        "sensitive_pair_in_a_nested_redirect_query_is_masked",
        "/x?redirect=/x?apikey=SECRETE2",
        "/x?redirect=/x?apikey=********",
    ),
    (
        "sensitive_pair_after_a_hash_in_a_token_is_masked",
        "see#/api?apikey=SECRETE3",
        "see#/api?apikey=********",
    ),
    (
        "sensitive_path_segment_after_a_question_mark_is_masked",
        "x?/api/token/SECRETE4",
        "x?/api/token/********",
    ),
    (
        "harmless_value_after_a_sensitive_key_and_equals_sign_is_masked",
        "token=abc processed 3 items",
        "token=******** processed 3 items",
    ),
    (
        "harmless_word_after_a_sensitive_key_and_colon_is_masked",
        "password: reset sent",
        "password: ******** sent",
    ),
    (
        "whitespace_around_a_masked_value_after_a_sensitive_key_is_kept",
        "apikey:\t SECRET\nnext line",
        "apikey:\t ********\nnext line",
    ),
    (
        "sensitive_key_without_a_separator_is_unchanged",
        "token expired",
        "token expired",
    ),
    (
        "colon_after_a_harmless_key_is_unchanged",
        "Item key: value pairs are fine",
        "Item key: value pairs are fine",
    ),
    (
        "free_text_with_an_ampersand_and_a_bare_sensitive_key_is_unchanged",
        "Q&A session, password reset sent",
        "Q&A session, password reset sent",
    ),
    (
        "path_split_by_a_newline_is_unchanged",
        "/api/token/\nS",
        "/api/token/\nS",
    ),
    (
        "empty_sensitive_query_value_before_whitespace_masks_the_next_token",
        "?apikey= S",
        "?apikey=******** ********",
    ),
    (
        "http_url_sensitive_pair_after_whitespace_in_its_query_is_masked",
        "https://h.invalid/api?q=a b&apikey=S",
        "https://h.invalid/api?q=******** b&apikey=********",
    ),
    (
        "scheme_less_query_value_before_a_status_code_is_masked",
        "GET /api?apikey=S returned 401",
        "GET /api?apikey=******** returned 401",
    ),
    (
        "http_url_standing_alone_in_free_text_keeps_its_query_masking",
        "see https://h.invalid/api?apikey=SECRET now",
        "see https://h.invalid/api?apikey=******** now",
    ),
    (
        "http_url_value_glued_to_a_sensitive_key_is_masked",
        "token=https://h/SECRET",
        "token=********",
    ),
    (
        "http_url_value_glued_to_a_sensitive_key_after_a_newline_is_masked",
        "x\ntoken=https://h/SECRET",
        "x\ntoken=********",
    ),
    (
        "http_url_value_glued_to_a_sensitive_key_after_a_tab_is_masked",
        "x\ttoken=https://h/SECRET",
        "x\ttoken=********",
    ),
    (
        "http_url_value_glued_to_a_sensitive_key_is_masked_up_to_the_next_pair",
        "apikey=https://h.invalid/SECRET&t=1",
        "apikey=********&t=1",
    ),
    (
        "http_url_value_glued_to_a_sensitive_header_name_is_masked",
        "X-Api-Key=https://h/SECRET",
        "X-Api-Key=********",
    ),
    (
        "http_url_value_glued_to_a_sensitive_key_inside_free_text_is_masked",
        "failed with password=http://h/SECRET for item",
        "failed with password=******** for item",
    ),
    (
        "http_url_value_of_a_semicolon_pair_is_masked_up_to_the_next_semicolon",
        "/api;apikey=https://h/SECRET;x=1",
        "/api;apikey=********;x=1",
    ),
    (
        "http_url_value_glued_to_a_sensitive_key_and_colon_is_masked",
        "apikey:https://h/SECRET",
        "apikey:********",
    ),
    (
        "http_url_glued_after_a_sensitive_path_segment_is_masked",
        "/api/token/https://h/SECRET",
        "/api/token/********",
    ),
    (
        "url_user_info_is_masked_whole",
        "https://user:sentinel-secret@example.invalid/path",
        "https://********@example.invalid/path",
    ),
    (
        "url_user_info_bare_token_is_masked",
        "https://sentinel-secret@example.invalid",
        "https://********@example.invalid",
    ),
    (
        "url_user_info_is_masked_for_uppercase_scheme",
        "HTTPS://u:sentinel-secret@example.invalid",
        "HTTPS://********@example.invalid",
    ),
    (
        "url_user_info_is_masked_inside_diagnostic_prose",
        "request to https://user:sentinel-secret@example.invalid/check failed",
        "request to https://********@example.invalid/check failed",
    ),
    (
        "url_user_info_and_sensitive_query_are_both_masked",
        "https://user:sentinel-secret@example.invalid/check?name=visible&apikey=query-secret",
        "https://********@example.invalid/check?name=********&apikey=********",
    ),
    (
        "at_sign_in_path_stays_visible_and_query_value_is_masked",
        "https://example.invalid/@name?x=a@b",
        "https://example.invalid/@name?x=********",
    ),
    (
        "url_user_info_ends_at_the_last_at_sign_of_the_authority",
        "https://u:p@ss@example.invalid",
        "https://********@example.invalid",
    ),
    (
        "compound_key_with_an_underscore_header_prefix_is_masked",
        "x_api_key=SECRET",
        "x_api_key=********",
    ),
    (
        "upper_case_compound_key_and_colon_in_one_token_is_masked",
        "X_API_KEY:SECRET",
        "X_API_KEY:********",
    ),
    (
        "header_name_ending_in_a_sensitive_key_is_masked",
        "X-Auth-Token: SECRET",
        "X-Auth-Token: ********",
    ),
    (
        "compound_key_ending_in_token_is_masked",
        "access_token=SECRET",
        "access_token=********",
    ),
    (
        "compound_key_ending_in_token_and_a_colon_is_masked",
        "refresh_token: SECRET",
        "refresh_token: ********",
    ),
    (
        "compound_key_ending_in_secret_is_masked",
        "client_secret=SECRET",
        "client_secret=********",
    ),
    (
        "header_name_api_key_is_masked",
        "X-Api-Key=SECRET",
        "X-Api-Key=********",
    ),
    (
        "header_name_ending_in_token_is_masked",
        "X-Auth-Token=SECRET",
        "X-Auth-Token=********",
    ),
    (
        "refresh_token_pair_is_masked",
        "refresh_token=SECRET",
        "refresh_token=********",
    ),
    (
        "proxy_password_pair_is_masked",
        "proxy_password=SECRET",
        "proxy_password=********",
    ),
    (
        "hyphenated_compound_api_key_is_masked",
        "my-apikey=SECRET",
        "my-apikey=********",
    ),
    (
        "compound_key_ending_in_a_sensitive_key_is_masked_as_an_accepted_over_mask",
        "next_page_token=2",
        "next_page_token=********",
    ),
    (
        "sensitive_key_glued_to_a_word_is_unchanged",
        "mytoken=x",
        "mytoken=x",
    ),
    (
        "sensitive_key_glued_to_another_key_is_unchanged",
        "authtoken=x",
        "authtoken=x",
    ),
    (
        "authorization_scheme_glued_to_its_colon_is_kept_and_the_credential_masked",
        "Authorization:Bearer SECRET",
        "Authorization:Bearer ********",
    ),
    (
        "authorization_colon_spaced_on_both_sides_masks_the_credential",
        "Authorization : Bearer SECRET",
        "Authorization : Bearer ********",
    ),
    (
        "authorization_colon_glued_to_the_scheme_after_a_space_masks_the_credential",
        "Authorization :Bearer SECRET",
        "Authorization :Bearer ********",
    ),
    (
        "authorization_colon_between_tabs_masks_the_credential",
        "Authorization\t:\t Bearer SECRET",
        "Authorization\t:\t Bearer ********",
    ),
    (
        "authorization_ntlm_scheme_is_kept_and_the_credential_masked",
        "Authorization: NTLM SECRET",
        "Authorization: NTLM ********",
    ),
    (
        "authorization_negotiate_scheme_is_kept_and_the_credential_masked",
        "Authorization: Negotiate SECRET",
        "Authorization: Negotiate ********",
    ),
    (
        "authorization_word_that_is_not_only_letters_is_masked_to_the_end_of_the_line",
        "Authorization: Bearer: SECRET",
        "Authorization: ********",
    ),
    (
        "proxy_authorization_scheme_is_kept_and_the_credential_masked",
        "Proxy-Authorization: Basic SECRET",
        "Proxy-Authorization: Basic ********",
    ),
    (
        "embedded_json_authorization_value_is_masked_whole",
        r#"{"Authorization": "Bearer SECRET"}"#,
        r#"{"Authorization": "********"}"#,
    ),
    (
        "authorization_letters_only_credential_before_more_text_is_read_as_a_scheme",
        "Authorization: abcdef rejected",
        "Authorization: abcdef ********",
    ),
    (
        "authorization_word_with_the_token_after_it_on_the_next_line_masks_both",
        "Authorization: Bearer\nSECRET",
        "Authorization: ********\n********",
    ),
    (
        "authorization_word_folded_past_a_carriage_return_is_masked_with_its_continuation",
        "Authorization: Bearer\r SECRET9",
        "Authorization: ********",
    ),
    (
        "authorization_credential_before_a_vertical_tab_masks_both",
        "Authorization: SECRET\u{0b}more",
        "Authorization: ********\u{0b}********",
    ),
    (
        "authorization_credential_before_a_form_feed_masks_both",
        "Authorization: SECRET\u{0c}more",
        "Authorization: ********\u{0c}********",
    ),
    (
        "authorization_credential_before_a_next_line_masks_both",
        "Authorization: SECRET\u{85}more",
        "Authorization: ********\u{85}********",
    ),
    (
        "authorization_credential_before_a_line_separator_masks_both",
        "Authorization: SECRET\u{2028}more",
        "Authorization: ********\u{2028}********",
    ),
    (
        "authorization_credential_before_a_paragraph_separator_masks_both",
        "Authorization: SECRET\u{2029}more",
        "Authorization: ********\u{2029}********",
    ),
    (
        "proxy_authorization_credential_before_a_line_separator_masks_both",
        "Proxy-Authorization: SECRET\u{2028}more",
        "Proxy-Authorization: ********\u{2028}********",
    ),
    (
        "authorization_credential_masks_the_first_token_of_the_next_line_too",
        "Authorization: SECRET\nnext line",
        "Authorization: ********\n******** line",
    ),
    (
        "authorization_credential_glued_to_its_colon_is_masked",
        "Authorization:SECRET",
        "Authorization:********",
    ),
    (
        "proxy_authorization_credential_glued_to_its_colon_is_masked",
        "Proxy-Authorization:SECRET",
        "Proxy-Authorization:********",
    ),
    (
        "authorization_after_an_opening_parenthesis_masks_the_credential",
        "(Authorization: Bearer SECRET)",
        "(Authorization: Bearer ********)",
    ),
    (
        "sensitive_key_after_an_opening_parenthesis_keeps_the_closing_one",
        "(apikey: SECRET)",
        "(apikey: ********)",
    ),
    (
        "sensitive_pair_after_an_opening_parenthesis_keeps_the_closing_one",
        "foo(apikey=S)",
        "foo(apikey=********)",
    ),
    (
        "sensitive_pair_after_a_comma_is_masked",
        "foo,apikey=SECRET",
        "foo,apikey=********",
    ),
    (
        "sensitive_pair_after_a_hash_glued_to_a_word_is_masked",
        "x#token=SECRET",
        "x#token=********",
    ),
    (
        "sensitive_pair_after_non_ascii_text_is_masked",
        "日本apikey=SECRET",
        "日本apikey=********",
    ),
    (
        "sensitive_pair_after_a_double_quote_is_masked",
        "x\"apikey=SECRET",
        "x\"apikey=********",
    ),
    (
        "sensitive_pair_after_a_single_quote_is_masked",
        "x'apikey=SECRET",
        "x'apikey=********",
    ),
    (
        "sensitive_pair_after_a_dot_is_masked",
        "x.apikey=SECRET",
        "x.apikey=********",
    ),
    (
        "sensitive_pair_after_a_slash_is_masked",
        "x/apikey=SECRET",
        "x/apikey=********",
    ),
    (
        "sensitive_pair_after_an_opening_bracket_is_masked",
        "x[apikey=SECRET",
        "x[apikey=********",
    ),
    (
        "sensitive_pair_after_a_comma_runs_past_a_semicolon_to_the_next_pair",
        "foo,apikey=a;b&t=1",
        "foo,apikey=********&t=1",
    ),
    (
        "colon_equals_spaced_from_a_sensitive_key_masks_the_next_token",
        "apikey := SECRET",
        "apikey := ********",
    ),
    (
        "colon_equals_after_a_sensitive_key_in_one_token_masks_the_value",
        "apikey:=S",
        "apikey:=********",
    ),
    (
        "empty_path_segments_after_a_sensitive_segment_are_skipped",
        "/api/token//SECRET",
        "/api/token//********",
    ),
    (
        "percent_encoded_equals_sign_after_a_sensitive_key_is_a_separator",
        "apikey%3DSECRET",
        "apikey%3D********",
    ),
    (
        "lower_case_percent_encoded_colon_after_a_sensitive_key_is_a_separator",
        "token%3aS",
        "token%3a********",
    ),
    (
        "json_escaped_inside_free_text_masks_the_sensitive_value",
        r#"{\"apikey\":\"SECRET\"}"#,
        r#"{\"apikey\":\"********\"}"#,
    ),
    (
        "json_escaped_inside_free_text_ends_the_masked_value_at_the_next_escaped_quote",
        r#"{\"apikey\": \"S\", \"ok\": \"visible\"}"#,
        r#"{\"apikey\": \"********\", \"ok\": \"visible\"}"#,
    ),
    (
        "embedded_json_header_name_ending_in_a_sensitive_key_is_masked",
        r#"{"X-Api-Key": "SECRET"}"#,
        r#"{"X-Api-Key": "********"}"#,
    ),
    (
        "compound_path_segment_ending_in_token_masks_the_next_segment",
        "/api/access_token/SECRET",
        "/api/access_token/********",
    ),
    (
        "header_name_path_segment_masks_the_next_segment_of_an_http_url",
        "https://h/api/x-api-key/SECRET",
        "https://h/api/x-api-key/********",
    ),
    (
        "compound_path_segment_ending_in_secret_masks_the_next_segment",
        "/api/client_secret/SECRET",
        "/api/client_secret/********",
    ),
    (
        "colon_equals_ending_a_sensitive_key_token_masks_the_next_token",
        "apikey:= SECRET",
        "apikey:= ********",
    ),
    (
        "percent_encoded_colon_ending_a_sensitive_key_token_masks_the_next_token",
        "apikey%3A SECRET",
        "apikey%3A ********",
    ),
    (
        "colon_after_a_key_starting_after_a_parenthesis_is_a_separator",
        "(apikey:SECRET)",
        "(apikey:********)",
    ),
    (
        "colon_after_a_key_starting_after_a_comma_is_a_separator",
        ",token:SECRET",
        ",token:********",
    ),
    (
        "lower_case_percent_encoded_equals_sign_after_a_sensitive_key_is_a_separator",
        "apikey%3dSECRET",
        "apikey%3d********",
    ),
    (
        "upper_case_percent_encoded_colon_after_a_sensitive_key_is_a_separator",
        "apikey%3ASECRET",
        "apikey%3A********",
    ),
    (
        "lower_case_percent_encoded_colon_ending_a_sensitive_key_token_masks_the_next_token",
        "apikey%3a SECRET",
        "apikey%3a ********",
    ),
    (
        "closing_parenthesis_without_an_opener_is_part_of_the_value",
        "apikey=SEC)",
        "apikey=********",
    ),
    (
        "url_host_that_is_a_sensitive_key_masks_the_port_and_path",
        "https://token:443/x",
        "https://token:********",
    ),
    (
        "prefilter_passes_a_secret_key_split_by_a_hyphen",
        "sec-ret=S",
        "sec-ret=********",
    ),
    (
        "prefilter_passes_a_token_key_split_by_an_underscore",
        "to_ken=S",
        "to_ken=********",
    ),
    (
        "prefilter_passes_a_token_key_split_by_hyphens_before_a_colon",
        "t-o-k-e-n: S",
        "t-o-k-e-n: ********",
    ),
    (
        "prefilter_passes_url_user_info",
        "https://u:p@h",
        "https://********@h",
    ),
    (
        "folded_authorization_header_is_masked_onto_its_continuation_lines",
        "Authorization: AWS4-HMAC-SHA256 Credential=AKIA/x,\n Signature=tok_10\nnext: line",
        "Authorization: ********\nnext: line",
    ),
    (
        "folded_authorization_header_with_a_tab_and_crlf_is_masked",
        "Authorization: Basic abc\r\n\tdef\r\nHost: h",
        "Authorization: Basic ********\r\nHost: h",
    ),
    (
        "unfolded_next_line_after_an_authorization_header_stays_readable",
        "Authorization: Basic abc\nHost: h",
        "Authorization: Basic ********\nHost: h",
    ),
    (
        "folded_cookie_header_is_masked_onto_its_continuation_line",
        "Cookie: a=S1;\n b=S2\nHost: h",
        "Cookie: ********\nHost: h",
    ),
    (
        "nested_encoded_url_query_value_is_masked",
        "https://r.example/go?url=https%3A%2F%2Fh%2Fdl%3Fapikey%3Dtok_1",
        "https://r.example/go?url=********",
    ),
    (
        "encoded_relative_redirect_query_value_is_masked",
        "next=%2Fx%3Ftoken%3Dtok_3",
        "next=%2Fx%3Ftoken%3D********",
    ),
    (
        "encoded_ampersand_pair_is_masked",
        "q=1%26apikey%3Dtok_25",
        "q=1%26apikey%3D********",
    ),
    (
        "encoded_url_user_info_is_masked",
        "url=https%3A%2F%2Fu%3Atok_2%40h",
        "url=https%3A%2F%2F********%40h",
    ),
    (
        "encoded_bearer_credential_in_an_encoded_query_is_masked",
        "next=%2Fcb%3Fauthorization%3DBearer%2520tok_9",
        "next=%2Fcb%3Fauthorization%3D********",
    ),
    (
        "hex_digits_of_an_escape_never_join_the_next_key",
        "x%3Fapikey=tok_5",
        "x%3Fapikey=********",
    ),
    (
        "quoted_value_followed_by_more_text_is_masked_whole",
        "token='abc'def",
        "token=********",
    ),
    (
        "quoted_value_before_closers_keeps_its_quotes",
        "\"token\"=\"abc\";",
        "\"token\"=\"********\";",
    ),
    (
        "trailing_separators_stay_inside_an_unquoted_value",
        "token: abc,; next",
        "token: ******** next",
    ),
    (
        "query_authorization_with_a_spaced_bearer_token_is_masked",
        "https://h/x?authorization=Bearer tok_7 done",
        "https://h/x?authorization=******** ******** done",
    ),
    (
        "query_authorization_with_another_spaced_scheme_masks_the_line",
        "GET /x?a=1&authorization=Basic dXNlcg== trailing\nnext",
        "GET /x?a=1&authorization=******** ********\nnext",
    ),
    (
        "aws_signature_scheme_masks_the_whole_line",
        "Authorization: AWS4-HMAC-SHA256 Credential=AKIA/x, SignedHeaders=host, Signature=tok_4",
        "Authorization: ********",
    ),
    (
        "bare_authorization_credential_masks_the_line",
        "Authorization: tok_8 sent by client",
        "Authorization: ********",
    ),
    (
        "medium_style_at_path_stays_readable",
        "https://medium.com/@user/post",
        "https://medium.com/@user/post",
    ),
    (
        "mastodon_style_at_path_stays_readable",
        "see https://mastodon.social/@alice for news",
        "see https://mastodon.social/@alice for news",
    ),
    (
        "file_url_with_an_at_segment_stays_readable",
        "file:///home/user/@file",
        "file:///home/user/@file",
    ),
    (
        "email_query_value_is_masked",
        "https://h/x?email=a@b.com",
        "https://h/x?email=********",
    ),
    (
        "aws_secret_access_key_pair_is_masked",
        "aws_secret_access_key=tok_6 AWS_SECRET_ACCESS_KEY: tok_6",
        "aws_secret_access_key=******** AWS_SECRET_ACCESS_KEY: ********",
    ),
    (
        "token_counts_stay_readable",
        "maxTokens=4096 tokens: 12",
        "maxTokens=4096 tokens: 12",
    ),
    (
        "camel_case_key_in_a_pair_is_masked",
        "accessToken=S1 clientSecret=S2 apiKey=S3 sessionToken=S4",
        "accessToken=******** clientSecret=******** apiKey=******** sessionToken=********",
    ),
    (
        "plural_and_new_sensitive_keys_are_masked",
        "apiKeys=S1 private_key=S2 credentials=S3",
        "apiKeys=******** private_key=******** credentials=********",
    ),
    (
        "percent_encoded_underscore_in_a_query_key_is_masked",
        "https://h/x?api%5Fkey=S&page=2",
        "https://h/x?api%5Fkey=********&page=********",
    ),
    (
        "percent_encoded_letter_in_a_query_key_is_masked",
        "https://h/x?%61pikey=S&page=2",
        "https://h/x?%61pikey=********&page=********",
    ),
    (
        "percent_encoded_key_and_separator_are_masked",
        "api%5Fkey%3DS",
        "api%5Fkey%3D********",
    ),
    (
        "postgres_user_info_is_masked",
        "connect postgres://admin:pw@db:5432/app failed",
        "connect postgres://********@db:5432/app failed",
    ),
    (
        "ftp_user_info_is_masked",
        "ftp://u:p@h/file",
        "ftp://********@h/file",
    ),
    (
        "scheme_relative_user_info_is_masked",
        "see //u:pw@h/x",
        "see //********@h/x",
    ),
    (
        "user_info_without_a_password_is_masked_whole_for_any_scheme",
        "redis://S@cache:6379",
        "redis://********@cache:6379",
    ),
    (
        "user_info_cut_by_a_slash_in_the_password_is_masked_whole",
        "https://u:p/w@host/path",
        "https://********@host/path",
    ),
    (
        "user_info_cut_by_a_slash_in_another_scheme_is_masked_whole",
        "amqp://guest:pa/ss@broker",
        "amqp://********@broker",
    ),
    (
        "user_info_shown_truncated_before_its_at_is_masked",
        "https://u:p…@host/path",
        "https://********@host/path",
    ),
    (
        "two_ats_after_a_cut_authority_mask_nothing_extra",
        "https://h/a@b/c@d",
        "https://h/a@b/c@d",
    ),
    (
        "single_quoted_python_dict_value_is_masked",
        "{'token': 'S', 'ok': 'yes'}",
        "{'token': '********', 'ok': 'yes'}",
    ),
    (
        "single_quoted_authorization_value_is_masked_whole",
        "{'Authorization': 'Bearer S'}",
        "{'Authorization': '********'}",
    ),
    (
        "backtick_quoted_key_before_equals_is_masked",
        "`password`=S",
        "`password`=********",
    ),
    (
        "double_quoted_key_before_equals_is_masked",
        "\"secret\"=S",
        "\"secret\"=********",
    ),
    (
        "single_quoted_key_before_a_separate_value_is_masked",
        "'apikey': S",
        "'apikey': ********",
    ),
    (
        "authorization_with_equals_masks_the_credential",
        "Authorization=Bearer S",
        "Authorization=******** ********",
    ),
    (
        "percent_encoded_authorization_pair_is_masked",
        "authorization%3DBearer%20S",
        "authorization%3D********",
    ),
    (
        "authorization_query_parameter_is_masked",
        "https://h/x?authorization=Bearer%20S&page=2",
        "https://h/x?authorization=********&page=********",
    ),
    (
        "basic_credentials_are_masked_to_the_end_of_the_line",
        "Authorization: Basic dXNlcjpwYXNz trailing words\nnext line",
        "Authorization: Basic ********\nnext line",
    ),
    (
        "digest_parameters_are_masked_to_the_end_of_the_line",
        "Authorization: Digest username=\"u\", realm=\"r\", response=\"S\"",
        "Authorization: Digest ********",
    ),
    (
        "custom_scheme_credentials_are_masked_to_the_end_of_the_line",
        "Proxy-Authorization: Custom part-one part-two",
        "Proxy-Authorization: Custom ********",
    ),
    (
        "bearer_credentials_mask_only_the_token",
        "Authorization: Bearer S was rejected",
        "Authorization: Bearer ******** was rejected",
    ),
    (
        "cookie_header_is_masked_to_the_end_of_the_line",
        "Cookie: session=S1; theme=dark\nnext",
        "Cookie: ********\nnext",
    ),
    (
        "set_cookie_header_is_masked_to_the_end_of_the_line",
        "Set-Cookie: sid=S; Path=/; HttpOnly",
        "Set-Cookie: ********",
    ),
];

#[test]
fn instance_text_matches_every_case() {
    let credential = Credential::api_key("test-held-key");
    let redactor = Redactor::new(&credential);
    let failures = FREE_TEXT_CASES
            .iter()
            .filter_map(|&(name, input, expected)| {
                let actual = redactor.instance_text(input);
                (actual != expected).then(|| {
                    format!(
                        "{name}\n    input:    {input:?}\n    expected: {expected:?}\n    actual:   {actual:?}"
                    )
                })
            })
            .collect::<Vec<_>>();

    assert!(
        failures.is_empty(),
        "{} of {} free-text cases failed:\n{}",
        failures.len(),
        FREE_TEXT_CASES.len(),
        failures.join("\n")
    );
}

#[test]
fn plain_text_redacts_urls_and_user_info_with_or_without_credential() {
    let key = Credential::api_key("held+key&suffix");
    for redactor in [
        Redactor::without_credential(),
        Redactor::default(),
        Redactor::optional(None),
    ] {
        assert_eq!(
            redactor.plain_text("password=job https://user:pw@host/path?a=1&b=2#frag"),
            "password=job https://********@host/path?a=********&b=********#frag"
        );
        assert_eq!(
            redactor.plain_text("ftp://user:pw@host/path//jane@example.org"),
            "ftp://********@host/path//jane@example.org"
        );
        assert!(matches!(
            redactor.plain_text("password=job plain text"),
            Cow::Borrowed("password=job plain text")
        ));
    }

    for redactor in [Redactor::new(&key), Redactor::optional(Some(&key))] {
        let text = "password=job held+key&suffix (HTTP://us:pw@[::1]:080/path/token/plain?id=1&id=2#frag) and https://h/x?q=https://other/private https://h/token/http://user:pass@n/x";
        assert_eq!(
            redactor.plain_text(text),
            "password=job ******** (HTTP://********@[::1]:080/path/token/plain?id=********&id=********#frag) and https://h/x?q=******** https://h/token/http://********@n/x"
        );
        assert!(matches!(
            redactor.plain_text("nothing sensitive here"),
            Cow::Borrowed("nothing sensitive here")
        ));
    }
}

#[test]
fn url_redacts_whole_query_user_info_and_held_credential() {
    let key = Credential::api_key("clé");
    let url = "//user:pass@host:80/path/clé?clé=id&flag&empty=#clé";
    assert_eq!(
        Redactor::new(&key).url(url),
        "//********@host:80/path/********?********=********&flag&empty=********#********"
    );
    assert_eq!(
        Redactor::without_credential().url("https://host/path?item=two words"),
        "https://host/path?item=********"
    );
    assert_eq!(
        Redactor::new(&key).url("ftp://user:pw@host/path//jane@example.org"),
        "ftp://********@host/path//jane@example.org"
    );
    for scheme in ["http", "https", "ftp", "postgres"] {
        let input = format!("{scheme}://user:password@host");
        let safe = format!("{scheme}://********@host");
        let redactor = Redactor::new(&key);
        assert_eq!(redactor.plain_text(&input), safe);
        assert_eq!(redactor.instance_text(&input), safe);
        assert_eq!(redactor.log(&input), safe);
        assert_eq!(redactor.url(&input), safe);
    }
}

#[test]
fn log_preserves_only_abbreviated_key_tails_and_borrows_when_unchanged() {
    let key = Credential::api_key("held+key&suffix");
    let redactor = Redactor::new(&key);
    let input = "held+key&suffix
api_key = sample-full-api-key
api_key = <HASH>1234567
nzb_key = <HASH>xyz0123
api_key = <HASH>12345678";
    assert_eq!(
        redactor.log(input),
        "********
api_key = ********
api_key = <HASH>1234567
nzb_key = <HASH>xyz0123
api_key = ********"
    );
    let unchanged = "api_key = <HASH>1234567\nnzb_key = <HASH>xyz0123";
    assert!(matches!(redactor.log(unchanged), Cow::Borrowed(text) if text == unchanged));
}

#[test]
fn only_a_whole_url_includes_whitespace_in_its_query() {
    let key = Credential::api_key("held");
    let redactor = Redactor::new(&key);
    let input = "https://host/path?item=two words";
    assert_eq!(redactor.url(input), "https://host/path?item=********");
    assert_eq!(
        redactor.instance_text(input),
        "https://host/path?item=******** words"
    );
}

#[test]
fn overlapping_keyword_and_credential_rules_read_original_text() {
    let key = Credential::nzb_key("password");
    assert_eq!(
        Redactor::new(&key).instance_text("password=hidden; log tail 1234567"),
        "********=******** log tail 1234567"
    );
}

#[test]
fn error_message_redacts_raw_escaped_encoded_and_caps_at_8kib_utf8_safely() {
    let credential = Credential::api_key("hunter2\"&tail");
    let redactor = Redactor::new(&credential);

    assert_eq!(
        redactor.error_message("key hunter2\"&tail rejected; password=other"),
        "key ******** rejected; password=********"
    );
    assert_eq!(
        redactor.error_message(r#"{"k":"hunter2\"&tail"}"#),
        r#"{"k":"********"}"#
    );
    assert_eq!(redactor.error_message("q=hunter2%22%26tail"), MASKED_VALUE);
    assert_eq!(
        redactor.error_message("hunter2\"&tail and q=hunter2%22%26tail"),
        MASKED_VALUE
    );

    let unrelated = "safe%20text+and+symbols%2Fremain";
    assert_eq!(redactor.error_message(unrelated), unrelated);

    for secret in ["", " ", "\t\n "] {
        let blank = Credential::api_key(secret);
        assert_eq!(
            Redactor::new(&blank).error_message("some text\there"),
            "some text\there"
        );
    }

    assert_eq!(
        Redactor::without_credential().error_message("password=secret"),
        "password=********"
    );

    // Exact 8 KiB is preserved; straddling multi-byte UTF-8 truncates cleanly.
    let exact = "a".repeat(8192);
    assert_eq!(redactor.error_message(&exact).len(), 8192);
    let straddling = format!("{}é", "a".repeat(8191));
    let truncated = redactor.error_message(&straddling);
    assert_eq!(truncated.len(), 8191);
    assert_eq!(truncated, "a".repeat(8191));
    assert_eq!(
        Redactor::without_credential()
            .error_message(&"é".repeat(5000))
            .len(),
        8192
    );
    // Encoded remnant beyond 8 KiB still triggers full redaction before capping.
    let trailing_encoded = format!("{} q=hunter2%22%26tail", "a".repeat(9000));
    assert_eq!(redactor.error_message(&trailing_encoded), MASKED_VALUE);
}

#[test]
fn error_url_redacts_raw_escaped_encoded_and_caps_at_8kib_utf8_safely() {
    let credential = Credential::api_key("hunter2\"&tail");
    let redactor = Redactor::new(&credential);

    assert_eq!(
        redactor.error_url("https://user:pass@host/hunter2\"&tail?q=two words#frag"),
        "https://********@host/********?q=********#frag"
    );
    assert_eq!(
        redactor.error_url(r#"https://host/hunter2\"&tail"#),
        "https://host/********"
    );
    assert_eq!(
        redactor.error_url("https://host/hunter2%22%26tail"),
        MASKED_VALUE
    );
    assert_eq!(
        redactor.error_url("https://host/hunter2\"&tail/hunter2%22%26tail"),
        MASKED_VALUE
    );

    let unrelated = "https://host/safe%20text+and+symbols%2Fremain";
    assert_eq!(redactor.error_url(unrelated), unrelated);

    for secret in ["", " ", "\t\n "] {
        let blank = Credential::api_key(secret);
        assert_eq!(
            Redactor::new(&blank).error_url("https://host/some%20path"),
            "https://host/some%20path"
        );
    }

    assert_eq!(
        Redactor::without_credential().error_url("https://user:pass@host/?q=v"),
        "https://********@host/?q=********"
    );

    // Exact 8 KiB is preserved; straddling multi-byte UTF-8 truncates cleanly.
    let prefix = "https://host/";
    let exact = format!("{prefix}{}", "a".repeat(8192 - prefix.len()));
    assert_eq!(redactor.error_url(&exact).len(), 8192);
    let straddling = format!("{prefix}{}é", "a".repeat(8191 - prefix.len()));
    let truncated = redactor.error_url(&straddling);
    assert_eq!(truncated.len(), 8191);
    assert_eq!(
        truncated,
        format!("{prefix}{}", "a".repeat(8191 - prefix.len()))
    );
    assert_eq!(
        Redactor::without_credential()
            .error_url(&format!("{prefix}{}", "é".repeat(5000)))
            .len(),
        8191
    );
    // Encoded remnant beyond 8 KiB still triggers full redaction before capping.
    let trailing_encoded = format!("{prefix}{}/hunter2%22%26tail", "a".repeat(9000));
    assert_eq!(redactor.error_url(&trailing_encoded), MASKED_VALUE);
}

#[test]
fn wire_value_delegates_plain_text_and_url_redaction_to_redactor() {
    let text_json = br#""see https://user:pass@host/path?a=1&b=2 and ftp://u:p@host/file""#;
    let plain = WireValue::parse(text_json, Redactor::without_credential())
        .unwrap()
        .plain_text("text")
        .unwrap();
    assert_eq!(
        plain,
        "see https://********@host/path?a=********&b=******** and ftp://********@host/file"
    );

    let url = "//user:pass@host:80/path/clé?clé=id&flag&empty=#clé";
    let url_json = serde_json::to_vec(url).unwrap();
    let credential = Credential::api_key("clé");
    let field = WireValue::parse(&url_json, Redactor::new(&credential))
        .unwrap()
        .redacted_url("url")
        .unwrap();
    let safe = "//********@host:80/path/********?********=********&flag&empty=********#********";
    assert_eq!(field.expose(), url);
    assert_eq!(serde_json::to_value(&field).unwrap(), safe);
    assert_eq!(format!("{field:?}"), format!("{safe:?}"));
}
