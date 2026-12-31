//! Read and maintain settings stored by the instance.

mod changes;
mod named;

use std::time::Duration;

use anyhow::Context as _;
use clap::{Args, Subcommand, ValueEnum};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::{
    InstanceConfig, InstanceConfigQuery, MiscSettings, SabnzbdClient, Section, SettingChange,
    SettingValue, WritableSetting,
};
use serde_json::{Map, Value};

use self::changes::{NamedEntry, QUOTA_CAVEAT, SaveCategory, SaveRssFeed, SaveServer, SaveSorter};
use self::named::{PreparedNamedConfig, named_confirmation};
use crate::{
    commands::{CommandOutcome, Confirmation, ConfirmationRequirement, quoted_list},
    diagnostic::{CliError, Status},
    inputs::{self, LocalFilePath},
    io::Io,
    listing,
    output::{
        self, ACCEPTANCE, CsvColumn, CsvSpec, Listing, OutputFormat, Reply, TableColumn, TableSpec,
        display_category,
    },
};

#[derive(Subcommand)]
pub(crate) enum InstanceConfigCommand {
    #[command(
        about = "Read all configuration, one section, or one named entry.",
        long_about = "Read all configuration, one section, or one named entry. Reading the category list rebuilds the built-in categories if the default category was removed outside this toolkit. Tables and CSV number an RSS feed's filters in evaluation order, so filters.1.text is the text of the first filter.",
        after_help = "Examples:\n  sabnzbd instance-config get\n  sabnzbd instance-config get misc history_limit\n  sabnzbd instance-config get servers --output csv"
    )]
    Get {
        /// Configuration section to read.
        #[arg(value_enum)]
        section: Option<Section>,
        /// Setting or entry name in the selected section.
        name: Option<String>,
    },
    #[command(
        about = "Replace a setting in a flat section.",
        long_about = "Replace a setting in a flat section. SABnzbd adjusts or refuses some values without an error. If the stored value differs from the one given, the command prints a warning and still succeeds. Use --value-file for a secret setting.",
        override_usage = "sabnzbd instance-config set [OPTIONS] <SECTION> <SETTING> <VALUE|--value-file <FILE>> --yes",
        after_help = "Examples:\n  sabnzbd instance-config set misc history_limit 25 --yes\n  sabnzbd instance-config set misc email_pwd --value-file ./mail-password --yes"
    )]
    Set(SetArgs),
    #[command(
        about = "Replace the named misc settings with their defaults.",
        long_about = format!("Replace the named misc settings with their defaults. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance-config reset-to-default history_limit bandwidth_max --yes"
    )]
    ResetToDefault {
        /// Names of settings in misc.
        #[arg(required = true, value_name = "SETTING")]
        settings: Vec<String>,
        #[command(flatten)]
        confirmation: Confirmation,
    },
    #[command(
        about = "Save a server in the instance configuration.",
        long_about = format!("Save a server and replace any supplied settings. A mistyped name creates a second server. The returned result is the only tell. A newly created server has an empty host unless you set one.\n\n{QUOTA_CAVEAT}"),
        after_help = "Examples:\n  sabnzbd instance-config save-server new-server --host news.example.com --yes"
    )]
    SaveServer(Box<SaveServer>),
    #[command(
        about = "Save a category in the instance configuration.",
        long_about = "Save a category and replace any supplied settings. A mistyped name creates a second category. The returned result is the only tell. A newly created category has defaults such as order zero.",
        after_help = "Examples:\n  sabnzbd instance-config save-category anime --folder Anime --yes"
    )]
    SaveCategory(SaveCategory),
    #[command(
        about = "Save an RSS feed in the instance configuration.",
        long_about = "Save an RSS feed and replace any supplied settings. A mistyped name creates a second RSS feed. The returned result is the only tell. A newly created feed has defaults such as an initial accept-all filter.",
        after_help = "Examples:\n  sabnzbd instance-config save-rss-feed my-feed --url https://example.com/feed.xml --yes"
    )]
    SaveRssFeed(SaveRssFeed),
    #[command(
        about = "Save a sorter in the instance configuration.",
        long_about = "Save a sorter and replace any supplied settings. A mistyped name creates a second sorter. The returned result is the only tell. A newly created sorter has defaults such as an empty multipart label.",
        after_help = "Examples:\n  sabnzbd instance-config save-sorter my-sorter --active --yes"
    )]
    SaveSorter(SaveSorter),
    #[command(
        about = "Delete a server and its settings.",
        long_about = format!("Delete a server and its settings. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance-config delete-server new-server --yes"
    )]
    DeleteServer(NamedEntry),
    #[command(
        about = "Delete a category and its settings.",
        long_about = format!("Delete a category and its settings. The default category (*) cannot be deleted. The name is sent in lowercase, as SABnzbd saves it. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance-config delete-category anime --yes"
    )]
    DeleteCategory(NamedEntry),
    #[command(
        about = "Delete an RSS feed and its settings.",
        long_about = format!("Delete an RSS feed and its settings. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance-config delete-rss-feed my-feed --yes"
    )]
    DeleteRssFeed(NamedEntry),
    #[command(
        about = "Delete a sorter and its settings.",
        long_about = format!("Delete a sorter and its settings. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance-config delete-sorter my-sorter --yes"
    )]
    DeleteSorter(NamedEntry),
    #[command(
        about = "Replace an instance credential or the HTTPS certificates.",
        long_about = "Replace an instance credential or the HTTPS certificates. Regenerating the API key makes the key the CLI is configured with stop working at once. Key output is a secret.",
        after_help = "Examples:\n  sabnzbd instance-config regenerate api-key --yes\n  sabnzbd instance-config regenerate certificates --yes"
    )]
    Regenerate {
        /// Credential or certificates to replace.
        #[arg(value_enum)]
        target: Regeneration,
        #[command(flatten)]
        confirmation: Confirmation,
    },
    /// Back up the instance configuration.
    #[command(after_help = "Examples:\n  sabnzbd instance-config create-backup")]
    CreateBackup,
    #[command(
        about = "Delete the instance's log files.",
        long_about = format!("Delete the instance's log files. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance-config delete-logs"
    )]
    DeleteLogs,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Regeneration {
    ApiKey,
    NzbKey,
    Certificates,
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("setting_value").required(true).args(["value", "value_file"])))]
pub(crate) struct SetArgs {
    /// Section containing the setting.
    #[arg(value_enum)]
    section: Section,
    /// Name of the setting to replace.
    setting: String,
    /// Value for a non-secret setting.
    #[arg(allow_negative_numbers = true)]
    value: Option<String>,
    /// Read a secret from a local file, trimming trailing whitespace.
    #[arg(long, value_name = "FILE")]
    value_file: Option<LocalFilePath>,
    #[command(flatten)]
    confirmation: Confirmation,
}

impl SetArgs {
    fn pre_config_error(&self) -> Option<String> {
        let method = self.section.save_method()?;
        let command = method.replace('_', "-");
        Some(format!(
            "SECTION: set requires a flat section\nhint: use sabnzbd instance-config {command}"
        ))
    }

    fn prepare(self, io: &Io) -> Result<PreparedSet, CliError> {
        let (argument, value): (&str, SettingValue) = match (self.value_file, &self.value) {
            (Some(path), _) => (
                "--value-file",
                inputs::read_secret_file("--value-file", path.as_path(), io)?.into(),
            ),
            (None, Some(value)) => ("VALUE", value.as_str().into()),
            (None, None) => {
                return Err(CliError::usage("set requires a value or --value-file"));
            }
        };
        let change = WritableSetting::new(self.section, &self.setting)
            .map_err(|error| crate::diagnostic::argument_error("SETTING", error))?
            .change(value)
            .map_err(|error| CliError::usage(format!("{argument}: {error}")))?;
        Ok(PreparedSet {
            setting: self.setting,
            requested: self.value,
            change,
        })
    }
}

pub(crate) struct PreparedSet {
    setting: String,
    /// The value as typed. A secret comes from a file instead and is never compared.
    requested: Option<String>,
    change: SettingChange,
}

impl PreparedSet {
    async fn run(self, client: &SabnzbdClient) -> Result<CommandOutcome, CliError> {
        let stored = client.instance_config().set(self.change).await?;
        let value = output::scalar_or_list_text(&serde_json::to_value(&stored.value)?)?;
        // The values are left out, because text such as a proxy URL can hold a password.
        let warning = self
            .requested
            .filter(|requested| !stored_as_requested(requested, &stored.value))
            .map(|_requested| {
                format!(
                    "sabnzbd: warning: SABnzbd did not store {} as given. \
                     It adjusts or refuses some values without an error.",
                    self.setting
                )
            });
        let reply = Reply::sentence(&stored, format!("Stored value: {value}"))?;
        Ok(CommandOutcome::ok(reply).with_notice(warning))
    }
}

/// Whether `stored` is the value that was typed. A difference is the only sign that `SABnzbd`
/// adjusted or refused it.
fn stored_as_requested(requested: &str, stored: &SettingValue) -> bool {
    let requested = requested.trim();
    match stored {
        SettingValue::Boolean(stored) => {
            let on = requested == "1" || requested.eq_ignore_ascii_case("true");
            on == *stored
        }
        SettingValue::Integer(stored) => requested.parse() == Ok(*stored),
        SettingValue::Decimal(stored) => requested
            .parse::<f64>()
            .is_ok_and(|requested| requested.total_cmp(stored).is_eq()),
        SettingValue::Text(stored) => requested == stored.trim(),
        SettingValue::List(stored) => {
            tidy_entries([requested]).eq(tidy_entries(stored.iter().map(String::as_str)))
        }
        SettingValue::Secret(_) | _ => true,
    }
}

/// List entries without the capitals, spaces and outer dots that `SABnzbd` tidies in some lists.
fn tidy_entries<'a>(entries: impl IntoIterator<Item = &'a str>) -> impl Iterator<Item = String> {
    entries
        .into_iter()
        .flat_map(|entry| entry.split(','))
        .map(|entry| {
            entry
                .trim_matches(|character: char| character == '.' || character.is_whitespace())
                .to_lowercase()
        })
        .filter(|entry| !entry.is_empty())
}

pub(crate) enum PreparedInstanceConfig {
    Get(InstanceConfigQuery),
    Set(PreparedSet),
    ResetToDefault(MiscSettings),
    Named(Box<PreparedNamedConfig>),
    Regenerate(Regeneration),
    CreateBackup,
    DeleteLogs,
}

impl InstanceConfigCommand {
    pub(crate) fn pre_config_error(&self) -> Option<String> {
        let Self::Set(args) = self else {
            return None;
        };
        args.pre_config_error()
    }

    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::Get { .. } => &[Call::InstanceConfigGet],
            Self::Set(_) => &[Call::InstanceConfigSet],
            Self::ResetToDefault { .. } => &[Call::InstanceConfigResetToDefault],
            Self::SaveServer(_) => &[Call::InstanceConfigSaveServer],
            Self::SaveCategory(_) => &[Call::InstanceConfigSaveCategory],
            Self::SaveRssFeed(_) => &[Call::InstanceConfigSaveRssFeed],
            Self::SaveSorter(_) => &[Call::InstanceConfigSaveSorter],
            Self::DeleteServer(_) => &[Call::InstanceConfigDeleteServer],
            Self::DeleteCategory(_) => &[Call::InstanceConfigDeleteCategory],
            Self::DeleteRssFeed(_) => &[Call::InstanceConfigDeleteRssFeed],
            Self::DeleteSorter(_) => &[Call::InstanceConfigDeleteSorter],
            Self::Regenerate { .. } => &[
                Call::InstanceConfigRegenerateApiKey,
                Call::InstanceConfigRegenerateNzbKey,
                Call::InstanceConfigRegenerateCertificates,
            ],
            Self::CreateBackup => &[Call::InstanceConfigCreateBackup],
            Self::DeleteLogs => &[Call::InstanceConfigDeleteLogs],
        }
    }

    pub(crate) const fn returns_rows(&self) -> bool {
        matches!(self, Self::Get { .. })
    }

    pub(crate) fn confirmation(&self) -> Option<ConfirmationRequirement> {
        match self {
            Self::Set(args) => Some(ConfirmationRequirement::new(
                &args.confirmation,
                format!(
                    "replace {} setting {:?}",
                    args.section.as_str(),
                    args.setting
                ),
            )),
            Self::ResetToDefault {
                settings,
                confirmation,
            } => Some(ConfirmationRequirement::new(
                confirmation,
                format!(
                    "replace misc settings {} with their defaults",
                    quoted_list(settings.iter().map(String::as_str))
                ),
            )),
            Self::SaveServer(args) => Some(named_confirmation(&args.entry, "save", "server")),
            Self::SaveCategory(args) => Some(named_confirmation(&args.entry, "save", "category")),
            Self::SaveRssFeed(args) => Some(named_confirmation(&args.entry, "save", "RSS feed")),
            Self::SaveSorter(args) => Some(named_confirmation(&args.entry, "save", "sorter")),
            Self::DeleteServer(entry) => Some(named_confirmation(entry, "delete", "server")),
            Self::DeleteCategory(entry) => Some(named_confirmation(entry, "delete", "category")),
            Self::DeleteRssFeed(entry) => Some(named_confirmation(entry, "delete", "RSS feed")),
            Self::DeleteSorter(entry) => Some(named_confirmation(entry, "delete", "sorter")),
            Self::Regenerate {
                target,
                confirmation,
            } => Some(ConfirmationRequirement::new(
                confirmation,
                match target {
                    Regeneration::ApiKey => "replace the API key and invalidate the current key",
                    Regeneration::NzbKey => {
                        "replace the NZB key and invalidate the current NZB key"
                    }
                    Regeneration::Certificates => "replace the HTTPS certificates if possible",
                },
            )),
            Self::Get { .. } | Self::CreateBackup | Self::DeleteLogs => None,
        }
    }

    pub(crate) fn prepare(self, io: &Io) -> Result<PreparedInstanceConfig, CliError> {
        match self {
            Self::Get { section, name } => {
                let mut query = InstanceConfigQuery::new();
                if let Some(section) = section {
                    query = query.section(section);
                }
                if let Some(name) = name {
                    query = query.name(name);
                }
                Ok(PreparedInstanceConfig::Get(query))
            }
            Self::Set(args) => Ok(PreparedInstanceConfig::Set(args.prepare(io)?)),
            Self::ResetToDefault { settings, .. } => Ok(PreparedInstanceConfig::ResetToDefault(
                MiscSettings::new(settings)
                    .map_err(|error| crate::diagnostic::argument_error("SETTING", error))?,
            )),
            Self::SaveServer(args) => {
                let (name, changes) = args.prepare(io)?;
                Ok(PreparedInstanceConfig::Named(Box::new(
                    PreparedNamedConfig::SaveServer(name, changes),
                )))
            }
            Self::SaveCategory(args) => {
                let (name, changes) = args.prepare();
                Ok(PreparedInstanceConfig::Named(Box::new(
                    PreparedNamedConfig::SaveCategory(name, changes),
                )))
            }
            Self::SaveRssFeed(args) => {
                let (name, changes) = args.prepare();
                Ok(PreparedInstanceConfig::Named(Box::new(
                    PreparedNamedConfig::SaveRssFeed(name, changes),
                )))
            }
            Self::SaveSorter(args) => {
                let (name, changes) = args.prepare();
                Ok(PreparedInstanceConfig::Named(Box::new(
                    PreparedNamedConfig::SaveSorter(name, changes),
                )))
            }
            Self::DeleteServer(entry) => Ok(PreparedInstanceConfig::Named(Box::new(
                PreparedNamedConfig::DeleteServer(entry.name),
            ))),
            Self::DeleteCategory(entry) => {
                let name = entry
                    .name
                    .try_into()
                    .map_err(|error| CliError::usage(format!("NAME: {error}")))?;
                Ok(PreparedInstanceConfig::Named(Box::new(
                    PreparedNamedConfig::DeleteCategory(name),
                )))
            }
            Self::DeleteRssFeed(entry) => Ok(PreparedInstanceConfig::Named(Box::new(
                PreparedNamedConfig::DeleteRssFeed(entry.name),
            ))),
            Self::DeleteSorter(entry) => Ok(PreparedInstanceConfig::Named(Box::new(
                PreparedNamedConfig::DeleteSorter(entry.name),
            ))),
            Self::Regenerate { target, .. } => Ok(PreparedInstanceConfig::Regenerate(target)),
            Self::CreateBackup => Ok(PreparedInstanceConfig::CreateBackup),
            Self::DeleteLogs => Ok(PreparedInstanceConfig::DeleteLogs),
        }
    }
}

impl PreparedInstanceConfig {
    pub(crate) async fn run(
        self,
        client: &SabnzbdClient,
        format: OutputFormat,
    ) -> Result<CommandOutcome, CliError> {
        match self {
            Self::Get(query) => {
                let config = client.instance_config().get(&query).await?;
                Ok(CommandOutcome::ok(config_reply(&config, format)?))
            }
            Self::Set(set) => set.run(client).await,
            Self::ResetToDefault(names) => {
                client.instance_config().reset_to_default(&names).await?;
                Ok(CommandOutcome::ok(Reply::accepted(
                    "Requested restoring misc settings to their defaults.",
                )))
            }
            Self::Named(command) => command.run(client).await,
            Self::Regenerate(target) => target.run(client).await,
            Self::CreateBackup => {
                let outcome = client.instance_config().create_backup().await?;
                CommandOutcome::from_outcome(&outcome)
            }
            Self::DeleteLogs => {
                client.instance_config().delete_logs().await?;
                Ok(CommandOutcome::ok(Reply::accepted(
                    "Requested deletion of the instance's log files.",
                )))
            }
        }
    }
}

impl Regeneration {
    async fn run(self, client: &SabnzbdClient) -> Result<CommandOutcome, CliError> {
        let handle = client.instance_config();
        let (name, key) = match self {
            Self::ApiKey => ("api_key", handle.regenerate_api_key().await?),
            Self::NzbKey => ("nzb_key", handle.regenerate_nzb_key().await?),
            Self::Certificates => {
                let regenerated = handle.regenerate_certificates().await?;
                let sentence = if regenerated.regenerated {
                    "Regenerated the HTTPS certificates."
                } else {
                    "SABnzbd did not regenerate the HTTPS certificates."
                };
                return Ok(CommandOutcome::ok(Reply::sentence(&regenerated, sentence)?)
                    .with_status(Status::from_outcome(regenerated.regenerated)));
            }
        };
        Ok(CommandOutcome::ok(Reply::raw_secret(name, key.expose())))
    }
}

struct ConfigEntryRow {
    section: String,
    name: Option<String>,
    setting: String,
    value: Value,
}

const CONFIG_ENTRIES: TableSpec<ConfigEntryRow> = TableSpec {
    table: &[
        TableColumn::new("section", "section", |row, ()| Ok(row.section.clone())),
        TableColumn::new("name", "name", |row, ()| match &row.name {
            Some(name) if row.section == "categories" => Ok(display_category(name).into()),
            Some(name) => Ok(name.clone()),
            None => Ok(String::new()),
        }),
        TableColumn::new("setting", "setting", |row, ()| Ok(row.setting.clone())),
        TableColumn::new("value", "value", |row, ()| {
            if row.name.is_some() {
                named_config_value(&row.section, &row.setting, &row.value)
            } else {
                output::scalar_or_list_text(&row.value)
            }
        }),
    ],
    csv: CsvSpec::Columns(&[
        CsvColumn::new("section", |row, ()| Ok(row.section.clone())),
        CsvColumn::new("name", |row, ()| Ok(row.name.clone().unwrap_or_default())),
        CsvColumn::new("setting", |row, ()| Ok(row.setting.clone())),
        CsvColumn::new("value", |row, ()| output::scalar_or_list_text(&row.value)),
    ]),
};

fn config_reply(config: &InstanceConfig, format: OutputFormat) -> Result<Reply, CliError> {
    if matches!(format, OutputFormat::Json) {
        return Ok(Reply::listing(Listing::json(config)?));
    }
    let Value::Object(sections) = serde_json::to_value(config)? else {
        return Err(anyhow::anyhow!("expected a configuration object").into());
    };
    let mut rows = Vec::new();
    for (section, entries) in sections {
        match entries {
            Value::Object(settings) => {
                rows.extend(settings.into_iter().map(|(setting, value)| ConfigEntryRow {
                    section: section.clone(),
                    name: None,
                    setting,
                    value,
                }));
            }
            Value::Array(entries) => {
                for entry in entries {
                    append_named_config_rows(&mut rows, &section, entry)?;
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                return Err(
                    anyhow::anyhow!("expected a configuration section object or list").into(),
                );
            }
        }
    }
    let listing = CONFIG_ENTRIES.listing(config, &rows, &(), format)?;
    Ok(Reply::listing(listing))
}

fn append_named_config_rows(
    rows: &mut Vec<ConfigEntryRow>,
    section: &str,
    entry: Value,
) -> Result<(), CliError> {
    let Value::Object(mut settings) = entry else {
        return Err(anyhow::anyhow!("expected a named config entry").into());
    };
    let Some(Value::String(name)) = settings.remove("name") else {
        return Err(anyhow::anyhow!("missing configuration entry name").into());
    };
    let settings = entry_settings(section, settings)?;
    rows.extend(settings.into_iter().map(|(setting, value)| ConfigEntryRow {
        section: section.into(),
        name: Some(name.clone()),
        setting,
        value,
    }));
    Ok(())
}

/// Lists the settings of one named entry. The values of an RSS feed's filters get their own names,
/// such as `filters.1.text` for the filter that is evaluated first.
fn entry_settings(
    section: &str,
    settings: Map<String, Value>,
) -> Result<Vec<(String, Value)>, CliError> {
    let mut listed = Vec::with_capacity(settings.len());
    for (setting, value) in settings {
        if section != "rss" || setting != "filters" {
            listed.push((setting, value));
            continue;
        }
        let Value::Array(filters) = value else {
            return Err(anyhow::anyhow!("expected an RSS filter list").into());
        };
        for (number, filter) in (1_usize..).zip(filters) {
            let Value::Object(fields) = filter else {
                return Err(anyhow::anyhow!("expected an RSS filter object").into());
            };
            listed.extend(
                fields
                    .into_iter()
                    .map(|(field, content)| (format!("filters.{number}.{field}"), content)),
            );
        }
    }
    Ok(listed)
}

fn named_config_value(section: &str, setting: &str, value: &Value) -> Result<String, CliError> {
    let field = setting
        .rsplit_once('.')
        .map_or(setting, |(_filter, field)| field);
    let text = match (section, field) {
        ("servers", "timeout_seconds" | "retention_seconds") if !value.is_null() => {
            let seconds = value.as_u64().context("expected whole seconds")?;
            listing::duration(Duration::from_secs(seconds))
        }
        ("servers", "quota_bytes" | "quota_counted_from_bytes") | ("sorters", "min_size_bytes") => {
            let bytes = value.as_u64().context("expected whole bytes")?;
            listing::size(bytes)
        }
        ("rss", "category") if !value.is_null() => {
            display_category(value.as_str().context("expected a category name")?).into()
        }
        ("sorters", "categories") => {
            let categories = value.as_array().context("expected a category list")?;
            categories
                .iter()
                .map(|category| {
                    category
                        .as_str()
                        .map(display_category)
                        .context("expected a category name")
                })
                .collect::<anyhow::Result<Vec<_>>>()?
                .join(",")
        }
        _ => output::scalar_or_list_text(value)?,
    };
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_entries_table_spec_is_well_formed() -> anyhow::Result<()> {
        output::assert_table_spec_layout("CONFIG_ENTRIES", &CONFIG_ENTRIES)
    }

    #[test]
    fn tidied_values_count_as_stored_and_adjusted_or_refused_ones_do_not() {
        for (requested, stored, same) in [
            ("007", SettingValue::from(7), true),
            ("99999", 65535.into(), false),
            ("101", 101.0.into(), true),
            ("250", 200.0.into(), false),
            ("True", true.into(), true),
            ("0", false.into(), true),
            ("0", true.into(), false),
            (" 500M ", "500M".into(), true),
            ("/Downloads", "/downloads".into(), false),
            (".EXE, com", vec!["exe", "com"].into(), true),
            ("\"a, b\", c", vec!["\"a, b\"", "c"].into(), true),
            ("", Vec::<String>::new().into(), true),
            ("exe", vec!["exe", "com"].into(), false),
            ("typed", sabnzbd_core::Secret::from("kept").into(), true),
        ] {
            assert_eq!(
                stored_as_requested(requested, &stored),
                same,
                "{requested:?} stored as {stored:?}"
            );
        }
    }
}
