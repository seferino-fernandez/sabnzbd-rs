# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.1](https://github.com/seferino-fernandez/sabnzbd-rs/compare/v0.2.0...v0.2.1) - 2026-12-25

### Other

- *(core)* confirm that a shutdown stops the instance
- *(core)* share the setup of the two file checks
- *(core)* prove which password a server test uses
- *(core)* slim the live suite to one check per call

## [0.2.0](https://github.com/seferino-fernandez/sabnzbd-rs/compare/v0.1.0...v0.2.0) - 2026-12-25

### Added

- [**breaking**] speed up listings and fit tables in a terminal ([#4](https://github.com/seferino-fernandez/sabnzbd-rs/pull/4))
- [**breaking**] return SABnzbd's replies unmodified ([#2](https://github.com/seferino-fernandez/sabnzbd-rs/pull/2))

### Fixed

- [**breaking**] read unusual SABnzbd replies and correct CLI and MCP behavior ([#5](https://github.com/seferino-fernandez/sabnzbd-rs/pull/5))
- [**breaking**] rename `DirectUnpack::unpacked_volumes` to `current_volume`, in the library and in JSON output ([#5](https://github.com/seferino-fernandez/sabnzbd-rs/pull/5))
