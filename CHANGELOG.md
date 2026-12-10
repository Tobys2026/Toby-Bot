# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

### Changed
- Renamed the app from "desktop-app" to **Toby Bot** (identifier `com.tobybot.app`).
- Data now lives in `~/.tobybot/`. On first start, an existing `~/.hermes/` folder is copied
  there and left untouched as a backup. The speech-to-text virtualenv is linked, not copied.
- Default output folder is now `~/Documents/Toby Bot Output` (existing settings keep their folder).

### Added
- MIT license, CI (format, clippy, tests, lint), a release workflow, Dependabot, CONTRIBUTING.
- ESLint and Prettier for the frontend; `rustfmt.toml` and a clippy lint against `unwrap()` in
  production code.
- Tests for the data-folder migration.

### Removed
- Two unused functions in `main.js` (`openSessionsModal`, `handleMyContextCommand`).
