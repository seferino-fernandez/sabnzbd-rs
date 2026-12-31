//! Failures reported by the `SABnzbd` client.

use crate::{Call, Credential, CredentialKind, decode::WireValue, redact::Redactor};
use std::fmt;

/// A failed operation, with a message that never holds the client's key.
///
/// The key and any credentials in the instance's address or a redirect are masked when the error
/// is created. The rest of the instance's own wording is kept as sent, up to 8 KiB. A message that
/// holds the key in URL-encoded form is masked whole.
///
/// ```no_run
/// use sabnzbd_core::{Error, SabnzbdClient};
/// # async fn pause(client: &SabnzbdClient) -> Result<(), Error> {
/// client.queue().pause().await.inspect_err(|error| match error {
///     Error::AccessDenied { reason, .. } => eprintln!("Access denied: {reason}"),
///     error if error.outcome_unknown() => eprintln!("Check the queue before repeating the pause"),
///     error => eprintln!("{error}"),
/// })?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors common to every call
///
/// Any method that sends a request can return these. The method's own documentation adds the
/// conditions that are particular to it.
///
/// - [`Error::NzbKeyNotAllowed`]: the client holds an NZB key and [`Call::allows_nzb_key`] is
///   false for the call. Nothing is sent.
/// - [`Error::Transport`]: the HTTP exchange did not complete, for example because of a
///   timeout.
/// - [`Error::Redirected`]: the instance answered with a redirect, which the client never
///   follows.
/// - [`Error::AccessDenied`]: the instance refused the key, the caller's address or the
///   hostname.
/// - [`Error::UnexpectedHttpStatus`]: the instance or a proxy answered with any other status
///   than 200.
/// - [`Error::ReplyTooLarge`]: the decoded reply is over 64 MiB.
/// - [`Error::Deserialization`]: the reply does not have the expected shape.
/// - [`Error::InstanceFailure`]: the instance refused the call, with its explanation when it
///   gave one.
/// - [`Error::Unsupported`]: the instance does not implement the call.
///
/// After a failure, [`Error::outcome_unknown`] tells whether the request could have taken
/// effect. The client never repeats a request.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The client could not be configured.
    #[error(transparent)]
    LocalConfig(#[from] LocalConfigError),
    /// A local input rule refused the call.
    #[error(transparent)]
    InvalidInput(#[from] InvalidInput),
    /// The credential cannot authorize this call.
    #[non_exhaustive]
    #[error("nzb key cannot authorize {call}")]
    NzbKeyNotAllowed {
        /// Operation refused locally.
        call: Call,
    },
    /// The HTTP exchange did not complete.
    #[error(transparent)]
    Transport(TransportError),
    /// The instance redirected the request.
    #[non_exhaustive]
    #[error("redirected (http {status}){suffix}", suffix = location.as_ref().map_or_default(|s| format!(" to {s}")))]
    Redirected {
        /// HTTP status.
        status: u16,
        /// Location with its credentials and query values masked, when supplied.
        location: Option<String>,
    },
    /// A status outside the `SABnzbd` reply protocol.
    #[non_exhaustive]
    #[error("unexpected http status {status}")]
    UnexpectedHttpStatus {
        /// HTTP status.
        status: u16,
    },
    /// The instance answered HTTP 200, but the decoded reply exceeded the byte limit.
    #[non_exhaustive]
    #[error("{call} reply exceeds the {limit} byte limit")]
    ReplyTooLarge {
        /// Requested operation.
        call: Call,
        /// Maximum decoded reply size in bytes.
        limit: u64,
    },
    /// The instance returned a malformed reply.
    #[non_exhaustive]
    #[error("could not decode {call} reply")]
    Deserialization {
        /// Requested operation.
        call: Call,
        /// Safe detail about the failed decoding.
        source: DeserializationError,
    },
    /// The instance refused access.
    #[non_exhaustive]
    #[error("access denied with {kind}: {reason}{detail}", detail = explanation.as_ref().map_or_default(|s| format!(": {s}")))]
    AccessDenied {
        /// Reason stated by the instance.
        reason: AccessDeniedReason,
        /// The instance's own explanation, in its configured language, when it gave one.
        ///
        /// `SABnzbd` 5.2 and later explain some external access refusals. The text can name the
        /// address of a proxy and the setting to change.
        explanation: Option<String>,
        /// Credential the client holds.
        kind: CredentialKind,
    },
    /// The instance has locked its configuration.
    #[error("instance configuration locked")]
    InstanceConfigLocked,
    /// The request named an unknown target.
    #[non_exhaustive]
    #[error("{what} not found")]
    NotFound {
        /// Kind of the missing target.
        what: NotFoundKind,
    },
    /// The instance does not implement this call.
    #[non_exhaustive]
    #[error("instance does not support {call}")]
    Unsupported {
        /// Unsupported operation.
        call: Call,
    },
    /// An otherwise unclassified instance refusal.
    #[error(transparent)]
    InstanceFailure(InstanceFailure),
}

impl Error {
    /// Returns whether the request could have taken effect before the failure.
    ///
    /// An HTTP 4xx other than 408 and 429 returns false because the instance or its proxy
    /// refused the request before any call ran. HTTP 408, 429, and 5xx return true.
    ///
    /// A reply over the size limit returns true because the instance answered HTTP 200, so the
    /// call ran.
    ///
    /// Sending plain HTTP to an HTTPS port counts as true. The entire request, including its
    /// key, may already have crossed the wire unencrypted.
    pub fn outcome_unknown(&self) -> bool {
        match self {
            Self::Transport(error) => !error.is_connect(),
            Self::UnexpectedHttpStatus { status } => {
                matches!(status, 408 | 429) || !(400..=499).contains(status)
            }
            Self::Deserialization { .. } | Self::ReplyTooLarge { .. } => true,
            Self::LocalConfig(_)
            | Self::InvalidInput(_)
            | Self::NzbKeyNotAllowed { .. }
            | Self::Redirected { .. }
            | Self::AccessDenied { .. }
            | Self::InstanceConfigLocked
            | Self::NotFound { .. }
            | Self::Unsupported { .. }
            | Self::InstanceFailure(_) => false,
        }
    }

    /// Returns the message for this error, which never holds the client's key.
    ///
    /// See [`Error`] for what is masked.
    pub fn public_message(&self) -> String {
        self.to_string()
    }

    /// Returns whether this error reports a missing target ([`Error::NotFound`]).
    pub const fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound { .. })
    }

    pub(crate) fn denied(
        credential: &Credential,
        reason: AccessDeniedReason,
        explanation: Option<&str>,
    ) -> Self {
        Self::AccessDenied {
            kind: credential.kind(),
            reason,
            explanation: explanation.map(|text| Redactor::new(credential).error_text(text)),
        }
    }

    pub(crate) const fn silent_refusal(call: Call) -> Self {
        Self::InstanceFailure(InstanceFailure {
            call,
            message: None,
        })
    }

    pub(crate) fn refusal(
        call: Call,
        value: &WireValue<'_>,
        credential: &Credential,
    ) -> Result<Self, &'static str> {
        let text = value.text("error")?;
        Ok(match text.as_str() {
            "Configuration locked" => Self::InstanceConfigLocked,
            "item does not exist" => Self::NotFound {
                what: NotFoundKind::Job,
            },
            "Config item does not exist" => Self::NotFound {
                what: NotFoundKind::Setting,
            },
            "file does not exist" => Self::NotFound {
                what: NotFoundKind::NzbPath,
            },
            "not implemented" => Self::Unsupported { call },
            _ => Self::InstanceFailure(InstanceFailure {
                call,
                message: Some(Redactor::new(credential).error_text(&text)),
            }),
        })
    }

    pub(crate) fn invalid_or_missing(call: Call, field: &str, credential: &Credential) -> Self {
        Self::decode(
            call,
            &format!("invalid or missing field {field}"),
            credential,
        )
    }

    pub(crate) fn decode(call: Call, message: &str, credential: &Credential) -> Self {
        Self::Deserialization {
            call,
            source: DeserializationError(Redactor::new(credential).error_text(message)),
        }
    }
}

/// A local rule and its explanation.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct InvalidInput {
    message: String,
}
impl InvalidInput {
    pub(crate) fn new(message: &str) -> Self {
        Self {
            message: message.into(),
        }
    }
    /// Returns the explanation, which is safe to display.
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// Safe diagnostic from the reply decoder.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct DeserializationError(String);
impl DeserializationError {
    /// Returns the diagnostic text, which is safe to display.
    pub fn message(&self) -> &str {
        &self.0
    }
}

/// An HTTP failure with its credential-free address and original cause.
#[derive(Debug, thiserror::Error)]
#[error("{description} for {base_url}")]
pub struct TransportError {
    base_url: String,
    description: &'static str,
    #[source]
    source: reqwest::Error,
}

impl TransportError {
    pub(crate) fn from_request(base_url: String, source: reqwest::Error) -> Self {
        let description = if source.is_timeout() {
            "request timed out"
        } else if source.is_connect() {
            "connection failed"
        } else {
            "request failed"
        };
        Self {
            base_url,
            description,
            source: source.without_url(),
        }
    }
    /// Returns whether connecting to the instance failed.
    pub fn is_connect(&self) -> bool {
        self.source.is_connect()
    }
    /// Returns whether the configured timeout expired.
    pub fn is_timeout(&self) -> bool {
        self.source.is_timeout()
    }
}

/// A false status flag, with any explanation the instance gave.
#[derive(Debug, thiserror::Error)]
#[error("instance refused {call}{detail}", detail = message.as_ref().map_or_default(|s| format!(": {s}")))]
pub struct InstanceFailure {
    call: Call,
    message: Option<String>,
}
impl InstanceFailure {
    /// Returns the refused operation.
    pub const fn call(&self) -> Call {
        self.call
    }
    /// Returns the instance's explanation, with the client's key masked and at most 8 KiB of text,
    /// when it gave one.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }
}

/// Why the instance denied access.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum AccessDeniedReason {
    /// A key was missing.
    KeyRequired,
    /// The supplied key was refused.
    #[doc(alias = "badkey")]
    KeyIncorrect,
    /// The instance disallows this external client.
    #[doc(alias = "inet_exposure")]
    ExternalAccessDenied,
    /// The request hostname is not in the instance's `host_whitelist`. An IP address, `localhost`
    /// and a name ending in `.local` are always accepted. A username and password on the instance
    /// turn the check off, but from 5.2.1 on not for a local client when `inet_exposure` is 5.
    HostnameVerificationFailed,
    /// The refusal had no text. `SABnzbd` sends none when its API warnings are off.
    NotStated,
    /// The refusal had text that `SABnzbd` is not known to send. A proxy in front of the instance
    /// may have refused the request.
    Unrecognized,
}
impl fmt::Display for AccessDeniedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::KeyRequired => "key required",
            Self::KeyIncorrect => "key incorrect",
            Self::ExternalAccessDenied => "external access denied",
            Self::HostnameVerificationFailed => "hostname verification failed",
            Self::NotStated => {
                "check the key, external access and hostname verification; try version()"
            }
            Self::Unrecognized => "refused with an unrecognized reply, possibly from a proxy",
        })
    }
}

/// The kind of target missing from the instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum NotFoundKind {
    /// A queue or history job.
    Job,
    /// An instance setting.
    Setting,
    /// An NZB file on the instance.
    NzbPath,
    /// A configured server.
    Server,
    /// A configured category.
    Category,
    /// An RSS feed.
    RssFeed,
    /// A sorter.
    Sorter,
    /// A configured indexer.
    Indexer,
}
impl fmt::Display for NotFoundKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Job => "job",
            Self::Setting => "setting",
            Self::NzbPath => "nzb path",
            Self::Server => "server",
            Self::Category => "category",
            Self::RssFeed => "rss feed",
            Self::Sorter => "sorter",
            Self::Indexer => "indexer",
        })
    }
}

/// A configuration problem with its setting and the layer that supplied it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LocalConfigError {
    /// Invalid base URL.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: invalid base url")]
    InvalidBaseUrl {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
    /// Empty key.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: empty key")]
    EmptyKey {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
    /// Invalid certificate.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: invalid certificate")]
    InvalidCertificate {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
    /// HTTPS requires the `rustls` or `native-tls` feature.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: https requires rustls or native-tls")]
    TlsNotCompiled {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
    /// Could not set up the HTTP client, for example because HTTPS needs trusted certificates and
    /// the system has none.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: could not set up the http client")]
    ClientSetup {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
        /// What the HTTP library reported.
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// Could not read file.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: {detail}")]
    File {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
        /// File operation that failed, with no secret-file contents or setting value.
        detail: String,
    },
    /// Could not parse configuration.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: {detail}")]
    Parse {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
        /// Source location and parser message with quoted values masked.
        detail: String,
    },
    /// Invalid value.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: invalid value")]
    InvalidValue {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
    /// Unknown setting.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: unknown setting")]
    UnknownSetting {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
    /// Both keys configured.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: both keys configured")]
    BothKeys {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
    /// No credential configured.
    #[non_exhaustive]
    #[error("{layer} setting {setting}: no credential configured")]
    NoCredential {
        /// Name of the affected setting.
        setting: String,
        /// Configuration layer that supplied it.
        layer: &'static str,
    },
}

#[cfg(test)]
mod tests {
    use super::{Call, Credential, Error, NotFoundKind};
    use crate::{MASKED_VALUE, decode::WireValue};

    fn decode_message(message: &str, credential: &Credential) -> String {
        let Error::Deserialization { source, .. } =
            Error::decode(Call::Version, message, credential)
        else {
            panic!("expected deserialization error");
        };
        source.message().to_owned()
    }

    #[test]
    fn decode_error_masks_the_held_key_and_caps_at_8kib() {
        let credential = Credential::api_key("hunter2\"&tail");

        assert_eq!(
            decode_message(r#"{"k":"hunter2\"&tail"}"#, &credential),
            r#"{"k":"********"}"#
        );
        assert_eq!(
            decode_message("q=hunter2%22%26tail", &credential),
            MASKED_VALUE
        );

        let long = format!("{}é", "a".repeat(8191));
        assert_eq!(decode_message(&long, &credential).len(), 8191);
    }

    /// These texts are constants in `SABnzbd`, also when its language is not English.
    #[test]
    fn a_known_refusal_has_its_own_error() {
        let credential = Credential::api_key("held-key");
        let refusal = |text: &str| {
            let json = format!("{text:?}");
            let value = WireValue::parse(json.as_bytes()).unwrap();
            Error::refusal(Call::Version, &value, &credential).unwrap()
        };
        assert!(matches!(
            refusal("Configuration locked"),
            Error::InstanceConfigLocked
        ));
        for (text, expected) in [
            ("item does not exist", "job not found"),
            ("Config item does not exist", "setting not found"),
            ("file does not exist", "nzb path not found"),
        ] {
            let not_found = refusal(text);
            assert!(not_found.is_not_found(), "{text}");
            assert_eq!(not_found.to_string(), expected);
        }
        assert!(matches!(
            refusal("not implemented"),
            Error::Unsupported {
                call: Call::Version
            }
        ));
        assert!(matches!(
            refusal("disk full, held-key"),
            Error::InstanceFailure(detail)
                if detail.call() == Call::Version
                    && detail.message() == Some("disk full, ********")
        ));
    }

    #[test]
    fn public_message_and_is_not_found_match_error_state() {
        let not_found = Error::NotFound {
            what: NotFoundKind::Job,
        };
        assert!(not_found.is_not_found());
        assert_eq!(not_found.public_message(), "job not found");

        let locked = Error::InstanceConfigLocked;
        assert!(!locked.is_not_found());
        assert_eq!(locked.public_message(), locked.to_string());
    }
}
