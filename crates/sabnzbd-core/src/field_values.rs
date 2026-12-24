//! Secret-bearing field types for the public models.

use secrecy::SecretString;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// The masked value that stands in for a secret in errors, logs and debug output.
pub const MASKED_VALUE: &str = "********";

/// The ten-asterisk placeholder `SABnzbd` sends on the wire for withheld passwords.
const WIRE_WITHHELD_SENTINEL: &str = "**********";

/// A secret backed by [`secrecy::SecretString`] that shows [`MASKED_VALUE`] in debug output.
///
/// Serializing a secret writes the value itself, or the instance's ten-asterisk placeholder when
/// the instance withheld it. An unset model field is `Option<Secret>::None` and serializes as
/// null.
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
    /// Borrows the value, or returns `None` when the instance sent its ten-asterisk placeholder
    /// instead.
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
        serializer.serialize_str(self.expose().unwrap_or(WIRE_WITHHELD_SENTINEL))
    }
}
