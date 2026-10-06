# Local AI Assistant — DESIGN.md

## Mission

A local-first AI assistant, talked to via voice or a custom app, that keeps
raw voice/context private, dispatches heavy coding work out to Claude Code
and Google Antigravity, notifies over Discord/email, and gets better over
time by writing down corrections as rules instead of repeating mistakes.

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

## Key decisions already made

- TUI gateway JSON-RPC over ACP for the custom UI
- Hermes 4 14B as the always-on model; 70B tasks get delegated out, not
  run locally
- edge-tts explicitly rejected for TTS despite looking like a local option

## Open questions

- Email: read/triage, or send-only for notifications?
- How much scheduler autonomy before a task requires your approval?
- Is 14B a permanent ceiling, or reassessed if the GPU changes?
