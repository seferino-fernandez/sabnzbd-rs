//! Single-pass `RawValue`-backed wire decoding with read-time redaction.
//!
//! Neither [`WireValue`] nor [`WireObject`] exposes raw unredacted text or
//! `serde_json::Value`. Every text accessor applies [`Redactor`] as the caller
//! reads the field.

use super::{Decoded, ReplyEnum};
use crate::{CategoryName, RedactedUrl, Secret, redact::Redactor};
use jiff::{Timestamp, civil::Date};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{borrow::Cow, collections::BTreeMap, fmt, time::Duration};

#[derive(Clone, Copy)]
pub(crate) struct WireValue<'a> {
    raw: &'a RawValue,
    redactor: Redactor<'a>,
}

pub(crate) struct WireObject<'a> {
    fields: BTreeMap<Cow<'a, str>, &'a RawValue>,
    redactor: Redactor<'a>,
}

#[derive(Deserialize)]
struct BorrowedStr<'a>(#[serde(borrow)] Cow<'a, str>);

struct ObjectMap<'a>(BTreeMap<Cow<'a, str>, &'a RawValue>);

struct MapVisitor;

impl<'de> Visitor<'de> for MapVisitor {
    type Value = ObjectMap<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut fields = BTreeMap::new();
        while let Some(BorrowedStr(key)) = map.next_key::<BorrowedStr<'de>>()? {
            let value = map.next_value::<&'de RawValue>()?;
            fields.insert(key, value);
        }
        Ok(ObjectMap(fields))
    }
}

impl<'de> Deserialize<'de> for ObjectMap<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(MapVisitor)
    }
}

impl<'a> WireValue<'a> {
    pub(crate) fn parse(
        bytes: &'a [u8],
        redactor: Redactor<'a>,
    ) -> Result<Self, serde_json::Error> {
        let raw = serde_json::from_slice::<&'a RawValue>(bytes)?;
        Ok(Self { raw, redactor })
    }

    fn raw_str(&self) -> Option<Cow<'a, str>> {
        let raw = self.raw.get();
        if !raw.starts_with('"') {
            return None;
        }
        serde_json::from_str::<BorrowedStr<'a>>(raw)
            .ok()
            .map(|BorrowedStr(text)| text)
    }

    fn raw_scalar(&self) -> Option<Cow<'a, str>> {
        let raw = self.raw.get();
        if raw.starts_with('"') {
            self.raw_str()
        } else if raw
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'-')
        {
            Some(Cow::Borrowed(raw))
        } else {
            None
        }
    }

    fn redact_plain(&self, text: Cow<'_, str>) -> String {
        match self.redactor.plain_text(&text) {
            Cow::Borrowed(_) => text.into_owned(),
            Cow::Owned(safe) => safe,
        }
    }

    fn redact_instance(&self, text: Cow<'_, str>) -> String {
        match self.redactor.instance_text(&text) {
            Cow::Borrowed(_) => text.into_owned(),
            Cow::Owned(safe) => safe,
        }
    }

    fn redact_category(&self, text: Cow<'_, str>) -> CategoryName {
        if text == "*" {
            CategoryName::Default
        } else {
            CategoryName::Named(self.redact_plain(text))
        }
    }

    fn redact_enum<E: ReplyEnum>(&self, text: Cow<'_, str>) -> E {
        E::known(&text).unwrap_or_else(|| E::unrecognized(self.redact_plain(text)))
    }

    pub(crate) fn is_null(&self) -> bool {
        self.raw.get() == "null"
    }

    pub(crate) fn is_false(&self) -> bool {
        self.raw.get() == "false"
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.raw.get() == "0" || self.raw_str().as_deref() == Some("0")
    }

    pub(crate) fn is_absent(&self) -> bool {
        self.is_null()
            || self.is_false()
            || matches!(self.raw_str().as_deref(), Some("" | "None" | "-"))
    }

    pub(crate) fn is_empty_array(&self) -> bool {
        self.as_array().is_some_and(|items| items.is_empty())
    }

    pub(crate) fn is_string(&self, expected: &str) -> bool {
        self.raw_str().as_deref() == Some(expected)
    }

    pub(crate) fn is_string_ignore_ascii_case(&self, expected: &str) -> bool {
        self.raw_str()
            .is_some_and(|text| text.eq_ignore_ascii_case(expected))
    }

    pub(crate) fn is_scalar(&self, expected: &str) -> bool {
        self.raw_scalar().as_deref() == Some(expected)
    }

    pub(crate) fn as_object(&self) -> Option<WireObject<'a>> {
        let raw = self.raw.get();
        if !raw.starts_with('{') {
            return None;
        }
        let ObjectMap(fields) = serde_json::from_str(raw).ok()?;
        Some(WireObject {
            fields,
            redactor: self.redactor,
        })
    }

    pub(crate) fn object(&self, field: &'static str) -> Decoded<WireObject<'a>> {
        self.as_object().ok_or(field)
    }

    pub(crate) fn as_array(&self) -> Option<Vec<Self>> {
        let raw = self.raw.get();
        if !raw.starts_with('[') {
            return None;
        }
        let items = serde_json::from_str::<Vec<&'a RawValue>>(raw).ok()?;
        Some(
            items
                .into_iter()
                .map(|item| Self {
                    raw: item,
                    redactor: self.redactor,
                })
                .collect(),
        )
    }

    pub(crate) fn array(&self, field: &'static str) -> Decoded<Vec<Self>> {
        self.as_array().ok_or(field)
    }

    pub(crate) fn rows<T>(
        &self,
        field: &'static str,
        mut decode: impl FnMut(&WireObject<'a>) -> Decoded<T>,
    ) -> Decoded<Vec<T>> {
        self.array(field)?
            .into_iter()
            .map(|entry| decode(&entry.object(field)?))
            .collect()
    }

    pub(crate) fn tuple2(&self, field: &'static str) -> Decoded<(Self, Self)> {
        let raw = self.raw.get();
        if !raw.starts_with('[') {
            return Err(field);
        }
        let (first, second) =
            serde_json::from_str::<(&'a RawValue, &'a RawValue)>(raw).map_err(|_invalid| field)?;
        Ok((
            Self {
                raw: first,
                redactor: self.redactor,
            },
            Self {
                raw: second,
                redactor: self.redactor,
            },
        ))
    }

    pub(crate) fn boolean(&self) -> Option<bool> {
        match self.raw.get() {
            "true" => Some(true),
            "false" => Some(false),
            _ => match self.raw_scalar()?.as_ref() {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            },
        }
    }

    pub(crate) fn unsigned(&self) -> Option<u64> {
        self.raw_scalar()?.parse().ok()
    }

    pub(crate) fn signed(&self) -> Option<i64> {
        self.raw_scalar()?.parse().ok()
    }

    pub(crate) fn count(&self) -> Option<u32> {
        self.raw_scalar()?.parse().ok()
    }

    pub(crate) fn decimal(&self) -> Option<f64> {
        self.raw_scalar()?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
    }

    pub(crate) fn truncated_size_bytes(&self) -> Option<u64> {
        parse_truncated_bytes(&self.raw_scalar()?)
    }

    pub(crate) fn ratio(&self) -> Option<(u32, u32)> {
        let text = self.raw_str()?;
        let (done, total) = text.split_once('/')?;
        Some((done.parse().ok()?, total.parse().ok()?))
    }

    pub(crate) fn scaled_bytes(&self, unit: u64) -> Option<u64> {
        decimal_bytes(&self.raw_scalar()?, unit, false)
    }

    pub(crate) fn exact_bytes(&self, field: &'static str) -> Decoded<Option<u64>> {
        if self.is_absent() {
            return Ok(None);
        }
        let text = self.raw_scalar().ok_or(field)?;
        decimal_bytes(&text, 1, true).map(Some).ok_or(field)
    }

    pub(crate) fn size_bytes(&self) -> Option<u64> {
        let text = self.raw_scalar()?;
        let mut parts = text.split_whitespace();
        let number = parts.next()?;
        let unit = match parts.next() {
            None | Some("B") => 1,
            Some("K" | "KB") => 1 << 10,
            Some("M" | "MB") => 1 << 20,
            Some("G" | "GB") => 1 << 30,
            Some("T" | "TB") => 1 << 40,
            Some("P" | "PB") => 1 << 50,
            _ => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        decimal_bytes(number, unit, false)
    }

    pub(crate) fn time_left(&self) -> Option<Duration> {
        clock(&self.raw_str()?, false)
    }

    pub(crate) fn pause(&self, field: &'static str) -> Decoded<Option<Duration>> {
        if self.is_zero() {
            return Ok(None);
        }
        self.optional(field, |value| {
            let text = value.raw_scalar()?;
            if let Some(remainder) = text.strip_prefix('-') {
                return (remainder.parse::<u64>().is_ok() || clock(remainder, true).is_some())
                    .then_some(Duration::ZERO);
            }
            clock(&text, true)
        })
    }

    pub(crate) fn age(&self, field: &'static str) -> Decoded<Option<Duration>> {
        if self.is_zero() {
            return Ok(None);
        }
        self.optional(field, |value| {
            let text = value.raw_str()?;
            let (amount, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
            let seconds = match unit {
                "s" => 1,
                "m" => 60,
                "h" => 3600,
                "d" => 86400,
                _ => return None,
            };
            Some(Duration::from_secs(
                amount.parse::<u64>().ok()?.checked_mul(seconds)?,
            ))
        })
    }

    pub(crate) fn timestamp(&self, field: &'static str) -> Decoded<Option<Timestamp>> {
        if self.is_zero() {
            return Ok(None);
        }
        self.optional(field, |value| {
            Timestamp::from_second(value.raw_scalar()?.parse().ok()?).ok()
        })
    }

    pub(crate) fn optional<T>(
        &self,
        field: &'static str,
        parse: impl FnOnce(&Self) -> Option<T>,
    ) -> Decoded<Option<T>> {
        if self.is_absent() {
            Ok(None)
        } else {
            parse(self).map(Some).ok_or(field)
        }
    }

    pub(crate) fn plain_text(&self, field: &'static str) -> Decoded<String> {
        self.raw_str()
            .map(|text| self.redact_plain(text))
            .ok_or(field)
    }

    pub(crate) fn plain_text_scalar(&self, field: &'static str) -> Decoded<String> {
        self.raw_scalar()
            .map(|text| self.redact_plain(text))
            .ok_or(field)
    }

    pub(crate) fn optional_plain_text(&self, field: &'static str) -> Decoded<Option<String>> {
        self.optional(field, |value| {
            value.raw_str().map(|text| value.redact_plain(text))
        })
    }

    pub(crate) fn instance_text(&self, field: &'static str) -> Decoded<String> {
        self.raw_str()
            .map(|text| self.redact_instance(text))
            .ok_or(field)
    }

    pub(crate) fn optional_instance_text(&self, field: &'static str) -> Decoded<Option<String>> {
        self.optional(field, |value| {
            value.raw_str().map(|text| value.redact_instance(text))
        })
    }

    pub(crate) fn url_text_scalar(&self, field: &'static str) -> Decoded<String> {
        self.raw_scalar()
            .map(|text| self.redactor.url(&text))
            .ok_or(field)
    }

    pub(crate) fn optional_url_text(&self, field: &'static str) -> Decoded<Option<String>> {
        self.optional(field, |value| {
            value.raw_str().map(|text| value.redactor.url(&text))
        })
    }

    pub(crate) fn redacted_url(&self, field: &'static str) -> Decoded<RedactedUrl> {
        self.raw_str()
            .map(|text| {
                let safe = self.redactor.url(&text);
                RedactedUrl::from_parts(text.into_owned(), safe)
            })
            .ok_or(field)
    }

    pub(crate) fn optional_redacted_url(
        &self,
        field: &'static str,
    ) -> Decoded<Option<RedactedUrl>> {
        self.optional(field, |value| {
            value.raw_str().map(|text| {
                let safe = value.redactor.url(&text);
                RedactedUrl::from_parts(text.into_owned(), safe)
            })
        })
    }

    pub(crate) fn raw_secret(&self, field: &'static str) -> Decoded<secrecy::SecretString> {
        self.raw_str()
            .map(|text| secrecy::SecretString::from(text.into_owned()))
            .ok_or(field)
    }

    pub(crate) fn secret(&self, field: &'static str) -> Decoded<Secret> {
        self.raw_str()
            .map(|text| Secret::from_wire(text.into_owned()))
            .ok_or(field)
    }

    pub(crate) fn optional_secret(&self, field: &'static str) -> Decoded<Option<Secret>> {
        self.optional(field, |value| {
            value
                .raw_str()
                .map(|text| Secret::from_wire(text.into_owned()))
        })
    }

    pub(crate) fn category_name(&self, field: &'static str) -> Decoded<CategoryName> {
        self.raw_str()
            .map(|text| self.redact_category(text))
            .ok_or(field)
    }

    pub(crate) fn optional_category_name(
        &self,
        field: &'static str,
    ) -> Decoded<Option<CategoryName>> {
        self.optional(field, |value| {
            value.raw_str().map(|text| value.redact_category(text))
        })
    }

    pub(crate) fn reply_enum<E: ReplyEnum>(&self, field: &'static str) -> Decoded<E> {
        self.raw_str()
            .map(|text| self.redact_enum(text))
            .ok_or(field)
    }

    pub(crate) fn reply_enum_scalar<E: ReplyEnum>(&self, field: &'static str) -> Decoded<E> {
        self.raw_scalar()
            .map(|text| self.redact_enum(text))
            .ok_or(field)
    }

    pub(crate) fn optional_reply_enum<E: ReplyEnum>(
        &self,
        field: &'static str,
    ) -> Decoded<Option<E>> {
        self.optional(field, |value| {
            value.raw_str().map(|text| value.redact_enum(text))
        })
    }

    pub(crate) fn optional_reply_enum_scalar<E: ReplyEnum>(
        &self,
        field: &'static str,
    ) -> Decoded<Option<E>> {
        self.optional(field, |value| {
            value.raw_scalar().map(|text| value.redact_enum(text))
        })
    }

    pub(crate) fn error_message(&self, field: &'static str) -> Decoded<String> {
        self.raw_str()
            .map(|text| self.redactor.error_message(&text))
            .ok_or(field)
    }

    pub(crate) fn plain_text_list(&self, field: &'static str) -> Decoded<Vec<String>> {
        self.array(field)?
            .into_iter()
            .map(|item| item.plain_text(field))
            .collect()
    }

    pub(crate) fn instance_text_list(&self, field: &'static str) -> Decoded<Vec<String>> {
        self.array(field)?
            .into_iter()
            .map(|item| item.instance_text(field))
            .collect()
    }

    pub(crate) fn redacted_url_list(&self, field: &'static str) -> Decoded<Vec<RedactedUrl>> {
        self.array(field)?
            .into_iter()
            .map(|item| item.redacted_url(field))
            .collect()
    }

    pub(crate) fn comma_patterns(&self, field: &'static str) -> Decoded<Vec<String>> {
        Ok(self
            .raw_str()
            .ok_or(field)?
            .split(',')
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
            .map(|pattern| self.redact_plain(Cow::Borrowed(pattern)))
            .collect())
    }
}

impl<'a> WireObject<'a> {
    pub(crate) fn get(&self, key: &str) -> Option<WireValue<'a>> {
        self.fields.get(key).map(|&raw| WireValue {
            raw,
            redactor: self.redactor,
        })
    }

    pub(crate) fn field(&self, key: &'static str) -> Decoded<WireValue<'a>> {
        self.get(key).ok_or(key)
    }

    pub(crate) fn object(&self, key: &'static str) -> Decoded<Self> {
        self.field(key)?.object(key)
    }

    pub(crate) fn rows<T>(
        &self,
        key: &'static str,
        decode: impl FnMut(&Self) -> Decoded<T>,
    ) -> Decoded<Vec<T>> {
        self.field(key)?.rows(key, decode)
    }

    fn optional_field<T>(
        &self,
        key: &'static str,
        read: impl FnOnce(&WireValue<'a>, &'static str) -> Decoded<Option<T>>,
    ) -> Decoded<Option<T>> {
        self.get(key).map_or(Ok(None), |value| read(&value, key))
    }

    pub(crate) fn optional<T>(
        &self,
        key: &'static str,
        parse: impl FnOnce(&WireValue<'a>) -> Option<T>,
    ) -> Decoded<Option<T>> {
        self.optional_field(key, |value, field| value.optional(field, parse))
    }

    pub(crate) fn boolean(&self, key: &'static str) -> Decoded<bool> {
        self.field(key)?.boolean().ok_or(key)
    }

    pub(crate) fn unsigned(&self, key: &'static str) -> Decoded<u64> {
        self.field(key)?.unsigned().ok_or(key)
    }

    pub(crate) fn signed(&self, key: &'static str) -> Decoded<i64> {
        self.field(key)?.signed().ok_or(key)
    }

    pub(crate) fn count(&self, key: &'static str) -> Decoded<u32> {
        self.field(key)?.count().ok_or(key)
    }

    pub(crate) fn scaled_bytes(&self, key: &'static str, unit: u64) -> Decoded<u64> {
        self.field(key)?.scaled_bytes(unit).ok_or(key)
    }

    pub(crate) fn exact_bytes(&self, key: &'static str) -> Decoded<Option<u64>> {
        self.optional_field(key, WireValue::exact_bytes)
    }

    pub(crate) fn size_bytes(&self, key: &'static str) -> Decoded<u64> {
        self.field(key)?.size_bytes().ok_or(key)
    }

    pub(crate) fn truncated_size_bytes(&self, key: &'static str) -> Decoded<u64> {
        self.field(key)?.truncated_size_bytes().ok_or(key)
    }

    pub(crate) fn time_left(&self, key: &'static str) -> Decoded<Duration> {
        self.field(key)?.time_left().ok_or(key)
    }

    pub(crate) fn pause(&self, key: &'static str) -> Decoded<Option<Duration>> {
        self.optional_field(key, WireValue::pause)
    }

    pub(crate) fn age(&self, key: &'static str) -> Decoded<Option<Duration>> {
        self.optional_field(key, WireValue::age)
    }

    pub(crate) fn timestamp(&self, key: &'static str) -> Decoded<Option<Timestamp>> {
        self.optional_field(key, WireValue::timestamp)
    }

    pub(crate) fn plain_text(&self, key: &'static str) -> Decoded<String> {
        self.field(key)?.plain_text(key)
    }

    pub(crate) fn optional_plain_text(&self, key: &'static str) -> Decoded<Option<String>> {
        self.optional_field(key, WireValue::optional_plain_text)
    }

    pub(crate) fn instance_text(&self, key: &'static str) -> Decoded<String> {
        self.field(key)?.instance_text(key)
    }

    pub(crate) fn optional_instance_text(&self, key: &'static str) -> Decoded<Option<String>> {
        self.optional_field(key, WireValue::optional_instance_text)
    }

    pub(crate) fn optional_url_text(&self, key: &'static str) -> Decoded<Option<String>> {
        self.optional_field(key, WireValue::optional_url_text)
    }

    pub(crate) fn optional_redacted_url(&self, key: &'static str) -> Decoded<Option<RedactedUrl>> {
        self.optional_field(key, WireValue::optional_redacted_url)
    }

    pub(crate) fn raw_secret(&self, key: &'static str) -> Decoded<secrecy::SecretString> {
        self.field(key)?.raw_secret(key)
    }

    pub(crate) fn optional_secret(&self, key: &'static str) -> Decoded<Option<Secret>> {
        self.optional_field(key, WireValue::optional_secret)
    }

    pub(crate) fn category_name(&self, key: &'static str) -> Decoded<CategoryName> {
        self.field(key)?.category_name(key)
    }

    pub(crate) fn optional_category_name(
        &self,
        key: &'static str,
    ) -> Decoded<Option<CategoryName>> {
        self.optional_field(key, WireValue::optional_category_name)
    }

    pub(crate) fn reply_enum<E: ReplyEnum>(&self, key: &'static str) -> Decoded<E> {
        self.field(key)?.reply_enum(key)
    }

    pub(crate) fn reply_enum_scalar<E: ReplyEnum>(&self, key: &'static str) -> Decoded<E> {
        self.field(key)?.reply_enum_scalar(key)
    }

    pub(crate) fn optional_reply_enum<E: ReplyEnum>(
        &self,
        key: &'static str,
    ) -> Decoded<Option<E>> {
        self.optional_field(key, WireValue::optional_reply_enum)
    }

    pub(crate) fn optional_reply_enum_scalar<E: ReplyEnum>(
        &self,
        key: &'static str,
    ) -> Decoded<Option<E>> {
        self.optional_field(key, WireValue::optional_reply_enum_scalar)
    }

    pub(crate) fn plain_text_list(&self, key: &'static str) -> Decoded<Vec<String>> {
        self.field(key)?.plain_text_list(key)
    }

    pub(crate) fn instance_text_list(&self, key: &'static str) -> Decoded<Vec<String>> {
        self.field(key)?.instance_text_list(key)
    }

    pub(crate) fn redacted_url_list(&self, key: &'static str) -> Decoded<Vec<RedactedUrl>> {
        self.field(key)?.redacted_url_list(key)
    }

    pub(crate) fn comma_patterns(&self, key: &'static str) -> Decoded<Vec<String>> {
        self.field(key)?.comma_patterns(key)
    }

    pub(crate) fn plain_text_entries(&self) -> Vec<(String, WireValue<'a>)> {
        self.fields
            .iter()
            .map(|(key, &raw)| {
                let safe_key = self.redactor.plain_text(key).into_owned();
                (
                    safe_key,
                    WireValue {
                        raw,
                        redactor: self.redactor,
                    },
                )
            })
            .collect()
    }

    pub(crate) fn date_map<T>(
        &self,
        field: &'static str,
        mut decode: impl FnMut(&WireValue<'a>) -> Option<T>,
    ) -> Decoded<BTreeMap<Date, T>> {
        let mut days = BTreeMap::new();
        for (day, &raw) in &self.fields {
            let parsed_day = day.parse().map_err(|_invalid| field)?;
            let value = WireValue {
                raw,
                redactor: self.redactor,
            };
            if days
                .insert(parsed_day, decode(&value).ok_or(field)?)
                .is_some()
            {
                return Err(field);
            }
        }
        Ok(days)
    }

    pub(crate) fn numbered_entries(&self, prefix: &str) -> Vec<(usize, WireValue<'a>)> {
        let mut entries: Vec<(usize, WireValue<'a>)> = self
            .fields
            .iter()
            .filter_map(|(key, &raw)| {
                let index = key.strip_prefix(prefix)?.parse::<usize>().ok()?;
                Some((
                    index,
                    WireValue {
                        raw,
                        redactor: self.redactor,
                    },
                ))
            })
            .collect();
        entries.sort_by_key(|(index, _)| *index);
        entries
    }
}

pub(crate) fn parse_truncated_bytes(text: &str) -> Option<u64> {
    let text = text.trim_start();
    let (digits, rest) = text.split_at(
        text.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len()),
    );
    let whole = digits.parse::<u64>().ok()?;
    let (fraction, suffix) = if let Some(rest) = rest.strip_prefix('.') {
        rest.split_at(
            rest.find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len()),
        )
    } else {
        ("", rest)
    };
    let unit: u64 = match suffix
        .trim_start()
        .as_bytes()
        .first()
        .map(u8::to_ascii_uppercase)
    {
        Some(b'K') => 1 << 10,
        Some(b'M') => 1 << 20,
        Some(b'G') => 1 << 30,
        Some(b'T') => 1 << 40,
        Some(b'P') => 1 << 50,
        _ => 1,
    };
    // Multiplying from the least significant digit preserves the integer carry
    // even for fractions longer than a machine word.
    let mut carry = 0_u64;
    for digit in fraction.bytes().rev() {
        carry = u64::from(digit.checked_sub(b'0')?)
            .checked_mul(unit)?
            .checked_add(carry)?
            .checked_div(10)?;
    }
    whole.checked_mul(unit)?.checked_add(carry)
}

// Scale decimal wire values before rounding to the nearest byte. Keeping the
// mantissa integral also preserves byte counts above f64's exact integer range.
fn decimal_bytes(text: &str, unit: u64, exact: bool) -> Option<u64> {
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i32>().ok()?),
        None => (text, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    let numerator = format!("{whole}{fraction}")
        .parse::<u128>()
        .ok()?
        .checked_mul(unit.into())?;
    let power = exponent.checked_sub(i32::try_from(fraction.len()).ok()?)?;
    let bytes = if power < 0 {
        match 10u128.checked_pow(power.unsigned_abs()) {
            Some(divisor) => {
                let remainder = numerator.checked_rem(divisor)?;
                if exact && remainder != 0 {
                    return None;
                }
                numerator
                    .checked_div(divisor)?
                    .checked_add(u128::from(remainder >= divisor.div_ceil(2)))?
            }
            None if exact && numerator != 0 => return None,
            None => 0,
        }
    } else {
        numerator.checked_mul(10u128.checked_pow(power.unsigned_abs())?)?
    };
    bytes.try_into().ok()
}

fn component(text: &str, max: u64) -> Option<u64> {
    if text.len() != 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().filter(|v| *v <= max)
}

fn clock(text: &str, timed_pause: bool) -> Option<Duration> {
    let parts: Vec<_> = text.split(':').collect();
    let (first, rest) = parts.split_first()?;
    if !first.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = first.parse::<u64>().ok()?;
    let seconds = match rest {
        [s] if timed_pause => n.checked_mul(60)?.checked_add(component(s, 59)?)?,
        [m, s] => n
            .checked_mul(3600)?
            .checked_add(component(m, 59)?.checked_mul(60)?)?
            .checked_add(component(s, 59)?)?,
        [h, m, s] => n
            .checked_mul(24)?
            .checked_add(component(h, 23)?)?
            .checked_mul(60)?
            .checked_add(component(m, 59)?)?
            .checked_mul(60)?
            .checked_add(component(s, 59)?)?,
        _ => return None,
    };
    Some(Duration::from_secs(seconds))
}
