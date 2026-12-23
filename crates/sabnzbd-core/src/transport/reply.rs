use crate::decode::{WireObject, WireValue};
use crate::redact::Redactor;
use crate::{
    AccessDeniedReason, Call, Credential, Error, InvalidInput, JobFileId, JobId, NotFoundKind,
};

/// Errors produced by a handle's wire-to-model conversion closure.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum DecodeError {
    InvalidField(&'static str),
    InvalidOrMissing(&'static str),
    NotFound(NotFoundKind),
    AccessDenied(AccessDeniedReason),
}

impl DecodeError {
    pub(super) fn into_error(self, call: Call, credential: &Credential) -> Error {
        match self {
            Self::InvalidField(field) => {
                Error::decode(call, &format!("invalid field {field}"), credential)
            }
            Self::InvalidOrMissing(field) => Error::invalid_or_missing(call, field, credential),
            Self::NotFound(what) => Error::NotFound { what },
            Self::AccessDenied(reason) => Error::denied(credential, reason),
        }
    }
}

impl From<&'static str> for DecodeError {
    fn from(field: &'static str) -> Self {
        Self::InvalidOrMissing(field)
    }
}

impl From<NotFoundKind> for DecodeError {
    fn from(what: NotFoundKind) -> Self {
        Self::NotFound(what)
    }
}

impl From<AccessDeniedReason> for DecodeError {
    fn from(reason: AccessDeniedReason) -> Self {
        Self::AccessDenied(reason)
    }
}

/// Protocol-level refusal overrides beyond the standard `status` flag check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RefusalMode {
    /// Standard: top-level `status` in `{false, 0, "0"}` refuses the call.
    Standard,
    /// `addurl`/`addfile`/`addlocalfile`: bare JSON `false` root also refuses the call.
    AllowBareFalseRoot,
    /// `queue/rename` and `change_cat`: `status: false` without `error` is `NotFound(Job)`.
    JobNotFoundOnSilentFalse,
    /// `queue/delete`, `queue/purge`, `queue/delete_nzf`: `status: false` without `error`
    /// and with an empty primary array succeeds with an empty list.
    EmptyArrayOnSilentFalse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum IdField {
    JobIds,
    FileIds,
}

impl IdField {
    const fn name(self) -> &'static str {
        match self {
            Self::JobIds => "nzo_ids",
            Self::FileIds => "nzf_ids",
        }
    }
}

/// Binds a typed ID returned by delete/add calls to its wire array field.
pub(crate) trait ReplyId: TryFrom<String, Error = InvalidInput> {
    const FIELD: IdField;
}

impl ReplyId for JobId {
    const FIELD: IdField = IdField::JobIds;
}

impl ReplyId for JobFileId {
    const FIELD: IdField = IdField::FileIds;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PositionShape {
    Flat,
    Nested,
}

/// A validated JSON object reply parsed once with read-time redaction.
pub(super) struct JsonReply<'a> {
    call: Call,
    field: &'static str,
    refusal: RefusalMode,
    credential: &'a Credential,
    root: WireObject<'a>,
}

impl<'a> JsonReply<'a> {
    fn parse(
        call: Call,
        bytes: &'a [u8],
        field: &'static str,
        refusal: RefusalMode,
        credential: &'a Credential,
    ) -> Result<Self, Error> {
        let root = WireValue::parse(bytes, Redactor::new(credential)).map_err(|error| {
            Error::decode(
                call,
                &format!(
                    "invalid json at line {} column {}",
                    error.line(),
                    error.column()
                ),
                credential,
            )
        })?;
        if refusal == RefusalMode::AllowBareFalseRoot && root.is_false() {
            return Err(Error::silent_refusal(call));
        }
        let Some(root) = root.as_object() else {
            return Err(Error::decode(
                call,
                &format!("invalid field {field}"),
                credential,
            ));
        };
        let reply = Self {
            call,
            field,
            refusal,
            credential,
            root,
        };
        reply.check_refusal()?;
        Ok(reply)
    }

    fn field_error(&self, problem: &str, field: &str) -> Error {
        Error::decode(
            self.call,
            &format!("{problem} field {field}"),
            self.credential,
        )
    }

    fn require_primary(&self) -> Result<(), Error> {
        self.root
            .get(self.field)
            .map(|_| ())
            .ok_or_else(|| self.field_error("missing", self.field))
    }

    fn check_refusal(&self) -> Result<(), Error> {
        let refused = self.root.get("status").and_then(|v| v.boolean()) == Some(false);
        if !refused {
            return Ok(());
        }
        let error_field = self.root.get("error").filter(|value| !value.is_null());
        let Some(error_value) = error_field else {
            if self.refusal == RefusalMode::JobNotFoundOnSilentFalse {
                return Err(Error::NotFound {
                    what: NotFoundKind::Job,
                });
            }
            if self.refusal == RefusalMode::EmptyArrayOnSilentFalse
                && self
                    .root
                    .get(self.field)
                    .is_some_and(|value| value.is_empty_array())
            {
                return Ok(());
            }
            return Err(Error::silent_refusal(self.call));
        };
        let Ok(error) = Error::refusal(self.call, &error_value) else {
            return Err(Error::decode(
                self.call,
                "expected text in field error",
                self.credential,
            ));
        };
        Err(error)
    }

    fn check_status_flag(&self) -> Result<(), Error> {
        let Some(flag) = self.root.get("status") else {
            return Err(self.field_error("missing", "status"));
        };
        let allow_empty_false = self.refusal == RefusalMode::EmptyArrayOnSilentFalse;
        match flag.boolean() {
            Some(true) => Ok(()),
            Some(false) if allow_empty_false => Ok(()),
            Some(false) | None => Err(self.field_error("invalid", "status")),
        }
    }

    pub(super) fn decode<T, E>(
        &self,
        convert: impl FnOnce(&WireObject<'_>) -> Result<T, E>,
    ) -> Result<T, Error>
    where
        E: Into<DecodeError>,
    {
        self.require_primary()?;
        convert(&self.root).map_err(|error| error.into().into_error(self.call, self.credential))
    }

    pub(super) fn decode_with_status<T, E>(
        &self,
        convert: impl FnOnce(&WireObject<'_>) -> Result<T, E>,
    ) -> Result<T, Error>
    where
        E: Into<DecodeError>,
    {
        self.require_primary()?;
        self.check_status_flag()?;
        convert(&self.root).map_err(|error| error.into().into_error(self.call, self.credential))
    }

    fn id_strings(&self, field: IdField) -> Result<Vec<String>, Error> {
        self.require_primary()?;
        self.root
            .plain_text_list(field.name())
            .map_err(|_invalid| self.field_error("invalid", field.name()))
    }
}

pub(super) fn parse_body<'a>(
    call: Call,
    bytes: &'a [u8],
    field: &'static str,
    credential: &'a Credential,
) -> Result<JsonReply<'a>, Error> {
    JsonReply::parse(call, bytes, field, RefusalMode::Standard, credential)
}

pub(super) fn acknowledged(
    call: Call,
    bytes: &[u8],
    refusal: RefusalMode,
    credential: &Credential,
) -> Result<(), Error> {
    let reply = JsonReply::parse(call, bytes, "status", refusal, credential)?;
    reply.check_status_flag()
}

pub(super) fn echo_ids(call: Call, bytes: &[u8], credential: &Credential) -> Result<(), Error> {
    let reply = JsonReply::parse(
        call,
        bytes,
        IdField::JobIds.name(),
        RefusalMode::Standard,
        credential,
    )?;
    // These calls echo the input IDs even for unknown jobs.
    reply.id_strings(IdField::JobIds)?;
    reply.check_status_flag()
}

pub(super) fn ids<T: ReplyId>(
    call: Call,
    bytes: &[u8],
    refusal: RefusalMode,
    credential: &Credential,
) -> Result<Vec<T>, Error> {
    let field = T::FIELD;
    let reply = JsonReply::parse(call, bytes, field.name(), refusal, credential)?;
    let raw = reply.id_strings(field)?;
    reply.check_status_flag()?;
    raw.into_iter()
        .map(|id| T::try_from(id).map_err(|_invalid| reply.field_error("invalid", field.name())))
        .collect()
}

pub(super) fn position(
    call: Call,
    bytes: &[u8],
    shape: PositionShape,
    credential: &Credential,
) -> Result<u32, Error> {
    let primary = match shape {
        PositionShape::Flat => "position",
        PositionShape::Nested => "result",
    };
    let reply = JsonReply::parse(call, bytes, primary, RefusalMode::Standard, credential)?;
    reply.require_primary()?;
    let nested;
    let container = match shape {
        PositionShape::Flat => &reply.root,
        PositionShape::Nested => {
            nested = reply
                .root
                .object("result")
                .map_err(|_invalid| reply.field_error("invalid", "result"))?;
            &nested
        }
    };
    let Some(position) = container.get("position").filter(|value| !value.is_null()) else {
        return Err(reply.field_error("missing", "position"));
    };
    let number = position.signed();
    if number == Some(-1) {
        return Err(Error::NotFound {
            what: NotFoundKind::Job,
        });
    }
    number
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| reply.field_error("invalid", "position"))
}

pub(super) fn log(call: Call, bytes: &[u8], credential: &Credential) -> Result<String, Error> {
    let text = str::from_utf8(bytes).map_err(|error| {
        Error::decode(
            call,
            &format!("invalid utf-8 in the log at byte {}", error.valid_up_to()),
            credential,
        )
    })?;
    Ok(Redactor::new(credential).log(text).into_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        DecodeError, PositionShape, RefusalMode, acknowledged, echo_ids, ids, log, parse_body,
        position,
    };
    use crate::{
        AccessDeniedReason, Call, Credential, CredentialKind, Error, JobFileId, JobId, NotFoundKind,
    };

    fn cred() -> Credential {
        Credential::api_key("super-secret-api-key")
    }

    fn assert_decode_message(error: Error, expected_call: Call, expected: &str) {
        let Error::Deserialization { call, source } = error else {
            panic!("expected Deserialization({expected:?}), got {error:?}");
        };
        assert_eq!(call, expected_call);
        assert_eq!(source.message(), expected);
    }

    #[test]
    fn uniform_status_flag_refusal_applies_to_data_calls() {
        let credential = cred();
        for body in [
            br#"{"status":false,"error":"refused"}"#.as_slice(),
            br#"{"status":0,"error":"refused"}"#.as_slice(),
            br#"{"status":"0","error":"refused"}"#.as_slice(),
        ] {
            let error = parse_body(Call::Version, body, "version", &credential)
                .and_then(|reply| {
                    reply.decode(|root| {
                        root.plain_text("version")
                            .map_err(DecodeError::InvalidField)
                    })
                })
                .unwrap_err();
            assert!(
                matches!(error, Error::InstanceFailure(ref failure) if failure.message() == Some("refused")),
                "unexpected error for {}: {error:?}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[test]
    fn malformed_json_and_non_string_error_diagnostics() {
        let credential = cred();
        let truncated = acknowledged(
            Call::QueuePause,
            br#"{"status":false,"error":"unclosed"#,
            RefusalMode::Standard,
            &credential,
        )
        .unwrap_err();
        assert_decode_message(
            truncated,
            Call::QueuePause,
            "invalid json at line 1 column 33",
        );

        let non_text_error = acknowledged(
            Call::QueuePause,
            br#"{"status":false,"error":123}"#,
            RefusalMode::Standard,
            &credential,
        )
        .unwrap_err();
        assert_decode_message(
            non_text_error,
            Call::QueuePause,
            "expected text in field error",
        );

        let bare_false = acknowledged(
            Call::QueuePause,
            b"false",
            RefusalMode::Standard,
            &credential,
        )
        .unwrap_err();
        assert_decode_message(bare_false, Call::QueuePause, "invalid field status");
    }

    #[test]
    fn acknowledged_enforces_uniform_missing_and_invalid_status() {
        let credential = cred();
        for ok in [
            br#"{"status":true}"#.as_slice(),
            br#"{"status":1}"#.as_slice(),
            br#"{"status":"1"}"#.as_slice(),
        ] {
            acknowledged(Call::QueuePause, ok, RefusalMode::Standard, &credential).unwrap();
        }

        let missing =
            acknowledged(Call::QueuePause, b"{}", RefusalMode::Standard, &credential).unwrap_err();
        assert_decode_message(missing, Call::QueuePause, "missing field status");

        for bad in [
            br#"{"status":"yes"}"#.as_slice(),
            br#"{"status":2}"#.as_slice(),
            br#"{"status":null}"#.as_slice(),
        ] {
            let error = acknowledged(Call::QueuePause, bad, RefusalMode::Standard, &credential)
                .unwrap_err();
            assert_decode_message(error, Call::QueuePause, "invalid field status");
        }
    }

    #[test]
    fn job_ack_maps_silent_false_to_not_found_but_keeps_explicit_errors() {
        let credential = cred();
        let not_found = acknowledged(
            Call::QueueRename,
            br#"{"status":false}"#,
            RefusalMode::JobNotFoundOnSilentFalse,
            &credential,
        )
        .unwrap_err();
        assert!(matches!(
            not_found,
            Error::NotFound {
                what: NotFoundKind::Job
            }
        ));

        let failure = acknowledged(
            Call::QueueRename,
            br#"{"status":false,"error":"cannot rename"}"#,
            RefusalMode::JobNotFoundOnSilentFalse,
            &credential,
        )
        .unwrap_err();
        assert!(matches!(
            failure,
            Error::InstanceFailure(ref detail) if detail.message() == Some("cannot rename")
        ));
    }

    #[test]
    fn echo_ids_and_add_and_delete_ids_cover_protocol_rules() {
        let credential = cred();
        echo_ids(
            Call::QueuePauseJobs,
            br#"{"status":true,"nzo_ids":["SABnzbd_nzo_1"]}"#,
            &credential,
        )
        .unwrap();
        let missing =
            echo_ids(Call::QueuePauseJobs, br#"{"status":true}"#, &credential).unwrap_err();
        assert_decode_message(missing, Call::QueuePauseJobs, "missing field nzo_ids");

        let bare_false = ids::<JobId>(
            Call::QueueAddUrl,
            b"false",
            RefusalMode::AllowBareFalseRoot,
            &credential,
        )
        .unwrap_err();
        assert!(matches!(
            bare_false,
            Error::InstanceFailure(ref detail) if detail.message().is_none()
        ));

        let blank_id = ids::<JobId>(
            Call::QueueAddUrl,
            br#"{"status":true,"nzo_ids":["   "]}"#,
            RefusalMode::AllowBareFalseRoot,
            &credential,
        )
        .unwrap_err();
        assert_decode_message(blank_id, Call::QueueAddUrl, "invalid field nzo_ids");

        let empty_jobs = ids::<JobId>(
            Call::QueueDelete,
            br#"{"status":false,"nzo_ids":[]}"#,
            RefusalMode::EmptyArrayOnSilentFalse,
            &credential,
        )
        .unwrap();
        assert_eq!(empty_jobs, Vec::<JobId>::new());

        let empty_files = ids::<JobFileId>(
            Call::QueueDeleteFiles,
            br#"{"status":false,"nzf_ids":[]}"#,
            RefusalMode::EmptyArrayOnSilentFalse,
            &credential,
        )
        .unwrap();
        assert_eq!(empty_files, Vec::<JobFileId>::new());

        let refused_empty = ids::<JobId>(
            Call::QueueDelete,
            br#"{"status":false,"nzo_ids":[],"error":"denied"}"#,
            RefusalMode::EmptyArrayOnSilentFalse,
            &credential,
        )
        .unwrap_err();
        assert!(matches!(refused_empty, Error::InstanceFailure(_)));

        let refused_non_empty = ids::<JobId>(
            Call::QueueDelete,
            br#"{"status":false,"nzo_ids":["SABnzbd_nzo_1"]}"#,
            RefusalMode::EmptyArrayOnSilentFalse,
            &credential,
        )
        .unwrap_err();
        assert!(matches!(refused_non_empty, Error::InstanceFailure(_)));
    }

    #[test]
    fn flat_position_handles_value_not_found_and_diagnostics() {
        let credential = cred();
        assert_eq!(
            position(
                Call::QueueSetPriority,
                br#"{"position":2}"#,
                PositionShape::Flat,
                &credential
            )
            .unwrap(),
            2
        );
        assert!(matches!(
            position(
                Call::QueueSetPriority,
                br#"{"position":-1}"#,
                PositionShape::Flat,
                &credential
            ),
            Err(Error::NotFound {
                what: NotFoundKind::Job
            })
        ));
        assert_decode_message(
            position(
                Call::QueueSetPriority,
                b"{}",
                PositionShape::Flat,
                &credential,
            )
            .unwrap_err(),
            Call::QueueSetPriority,
            "missing field position",
        );
        assert_decode_message(
            position(
                Call::QueueSetPriority,
                br#"{"position":-2}"#,
                PositionShape::Flat,
                &credential,
            )
            .unwrap_err(),
            Call::QueueSetPriority,
            "invalid field position",
        );
    }

    #[test]
    fn nested_position_handles_value_not_found_and_diagnostics() {
        let credential = cred();
        assert_eq!(
            position(
                Call::QueueMoveJob,
                br#"{"result":{"position":4}}"#,
                PositionShape::Nested,
                &credential
            )
            .unwrap(),
            4
        );
        assert!(matches!(
            position(
                Call::QueueMoveJob,
                br#"{"result":{"position":-1}}"#,
                PositionShape::Nested,
                &credential
            ),
            Err(Error::NotFound {
                what: NotFoundKind::Job
            })
        ));
        assert_decode_message(
            position(
                Call::QueueMoveJob,
                b"{}",
                PositionShape::Nested,
                &credential,
            )
            .unwrap_err(),
            Call::QueueMoveJob,
            "missing field result",
        );
        assert_decode_message(
            position(
                Call::QueueMoveJob,
                br#"{"result":{}}"#,
                PositionShape::Nested,
                &credential,
            )
            .unwrap_err(),
            Call::QueueMoveJob,
            "missing field position",
        );
    }

    #[test]
    fn decode_with_status_and_decode_error_variants() {
        let credential = cred();
        let value = parse_body(
            Call::HistoryRetry,
            br#"{"status":true,"nzo_id":"SABnzbd_nzo_1"}"#,
            "nzo_id",
            &credential,
        )
        .unwrap()
        .decode_with_status(|root| root.plain_text("nzo_id").map_err(DecodeError::InvalidField))
        .unwrap();
        assert_eq!(value, "SABnzbd_nzo_1");

        let missing_status = parse_body(
            Call::HistoryRetry,
            br#"{"nzo_id":"SABnzbd_nzo_1"}"#,
            "nzo_id",
            &credential,
        )
        .unwrap()
        .decode_with_status(|root| root.plain_text("nzo_id").map_err(DecodeError::InvalidField))
        .unwrap_err();
        assert_decode_message(missing_status, Call::HistoryRetry, "missing field status");

        let denied = DecodeError::AccessDenied(AccessDeniedReason::KeyIncorrect)
            .into_error(Call::CheckCredential, &credential);
        assert!(matches!(
            denied,
            Error::AccessDenied {
                reason: AccessDeniedReason::KeyIncorrect,
                kind: CredentialKind::ApiKey,
            }
        ));

        let invalid_utf8 = log(Call::InstanceLog, &[b'o', b'k', 0xff], &credential).unwrap_err();
        assert_decode_message(
            invalid_utf8,
            Call::InstanceLog,
            "invalid utf-8 in the log at byte 2",
        );
    }

    #[test]
    fn refusal_classification_recognizes_known_phrases_and_redacts_free_text() {
        let credential = Credential::api_key("not");
        let unsupported = acknowledged(
            Call::QueuePause,
            br#"{"status":false,"error":"not implemented"}"#,
            RefusalMode::Standard,
            &credential,
        )
        .unwrap_err();
        assert!(matches!(
            unsupported,
            Error::Unsupported {
                call: Call::QueuePause
            }
        ));

        let locked = acknowledged(
            Call::QueuePause,
            br#"{"status":false,"error":"Configuration locked"}"#,
            RefusalMode::Standard,
            &credential,
        )
        .unwrap_err();
        assert!(matches!(locked, Error::InstanceConfigLocked));

        let secret_cred = cred();
        let redacted = acknowledged(
            Call::QueuePause,
            br#"{"status":false,"error":"bad key super-secret-api-key"}"#,
            RefusalMode::Standard,
            &secret_cred,
        )
        .unwrap_err();
        assert!(matches!(
            redacted,
            Error::InstanceFailure(ref detail) if detail.message() == Some("bad key ********")
        ));
    }
}
