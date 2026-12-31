# sabnzbd-core

An unofficial async Rust client for SABnzbd 5.1 and 5.2, independent of the SABnzbd project.
Use it to read the queue and history, manage jobs and configure an instance.

## Get started

Run `cargo add sabnzbd-core`. Calls need a Tokio runtime.
This example lists each job in queue order. Supply your instance's base URL and API key.

```no_run
use sabnzbd_core::{Credential, Error, QueueQuery, SabnzbdClient};

async fn list_queue(base_url: &str, api_key: String) -> Result<(), Error> {
    let client = SabnzbdClient::builder(base_url, Credential::api_key(api_key)).build()?;
    for job in client.queue().list(&QueueQuery::new()).await?.jobs {
        println!("{}: {}", job.id.as_str(), job.name);
    }
    Ok(())
}
```

## Features

| Feature | Default | Adds |
| --- | --- | --- |
| `rustls` | yes | HTTPS with rustls. Takes precedence when both TLS features are enabled. |
| `native-tls` | no | HTTPS with the system TLS library when rustls is disabled. |
| `config` | no | Load local settings and credentials from flags, environment and TOML. |
| `schema` | no | JSON Schema for public models and caller inputs. |
| `clap` | no | Command-line value parsing for enums accepted by calls. |

## Compatibility

The minimum supported Rust version (MSRV) is 1.100, announced in the changelog when raised.

Before 1.0, a breaking change increments the minor version. Compatibility covers
the public Rust API (including features and which handle owns each call), model JSON
(keys and units), each call's read, danger and NZB-key permissions, and the file
names, environment variables, value syntax, default location and precedence of shared local settings.

## Reference

Read the full API reference on [docs.rs](https://docs.rs/sabnzbd-core).
See [GitHub releases](https://github.com/seferino-fernandez/sabnzbd-rs/releases) for release notes and the [MIT license](https://github.com/seferino-fernandez/sabnzbd-rs/blob/main/LICENSE).

The companion crates are [`sabnzbd-cli`](https://crates.io/crates/sabnzbd-cli), a terminal client,
and [`sabnzbd-mcp`](https://crates.io/crates/sabnzbd-mcp), an MCP server.
