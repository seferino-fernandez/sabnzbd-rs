//! Internal rules for redacting model fields, logs and errors.

use crate::Credential;
use std::{borrow::Cow, ops::Range};

mod free_text;
mod secrets;
mod url;

use crate::MASKED_VALUE;

const MAX_ERROR_BYTES: usize = 8 * 1024;

/// Redacts credentials, URLs, logs, and error text behind one interface.
#[derive(Clone, Copy, Default)]
pub(crate) struct Redactor<'a> {
    credential: Option<&'a Credential>,
}

impl<'a> Redactor<'a> {
    pub(crate) const fn new(credential: &'a Credential) -> Self {
        Self::optional(Some(credential))
    }

    pub(crate) const fn without_credential() -> Self {
        Self::optional(None)
    }

    pub(crate) const fn optional(credential: Option<&'a Credential>) -> Self {
        Self { credential }
    }

    /// Redacts the held credential (when present), embedded HTTP(S) query values,
    /// and URL user information for every scheme.
    pub(crate) fn plain_text(self, text: &str) -> Cow<'_, str> {
        let mut masks = secrets::credential_masks(text, self.credential);
        mask_embedded_queries(text, &mut masks);
        if text.contains('@') {
            url::mask_authorities(text, free_text::whitespace_tokens(text), false, &mut masks);
        }
        free_text::apply_masks(text, masks)
    }

    /// Redacts the held credential (when present) plus keyword, header,
    /// embedded-JSON, percent-encoded, and URL rules for instance-authored text.
    pub(crate) fn instance_text(self, text: &str) -> Cow<'_, str> {
        let masks = secrets::credential_masks(text, self.credential);
        free_text::mask_instance_text(text, masks)
    }

    /// Redacts instance log text while preserving `SABnzbd`'s abbreviated
    /// `<HASH>` + 7-character key tails.
    pub(crate) fn log(self, text: &str) -> Cow<'_, str> {
        let masks = secrets::credential_masks(text, self.credential);
        free_text::mask_log(text, masks)
    }

    /// Redacts a standalone URL: held credential, query values (including
    /// whitespace), embedded HTTP(S) queries, and authority user information.
    pub(crate) fn url(self, url: &str) -> String {
        let mut masks = secrets::credential_masks(url, self.credential);
        mask_embedded_queries(url, &mut masks);
        url::mask_query(url, 0, &mut masks);
        url::mask_authorities(url, std::iter::once(0..url.len()), false, &mut masks);
        free_text::apply_masks(url, masks).into_owned()
    }

    /// Redacts an error message with instance-text rules, encoded/escaped
    /// credential redaction, and an 8 KiB UTF-8-safe length cap.
    pub(crate) fn error_message(self, text: &str) -> String {
        self.cap_error(self.instance_text(text))
    }

    /// Redacts an error URL with URL rules, encoded/escaped credential
    /// redaction, and an 8 KiB UTF-8-safe length cap.
    pub(crate) fn error_url(self, url: &str) -> String {
        self.cap_error(Cow::Owned(self.url(url)))
    }

    fn cap_error(self, text: Cow<'_, str>) -> String {
        let mut safe = secrets::redact_error_credential(text, self.credential);
        safe.truncate(safe.floor_char_boundary(MAX_ERROR_BYTES));
        safe
    }
}

fn mask_embedded_queries(text: &str, masks: &mut Vec<Range<usize>>) {
    for range in url::http_urls(text) {
        if let Some(url) = text.get(range.clone()) {
            url::mask_query(url, range.start, masks);
        }
    }
}

// Allow room for the plural suffix when scanning a compound keyword.
const MAX_KEYWORD_BYTES: usize = b"passwordconfirmation".len() + 1;

const SENSITIVE_KEYWORDS: &[&[u8]] = &[
    b"apikey",
    b"api_key",
    b"apitoken",
    b"password",
    b"passwordconfirmation",
    b"sslcertpassword",
    b"proxypassword",
    b"passkey",
    b"secret",
    b"token",
    b"privatekey",
    b"credential",
    b"cookie",
    b"accesskey",
    b"passphrase",
    b"passwd",
    b"pwd",
    b"signature",
];

fn is_keyword(lowercase: &[u8]) -> bool {
    SENSITIVE_KEYWORDS.contains(&lowercase)
}

/// The URL scanner checks whole path segments and query names.
fn is_sensitive_key(key: &str) -> bool {
    let mut buf = [0; MAX_KEYWORD_BYTES];
    let Some(word) = buf.get_mut(..key.len()) else {
        return false;
    };
    word.copy_from_slice(key.as_bytes());
    word.make_ascii_lowercase();
    is_keyword(word)
}

/// Matches a sensitive key, or a compound, camelCase or header name that
/// ends in one, in free text.
///
/// The name is percent-decoded first, so `api%5Fkey` and `%61pikey` name
/// `api_key` and `apikey`. A leading `x-` or `x_` is dropped and the name is
/// split into parts at `-` and `_`, and where a lower-case letter or a digit
/// is followed by an upper-case one, or an upper-case letter is followed by
/// an upper-case one and then a lower-case one. The name matches when its
/// parts, or some trailing run of them, joined, are a sensitive key or a
/// sensitive key other than `token` followed by `s`, compared in any case.
/// So `X-Api-Key`, `apiKey` and `apiKeys` name `apikey`,
/// `AWS_SECRET_ACCESS_KEY` ends in `accesskey`, and `access_token`,
/// `X-Auth-Token`, `accessToken` and `sessionToken` end in `token`, but
/// `maxTokens` does not, and `mytoken` and `authtoken` have no part boundary
/// before `token`.
///
/// The name is read backwards, without `-` and `_`, into a buffer one byte
/// longer than the longest sensitive key, and each trailing run that starts
/// a part is compared as it is read, so nothing is allocated unless the
/// name holds a `%`.
fn is_sensitive_free_text_key(raw_key: &str) -> bool {
    let decoded = percent_decoded(raw_key);
    let key = decoded.as_ref();
    let name = key
        .get(..2)
        .filter(|prefix| prefix.eq_ignore_ascii_case("x-") || prefix.eq_ignore_ascii_case("x_"))
        .and_then(|_| key.get(2..))
        .unwrap_or(key);
    let bytes = name.as_bytes();
    let mut tail = [0_u8; MAX_KEYWORD_BYTES];
    let mut tail_start = tail.len();
    for (index, &byte) in bytes.iter().enumerate().rev() {
        if free_text::is_part_separator(byte) {
            continue;
        }
        let Some(start) = tail_start.checked_sub(1) else {
            return false;
        };
        tail_start = start;
        if let Some(slot) = tail.get_mut(start) {
            *slot = byte.to_ascii_lowercase();
        }
        if starts_part(bytes, index)
            && tail.get(start..).is_some_and(|run| {
                is_keyword(run)
                    || run
                        .strip_suffix(b"s")
                        .is_some_and(|singular| singular != b"token" && is_keyword(singular))
            })
        {
            return true;
        }
    }
    false
}

/// Returns whether the byte at `index` of a key name starts one of its parts.
fn starts_part(bytes: &[u8], index: usize) -> bool {
    let Some(&before) = index.checked_sub(1).and_then(|before| bytes.get(before)) else {
        return true;
    };
    let Some(&current) = bytes.get(index) else {
        return false;
    };
    let after = index.checked_add(1).and_then(|after| bytes.get(after));
    free_text::is_part_separator(before)
        || ((before.is_ascii_lowercase() || before.is_ascii_digit())
            && current.is_ascii_uppercase())
        || (before.is_ascii_uppercase()
            && current.is_ascii_uppercase()
            && after.is_some_and(u8::is_ascii_lowercase))
}

/// Decodes every `%` followed by two hex digits in `text`, borrowing text
/// without a `%`. Bytes that do not form UTF-8 once decoded are replaced.
fn percent_decoded(text: &str) -> Cow<'_, str> {
    if !text.contains('%') {
        return Cow::Borrowed(text);
    }
    let decoded = decode_percent_escapes(text, |_| {});
    Cow::Owned(String::from_utf8_lossy(&decoded).into_owned())
}

/// Decodes every `%` followed by two hex digits in `text`, calling `on_start`
/// with where each decoded byte starts in `text`.
fn decode_percent_escapes(text: &str, mut on_start: impl FnMut(usize)) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        on_start(index);
        if let Some(value) = percent_escape_at(bytes, index) {
            decoded.push(value);
            index = index.saturating_add(3);
        } else {
            decoded.push(byte);
            index = index.saturating_add(1);
        }
    }
    decoded
}

/// The byte a `%` and two hex digits at `index` of `bytes` encode, if they
/// are there.
fn percent_escape_at(bytes: &[u8], index: usize) -> Option<u8> {
    if bytes.get(index) != Some(&b'%') {
        return None;
    }
    let high = char::from(*bytes.get(index.checked_add(1)?)?).to_digit(16)?;
    let low = char::from(*bytes.get(index.checked_add(2)?)?).to_digit(16)?;
    u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
}

#[cfg(test)]
mod tests;
