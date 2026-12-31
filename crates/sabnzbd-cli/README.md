# sabnzbd-cli

An unofficial terminal client for SABnzbd 5.1 and 5.2, independent of the SABnzbd
project. The installed binary is named `sabnzbd`, which is also the name of
SABnzbd's own launcher in nixpkgs, OpenBSD, Void, Termux and Scoop. Your `PATH`
order decides which binary runs.

## Install

Install a prebuilt binary with Homebrew (macOS and Linux) or `cargo-binstall`:

```shell
brew install seferino-fernandez/tools/sabnzbd
cargo binstall sabnzbd-cli
```

Or build it from crates.io:

```shell
cargo install --locked sabnzbd-cli
```

From a checkout, run this at the workspace root to build `target/release/sabnzbd`.

```shell
cargo build --locked --release -p sabnzbd-cli
```

Building requires Rust **1.100** or newer and a C compiler for `aws-lc`.

## Quick start

Set the URL of your instance and enter its API key. In Bash, `read -rs` keeps
the key off the terminal and out of shell history. Use the path to a local NZB.

```shell
export SABNZBD_BASE_URL=http://localhost:8080
read -rs SABNZBD_API_KEY
export SABNZBD_API_KEY
sabnzbd queue list
sabnzbd add release.nzb
```

## Common tasks

Add a local NZB in the paused state, then refresh the queue until interrupted.

```shell
sabnzbd add 'release with spaces.nzb' --paused
while true; do
  sabnzbd queue list
  sleep 2
done
```

Pause all downloads for ten minutes, resume early, or see failed jobs in history.

```shell
sabnzbd queue pause --for 10m
sabnzbd queue resume
sabnzbd history list --failed
```

Limit downloads to 50% of the instance's `bandwidth_max`. If `bandwidth_max`
is unset, the percentage limits nothing.

```shell
sabnzbd queue set-speed-limit-percent 50
```

Copy the job ID from the queue listing and enter it at the prompt. Delete that
job with explicit confirmation.

```shell
printf 'Job ID> '
read -r job_id
sabnzbd queue delete "$job_id" --yes
```

## Commands

| Group | Purpose |
| --- | --- |
| `queue` | List and control queued jobs and their files. |
| `history` | List and manage job history. |
| `instance` | Inspect and control the running instance. |
| `servers` | Inspect and test servers and manage their connections. |
| `indexers` | Search and test the indexers set up on the instance. |
| `orphaned-jobs` | Retry or delete orphaned jobs. |
| `instance-config` | Read or change settings stored on the instance. |
| `local-config` | Inspect the settings used by this CLI. |

The root commands include `add`, `status`, `version` and `check-credential`. Use
`--help` at any level or generate man pages for offline reference.

```shell
sabnzbd --help
sabnzbd queue list --help
sabnzbd man ./man
```

## Dangerous commands

These commands confirm before acting unless `--yes` (`-y`) is supplied. On an
interactive terminal they prompt `[y/N]` on stderr; declining aborts with exit
code 1. When non-interactive (piped stdin or redirected stderr), omitting `--yes`
describes the action, exits 2 and sends no request. Supply `--yes` in scripts.

| Group | Commands requiring `--yes` |
| --- | --- |
| `queue` | `delete`, `delete-files`, `set-on-finish-action` |
| `history` | `delete`, `archive`, `mark-completed` |
| `instance` | `shut-down`, `restart` |
| `orphaned-jobs` | `delete` |
| `instance-config` | `set`, `reset-to-default`, `save-server`, `save-category`, `save-rss-feed`, `save-sorter`, `save-indexer`, `delete-server`, `delete-category`, `delete-rss-feed`, `delete-sorter`, `delete-indexer`, `regenerate` |

## Output

Results go to stdout. The default `-o`/`--output table` is for reading in a
terminal. `-o json` (`--output json`) prints one pretty-printed object. `-o csv`
(`--output csv`) is available for commands that return rows and always includes a header.
CSV cells are written as data, but because a spreadsheet may evaluate cells
starting with `=`, `+`, `-` or `@` as formulas, open the file as text or import
it with text columns.
Errors, hints, logs and notices go to stderr.

Queue and history listings show up to 50 jobs by default in any format. Use
`--all` for all matches, or use `--start` and `--limit` to page. When the
default limit cuts a listing short, the CLI prints a notice on stderr even
with `-q`. In a terminal, their tables cut long job names, so that they fit from
about 120 columns. Piped tables, JSON and CSV keep the full names.

```shell
sabnzbd queue list --output json | jq '.jobs'
sabnzbd history list --all --output csv > history.csv
```

## Exit codes

| Code | Meaning | When it applies |
| --- | --- | --- |
| 0 | Success | Includes empty listings and closed stdout pipes (`BrokenPipe`). |
| 1 | Runtime, configuration, or aborted error | Local configuration errors, unreachable instance, access denied, target not found, instance refusal, declined interactive confirmation, and write failures other than a closed stdout pipe. |
| 2 | Usage error or missing confirmation | Nothing was sent. Includes invalid arguments, unsupported output formats, non-interactive missing `--yes`, and unreadable input files. |
| 3 | Check failed | A failed server test or backup, or certificates that were not regenerated. The result is printed. |
| 4 | Queued or still running (outcome unknown) | The operation may have acted or still be running before a timeout, protocol, or unexpected server error. |

On Linux and macOS, shells report 130 when Ctrl-C ends the program. A request already sent may still take effect.

## Local config

Copy the [sample local config](https://github.com/seferino-fernandez/sabnzbd-rs/blob/main/config.toml.example) to `sabnzbd/config.toml`
under your platform's config directory, typically
`~/.config/sabnzbd/config.toml` on Linux. An explicitly selected file must
exist. The default file may be absent. Select a file with `--config`, then
`SABNZBD_CONFIG`, in order of precedence.

| Setting | File | Environment | Flag | Default |
| --- | --- | --- | --- | --- |
| Base URL | `base_url` | `SABNZBD_BASE_URL` | `--base-url` | `http://localhost:8080` |
| API key | `api_key`, `api_key_file` | `SABNZBD_API_KEY`, `SABNZBD_API_KEY_FILE` | `--api-key` | none |
| NZB key | `nzb_key`, `nzb_key_file` | `SABNZBD_NZB_KEY`, `SABNZBD_NZB_KEY_FILE` | `--nzb-key` | none |
| Request timeout (minimum 1 second) | `http.request_timeout_secs` | `SABNZBD_HTTP_REQUEST_TIMEOUT_SECS` | none | `30` |
| Connect timeout (minimum 1 second) | `http.connect_timeout_secs` | `SABNZBD_HTTP_CONNECT_TIMEOUT_SECS` | none | `10` |
| Trusted certificate | `http.ca_cert_file` | `SABNZBD_HTTP_CA_CERT_FILE` | none | none |
| Accept invalid certificates | `http.danger_accept_invalid_certs` | `SABNZBD_HTTP_DANGER_ACCEPT_INVALID_CERTS` | none | `false` |
| Log level | `log.level` | `SABNZBD_LOG_LEVEL` | `-v`, `-q` | `error` |

Relative paths for `api_key_file`, `nzb_key_file` and `[http] ca_cert_file` resolve against the config file's directory when set in the file and against the working directory when set through environment variables.

Settings resolve from the flag, direct environment variable, `_FILE`
environment variable, local file, then built-in default. Use one kind of
credential per layer. The highest layer with a credential wins. The direct
and file environment forms count as one layer for choosing API versus NZB key.

Unknown names in the file are errors. The loader leaves the `[mcp]` table
alone and ignores unknown `SABNZBD_*` environment variables. Use
`local-config show` to see resolved settings and their sources without
contacting the instance. It shows the credential kind and source with the
value concealed.

```shell
sabnzbd local-config show --output json
```

## Logging

Logging defaults to `error`. Use `-v` for `warn`, `-vv` for startup details at
`info`, `-vvv` for request details at `debug`, or `-vvvv` for `trace`. Use `-q`
to turn logging off. These flags work before or after the command.

`RUST_LOG` takes precedence over the flags, followed by `SABNZBD_LOG_LEVEL`,
`[log] level` and the default. Use `RUST_LOG` to enable HTTP library logs.
Errors, hints and cut-short notices always print on stderr. Help and log
colour turn off with `NO_COLOR`, `TERM=dumb` or a non-terminal stream.

## Shell completions and man pages

Generate static completions for Bash, Elvish, Fish, Nushell, PowerShell or Zsh.
Place the script where your shell loads completions. For dynamic completion,
set `SABNZBD_COMPLETE` to the shell name when generating its registration
script. For example, load the generated Bash script from your startup configuration.

```shell
sabnzbd completions zsh > _sabnzbd
SABNZBD_COMPLETE=bash sabnzbd > sabnzbd.bash
sabnzbd man ./man
man -l ./man/sabnzbd.1
```

## Stability

An accepted command line keeps its meaning until the next breaking `0.y`
release. This covers group and command names, long and short flags, positional
argument order and count, required arguments, value spellings, `-` for stdin,
how `add` selects a URL or file, and defaults for omitted flags. A usage error
may become valid in any release.

JSON and CSV on stdout, exit codes, the dangerous command list, the
`--version` line, `SABNZBD_COMPLETE` and shared local config settings are
part of the contract. Table output, stderr text, help text, the contents of
completion scripts and man pages, and the HTTP `User-Agent` may change in
any release. When a breaking release renames something, the changelog names
both spellings. The old spelling becomes a usage error in that release.

## Releases and license

See [GitHub releases](https://github.com/seferino-fernandez/sabnzbd-rs/releases) for release notes and the [MIT license](https://github.com/seferino-fernandez/sabnzbd-rs/blob/main/LICENSE)
for license terms.

The companion crates are [`sabnzbd-core`](https://crates.io/crates/sabnzbd-core),
the async client library, and [`sabnzbd-mcp`](https://crates.io/crates/sabnzbd-mcp),
an MCP server.
