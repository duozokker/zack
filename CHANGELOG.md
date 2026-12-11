# Changelog

All notable changes to Zack are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the version numbers follow
[Semantic Versioning](https://semver.org/). The version lives in the root `package.json`.

## [Unreleased]

## [0.5.0] - 2026-12-08

### Added

- The first release includes tasks, wiki, time tracking, the REST API, the MCP server,
  the `zack` CLI, the web app and the desktop app.
- One product version, shown in the web app (settings and account menu), by `GET /api/health`,
  `zack --version`, `zack doctor` and the MCP server info.

### Changed

- The CLI, client package and desktop app share the product version. The API may change
  before 1.0.0.
