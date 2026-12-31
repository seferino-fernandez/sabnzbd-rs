# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.0](https://github.com/seferino-fernandez/sabnzbd-rs/compare/v0.3.1...v0.4.0) - 2026-12-31

### Added

- search indexers and list their categories
- test an indexer
- read, save and delete indexers in the instance configuration
- [**breaking**] remove the unused series field from history

### Other

- *(core)* [**breaking**] move HistoryScriptLog next to the history calls

## [0.3.1](https://github.com/seferino-fernandez/sabnzbd-rs/compare/v0.3.0...v0.3.1) - 2026-12-31

### Added

- read and set fetch_duplicates on RSS feeds
- read a history job's script log

### Other

- remove the shared test crate
- *(cli)* test commands with written-out forms and replies
- *(core)* test instance calls and shared errors without recorded replies
- *(core)* test servers and orphaned jobs as plain functions
- *(core)* test instance config as plain functions
- *(core)* test history replies and forms as plain functions
- *(core)* test queue replies and forms as plain functions
- *(mcp)* test tools with written-out forms and results

## [0.3.0](https://github.com/seferino-fernandez/sabnzbd-rs/compare/v0.2.1...v0.3.0) - 2026-12-31

### Added

- *(cli)* hint at the fix for a wrong base URL and a refused host name
- *(cli)* warn when set stores a different value than the one given
- *(core)* [**breaking**] read and set port as a number
- *(core)* read and set the settings SABnzbd 5.2 added

### Fixed

- *(core)* show SABnzbd's reason when it refuses access
- *(core)* open a new connection for every call
- *(core)* save and read empty sorter lists on SABnzbd 5.2
- *(core)* store a lone list entry with a space as given on SABnzbd 5.2

### Other

- say that SABnzbd 5.2 is supported
- say which SABnzbd version each note applies to
- remove the SABnzbd rig, live suite and capture set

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
