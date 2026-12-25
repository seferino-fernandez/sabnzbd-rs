//! Model Context Protocol server that exposes `SABnzbd` observation and job
//! operations to local clients over standard input and output.

mod cli_docs;
mod config;
mod shared;
mod tools;

use rmcp::ServiceExt as _;
use sabnzbd_core::{Config, SabnzbdClient, SabnzbdClientBuilder};
use std::{
    io::{IsTerminal as _, Write, stderr},
    process::ExitCode,
};
use tracing_subscriber::{
    EnvFilter, filter::filter_fn, layer::SubscriberExt as _, util::SubscriberInitExt as _,
};

use clap::{CommandFactory, Parser};
use shared::{Args, Command};
use tracing::{Level, level_filters::LevelFilter};

use crate::config::{McpConfig, ServerConfig};
use crate::tools::AppTools;

/// Applies when neither `-v`/`-q`, `SABNZBD_LOG_LEVEL` nor `[log] level` sets one.
const DEFAULT_LOG_LEVEL: LevelFilter = LevelFilter::INFO;

fn report(error: &anyhow::Error, code: u8) -> ExitCode {
    let message = format!("{error:#}").replace(['\r', '\n'], " ");
    drop(writeln!(stderr().lock(), "sabnzbd-mcp: {message}"));
    ExitCode::from(code)
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| report(&error, 1))
}

fn run() -> anyhow::Result<ExitCode> {
    if cli_docs::dynamic_completion().unwrap_or_else(|error| error.exit()) {
        return Ok(ExitCode::SUCCESS);
    }

    let args = Args::parse();

    // Static completion scripts need no config, so emit and return early.
    if let Some(Command::Completions { shell }) = &args.command {
        cli_docs::write_completions(*shell, Args::command())?;
        return Ok(ExitCode::SUCCESS);
    }

    // Man pages need no config, so emit and return early.
    if let Some(Command::Man { out_dir }) = &args.command {
        cli_docs::write_man_pages(Args::command(), out_dir)?;
        return Ok(ExitCode::SUCCESS);
    }

    run_server(&args)
}

#[tokio::main]
async fn run_server(args: &Args) -> anyhow::Result<ExitCode> {
    let config = match ServerConfig::load(args.config.as_deref(), &args.overrides()) {
        Ok(config) => config,
        Err(error) => return Ok(report(&error, 1)),
    };
    start_logging(args, &config.core)?;
    let base_url = config.core.base_url_for_log();
    let config_file = config.core.config_file_for_log();
    let client = SabnzbdClientBuilder::try_from(config.core).and_then(|builder| {
        builder
            .user_agent_product(concat!("sabnzbd-mcp/", env!("CARGO_PKG_VERSION")))
            .build()
    });
    let client = match client {
        Ok(client) => client,
        Err(error) => return Ok(report(&error.into(), 1)),
    };
    tracing::info!(
        base_url = ?base_url,
        config_file = ?config_file,
        credential = ?client.credential_kind(),
        read_only = config.mcp.read_only,
        confirm_destructive = %config.mcp.confirm_destructive,
        "sabnzbd-mcp starting"
    );
    serve_stdio(client, &config.mcp).await?;
    Ok(ExitCode::SUCCESS)
}

async fn serve_stdio(client: SabnzbdClient, config: &McpConfig) -> anyhow::Result<()> {
    let tools = AppTools::new(client, config.tool_options());
    let service = match tools.serve(rmcp::transport::io::stdio_pipes()).await {
        Ok(service) => service,
        Err(rmcp::service::ServerInitializeError::ConnectionClosed(_)) => return Ok(()),
        // The library's error prints the whole message.
        Err(rmcp::service::ServerInitializeError::ExpectedInitializeRequest(_)) => {
            anyhow::bail!("the client's first message was not a request")
        }
        Err(error) => return Err(error.into()),
    };
    match service.waiting().await? {
        rmcp::service::QuitReason::Closed => {}
        rmcp::service::QuitReason::Cancelled => anyhow::bail!("stdio service cancelled"),
        rmcp::service::QuitReason::JoinError(error) => return Err(error.into()),
        other => anyhow::bail!("stdio service stopped: {other:?}"),
    }
    Ok(())
}

fn start_logging(args: &Args, config: &Config) -> anyhow::Result<()> {
    let targets = |level| {
        EnvFilter::new(format!(
            "sabnzbd_core={level},sabnzbd_mcp={level},rmcp={level}"
        ))
    };
    let rust_log = std::env::var("RUST_LOG").ok();
    let filter = if let Some(value) = rust_log.filter(|value| !value.trim().is_empty()) {
        if let Ok(filter) = EnvFilter::try_new(value) {
            filter
        } else {
            writeln!(
                stderr().lock(),
                "sabnzbd-mcp: warning: invalid RUST_LOG filter; using info"
            )?;
            targets(DEFAULT_LOG_LEVEL)
        }
    } else {
        let flag = args
            .verbosity
            .is_present()
            .then(|| args.verbosity.tracing_level_filter());
        let (level, warning) = config.resolve_log_level(flag, DEFAULT_LOG_LEVEL);
        if let Some(warning) = warning {
            writeln!(stderr().lock(), "sabnzbd-mcp: warning: {warning}")?;
        }
        targets(level)
    };
    tracing_subscriber::fmt()
        .with_writer(stderr)
        .with_env_filter(filter)
        .with_ansi(
            stderr().is_terminal()
                && std::env::var_os("NO_COLOR").is_none()
                && std::env::var_os("TERM").is_none_or(|v| v != "dumb"),
        )
        .finish()
        // Below info, rmcp prints whole messages, which hold tool arguments and results.
        .with(filter_fn(|metadata| {
            *metadata.level() <= Level::INFO || !metadata.target().starts_with("rmcp")
        }))
        .try_init()
        .map_err(|error| anyhow::anyhow!("could not start logging: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_logging_reports_an_installed_subscriber() {
        // Fails only if another test in this process installed one first.
        let _installed = tracing::subscriber::set_global_default(tracing_subscriber::registry());
        let args = Args::try_parse_from(["sabnzbd-mcp"]).unwrap();
        let error = start_logging(&args, &Config::default()).unwrap_err();
        assert!(
            error.to_string().starts_with("could not start logging: "),
            "{error}"
        );
    }
}
