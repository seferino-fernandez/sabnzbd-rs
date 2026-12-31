use super::{
    Section,
    settings_table::{SETTINGS_TABLE, Setting, SettingKind},
};
use crate::{
    Error, InvalidInput, NotFoundKind, Secret,
    decode::{Decoded, WireObject, WireValue},
};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeSeed, Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use std::{
    collections::{BTreeMap, btree_map},
    fmt,
};

/// A flat section, keyed by the instance's setting names.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Settings(BTreeMap<String, SettingValue>);

impl Settings {
    /// Finds a setting by its instance name.
    #[doc(alias = "keyword")]
    pub fn get(&self, name: &str) -> Option<&SettingValue> {
        self.0.get(name)
    }
    /// Returns an iterator over the settings, in name order.
    pub fn iter(&self) -> btree_map::Iter<'_, String, SettingValue> {
        self.0.iter()
    }
    /// Returns the number of settings in this section.
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// Returns whether this section contains no settings.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn from_wire(section: Option<Section>, object: &WireObject<'_>) -> Decoded<Self> {
        let mut result = BTreeMap::new();
        for setting in SETTINGS_TABLE
            .iter()
            .filter(|setting| section.is_none_or(|section| setting.section == section.as_str()))
        {
            if let Some(value) = object.get(setting.name) {
                result.insert(
                    setting.name.to_owned(),
                    setting.decode_wire(&value).ok_or(setting.name)?,
                );
            }
        }
        Ok(Self(result))
    }
}

impl<'a> IntoIterator for &'a Settings {
    type Item = (&'a String, &'a SettingValue);
    type IntoIter = btree_map::Iter<'a, String, SettingValue>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

struct SettingsVisitor;

impl<'de> Visitor<'de> for SettingsVisitor {
    type Value = Settings;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map of SABnzbd settings")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut result = BTreeMap::new();
        while let Some(name) = map.next_key::<String>()? {
            if let Some(setting) = lookup(None, &name) {
                let value = map.next_value_seed(SettingSeed(setting))?;
                result.insert(name, value);
            } else {
                let _ = map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(Settings(result))
    }
}

impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(SettingsVisitor)
    }
}

struct SettingSeed(&'static Setting);

impl SettingSeed {
    fn decode_scalar(&self, text: &str) -> Option<SettingValue> {
        if self.0.secret {
            return None;
        }
        match self.0.kind {
            SettingKind::Boolean => match text {
                "1" => Some(SettingValue::Boolean(true)),
                "0" => Some(SettingValue::Boolean(false)),
                _ => None,
            },
            SettingKind::Integer => text.parse().ok().map(SettingValue::Integer),
            SettingKind::Decimal => text
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(SettingValue::Decimal),
            SettingKind::Text => Some(SettingValue::from(text)),
            SettingKind::List => None,
        }
    }
}

impl<'de> DeserializeSeed<'de> for SettingSeed {
    type Value = SettingValue;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SettingSeed {
    type Value = SettingValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.name)
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        if self.0.secret {
            Ok(SettingValue::Secret(None))
        } else {
            Err(E::custom(self.0.name))
        }
    }

    fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
        if !self.0.secret && matches!(self.0.kind, SettingKind::Boolean) {
            Ok(SettingValue::Boolean(value))
        } else {
            Err(E::custom(self.0.name))
        }
    }

    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
        self.decode_scalar(&value.to_string())
            .ok_or_else(|| E::custom(self.0.name))
    }

    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
        self.decode_scalar(&value.to_string())
            .ok_or_else(|| E::custom(self.0.name))
    }

    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
        if self.0.secret || !value.is_finite() {
            return Err(E::custom(self.0.name));
        }
        match self.0.kind {
            SettingKind::Decimal => Ok(SettingValue::Decimal(value)),
            SettingKind::Text => serde_json::to_string(&value)
                .map(SettingValue::Text)
                .map_err(|_invalid| E::custom(self.0.name)),
            SettingKind::Boolean | SettingKind::Integer | SettingKind::List => {
                Err(E::custom(self.0.name))
            }
        }
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
        if self.0.secret {
            return Ok(if value.is_empty() {
                SettingValue::Secret(None)
            } else {
                SettingValue::Secret(Some(Secret::from_wire(value.to_owned())))
            });
        }
        self.decode_scalar(value)
            .ok_or_else(|| E::custom(self.0.name))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        if self.0.secret || !matches!(self.0.kind, SettingKind::List) {
            return Err(A::Error::custom(self.0.name));
        }
        let mut items = Vec::new();
        while let Some(item) = seq
            .next_element::<String>()
            .map_err(|_invalid| A::Error::custom(self.0.name))?
        {
            items.push(item);
        }
        Ok(SettingValue::List(items))
    }
}

pub(super) fn lookup(section: Option<Section>, name: &str) -> Option<&'static Setting> {
    let index = SETTINGS_TABLE
        .binary_search_by(|setting| setting.name.cmp(name))
        .ok()?;
    SETTINGS_TABLE
        .get(index)
        .filter(|setting| section.is_none_or(|section| setting.section == section.as_str()))
}

pub(super) fn writable(section: Section, name: &str) -> Result<&'static Setting, Error> {
    if name.trim().is_empty() {
        return Err(InvalidInput::new("expected nonblank text").into());
    }
    let setting = lookup(Some(section), name).ok_or(Error::NotFound {
        what: NotFoundKind::Setting,
    })?;
    if setting.protected {
        return Err(InvalidInput::new("the setting is protected").into());
    }
    Ok(setting)
}

/// On input the instance treats any nonempty run of bare asterisks as a mask.
pub(crate) fn is_secret_mask(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte == b'*')
}

/// Whether a lone list entry needs a trailing comma wherever the instance reads a list from text,
/// because the instance would split the entry on whitespace.
pub(super) fn needs_list_comma(entry: &str) -> bool {
    entry.contains(char::is_whitespace) && !entry.contains(',')
}

/// Whether this version reads a list field that is sent once as text. From 5.2 on, the instance
/// keeps the entry as sent. A version without a number, such as `develop`, counts as newer.
pub(super) fn reads_lone_entry_as_text(version: &str) -> bool {
    let mut parts = version.split('.').map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) < (5, 2),
        _ => false,
    }
}

/// Joins a flat list setting, which every version reads from text. An empty value clears it.
fn encode_list(entries: &[String]) -> String {
    match entries {
        [entry] if needs_list_comma(entry) => format!("{entry},"),
        _ => entries.join(", "),
    }
}

impl Setting {
    pub(super) fn encode(&self, value: SettingValue) -> Result<String, InvalidInput> {
        match (self.secret, value) {
            (true, SettingValue::Secret(secret)) => {
                let text = secret
                    .as_ref()
                    .and_then(Secret::expose)
                    .ok_or_else(|| InvalidInput::new("expected an available secret"))?;
                if is_secret_mask(text) {
                    return Err(InvalidInput::new("an all-asterisk secret cannot be set"));
                }
                Ok(text.into())
            }
            (true, _) => Err(InvalidInput::new("this setting requires a secret")),
            (false, SettingValue::Secret(_)) => {
                Err(InvalidInput::new("this setting does not take a secret"))
            }
            (false, value) => self
                .encode_plain(value)
                .ok_or_else(|| InvalidInput::new("the value does not fit the setting's kind")),
        }
    }

    fn encode_plain(&self, value: SettingValue) -> Option<String> {
        match (self.kind, value) {
            (SettingKind::Text, SettingValue::Text(text)) => Some(text),
            (SettingKind::Boolean, SettingValue::Boolean(flag)) => Some(u8::from(flag).to_string()),
            (SettingKind::Integer, SettingValue::Integer(number)) => Some(number.to_string()),
            (SettingKind::Decimal, SettingValue::Decimal(number)) => {
                number.is_finite().then(|| number.to_string())
            }
            (SettingKind::List, SettingValue::List(entries)) => Some(encode_list(&entries)),
            (SettingKind::Boolean, SettingValue::Text(text)) => {
                match text.trim().to_ascii_lowercase().as_str() {
                    "true" | "1" => Some("1".into()),
                    "false" | "0" => Some("0".into()),
                    _ => None,
                }
            }
            (SettingKind::Integer, SettingValue::Text(text)) => text
                .trim()
                .parse::<i64>()
                .ok()
                .map(|number| number.to_string()),
            (SettingKind::Decimal, SettingValue::Text(text)) => {
                let number: f64 = text.trim().parse().ok()?;
                number.is_finite().then(|| number.to_string())
            }
            (SettingKind::List, SettingValue::Text(text)) => {
                let entries = text
                    .split(',')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty());
                self.encode_plain(SettingValue::List(entries.map(str::to_owned).collect()))
            }
            _ => None,
        }
    }

    pub(super) fn decode_wire(&self, value: &WireValue<'_>) -> Option<SettingValue> {
        if self.secret {
            return if value.is_null() || value.is_string("") {
                Some(SettingValue::Secret(None))
            } else {
                value
                    .secret(self.name)
                    .ok()
                    .map(|secret| SettingValue::Secret(Some(secret)))
            };
        }
        match self.kind {
            SettingKind::Boolean => value.boolean().map(SettingValue::Boolean),
            SettingKind::Integer => value.signed().map(SettingValue::Integer),
            SettingKind::Decimal => value.decimal().map(SettingValue::Decimal),
            SettingKind::Text => value.text_scalar(self.name).ok().map(SettingValue::Text),
            SettingKind::List => value.text_list(self.name).ok().map(SettingValue::List),
        }
    }
}

/// Value of a flat setting. A standalone JSON string reads back as text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
#[non_exhaustive]
pub enum SettingValue {
    /// On or off.
    Boolean(bool),
    /// A signed integer.
    Integer(i64),
    /// A decimal number.
    Decimal(f64),
    /// Text as written, including size suffixes.
    Text(String),
    /// An ordered list of text values.
    List(Vec<String>),
    /// An optional secret, masked in debug output.
    Secret(Option<Secret>),
}

macro_rules! integer_from {
    ($($ty:ty),+) => {$(
        impl From<$ty> for SettingValue {
            fn from(value:$ty)->Self{Self::Integer(i64::from(value))}
        }
    )+};
}
integer_from!(i8, i16, i32, i64, u8, u16, u32);
impl TryFrom<u64> for SettingValue {
    type Error = std::num::TryFromIntError;
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        Ok(Self::Integer(i64::try_from(value)?))
    }
}
impl From<bool> for SettingValue {
    fn from(value: bool) -> Self {
        Self::Boolean(value)
    }
}
impl From<f64> for SettingValue {
    fn from(value: f64) -> Self {
        Self::Decimal(value)
    }
}
impl From<String> for SettingValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}
impl From<&str> for SettingValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}
impl<T: Into<String>> From<Vec<T>> for SettingValue {
    fn from(value: Vec<T>) -> Self {
        Self::List(value.into_iter().map(Into::into).collect())
    }
}
impl From<Secret> for SettingValue {
    fn from(value: Secret) -> Self {
        Self::Secret(Some(value))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Section, SettingValue, Settings, encode_list, lookup, reads_lone_entry_as_text, writable,
    };
    use crate::{Error, InvalidInput, NotFoundKind, Secret, decode::test_reply};
    use serde_json::json;

    fn encode(name: &str, value: SettingValue) -> Result<String, InvalidInput> {
        lookup(None, name).unwrap().encode(value)
    }

    #[test]
    fn a_value_is_sent_in_the_form_its_setting_takes() {
        for (name, value, sent) in [
            ("history_limit", (-5).into(), "-5"),
            ("history_limit", " 25 ".into(), "25"),
            ("pre_check", true.into(), "1"),
            ("pre_check", "False".into(), "0"),
            ("req_completion_rate", 100.2.into(), "100.2"),
            ("req_completion_rate", "100.2".into(), "100.2"),
            ("bandwidth_max", "10M".into(), "10M"),
            ("unwanted_extensions", vec!["exe", "com"].into(), "exe, com"),
            ("unwanted_extensions", "exe,, com ".into(), "exe, com"),
            ("email_pwd", Secret::from("pw").into(), "pw"),
            ("email_pwd", Secret::from("").into(), ""),
        ] {
            assert_eq!(encode(name, value).unwrap(), sent, "{name}");
        }
    }

    #[test]
    fn a_value_that_does_not_fit_its_setting_is_refused() {
        const KIND: &str = "the value does not fit the setting's kind";
        let withheld: Secret = serde_json::from_str(r#""**********""#).unwrap();
        for (name, value, rule) in [
            ("history_limit", "many".into(), KIND),
            ("pre_check", "maybe".into(), KIND),
            ("req_completion_rate", "NaN".into(), KIND),
            ("req_completion_rate", f64::INFINITY.into(), KIND),
            ("bandwidth_max", true.into(), KIND),
            ("unwanted_extensions", 1.into(), KIND),
            (
                "bandwidth_max",
                Secret::from("pw").into(),
                "this setting does not take a secret",
            ),
            ("email_pwd", "pw".into(), "this setting requires a secret"),
            (
                "email_pwd",
                Secret::from("***").into(),
                "an all-asterisk secret cannot be set",
            ),
            (
                "email_pwd",
                SettingValue::Secret(None),
                "expected an available secret",
            ),
            ("email_pwd", withheld.into(), "expected an available secret"),
        ] {
            assert_eq!(encode(name, value).unwrap_err().message(), rule, "{name}");
        }
    }

    #[test]
    fn blank_protected_and_unknown_settings_cannot_be_written() {
        for (name, rule) in [
            (" ", "expected nonblank text"),
            ("inet_exposure", "the setting is protected"),
            ("api_warnings", "the setting is protected"),
            ("local_ranges", "the setting is protected"),
        ] {
            assert!(
                matches!(
                    writable(Section::Misc, name),
                    Err(Error::InvalidInput(refusal)) if refusal.message() == rule
                ),
                "{name}"
            );
        }
        for (section, name) in [
            (Section::Misc, "bogus"),
            (Section::Misc, "prowl_apikey"),
            (Section::Logging, "port"),
        ] {
            assert!(
                matches!(
                    writable(section, name),
                    Err(Error::NotFound {
                        what: NotFoundKind::Setting
                    })
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn a_section_is_read_by_the_kinds_in_the_table() {
        let reply = test_reply(
            r#"{
                "port": 8080, "pre_check": "1", "req_completion_rate": 100.2, "language": "zh_CN",
                "unwanted_extensions": ["exe"], "api_key": "key", "email_pwd": "**********",
                "password": "", "history_limit": -5, "setting_from_a_later_release": "x"
            }"#,
        );
        let settings = Settings::from_wire(Some(Section::Misc), &reply).unwrap();
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            json!({
                "port": 8080, "pre_check": true, "req_completion_rate": 100.2, "language": "zh_CN",
                "unwanted_extensions": ["exe"], "api_key": "key", "email_pwd": "**********",
                "password": null, "history_limit": -5
            })
        );
        let saved = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&saved).unwrap(), settings);
        assert_eq!(settings.len(), 9);
        assert_eq!(settings.iter().next().unwrap().0, "api_key");
        let other_section = Settings::from_wire(Some(Section::Logging), &reply).unwrap();
        assert!(other_section.is_empty());

        let invalid = test_reply(r#"{"port": true}"#);
        assert_eq!(
            Settings::from_wire(Some(Section::Misc), &invalid).unwrap_err(),
            "port"
        );
    }

    #[test]
    fn only_versions_before_5_2_read_a_lone_entry_as_text() {
        for version in ["4.5.5", "5.1.0Beta1", "5.1.3"] {
            assert!(reads_lone_entry_as_text(version), "{version}");
        }
        for version in [
            "5.2.0Beta1",
            "5.2.1RC1",
            "5.2.1",
            "5.10.0",
            "6.0.0",
            "develop",
            "",
        ] {
            assert!(!reads_lone_entry_as_text(version), "{version}");
        }
    }

    #[test]
    fn a_flat_list_marks_only_a_lone_entry_with_a_space() {
        for (entries, encoded) in [
            (&[][..], ""),
            (&["exe"], "exe"),
            (&["my cat"], "my cat,"),
            (&["exe, com"], "exe, com"),
            (&["my cat", "tv"], "my cat, tv"),
        ] {
            let entries: Vec<String> = entries.iter().copied().map(str::to_owned).collect();
            assert_eq!(encode_list(&entries), encoded);
        }
    }

    #[test]
    fn settings_deserialize_works_from_str_and_from_value() {
        let json = r#"{
            "allow_incomplete_nzb": 1,
            "history_limit": "10",
            "req_completion_rate": "99.5",
            "socks5_proxy_url": "socks5://user:pass@proxy.example:1080",
            "local_ranges": ["192.168.1.", "https://u:p@example.com/a?token=1"],
            "api_key": "raw-api-key",
            "nzb_key": "",
            "password": null,
            "unknown_setting": {"ignored": true}
        }"#;

        let from_str: Settings = serde_json::from_str(json).unwrap();
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        let from_value: Settings = serde_json::from_value(value).unwrap();

        assert_eq!(from_str, from_value);
        assert_eq!(
            from_str.get("allow_incomplete_nzb"),
            Some(&SettingValue::Boolean(true))
        );
        assert_eq!(
            from_str.get("history_limit"),
            Some(&SettingValue::Integer(10))
        );
        assert_eq!(
            from_str.get("req_completion_rate"),
            Some(&SettingValue::Decimal(99.5))
        );
        assert_eq!(
            from_str.get("socks5_proxy_url"),
            Some(&SettingValue::from("socks5://user:pass@proxy.example:1080"))
        );
        assert_eq!(
            from_str.get("local_ranges"),
            Some(&SettingValue::from(vec![
                "192.168.1.",
                "https://u:p@example.com/a?token=1",
            ]))
        );
        assert!(matches!(
            from_str.get("api_key"),
            Some(SettingValue::Secret(Some(secret))) if secret.expose() == Some("raw-api-key")
        ));
        assert_eq!(from_str.get("nzb_key"), Some(&SettingValue::Secret(None)));
        assert_eq!(from_str.get("password"), Some(&SettingValue::Secret(None)));
        assert_eq!(from_str.get("unknown_setting"), None);
    }

    #[test]
    fn settings_deserialize_rejects_mismatched_types_and_floats() {
        let bad_from_str =
            serde_json::from_str::<Settings>(r#"{"allow_incomplete_nzb":"maybe"}"#).unwrap_err();
        assert!(bad_from_str.to_string().contains("allow_incomplete_nzb"));
        let bad_from_value =
            serde_json::from_value::<Settings>(serde_json::json!({"local_ranges": [123]}))
                .unwrap_err();
        assert!(bad_from_value.to_string().contains("local_ranges"));

        for bad_float in [
            r#"{"allow_incomplete_nzb":1.0}"#,
            r#"{"history_limit":1.0}"#,
        ] {
            serde_json::from_str::<Settings>(bad_float).unwrap_err();
            let parsed: serde_json::Value = serde_json::from_str(bad_float).unwrap();
            serde_json::from_value::<Settings>(parsed).unwrap_err();
        }
    }
}
