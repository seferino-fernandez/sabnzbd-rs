use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

const README: &str = include_str!("../../../README.md");
const SAMPLE: &str = include_str!("../../../../../config.toml.example");
const SETTINGS: &str = include_str!(
    "../../../../sabnzbd-core/src/config/snapshots/sabnzbd_core__config__tests__settings_list_matches_committed_snapshot.snap"
);

fn rows(heading: &str) -> impl Iterator<Item = Vec<&'static str>> {
    README
        .lines()
        .skip_while(move |line| *line != heading)
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| line.starts_with("| "))
        .skip(2)
        .map(|row| row.trim_matches('|').split('|').map(str::trim).collect())
}

#[test]
fn readme_dangerous_commands_match_declared_calls() {
    let mut listed = BTreeSet::new();
    for row in rows("## Dangerous commands") {
        let [group, commands] = row.as_slice() else {
            panic!("expected group and commands in {row:?}");
        };
        for command in commands.split(", ") {
            let name = format!("{}-{}", group.trim_matches('`'), command.trim_matches('`'));
            assert!(listed.insert(name), "duplicate command in {row:?}");
        }
    }
    let declared = super::commands()
        .into_iter()
        .filter(|(_, _, command)| command.calls().iter().any(|call| call.is_dangerous()))
        .map(|(name, _, _)| name)
        .collect::<BTreeSet<_>>();
    assert_eq!(listed, declared);
}

#[test]
fn readme_exit_codes_match_the_cli_statuses() {
    let listed = rows("## Exit codes")
        .map(|row| {
            let [code, meaning, _] = row.as_slice() else {
                panic!("expected code, meaning and usage in {row:?}");
            };
            (code.parse::<u8>().unwrap(), *meaning)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        crate::diagnostic::Status::TABLE.map(|(status, meaning)| (status as u8, meaning))
    );
}

fn committed_settings() -> Vec<Value> {
    let (_, json) = SETTINGS.split_once("\n---\n").unwrap();
    serde_json::from_str(json).unwrap()
}

fn setting_names<'a>(setting: &'a Value, field: &str) -> impl Iterator<Item = &'a str> {
    let indirect = format!("{field}_indirect");
    [setting[field].as_str(), setting[indirect].as_str()]
        .into_iter()
        .flatten()
}

fn cli_default(setting: &Value) -> Option<String> {
    match &setting["default"] {
        Value::Null => None,
        Value::String(text) if text == "the binary's" => {
            Some(crate::DEFAULT_LOG_LEVEL.to_string().to_ascii_lowercase())
        }
        Value::String(text) => Some(text.clone()),
        scalar @ (Value::Number(_) | Value::Bool(_)) => Some(scalar.to_string()),
        other @ (Value::Array(_) | Value::Object(_)) => {
            panic!("expected a scalar setting default, got {other}")
        }
    }
}

#[test]
fn readme_local_config_matches_committed_settings() {
    let listed = rows("## Local config").collect::<Vec<_>>();
    let settings = committed_settings();
    assert_eq!(listed.len(), settings.len());
    for (row, setting) in listed.into_iter().zip(settings) {
        let [_, file, environment, flags, default] = row.as_slice() else {
            panic!("expected five cells in {row:?}");
        };
        for (cell, field) in [(*file, "file"), (*environment, "environment")] {
            let names = cell
                .split(", ")
                .map(|name| name.trim_matches('`'))
                .collect::<Vec<_>>();
            assert_eq!(names, setting_names(&setting, field).collect::<Vec<_>>());
        }
        let expected_flags = match setting["file"].as_str().unwrap() {
            "base_url" => "`--base-url`",
            "api_key" => "`--api-key`",
            "nzb_key" => "`--nzb-key`",
            "log.level" => "`-v`, `-q`",
            _ => "none",
        };
        assert_eq!(*flags, expected_flags, "{row:?}");
        assert_eq!(
            default.trim_matches('`'),
            cli_default(&setting).as_deref().unwrap_or("none"),
            "{row:?}"
        );
    }
}

#[test]
fn sample_local_config_matches_committed_settings() {
    let mut table = "";
    let mut listed = BTreeMap::new();
    for line in SAMPLE.lines() {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            table = name;
            continue;
        }
        let commented = line.strip_prefix("# ");
        if table == "mcp" {
            continue;
        }
        if let Some((key, value)) = commented.unwrap_or(line).split_once(" = ") {
            let name = if table.is_empty() {
                key.to_owned()
            } else {
                format!("{table}.{key}")
            };
            let active = commented
                .is_none()
                .then(|| value.trim_matches('"').to_owned());
            assert!(
                listed.insert(name, active).is_none(),
                "duplicate setting: {line}"
            );
        }
    }
    let mut expected = BTreeMap::new();
    for setting in committed_settings() {
        let name = setting["file"].as_str().unwrap();
        let default = if name == "log.level" {
            // The shared sample config leaves [log] level commented out because
            // sabnzbd-cli and sabnzbd-mcp use different built-in defaults.
            None
        } else {
            cli_default(&setting)
        };
        expected.insert(name.to_owned(), default);
        if let Some(indirect) = setting["file_indirect"].as_str() {
            expected.insert(indirect.to_owned(), None);
        }
    }
    assert_eq!(listed, expected);
}

#[test]
fn readme_msrv_matches_workspace_manifest() {
    let manifest = include_str!("../../../../../Cargo.toml");
    let actual = manifest
        .lines()
        .find_map(|line| line.strip_prefix("rust-version = "))
        .unwrap()
        .trim_matches('"');
    let documented = README
        .lines()
        .find_map(|line| line.strip_prefix("Building requires Rust **"))
        .unwrap()
        .split_once("**")
        .unwrap()
        .0;
    assert_eq!(documented, actual);
}

#[test]
fn readme_shell_examples_parse_with_clap() {
    let mut in_shell = false;
    let mut checked_example = false;
    for line in README.lines().map(str::trim) {
        match line {
            "```shell" => in_shell = true,
            "```" => in_shell = false,
            _ if in_shell && line.split_ascii_whitespace().next() == Some("sabnzbd") => {
                let args = shell_words(line).unwrap_or_else(|reason| panic!("{line}: {reason}"));
                if let Err(error) = crate::command_tree(&sabnzbd_core::env::MapEnv::new())
                    .try_get_matches_from(args)
                {
                    assert!(
                        matches!(
                            error.kind(),
                            clap::error::ErrorKind::DisplayHelp
                                | clap::error::ErrorKind::DisplayVersion
                        ),
                        "{line}: {error}"
                    );
                }
                checked_example = true;
            }
            _ => {}
        }
    }
    assert!(checked_example, "no sabnzbd examples in shell blocks");
}

fn shell_words(line: &str) -> Result<Vec<String>, &'static str> {
    let mut args = Vec::new();
    let mut word = None::<String>;
    let mut quote = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(open), close) if open == close => quote = None,
            (Some('\''), literal) => word.get_or_insert_default().push(literal),
            (_, '`' | '$') if c == '`' || chars.peek() == Some(&'(') => {
                return Err("command substitution is unsupported");
            }
            (_, '\\') => {
                let escaped = chars.next().ok_or("trailing escape")?;
                if quote.is_some() && !matches!(escaped, '"' | '\\' | '$' | '`') {
                    word.get_or_insert_default().push('\\');
                }
                word.get_or_insert_default().push(escaped);
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '|' | '>' | '<' | ';') => break,
            (None, '&') if chars.peek() == Some(&'&') => break,
            (None, c) if c.is_ascii_whitespace() => args.extend(word.take()),
            (_, literal) => word.get_or_insert_default().push(literal),
        }
    }
    if quote.is_some() {
        return Err("unterminated quote");
    }
    args.extend(word);
    Ok(args)
}

#[test]
fn shell_words_honour_quotes_and_cut_shell_operators() {
    for operator in ["|", ">", "<", ";", "&&"] {
        let line = format!("sabnzbd add 'a | b' \"c && d\" ''{operator} ignored");
        assert_eq!(
            shell_words(&line).unwrap(),
            ["sabnzbd", "add", "a | b", "c && d", ""]
        );
    }
    assert_eq!(
        shell_words("sabnzbd add '\"").unwrap_err(),
        "unterminated quote"
    );
    for line in [
        "sabnzbd add $(printf file)",
        "sabnzbd add \"`printf file`\"",
    ] {
        assert_eq!(
            shell_words(line).unwrap_err(),
            "command substitution is unsupported"
        );
    }
}
