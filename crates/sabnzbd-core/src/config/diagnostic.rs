use crate::LocalConfigError;
use std::path::Path;

pub(super) fn parse_error(
    setting: &str,
    path: &Path,
    text: &str,
    error: &toml::de::Error,
) -> LocalConfigError {
    located_error(setting, path, &describe_toml_error(text, error))
}

pub(super) fn syntax_error(path: &Path, text: &str, error: &toml::de::Error) -> LocalConfigError {
    // The syntax parser describes grammar tokens. Only serde's subsequent
    // value deserialization quotes the supplied values. Neither uses Display,
    // which would include the source line.
    located_error(
        "config_file",
        path,
        &located(text, error.span(), error.message()),
    )
}

fn located_error(setting: &str, path: &Path, message: &str) -> LocalConfigError {
    LocalConfigError::Parse {
        setting: setting.into(),
        layer: "file",
        detail: format!("invalid config file {}: {message}", path.display()),
    }
}

pub(super) fn describe_toml_error(text: &str, error: &toml::de::Error) -> String {
    located(text, error.span(), &mask_quoted_values(error.message()))
}

pub(super) fn expected_table(
    setting: &str,
    path: &Path,
    text: &str,
    span: std::ops::Range<usize>,
) -> LocalConfigError {
    located_error(
        setting,
        path,
        &located(text, Some(span), "expected a table"),
    )
}

fn located(text: &str, span: Option<std::ops::Range<usize>>, message: &str) -> String {
    let (line, column) = span.map_or((0, 0), |span| {
        let before = text.get(..span.start).unwrap_or(text);
        (
            before.split('\n').count(),
            before
                .rsplit('\n')
                .next()
                .unwrap_or(before)
                .chars()
                .count()
                .saturating_add(1),
        )
    });
    if line == 0 {
        message.to_owned()
    } else {
        format!("line {line}, column {column}: {message}")
    }
}
/// Masks the user's value in a serde message as
/// [`MASKED_VALUE`](crate::MASKED_VALUE), keeping serde's schema text.
///
/// Serde appends its expectation (variant or field names, a type) after the
/// user's value, so the message is split at the last `, expected `, wherever it
/// falls relative to quotes. The marker and everything after it are kept
/// verbatim only when that tail has one of serde's schema forms (see
/// [`is_schema_tail`]): ``unknown variant `********`, expected one of `token`,
/// `oauth` ``. When it does not, the marker belongs to the user's value, as in
/// ``unknown field `x, expected S`, there are no fields``, and the split is
/// ignored. Without a kept tail the whole message is the part to mask.
///
/// In that part, everything from the first `"` or `` ` `` to the end is masked
/// as one span, keeping the opening delimiter and, when the part ends with it,
/// the closing one. Delimiters are not paired, because serde does not escape a
/// `` ` `` inside a backtick-quoted value, so a value holding one could
/// otherwise close the span early and leave the rest of itself in clear.
///
pub(super) fn mask_quoted_values(message: &str) -> String {
    const EXPECTED: &str = ", expected ";
    let (value, schema) = match message.rsplit_once(EXPECTED) {
        Some((value, schema)) if !message.starts_with("duplicate ") && is_schema_tail(schema) => {
            (value, Some(schema))
        }
        _ => (message, None),
    };
    let mut masked = String::with_capacity(message.len());
    let mut rest = value.chars();
    while let Some(c) = rest.next() {
        masked.push(c);
        if c == '"' || c == '`' {
            masked.push_str(crate::MASKED_VALUE);
            if rest.as_str().ends_with(c) {
                masked.push(c);
            }
            break;
        }
    }
    if let Some(schema) = schema {
        masked.push_str(EXPECTED);
        masked.push_str(schema);
    }
    masked
}

/// Returns whether `tail`, the text after serde's `, expected `, has one of serde's
/// schema forms.
///
/// The forms are a list of backtick-quoted names (`` `a` ``, `` `a` or `b` ``,
/// ``one of `a`, `b`, `c` ``), each name drawn from `[A-Za-z0-9_.-]`, and a
/// plain description such as `u16` or `an integer between 0 and 65535`, drawn
/// from ASCII alphanumerics, spaces and `_-.,()`.
fn is_schema_tail(tail: &str) -> bool {
    is_name_list(tail.strip_prefix("one of ").unwrap_or(tail))
        || (!tail.is_empty()
            && tail.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.' | ',' | '(' | ')')
            }))
}

/// Returns whether `list` is one or more backtick-quoted names separated by `, `, with
/// at most one ` or `, between the last two, and nothing after the last name.
fn is_name_list(list: &str) -> bool {
    let mut rest = list;
    let mut after_or = false;
    loop {
        let Some((name, after_name)) = rest
            .strip_prefix('`')
            .and_then(|quoted| quoted.split_once('`'))
        else {
            return false;
        };
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        {
            return false;
        }
        if after_name.is_empty() {
            return true;
        }
        if after_or {
            return false;
        }
        if let Some(next) = after_name.strip_prefix(" or ") {
            after_or = true;
            rest = next;
        } else if let Some(next) = after_name.strip_prefix(", ") {
            rest = next;
        } else {
            return false;
        }
    }
}
