//! Secret-bearing field types for the public models.

use crate::redact::Redactor;
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// The single masked value that stands in for a secret.
pub const MASKED_VALUE: &str = "********";

/// The ten-asterisk placeholder `SABnzbd` sends on the wire for withheld passwords.
const WIRE_WITHHELD_SENTINEL: &str = "**********";

/// A secret backed by [`secrecy::SecretString`] that shows the fixed mask in
/// debug output and serialized models.
/// An unset model field is `Option<Secret>::None` and serializes as null.
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "String")
)]
#[derive(Clone)]
pub struct Secret {
    value: Option<SecretString>,
}

impl Secret {
    /// Borrows the value, or returns `None` for the instance's ten-asterisk placeholder.
    ///
    /// Reading back a serialized secret gives the eight-asterisk public mask.
    pub fn expose(&self) -> Option<&str> {
        self.value
            .as_ref()
            .map(secrecy::ExposeSecret::expose_secret)
    }

    pub(crate) fn from_wire(raw: String) -> Self {
        Self {
            value: (raw != WIRE_WITHHELD_SENTINEL).then(|| SecretString::from(raw)),
        }
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        self.expose() == other.expose()
    }
}

impl Eq for Secret {}

impl From<SecretString> for Secret {
    fn from(value: SecretString) -> Self {
        Self { value: Some(value) }
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self::from(SecretString::from(value))
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Self::from(SecretString::from(value))
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_wire(raw))
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(MASKED_VALUE)
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(MASKED_VALUE)
    }
}

/// A whole URL with safe debug and serialized representations. Reading a
/// serialized model back gives the redacted URL that was written.
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "String")
)]
#[derive(Clone, Deserialize)]
#[serde(from = "String")]
pub struct RedactedUrl {
    original: SecretString,
    redacted: String,
}

impl RedactedUrl {
    /// Borrows the whole URL, including its user information and query values.
    pub fn expose(&self) -> &str {
        self.original.expose_secret()
    }

    pub(crate) fn from_parts(original: String, redacted: String) -> Self {
        Self {
            original: SecretString::from(original),
            redacted,
        }
    }
}

impl PartialEq for RedactedUrl {
    fn eq(&self, other: &Self) -> bool {
        self.expose() == other.expose() && self.redacted == other.redacted
    }
}

impl Eq for RedactedUrl {}

impl From<String> for RedactedUrl {
    fn from(value: String) -> Self {
        let safe = Redactor::without_credential().url(&value);
        Self::from_parts(value, safe)
    }
}

impl fmt::Debug for RedactedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.redacted.fmt(f)
    }
}

impl Serialize for RedactedUrl {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.redacted)
    }
}
