//! The agent loop: Ollama chat with native tool calling, shared by the desktop chat,
//! the Discord bot, schedules and quick capture.

use crate::session::ChatMessage;
use crate::tools::{self, Policy, ToolCtx, Toolset};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use tauri::{AppHandle, Emitter, Manager};

const MAX_ROUNDS: usize = 12;
const APPROVAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// How long Ollama may stay silent (loading a model, thinking) before the turn gives up.
const STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
/// Upper bound for an unattended run (schedules, quick capture).
const BACKGROUND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// Keep-alive used by every request for chat models, so no request shortens another's.
pub const KEEP_ALIVE: &str = "30m";

/// Resolves when `true` is sent. A dropped sender means "can no longer be stopped", not "stop".
pub async fn aborted(mut rx: tokio::sync::watch::Receiver<bool>) {
    if rx.wait_for(|stop| *stop).await.is_err() {
        std::future::pending::<()>().await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Desktop,
    Discord,
    Background,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ToolTrace {
    pub id: String,
    pub name: String,
    pub label: String,
    /// "running" | "awaiting" | "ok" | "error" | "denied"
    pub status: String,
    #[serde(default)]
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApprovalRequest {
    pub id: String,
    pub tool: String,
    pub title: String,
    pub detail: String,
    pub warning: Option<String>,
    pub can_always: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Approve,
    Always,
    Deny,
}

/// Receives progress from a running turn.
pub trait Observer: Send + Sync {
    fn text(&self, _chunk: &str) {}
    fn thinking(&self, _chunk: &str) {}
    fn tool(&self, _trace: &ToolTrace) {}
    fn approval(&self, _req: &ApprovalRequest) {}
}

pub struct NoopObserver;
impl Observer for NoopObserver {}

/// Streams a desktop turn to the webview.
pub struct DesktopObserver {
    pub app: AppHandle,
    pub turn_id: String,
}

impl Observer for DesktopObserver {
    fn text(&self, chunk: &str) {
        let _ = self.app.emit("ai-chunk", json!({ "turn": self.turn_id, "text": chunk }));
    }
    fn thinking(&self, chunk: &str) {
        let _ = self.app.emit("ai-thinking", json!({ "turn": self.turn_id, "len": chunk.len() }));
    }
    fn tool(&self, trace: &ToolTrace) {
        let _ = self.app.emit("agent-tool", json!({ "turn": self.turn_id, "trace": trace }));
    }
    fn approval(&self, req: &ApprovalRequest) {
        let _ = self.app.emit("agent-approval", json!({ "turn": self.turn_id, "request": req }));
        // An in-app card is invisible while the window is hidden or in the background.
        let watching = self
            .app
            .get_webview_window("main")
            .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false));
        if !watching {
            crate::cron::send_desktop_notification("Hermes needs approval", &req.title);
        }
    }
}

static PENDING: LazyLock<Mutex<HashMap<String, tokio::sync::oneshot::Sender<Decision>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Answers a pending approval. Returns false if it already expired or was answered.
pub fn resolve_approval(id: &str, decision: Decision) -> bool {
    PENDING
        .lock()
        .ok()
        .and_then(|mut m| m.remove(id))
        .map(|tx| tx.send(decision).is_ok())
        .unwrap_or(false)
}

pub struct TurnOptions {
    pub model: String,
    pub incognito: bool,
    pub surface: Surface,
    pub toolset: Toolset,
    pub tools_enabled: bool,
    /// Base64 images attached to the last user message.
    pub images: Vec<String>,
    pub abort: tokio::sync::watch::Receiver<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TurnResult {
    pub reply: String,
    pub tools: Vec<ToolTrace>,
    pub aborted: bool,
}

/// Ollama's `think` value for a model: thinking off for the fast model, on for the
/// reasoning model, untouched for models that only support one mode.
pub fn think_param(model: &str, want: bool) -> Option<bool> {
    let m = model.to_lowercase();
    if m.contains("gemma4") || m.contains("qwen3") || m.contains("deepseek-r1") || m.contains("gpt-oss") {
        Some(want)
    } else {
        None
    }
}

fn sampling(model: &str) -> (f64, Option<bool>) {
    if model.contains("gemma4:e4b") {
        (0.2, think_param(model, false))
    } else if model.contains("gemma4:26b") {
        (0.7, think_param(model, true))
    } else {
        (0.3, think_param(model, false))
    }
}

static CAPABILITIES: LazyLock<Mutex<HashMap<String, Vec<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub async fn model_capabilities(model: &str) -> Vec<String> {
    if let Some(c) = CAPABILITIES.lock().ok().and_then(|m| m.get(model).cloned()) {
        return c;
    }
    let caps: Vec<String> = async {
        let v: Value = crate::http()
            .post("http://localhost:11434/api/show")
            .json(&json!({ "model": model }))
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        Some(v.get("capabilities")?.as_array()?.iter().filter_map(|c| c.as_str().map(String::from)).collect())
    }
    .await
    .unwrap_or_default();
    if !caps.is_empty() {
        if let Ok(mut m) = CAPABILITIES.lock() {
            m.insert(model.to_string(), caps.clone());
        }
    }
    caps
}

pub fn base_persona() -> String {
    let home = crate::settings::home_dir();
    match std::fs::read_to_string(home.join(".hermes/SOUL.md")) {
        Ok(c) if !c.trim().is_empty() => c.trim().to_string(),
        _ => "You are Hermes, the user's personal assistant and technical advisor. Be direct, concise and correct. Never use emojis.".to_string(),
    }
}

/// Drops `## …` sections whose heading mentions memory (used in incognito, where the
/// persona's "confirm it's saved permanently" instructions would be false).
fn without_memory_sections(persona: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in persona.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            skipping = heading.to_lowercase().contains("memory");
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim_end().to_string()
}

fn system_prompt(opts: &TurnOptions, has_tools: bool) -> String {
    let mut p = if opts.incognito { without_memory_sections(&base_persona()) } else { base_persona() };
    // Date only: the system prompt heads the context, so anything that changes every minute
    // would invalidate Ollama's prompt cache for the whole conversation. The time of day is
    // attached to the latest message instead (see `to_ollama_messages`).
    let now = chrono::Local::now();
    p.push_str(&format!(
        "\n\n# Context\nToday: {} (timezone {}). Each user message ends with the time it was sent. Machine: Linux (CachyOS, KDE Plasma), Ryzen 9 7950X, RTX 5070 12 GB, 64 GB RAM. Home: {}.",
        now.format("%A %Y-%m-%d"),
        now.format("%Z"),
        crate::settings::home_dir().display()
    ));

    match opts.surface {
        Surface::Discord => p.push_str(
            "\nThe user is messaging you on Discord, probably from their phone. Keep replies short (a few sentences), \
             skip big tables, and only use code blocks when they asked for code.",
        ),
        Surface::Background => p.push_str(
            "\nThis is an unattended scheduled run: nobody can answer questions or approve actions. \
             Use read-only tools, then reply with the final message to deliver. Be brief and lead with what matters.",
        ),
        Surface::Desktop => {}
    }

    let discord = crate::discord::describe();
    p.push_str("\n\n# Connections\n");
    p.push_str(&discord);
    if crate::discord::is_connected() && crate::discord::is_configured() {
        p.push_str(
            " Through it the user can chat with you from their phone (text, voice messages and images), \
             and you can reach them there with notify_user (via=discord). Reminders and scheduled results are also sent there. \
             Discord and desktop chats are separate conversations, but you share the same memory and tools.",
        );
    }

    if opts.incognito {
        p.push_str(
            "\n\n# Incognito\nThis chat is private and kept in RAM only. Do not mention this unless asked. \
             Nothing can be saved, so memory, tasks, schedules, files and shell tools are unavailable; give the user commands to run themselves instead. \
             If asked to remember something or add a task, say you'll keep it in mind for this chat only, because incognito saves nothing.",
        );
    } else {
        p.push_str(
            "\n\n# Memory\nYou remember the user across conversations through the profile and rules below. \
             Never claim you cannot remember. Do not explain how memory works unless asked.",
        );
        let user = crate::learning::read_user_profile();
        let memory = crate::learning::read_agent_memory();
        if !user.trim().is_empty() {
            p.push_str("\n\n## About the user\n");
            p.push_str(user.trim());
        }
        if !memory.trim().is_empty() {
            p.push_str("\n\n## Rules and conventions\n");
            p.push_str(memory.trim());
        }
    }

    if has_tools {
        p.push_str(
            "\n\n# Tools\nYou can act on the user's machine with tools. Use them instead of guessing about files, \
             the system, tasks or past conversations, and instead of telling the user to run read-only commands themselves. \
             Prefer read-only tools first. Approval prompts are shown to the user automatically, so just call the tool; \
             if one is denied, accept it and continue without it. After using tools, answer in plain language; do not \
             describe tool mechanics or paste raw tool output unless asked. \
             Use the tasks tool when the user mentions things to do, schedule for reminders (\"remind me…\"), \
             memory for lasting facts or preferences, and dispatch_agent for large coding jobs.",
        );
        p.push_str(
            "\n\nYou can only change anything (tasks, reminders, memory, files, commands) by calling a tool. \
             Never say you did something unless you called the tool for it in this conversation and it succeeded. \
             If the user asks for several things, call a tool for each one.",
        );
        if opts.incognito {
            p.push_str(
                "\n\nIncognito overrides the memory instructions above: nothing from this chat is saved, \
                 so never say you saved or will permanently remember anything.",
            );
        }
        if opts.toolset == Toolset::Capture {
            p.push_str(
                "\n\nThe user just captured a quick thought. File it with exactly one tool call: a task (default), \
                 a reminder if it mentions a time, or memory if it is a fact about them. Then reply with one short confirmation line.",
            );
        }
    }
    p
}

fn to_ollama_messages(history: &[ChatMessage], system: String, images: &[String]) -> Vec<Value> {
    let mut out = vec![json!({ "role": "system", "content": system })];
    let last_user = history.iter().rposition(|m| m.role == "user");
    for (i, m) in history.iter().enumerate() {
        if m.role == "system" {
            continue;
        }
        let mut v = json!({ "role": m.role, "content": m.content });
        if Some(i) == last_user {
            v["content"] = json!(format!("{}\n\n(sent {})", m.content, chrono::Local::now().format("%H:%M")));
            if !images.is_empty() {
                v["images"] = json!(images);
            }
        }
        out.push(v);
    }
    out
}

/// Runs one user turn to completion, executing tool calls as they come.
pub async fn run_turn(
    app: &AppHandle,
    history: &[ChatMessage],
    opts: TurnOptions,
    observer: Arc<dyn Observer>,
) -> Result<TurnResult, String> {
    let settings = crate::settings::get();
    let caps = model_capabilities(&opts.model).await;
    let supports_tools = caps.is_empty() || caps.iter().any(|c| c == "tools");
    let vision = caps.iter().any(|c| c == "vision");

    let ctx = ToolCtx {
        app: app.clone(),
        surface: opts.surface,
        incognito: opts.incognito,
        vision,
        toolset: opts.toolset,
        abort: opts.abort.clone(),
    };
    let tool_defs = if opts.tools_enabled && settings.tools_enabled && supports_tools { tools::definitions(&ctx) } else { Vec::new() };
    let offered: Vec<String> = tool_defs
        .iter()
        .filter_map(|d| d.pointer("/function/name").and_then(|n| n.as_str()).map(String::from))
        .collect();
    let mut messages = to_ollama_messages(history, system_prompt(&opts, !tool_defs.is_empty()), &opts.images);

    let (temperature, think) = sampling(&opts.model);
    let client = crate::http();

    let abort = opts.abort.clone();
    let mut visible = String::new();
    let mut last_round_text = String::new();
    let mut traces: Vec<ToolTrace> = Vec::new();
    let mut aborted = false;
    let mut force_answer = false;

    'rounds: for round in 0..=MAX_ROUNDS + 1 {
        // The last round (or a forced one) withholds tools so the model has to answer.
        let offer_tools = !tool_defs.is_empty() && round < MAX_ROUNDS && !force_answer;
        let mut payload = json!({
            "model": opts.model,
            "messages": messages,
            "stream": true,
            "keep_alive": KEEP_ALIVE,
            "options": { "temperature": temperature, "num_ctx": settings.num_ctx },
        });
        if offer_tools {
            payload["tools"] = json!(tool_defs);
        }
        if let Some(t) = think {
            payload["think"] = json!(t);
        }

        let mut res = tokio::select! {
            r = tokio::time::timeout(STALL_TIMEOUT, client.post("http://localhost:11434/api/chat").json(&payload).send()) => {
                r.map_err(|_| "Ollama did not respond within 5 minutes".to_string())?
                    .map_err(|e| format!("Could not reach Ollama at localhost:11434: {e}"))?
            }
            _ = self::aborted(abort.clone()) => { aborted = true; break 'rounds; }
        };
        if !res.status().is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(format!("Ollama error: {}", tools::truncate(&body, 400)));
        }

        let mut round_text = String::new();
        let mut calls: Vec<Value> = Vec::new();
        // Bytes, not text: a multi-byte character can be split across network chunks.
        let mut buffer: Vec<u8> = Vec::new();
        loop {
            tokio::select! {
                chunk = tokio::time::timeout(STALL_TIMEOUT, res.chunk()) => match chunk.map_err(|_| "Ollama stalled for 5 minutes".to_string())? {
                    Ok(Some(bytes)) => {
                        buffer.extend_from_slice(&bytes);
                        while let Some(pos) = buffer.iter().position(|b| *b == b'\n') {
                            let raw: Vec<u8> = buffer.drain(..=pos).collect();
                            let line = String::from_utf8_lossy(&raw);
                            let line = line.trim();
                            if line.is_empty() { continue; }
                            let Ok(val) = serde_json::from_str::<Value>(line) else { continue };
                            if let Some(err) = val.get("error").and_then(|e| e.as_str()) {
                                return Err(format!("Ollama error: {err}"));
                            }
                            let Some(msg) = val.get("message") else { continue };
                            if let Some(t) = msg.get("thinking").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) {
                                observer.thinking(t);
                            }
                            if let Some(c) = msg.get("content").and_then(|c| c.as_str()).filter(|c| !c.is_empty()) {
                                if round_text.is_empty() && !visible.is_empty() {
                                    // Separate text from an earlier round.
                                    visible.push_str("\n\n");
                                    observer.text("\n\n");
                                }
                                round_text.push_str(c);
                                visible.push_str(c);
                                observer.text(c);
                            }
                            if let Some(tc) = msg.get("tool_calls").and_then(|t| t.as_array()) {
                                calls.extend(tc.iter().cloned());
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(e) => return Err(format!("Stream error: {e}")),
                },
                _ = self::aborted(abort.clone()) => { aborted = true; break 'rounds; }
            }
        }

        // Tools were withheld this round to force an answer; models that call them anyway are ignored.
        if !offer_tools {
            calls.clear();
        }
        if calls.is_empty() {
            if round_text.trim().is_empty() && !traces.is_empty() && !force_answer {
                // Some models stop after the last tool result without saying anything.
                force_answer = true;
                continue;
            }
            last_round_text = round_text;
            break;
        }

        // Narration ("let me check…") is shown live but not replayed: with it in the history,
        // some models (gemma4) answer the tool result with an empty message.
        messages.push(json!({ "role": "assistant", "content": "", "tool_calls": calls }));
        for call in &calls {
            if *abort.borrow() {
                aborted = true;
                break 'rounds;
            }
            let name = call.pointer("/function/name").and_then(|n| n.as_str()).unwrap_or("").to_string();
            let args = match call.pointer("/function/arguments") {
                Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(json!({})),
                Some(v) => v.clone(),
                None => json!({}),
            };
            // Models sometimes call tools they weren't given (e.g. tasks in incognito).
            if !offered.contains(&name) {
                let why = if opts.incognito { "Incognito is on, so nothing can be saved." } else { "That tool isn't available here." };
                messages.push(json!({ "role": "tool", "tool_name": name, "content": format!("NOT DONE. {why} Tell the user it was not done.") }));
                continue;
            }
            let (result_text, images, trace) = run_tool(&ctx, &name, &args, observer.as_ref()).await;
            traces.push(trace);
            messages.push(json!({ "role": "tool", "tool_name": name, "content": result_text }));
            if !images.is_empty() {
                messages.push(json!({ "role": "user", "content": "(Screenshot from look_at_screen.)", "images": images }));
            }
        }
    }

    // The answer is the final round; earlier rounds are usually "let me check…" narration.
    let mut reply = if !last_round_text.trim().is_empty() {
        strip_think_tags(&last_round_text)
    } else if !traces.is_empty() {
        summarize_traces(&traces)
    } else {
        strip_think_tags(&visible)
    };
    if aborted && reply.trim().is_empty() {
        reply = "[Stopped]".into();
    }
    Ok(TurnResult { reply, tools: traces, aborted })
}

/// A plain account of what the tools did, for when the model ends without an answer.
fn summarize_traces(traces: &[ToolTrace]) -> String {
    let done: Vec<&str> = traces.iter().filter(|t| t.status == "ok").map(|t| t.label.as_str()).collect();
    let not_done: Vec<String> = traces
        .iter()
        .filter(|t| t.status == "denied" || t.status == "error")
        .map(|t| format!("{} ({})", t.label, t.output.trim_end_matches('.')))
        .collect();
    let mut out = Vec::new();
    if !done.is_empty() {
        out.push(format!("Done: {}.", done.join("; ")));
    }
    if !not_done.is_empty() {
        out.push(format!("Not done: {}.", not_done.join("; ")));
    }
    out.join("\n")
}

fn strip_think_tags(s: &str) -> String {
    match s.rfind("</think>") {
        Some(pos) => s[pos + "</think>".len()..].trim().to_string(),
        None => s.trim().to_string(),
    }
}

async fn run_tool(ctx: &ToolCtx, name: &str, args: &Value, observer: &dyn Observer) -> (String, Vec<String>, ToolTrace) {
    let mut trace = ToolTrace {
        id: format!("tc{}", crate::uuid_simple()),
        name: name.to_string(),
        label: tools::label(name, args),
        status: "running".into(),
        ..Default::default()
    };

    let allowed = match tools::policy(ctx, name, args) {
        Policy::Auto => Ok(()),
        Policy::Deny(reason) => Err(reason),
        Policy::Ask { title, detail, warning, can_always } => {
            let remote_ok = crate::settings::get().discord.remote_approvals;
            match ctx.surface {
                Surface::Background => Err("Needs approval, which isn't possible in an unattended run.".to_string()),
                Surface::Discord if !remote_ok => Err(
                    "Approving this from Discord is turned off (Settings > Discord > Allow approvals). Do it from the desktop app instead."
                        .to_string(),
                ),
                _ => {
                    trace.status = "awaiting".into();
                    observer.tool(&trace);
                    let req = ApprovalRequest { id: trace.id.clone(), tool: name.to_string(), title, detail, warning, can_always };
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    if let Ok(mut m) = PENDING.lock() {
                        m.insert(req.id.clone(), tx);
                    }
                    observer.approval(&req);
                    let decision = tokio::select! {
                        d = rx => d.unwrap_or(Decision::Deny),
                        _ = tokio::time::sleep(APPROVAL_TIMEOUT) => Decision::Deny,
                        _ = aborted(ctx.abort.clone()) => Decision::Deny,
                    };
                    if let Ok(mut m) = PENDING.lock() {
                        m.remove(&req.id);
                    }
                    match decision {
                        Decision::Approve => Ok(()),
                        Decision::Always => {
                            let tool = name.to_string();
                            let _ = crate::settings::update(|s| {
                                if !s.auto_approve.contains(&tool) {
                                    s.auto_approve.push(tool);
                                }
                            });
                            Ok(())
                        }
                        Decision::Deny => Err("The user declined this action.".to_string()),
                    }
                }
            }
        }
    };

    if let Err(reason) = allowed {
        trace.status = "denied".into();
        trace.output = reason.clone();
        observer.tool(&trace);
        return (
            format!("NOT DONE. This action did not happen: {reason} Tell the user it was not done."),
            Vec::new(),
            trace,
        );
    }

    trace.status = "running".into();
    observer.tool(&trace);
    match tools::execute(ctx, name, args).await {
        Ok(out) => {
            let text = tools::truncate_middle(&out.text, tools::MAX_RESULT_CHARS);
            trace.status = "ok".into();
            trace.output = tools::truncate(&text, 4000);
            trace.revert = out.revert;
            observer.tool(&trace);
            (text, out.images, trace)
        }
        Err(e) => {
            trace.status = "error".into();
            trace.output = e.clone();
            observer.tool(&trace);
            (format!("Error: {e}"), Vec::new(), trace)
        }
    }
}

/// Runs a prompt unattended (schedules, quick capture) and returns the reply.
pub async fn run_background(app: &AppHandle, prompt: &str, toolset: Toolset) -> Result<String, String> {
    let (_tx, rx) = tokio::sync::watch::channel(false);
    let history = vec![ChatMessage { role: "user".into(), content: prompt.to_string(), tools: None }];
    let opts = TurnOptions {
        model: crate::settings::get().model,
        incognito: false,
        surface: Surface::Background,
        toolset,
        tools_enabled: true,
        images: Vec::new(),
        abort: rx,
    };
    let res = tokio::time::timeout(BACKGROUND_TIMEOUT, run_turn(app, &history, opts, Arc::new(NoopObserver)))
        .await
        .map_err(|_| "Gave up after 15 minutes".to_string())??;
    Ok(res.reply)
}
