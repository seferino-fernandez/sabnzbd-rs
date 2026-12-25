use std::{collections::BTreeMap, fs, path::Path};

use super::Check;
use sabnzbd_core::Error;
use serde_json::Value;
use wiremock::ResponseTemplate;

pub(super) struct Record {
    pub(super) label: String,
    pub(super) expected: Expected,
    parameters: BTreeMap<String, String>,
}

impl Record {
    pub(super) fn read(root: &Path, id: &str, label: &str) -> Check<(Self, ResponseTemplate)> {
        let path = root.join(format!("{id}.http"));
        let head = fs::read_to_string(&path)?;
        let field = |prefix: &str| {
            head.lines()
                .find_map(|line| line.strip_prefix(prefix))
                .ok_or_else(|| format!("missing {prefix}"))
        };
        if field("# call: ")? != label {
            return Err("stale index label".into());
        }
        let body = field("# body: ")?
            .split_whitespace()
            .next()
            .ok_or("missing body reference")?;
        let status = field("< HTTP/1.1 ")?
            .split_whitespace()
            .next()
            .ok_or("missing HTTP status")?
            .parse()?;
        let mut response = ResponseTemplate::new(status);
        for (name, value) in head
            .lines()
            .filter_map(|line| line.strip_prefix("< ")?.split_once(": "))
        {
            if ["content-type", "content-encoding", "location"]
                .iter()
                .any(|h| name.eq_ignore_ascii_case(h))
            {
                response = response.insert_header(name, value);
            }
        }
        let bytes = if body == "(empty)" {
            Vec::new()
        } else {
            sabnzbd_test_support::capture(Path::new(id).with_file_name(body))
                .map_err(|e| format!("{body}: {e}"))?
        };
        let expected = Expected::for_reply(id, label, status, &bytes);
        response = response.set_body_bytes(bytes);
        if Path::new(body).extension().is_some_and(|ext| ext == "gz") {
            // The rig gzip-compresses the log attachment for storage.
            response = response.insert_header("content-encoding", "gzip");
        }

        // Only selectors used to disambiguate the public decoder matter here.
        let target = field("> ")?
            .split_whitespace()
            .nth(1)
            .ok_or("missing request target")?;
        let query = target.split_once('?').map_or("", |(_, query)| query);
        let form = head
            .lines()
            .filter_map(|line| line.strip_prefix("> "))
            .find(|line| line.starts_with("mode="))
            .unwrap_or("");
        let parameters = [query, form]
            .into_iter()
            .flat_map(|s| url::form_urlencoded::parse(s.as_bytes()).into_owned())
            .collect();
        Ok((
            Self {
                label: label.into(),
                expected,
                parameters,
            },
            response,
        ))
    }

    pub(super) fn param(&self, key: &str) -> Option<&str> {
        self.parameters.get(key).map(String::as_str)
    }
}

pub(super) fn indexed(root: &Path) -> Check<BTreeMap<String, String>> {
    let index = fs::read_to_string(root.join("INDEX.md"))?;
    let mut rows = BTreeMap::new();
    for line in index.lines().filter(|line| line.starts_with("| [")) {
        let mut columns = line.split(" | ");
        let (id, link) = columns
            .next()
            .and_then(|cell| cell.strip_prefix("| ["))
            .and_then(|cell| cell.split_once("]("))
            .ok_or("invalid capture link")?;
        if link != format!("{id}.http)") {
            return Err(format!("invalid link for {id}").into());
        }
        let label = columns
            .next()
            .and_then(|cell| cell.strip_prefix('`'))
            .and_then(|cell| cell.strip_suffix('`'))
            .ok_or_else(|| format!("{id}: missing call label"))?;
        if rows.insert(id.to_owned(), label.to_owned()).is_some() {
            return Err(format!("duplicate index id {id}").into());
        }
    }
    for phase in fs::read_dir(root)? {
        let phase = phase?.path();
        if !phase.is_dir() {
            continue;
        }
        for entry in fs::read_dir(phase)? {
            let file = entry?.path();
            if file.extension().is_some_and(|ext| ext == "http") {
                let stem = file.strip_prefix(root)?.with_extension("");
                let id = stem.to_str().ok_or("invalid capture filename")?;
                if !rows.contains_key(id) {
                    return Err(format!("{id}: capture missing from index").into());
                }
            }
        }
    }
    for id in rows.keys() {
        if !root.join(format!("{id}.http")).is_file() {
            return Err(format!("{id}: missing HTTP record").into());
        }
    }
    Ok(rows)
}

// Distinguish a decoded model from a public error. A decoder that starts
// rejecting valid captures must not pass merely because its errors are safe.
#[derive(Debug)]
pub(super) enum Expected {
    Model,
    Denied,
    Http(u16),
    Malformed,
    Refused,
}

impl Expected {
    fn for_reply(id: &str, label: &str, status: u16, bytes: &[u8]) -> Self {
        match status {
            403 => return Self::Denied,
            200 => {}
            other => return Self::Http(other),
        }
        match id {
            "10-gates/37-head" | "10-gates/45-output-xml" => return Self::Malformed,
            "10-gates/05-auth-key-bad" => return Self::Denied,
            "20-errors/44-queue-priority-unknown"
            | "20-errors/45-switch-unknown"
            | "20-errors/62-get-config-unknown-keyword"
            | "65-config-resets/14-get-config-category-star-after-delete"
            | "67-odd-values/09-get-config-category-other-case" => return Self::Refused,
            _ => {}
        }
        // Deletions return an empty selection for a no-op. Other calls
        // surface a false status as a refusal.
        let reply: Option<Value> = serde_json::from_slice(bytes).ok();
        if let Some(reply) = reply
            && reply.get("status").and_then(Value::as_bool) == Some(false)
            && !(matches!(label, "queue/delete" | "queue/delete_nzf" | "queue/purge")
                && reply.get("error").is_none()
                && ["nzo_ids", "nzf_ids"].iter().any(|key| {
                    reply
                        .get(*key)
                        .and_then(Value::as_array)
                        .is_some_and(Vec::is_empty)
                }))
        {
            return Self::Refused;
        }
        Self::Model
    }

    pub(super) fn accepts(&self, error: Option<&Error>) -> bool {
        match (self, error) {
            (Self::Http(code), Some(Error::UnexpectedHttpStatus { status, .. })) => code == status,
            (Self::Model, None)
            | (Self::Denied, Some(Error::AccessDenied { .. }))
            | (Self::Malformed, Some(Error::Deserialization { .. }))
            | (
                Self::Refused,
                Some(
                    Error::InstanceFailure(_)
                    | Error::NotFound { .. }
                    | Error::Unsupported { .. }
                    | Error::InstanceConfigLocked,
                ),
            ) => true,
            _ => false,
        }
    }
}
