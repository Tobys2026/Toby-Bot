# Hermes desktop app

Tauri 2 + vanilla JS. See `../DESIGN.md` for the architecture.

## Setup

```bash
npm install                 # also copies the Monaco editor into src/vendor/monaco (scripts/vendor-monaco.mjs)
npm run tauri dev
```

System tools used for files and documents (Arch package names):

| Tool | Package | Used for |
|---|---|---|
| LibreOffice | `libreoffice-fresh` | Word/ODT/RTF/PDF/slides output; reading .docx/.pptx |
| Poppler | `poppler` | PDF text (`pdftotext`), rendering scans for OCR |
| Tesseract | `tesseract`, `tesseract-data-eng` | OCR for scanned PDFs and images |
| FFmpeg | `ffmpeg` | Audio/video decoding, video frames |

Local speech-to-text (voice input, audio and video attachments) runs faster-whisper from a
private virtualenv; nothing leaves the machine after the one-time model download:

```bash
python3 -m venv ~/.hermes/stt-venv
~/.hermes/stt-venv/bin/pip install faster-whisper
# then download the model once: Settings > Tools > Download speech model
```

## Tests

```bash
cd src-tauri
cargo test --lib                                   # unit tests
cargo test --lib -- --ignored --nocapture          # also: real LibreOffice/OCR/whisper and live-model tests
HERMES_TEST_MODEL=gemma4:e4b cargo test --lib live -- --ignored --nocapture   # Code view against a model
```
