# Contributing

## Setup

See the [README](README.md). You need Rust (stable), Node 22+ and the Tauri system libraries.

## Before you push

```bash
cd desktop-app
npm run check                      # ESLint + Prettier
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --lib
```

CI runs the same checks. `npm run format` and `cargo fmt` fix formatting.

## Conventions

- No `unwrap()` in production Rust code (clippy warns). Return errors the UI can show. Tests may use it.
- User data goes under `settings::data_dir()` (`~/.tobybot/`), never a hard-coded path.
- Anything that touches the network, runs a command or writes outside the data folder must go
  through the permission checks in `tools.rs`.
- Add a test with each fix. Tests that need a live model or LibreOffice are marked `#[ignore]`.
- Update `CHANGELOG.md` under *Unreleased*.
