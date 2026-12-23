//! Locate the held credential in any field and redact its encoded forms in errors.

use std::{borrow::Cow, ops::Range};

use super::{
    MASKED_VALUE,
    free_text::{apply_masks, replace_ranges},
};
use crate::Credential;

/// Locates every verbatim occurrence on the original bytes. Callers merge these
/// spans with other redaction rules before replacing anything.
pub(super) fn credential_masks(text: &str, credential: Option<&Credential>) -> Vec<Range<usize>> {
    let Some(key) = credential
        .map(Credential::expose)
        .filter(|k| !k.trim().is_empty())
    else {
        return Vec::new();
    };
    text.match_indices(key)
        .map(|(start, matched)| start..start.saturating_add(matched.len()))
        .collect()
}

/// Redacts raw, JSON-escaped, and form-encoded occurrences of the held
/// credential when one is present.
pub(super) fn redact_error_credential(
    message: Cow<'_, str>,
    credential: Option<&Credential>,
) -> String {
    match credential {
        Some(credential) => scrub_error_credential(&message, credential),
        None => message.into_owned(),
    }
}

fn scrub_error_credential(message: &str, credential: &Credential) -> String {
    let raw = credential.expose();
    if raw.trim().is_empty() {
        return message.to_owned();
    }
    let mut masks = credential_masks(message, Some(credential));
    // Check encoded remnants independently: the raw match can itself contain
    // form delimiters and must not hide a second, encoded occurrence.
    let without_raw = if masks.is_empty() {
        Cow::Borrowed(message)
    } else {
        Cow::Owned(replace_ranges(message, &masks, ""))
    };
    if (without_raw.contains(['%', '+']) || without_raw.contains(raw))
        && encoded_value_contains_secret(&without_raw, raw)
    {
        return MASKED_VALUE.to_owned();
    }
    if let Some(escaped) = json_escaped(raw).filter(|escaped| escaped != raw) {
        masks.extend(
            message
                .match_indices(&escaped)
                .map(|(start, matched)| start..start.saturating_add(matched.len())),
        );
    }
    apply_masks(message, masks).into_owned()
}

/// Escapes `raw` as the content of a JSON string.
fn json_escaped(raw: &str) -> Option<String> {
    let serialized = serde_json::to_string(raw).ok()?;
    serialized
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .map(str::to_string)
}

fn encoded_value_contains_secret(value: &str, secret: &str) -> bool {
    ::url::form_urlencoded::parse(value.as_bytes())
        .any(|(name, decoded_value)| name.contains(secret) || decoded_value.contains(secret))
}
