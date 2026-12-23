//! Command-line arguments for the MCP server.

use clap::{Parser, Subcommand};
use clap_verbosity_flag::Verbosity;

use crate::cli_docs::CompletionShell;

use crate::config::ServerOverrides;
use sabnzbd_core::{ConfigOverrides, SecretString};

/// CLI arguments for the MCP server.
#[derive(Parser)]
#[command(
    name = "sabnzbd-mcp",
    about = "MCP server exposing the SABnzbd API",
    version,
    after_long_help = crate::cli_docs::environment_help()
)]
pub(crate) struct Args {
    /// Optional subcommand. When omitted, the MCP server runs over stdio.
    #[command(subcommand)]
    pub command: Option<Command>,

    #[expect(
        clippy::doc_markdown,
        reason = "clap renders this doc comment verbatim as --help text, so backticks would show"
    )]
    /// Path to config.toml [env: SABNZBD_CONFIG]. A path named here or by
    /// SABNZBD_CONFIG must exist.
    #[arg(long, value_name = "PATH")]
    pub config: Option<std::path::PathBuf>,

    /// Logging verbosity: info by default, `-v` debug and `-vv` trace;
    /// `-q` warn, `-qq` error and `-qqq` off. When passed, overrides `SABNZBD_LOG_LEVEL` and
    /// `[log] level`; with none of them set, the default is info. `RUST_LOG`
    /// still overrides everything.
    #[command(flatten)]
    pub verbosity: Verbosity<clap_verbosity_flag::InfoLevel>,

    /// Override the upstream base URL.
    #[arg(long)]
    pub base_url: Option<String>,

    #[arg(
        long,
        help = "Override the API key (visible in process list; prefer SABNZBD_API_KEY or SABNZBD_API_KEY_FILE).",
        long_help = "Override the API key for this invocation. Warning: values passed via command-line flags may be visible to other local users in the process list and host configs; prefer SABNZBD_API_KEY or SABNZBD_API_KEY_FILE."
    )]
    pub api_key: Option<String>,

    #[arg(
        long,
        help = "Override the NZB key (visible in process list; prefer SABNZBD_NZB_KEY or SABNZBD_NZB_KEY_FILE).",
        long_help = "Override the NZB key for this invocation. Warning: values passed via command-line flags may be visible to other local users in the process list and host configs; prefer SABNZBD_NZB_KEY or SABNZBD_NZB_KEY_FILE."
    )]
    pub nzb_key: Option<String>,

    /// Offer only tools whose calls are reads.
    #[arg(long)]
    pub read_only: bool,
}

/// Subcommands for the MCP server binary.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Generate a shell completion script (bash, elvish, fish, nushell,
    /// powershell, zsh).
    Completions {
        /// Shell to generate the completion script for.
        shell: CompletionShell,
    },
    #[expect(
        clippy::doc_markdown,
        reason = "clap renders this doc comment verbatim as --help text, so backticks would show"
    )]
    /// Generate man pages for the server and all subcommands into <OUT_DIR>.
    Man {
        /// Directory to write the generated man pages into (created if missing).
        out_dir: std::path::PathBuf,
    },
}

impl Args {
    /// Returns the CLI flags as the loader's top layer.
    pub(crate) fn overrides(&self) -> ServerOverrides {
        let mut core = ConfigOverrides::default();
        core.base_url.clone_from(&self.base_url);
        core.api_key = self.api_key.as_deref().map(SecretString::from);
        core.nzb_key = self.nzb_key.as_deref().map(SecretString::from);
        ServerOverrides {
            core,
            read_only: self.read_only,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_flag_is_not_accepted_and_key_flags_parse() {
        let parsed = Args::try_parse_from(["sabnzbd-mcp", "--transport", "stdio"]);
        assert_eq!(
            parsed.err().map(|err| err.kind()),
            Some(clap::error::ErrorKind::UnknownArgument)
        );
        let api_args = Args::try_parse_from(["sabnzbd-mcp", "--api-key", "k"]).unwrap();
        assert_eq!(api_args.api_key.as_deref(), Some("k"));
        let nzb_args = Args::try_parse_from(["sabnzbd-mcp", "--nzb-key", "n"]).unwrap();
        assert_eq!(nzb_args.nzb_key.as_deref(), Some("n"));
    }

    #[test]
    fn clap_tree_contract() {
        use clap::CommandFactory as _;
        use std::fmt::Write as _;
        fn describe(command: &clap::Command, path: &str, out: &mut String) {
            writeln!(out, "{path}").unwrap();
            for arg in command.get_arguments() {
                let choices: Vec<_> = arg
                    .get_possible_values()
                    .into_iter()
                    .map(|v| v.get_name().to_owned())
                    .collect();
                writeln!(out, "  {} long={:?} short={:?} position={:?} required={} choices={choices:?} default={:?}",
                arg.get_id(), arg.get_long(), arg.get_short(), arg.get_index(), arg.is_required_set(), arg.get_default_values()).unwrap();
            }
            for sub in command.get_subcommands() {
                describe(sub, &format!("{path} {}", sub.get_name()), out);
            }
        }
        let mut tree = Args::command();
        tree.build();
        let mut description = String::new();
        describe(&tree, tree.get_name(), &mut description);
        insta::assert_snapshot!(description);
    }
}
