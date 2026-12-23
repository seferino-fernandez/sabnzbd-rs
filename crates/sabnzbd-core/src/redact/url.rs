//! Find HTTP(S) queries in text and mask user information for every scheme.
//!
//! Every check here looks at a bounded number of bytes, so finding the end
//! of a URL is linear in its length.

use super::{is_sensitive_key, starts_with_ignore_ascii_case};
use std::ops::Range;

/// Byte ranges of embedded HTTP(S) URLs, including nested URL-valued parameters.
pub(super) fn http_urls(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut offset = 0;
    std::iter::from_fn(move || {
        let remaining = text.get(offset..)?;
        let start = remaining
            .char_indices()
            .find_map(|(i, _)| starts_with_http_url(remaining.get(i..)?).then_some(i))?;
        let (prefix, url) = remaining.split_at(start);
        let closing = prefix.chars().next_back().and_then(matching_delimiter);
        let start = offset.saturating_add(start);
        offset = start.saturating_add(find_url_end(url, closing));
        Some(start..offset)
    })
}

/// Returns whether `value` starts with `http://` or `https://`, in any case.
fn starts_with_http_url(value: &str) -> bool {
    starts_with_ignore_ascii_case(value, "https://")
        || starts_with_ignore_ascii_case(value, "http://")
}

/// Returns whether `value` contains `http:` or `https:` anywhere, in any case.
pub(super) fn contains_http_scheme_marker(value: &str) -> bool {
    value.char_indices().any(|(index, _character)| {
        value.get(index..).is_some_and(|suffix| {
            starts_with_ignore_ascii_case(suffix, "https:")
                || starts_with_ignore_ascii_case(suffix, "http:")
        })
    })
}

/// The closing delimiter for an opening bracket or quote, or `None` when
/// `character` is not one.
const fn matching_delimiter(character: char) -> Option<char> {
    match character {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '<' => Some('>'),
        '\'' => Some('\''),
        '"' => Some('"'),
        '`' => Some('`'),
        _ => None,
    }
}

/// Finds where the URL that starts `value` ends.
///
/// The URL ends at whitespace, at the `closing_delimiter` matching the
/// opener before it when only punctuation, whitespace, the end of the text
/// or another delimited URL follows, or where another URL starts. A URL
/// with a nested scheme in a query value or sensitive path segment keeps that
/// scheme inside the value so the entire value can be masked.
fn find_url_end(value: &str, closing_delimiter: Option<char>) -> usize {
    let mut tail = UrlTail::default();
    for (index, character) in value.char_indices() {
        let ends_url = character.is_whitespace()
            || is_terminal_matched_delimiter(value, index, character, closing_delimiter, &tail)
            || (index != 0
                && value.get(index..).is_some_and(starts_with_http_url)
                && !(tail.query_value() || tail.ends_in_sensitive_component(value)));
        if ends_url {
            return index;
        }
        tail.push(index, character);
    }
    value.len()
}

fn is_terminal_matched_delimiter(
    value: &str,
    index: usize,
    character: char,
    closing_delimiter: Option<char>,
    tail: &UrlTail,
) -> bool {
    if closing_delimiter != Some(character) {
        return false;
    }
    let Some(suffix) = value
        .get(index..)
        .and_then(|suffix| suffix.get(character.len_utf8()..))
    else {
        return false;
    };
    let suffix = suffix.trim_start_matches([',', '.', ';', ':', '!', '?']);
    suffix.is_empty()
        || suffix.chars().next().is_some_and(char::is_whitespace)
        || (starts_with_delimited_http_url(suffix) && !tail.ends_in_sensitive_component(value))
}

fn starts_with_delimited_http_url(value: &str) -> bool {
    let Some(opener) = value.chars().next() else {
        return false;
    };
    if matching_delimiter(opener).is_none() {
        return false;
    }
    value
        .get(opener.len_utf8()..)
        .is_some_and(starts_with_http_url)
}

/// The positions in a URL prefix that decide whether it ends in a sensitive
/// component, updated one character at a time.
///
/// A prefix with a `#` never ends in one. A prefix with a `?` ends in one
/// when the key of its last query parameter, the text after the `?` or the
/// last `&` up to the next `=`, is a sensitive key. Any other prefix ends in
/// one when the path segment before its last `/` is a sensitive key.
#[derive(Default)]
struct UrlTail {
    /// Whether the prefix holds a `#`.
    fragment: bool,
    /// Whether the prefix holds a `?`.
    query: bool,
    /// Where the last query parameter starts.
    parameter_start: usize,
    /// The first `=` of the last query parameter.
    parameter_equals: Option<usize>,
    /// The last `/`.
    last_slash: Option<usize>,
    /// The `/` before the last one.
    slash_before_last: Option<usize>,
}

impl UrlTail {
    fn query_value(&self) -> bool {
        !self.fragment && self.parameter_equals.is_some()
    }

    /// Adds the `character` at byte `index` to the end of the prefix.
    fn push(&mut self, index: usize, character: char) {
        match character {
            '#' => self.fragment = true,
            '?' if !self.query => {
                self.query = true;
                self.start_parameter(index);
            }
            '&' if self.query => self.start_parameter(index),
            '=' if self.query && self.parameter_equals.is_none() => {
                self.parameter_equals = Some(index);
            }
            '/' => {
                self.slash_before_last = self.last_slash;
                self.last_slash = Some(index);
            }
            _ => {}
        }
    }

    fn start_parameter(&mut self, introducer: usize) {
        self.parameter_start = introducer.saturating_add(1);
        self.parameter_equals = None;
    }

    /// Returns whether the prefix of `url` pushed so far ends in a sensitive query
    /// parameter or path segment.
    fn ends_in_sensitive_component(&self, url: &str) -> bool {
        if self.fragment {
            return false;
        }
        if self.query {
            return self
                .parameter_equals
                .and_then(|equals| url.get(self.parameter_start..equals))
                .is_some_and(is_sensitive_key);
        }
        self.last_slash.is_some_and(|last_slash| {
            let segment_start = self
                .slash_before_last
                .map_or(0, |slash| slash.saturating_add(1));
            url.get(segment_start..last_slash)
                .is_some_and(is_sensitive_key)
        })
    }
}

/// Masks whole user-info in each authority, regardless of scheme. Tokens
/// delimit prose. A standalone URL field supplies its entire known range.
pub(super) fn mask_authorities(
    text: &str,
    tokens: impl IntoIterator<Item = Range<usize>>,
    instance_written: bool,
    masks: &mut Vec<Range<usize>>,
) {
    if !text.contains('@') {
        return;
    }
    for range in tokens {
        let Some(token) = text.get(range.clone()) else {
            continue;
        };
        let Some((before_at, _)) = token.rsplit_once('@') else {
            continue;
        };
        // Instance diagnostics may cut a password at a slash. Recover up to the
        // only remaining @ if a colon precedes it. Compute both limits once
        // per token, even when it contains thousands of candidate authorities.
        let cut = instance_written
            .then(|| {
                let first = before_at.rfind('@').map_or(0, |at| at.saturating_add(1));
                before_at.rfind(':').map(|colon| first..=colon)
            })
            .flatten();
        for (slashes, _) in token.match_indices("//") {
            // Instance diagnostics also recognize bare // anywhere in a token.
            // In a field, a doubled path separator does not introduce a new
            // authority. A scheme, a token boundary or a delimiter does.
            if !instance_written
                && slashes != 0
                && !token.get(..slashes).is_some_and(|prefix| {
                    prefix.ends_with([':', '=', '(', '[', '{', '<', '"', '\'', '`', ',', ';'])
                })
            {
                continue;
            }
            let start = slashes.saturating_add(2);
            let rest = token.get(start..).unwrap_or_default();
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let end = authority
                .rfind('@')
                .map(|at| start.saturating_add(at))
                .or_else(|| cut.as_ref()?.contains(&start).then_some(before_at.len()));
            if let Some(end) = end {
                masks.push(range.start.saturating_add(start)..range.start.saturating_add(end));
            }
        }
    }
}

/// Marks query values without changing names, escapes, flags or fragments.
pub(super) fn mask_query(url: &str, offset: usize, masks: &mut Vec<Range<usize>>) {
    let before_fragment = url.split_once('#').map_or(url, |(prefix, _)| prefix);
    let (path, query) = before_fragment
        .split_once('?')
        .map_or((before_fragment, None), |(path, query)| (path, Some(query)));
    if let Some(query) = query {
        let mut start = offset.saturating_add(path.len()).saturating_add(1);
        for pair in query.split('&') {
            let end = start.saturating_add(pair.len());
            if let Some((_, value)) = pair.split_once('=') {
                masks.push(end.saturating_sub(value.len())..end);
            }
            start = end.saturating_add(1);
        }
    }
}
