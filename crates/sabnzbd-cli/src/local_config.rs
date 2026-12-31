//! Render the loaded shared settings using their recorded provenance.

use std::path::Path;

use anyhow::Context as _;
use sabnzbd_core::Config;
use serde::Serialize;
use serde_json::Value;

use crate::{
    DEFAULT_LOG_LEVEL,
    commands::CommandOutcome,
    diagnostic::CliError,
    output::{self, CsvColumn, CsvSpec, OutputFormat, Reply, TableColumn, TableSpec},
};

#[derive(Serialize)]
struct LocalSettingsEnvelope {
    settings: Vec<SettingRow>,
}

#[derive(Serialize)]
struct SettingRow {
    setting: &'static str,
    value: Value,
    source: &'static str,
}

const LOCAL_SETTINGS: TableSpec<SettingRow> = TableSpec {
    table: &[
        TableColumn::new("setting", "Setting", |row, ()| Ok(row.setting.into())),
        TableColumn::new("value", "Value", |row, ()| Ok(row.table_value())),
        TableColumn::new("source", "Source", |row, ()| Ok(row.source.into())),
    ],
    csv: CsvSpec::Columns(&[
        CsvColumn::new("setting", |row, ()| Ok(row.setting.into())),
        CsvColumn::new("value", |row, ()| {
            Ok(output::value_text_compact(&row.value))
        }),
        CsvColumn::new("source", |row, ()| Ok(row.source.into())),
    ]),
};

impl SettingRow {
    fn new(config: &Config, setting: &'static str, value: Value) -> anyhow::Result<Self> {
        let source = config
            .sources
            .get(setting)
            .with_context(|| format!("no supported configuration source for {setting}"))?
            .label();
        Ok(Self {
            setting,
            value,
            source,
        })
    }

    fn table_value(&self) -> String {
        if self.value.is_null() && self.setting == "config_file" {
            return "None found".into();
        }
        output::value_text_compact(&self.value)
    }
}

pub(crate) fn show(
    config: &Config,
    base_dir: Option<&Path>,
    format: OutputFormat,
) -> Result<CommandOutcome, CliError> {
    let credential = config
        .credential
        .as_ref()
        .context("loaded configuration has no credential")?;
    let display_config_file = config.config_file.as_deref().map(|path| {
        base_dir
            .and_then(|base| path.strip_prefix(base).ok())
            .unwrap_or(path)
    });
    let mut rows = vec![
        SettingRow::new(
            config,
            "config_file",
            serde_json::to_value(display_config_file)?,
        )?,
        SettingRow::new(
            config,
            "credential",
            serde_json::to_value(credential.kind())?,
        )?,
    ];
    for (setting, value) in config.resolved_settings(&DEFAULT_LOG_LEVEL.to_string()) {
        let mut value = value?;
        if setting.file == "http.ca_cert_file"
            && let (Some(base), Value::String(text)) = (base_dir, &value)
            && let Ok(stripped) = Path::new(text).strip_prefix(base)
        {
            value = serde_json::to_value(stripped)?;
        }
        rows.push(SettingRow::new(config, setting.file, value)?);
    }

    let envelope = LocalSettingsEnvelope { settings: rows };
    let listing = LOCAL_SETTINGS.listing(&envelope, &envelope.settings, &(), format)?;
    Ok(CommandOutcome::ok(Reply::listing(listing)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_settings_table_spec_matches_serialized_model() -> anyhow::Result<()> {
        let config = Config::default();
        let value = Value::from(config.http.request_timeout_secs);
        let example = SettingRow::new(&config, "http.request_timeout_secs", value)?;
        output::assert_model_coverage("LOCAL_SETTINGS", &LOCAL_SETTINGS, &example, &[], &[])
    }

    #[test]
    fn the_table_says_when_there_is_no_config_file() {
        let row = SettingRow::new(&Config::default(), "config_file", Value::Null).unwrap();
        assert_eq!(row.table_value(), "None found");
    }
}
