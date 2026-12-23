//! Masks credentials in free text.
//!
//! Each rule reads every byte of the text a bounded number of times, so
//! redaction is linear in the length of the text, and text that no rule can
//! touch is returned without being copied.

use std::borrow::Cow;
use std::ops::Range;

use super::url::{contains_http_scheme_marker, http_urls, mask_authorities, mask_query};
use super::{
    MASKED_VALUE, decode_percent_escapes, is_sensitive_free_text_key, percent_decoded,
    percent_escape_at, starts_with_ignore_ascii_case,
};

/// Returns whether some free-text rule may mask part of `text`.
fn may_hold_credentials(text: &str) -> bool {
    text.contains(['@', '%']) || contains_key_word(text)
}

/// The words, in lower case, one of which every sensitive key and header
/// name holds once `-` and `_` are removed, each packed by
/// [`pack_key_word`].
const KEY_WORDS: [(u128, u128); 9] = [
    pack_key_word(b"key"),
    pack_key_word(b"pass"),
    pack_key_word(b"secret"),
    pack_key_word(b"token"),
    pack_key_word(b"authorization"),
    pack_key_word(b"credential"),
    pack_key_word(b"cookie"),
    pack_key_word(b"pwd"),
    pack_key_word(b"signature"),
];

/// Packs up to 16 bytes into the low bytes of a `u128`, last byte lowest,
/// with the mask that covers them.
const fn pack_key_word(word: &[u8]) -> (u128, u128) {
    let mut packed = 0_u128;
    let mut mask = 0_u128;
    let mut rest = word;
    while let [byte, after @ ..] = rest {
        packed = packed.wrapping_shl(8) | *byte as u128;
        mask = mask.wrapping_shl(8) | 0xff;
        rest = after;
    }
    (packed, mask)
}

/// Returns whether `text`, with `-` and `_` removed and in lower case, holds one of
/// the [`KEY_WORDS`].
///
/// The last 16 bytes read are kept in a `u128`, so each byte is compared
/// once against each word.
fn contains_key_word(text: &str) -> bool {
    let mut window = 0_u128;
    for &byte in text.as_bytes() {
        if is_part_separator(byte) {
            continue;
        }
        window = window.wrapping_shl(8) | u128::from(byte.to_ascii_lowercase());
        if KEY_WORDS.iter().any(|&(word, mask)| window & mask == word) {
            return true;
        }
    }
    false
}

/// Returns whether `byte` separates the parts of a compound key: `-` or `_`.
pub(super) const fn is_part_separator(byte: u8) -> bool {
    matches!(byte, b'-' | b'_')
}

/// Redacts instance-authored text: applies keyword, header, embedded-JSON,
/// percent-encoded, and URL rules when credentials may be present, or falls back
/// to embedded HTTP(S) query masking otherwise.
pub(super) fn mask_instance_text(text: &str, mut masks: Vec<Range<usize>>) -> Cow<'_, str> {
    if may_hold_credentials(text) {
        return mask_with_keywords(text, masks, false);
    }
    super::mask_embedded_queries(text, &mut masks);
    apply_masks(text, masks)
}

/// Redacts an instance log while preserving `SABnzbd`'s abbreviated `<HASH>` +
/// 7-character key tails.
pub(super) fn mask_log(text: &str, masks: Vec<Range<usize>>) -> Cow<'_, str> {
    mask_with_keywords(text, masks, true)
}

/// Marks keyword spans on the original bytes alongside field and URL masks.
/// A URL is both a token and part of any token glued before it, so that
/// `token=https://...` masks the whole value. Only the longest glued token
/// at each start needs scanning.
fn mask_with_keywords(
    text: &str,
    mut masks: Vec<Range<usize>>,
    keep_log_key_tails: bool,
) -> Cow<'_, str> {
    let mut tokens = Vec::new();
    let mut glued_token: Option<Range<usize>> = None;
    let mut token_start = 0;
    let mut offset = 0;
    for url in http_urls(text) {
        let prefix = text.get(offset..url.start).unwrap_or_default();
        push_whitespace_tokens(offset, prefix, &mut tokens, &mut token_start);
        if token_start < url.start {
            match &mut glued_token {
                Some(glued) if glued.start == token_start => glued.end = url.end,
                _ => tokens.extend(glued_token.replace(token_start..url.end)),
            }
        }
        if let Some(value) = text.get(url.clone()) {
            mask_query(value, url.start, &mut masks);
        }
        offset = url.end;
        tokens.push(url);
    }
    push_whitespace_tokens(
        offset,
        text.get(offset..).unwrap_or_default(),
        &mut tokens,
        &mut token_start,
    );
    tokens.extend(glued_token);

    for token in tokens {
        mask_token_values(text, token, &mut masks);
    }
    let words = whitespace_tokens(text);
    mask_values_after_key_tokens(text, &words, &mut masks, keep_log_key_tails);
    mask_authorities(text, words.iter().cloned(), true, &mut masks);
    mask_embedded_json_values(text, &mut masks);
    mask_percent_decoded_tokens(text, &words, &mut masks);
    apply_masks(text, masks)
}

/// Marks, in each token that holds percent-encoded structure, the values its
/// percent-decoded form would have masked.
///
/// A whitespace token holding `%3A%2F%2F` (an encoded `://`), `%26`, `%3D` or
/// `%3F`, in any case, may carry a whole encoded URL or query, as in
/// `?url=https%3A%2F%2Fh%2Fdl%3Fapikey%3Dtok`. Its decoded form goes
/// through the pair, path, header, user-information and embedded-JSON rules,
/// and each span they mask is mapped back to the bytes of the original that
/// encode it. When the decoded bytes are not UTF-8, the whole token is masked
/// if any rule masks the lossily decoded form. Decoding is done once, so a
/// doubly encoded value (`%253D`) is read with one level of encoding left.
fn mask_percent_decoded_tokens(text: &str, tokens: &[Range<usize>], masks: &mut Vec<Range<usize>>) {
    for token in tokens {
        let Some(original) = text.get(token.clone()) else {
            continue;
        };
        if !holds_encoded_structure(original) {
            continue;
        }
        let (decoded, starts) = percent_decoded_with_offsets(original);
        match String::from_utf8(decoded) {
            Ok(decoded) => {
                for mask in rule_masks(&decoded) {
                    let start = starts.get(mask.start).copied().unwrap_or(original.len());
                    let end = starts.get(mask.end).copied().unwrap_or(original.len());
                    masks.push(token.start.saturating_add(start)..token.start.saturating_add(end));
                }
            }
            Err(error) => {
                if !rule_masks(&String::from_utf8_lossy(error.as_bytes())).is_empty() {
                    masks.push(token.clone());
                }
            }
        }
    }
}

/// Returns whether `token` holds `%3A%2F%2F`, `%26`, `%3D` or `%3F`, in any case.
fn holds_encoded_structure(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.windows(3).any(|window| {
        matches!(
            window,
            [b'%', b'2', b'6'] | [b'%', b'3', b'D' | b'd' | b'F' | b'f']
        )
    }) || bytes
        .windows(9)
        .any(|window| window.eq_ignore_ascii_case(b"%3A%2F%2F"))
}

/// Decodes every `%` escape in `text`, returning the bytes and, for each
/// decoded byte and one past the last, where it starts in `text`.
fn percent_decoded_with_offsets(text: &str) -> (Vec<u8>, Vec<usize>) {
    let mut starts = Vec::with_capacity(text.len().saturating_add(1));
    let decoded = decode_percent_escapes(text, |start| starts.push(start));
    starts.push(text.len());
    (decoded, starts)
}

/// The spans that the pair, path, header, user-information and
/// embedded-JSON rules mask in `text`, read as whitespace-separated tokens.
fn rule_masks(text: &str) -> Vec<Range<usize>> {
    let tokens = whitespace_tokens(text);
    let mut masks = Vec::new();
    for token in &tokens {
        mask_token_values(text, token.clone(), &mut masks);
    }
    mask_values_after_key_tokens(text, &tokens, &mut masks, false);
    mask_authorities(text, tokens, true, &mut masks);
    mask_embedded_json_values(text, &mut masks);
    masks
}

/// Records token ranges in a prefix between URLs and tracks the start of
/// the current whitespace-delimited token across URL boundaries.
fn push_whitespace_tokens(
    offset: usize,
    value: &str,
    tokens: &mut Vec<Range<usize>>,
    token_start: &mut usize,
) {
    let mut start = None;
    for (index, character) in value.char_indices() {
        if character.is_whitespace() {
            let after = offset
                .saturating_add(index)
                .saturating_add(character.len_utf8());
            *token_start = after;
            if let Some(start) = start.take() {
                tokens.push(start..offset.saturating_add(index));
            }
        } else if start.is_none() {
            start = Some(offset.saturating_add(index));
        }
    }
    if let Some(start) = start {
        tokens.push(start..offset.saturating_add(value.len()));
    }
}

/// Finds the byte ranges of the whitespace-separated tokens in `value`.
pub(super) fn whitespace_tokens(value: &str) -> Vec<Range<usize>> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (index, character) in value.char_indices() {
        if character.is_whitespace() {
            if let Some(start) = start.take() {
                tokens.push(start..index);
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(start) = start {
        tokens.push(start..value.len());
    }
    tokens
}

/// Marks the values of the sensitive pairs and path segments in one token.
fn mask_token_values(text: &str, token: Range<usize>, masks: &mut Vec<Range<usize>>) {
    let Some(value) = text.get(token.clone()) else {
        return;
    };
    let pairs = sensitive_pair_values(value);
    let mut token_masks = sensitive_path_values(value, &pairs);
    token_masks.extend(pairs.into_iter().map(|pair| pair.value));
    masks.extend(
        token_masks.into_iter().map(|mask| {
            mask.start.saturating_add(token.start)..mask.end.saturating_add(token.start)
        }),
    );
}

/// The value of a sensitive pair in a token.
struct PairValue {
    value: Range<usize>,
    /// Whether a pair after a `?` or `&` has its value ended by the `&` of
    /// the next pair, as the query rules end it.
    ends_at_next_pair: bool,
}

/// Finds the values of the sensitive `key=value` pairs in a token.
///
/// A key is one of the token's [`free_text_keys`] that matches a sensitive
/// key, so it starts the token or follows a `?`, `&`, `;`, `(`, `,`, `#` or
/// any other character that cannot be part of a key. A key followed by `=`,
/// `:=` or `%3D` may also be an `Authorization` header name, as in
/// `?authorization=Bearer%20x`. One `'`, `` ` `` or `"` may close the key
/// before its separator, as in `` `password`=x ``. The separator is `=` or
/// `:=`, or `:` when a value follows it and no `?`, `&` or `;` introduced the
/// key, as in `apikey:value`; `%3D` and `%3A` act as `=` and `:`. The value,
/// which may be empty, runs to the next `&` or `#`, so a `?` inside it is
/// masked with it. Only a pair introduced by a `;` that is not part of
/// `&amp;` has its value end at the next `;` too. A value that runs to the
/// end of the token leaves a `)`, `]` or `}` ending the token visible when
/// the key follows the matching opener, as in `foo(apikey=********)`.
///
/// Keys come in order, so the value ends and the brackets before each key
/// are found by scans that only move forward.
fn sensitive_pair_values(token: &str) -> Vec<PairValue> {
    let quotes = QuoteCounts::new(token);
    let mut values = Vec::new();
    let mut query_value_end = NextByte::new(token, b"&#");
    let mut semicolon_value_end = NextByte::new(token, b"&;#");
    let mut brackets = BracketCounts::default();
    for key in free_text_keys(token) {
        let (Some(before_key), Some(after_key)) = (token.get(..key.start), token.get(key.end..))
        else {
            continue;
        };
        let quote_len = usize::from(after_key.starts_with(['\'', '`', '"']));
        let Some((separator, separator_len)) =
            after_key.get(quote_len..).and_then(leading_separator)
        else {
            continue;
        };
        let separator_len = separator_len.saturating_add(quote_len);
        let introducer = before_key.chars().next_back();
        let value_follows = after_key.len() > separator_len;
        let separated = match separator {
            Separator::Equals => true,
            Separator::ColonEquals => value_follows,
            Separator::Colon => value_follows && !matches!(introducer, Some('?' | '&' | ';')),
        };
        let key_text = token.get(key.clone()).unwrap_or_default();
        let sensitive = is_sensitive_free_text_key(key_text)
            || (!matches!(separator, Separator::Colon)
                && is_authorization_name(&percent_decoded(key_text)));
        if !separated || !sensitive {
            continue;
        }
        let value_start = key.end.saturating_add(separator_len);
        let introduced_by_semicolon = introducer == Some(';') && !before_key.ends_with("&amp;");
        let value_end = if introduced_by_semicolon {
            semicolon_value_end.at_or_after(value_start)
        } else {
            query_value_end.at_or_after(value_start)
        };
        let ends_at_next_pair = matches!(introducer, Some('?' | '&'))
            && token
                .get(value_end..)
                .is_some_and(|rest| rest.starts_with('&'));
        let value = if value_end == token.len() {
            without_closing_bracket(token, value_start..value_end, |opener, closer| {
                brackets.advance(token, key.start);
                brackets.is_open(opener, closer)
            })
        } else {
            value_start..value_end
        };
        let value = if quote_len == 1 {
            unquoted(token, value, &quotes)
        } else {
            value
        };
        values.push(PairValue {
            value,
            ends_at_next_pair,
        });
    }
    values
}

/// Finds the first of a set of ASCII bytes at or after a position, for
/// positions that do not decrease, reading each byte at most once.
struct NextByte<'text> {
    text: &'text [u8],
    bytes: &'static [u8],
    /// The position searched from last and the first match at or after it,
    /// or the text's length.
    last: Option<(usize, usize)>,
}

impl<'text> NextByte<'text> {
    const fn new(text: &'text str, bytes: &'static [u8]) -> Self {
        Self {
            text: text.as_bytes(),
            bytes,
            last: None,
        }
    }

    /// Finds the first of the bytes at or after `position`, or the text's length.
    fn at_or_after(&mut self, position: usize) -> usize {
        if let Some((from, found)) = self.last
            && (from..=found).contains(&position)
        {
            return found;
        }
        let found = self
            .text
            .get(position..)
            .and_then(|rest| rest.iter().position(|byte| self.bytes.contains(byte)))
            .map_or(self.text.len(), |offset| position.saturating_add(offset));
        self.last = Some((position, found));
        found
    }
}

/// Counts the brackets in a prefix of a token that only grows.
#[derive(Default)]
struct BracketCounts {
    /// The length of the prefix counted so far.
    counted: usize,
    /// The counts of `(`, `)`, `[`, `]`, `{` and `}`.
    counts: [usize; 6],
}

impl BracketCounts {
    const BRACKETS: [u8; 6] = *b"()[]{}";

    /// Counts the brackets of `token` up to `end`; a smaller `end` than
    /// before recounts from the start.
    fn advance(&mut self, token: &str, end: usize) {
        if end < self.counted {
            *self = Self::default();
        }
        for &byte in token.as_bytes().get(self.counted..end).unwrap_or_default() {
            if let Some(index) = Self::BRACKETS.iter().position(|&bracket| bracket == byte)
                && let Some(count) = self.counts.get_mut(index)
            {
                *count = count.saturating_add(1);
            }
        }
        self.counted = end;
    }

    /// Returns whether the counted prefix opens more `opener`s than it closes `closer`s.
    fn is_open(&self, opener: char, closer: char) -> bool {
        self.count(opener) > self.count(closer)
    }

    fn count(&self, bracket: char) -> usize {
        Self::BRACKETS
            .iter()
            .position(|&byte| char::from(byte) == bracket)
            .and_then(|index| self.counts.get(index))
            .copied()
            .unwrap_or_default()
    }
}

/// Returns whether `byte` can be part of a free-text key: an ASCII letter or digit,
/// `-` or `_`.
const fn is_key_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
}

/// The length of the key character at `index` of `bytes`: 1 for a key byte,
/// 3 for a `%` escape that decodes to one, as in `api%5Fkey`, and 0 for
/// anything else, so `%3D` ends a key.
fn key_character_len(bytes: &[u8], index: usize) -> usize {
    match bytes.get(index) {
        Some(&byte) if is_key_byte(byte) => 1,
        Some(b'%') if percent_escape_at(bytes, index).is_some_and(is_key_byte) => 3,
        _ => 0,
    }
}

/// Finds the keys in a token: each run of key characters, which starts the
/// token or follows a character that cannot be part of a key, so a key is
/// never matched from the middle of a word.
fn free_text_keys(token: &str) -> impl Iterator<Item = Range<usize>> {
    let bytes = token.as_bytes();
    let mut index = 0;
    std::iter::from_fn(move || {
        while index < bytes.len() && key_character_len(bytes, index) == 0 {
            // A whole `%` escape is skipped, so the hex digits of `%3F` never
            // stick to the key after them.
            let skipped = if percent_escape_at(bytes, index).is_some() {
                3
            } else {
                1
            };
            index = index.saturating_add(skipped);
        }
        if index >= bytes.len() {
            return None;
        }
        let start = index;
        loop {
            let len = key_character_len(bytes, index);
            if len == 0 {
                break;
            }
            index = index.saturating_add(len);
        }
        Some(start..index)
    })
}

/// Finds where the key that ends `text` starts, or `text.len()` when no key
/// character ends it.
fn trailing_key_start(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut start = bytes.len();
    loop {
        if let Some(escape) = start.checked_sub(3)
            && percent_escape_at(bytes, escape).is_some_and(is_key_byte)
        {
            start = escape;
            continue;
        }
        match start.checked_sub(1) {
            Some(before)
                if bytes.get(before).copied().is_some_and(is_key_byte)
                    && !is_inside_escape(bytes, before) =>
            {
                start = before;
            }
            _ => return start,
        }
    }
}

/// Returns whether the byte at `index` is a hex digit of a `%` escape, which
/// [`trailing_key_start`] only reaches for an escape that decodes to a
/// character that cannot be part of a key, so the key ends there.
fn is_inside_escape(bytes: &[u8], index: usize) -> bool {
    [1, 2].into_iter().any(|back| {
        index
            .checked_sub(back)
            .is_some_and(|escape| percent_escape_at(bytes, escape).is_some())
    })
}

/// `text` without one closing `'`, `` ` `` or `"`, so a quoted key such as
/// `'token'` is found by [`trailing_key_start`].
fn strip_closing_quote(text: &str) -> &str {
    text.strip_suffix(['\'', '`', '"']).unwrap_or(text)
}

/// A value separator after a free-text key.
#[derive(Clone, Copy)]
enum Separator {
    /// `=`, or its percent-encoded form `%3D`.
    Equals,
    /// `:`, or its percent-encoded form `%3A`.
    Colon,
    /// `:=`.
    ColonEquals,
}

/// Reads the value separator that starts `text`, and its length in bytes.
///
/// `%3D` and `%3A`, in any case, act as `=` and `:`.
fn leading_separator(text: &str) -> Option<(Separator, usize)> {
    if text.starts_with(":=") {
        Some((Separator::ColonEquals, 2))
    } else if text.starts_with('=') {
        Some((Separator::Equals, 1))
    } else if text.starts_with(':') {
        Some((Separator::Colon, 1))
    } else if starts_with_ignore_ascii_case(text, "%3D") {
        Some((Separator::Equals, 3))
    } else if starts_with_ignore_ascii_case(text, "%3A") {
        Some((Separator::Colon, 3))
    } else {
        None
    }
}

/// Finds where a `:`, `:=`, `=`, `%3A` or `%3D` separator that ends `token`
/// starts.
fn trailing_separator_start(token: &str) -> Option<usize> {
    [":=", ":", "=", "%3A", "%3D"]
        .into_iter()
        .find_map(|separator| {
            let start = token.len().checked_sub(separator.len())?;
            token
                .get(start..)?
                .eq_ignore_ascii_case(separator)
                .then_some(start)
        })
}

/// Leaves a `)`, `]` or `}` that ends `value` outside it when `is_open`
/// says that the text before the value's key, in the key's token, holds an
/// opener that it has not closed.
fn without_closing_bracket(
    text: &str,
    value: Range<usize>,
    is_open: impl FnOnce(char, char) -> bool,
) -> Range<usize> {
    let Some(closer) = text
        .get(value.clone())
        .and_then(|value| value.chars().next_back())
    else {
        return value;
    };
    let opener = match closer {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        _ => return value,
    };
    if is_open(opener, closer) {
        value.start..value.end.saturating_sub(closer.len_utf8())
    } else {
        value
    }
}

/// Returns whether `before_key` opens more `opener`s than it closes `closer`s.
fn opens(before_key: &str) -> impl FnOnce(char, char) -> bool {
    move |opener, closer| before_key.matches(opener).count() > before_key.matches(closer).count()
}

/// Finds the path segments that follow a sensitive path segment in a token.
///
/// Segments end at `/`, `?` and `#`, so the rule applies after a `?` or a
/// `#` too. The first non-empty segment after a sensitive segment and its
/// `/` is masked, so empty segments as in `token//value` are skipped, and a
/// masked segment that is itself a sensitive key name masks the segment
/// after it in turn. A segment is sensitive when it is a sensitive key or a
/// compound or header name ending in one, as in
/// [`is_sensitive_free_text_key`]. A masked segment holding an `http:` or
/// `https:` marker masks the rest of the token. When the sensitive
/// segment ends the value of a `?` or `&` pair and an `&key=` pair follows,
/// the mask runs from that pair's value to the end of the path segment, so
/// the pair's key stays visible: `a&apikey=k/token/&x=S&t=1` becomes
/// `a&apikey=********&x=********`.
fn sensitive_path_values(token: &str, pairs: &[PairValue]) -> Vec<Range<usize>> {
    let mut values = Vec::new();
    let mut next_pair_starts = pairs
        .iter()
        .filter(|pair| pair.ends_at_next_pair)
        .map(|pair| pair.value.end)
        .collect::<Vec<_>>();
    next_pair_starts.sort_unstable();
    let mut follows_sensitive_segment = false;
    let mut start = 0;
    let delimiters = token
        .match_indices(['/', '?', '#'])
        .chain(std::iter::once((token.len(), "")));
    for (end, delimiter) in delimiters {
        let segment = token.get(start..end).unwrap_or_default();
        if follows_sensitive_segment && !segment.is_empty() {
            if contains_http_scheme_marker(segment) {
                values.push(start..token.len());
                break;
            }
            let starts_next_pair = next_pair_starts.binary_search(&start).is_ok();
            let value_start = starts_next_pair
                .then(|| leading_pair_value_start(segment))
                .flatten()
                .map_or(start, |offset| start.saturating_add(offset));
            values.push(value_start..end);
        }
        follows_sensitive_segment = delimiter == "/"
            && (is_sensitive_free_text_key(segment)
                || (follows_sensitive_segment && segment.is_empty()));
        start = end.saturating_add(delimiter.len());
    }
    values
}

/// Finds where the value starts in a segment that begins with an `&key=` pair.
fn leading_pair_value_start(segment: &str) -> Option<usize> {
    let pair = segment.strip_prefix('&')?;
    let separator = pair.find(['=', '&', ';'])?;
    pair.get(separator..)?
        .starts_with('=')
        .then(|| separator.saturating_add(2))
}

/// Marks the values after sensitive keys, `Authorization` headers and
/// `Cookie` headers that whitespace separates from their key.
///
/// See [`value_after_key_token`] and [`header_credentials`].
fn mask_values_after_key_tokens(
    text: &str,
    tokens: &[Range<usize>],
    masks: &mut Vec<Range<usize>>,
    keep_log_key_tails: bool,
) {
    let mut lines = LineMasks::new(text);
    let quotes = QuoteCounts::new(text);
    for index in 0..tokens.len() {
        masks.extend(value_after_key_token(
            text,
            tokens,
            index,
            &quotes,
            keep_log_key_tails,
        ));
        masks.extend(header_credentials(text, tokens, index, &mut lines, &quotes));
    }
}

/// The line breaks of a text and the end of the last value masked to the
/// end of its line, so values masked that way never overlap.
struct LineMasks {
    /// The position of every line break in the text, in order.
    breaks: Vec<usize>,
    /// The end of the last value masked to the end of its line.
    masked_to: usize,
}

impl LineMasks {
    /// Finds the line breaks of `text`; nothing is masked yet.
    fn new(text: &str) -> Self {
        let breaks = text
            .char_indices()
            .filter(|&(_, character)| is_line_break(character))
            .map(|(index, _)| index)
            .collect();
        Self {
            breaks,
            masked_to: 0,
        }
    }

    /// The range from `start` to the end of its line, as [`to_line_end`]
    /// finds it, and moves `masked_to` to its end. `None` when `start` is
    /// already inside a value masked this way.
    fn rest_of_line(&mut self, text: &str, start: usize) -> Option<Range<usize>> {
        (start >= self.masked_to).then(|| {
            let value = to_line_end(text, &self.breaks, start);
            self.masked_to = value.end;
            value
        })
    }
}

/// Returns whether `character` ends a line.
const fn is_line_break(character: char) -> bool {
    matches!(
        character,
        '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// Finds the value in the token after a sensitive key token and its separator.
///
/// The key ends the token and starts it or follows a character that cannot
/// be part of a key, as in [`free_text_keys`], and may be closed by one
/// quote, as in `'token':`. The token after a `key:`, `key=` or `key:=`
/// token, such as `apikey:`, `X-Api-Key:` or `(apikey:`, is masked. When a
/// key token is followed by a token starting with `=`, `:` or `:=`, the value
/// after that separator is masked, as in `apikey =value`, or the token after
/// a lone separator, as in `apikey := value`. `%3D` and `%3A` act as `=` and
/// `:`. A `)`, `]` or `}` ending the value stays visible when the key follows
/// the matching opener, as in `(apikey: ********)`.
fn value_after_key_token(
    text: &str,
    tokens: &[Range<usize>],
    index: usize,
    quotes: &QuoteCounts<'_>,
    keep_log_key_tails: bool,
) -> Option<Range<usize>> {
    let current = text.get(tokens.get(index)?.clone())?;
    let next = tokens.get(index.saturating_add(1))?;
    let (key, value) = if let Some(separator_start) = trailing_separator_start(current) {
        (current.get(..separator_start)?, next.clone())
    } else {
        let (_, separator_len) = leading_separator(text.get(next.clone())?)?;
        let value = if separator_len == next.len() {
            tokens.get(index.saturating_add(2))?.clone()
        } else {
            next.start.saturating_add(separator_len)..next.end
        };
        (current, value)
    };
    let key = strip_closing_quote(key);
    let key_start = trailing_key_start(key);
    let name = key.get(key_start..)?;
    if !is_sensitive_free_text_key(name) {
        return None;
    }
    // SABnzbd writes these already abbreviated config values into its log.
    if keep_log_key_tails && matches!(name, "api_key" | "nzb_key") {
        let tail = text.get(value.clone())?.strip_prefix("<HASH>");
        if tail.is_some_and(|tail| tail.chars().count() == 7) {
            return None;
        }
    }
    Some(unquoted(
        text,
        without_closing_bracket(text, value, opens(key.get(..key_start)?)),
        quotes,
    ))
}

/// Narrows `value` to the inside of its quotes, so a quoted value masks as
/// `"********"`.
///
/// After an opening `'`, `` ` `` or `"`, the value narrows to the text before
/// the first of the same quote that is not escaped, but only when that quote
/// ends the value or is followed only by `,`, `;`, `}`, `]` or `)`; otherwise,
/// as in `'abc'def` or `"S1","token":"S2"`, the whole value stays masked. An
/// unterminated quoted value is masked from after its opening quote.
/// Without an opening quote, a closing quote that ends the value, possibly
/// followed by `,` or `;`, is left out together with them when the value
/// holds an odd number of that quote, so it closes a string opened before
/// the value, as in `S"` from `"Bearer S"`, rather than one inside it, as in
/// `response="S"`. Otherwise the value is kept whole, trailing `,` and `;`
/// included. `quotes` counts the quotes of `text`, so the parity costs the
/// same whatever the value's length.
fn unquoted(text: &str, value: Range<usize>, quotes: &QuoteCounts<'_>) -> Range<usize> {
    let Some(content) = text.get(value.clone()) else {
        return value;
    };
    if let Some(quote) = content
        .chars()
        .next()
        .filter(|&c| matches!(c, '\'' | '`' | '"'))
    {
        let inner = content.get(1..).unwrap_or_default();
        let start = value.start.saturating_add(1);
        return match closing_quote(inner, quote) {
            Some(end) => {
                let after = inner.get(end.saturating_add(1)..).unwrap_or_default();
                if after
                    .chars()
                    .all(|character| matches!(character, ',' | ';' | '}' | ']' | ')'))
                {
                    start..start.saturating_add(end)
                } else {
                    value
                }
            }
            None => start..value.end,
        };
    }
    let before_separators = content.trim_end_matches([',', ';']);
    let separators_start = value.start.saturating_add(before_separators.len());
    match before_separators.chars().next_back() {
        Some(quote @ ('\'' | '`' | '"'))
            if quotes.count(quote, value.start..separators_start) % 2 == 1 =>
        {
            value.start
                ..value
                    .start
                    .saturating_add(before_separators.len().saturating_sub(1))
        }
        _ => value,
    }
}

/// On 64-bit targets, 64-byte blocks use 24 bytes of counts per block and
/// limit the scan at each range endpoint to 63 bytes.
const QUOTE_BLOCK_SIZE: usize = 64;

/// Running counts of `'`, `` ` `` and `"` in a text, so the number of each in
/// any range is found in constant time.
struct QuoteCounts<'a> {
    /// Original bytes for counts between block boundaries.
    bytes: &'a [u8],
    /// Counts preceding each block boundary, including position zero if any quotes exist.
    blocks: Vec<[usize; 3]>,
}

impl<'a> QuoteCounts<'a> {
    /// The quotes ever counted, in the order of the counts.
    const QUOTES: [u8; 3] = *b"'`\"";

    /// Counts the quotes of `text` once. A text without quotes keeps no
    /// counts at all.
    fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        if !bytes.iter().any(|byte| Self::QUOTES.contains(byte)) {
            return Self {
                bytes,
                blocks: Vec::new(),
            };
        }
        let mut blocks = Vec::with_capacity((bytes.len() / QUOTE_BLOCK_SIZE).saturating_add(1));
        let mut running = [0_usize; 3];
        blocks.push(running);
        for block in bytes.as_chunks::<QUOTE_BLOCK_SIZE>().0 {
            for byte in block {
                if let Some(count) = Self::QUOTES
                    .iter()
                    .position(|quote| quote == byte)
                    .and_then(|index| running.get_mut(index))
                {
                    *count = count.saturating_add(1);
                }
            }
            blocks.push(running);
        }
        Self { bytes, blocks }
    }

    /// How many `quote`s the byte range `range` of the text holds.
    fn count(&self, quote: char, range: Range<usize>) -> usize {
        let Some(index) = Self::QUOTES
            .iter()
            .position(|&candidate| char::from(candidate) == quote)
        else {
            return 0;
        };
        let at = |position: usize| {
            let block = position / QUOTE_BLOCK_SIZE;
            let prefix = self.blocks.get(block)?.get(index)?;
            let start = position.saturating_sub(position % QUOTE_BLOCK_SIZE);
            let tail = self.bytes.get(start..position)?;
            let extra = tail
                .iter()
                .filter(|&&byte| char::from(byte) == quote)
                .count();
            Some(prefix.saturating_add(extra))
        };
        at(range.end)
            .unwrap_or_default()
            .saturating_sub(at(range.start).unwrap_or_default())
    }
}

/// A header whose value is a credential.
#[derive(Clone, Copy)]
enum CredentialHeader {
    /// `Authorization` or `Proxy-Authorization`: a scheme, then credentials.
    Authorization,
    /// `Cookie` or `Set-Cookie`: credentials only.
    Cookie,
}

pub(super) const AUTHORIZATION_NAMES: &[&str] = &["Authorization", "Proxy-Authorization"];
pub(super) const COOKIE_NAMES: &[&str] = &["Cookie", "Set-Cookie"];

/// The credential header `name` names, compared in any case after percent
/// decoding.
fn credential_header(name: &str) -> Option<CredentialHeader> {
    let name = percent_decoded(name);
    if is_authorization_name(&name) {
        Some(CredentialHeader::Authorization)
    } else if COOKIE_NAMES
        .iter()
        .any(|header| name.eq_ignore_ascii_case(header))
    {
        Some(CredentialHeader::Cookie)
    } else {
        None
    }
}

/// Finds the credentials after an `Authorization`, `Proxy-Authorization`,
/// `Cookie` or `Set-Cookie` header name.
///
/// The name matches in any case and starts a word, as a key does in
/// [`free_text_keys`], and may be closed by one quote. Its separator, `:`,
/// `=`, `:=`, `%3A` or `%3D`, may have whitespace on either side or be glued
/// to the next word, as in `Authorization:Bearer` or `Authorization=Bearer`.
///
/// After a `Cookie` or `Set-Cookie` name, everything from the next word to
/// the end of its line is masked. After an `Authorization` name, the next
/// word is a scheme when it is made only of ASCII letters and another token
/// follows it on the same line: the scheme stays visible. After a `Bearer`
/// scheme the token that follows is masked; after any other scheme, such as
/// `Basic` or `Digest`, everything after the scheme to the end of its line
/// is. When the next word is not a scheme, as in `AWS4-HMAC-SHA256` or a
/// bare credential, everything from it to the end of its line is masked, and
/// so is the next token when it starts a later line. So
/// `Authorization: Bearer: value` masks both, and so does
/// `Authorization: Bearer` with `value` on the next line. A query parameter
/// such as `?authorization=Bearer` is left to the pair rules unless another
/// token follows it on the same line, as in `?authorization=Bearer tok`.
///
/// A value masked to the end of its line moves `lines` past its end, and a
/// later one that would start before it is already inside it and is
/// skipped, so those values never overlap and the work stays linear.
fn header_credentials(
    text: &str,
    tokens: &[Range<usize>],
    index: usize,
    lines: &mut LineMasks,
    quotes: &QuoteCounts<'_>,
) -> Vec<Range<usize>> {
    let Some(HeaderWord {
        header,
        before_name,
        word,
        word_token,
        query,
    }) = header_word(text, tokens, index)
    else {
        return Vec::new();
    };
    let word = unquoted(text, word, quotes);
    let follow = tokens.get(word_token.saturating_add(1)).cloned();
    let follows_on_the_same_line = follow.as_ref().is_some_and(|follow| {
        !text
            .get(word.end..follow.start)
            .is_some_and(|gap| gap.contains(is_line_break))
    });
    if query && !follows_on_the_same_line {
        // The pair rules already mask the whole query value.
        return Vec::new();
    }
    let word_text = text.get(word.clone()).unwrap_or_default();
    let scheme = follows_on_the_same_line
        && word_text
            .chars()
            .all(|character| character.is_ascii_alphabetic());
    let mut credentials = Vec::new();
    match header {
        CredentialHeader::Cookie => credentials.extend(lines.rest_of_line(text, word.start)),
        CredentialHeader::Authorization if scheme => {
            if let Some(follow) = follow {
                if word_text.eq_ignore_ascii_case("Bearer") {
                    credentials.push(follow);
                } else {
                    credentials.extend(lines.rest_of_line(text, follow.start));
                }
            }
        }
        CredentialHeader::Authorization => {
            credentials.extend(lines.rest_of_line(text, word.start));
            if !follows_on_the_same_line {
                credentials.extend(follow);
            }
        }
    }
    if let Some(last) = credentials.pop() {
        credentials.push(unquoted(
            text,
            without_closing_bracket(text, last, opens(before_name)),
            quotes,
        ));
    }
    credentials
}

/// The range from `start` to the end of its line, without trailing
/// whitespace. A following line that starts with a space or a tab folds the
/// header onto it, as in HTTP/1.1 and email headers, so the range runs on to
/// the end of that line too. `line_breaks` holds the position of every line
/// break in `text`, in order.
fn to_line_end(text: &str, line_breaks: &[usize], start: usize) -> Range<usize> {
    let mut next_break = line_breaks.partition_point(|&line_break| line_break < start);
    let end = loop {
        let Some(&line_break) = line_breaks.get(next_break) else {
            break text.len();
        };
        let after_break = text.get(line_break..).unwrap_or_default();
        let next_line = after_break.strip_prefix("\r\n").unwrap_or_else(|| {
            let mut characters = after_break.chars();
            characters.next();
            characters.as_str()
        });
        if !next_line.starts_with([' ', '\t']) {
            break line_break;
        }
        let next_line_start = text.len().saturating_sub(next_line.len());
        next_break = line_breaks.partition_point(|&position| position < next_line_start);
    };
    let kept = text.get(start..end).map_or(0, |line| line.trim_end().len());
    start..start.saturating_add(kept)
}

/// Finds the word after a credential header name in token `index`.
///
/// Returns the header, the token's text before the name, the word's range
/// and the index of the token that the word ends.
fn header_word<'text>(
    text: &'text str,
    tokens: &[Range<usize>],
    index: usize,
) -> Option<HeaderWord<'text>> {
    let token = tokens.get(index)?;
    let current = text.get(token.clone())?;
    let named_separator = current.char_indices().find_map(|(position, _)| {
        let (separator, separator_len) = leading_separator(current.get(position..)?)?;
        let name = strip_closing_quote(current.get(..position)?);
        let name_start = trailing_key_start(name);
        let introducer = name.get(..name_start)?.chars().next_back();
        let query = !matches!(separator, Separator::Colon) && matches!(introducer, Some('?' | '&'));
        let header = credential_header(name.get(name_start..)?)?;
        Some((
            header,
            name_start,
            token.start.saturating_add(position),
            separator_len,
            query,
        ))
    });
    let (header, name_start, separator, separator_len, separator_token, query) =
        if let Some((header, name_start, separator, separator_len, query)) = named_separator {
            (header, name_start, separator, separator_len, index, query)
        } else {
            let name = strip_closing_quote(current);
            let name_start = trailing_key_start(name);
            let header = credential_header(name.get(name_start..)?)?;
            let next_index = index.saturating_add(1);
            let next = tokens.get(next_index)?;
            let (_, separator_len) = leading_separator(text.get(next.clone())?)?;
            (
                header,
                name_start,
                next.start,
                separator_len,
                next_index,
                false,
            )
        };
    let separator_end = tokens.get(separator_token)?.end;
    let word_start = separator.saturating_add(separator_len);
    let (word, word_token) = if word_start < separator_end {
        (word_start..separator_end, separator_token)
    } else {
        let word_token = separator_token.saturating_add(1);
        (tokens.get(word_token)?.clone(), word_token)
    };
    Some(HeaderWord {
        header,
        before_name: current.get(..name_start)?,
        word,
        word_token,
        query,
    })
}

/// The word after a credential header name, found by [`header_word`].
struct HeaderWord<'text> {
    header: CredentialHeader,
    /// The text of the name's token before the name.
    before_name: &'text str,
    /// The range of the word after the separator.
    word: Range<usize>,
    /// The index of the token that the word ends.
    word_token: usize,
    /// Whether the name is a query parameter (`?authorization=`), whose
    /// value the pair rules mask.
    query: bool,
}

/// Returns whether `name` is `Authorization` or `Proxy-Authorization`, in any case.
pub(super) fn is_authorization_name(name: &str) -> bool {
    AUTHORIZATION_NAMES
        .iter()
        .any(|header| name.eq_ignore_ascii_case(header))
}

/// Marks the content of a quoted string after a quoted sensitive key in embedded JSON.
///
/// The key is a sensitive key, a compound or header name ending in one, or
/// an `Authorization` or `Proxy-Authorization` header name, quoted with `"`,
/// with `'` as in Python or JavaScript literals, or, for JSON escaped inside
/// a string, with `\"`. It is followed by optional whitespace, `:` and
/// optional whitespace, as in `{"apiKey": "value"}`, `{'token': 'value'}` or
/// `{\"apiKey\":\"value\"}`, and the string's whole content is masked. A `"`
/// or `'` string ends at the first quote that is not escaped and a `\"`
/// string at the next `\"`. An unterminated string is left as it is. The
/// text is not parsed, so values that are not strings are unchanged.
fn mask_embedded_json_values(text: &str, masks: &mut Vec<Range<usize>>) {
    mask_quoted_json_values(text, "\"", |content| closing_quote(content, '"'), masks);
    mask_quoted_json_values(text, "'", |content| closing_quote(content, '\''), masks);
    mask_quoted_json_values(text, "\\\"", |content| content.find("\\\""), masks);
}

fn mask_quoted_json_values(
    text: &str,
    quote: &str,
    closing_quote: impl Fn(&str) -> Option<usize>,
    masks: &mut Vec<Range<usize>>,
) {
    for (start, _) in text.match_indices(quote) {
        let Some(after_quote) = text.get(start.saturating_add(quote.len())..) else {
            continue;
        };
        let Some((key, after_key)) = after_quote.split_once(quote) else {
            continue;
        };
        if !is_sensitive_free_text_key(key) && !is_authorization_name(key) {
            continue;
        }
        let Some(content) = after_key
            .trim_start()
            .strip_prefix(':')
            .and_then(|value| value.trim_start().strip_prefix(quote))
        else {
            continue;
        };
        let Some(content_end) = closing_quote(content) else {
            continue;
        };
        let content_start = text.len().saturating_sub(content.len());
        masks.push(content_start..content_start.saturating_add(content_end));
    }
}

/// Finds the first `quote` in `content` that is not escaped.
///
/// As in JSON, a quote is escaped only when an odd number of consecutive
/// backslashes comes right before it, so `\\"` closes the string.
fn closing_quote(content: &str, quote: char) -> Option<usize> {
    content
        .match_indices(quote)
        .map(|(index, _)| index)
        .find(|&index| {
            let backslashes = content.get(..index).map_or(0, |before| {
                before
                    .len()
                    .saturating_sub(before.trim_end_matches('\\').len())
            });
            backslashes.is_multiple_of(2)
        })
}

/// Replaces each run of overlapping or touching ranges with one masked value.
pub(super) fn apply_masks(text: &str, mut masks: Vec<Range<usize>>) -> Cow<'_, str> {
    if masks.is_empty() {
        return Cow::Borrowed(text);
    }
    masks.sort_by_key(|mask| (mask.start, mask.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for mask in masks {
        match merged.last_mut() {
            Some(last) if mask.start <= last.end => last.end = last.end.max(mask.end),
            _ => merged.push(mask),
        }
    }
    let redacted = replace_ranges(text, &merged, MASKED_VALUE);
    if redacted == text {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(redacted)
    }
}

/// Replaces ordered, disjoint spans on the original bytes.
pub(super) fn replace_ranges(text: &str, ranges: &[Range<usize>], replacement: &str) -> String {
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
