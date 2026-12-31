use crate::MASKED_VALUE;
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The kind of key held by a client or reported by the instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "String", description = "Known values: api_key, nzb_key.")
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CredentialKind {
    /// Full API access.
    #[doc(alias = "apikey")]
    ApiKey,
    /// Access restricted to submission and credential-independent calls.
    #[doc(alias = "nzbkey")]
    NzbKey,
}

impl fmt::Display for CredentialKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ApiKey => "api key",
            Self::NzbKey => "nzb key",
        })
    }
}

/// A single key, and the permissions the client should assume for it.
///
/// The key is held in a [`secrecy::SecretString`] and masked in debug output.
#[derive(Clone)]
#[doc(alias = "auth")]
pub struct Credential {
    kind: CredentialKind,
    key: SecretString,
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("kind", &self.kind)
            .field("key", &MASKED_VALUE)
            .finish()
    }
}

impl Credential {
    /// Creates a credential from an API key, which can authorize every call.
    #[doc(alias = "apikey")]
    pub fn api_key(key: impl Into<SecretString>) -> Self {
        Self {
            kind: CredentialKind::ApiKey,
            key: key.into(),
        }
    }
    /// Creates a credential from an NZB key, which can authorize only some calls.
    ///
    /// See [`Call::allows_nzb_key`](crate::Call::allows_nzb_key).
    #[doc(alias = "nzbkey")]
    pub fn nzb_key(key: impl Into<SecretString>) -> Self {
        Self {
            kind: CredentialKind::NzbKey,
            key: key.into(),
        }
    }
    /// Returns the declared kind of the key.
    pub const fn kind(&self) -> CredentialKind {
        self.kind
    }
    /// Borrows the unmasked key.
    pub fn expose(&self) -> &str {
        self.key.expose_secret()
    }
}

#[cfg(test)]
mod tests {
    use super::{Credential, CredentialKind};

    #[test]
    fn a_credential_hides_its_key_in_debug_output() {
        for (credential, kind) in [
            (Credential::api_key("held-key"), CredentialKind::ApiKey),
            (Credential::nzb_key("held-key"), CredentialKind::NzbKey),
        ] {
            assert_eq!(credential.kind(), kind);
            assert_eq!(credential.expose(), "held-key");
            let debug = format!("{credential:?}");
            assert!(debug.contains("********"), "{debug}");
            assert!(!debug.contains("held-key"), "{debug}");
        }
    }
}
