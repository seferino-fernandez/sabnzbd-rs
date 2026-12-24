# Security policy

## Supported versions

Only the latest release of each crate (`sabnzbd-core`, `sabnzbd-cli`,
`sabnzbd-mcp`) gets security fixes. Upgrade before reporting if you can.

## Reporting a vulnerability

Report it privately through GitHub:
[open a private security advisory](https://github.com/seferino-fernandez/sabnzbd-rs/security/advisories/new).
Please don't open a public issue, discussion or pull request for it.

Include:

- the affected crate and version, and the SABnzbd version if it matters;
- what an attacker can do, and the steps or input that show it;
- any fix you have in mind.

The advisory thread is where the fix is discussed and the disclosure is
coordinated. Reporters are credited in the published advisory unless they ask
not to be.

## In scope

Anything that could expose the configured API key or NZB key in logs or error
messages, let an MCP client run a destructive tool that read-only mode or
confirmation should have blocked, or send requests somewhere other than the
configured SABnzbd instance.

Command output and MCP tool results show what SABnzbd sends, by design. That
includes its API and NZB keys, notification tokens, indexer keys in URLs and
archive passwords on jobs.

Vulnerabilities in SABnzbd itself belong to the
[SABnzbd project](https://github.com/sabnzbd/sabnzbd).
