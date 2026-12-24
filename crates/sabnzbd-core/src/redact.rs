//! Keeps credentials out of errors, logs and debug output.
//!
//! Reply data is returned as the instance sent it and never passes through here. The exceptions
//! are the text of a refusal and the address of a redirect, which become part of an error.

use crate::{Credential, MASKED_VALUE};
use std::{borrow::Cow, ops::Range};

const MAX_ERROR_BYTES: usize = 8 * 1024;

/// Masks the held credential, and the credentials an address can carry.
#[derive(Clone, Copy)]
pub(crate) struct Redactor<'a> {
    credential: Option<&'a Credential>,
}

impl<'a> Redactor<'a> {
    pub(crate) const fn new(credential: &'a Credential) -> Self {
        Self::optional(Some(credential))
    }

    #[cfg(any(test, feature = "config"))]
    pub(crate) const fn without_credential() -> Self {
        Self::optional(None)
    }

    pub(crate) const fn optional(credential: Option<&'a Credential>) -> Self {
        Self { credential }
    }

    /// Masks the held credential.
    #[cfg(any(test, feature = "config"))]
    pub(crate) fn text(self, text: &str) -> String {
        apply_masks(text, self.credential_ranges(text))
    }

    /// Masks the held credential, user information and query values of a configured address.
    ///
    /// The address may be mistyped, so an `@` anywhere ends the user information.
    pub(crate) fn url(self, url: &str) -> String {
        self.mask_url(url, configured_user_information(url))
    }

    fn mask_url(
        self,
        url: &str,
        user_information: impl IntoIterator<Item = Range<usize>>,
    ) -> String {
        let mut masks = self.credential_ranges(url);
        masks.extend(user_information);
        masks.extend(query_values(url));
        apply_masks(url, masks)
    }

    /// Masks the held credential, also when it is JSON-escaped or form-encoded, and caps the
    /// text at 8 KiB of UTF-8.
    pub(crate) fn error_text(self, text: &str) -> String {
        let mut safe = self
            .held_key()
            .map_or_else(|| text.to_owned(), |key| mask_encoded_key(text, key));
        safe.truncate(safe.floor_char_boundary(MAX_ERROR_BYTES));
        safe
    }

    /// Applies [`Self::url`] and then [`Self::error_text`].
    pub(crate) fn error_url(self, url: &str) -> String {
        self.error_text(&self.url(url))
    }

    /// Masks the held credential, user information and query values of the address an instance
    /// redirects to, and then applies [`Self::error_text`].
    pub(crate) fn redirect_url(self, url: &str) -> String {
        self.error_text(&self.mask_url(url, user_information(url)))
    }

    /// Returns the held key, unless it is blank and would match unrelated text.
    fn held_key(self) -> Option<&'a str> {
        self.credential
            .map(Credential::expose)
            .filter(|key| !key.trim().is_empty())
    }

    /// Locates every verbatim occurrence of the held credential.
    fn credential_ranges(self, text: &str) -> Vec<Range<usize>> {
        self.held_key()
            .map_or_default(|key| occurrences(text, key).collect())
    }
}

/// Masks raw and JSON-escaped occurrences of `key`. Text that holds a form-encoded one is
/// masked whole, because its position in the encoded text is not known.
fn mask_encoded_key(text: &str, key: &str) -> String {
    let mut masks: Vec<_> = occurrences(text, key).collect();
    // Check encoded remnants independently: the raw match can itself contain
    // form delimiters and must not hide a second, encoded occurrence.
    let without_raw = if masks.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(replace_ranges(text, &masks, ""))
    };
    if (without_raw.contains(['%', '+']) || without_raw.contains(key))
        && form_encoded_contains(&without_raw, key)
    {
        return MASKED_VALUE.to_owned();
    }
    if let Some(escaped) = json_escaped(key).filter(|escaped| escaped != key) {
        masks.extend(occurrences(text, &escaped));
    }
    apply_masks(text, masks)
}

fn occurrences(text: &str, wanted: &str) -> impl Iterator<Item = Range<usize>> {
    text.match_indices(wanted)
        .map(|(start, matched)| start..start.saturating_add(matched.len()))
}

/// Locates everything between the scheme and the last `@` of a configured address.
///
/// An unescaped `/` in a password cannot be told from the start of a path, so a path that holds an
/// `@` is masked too.
fn configured_user_information(address: &str) -> Option<Range<usize>> {
    let end = address.rfind('@')?;
    Some(scheme_len(address.get(..end)?)..end)
}

/// Returns the length of `http` or `https` and the separators after it, also when its colon or a
/// slash is missing. Anything else may be a user name.
fn scheme_len(address: &str) -> usize {
    let (scheme, rest) = address.split_at(address.find([':', '/']).unwrap_or_default());
    let after = rest.trim_start_matches([':', '/']);
    let is_http = ["", "http", "https"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known));
    if is_http && rest.trim_start_matches(':').starts_with('/') {
        address.len().saturating_sub(after.len())
    } else {
        0
    }
}

/// Locates the user information of `url` and of any address nested in it.
fn user_information(url: &str) -> impl Iterator<Item = Range<usize>> {
    url.match_indices("//").filter_map(|(slashes, _)| {
        // A doubled path separator does not introduce an authority. A scheme or a delimiter does.
        let before = url.get(..slashes)?.chars().next_back();
        if before.is_some_and(|c| c == '/' || !c.is_ascii_punctuation()) {
            return None;
        }
        let start = slashes.saturating_add(2);
        let authority = url.get(start..)?.split(['/', '?', '#']).next()?;
        Some(start..start.saturating_add(authority.rfind('@')?))
    })
}

/// Locates the query values of `url` and any in its fragment, leaving names, flags and a plain
/// fragment readable.
fn query_values(url: &str) -> impl Iterator<Item = Range<usize>> {
    let (path, query) = url.split_once(['?', '#']).unwrap_or((url, ""));
    let mut start = path.len().saturating_add(1);
    query.split(['&', '#']).filter_map(move |pair| {
        let end = start.saturating_add(pair.len());
        start = end.saturating_add(1);
        let (_, value) = pair.split_once('=')?;
        Some(end.saturating_sub(value.len())..end)
    })
}

/// Escapes `raw` as the content of a JSON string.
fn json_escaped(raw: &str) -> Option<String> {
    let serialized = serde_json::to_string(raw).ok()?;
    serialized
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .map(str::to_string)
}

fn form_encoded_contains(text: &str, key: &str) -> bool {
    url::form_urlencoded::parse(text.as_bytes())
        .any(|(name, value)| name.contains(key) || value.contains(key))
}

/// Replaces each run of overlapping or touching ranges with one masked value.
fn apply_masks(text: &str, mut masks: Vec<Range<usize>>) -> String {
    masks.sort_by_key(|mask| (mask.start, mask.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(masks.len());
    for mask in masks {
        match merged.last_mut() {
            Some(last) if mask.start <= last.end => last.end = last.end.max(mask.end),
            _ => merged.push(mask),
        }
    }
    replace_ranges(text, &merged, MASKED_VALUE)
}

/// Replaces ordered, disjoint ranges.
fn replace_ranges(text: &str, ranges: &[Range<usize>], replacement: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut kept = 0;
    for range in ranges {
        output.push_str(text.get(kept..range.start).unwrap_or_default());
        output.push_str(replacement);
        kept = range.end;
    }
    output.push_str(text.get(kept..).unwrap_or_default());
    output
}

#[cfg(test)]
mod tests {
    use super::Redactor;
    use crate::{Credential, MASKED_VALUE};

    #[test]
    fn text_masks_only_the_held_credential() {
        let key = Credential::api_key("held+key&suffix");
        let text = "password=job held+key&suffix https://user:pw@host/path?a=1";
        assert_eq!(
            Redactor::new(&key).text(text),
            "password=job ******** https://user:pw@host/path?a=1"
        );
        assert_eq!(Redactor::without_credential().text(text), text);
    }

    #[test]
    fn url_masks_query_values_user_information_and_the_held_credential() {
        let key = Credential::api_key("clé");
        assert_eq!(
            Redactor::new(&key).url("//user:pass@host:80/path/clé?clé=id&flag&empty=#clé"),
            "//********@host:80/path/********?********=********&flag&empty=********#********"
        );
        for (url, expected) in [
            (
                "https://host/path?item=two words",
                "https://host/path?item=********",
            ),
            ("https://host:8443/path/", "https://host:8443/path/"),
            ("https://user:p@ss@host", "https://********@host"),
            // Mistyped addresses, and passwords that should have been escaped.
            ("user:pw@host:8080//path", "********@host:8080//path"),
            ("https:/user:pw@host", "https:/********@host"),
            ("https:///user:pw@host", "https:///********@host"),
            ("http//user:pw@host", "http//********@host"),
            ("pass/word@host", "********@host"),
            ("ftp://user:pw@host", "********@host"),
            ("http://user:p/w@host:8080", "http://********@host:8080"),
            ("http://user:12/w@host", "http://********@host"),
            ("http://user:p?w@host", "http://********@host"),
            ("http://user:p?w=1@host", "http://********"),
            ("http://user:p#w@host", "http://********@host"),
            (
                "http://user:p#w@host/api?apikey=secret",
                "http://********@host/api?apikey=********",
            ),
        ] {
            assert_eq!(Redactor::without_credential().url(url), expected);
        }
    }

    #[test]
    fn error_text_masks_the_held_credential_in_every_encoding_and_nothing_else() {
        let credential = Credential::api_key("hunter2\"&tail");
        let redactor = Redactor::new(&credential);

        assert_eq!(
            redactor.error_text("key hunter2\"&tail rejected; password=other"),
            "key ******** rejected; password=other"
        );
        assert_eq!(
            redactor.error_text(r#"{"k":"hunter2\"&tail"}"#),
            r#"{"k":"********"}"#
        );
        for encoded in [
            "q=hunter2%22%26tail".to_owned(),
            "hunter2\"&tail and q=hunter2%22%26tail".to_owned(),
            // The whole text is checked before it is capped.
            format!("{} q=hunter2%22%26tail", "a".repeat(9000)),
        ] {
            assert_eq!(redactor.error_text(&encoded), MASKED_VALUE);
        }

        let unrelated = "safe%20text+and+symbols%2Fremain token=1";
        assert_eq!(redactor.error_text(unrelated), unrelated);
        assert_eq!(
            Redactor::without_credential().error_text(unrelated),
            unrelated
        );
        for blank in ["", " ", "\t\n "] {
            assert_eq!(
                Redactor::new(&Credential::api_key(blank)).error_text("some text\there"),
                "some text\there"
            );
        }
    }

    #[test]
    fn error_text_is_capped_at_8_kib_on_a_character_boundary() {
        let redactor = Redactor::without_credential();
        let exact = "a".repeat(8192);
        assert_eq!(redactor.error_text(&exact), exact);
        let straddling = format!("{}é", "a".repeat(8191));
        assert_eq!(redactor.error_text(&straddling), "a".repeat(8191));
        assert_eq!(redactor.error_text(&"é".repeat(5000)), "é".repeat(4096));
    }

    #[test]
    fn redirect_url_masks_only_credentials_and_query_values() {
        let credential = Credential::api_key("hunter2\"&tail");
        let redactor = Redactor::new(&credential);
        for (url, expected) in [
            (
                "https://user:p@ss@host/login?user=jane@example.org#top",
                "https://********@host/login?user=********#top",
            ),
            (
                "ftp://user:pw@host/path//jane@example.org",
                "ftp://********@host/path//jane@example.org",
            ),
            (
                "https://host/token/http://user:pass@n/x",
                "https://host/token/http://********@n/x",
            ),
            (
                "https://host/#http://user:pw@n",
                "https://host/#http://********@n",
            ),
            (
                "https://host/#https://n/?token=secret",
                "https://host/#https://n/?token=********",
            ),
            (
                "https://host/a,//user:pw@n?b=1#c=secret",
                "https://host/a,//********@n?b=********#c=********",
            ),
            ("/login", "/login"),
            ("https://host/hunter2%22%26tail", MASKED_VALUE),
        ] {
            assert_eq!(redactor.redirect_url(url), expected);
        }
    }

    #[test]
    fn error_url_masks_the_address_and_then_the_encoded_credential() {
        let credential = Credential::api_key("hunter2\"&tail");
        let redactor = Redactor::new(&credential);
        assert_eq!(
            redactor.error_url("https://user:pass@host/hunter2\"&tail?q=two words#frag"),
            "https://********@host/********?q=********#frag"
        );
        assert_eq!(
            redactor.error_url("https://host/hunter2%22%26tail"),
            MASKED_VALUE
        );
        let unrelated = "https://host/safe%20text+and+symbols%2Fremain";
        assert_eq!(redactor.error_url(unrelated), unrelated);
        assert_eq!(
            redactor
                .error_url(&format!("https://host/{}", "a".repeat(9000)))
                .len(),
            8192
        );
    }
}
