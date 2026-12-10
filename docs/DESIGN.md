# Local AI Assistant — DESIGN.md

## Mission

A local-first AI assistant, talked to via voice or a custom app, that keeps
raw voice/context private, dispatches heavy coding work out to Claude Code
and Google Antigravity, notifies over Discord/email, and gets better over
time by writing down corrections as rules instead of repeating mistakes.

## Status (2026-12-07)

The app is a self-contained Tauri app with its own agent loop (`agent.rs`) that
talks to Ollama directly with native tool calling. It does not use Hermes Agent,
which the original plan was built around. Naming: the product is Toby Bot, but
code, data paths (`~/.tobybot/`) and the README still say "Hermes". Renaming the
paths would orphan existing user data, so it needs a migration; deferred.

| Phase | State | Evidence / what is missing |
|---|---|---|
| 0 Foundation | Done, changed | Ollama chat via own agent loop, not Hermes |
| 1 Notifications | Partial | `discord.rs`, `cron.rs`, `notify.rs` exist; email not implemented |
| 2 Voice, local | Built, unverified | faster-whisper STT and Kokoro TTS are local. The traffic audit (`scripts/run_monitored_exchange.sh`, needs `tcpdump`) has not been run |
| 3 Dispatch to Claude Code | Built | `dispatch.rs`, stream-json parsing |
| 4 Dispatch to Antigravity | Built, unverified | `agy` path exists; rate limits and output normalisation not confirmed |
| 5 Preference learning | Built | `learning.rs` plus `feedback.rs` for coding rules |
| 6 Custom UI | Built | Tauri app with chat, Code view, memory, settings; reads and writes |
| 7 Dashboard | Not started | No dashboard view in `index.html` or `main.js`; the Agents tab shows dispatches only |
| 8 Project Intake Pipeline | Partial, unverified | "New project" view with the five stages and `/intake` command exist; not run end-to-end on a real project |

Tests: `cargo test --lib` passes (38 passed, 6 ignored needing live model or
LibreOffice).

## Hardware

- Ryzen 9 7950X, RTX 5070 (12GB VRAM, GDDR7), 64GB DDR5, Linux

## Architecture

| Piece | Choice | Notes |
|---|---|---|
| Orchestrator | Own agent loop (`agent.rs`) over Ollama | Native tool calling; approval policy in `tools.rs` |
| Local models | `gemma4:e4b` (default), `gemma4:26b` (reasoning), `phi4-mini` (light) | Picked in the app. `docs/reference/models.yaml` is reference only |
| UI | Tauri 2 + vanilla JS | Chat, Code view, tasks, memory, settings |
| Dispatch | `claude` or `agy`, headless (`dispatch.rs`) | Runs with `--dangerously-skip-permissions` in the chosen folder |
| Notifications | Desktop, Discord DM or webhook, speech (`notify.rs`), scheduled by `cron.rs` | Email not implemented |
| Voice | faster-whisper (STT), Kokoro (TTS), both local | Not edge-tts: it calls a Microsoft cloud endpoint |
| Preference learning | `learning.rs`, `feedback.rs` | Rules are injected into coding prompts and dispatched agents' AGENTS.md |

Model choice: Google models where possible, otherwise American or European;
never Chinese models, including fine-tunes of them (Hermes 4 14B is built on
Qwen3).

## Approvals

File writes, shell commands and dispatches ask first; read-only shell commands
can run without asking. "Always allow" applies to desktop turns only and is never
offered for shell commands, whole-file replacements or dispatches. Scheduled runs
cannot approve anything. Discord turns can approve one action at a time, and only
when "Allow approvals" is on.

## Starting Ollama

On launch the app runs `ollama serve` itself if nothing answers on port 11434
(`ollama.rs`) and stops it on quit. Models for that server live in
`~/.ollama/models`. An Ollama that is already running is used and left alone.

## Desktop abilities

`desktop.rs` gives chat turns six tools: `open`, `media`, `clipboard`, `windows`,
`desktop_settings` and `find_files`. They use programs Omarchy already ships
(`wpctl`, `busctl`, `wl-paste`, `hyprctl`, `omarchy-*`). Links, files, closing
windows, settings changes and clipboard reads ask first; the rest run without
asking only in desktop chats. They are not offered in incognito.

## Privacy boundary

Mic, speech-to-text, the local model and text-to-speech stay on this machine.
Data leaves it through dispatched tasks (sent to Claude Code / Antigravity), the
Discord bot or webhook when configured (replies and notifications), web tools
when enabled, and model downloads.

## Project Intake Pipeline

How a new project gets kicked off (the "New project" view and `/intake`):

1. **Brainstorm**: clarifying questions, informed by stored preference memory
2. **Market research**: web search for comparable tools, summarised into the design doc
3. **Scaffold**: AGENTS.md, DESIGN.md and an ordered prompt sequence
4. **Dispatch**: feed that sequence to Claude Code / Antigravity in order
5. **Verify**: run builds and tests before presenting the result as finished

Stack-agnostic: step 1 picks the language and framework per project.

## Next

1. Run each unverified phase above for real: chat, one dispatch to each agent,
   voice with the traffic audit, and intake on a small project idea.
2. Then decide on the dashboard and email.

## Files, documents and the Code view

- **Attachments** (`attachments.rs`): anything dropped, pasted or picked in chat (or sent on
  Discord) is stored under `~/.tobybot/attachments/<id>/` (RAM in incognito) and turned into text:
  audio/video are transcribed locally (faster-whisper, plus still frames for vision models),
  PDFs are read with poppler and OCR'd with Tesseract when scanned, office files and slides go
  through headless LibreOffice, spreadsheets through calamine, zips are listed and their text
  files extracted. Only the newest message's attachments are expanded into the prompt; older
  ones become a pointer the model can `read_file`.
- **Documents out** (`documents.rs`, `create_document` tool): Markdown -> HTML -> LibreOffice for
  docx/pdf/odt/rtf, Markdown slides -> flat ODP -> pptx/odp, native xlsx via rust_xlsxwriter.
  Files land in `~/Documents/Toby Bot Output` and never overwrite anything.
- **Edit engine** (`code.rs`): every change to an existing file is a set of targeted edits
  (exact text, whitespace-tolerant match, or line range), applied all-or-nothing, refused when
  ambiguous, outside the selection, deleting far more than it adds, or introducing syntax
  errors (tree-sitter plus the language's own checker). `write_file` will not replace a file
  that has content unless asked to replace it entirely, which always needs approval.
- **Code view** (`ide.rs`, `src/ide.js`): Monaco editor with an assistant that locates code
  with outline/read_symbol/find tools and proposes edits; the user accepts or rejects each
  change (with an optional reason) in a diff view. Small models that answer with a code block
  instead of a tool call still get reviewable, targeted edits (`edits_from_reply`).
- **Learning from coding feedback** (`feedback.rs`): accepted/rejected changes, reasons,
  later rewrites of Hermes's code, reverts and typed corrections are logged to
  `~/.tobybot/coding_feedback.jsonl`, distilled into per-language rules in
  `~/.tobybot/memories/CODING.md` (reasons immediately, reasonless patterns in batches), and
  injected into every coding prompt with the latest corrections as examples, plus AGENTS.md
  for dispatched agents. Rules are visible and editable under Memory > Coding.

## Open questions

- Email: read/triage, or send-only for notifications?
- How much scheduler autonomy before a task requires your approval?

## Instant commands

A few exact phrases typed or spoken in the desktop chat run without the model
(`instant.rs`): open an app, folder or `http` link; play, pause, skip, volume and
brightness; switch workspace; add or list tasks; reminders and timers. Matching is
strict, and anything else goes to the model. They need no approval because the user
typed the command. They are off in incognito chats and when tools are switched off.
Regenerate on an instant reply sends the same words to the model instead.

Typing `/` in the message box lists every slash command (`slash.js`), and `/help` prints
them. `/open`, `/volume`, `/remind`, `/timer` and the like run as instant commands.
