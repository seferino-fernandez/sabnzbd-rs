//! Test the indexers set up on the instance.

use std::time::Duration;

use clap::{Args, Subcommand};
#[cfg(test)]
use sabnzbd_core::Call;
use sabnzbd_core::{IndexerTest, SabnzbdClient, input};

use crate::{
    commands::CommandOutcome,
    diagnostic::CliError,
    inputs::{self, LocalFilePath},
    io::Io,
};

/// `SABnzbd` gives an indexer 15 seconds per request, and tries each of its addresses in turn.
const TIMEOUT_FLOOR: Duration = Duration::from_mins(1);

#[derive(Subcommand)]
pub(crate) enum IndexersCommand {
    #[command(
        about = "Test an indexer.",
        long_about = "Test an indexer. Needs SABnzbd 5.2 or later. The instance reads the indexer's capabilities and runs a search for one result. If the instance cannot reach the indexer, its message can include the indexer's API key.",
        after_help = "Examples:\n  sabnzbd indexers test --url https://api.example.com --indexer-key-file ./indexer-key\n  sabnzbd indexers test --url https://api.example.com --indexer my-indexer"
    )]
    Test(IndexerTestArgs),
}

#[derive(Args)]
pub(crate) struct IndexerTestArgs {
    /// Indexer URL to test.
    #[arg(long)]
    url: input::NonBlank,
    /// Use the API path stored under this indexer name in the instance config, and its API key unless --indexer-key-file is given.
    #[arg(long, value_name = "NAME")]
    indexer: Option<input::NonBlank>,
    /// Read the indexer's API key from a local file, trimming trailing whitespace.
    #[arg(long, value_name = "FILE")]
    indexer_key_file: Option<LocalFilePath>,
}

impl IndexerTestArgs {
    fn prepare(self, io: &Io) -> Result<IndexerTest, CliError> {
        let mut test = IndexerTest::new(self.url);
        if let Some(name) = self.indexer {
            test = test.saved_indexer(name);
        }
        if let Some(path) = self.indexer_key_file {
            test = test.api_key(inputs::read_indexer_key_file(path.as_path(), io)?);
        }
        Ok(test)
    }
}

pub(crate) enum PreparedIndexers {
    Test(IndexerTest),
}

impl IndexersCommand {
    #[cfg(test)]
    pub(crate) const fn calls(&self) -> &'static [Call] {
        match self {
            Self::Test(_) => &[Call::IndexersTest],
        }
    }

    pub(crate) const fn min_request_timeout() -> Duration {
        TIMEOUT_FLOOR
    }

    pub(crate) fn prepare(self, io: &Io) -> Result<PreparedIndexers, CliError> {
        match self {
            Self::Test(args) => Ok(PreparedIndexers::Test(args.prepare(io)?)),
        }
    }
}

impl PreparedIndexers {
    pub(crate) async fn run(self, client: &SabnzbdClient) -> Result<CommandOutcome, CliError> {
        match self {
            Self::Test(options) => {
                CommandOutcome::from_outcome(&client.indexers().test(&options).await?)
            }
        }
    }
}
