# sabnzbd-mcp

`sabnzbd-mcp` is an unofficial Model Context Protocol server for SABnzbd 5.1 and 5.2. It is independent of the SABnzbd project. A model can observe the instance and work with download jobs. Instance administration, including changing settings and restarting the instance, stays with the operator.

## Install

Install a prebuilt binary with Homebrew (macOS and Linux) or `cargo-binstall`:

```sh
brew install seferino-fernandez/tools/sabnzbd-mcp
cargo binstall sabnzbd-mcp
```

Building requires Rust 1.100 or later and a C compiler for aws-lc, which rustls uses.

```sh
cargo install --locked sabnzbd-mcp
```

From the workspace checkout, run:

```sh
cargo install --locked --path crates/sabnzbd-mcp
```

The companion crates are [`sabnzbd-core`](https://crates.io/crates/sabnzbd-core), the async client library, and [`sabnzbd-cli`](https://crates.io/crates/sabnzbd-cli), a terminal client.

## Host setup

Put the API key in a file and use its absolute path below. Keep the key itself out of host configuration, which may be committed. In Claude Code, run:

```sh
claude mcp add sabnzbd \
  -e SABNZBD_BASE_URL=http://localhost:8080 \
  -e SABNZBD_API_KEY_FILE=/run/secrets/sabnzbd-api-key \
  -- sabnzbd-mcp
```

For any host that launches a stdio server, use this entry:

```json
{
  "command": "sabnzbd-mcp",
  "env": {
    "SABNZBD_BASE_URL": "http://localhost:8080",
    "SABNZBD_API_KEY_FILE": "/run/secrets/sabnzbd-api-key"
  }
}
```

Use the executable's absolute path if the host cannot find it on PATH. Without a credential the server exits at startup. You can omit the environment entry if the server's local config supplies the credential and base URL.

## Local config

Copy the [sample config](https://github.com/seferino-fernandez/sabnzbd-rs/blob/main/config.toml.example) to `sabnzbd/config.toml` under your platform's config directory, typically `~/.config/sabnzbd/config.toml` on Linux. Select another file with `--config` or `SABNZBD_CONFIG`. An explicitly selected file must exist. The default file may be absent.

Precedence runs from flags to environment variables, environment `*_FILE` variables, local config, and defaults. Only the winning credential source is read. API and NZB keys share one precedence ladder. If the environment names both kinds of key, including through `*_FILE`, startup fails. If the file supplies the credential, it must name one kind in one form. The server requires a credential. Unknown file settings cause an error. Unknown `SABNZBD_*` variables are ignored.

| Setting | File | Environment | Flag | Default |
| --- | --- | --- | --- | --- |
| Base URL | `base_url` | `SABNZBD_BASE_URL` | `--base-url` | `http://localhost:8080` |
| API key | `api_key`, `api_key_file` | `SABNZBD_API_KEY`, `SABNZBD_API_KEY_FILE` | `--api-key` | none |
| NZB key | `nzb_key`, `nzb_key_file` | `SABNZBD_NZB_KEY`, `SABNZBD_NZB_KEY_FILE` | `--nzb-key` | none |
| Request timeout (minimum 1 second) | `http.request_timeout_secs` | `SABNZBD_HTTP_REQUEST_TIMEOUT_SECS` | none | `30` |
| Connect timeout (minimum 1 second) | `http.connect_timeout_secs` | `SABNZBD_HTTP_CONNECT_TIMEOUT_SECS` | none | `10` |
| Trusted certificate | `http.ca_cert_file` | `SABNZBD_HTTP_CA_CERT_FILE` | none | none |
| Accept invalid certificates | `http.danger_accept_invalid_certs` | `SABNZBD_HTTP_DANGER_ACCEPT_INVALID_CERTS` | none | `false` |
| Log level | `log.level` | `SABNZBD_LOG_LEVEL` | `-v`, `-q` | `info` |
| Read-only mode | `mcp.read_only` | `SABNZBD_MCP_READ_ONLY` | `--read-only` | `false` |
| Confirmation | `mcp.confirm_destructive` | `SABNZBD_MCP_CONFIRM_DESTRUCTIVE` | none | `auto` |
| Response budget (bytes) | `mcp.max_response_bytes` | `SABNZBD_MCP_MAX_RESPONSE_BYTES` | none | `65536` |

Relative paths for `api_key_file`, `nzb_key_file` and `[http] ca_cert_file` resolve against the config file's directory when set in the file and against the working directory when set through environment variables.

## Safety

- Dangerous tools validate arguments before asking for confirmation. `mcp.confirm_destructive` supports `auto` (default: ask via form elicitation whenever the client supports it, and run directly otherwise), `require` (always require form elicitation, refusing with `confirmation_required:` if unavailable), and `off` (never ask). When confirmation is asked, the server refuses the call if the user declines or cancels, or five minutes elapse. A confirmation applies to the original arguments and can run the tool once.
- Read-only mode registers only read tools. The `--read-only` flag enables it and cannot turn it off. An NZB key registers the three add tools plus version and credential checks. With both restrictions active, only version and credential checks are registered.
- The read response budget defaults to 65,536 bytes of UTF-8 text. An oversized read returns a tool error with its size, budget and narrowing guidance. Startup requires enough room for the longest diagnostic (219 bytes on 64-bit targets, 199 on 32-bit targets).
- Writes report their outcome regardless of reply size. Each list of job or file IDs includes the first 100 IDs in order and a separate count of the full list.
- Tool results hold what SABnzbd sent, in clear text. `sabnzbd_get_instance_config` returns the instance's API key, NZB key and notification tokens, and history, RSS and indexer search links can hold indexer keys. A warning about an indexer that cannot be reached can hold its key too. SABnzbd itself withholds only passwords, such as those of its news servers and email account, and the keys in its `indexers` section. A model that can also run commands or send requests can use the API key to bypass read-only mode and confirmation, so connect only a client you trust with full access to the instance.
- The server never writes tool arguments, tool results or its own key to its log, and errors never show its key.
- These safeguards do not provide access control.

## Tools

The credential and read-only setting determine which of these 54 tools are registered at startup.

| Tool | Description | Read | Dangerous |
| --- | --- | --- | --- |
| `sabnzbd_abort_post_processing` | Abort post-processing for one history job | No | No |
| `sabnzbd_add_nzb_instance_path` | Add an NZB from a path on the SABnzbd instance's machine | No | No |
| `sabnzbd_add_nzb_upload` | Upload an NZB from a path on the MCP server's machine | No | No |
| `sabnzbd_add_nzb_url` | Add an NZB URL for the instance to fetch | No | No |
| `sabnzbd_archive_all_history_jobs` | Archive history jobs in bulk with optional filters | No | Yes |
| `sabnzbd_archive_history_jobs` | Archive selected history jobs | No | Yes |
| `sabnzbd_check_credential` | Check the kind of credential the instance reports | Yes | No |
| `sabnzbd_clear_speed_limit` | Remove the download speed limit | No | No |
| `sabnzbd_delete_all_history_jobs` | Permanently delete history jobs in bulk with optional filters | No | Yes |
| `sabnzbd_delete_all_orphaned_jobs` | Permanently delete all orphaned job folders and their files | No | Yes |
| `sabnzbd_delete_all_queue_jobs` | Delete queue jobs and their downloaded files, optionally filtered by name | No | Yes |
| `sabnzbd_delete_history_jobs` | Permanently delete selected history jobs | No | Yes |
| `sabnzbd_delete_job_files` | Delete selected job files so the instance skips them | No | Yes |
| `sabnzbd_delete_orphaned_job` | Permanently delete one orphaned job folder and its files | No | Yes |
| `sabnzbd_delete_queue_jobs` | Delete selected queue jobs and optionally their downloaded files | No | Yes |
| `sabnzbd_get_instance_config` | Get all instance settings, one section, or one named entry | Yes | No |
| `sabnzbd_get_instance_status` | Get the instance status and optionally its dashboard | Yes | No |
| `sabnzbd_get_script_log` | Get a page of what one history job's script printed (SABnzbd 5.2 or later) | Yes | No |
| `sabnzbd_get_server_statistics` | Get instance and server transfer totals with optional per-day figures | Yes | No |
| `sabnzbd_get_version` | Get the instance version | Yes | No |
| `sabnzbd_list_categories` | List category names | Yes | No |
| `sabnzbd_list_history` | List history or archive jobs with optional filters, paging, and stage logs | Yes | No |
| `sabnzbd_list_indexer_categories` | List the categories an indexer search can be limited to (SABnzbd 5.2 or later) | Yes | No |
| `sabnzbd_list_job_files` | List a page of files for one queue job | Yes | No |
| `sabnzbd_list_queue` | List queue jobs with optional filters and paging | Yes | No |
| `sabnzbd_list_scripts` | List post-processing script names | Yes | No |
| `sabnzbd_list_warnings` | List recorded instance warnings and errors | Yes | No |
| `sabnzbd_mark_history_jobs_completed` | Mark selected history jobs completed and remove their temporary folders | No | Yes |
| `sabnzbd_move_job` | Move one queue job to a zero-based position | No | No |
| `sabnzbd_move_job_files` | Move selected job files within one queue job | No | No |
| `sabnzbd_pause_jobs` | Pause selected queue jobs | No | No |
| `sabnzbd_pause_post_processing` | Pause post-processing | No | No |
| `sabnzbd_pause_queue` | Pause the whole queue | No | No |
| `sabnzbd_pause_queue_for` | Pause the queue for a number of minutes | No | No |
| `sabnzbd_read_rss_feeds` | Fetch configured RSS feeds now | No | No |
| `sabnzbd_rename_job` | Rename one queue job and optionally set its archive password | No | No |
| `sabnzbd_resume_jobs` | Resume selected queue jobs | No | No |
| `sabnzbd_resume_post_processing` | Resume post-processing | No | No |
| `sabnzbd_resume_queue` | Resume the whole queue | No | No |
| `sabnzbd_retry_all_history_jobs` | Retry history jobs in bulk and report new IDs and the failure count | No | No |
| `sabnzbd_retry_all_orphaned_jobs` | Retry all orphaned jobs | No | No |
| `sabnzbd_retry_history_job` | Retry one history job with an optional password and replacement NZB | No | No |
| `sabnzbd_retry_orphaned_job` | Retry one orphaned job by folder name | No | No |
| `sabnzbd_scan_watched_folder` | Scan the watched folder for NZBs now | No | No |
| `sabnzbd_search_indexers` | Search the enabled indexers and get a page of results (SABnzbd 5.2 or later) | Yes | No |
| `sabnzbd_set_job_category` | Set one queue job's category | No | No |
| `sabnzbd_set_job_post_processing_level` | Set one queue job's post-processing level | No | No |
| `sabnzbd_set_job_priority` | Set one queue job's scheduling priority | No | No |
| `sabnzbd_set_job_script` | Set or remove one queue job's script | No | No |
| `sabnzbd_set_speed_limit` | Set an absolute download speed limit | No | No |
| `sabnzbd_set_speed_limit_percent` | Set a download speed limit as a percentage of the configured bandwidth maximum | No | No |
| `sabnzbd_sort_queue` | Sort the queue by a selected key | No | No |
| `sabnzbd_stop_job` | Send one queue job to post-processing with what it has downloaded | No | No |
| `sabnzbd_unblock_server` | Unblock a server by its configuration name | No | No |

## Protocol

The server uses stdio only. It promises MCP revisions 2026-07-28, 2025-11-25 and 2025-06-18. Revisions 2024-11-05 and 2025-03-26 are unpromised. With `confirm_destructive = "require"`, the server refuses dangerous tools on those two revisions.

## Logging, shell completions and man pages

Logs go to stderr. Stdout carries MCP messages when the server is running. Logging defaults to `info` and shows startup and tool calls. Use `-v` for debug (including core's request line), `-vv` for trace, `-q` for warning, `-qq` for error, and `-qqq` for off. Precedence is `RUST_LOG`, verbosity flags, `SABNZBD_LOG_LEVEL`, `log.level`, then the default. An invalid configured level emits a warning and falls back to `info`. The MCP library's own debug and trace events hold whole messages, so no setting shows them.

Static completions are available for Bash, Elvish, Fish, Nushell, PowerShell and Zsh. Dynamic completions use `SABNZBD_MCP_COMPLETE` and are available for the same shells except Nushell.

```sh
sabnzbd-mcp completions zsh > _sabnzbd-mcp
source <(SABNZBD_MCP_COMPLETE=zsh sabnzbd-mcp)
```

Generate man pages for the server and its subcommands:

```sh
sabnzbd-mcp man ./man
man -l ./man/sabnzbd-mcp.1
```

## Stability

A tool call a release accepts stays accepted and keeps its meaning until the next `0.y` release. This covers tool and argument names, required arguments, accepted values, and the behavior when an argument is omitted. Adding a tool, an optional argument or an accepted value is compatible. Core governs its models. An acknowledged call returns `{}`. The MCP server governs the counts and capped ID lists on writes. Renaming a key is breaking. New keys are compatible.

Changing whether an existing tool requires confirmation or dropping a promised protocol revision is breaking. An unpromised revision may stop working in any release with a changelog entry. The command line is stable, including `--config`, `--base-url`, `--api-key`, `--nzb-key`, `--read-only`, `-v`, `-q`, `completions` and `man`. The server promises the names, value syntax and defaults of its `[mcp]` settings, their environment variables and `SABNZBD_MCP_COMPLETE`, plus the shared local config settings. The `--version` line and tool error prefixes `confirmation_required:`, `confirmation_declined:` and `response_too_large:` are stable.

The unpromised parts are tool titles and descriptions, server instructions, confirmation messages, the rest of an error's text, `idempotentHint`, `openWorldHint`, stderr output, help text, generated completion scripts and man pages, and the User-Agent. A breaking rename takes effect in the release that makes it. The changelog records both spellings.

## Releases and license

See [GitHub releases](https://github.com/seferino-fernandez/sabnzbd-rs/releases) and the [MIT license](https://github.com/seferino-fernandez/sabnzbd-rs/blob/main/LICENSE).
