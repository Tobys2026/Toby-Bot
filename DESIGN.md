# Local AI Assistant — DESIGN.md

## Mission

A local-first AI assistant, talked to via voice or a custom app, that keeps
raw voice/context private, dispatches heavy coding work out to Claude Code
and Google Antigravity, notifies over Discord/email, and gets better over
time by writing down corrections as rules instead of repeating mistakes.

## Status (2026-12-06)

The build diverged from the original plan: the app is a self-contained Tauri
app with its own agent loop (`agent.rs`) that talks to Ollama directly with
native tool calling. It does **not** use Hermes Agent or its TUI gateway, so
the "Orchestrator", "Custom UI" and "Notifications" rows in the table below
describe the original plan, not what exists. Naming: the product is Toby Bot,
but code, data paths (`~/.hermes/`) and the README still say "Hermes". Renaming
the paths would orphan existing user data, so it needs a migration; deferred.

Local models (`models.yaml`): `gemma4:e4b` (fast), `gemma4:26b` (reasoning),
`phi4-mini` (light). Hermes 4 14B is no longer the always-on model.

| Phase | State | Evidence / what is missing |
|---|---|---|
| 0 Foundation | Done, changed | Ollama chat via own agent loop, not Hermes |
| 1 Notifications | Partial | `discord.rs`, `cron.rs`, `notify.rs` exist; email not implemented |
| 2 Voice, local | Built, unverified | faster-whisper STT and Kokoro TTS are local. The `nethogs` traffic audit (`run_monitored_exchange.sh`) has no recorded result, and the script has stale paths |
| 3 Dispatch to Claude Code | Built | `dispatch.rs`, stream-json parsing |
| 4 Dispatch to Antigravity | Built, unverified | `agy` path exists; rate limits and output normalisation not confirmed |
| 5 Preference learning | Built | `learning.rs` plus `feedback.rs` for coding rules |
| 6 Custom UI | Built | Tauri app with chat, Code view, memory, settings; reads and writes |
| 7 Dashboard | Not started | No dashboard view in `index.html` or `main.js`; the Agents tab shows dispatches only |
| 8 Project Intake Pipeline | Partial, unverified | "New project" view with the five stages and `/intake` command exist; not run end-to-end on a real project |

Tests: `cargo test --lib` passes (37 passed, 6 ignored needing live model or
LibreOffice).

## Hardware

- Ryzen 9 7950X, RTX 5070 (12GB VRAM, GDDR7), 64GB DDR5, Linux

## Architecture

| Piece | Choice | Why |
|---|---|---|
| Orchestrator | [Hermes Agent](https://github.com/NousResearch/hermes-agent) (Nous Research, MIT) | Already ships persistent memory, skills, cron+delivery, subagents — build config, not infra |
| Local model | Hermes 4 14B via Ollama | Fits 12GB VRAM (~9GB at Q4_K_M) with headroom. 70B doesn't fit at usable speed — escalate heavy reasoning to Claude Code/Antigravity instead of forcing it locally |
| Custom UI | Built against Hermes's **TUI gateway JSON-RPC** protocol | Not ACP (that's for IDE plugins like VS Code/Zed) and not the HTTP API — the TUI gateway is what Hermes built specifically for custom hosts needing sessions, approvals, streaming |
| Dispatch → Claude Code | `claude -p "<task>" --output-format json`, headless, scripted | Documented, stable feature for exactly this |
| Dispatch → Antigravity | `agy` CLI / SDK, same pattern | Check account tier's rate limits before relying on it for unattended/background work |
| Notifications | Hermes's native cron scheduler, Discord + email as delivery targets | Built-in — zero custom code needed |
| Voice STT | faster-whisper, local | Must be explicitly selected — Hermes defaults toward cloud (Groq/OpenAI) |
| Voice TTS | Kokoro or NeuTTS, local | **Not** edge-tts — despite the name, it calls a Microsoft cloud endpoint |
| Preference learning | Extends existing graphify + AGENTS.md convention | One rules file per project; auto-injected into a project's AGENTS.md before dispatch |
| Dashboard | Reads the dispatch log + rules file | A tab in the custom UI, not a separate build |
| Model hot-swap | `hermes model` mid-session | Memory lives in Hermes's own persistent store (FTS5-indexed), independent of whichever model is currently backing it — swapping models doesn't lose context |
| UI aesthetic | Futuristic/professional, Jarvis-style | Real-time audio-reactive meter (Web Audio API `AnalyserNode` → canvas/WebGL) driven by TTS output while speaking, mic input while listening |

## Privacy boundary

Mic → STT → local LLM → TTS never leaves localhost. The only things that
ever leave the box are explicit dispatch payloads (task text sent to
Claude Code / Antigravity) — never raw voice, never full conversation
context.

## Known risk

Long Hermes sessions (reported around the 700K-token mark) can cause memory/
context bugs, including the agent hallucinating about its own execution
environment, plus general token waste. Mitigate by pushing heavy work
through `delegate_task` subagents (isolated context per task) rather than
one indefinitely long primary session, and treat periodic session resets
as normal — memory persistence means nothing is lost when you do.

## Project Intake Pipeline

How a new project actually gets kicked off — a chained skill using
`delegate_task` for each stage, so each one gets a clean context:

1. **Brainstorm** — clarifying questions, informed by Hermes's own stored
   profile/preference memory
2. **Market research** — web search for comparable existing tools,
   summarized into the design doc
3. **Scaffold** — generates AGENTS.md + DESIGN.md + an ordered prompt
   sequence for the coding agent
4. **Dispatch** — feeds that sequence to Claude Code / Antigravity in order
5. **Verify** — runs builds/tests before presenting the result as finished

Stack-agnostic by design: step 1 picks the language/framework per project
rather than defaulting to a previous project's stack.

## Phased build plan

Each phase must be verified working before the next starts.

0. **Foundation** — install Hermes, point at local Ollama (`hermes model`).
   Check: hold a normal conversation in `hermes`.
1. **Notifications** — `hermes gateway setup` for Discord + email, test
   one cron job delivering to both. Check: messages actually arrive.
2. **Voice, verified local** — install voice extras, explicitly configure
   local STT/TTS (not the cloud defaults). Check: monitor network traffic
   during a voice exchange (`nethogs`) — confirm nothing leaves the box.
3. **Dispatch → Claude Code** — Hermes skill wrapping `claude -p`. Check:
   trigger a trivial task from a text chat message first, isolate the
   variable before adding voice/Discord.
4. **Dispatch → Antigravity** — same pattern via `agy`. Check: confirm
   rate limits for your tier first; normalize its output shape against
   Claude Code's before the dashboard needs to compare them.
5. **Preference learning** — skill that catches "never do X" / "always do
   Y" and writes it to a rules file; auto-inject into AGENTS.md on
   dispatch. Start manual (you say "remember this") before automating.
6. **Custom UI** — build last, against the TUI gateway JSON-RPC. Read-only
   first (chat stream, dispatch log, cron status), then write (send
   messages, approve/deny tool calls, trigger jobs).
7. **Dashboard** — a tab in the Phase 6 app over Phase 3–5's existing data.
8. **Project Intake Pipeline** — the brainstorm→research→scaffold→dispatch→
   verify chain (see above). Depends on Phases 3–5 already working, since
   it's orchestration on top of dispatch + rules, not new infrastructure.
   Check: run it on a small, real project idea end-to-end before trusting
   it on anything you actually care about.

## Files, documents and the Code view

- **Attachments** (`attachments.rs`): anything dropped, pasted or picked in chat (or sent on
  Discord) is stored under `~/.hermes/attachments/<id>/` (RAM in incognito) and turned into text:
  audio/video are transcribed locally (faster-whisper, plus still frames for vision models),
  PDFs are read with poppler and OCR'd with Tesseract when scanned, office files and slides go
  through headless LibreOffice, spreadsheets through calamine, zips are listed and their text
  files extracted. Only the newest message's attachments are expanded into the prompt; older
  ones become a pointer the model can `read_file`.
- **Documents out** (`documents.rs`, `create_document` tool): Markdown -> HTML -> LibreOffice for
  docx/pdf/odt/rtf, Markdown slides -> flat ODP -> pptx/odp, native xlsx via rust_xlsxwriter.
  Files land in `~/Documents/Hermes Output` and never overwrite anything.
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
  `~/.hermes/coding_feedback.jsonl`, distilled into per-language rules in
  `~/.hermes/memories/CODING.md` (reasons immediately, reasonless patterns in batches), and
  injected into every coding prompt with the latest corrections as examples, plus AGENTS.md
  for dispatched agents. Rules are visible and editable under Memory > Coding.

## Key decisions already made

- TUI gateway JSON-RPC over ACP for the custom UI
- Hermes 4 14B as the always-on model; 70B tasks get delegated out, not
  run locally
- edge-tts explicitly rejected for TTS despite looking like a local option

## Open questions

- Email: read/triage, or send-only for notifications?
- How much scheduler autonomy before a task requires your approval?
- Is 14B a permanent ceiling, or reassessed if the GPU changes?
