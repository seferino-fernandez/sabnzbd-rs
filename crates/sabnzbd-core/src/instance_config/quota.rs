use crate::{
    InvalidInput,
    decode::{parse_truncated_bytes, stored_size_bytes},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::str::FromStr;

/// A server quota retains its spelling because changing the text resets accounting.
///
/// An instance stores any text as a quota. One read from an instance or from JSON can therefore hold
/// text without an amount, such as `unlimited`, which the instance counts as zero bytes. Saving one
/// is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(into = "String")]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "String")
)]
#[doc(alias = "quota")]
pub struct ServerQuota {
    text: String,
    bytes: u64,
}

impl ServerQuota {
    /// Parses the leading amount, and retains the original text.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::ServerQuota;
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// let quota = ServerQuota::new("100G")?;
    /// assert_eq!(quota.as_str(), "100G");
    /// assert_eq!(quota.bytes(), 107_374_182_400);
    /// assert!(ServerQuota::new("unlimited").is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`InvalidInput`] when the text has no leading number, or when the amount in
    /// bytes does not fit in a [`u64`].
    pub fn new(text: impl Into<String>) -> Result<Self, InvalidInput> {
        let text = text.into();
        let bytes = parse_truncated_bytes(&text)
            .ok_or_else(|| InvalidInput::new("expected a leading number representable in bytes"))?;
        Ok(Self { text, bytes })
    }

    /// Keeps the text an instance stores, with the amount the instance reads in it.
    pub(super) fn stored(text: String) -> Self {
        let bytes = stored_size_bytes(&text);
        Self { text, bytes }
    }

    /// Returns the exact spelling stored on the instance.
    pub fn as_str(&self) -> &str {
        &self.text
    }
    /// Returns the amount in whole bytes, applying the optional binary unit.
    ///
    /// A fraction of a byte is dropped. Text without an amount gives zero.
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }
}
impl From<u64> for ServerQuota {
    fn from(bytes: u64) -> Self {
        Self {
            text: bytes.to_string(),
            bytes,
        }
    }
}
impl<'de> Deserialize<'de> for ServerQuota {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::stored)
    }
}
impl TryFrom<String> for ServerQuota {
    type Error = InvalidInput;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::new(text)
    }
}
impl TryFrom<&str> for ServerQuota {
    type Error = InvalidInput;
    fn try_from(text: &str) -> Result<Self, Self::Error> {
        Self::new(text)
    }
}
impl FromStr for ServerQuota {
    type Err = InvalidInput;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::new(text)
    }
}
impl From<ServerQuota> for String {
    fn from(quota: ServerQuota) -> Self {
        quota.text
    }
}

/// The two JSON fields describe one quota. Ignore any supplied byte count on
/// input and always derive it from the text on output.
pub(super) mod fields {
    use super::ServerQuota;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    #[derive(Serialize, Deserialize)]
    #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
    pub(in crate::instance_config) struct QuotaFields {
        #[serde(skip_serializing_if = "Option::is_none")]
        quota: Option<ServerQuota>,
        #[serde(skip_serializing_if = "Option::is_none")]
        quota_bytes: Option<u64>,
    }
    #[expect(
        clippy::ref_option,
        reason = "Serde passes the whole optional quota field by reference to serialize_with"
    )]
    pub(in crate::instance_config) fn serialize<S: Serializer>(
        quota: &Option<ServerQuota>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        QuotaFields {
            quota: quota.clone(),
            quota_bytes: quota.as_ref().map(ServerQuota::bytes),
        }
        .serialize(serializer)
    }
    pub(in crate::instance_config) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<ServerQuota>, D::Error> {
        Ok(QuotaFields::deserialize(deserializer)?.quota)
    }
}

#[cfg(test)]
mod tests {
    use super::ServerQuota;

    #[test]
    fn a_quota_keeps_its_spelling_and_cuts_off_part_of_a_byte() {
        for (text, bytes) in [
            ("  1.999 kBytes ", 2046),
            ("2m", 2 << 20),
            ("3 G", 3 << 30),
            ("4T", 4 << 40),
            ("5p", 5 << 50),
            ("17.9 anything", 17),
            ("0", 0),
        ] {
            let quota = ServerQuota::new(text).unwrap();
            assert_eq!((quota.as_str(), quota.bytes()), (text, bytes));
            assert_eq!(serde_json::to_value(&quota).unwrap(), text);
        }
        let largest = ServerQuota::new(u64::MAX.to_string()).unwrap();
        assert_eq!(ServerQuota::from(u64::MAX), largest);
    }

    #[test]
    fn a_new_quota_needs_an_amount_but_a_stored_one_may_have_none() {
        for text in ["", "   ", "about 100G", "-100", "unlimited"] {
            assert_eq!(
                ServerQuota::new(text).unwrap_err().message(),
                "expected a leading number representable in bytes"
            );
            let stored = serde_json::from_value::<ServerQuota>(text.into()).unwrap();
            assert_eq!(stored.as_str(), text);
        }
        assert_eq!(ServerQuota::stored("unlimited".into()).bytes(), 0);
    }
}
