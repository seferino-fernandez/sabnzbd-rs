//! Save and delete named entries in the instance configuration.

use anyhow::Context as _;
use sabnzbd_core::{
    CategoryChanges, RssFeedChanges, SabnzbdClient, ServerChanges, SorterChanges, input,
};
use serde::Serialize;
use serde_json::Value;

use super::{changes::NamedEntry, display_category, entry_settings, named_config_value};
use crate::{
    commands::{CommandOutcome, ConfirmationRequirement},
    diagnostic::CliError,
    output::Reply,
};

pub(crate) enum PreparedNamedConfig {
    SaveServer(input::ConfigEntryName, ServerChanges),
    SaveCategory(input::ConfigEntryName, CategoryChanges),
    SaveRssFeed(input::ConfigEntryName, RssFeedChanges),
    SaveSorter(input::ConfigEntryName, SorterChanges),
    DeleteServer(input::ConfigEntryName),
    DeleteCategory(input::RemovableCategory),
    DeleteRssFeed(input::ConfigEntryName),
    DeleteSorter(input::ConfigEntryName),
}

impl PreparedNamedConfig {
    pub(super) async fn run(self, client: &SabnzbdClient) -> Result<CommandOutcome, CliError> {
        let handle = client.instance_config();
        let reply = match self {
            Self::SaveServer(name, changes) => {
                let stored = handle.save_server(&name, &changes).await?;
                saved_reply("servers", &stored)?
            }
            Self::SaveCategory(name, changes) => {
                let stored = handle.save_category(&name, &changes).await?;
                saved_reply("categories", &stored)?
            }
            Self::SaveRssFeed(name, changes) => {
                let stored = handle.save_rss_feed(&name, &changes).await?;
                saved_reply("rss", &stored)?
            }
            Self::SaveSorter(name, changes) => {
                let stored = handle.save_sorter(&name, &changes).await?;
                saved_reply("sorters", &stored)?
            }
            Self::DeleteServer(name) => {
                handle.delete_server(&name).await?;
                Reply::accepted("Requested deletion of the server.")
            }
            Self::DeleteCategory(name) => {
                handle.delete_category(&name).await?;
                Reply::accepted("Requested deletion of the category.")
            }
            Self::DeleteRssFeed(name) => {
                handle.delete_rss_feed(&name).await?;
                Reply::accepted("Requested deletion of the RSS feed.")
            }
            Self::DeleteSorter(name) => {
                handle.delete_sorter(&name).await?;
                Reply::accepted("Requested deletion of the sorter.")
            }
        };
        Ok(CommandOutcome::ok(reply))
    }
}

pub(super) fn named_confirmation(
    entry: &NamedEntry,
    action: &str,
    noun: &str,
) -> ConfirmationRequirement {
    ConfirmationRequirement::new(
        &entry.confirmation,
        format!("{action} {noun} {:?}", entry.name.as_str()),
    )
}

fn saved_reply(section: &str, stored: &impl Serialize) -> Result<Reply, CliError> {
    let Value::Object(settings) = serde_json::to_value(stored)? else {
        return Err(anyhow::anyhow!("expected a saved config entry").into());
    };
    let rows = entry_settings(section, settings)?
        .into_iter()
        .map(|(setting, value)| {
            let text = match (section, setting.as_str()) {
                ("categories", "name") => {
                    display_category(value.as_str().context("expected a category name")?).into()
                }
                _ => named_config_value(section, &setting, &value)?,
            };
            Ok([setting, text])
        })
        .collect::<Result<Vec<[String; 2]>, CliError>>()?;
    Reply::key_value_with_headers(stored, ["setting", "value"], rows)
}
