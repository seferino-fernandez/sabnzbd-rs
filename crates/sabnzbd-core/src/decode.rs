//! Shared conversions for `SABnzbd` replies and their public models. A failed conversion is reported
//! by the caller with the wire field name, never the possibly sensitive value.

mod wire;
#[cfg(test)]
mod wire_tests;

pub(crate) use wire::{WireObject, WireValue, parse_truncated_bytes, stored_size_bytes};

/// Reads a reply written out in a test.
#[cfg(test)]
pub(crate) fn test_reply(text: &str) -> WireObject<'_> {
    let reply = WireValue::parse(text.as_bytes()).expect("a test reply is JSON");
    reply.as_object().expect("a test reply is an object")
}

use crate::{Outcome, transport::DecodeError};
use std::time::Duration;

pub(crate) type Decoded<T> = Result<T, &'static str>;

pub(crate) trait ReplyEnum: Sized {
    fn known(text: &str) -> Option<Self>;
    fn unrecognized(text: String) -> Self;
}

macro_rules! reply_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$variant_meta:meta])* $variant:ident($json_name:literal) => $($label:literal)|+),+ $(,)? }) => {
        $(#[$meta])*
        ///
        /// A value named in a later release stops decoding to `Unrecognized`.
        #[non_exhaustive]
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(
            with = "String", description = format!("Known values: {}.", [$($json_name),+].join(", "))
        ))]
        pub enum $name {
            $($(#[$variant_meta])* #[doc = stringify!($variant)] #[serde(rename = $json_name)] $variant,)+
            /// Unrecognized text from the instance.
            #[serde(untagged)]
            Unrecognized(String),
        }

        impl $crate::decode::ReplyEnum for $name {
            fn known(text: &str) -> Option<Self> {
                match text {
                    $($($label)|+ => Some(Self::$variant),)+
                    $(name if name.eq_ignore_ascii_case($json_name) => Some(Self::$variant),)+
                    _ => None,
                }
            }
            fn unrecognized(text: String) -> Self {
                Self::Unrecognized(text)
            }
        }
    };
}

pub(crate) use reply_enum;

#[cfg(feature = "schema")]
#[derive(schemars::JsonSchema)]
#[schemars(with = "String", extend("format" = "date-time"), inline)]
pub(crate) struct Timestamp;

#[cfg(feature = "schema")]
#[derive(schemars::JsonSchema)]
#[schemars(with = "String", extend("format" = "date"), inline)]
pub(crate) struct Date;

pub(crate) mod seconds {
    use super::Duration;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        value: &Duration,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(value.as_secs())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Duration, D::Error> {
        u64::deserialize(de).map(Duration::from_secs)
    }
}

pub(crate) mod optional_seconds {
    use super::Duration;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[expect(
        clippy::ref_option,
        reason = "Serde passes a reference to the complete Option field to serialize_with"
    )]
    pub(crate) fn serialize<S: Serializer>(
        value: &Option<Duration>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.as_ref().map(Duration::as_secs).serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        de: D,
    ) -> Result<Option<Duration>, D::Error> {
        Ok(Option::<u64>::deserialize(de)?.map(Duration::from_secs))
    }
}

pub(crate) mod signed_seconds {
    use jiff::SignedDuration;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        value: &SignedDuration,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(value.as_secs())
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        de: D,
    ) -> Result<SignedDuration, D::Error> {
        i64::deserialize(de).map(SignedDuration::from_secs)
    }
}

pub(crate) mod optional_signed_seconds {
    use jiff::SignedDuration;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[expect(
        clippy::ref_option,
        reason = "Serde passes a reference to the complete Option field to serialize_with"
    )]
    pub(crate) fn serialize<S: Serializer>(
        value: &Option<SignedDuration>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value
            .as_ref()
            .map(SignedDuration::as_secs)
            .serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        de: D,
    ) -> Result<Option<SignedDuration>, D::Error> {
        Ok(Option::<i64>::deserialize(de)?.map(SignedDuration::from_secs))
    }
}

pub(crate) fn outcome(root: &WireObject<'_>) -> Result<Outcome, DecodeError> {
    let value = root.object("value").map_err(DecodeError::InvalidField)?;
    let passed = value
        .get("result")
        .and_then(|flag| flag.boolean())
        .ok_or("value.result")?;
    let message = match value.get("message") {
        Some(text) => text.optional_text("value.message")?,
        None => None,
    };
    Ok(Outcome { passed, message })
}

#[cfg(test)]
mod tests {
    use super::{outcome, test_reply};
    use crate::{Outcome, transport::DecodeError};

    #[test]
    fn an_outcome_has_a_result_and_may_have_a_message() {
        for (reply, passed, message) in [
            (
                r#"{"value": {"result": true, "message": "/a.zip"}}"#,
                true,
                Some("/a.zip"),
            ),
            (
                r#"{"value": {"result": 0, "message": "服务器需要密码"}}"#,
                false,
                Some("服务器需要密码"),
            ),
            (
                r#"{"value": {"result": false, "message": false}}"#,
                false,
                None,
            ),
            (r#"{"value": {"result": true}}"#, true, None),
        ] {
            let message = message.map(str::to_owned);
            assert_eq!(
                outcome(&test_reply(reply)).unwrap(),
                Outcome { passed, message }
            );
        }
        assert_eq!(
            outcome(&test_reply(r#"{"value": {"message": "x"}}"#)).unwrap_err(),
            DecodeError::InvalidOrMissing("value.result")
        );
        assert_eq!(
            outcome(&test_reply(r#"{"value": true}"#)).unwrap_err(),
            DecodeError::InvalidField("value")
        );
    }
}
