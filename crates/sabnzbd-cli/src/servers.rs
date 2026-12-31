//! Inspect and test the instance's servers.

use clap::{Args, Subcommand};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::input;
use sabnzbd_core::{SabnzbdClient, ServerStatistics, ServerTest, input::CertificateVerification};

use crate::{
    commands::CommandOutcome,
    diagnostic::CliError,
    inputs::{self, LocalFilePath},
    io::Io,
    listing,
    output::{ACCEPTANCE, CsvColumn, CsvSpec, OutputFormat, Reply, TableColumn, TableSpec},
};

#[derive(Subcommand)]
pub(crate) enum ServersCommand {
    /// Show server transfer totals.
    #[command(
        after_help = "Examples:\n  sabnzbd servers statistics\n  sabnzbd servers statistics --output csv"
    )]
    Statistics,
    #[command(
        about = "Test a server connection.",
        long_about = "Test a server connection. The instance's own 5-second timeout applies, so a slow server can fail the test. A silent address takes 15 to 20 seconds.",
        after_help = "Examples:\n  sabnzbd servers test --host server.example.com --port 563 --tls\n  sabnzbd servers test --host server.example.com --server my-server"
    )]
    Test(ServerTestArgs),
    #[command(
        about = "Unblock a server.",
        long_about = format!("Unblock a server by its name in the instance config. The display name in instance status is ignored, and the instance can still report success. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd servers unblock my-server"
    )]
    Unblock {
        /// Server name in the instance config.
        server: input::NonBlank,
    },
    #[command(
        about = "Disconnect the instance from its servers.",
        long_about = format!("Disconnect the instance from its servers. {ACCEPTANCE}"),
        after_help = "Examples:\n  sabnzbd servers disconnect"
    )]
    Disconnect,
}

#[derive(Args)]
pub(crate) struct ServerTestArgs {
    /// Server host to test.
    #[arg(long)]
    host: input::NonBlank,
    /// Server port.
    #[arg(long)]
    port: Option<u16>,
    /// Server username.
    #[arg(long)]
    username: Option<String>,
    /// Use the password stored under this server name in the instance config.
    #[arg(long, conflicts_with = "password_file")]
    server: Option<input::NonBlank>,
    /// Read the password from a local file, trimming trailing whitespace.
    #[arg(long, value_name = "FILE")]
    password_file: Option<LocalFilePath>,
    /// Use TLS.
    #[arg(long)]
    tls: bool,
    /// Number of connections.
    #[arg(long, value_name = "N")]
    connections: Option<u32>,
    /// TLS certificate verification level.
    #[arg(long, value_enum, value_name = "LEVEL")]
    certificate_verification: Option<CertificateVerification>,
    /// TLS cipher list.
    #[arg(long, value_name = "TEXT")]
    tls_ciphers: Option<String>,
    /// Number of articles per pipelined request.
    #[arg(long, value_name = "N")]
    articles_per_request: Option<u32>,
}

impl ServerTestArgs {
    fn prepare(self, io: &Io) -> Result<ServerTest, CliError> {
        let mut test = ServerTest::new(self.host);
        if let Some(port) = self.port {
            test = test.port(port);
        }
        if let Some(username) = self.username {
            test = test.username(username);
        }
        if let Some(server) = self.server {
            test = test.saved_password_of(server);
        }
        if let Some(path) = self.password_file {
            test = test.password(inputs::read_password_file(path.as_path(), io)?);
        }
        if self.tls {
            test = test.tls(true);
        }
        if let Some(connections) = self.connections {
            test = test.connections(connections);
        }
        if let Some(level) = self.certificate_verification {
            test = test.certificate_verification(level);
        }
        if let Some(ciphers) = self.tls_ciphers {
            test = test.tls_ciphers(ciphers);
        }
        if let Some(count) = self.articles_per_request {
            test = test.articles_per_request(count);
        }
        Ok(test)
    }
}

pub(crate) enum PreparedServers {
    Statistics,
    Test(Box<ServerTest>),
    Unblock(input::NonBlank),
    Disconnect,
}

impl ServersCommand {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::Statistics => &[Call::ServersStatistics],
            Self::Test(_) => &[Call::ServersTest],
            Self::Unblock { .. } => &[Call::ServersUnblock],
            Self::Disconnect => &[Call::ServersDisconnect],
        }
    }

    pub(crate) const fn returns_rows(&self) -> bool {
        matches!(self, Self::Statistics)
    }

    pub(crate) fn prepare(self, io: &Io) -> Result<PreparedServers, CliError> {
        match self {
            Self::Statistics => Ok(PreparedServers::Statistics),
            Self::Test(args) => Ok(PreparedServers::Test(Box::new(args.prepare(io)?))),
            Self::Unblock { server } => Ok(PreparedServers::Unblock(server)),
            Self::Disconnect => Ok(PreparedServers::Disconnect),
        }
    }
}

impl PreparedServers {
    pub(crate) async fn run(
        self,
        client: &SabnzbdClient,
        format: OutputFormat,
    ) -> Result<CommandOutcome, CliError> {
        match self {
            Self::Statistics => Ok(CommandOutcome::ok(statistics_reply(
                &client.servers().statistics().await?,
                format,
            )?)),
            Self::Test(options) => {
                CommandOutcome::from_outcome(&client.servers().test(&options).await?)
            }
            Self::Unblock(server) => {
                client.servers().unblock(&server).await?;
                Ok(CommandOutcome::ok(Reply::accepted(
                    "Requested a server unblock.",
                )))
            }
            Self::Disconnect => {
                client.servers().disconnect().await?;
                Ok(CommandOutcome::ok(Reply::accepted(
                    "Requested server disconnection.",
                )))
            }
        }
    }
}

struct ServerRow {
    name: String,
    total_bytes: u64,
    month_bytes: u64,
    week_bytes: u64,
    day_bytes: u64,
}

const SERVER_STATISTICS: TableSpec<ServerRow> = TableSpec {
    table: &[
        TableColumn::new("name", "Name", |row, ()| Ok(row.name.clone())),
        TableColumn::new("total_bytes", "Total", |row, ()| {
            Ok(listing::size(row.total_bytes))
        }),
        TableColumn::new("month_bytes", "Month", |row, ()| {
            Ok(listing::size(row.month_bytes))
        }),
        TableColumn::new("week_bytes", "Week", |row, ()| {
            Ok(listing::size(row.week_bytes))
        }),
        TableColumn::new("day_bytes", "Day", |row, ()| {
            Ok(listing::size(row.day_bytes))
        }),
    ],
    csv: CsvSpec::Columns(&[
        CsvColumn::new("name", |row, ()| Ok(row.name.clone())),
        CsvColumn::new("total_bytes", |row, ()| Ok(row.total_bytes.to_string())),
        CsvColumn::new("month_bytes", |row, ()| Ok(row.month_bytes.to_string())),
        CsvColumn::new("week_bytes", |row, ()| Ok(row.week_bytes.to_string())),
        CsvColumn::new("day_bytes", |row, ()| Ok(row.day_bytes.to_string())),
    ]),
};

fn statistics_reply(
    statistics: &ServerStatistics,
    format: OutputFormat,
) -> Result<Reply, CliError> {
    let rows: Vec<ServerRow> = statistics
        .servers
        .iter()
        .map(|(name, stat)| ServerRow {
            name: name.clone(),
            total_bytes: stat.total_bytes,
            month_bytes: stat.month_bytes,
            week_bytes: stat.week_bytes,
            day_bytes: stat.day_bytes,
        })
        .collect();
    let listing = SERVER_STATISTICS.listing(statistics, &rows, &(), format)?;
    Ok(Reply::listing(listing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Status,
        test_run::{printed, run},
    };
    use serde_json::Value;

    #[tokio::test]
    async fn statistics_print_as_a_table_and_as_csv() {
        let reply = r#"{"total": 5000, "month": 400, "week": 30, "day": 2, "servers": {"news": {
            "total": 4096, "month": 300, "week": 20, "day": 1,
            "daily": {}, "articles_tried": {}, "articles_success": {}
        }}}"#;
        let table = printed(&["servers", "statistics"], "table", reply).await;
        assert_eq!(
            table,
            "\
+------+---------+-------+------+-----+
| Name | Total   | Month | Week | Day |
+=====================================+
| news | 4.0 KiB | 300 B | 20 B | 1 B |
+------+---------+-------+------+-----+
"
        );
        let csv = printed(&["servers", "statistics"], "csv", reply).await;
        assert_eq!(
            csv,
            "\
name,total_bytes,month_bytes,week_bytes,day_bytes
news,4096,300,20,1
"
        );
        let json = printed(&["servers", "statistics"], "json", reply).await;
        crate::output::assert_model_coverage(
            "SERVER_STATISTICS",
            &SERVER_STATISTICS,
            &serde_json::from_str::<Value>(&json).unwrap()["servers"]["news"],
            &[
                ("daily_bytes", "a map of bytes by day"),
                ("articles_tried", "a map of article attempts by day"),
                ("articles_failed", "a map of article failures by day"),
            ],
            &["name"],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn a_failed_server_test_prints_the_reason_and_has_its_own_status() {
        let reply = r#"{"value": {"result": false, "message": "481 refused"}}"#;
        let tested = run(&["servers", "test", "--host", "news.test"], reply).await;
        assert_eq!(tested.status, Status::CheckFailed);
        assert_eq!(tested.stderr, "");
        assert_eq!(
            tested.stdout,
            "\
+---------+-------------+
| Setting | Value       |
+=======================+
| passed  | false       |
|---------+-------------|
| message | 481 refused |
+---------+-------------+
"
        );
    }
}
