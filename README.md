# Toby Bot

A local-first AI assistant for the Linux desktop. You talk to it by typing or by voice; the
model, speech-to-text and text-to-speech all run on your machine. Heavy coding work can be
handed to Claude Code or Google Antigravity, and it learns your preferences by writing down
corrections as rules instead of repeating mistakes.

> Status: early (0.1.0). See [docs/DESIGN.md](docs/DESIGN.md#status-2026-12-07) for what is built and what is not.

## Features

- **Chat** with local models through [Ollama](https://ollama.com), with native tool calling.
- **Code view**: a Monaco editor with targeted AI edits, a terminal, and learning from how you
  accept, revert or rewrite its changes.
- **Documents and attachments**: reads PDFs, Office files, images (OCR) and audio/video;
  writes Word, PDF and slides.
- **Voice**: local faster-whisper input and Kokoro output. Nothing is sent to a cloud service.
- **Memory** you can read and edit as plain Markdown files.
- **Tasks, schedules and notifications** on the desktop and over Discord.
- **Approvals**: file writes, shell commands and dispatches ask first. See [Approvals](docs/DESIGN.md#approvals).

## Requirements

- Linux with a Wayland or X11 desktop (developed on Omarchy / Arch).
- [Ollama](https://ollama.com). The app starts `ollama serve` itself if nothing is listening on port 11434.
- A GPU is recommended. The default model is `gemma4:e4b`.
- Rust (stable), Node 22+, and the [Tauri system libraries](https://v2.tauri.app/start/prerequisites/) to build.

Optional tools (Arch package names):

| Tool | Package | Used for |
|---|---|---|
| LibreOffice | `libreoffice-fresh` | Word/ODT/RTF/PDF/slides output; reading .docx/.pptx |
| Poppler | `poppler` | PDF text (`pdftotext`), rendering scans for OCR |
| Tesseract | `tesseract`, `tesseract-data-eng` | OCR for scanned PDFs and images |
| FFmpeg | `ffmpeg` | Audio/video decoding, video frames |

## Run from source

```bash
cd desktop-app
npm install          # also copies the Monaco editor into src/vendor/monaco
npm run tauri dev
```

### Local speech-to-text

faster-whisper runs from a private virtualenv:

```bash
python3 -m venv ~/.tobybot/stt-venv
~/.tobybot/stt-venv/bin/pip install faster-whisper
# then: Settings > Tools > Download speech model
```

## Your data

Everything lives in `~/.tobybot/` (settings, memory, sessions, skills, logs). If you used an
earlier version, `~/.hermes/` is copied there on first start and left in place as a backup.
Settings hold the Discord token and are stored with mode 0600.

## Privacy

Mic audio, speech-to-text, the local model and text-to-speech stay on this machine. Data leaves
it only through dispatched tasks (Claude Code / Antigravity), the Discord bot or webhook if you
configure one, web tools if enabled, and model downloads. `scripts/run_monitored_exchange.sh`
checks a voice exchange for outbound traffic (needs `tcpdump`).

## Development

```bash
cd desktop-app && npm run check            # ESLint + Prettier
cd desktop-app/src-tauri
cargo fmt --check && cargo clippy --all-targets -- -D warnings
cargo test --lib                            # add: -- --ignored   for live-model / LibreOffice tests
```

See [CONTRIBUTING.md](CONTRIBUTING.md) and [CHANGELOG.md](CHANGELOG.md).

## Layout

| Path | What |
|---|---|
| `desktop-app/src` | Frontend (vanilla JS) |
| `desktop-app/src-tauri/src` | Rust backend: agent loop, tools, dispatch, voice, memory |
| `docs/` | Design document and reference material |
| `scripts/` | Helper scripts |

## License

[MIT](LICENSE)
