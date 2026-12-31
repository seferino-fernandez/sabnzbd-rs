//! Inspect and control a `SABnzbd` instance.

use std::time::Duration;

use clap::Subcommand;
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::{CategoryName, InstanceStatus, SabnzbdClient, StatusOptions, Warning, Warnings};
use serde_json::Value;

use crate::{
    commands::{CommandOutcome, Confirmation, ConfirmationRequirement},
    diagnostic::CliError,
    io::LocalZone,
    listing,
    output::{self, ACCEPTANCE, CsvColumn, CsvSpec, OutputFormat, Reply, TableColumn, TableSpec},
};

pub(crate) const DASHBOARD_CAVEAT: &str = "The dashboard asks an outside service for the instance's public address. SABnzbd 5.1 asks on every call. From 5.2 on, it keeps a successful answer for 10 minutes. In testing, the service returned HTTP 429 starting with the fifth request, and status took 3 to 8 seconds without working DNS.";
const LIFECYCLE_ACCEPTANCE: &str = "SABnzbd reports only whether it accepted the request. An HTTP 200 response whose body is cut short counts as acceptance.";
const PERFORMANCE_TEST_TIMEOUT_FLOOR: Duration = Duration::from_mins(10);

#[derive(Subcommand)]
pub(crate) enum InstanceCommand {
    #[command(
        about = "Show the instance status.",
        long_about = format!("Show the instance status. {DASHBOARD_CAVEAT}"),
        after_help = "Examples:\n  sabnzbd instance status\n  sabnzbd instance status --skip-dashboard"
    )]
    Status {
        /// Omit the dashboard and its external address lookup.
        #[arg(long)]
        skip_dashboard: bool,
    },
    /// List past warnings from the instance.
    #[command(after_help = "Examples:\n  sabnzbd instance warnings --output csv")]
    Warnings,
    #[command(
        about = "Clear the instance's warnings.",
        long_about = format!("Clear the instance's warnings. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance clear-warnings"
    )]
    ClearWarnings,
    #[command(
        about = "Show the instance's log.",
        long_about = "Show the instance's log. SABnzbd masks the keys, passwords and usernames in it, and leaves the last seven characters of its own keys readable.",
        after_help = "Examples:\n  sabnzbd instance log\n  sabnzbd instance log --output json"
    )]
    Log,
    #[command(
        about = "List the instance's categories.",
        long_about = "List the instance's categories. Reading the list rebuilds the default category, movies, tv, audio and software if the default category was removed outside this toolkit.",
        after_help = "Examples:\n  sabnzbd instance categories --output json"
    )]
    Categories,
    /// List the instance's scripts.
    #[command(after_help = "Examples:\n  sabnzbd instance scripts")]
    Scripts,
    #[command(
        about = "Run the instance's performance test.",
        long_about = format!("Run the instance's performance test and show the resulting status. SABnzbd writes up to 480 MiB to each of its temporary and completed folders and downloads up to 500 MiB from sabnzbd.org. Slow storage can make the test take more than 30 seconds. The request timeout is at least 10 minutes. {DASHBOARD_CAVEAT}"),
        after_help = "Examples:\n  sabnzbd instance test-performance"
    )]
    TestPerformance,
    #[command(
        about = "Pause post-processing.",
        long_about = format!("Pause post-processing. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance pause-post-processing"
    )]
    PausePostProcessing,
    #[command(
        about = "Resume post-processing.",
        long_about = format!("Resume post-processing. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance resume-post-processing"
    )]
    ResumePostProcessing,
    #[command(
        about = "Ask the instance to read its RSS feeds now.",
        long_about = format!("Ask the instance to read its RSS feeds now. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance read-rss-feeds"
    )]
    ReadRssFeeds,
    #[command(
        about = "Ask the instance to scan its watched folder now.",
        long_about = format!("Ask the instance to scan its watched folder now. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance scan-watched-folder"
    )]
    ScanWatchedFolder,
    #[command(
        about = "Reset the instance's download quota.",
        long_about = format!("Reset the instance's download quota. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance reset-quota"
    )]
    ResetQuota,
    #[command(
        about = "Shut down the running instance.",
        long_about = format!("Shut down the running instance, taking it offline. {LIFECYCLE_ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance shut-down --yes"
    )]
    ShutDown(Confirmation),
    #[command(
        about = "Restart the running instance.",
        long_about = format!("Take the running instance offline and ask it to start again. {LIFECYCLE_ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd instance restart --yes\n  sabnzbd instance restart --repair-queue --yes"
    )]
    Restart {
        /// Repair the queue during the restart.
        #[arg(long)]
        repair_queue: bool,
        #[command(flatten)]
        confirmation: Confirmation,
    },
}

impl InstanceCommand {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::Status { .. } => &[Call::InstanceStatus],
            Self::Warnings => &[Call::InstanceWarnings],
            Self::ClearWarnings => &[Call::InstanceClearWarnings],
            Self::Log => &[Call::InstanceLog],
            Self::Categories => &[Call::InstanceCategories],
            Self::Scripts => &[Call::InstanceScripts],
            Self::TestPerformance => &[Call::InstanceTestPerformance],
            Self::PausePostProcessing => &[Call::InstancePausePostProcessing],
            Self::ResumePostProcessing => &[Call::InstanceResumePostProcessing],
            Self::ReadRssFeeds => &[Call::InstanceReadRssFeeds],
            Self::ScanWatchedFolder => &[Call::InstanceScanWatchedFolder],
            Self::ResetQuota => &[Call::InstanceResetQuota],
            Self::ShutDown(_) => &[Call::InstanceShutDown],
            Self::Restart { .. } => &[Call::InstanceRestart, Call::InstanceRestartAndRepairQueue],
        }
    }

    pub(crate) const fn returns_rows(&self) -> bool {
        matches!(self, Self::Warnings | Self::Categories | Self::Scripts)
    }

    pub(crate) fn confirmation(&self) -> Option<ConfirmationRequirement> {
        let (confirmation, action) = match self {
            Self::ShutDown(confirmation) => (confirmation, "shut down the instance"),
            Self::Restart {
                repair_queue,
                confirmation,
            } => (
                confirmation,
                if *repair_queue {
                    "restart the instance and repair the queue"
                } else {
                    "restart the instance"
                },
            ),
            Self::Status { .. }
            | Self::Warnings
            | Self::ClearWarnings
            | Self::Log
            | Self::Categories
            | Self::Scripts
            | Self::TestPerformance
            | Self::PausePostProcessing
            | Self::ResumePostProcessing
            | Self::ReadRssFeeds
            | Self::ScanWatchedFolder
            | Self::ResetQuota => return None,
        };
        Some(ConfirmationRequirement::new(confirmation, action))
    }

    pub(crate) const fn min_request_timeout(&self) -> Option<Duration> {
        if matches!(self, Self::TestPerformance) {
            Some(PERFORMANCE_TEST_TIMEOUT_FLOOR)
        } else {
            None
        }
    }

    pub(crate) async fn run(
        self,
        client: &SabnzbdClient,
        zone: &LocalZone,
        format: OutputFormat,
    ) -> Result<CommandOutcome, CliError> {
        let instance = client.instance();
        let write = match self {
            Self::Status { skip_dashboard } => {
                let mut options = StatusOptions::new();
                if skip_dashboard {
                    options = options.skip_dashboard();
                }
                let status = instance.status(&options).await?;
                return Ok(CommandOutcome::ok(status_reply(&status, zone)?));
            }
            Self::TestPerformance => {
                let status = instance.test_performance().await?;
                return Ok(CommandOutcome::ok(status_reply(&status, zone)?));
            }
            Self::Warnings => {
                let warnings = instance.warnings().await?;
                return Ok(CommandOutcome::ok(warnings_reply(&warnings, zone, format)?));
            }
            Self::Log => {
                let result = instance.log().await?;
                // An instance on Windows ends its lines with CRLF.
                let text = result.log.replace("\r\n", "\n");
                // Printing adds the final newline back.
                let text = text.strip_suffix('\n').unwrap_or(&text);
                return Ok(CommandOutcome::ok(Reply::sentence(&result, text)?));
            }
            Self::Categories => {
                let result = instance.categories().await?;
                let listing = CATEGORIES.listing(&result, &result.categories, &(), format)?;
                return Ok(CommandOutcome::ok(Reply::listing(listing)));
            }
            Self::Scripts => {
                let result = instance.scripts().await?;
                let listing = SCRIPTS.listing(&result, &result.scripts, &(), format)?;
                return Ok(CommandOutcome::ok(Reply::listing(listing)));
            }
            Self::ClearWarnings => InstanceWriteCall::ClearWarnings,
            Self::PausePostProcessing => InstanceWriteCall::PausePostProcessing,
            Self::ResumePostProcessing => InstanceWriteCall::ResumePostProcessing,
            Self::ReadRssFeeds => InstanceWriteCall::ReadRssFeeds,
            Self::ScanWatchedFolder => InstanceWriteCall::ScanWatchedFolder,
            Self::ResetQuota => InstanceWriteCall::ResetQuota,
            Self::ShutDown(_) => InstanceWriteCall::ShutDown,
            Self::Restart { repair_queue, .. } => InstanceWriteCall::Restart { repair_queue },
        };
        let accepted = write.run(instance).await?;
        Ok(CommandOutcome::ok(Reply::accepted(accepted)))
    }
}

enum InstanceWriteCall {
    ClearWarnings,
    PausePostProcessing,
    ResumePostProcessing,
    ReadRssFeeds,
    ScanWatchedFolder,
    ResetQuota,
    ShutDown,
    Restart { repair_queue: bool },
}

impl InstanceWriteCall {
    async fn run(
        self,
        instance: sabnzbd_core::InstanceHandle<'_>,
    ) -> Result<&'static str, CliError> {
        let sentence = match self {
            Self::ClearWarnings => {
                instance.clear_warnings().await?;
                "Cleared the instance's warnings."
            }
            Self::PausePostProcessing => {
                instance.pause_post_processing().await?;
                "Paused post-processing."
            }
            Self::ResumePostProcessing => {
                instance.resume_post_processing().await?;
                "Resumed post-processing."
            }
            Self::ReadRssFeeds => {
                instance.read_rss_feeds().await?;
                "Requested an RSS feed check."
            }
            Self::ScanWatchedFolder => {
                instance.scan_watched_folder().await?;
                "Requested a watched folder scan."
            }
            Self::ResetQuota => {
                instance.reset_quota().await?;
                "Reset the instance's download quota."
            }
            Self::ShutDown => {
                instance.shut_down().await?;
                "Requested instance shutdown."
            }
            Self::Restart { repair_queue } => {
                if repair_queue {
                    instance.restart_and_repair_queue().await?;
                    "Requested an instance restart with queue repair."
                } else {
                    instance.restart().await?;
                    "Requested an instance restart."
                }
            }
        };
        Ok(sentence)
    }
}

const WARNINGS: TableSpec<Warning, LocalZone> = TableSpec {
    table: &[
        TableColumn::new("logged_at", "Logged at", |warning, zone| {
            Ok(listing::local_time(warning.logged_at, zone))
        }),
        TableColumn::new("level", "Level", |warning, _| {
            output::model_text(&warning.level)
        }),
        TableColumn::new("text", "Text", |warning, _| Ok(warning.text.clone())),
        TableColumn::new("origin", "Origin", |warning, _| Ok(warning.origin.clone())),
    ],
    csv: CsvSpec::model_fields(&["level", "text", "logged_at", "origin"]),
};

const CATEGORIES: TableSpec<CategoryName> = TableSpec {
    table: &[TableColumn::new("name", "Name", |category, ()| {
        let name = String::from(category.clone());
        Ok(output::display_category(&name).into())
    })],
    csv: CsvSpec::Columns(&[CsvColumn::new("name", |category, ()| {
        Ok(String::from(category.clone()))
    })]),
};

const SCRIPTS: TableSpec<String> = TableSpec {
    table: &[TableColumn::new("name", "Name", |script, ()| {
        Ok(script.clone())
    })],
    csv: CsvSpec::Columns(&[CsvColumn::new("name", |script, ()| Ok(script.clone()))]),
};

fn warnings_reply(
    result: &Warnings,
    zone: &LocalZone,
    format: OutputFormat,
) -> Result<Reply, CliError> {
    let listing = WARNINGS.listing(result, &result.warnings, zone, format)?;
    Ok(Reply::listing(listing))
}

fn status_reply(status: &InstanceStatus, zone: &LocalZone) -> Result<Reply, CliError> {
    let Value::Object(settings) = serde_json::to_value(status)? else {
        return Err(anyhow::anyhow!("expected an instance status object").into());
    };
    let rows = settings
        .into_iter()
        .map(|(name, value)| {
            let formatted = status_value(&name, value, zone)?;
            let text = output::value_text_pretty(&formatted)?;
            Ok([name, text])
        })
        .collect::<Result<Vec<[String; 2]>, CliError>>()?;
    Reply::key_value(status, rows)
}

fn status_value(name: &str, value: Value, zone: &LocalZone) -> Result<Value, CliError> {
    Ok(match value {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, field)| {
                    let formatted = status_value(&key, field, zone)?;
                    Ok((key, formatted))
                })
                .collect::<Result<_, CliError>>()?,
        ),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| status_value(name, item, zone))
                .collect::<Result<_, CliError>>()?,
        ),
        Value::String(text) if name == "logged_at" => {
            Value::String(listing::local_time(text.parse()?, zone))
        }
        Value::Number(number) => {
            let negative = number.as_i64().filter(|quantity| *quantity < 0);
            let sign = if negative.is_some() { "-" } else { "" };
            match negative.map(i64::unsigned_abs).or(number.as_u64()) {
                Some(quantity) if name.ends_with("_bytes_per_second") => {
                    Value::String(format!("{sign}{}/s", listing::size(quantity)))
                }
                Some(quantity) if name.ends_with("_bytes") => {
                    Value::String(format!("{sign}{}", listing::size(quantity)))
                }
                Some(quantity) if name.ends_with("_seconds") => Value::String(format!(
                    "{sign}{}",
                    listing::duration(Duration::from_secs(quantity))
                )),
                _ => Value::Number(number),
            }
        }
        unchanged @ (Value::Null | Value::Bool(_) | Value::String(_)) => unchanged,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_run::{STATUS, printed};

    #[test]
    fn performance_timeout_floor_applies_only_to_test_performance() {
        assert_eq!(
            InstanceCommand::TestPerformance.min_request_timeout(),
            Some(Duration::from_secs(600))
        );
        assert_eq!(
            InstanceCommand::Status {
                skip_dashboard: false,
            }
            .min_request_timeout(),
            None
        );
    }

    #[tokio::test]
    async fn the_status_table_shows_sizes_times_and_lists_as_text() {
        let table = printed(&["instance", "status"], "table", STATUS).await;
        let cells: Vec<Vec<&str>> = table
            .lines()
            .map(|line| line.split('|').map(str::trim).collect())
            .collect();
        for (setting, value) in [
            ("version", "5.1.3"),
            ("quota_left_bytes", "-110.0 KiB"),
            ("temporary_folder_speed_bytes_per_second", "457.5 MiB/s"),
            ("uptime_seconds", "6m"),
            ("processor_score", "698583"),
            ("speed_limit_bytes_per_second", ""),
            // The rows below a list's first line leave the setting empty.
            ("", r#""Old job""#),
            ("", r#""logged_at": "2026-11-22 15:02:26 -07:00","#),
        ] {
            assert!(
                cells.contains(&vec!["", setting, value, ""]),
                "{setting} {value}: {table}"
            );
        }
    }

    #[tokio::test]
    async fn warnings_print_as_a_table_and_as_csv() {
        let reply = r#"{"warnings": [
            {"type": "ERROR", "text": "Disk full, paused", "time": 1795384946, "origin": "a.py1"}
        ]}"#;
        let table = printed(&["instance", "warnings"], "table", reply).await;
        assert_eq!(
            table,
            "\
+----------------------------+-------+-------------------+--------+
| Logged at                  | Level | Text              | Origin |
+=================================================================+
| 2026-11-22 15:02:26 -07:00 | error | Disk full, paused | a.py1  |
+----------------------------+-------+-------------------+--------+
"
        );
        let csv = printed(&["instance", "warnings"], "csv", reply).await;
        assert_eq!(
            csv,
            "\
level,text,logged_at,origin
error,\"Disk full, paused\",2026-11-22T22:02:26Z,a.py1
"
        );
        let json = printed(&["instance", "warnings"], "json", reply).await;
        let warnings: Value = serde_json::from_str(&json).unwrap();
        output::assert_model_coverage("WARNINGS", &WARNINGS, &warnings["warnings"][0], &[], &[])
            .unwrap();
    }

    #[tokio::test]
    async fn only_the_category_table_names_the_default_category() {
        let reply = r#"{"categories": ["*", "tv"]}"#;
        let table = printed(&["instance", "categories"], "table", reply).await;
        assert_eq!(
            table,
            "\
+---------+
| Name    |
+=========+
| Default |
|---------|
| tv      |
+---------+
"
        );
        let csv = printed(&["instance", "categories"], "csv", reply).await;
        assert_eq!(csv, "name\n*\ntv\n");
        output::assert_table_spec_layout("CATEGORIES", &CATEGORIES).unwrap();
    }

    #[tokio::test]
    async fn scripts_print_one_name_per_row() {
        let reply = r#"{"scripts": ["None", "ok.sh"]}"#;
        let table = printed(&["instance", "scripts"], "table", reply).await;
        assert_eq!(
            table,
            "\
+-------+
| Name  |
+=======+
| ok.sh |
+-------+
"
        );
        let csv = printed(&["instance", "scripts"], "csv", reply).await;
        assert_eq!(csv, "name\nok.sh\n");
        output::assert_table_spec_layout("SCRIPTS", &SCRIPTS).unwrap();
    }
}
