# sabnzbd-rs

[![crates.io](https://img.shields.io/crates/v/sabnzbd-cli.svg)](https://crates.io/crates/sabnzbd-cli)
[![docs.rs](https://img.shields.io/docsrs/sabnzbd-core)](https://docs.rs/sabnzbd-core)
[![CI](https://github.com/seferino-fernandez/sabnzbd-rs/actions/workflows/pull-request-validation.yml/badge.svg?branch=main)](https://github.com/seferino-fernandez/sabnzbd-rs/actions/workflows/pull-request-validation.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A command-line tool and MCP server for people who run
[SABnzbd](https://sabnzbd.org). Add NZBs and manage the queue, history and
settings from the terminal, with table, JSON or CSV output you can pipe into
scripts. Or let an LLM client such as Claude watch and manage downloads through
an MCP server that can be locked to read-only and asks for confirmation before
destructive tools when the client supports it. Both ship as prebuilt binaries
for macOS, Linux and Windows. Underneath is `sabnzbd-core`, a typed async Rust
client you can use on its own.

![sabnzbd adding two NZBs, piping the queue into jq, pausing and resuming, then listing history and server totals](assets/demo.gif)

**Scope.** Written for and tested against SABnzbd 5.1 and 5.2. Other versions
may work but are not tested. The MCP server covers download jobs, status and a
few instance controls such as pausing post-processing; changing settings,
restarting and shutting down stay with the CLI and the library. It speaks stdio
only.

sabnzbd-rs is an unofficial project, not affiliated with or endorsed by the
SABnzbd team.

## Installation

Install prebuilt binaries with Homebrew (macOS and Linux):

```bash
brew install seferino-fernandez/tools/sabnzbd
brew install seferino-fernandez/tools/sabnzbd-mcp
```

Or with [`cargo-binstall`](https://github.com/cargo-bins/cargo-binstall):

```bash
cargo binstall sabnzbd-cli
cargo binstall sabnzbd-mcp
```

Or build from [crates.io](https://crates.io/) with Rust 1.100 or newer and a C
compiler:

```bash
cargo install --locked sabnzbd-cli
cargo install --locked sabnzbd-mcp
```

The `sabnzbd-cli` crate installs the `sabnzbd` binary. Some packages of
SABnzbd itself install a launcher with the same name; your `PATH` order decides
which one runs. To use the library, add `sabnzbd-core = "0.1"` to
`[dependencies]`. From a checkout, `just install` builds and installs both
binaries.

On a system without CA certificates, such as a minimal container, both binaries
fail with `could not set up the http client` for an `https://` URL or behind
a proxy. Set `SSL_CERT_FILE` to the path of a CA bundle to fix it.

## Quick start

Point the CLI at your SABnzbd and check that it answers:

```shell
export SABNZBD_BASE_URL=http://localhost:8080
export SABNZBD_API_KEY=your-api-key   # SABnzbd: Config > General > API Key
sabnzbd check-credential
sabnzbd queue list
```

To give Claude Code access to the same instance, save the API key to a file and
register `sabnzbd-mcp` with both variables set, read-only to start with:

```shell
claude mcp add sabnzbd \
  -e SABNZBD_BASE_URL=http://localhost:8080 \
  -e SABNZBD_API_KEY_FILE=/path/to/sabnzbd-api-key \
  -e SABNZBD_MCP_READ_ONLY=true \
  -- sabnzbd-mcp
```

Without a key the server exits at startup. Drop `SABNZBD_MCP_READ_ONLY` to
allow writes. [MCP server](#mcp-server) covers other clients.

## Crates

| Crate | Description |
| --- | --- |
| [`sabnzbd-core`](crates/sabnzbd-core/README.md) | Async SABnzbd API client library |
| [`sabnzbd-cli`](crates/sabnzbd-cli/README.md) | Terminal CLI (`sabnzbd`) |
| [`sabnzbd-mcp`](crates/sabnzbd-mcp/README.md) | MCP server (`sabnzbd-mcp`) for LLM clients |

The CLI and the MCP server both build on the core library, which owns requests,
credentials, configuration and errors. An unpublished fourth crate,
`sabnzbd-test-support`, serves recorded SABnzbd replies to the tests.

## API client

`SabnzbdClient` groups its typed calls into handles such as `client.queue()`,
`client.history()`, `client.servers()` and `client.instance_config()`. Each call
sends one request, follows no redirects and is never retried, with two
exceptions. Reading a category by a name with capitals asks again in lowercase
when SABnzbd does not find it. Saving a category, sorter or RSS feed asks for the
SABnzbd version first when a list has a single entry that contains a space.
Failures are a typed `Error` that says whether the request may have taken effect.

```rust,ignore
use sabnzbd_core::{Credential, QueueQuery, SabnzbdClient};

let client = SabnzbdClient::builder("http://localhost:8080", Credential::api_key(key)).build()?;
for job in client.queue().list(&QueueQuery::new()).await?.jobs {
    println!("{}: {}", job.id.as_str(), job.name);
}
```

The [`sabnzbd-core` README](crates/sabnzbd-core/README.md) covers features and
compatibility, and [docs.rs](https://docs.rs/sabnzbd-core) has the full
reference.

## CLI

```shell
sabnzbd add release.nzb --priority high
sabnzbd queue pause --for 10m
sabnzbd queue list --output json | jq '.jobs[].name'
sabnzbd history list --failed
```

Results go to stdout as a table, JSON or CSV (`-o`); errors, hints and logs go
to stderr. Dangerous commands ask first, and need `--yes` when there is no
terminal to ask on. Exit codes separate a failed request from one whose outcome
is unknown. The [`sabnzbd-cli` README](crates/sabnzbd-cli/README.md) lists the
commands, exit codes, shell completions and man pages.

## MCP server

`sabnzbd-mcp` offers 51 tools for jobs, history, scripts, categories, warnings
and server statistics. Register it with your client as a stdio server. For
Claude Desktop (`claude_desktop_config.json`) or a project's `.mcp.json`:

```json
{
  "mcpServers": {
    "sabnzbd": {
      "command": "sabnzbd-mcp",
      "env": {
        "SABNZBD_BASE_URL": "http://localhost:8080",
        "SABNZBD_API_KEY_FILE": "/path/to/sabnzbd-api-key"
      }
    }
  }
}
```

- **Read-only mode:** `--read-only`, `SABNZBD_MCP_READ_ONLY=true` or
  `[mcp] read_only = true` registers only the tools that read.
- **Confirmation:** destructive tools ask through form elicitation when the
  client supports it. By default other clients run them directly; set
  `[mcp] confirm_destructive = "require"` to refuse them instead.
- **NZB key:** with an NZB key instead of an API key, only the add, version and
  credential tools are registered.

The [`sabnzbd-mcp` README](crates/sabnzbd-mcp/README.md) lists every tool.

## Configuration

Both binaries read the same settings, highest precedence first: command-line
flag, `SABNZBD_*` environment variable, `*_FILE` environment variable,
`config.toml`, built-in default. The file is `sabnzbd/config.toml` under your
platform's config directory (`~/.config/sabnzbd/config.toml` on Linux), or the
one named by `--config` or `SABNZBD_CONFIG`.

[`config.toml.example`](config.toml.example) shows every key. Prefer a key file
or the config file to `--api-key`, which other users can see in process
listings. `sabnzbd local-config show` prints the resolved settings and where
each came from, without the key.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) to set up the checks, and
[SECURITY.md](SECURITY.md) to report a vulnerability.

## License

[MIT](LICENSE)
