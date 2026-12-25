# Contributing

Bug reports, fixes and new operations are welcome. For anything larger than a
small fix, open an issue first so the approach can be agreed before you write
it.

## Setup

The toolchain is pinned in `rust-toolchain.toml`; `rustup` installs it on the
first build. Also install the minimum supported version with
`rustup toolchain install 1.100`. The build needs a C compiler, and the
`native-tls` checks need the OpenSSL headers on Linux. The checks also need:

- [`just`](https://github.com/casey/just) to run the recipes in `justfile`;
- [`cargo-nextest`](https://nexte.st), [`cargo-hack`](https://github.com/taiki-e/cargo-hack),
  [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny),
  [`cargo-shear`](https://github.com/Boshen/cargo-shear) and
  [`cargo-semver-checks`](https://github.com/obi1kenobi/cargo-semver-checks);
- [`typos`](https://github.com/crate-ci/typos), [`tombi`](https://tombi-toml.github.io/tombi/)
  and [`ast-grep`](https://ast-grep.github.io);
- a POSIX shell with `cut`, `sort` and `diff`;
- optionally [`prek`](https://github.com/j178/prek) (`prek install`) to run the
  fast checks from `.pre-commit-config.yaml` on every commit.

Run `just` to list the recipes.

## Before you open a pull request

Run `just verify` and make it pass. It runs the checks CI runs, except the
pull-request check for duplicated code: spelling, TOML and ast-grep rules,
formatting, Clippy with warnings denied, every test with default and all
features, the core tests without TLS and with native TLS only, rustdoc, the
minimum Rust version, `cargo deny`, `cargo shear` and the public API of
`sabnzbd-core`. `just fmt` fixes most formatting and Clippy findings.

The tests need no server: they replay the exchanges in [`captures/`](captures/README.md),
recorded from a throwaway SABnzbd container. Review changed snapshots with
`cargo insta review` and commit them with the change.

`just integration` runs the core library against a disposable SABnzbd in Docker.
CI does not run it. Run it when you change what a call sends or how a reply is
read, and when you move the rig to a new SABnzbd version. The
[rig instructions](rig/README.md) explain how to record a new exchange. Never
point the rig at a real instance.

## Adding an operation

1. Declare the call in `crates/sabnzbd-core/src/call.rs` with its API mode,
   whether it reads, writes or is dangerous, and which key it accepts.
2. Add the typed method to the matching handle in `sabnzbd-core`, with its input
   and reply models.
3. Add the command in `crates/sabnzbd-cli`, and the tool in
   `crates/sabnzbd-mcp/src/tools` if it concerns jobs rather than administering
   the instance.
4. Update the command or tool tables in the crate READMEs. Tests compare them
   with the code, and others fail while a call is missing from a front end.

## Commits and releases

Write commit messages and pull request titles as
[Conventional Commits](https://www.conventionalcommits.org) (`feat:`, `fix:`,
`docs:`, `chore:`): releases are cut by release-plz, which builds the
changelog from them. Mark a breaking change with `!` (`feat!:`):
`just semver-check` rejects one in `sabnzbd-core` when no commit since the last
release is marked. Maintainers merge the standing release PR; you
don't need to bump versions.

## Security

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md),
not in an issue.
