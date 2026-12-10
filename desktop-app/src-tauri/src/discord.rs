//! Two-way Discord: a bot that answers its paired owner in DMs, running the same agent, tools
//! and memory as the desktop chat. Mentions in a server get a pointer to DMs instead, because
//! replies draw on personal memory and the PC's state and everyone in the channel would see them.
//!
//! Security: the bot only talks to one Discord account, set by approving a pairing request
//! in the desktop app. Risky tools (shell, file writes, dispatch) are denied for Discord turns
//! unless "Allow approvals from Discord" is on, and then still need a button press.

use crate::agent::{self, ApprovalRequest, Decision, Observer, Surface, ToolTrace, TurnOptions};
use crate::session::ChatMessage;
use crate::tools::Toolset;
use serde::Serialize;
use serenity::all::{
    ButtonStyle, ChannelId, Client, ComponentInteraction, Context, CreateActionRow, CreateAttachment, CreateButton,
    CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage, EventHandler, GatewayIntents, Http,
    Interaction, Message, MessageFlags, MessageId, Ready, ShardManager, UserId,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use tauri::{AppHandle, Emitter};

const HISTORY_LIMIT: usize = 40;
/// The window's start moves this many messages at a time rather than with every message, so
/// Ollama can reuse its cached prompt instead of re-reading the whole conversation each time.
const HISTORY_STEP: usize = 10;

#[derive(Debug, Clone, Serialize, Default)]
pub struct DiscordStatus {
    /// "off" | "connecting" | "connected" | "error"
    pub state: String,
    pub bot_name: Option<String>,
    pub bot_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PairRequest {
    pub user_id: String,
    pub name: String,
    pub code: String,
}

static HTTP: RwLock<Option<Arc<Http>>> = RwLock::new(None);
static SHARDS: Mutex<Option<Arc<ShardManager>>> = Mutex::new(None);
static STATUS: LazyLock<Mutex<DiscordStatus>> = LazyLock::new(|| {
    Mutex::new(DiscordStatus {
        state: "off".into(),
        ..Default::default()
    })
});
static PAIRS: Mutex<Vec<PairRequest>> = Mutex::new(Vec::new());
static CHANNEL_LOCKS: LazyLock<Mutex<HashMap<u64, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ABORTS: LazyLock<Mutex<HashMap<u64, tokio::sync::watch::Sender<bool>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Identifies the current client; a superseded client's exit must not clear the new one's state.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Serialises stop/start so two restarts can't leave two clients connected.
static LIFECYCLE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn status() -> DiscordStatus {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

pub fn is_connected() -> bool {
    status().state == "connected"
}

/// One-line description of the Discord link, for the agent's prompt and status tool.
pub fn describe() -> String {
    let s = crate::settings::get().discord;
    if !s.enabled || s.token.trim().is_empty() {
        return "Discord: not set up (the user can connect a bot in Settings → Discord).".into();
    }
    let st = status();
    let bot = st.bot_name.as_deref().map(|n| format!(" as bot \"{n}\"")).unwrap_or_default();
    let owner = match (&s.owner_id, &s.owner_name) {
        (Some(_), Some(name)) => format!("paired with the user's Discord account \"{name}\""),
        (Some(_), None) => "paired with the user's Discord account".into(),
        (None, _) => "not paired yet (the user must DM the bot, then approve the request in Settings → Discord)".into(),
    };
    match st.state.as_str() {
        "connected" => format!("Discord: connected{bot}, {owner}."),
        "connecting" => format!("Discord: connecting{bot}, {owner}."),
        "error" => format!("Discord: error ({}).", st.error.unwrap_or_else(|| "unknown".into())),
        _ => "Discord: enabled but offline.".into(),
    }
}

pub fn is_configured() -> bool {
    let s = crate::settings::get().discord;
    s.enabled && !s.token.trim().is_empty() && s.owner_id.is_some()
}

pub fn pair_requests() -> Vec<PairRequest> {
    PAIRS.lock().map(|p| p.clone()).unwrap_or_default()
}

fn set_status(app: &AppHandle, f: impl FnOnce(&mut DiscordStatus)) {
    let snapshot = STATUS.lock().ok().map(|mut s| {
        f(&mut s);
        s.clone()
    });
    if let Some(s) = snapshot {
        let _ = app.emit("discord-status", &s);
    }
}

fn http() -> Option<Arc<Http>> {
    HTTP.read().ok().and_then(|h| h.clone())
}

/// The bot's application id is the first segment of its token (base64 of the user id).
pub fn invite_url(token: &str) -> Option<String> {
    use base64::Engine;
    let first = token.trim().split('.').next()?;
    let padded = format!("{first}{}", "=".repeat((4 - first.len() % 4) % 4));
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&padded)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&padded))
        .ok()?;
    let id = String::from_utf8(bytes).ok().filter(|s| s.chars().all(|c| c.is_ascii_digit()))?;
    // View channels, send messages, send in threads, embed links, attach files, read history.
    Some(format!(
        "https://discord.com/oauth2/authorize?client_id={id}&scope=bot&permissions=274878032896"
    ))
}

// --- lifecycle -------------------------------------------------------------------------

/// Builds and registers the client before returning, so a following `stop` can always reach it.
/// Call with `LIFECYCLE` held.
async fn start_locked(app: AppHandle) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let s = crate::settings::get().discord;
    if !s.enabled || s.token.trim().is_empty() {
        set_status(&app, |st| {
            *st = DiscordStatus {
                state: "off".into(),
                ..Default::default()
            }
        });
        return;
    }
    set_status(&app, |st| {
        st.state = "connecting".into();
        st.error = None;
    });
    let intents = GatewayIntents::DIRECT_MESSAGES | GatewayIntents::GUILD_MESSAGES;
    let built = Client::builder(s.token.trim(), intents)
        .event_handler(Handler { app: app.clone() })
        .await;
    let mut client = match built {
        Ok(c) => c,
        Err(e) => {
            set_status(&app, |st| {
                st.state = "error".into();
                st.error = Some(e.to_string());
            });
            return;
        }
    };
    if let Ok(mut h) = HTTP.write() {
        *h = Some(client.http.clone());
    }
    if let Ok(mut m) = SHARDS.lock() {
        *m = Some(client.shard_manager.clone());
    }
    tauri::async_runtime::spawn(async move {
        let result = client.start().await;
        if GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Ok(mut h) = HTTP.write() {
            *h = None;
        }
        set_status(&app, |st| match result {
            Err(e) => {
                st.state = "error".into();
                st.error = Some(friendly_error(&e.to_string()));
            }
            Ok(()) => {
                st.state = "off".into();
            }
        });
    });
}

fn friendly_error(e: &str) -> String {
    if e.contains("401") || e.to_lowercase().contains("invalid authentication") || e.contains("Unauthorized") {
        "Discord rejected the token. Reset it in the Developer Portal and paste the new one.".into()
    } else if e.contains("4014") || e.to_lowercase().contains("disallowed intent") {
        "Discord refused the requested intents.".into()
    } else {
        e.to_string()
    }
}

pub async fn stop(app: &AppHandle) {
    let _lock = LIFECYCLE.lock().await;
    stop_locked(app).await;
}

async fn stop_locked(app: &AppHandle) {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let manager = SHARDS.lock().ok().and_then(|mut m| m.take());
    if let Some(m) = manager {
        m.shutdown_all().await;
    }
    if let Ok(mut h) = HTTP.write() {
        *h = None;
    }
    set_status(app, |st| {
        *st = DiscordStatus {
            state: "off".into(),
            ..Default::default()
        }
    });
}

/// Stops any running client and starts one from the current settings.
pub async fn restart(app: AppHandle) {
    let _lock = LIFECYCLE.lock().await;
    stop_locked(&app).await;
    start_locked(app).await;
}

// --- outbound --------------------------------------------------------------------------

fn owner_id() -> Option<UserId> {
    crate::settings::get()
        .discord
        .owner_id
        .and_then(|id| id.parse::<u64>().ok())
        .map(UserId::new)
}

pub async fn dm_owner(text: &str) -> Result<(), String> {
    let http = http().ok_or("Discord bot is not connected")?;
    let owner = owner_id().ok_or("No paired Discord account")?;
    let dm = owner.create_dm_channel(&*http).await.map_err(|e| e.to_string())?;
    send_long(&http, dm.id, text).await
}

/// Splits text into Discord-sized messages, keeping code fences balanced.
fn split_message(text: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut fence: Option<String> = None;
    for line in text.lines() {
        // Byte-based budget (a char limit would let multi-byte text overflow).
        let line = if line.len() > limit / 2 {
            crate::tools::truncate(line, limit / 8)
        } else {
            line.to_string()
        };
        if !current.trim().is_empty() && current.len() + line.len() + 1 > limit - 8 {
            if fence.is_some() {
                current.push_str("```");
            }
            parts.push(std::mem::take(&mut current));
            if let Some(f) = &fence {
                current.push_str(f);
                current.push('\n');
            }
        }
        if let Some(rest) = line.trim_start().strip_prefix("```") {
            fence = if fence.is_some() {
                None
            } else {
                Some(format!("```{}", rest.trim()))
            };
        }
        current.push_str(&line);
        current.push('\n');
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

async fn send_long(http: &Arc<Http>, channel: ChannelId, text: &str) -> Result<(), String> {
    for part in split_message(text, 2000) {
        channel.say(&**http, part).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

// --- turn observer ---------------------------------------------------------------------

enum Update {
    Tool(ToolTrace),
    Approval(ApprovalRequest),
}

/// Posts tool progress as one compact, edited status message, plus approval prompts.
struct DiscordObserver {
    tx: tokio::sync::mpsc::UnboundedSender<Update>,
}

impl Observer for DiscordObserver {
    fn tool(&self, trace: &ToolTrace) {
        let _ = self.tx.send(Update::Tool(trace.clone()));
    }
    fn approval(&self, req: &ApprovalRequest) {
        let _ = self.tx.send(Update::Approval(req.clone()));
    }
}

fn status_word(s: &str) -> &'static str {
    match s {
        "running" => "running…",
        "awaiting" => "waiting for approval",
        "ok" => "done",
        "denied" => "not allowed",
        _ => "failed",
    }
}

fn spawn_update_worker(http: Arc<Http>, channel: ChannelId) -> tokio::sync::mpsc::UnboundedSender<Update> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Update>();
    tauri::async_runtime::spawn(async move {
        let mut status_msg: Option<MessageId> = None;
        let mut lines: Vec<(String, String)> = Vec::new();
        while let Some(update) = rx.recv().await {
            match update {
                Update::Tool(t) => {
                    let line = format!(
                        "-# {} · {}",
                        crate::tools::truncate(&t.label, 90).replace('`', "'"),
                        status_word(&t.status)
                    );
                    match lines.iter_mut().find(|(id, _)| *id == t.id) {
                        Some(entry) => entry.1 = line,
                        None => lines.push((t.id.clone(), line)),
                    }
                    let body = lines.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("\n");
                    let body = crate::tools::truncate(&body, 1900);
                    match status_msg {
                        Some(id) => {
                            let _ = channel.edit_message(&*http, id, EditMessage::new().content(body)).await;
                        }
                        None => {
                            if let Ok(m) = channel.say(&*http, body).await {
                                status_msg = Some(m.id);
                            }
                        }
                    }
                }
                Update::Approval(req) => {
                    let mut content = format!(
                        "**{}**\n```\n{}\n```",
                        req.title,
                        crate::tools::truncate(&req.detail, 1500).replace("```", "'''")
                    );
                    if let Some(w) = &req.warning {
                        content.push_str(&format!("\n{w}"));
                    }
                    let mut buttons = vec![CreateButton::new(format!("hermes:approve:{}", req.id))
                        .label("Approve")
                        .style(ButtonStyle::Success)];
                    buttons.push(
                        CreateButton::new(format!("hermes:deny:{}", req.id))
                            .label("Deny")
                            .style(ButtonStyle::Danger),
                    );
                    let msg = CreateMessage::new()
                        .content(content)
                        .components(vec![CreateActionRow::Buttons(buttons)]);
                    let _ = channel.send_message(&*http, msg).await;
                    // Approval prompts break up the status block; start a new one after it.
                    status_msg = None;
                    lines.clear();
                }
            }
        }
    });
    tx
}

// --- inbound ---------------------------------------------------------------------------

struct Handler {
    app: AppHandle,
}

#[serenity::async_trait]
impl EventHandler for Handler {
    async fn ready(&self, _ctx: Context, ready: Ready) {
        let name = ready.user.name.clone();
        let id = ready.user.id.to_string();
        set_status(&self.app, |st| {
            st.state = "connected".into();
            st.bot_name = Some(name);
            st.bot_id = Some(id);
            st.error = None;
        });
    }

    async fn message(&self, ctx: Context, msg: Message) {
        if msg.author.bot {
            return;
        }
        let bot_id = status().bot_id.unwrap_or_default();
        let is_dm = msg.guild_id.is_none();
        let mentioned = msg.mentions.iter().any(|u| u.id.to_string() == bot_id);
        if !is_dm {
            if mentioned {
                let _ = msg
                    .channel_id
                    .say(
                        &ctx.http,
                        "I only chat in DMs, since my replies can include private details. Message me directly.",
                    )
                    .await;
            }
            return;
        }

        let settings = crate::settings::get().discord;
        match &settings.owner_id {
            None if is_dm => return handle_pairing(&self.app, &ctx, &msg).await,
            None => return,
            Some(owner) if *owner != msg.author.id.to_string() => return,
            Some(_) => {}
        }

        let text = msg
            .content
            .replace(&format!("<@{bot_id}>"), "")
            .replace(&format!("<@!{bot_id}>"), "")
            .trim()
            .to_string();
        if let Some(reply) = handle_command(&self.app, &msg, &text).await {
            let _ = send_long(&ctx.http, msg.channel_id, &reply).await;
            return;
        }
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = handle_turn(app, ctx.http.clone(), msg, text).await {
                eprintln!("Discord turn failed: {e}");
            }
        });
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        if let Interaction::Component(comp) = interaction {
            handle_button(&ctx, &comp).await;
        }
    }
}

async fn handle_pairing(app: &AppHandle, ctx: &Context, msg: &Message) {
    let user_id = msg.author.id.to_string();
    let existing = pair_requests().into_iter().find(|p| p.user_id == user_id);
    let code = match existing {
        Some(p) => p.code,
        None => {
            let nanos = chrono::Local::now().timestamp_subsec_nanos();
            let code = format!("{:06}", (nanos ^ 0x5bd1e995) % 1_000_000);
            let req = PairRequest {
                user_id: user_id.clone(),
                name: msg.author.name.clone(),
                code: code.clone(),
            };
            if let Ok(mut p) = PAIRS.lock() {
                p.retain(|r| r.user_id != user_id);
                p.push(req.clone());
            }
            let _ = app.emit("discord-pair-request", &req);
            crate::cron::send_desktop_notification(
                "Discord pairing request",
                &format!(
                    "{} wants to pair (code {code}). Approve it in Toby Bot > Settings > Discord.",
                    req.name
                ),
            );
            code
        }
    };
    let _ = msg
        .channel_id
        .say(
            &ctx.http,
            format!("Hi! To pair, open Toby Bot on your PC and approve the request in Settings > Discord.\nCode: **{code}**"),
        )
        .await;
}

pub async fn approve_pairing(app: &AppHandle, user_id: &str) -> Result<(), String> {
    let req = pair_requests()
        .into_iter()
        .find(|p| p.user_id == user_id)
        .ok_or("No such pairing request")?;
    crate::settings::update(|s| {
        s.discord.owner_id = Some(req.user_id.clone());
        s.discord.owner_name = Some(req.name.clone());
    })?;
    if let Ok(mut p) = PAIRS.lock() {
        p.clear();
    }
    let _ = app.emit("discord-status", status());
    dm_owner("Paired. You can talk to me here any time: text, voice messages or images. Send /help for commands.").await
}

pub fn unpair() -> Result<(), String> {
    crate::settings::update(|s| {
        s.discord.owner_id = None;
        s.discord.owner_name = None;
    })?;
    Ok(())
}

fn session_id(channel: ChannelId) -> String {
    format!("discord_{}", channel.get())
}

async fn handle_command(app: &AppHandle, msg: &Message, text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let cmd = lower.split_whitespace().next()?.trim_start_matches(['/', '!']).to_string();
    if !(text.starts_with('/') || text.starts_with('!')) {
        return None;
    }
    let arg = text.split_once(char::is_whitespace).map(|(_, a)| a.trim()).unwrap_or("");
    Some(match cmd.as_str() {
        "help" => "Talk normally, send voice messages or images.\n\
            `/new` start a fresh conversation\n`/stop` stop the current reply\n`/status` PC status\n\
            `/tasks` open tasks\n`/model [name]` show or switch model\n`/voice on|off` spoken replies"
            .into(),
        "new" | "reset" => {
            let id = session_id(msg.channel_id);
            if let Ok(old) = crate::session::load_session(&id) {
                let archived = format!("{id}_{}", chrono::Local::now().format("%Y%m%d%H%M%S"));
                let _ = crate::session::save_session(archived, Some(old.title), old.messages);
                let _ = crate::session::delete_session(&id);
            }
            let _ = app.emit("discord-activity", ());
            "Fresh conversation started.".into()
        }
        "stop" => {
            let stopped = ABORTS
                .lock()
                .ok()
                .and_then(|mut m| m.remove(&msg.channel_id.get()))
                .map(|tx| tx.send(true).is_ok())
                .unwrap_or(false);
            if stopped {
                "Stopped.".into()
            } else {
                "Nothing is running.".into()
            }
        }
        "status" => crate::tools::system_status_text().await,
        "tasks" => crate::tasks::describe(Some("todo")),
        "voice" => {
            let on = !matches!(arg, "off" | "false" | "0");
            let _ = crate::settings::update(|s| s.discord.voice_replies = on);
            format!("Spoken replies {}.", if on { "on" } else { "off" })
        }
        "model" => {
            if arg.is_empty() {
                format!("Model: `{}`", crate::settings::get().model)
            } else {
                match find_model(arg).await {
                    Some(m) if !agent::model_capabilities(&m).await.iter().any(|c| c == "tools") => {
                        format!("`{m}` can't use tools, so I'd lose access to your PC. Pick another model.")
                    }
                    Some(m) => {
                        let _ = crate::settings::update(|s| s.model = m.clone());
                        let _ = app.emit("model-changed", &m);
                        format!("Switched to `{m}`.")
                    }
                    None => format!("No installed model matches `{arg}`."),
                }
            }
        }
        _ => return None,
    })
}

async fn find_model(query: &str) -> Option<String> {
    let v: serde_json::Value = crate::http()
        .get("http://localhost:11434/api/tags")
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let q = query.to_lowercase();
    v.get("models")?
        .as_array()?
        .iter()
        .filter_map(|m| m.get("name").and_then(|n| n.as_str()))
        .find(|n| n.to_lowercase().contains(&q))
        .map(String::from)
}

async fn handle_turn(app: AppHandle, http: Arc<Http>, msg: Message, text: String) -> Result<(), String> {
    let channel = msg.channel_id;
    let lock = CHANNEL_LOCKS
        .lock()
        .map_err(|e| e.to_string())?
        .entry(channel.get())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone();
    let _guard = lock.lock().await;
    let typing = channel.start_typing(&http);

    let model = crate::settings::get().model;
    let vision = agent::model_capabilities(&model).await.iter().any(|c| c == "vision");

    // Voice messages and audio attachments are transcribed locally; images go to vision models
    // (or through OCR); documents, code and other files become attachments the model can read.
    let mut user_text = text;
    let mut images = Vec::new();
    let mut heard = None;
    let mut files: Vec<crate::attachments::AttachmentRef> = Vec::new();
    for att in &msg.attachments {
        let ct = att.content_type.clone().unwrap_or_default();
        let is_audio = ct.starts_with("audio/") || msg.flags.is_some_and(|f| f.contains(MessageFlags::IS_VOICE_MESSAGE));
        if is_audio {
            let bytes = att.download().await.map_err(|e| e.to_string())?;
            let path = std::path::PathBuf::from(format!("/dev/shm/tobybot-discord_{}.ogg", crate::uuid_simple()));
            std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
            let transcript = crate::voice::transcribe(&path).await;
            let _ = std::fs::remove_file(&path);
            match transcript {
                Ok(t) if !t.trim().is_empty() => {
                    heard = Some(t.clone());
                    user_text = if user_text.is_empty() { t } else { format!("{user_text}\n{t}") };
                }
                Ok(_) => {}
                Err(e) => {
                    let _ = channel.say(&*http, format!("I couldn't transcribe that: {e}")).await;
                    return Ok(());
                }
            }
        } else if ct.starts_with("image/") && vision && att.size < 20_000_000 {
            use base64::Engine;
            if let Ok(bytes) = att.download().await {
                images.push(base64::engine::general_purpose::STANDARD.encode(bytes));
            }
        } else if att.size <= 200_000_000 {
            // Images without a vision model (read via OCR), documents, code, archives...
            if let Ok(bytes) = att.download().await {
                match crate::attachments::ingest_bytes(&att.filename, &bytes, Some(&ct), false, vision).await {
                    Ok(a) => {
                        images.extend(a.images.iter().cloned());
                        files.push(a.to_ref());
                    }
                    Err(e) => {
                        let _ = channel.say(&*http, format!("I couldn't read {}: {e}", att.filename)).await;
                    }
                }
            }
        } else {
            let _ = channel.say(&*http, format!("{} is too large (200 MB max).", att.filename)).await;
        }
    }
    if user_text.trim().is_empty() && images.is_empty() && files.is_empty() {
        return Ok(());
    }
    if user_text.trim().is_empty() && !files.is_empty() {
        user_text = "Here's a file.".into();
    }
    if user_text.trim().is_empty() {
        user_text = "What's in this image?".into();
    }

    let sid = session_id(channel);
    let mut history = crate::session::load_session(&sid).map(|s| s.messages).unwrap_or_default();
    history.push(ChatMessage {
        role: "user".into(),
        content: user_text.clone(),
        tools: None,
        attachments: (!files.is_empty()).then_some(files),
    });
    let window_start = history.len().saturating_sub(HISTORY_LIMIT) / HISTORY_STEP * HISTORY_STEP;

    crate::learning::pre_extract_immediate_facts(&app, &user_text);

    let (tx, rx) = tokio::sync::watch::channel(false);
    if let Ok(mut m) = ABORTS.lock() {
        m.insert(channel.get(), tx);
    }
    let observer = Arc::new(DiscordObserver {
        tx: spawn_update_worker(http.clone(), channel),
    });
    let opts = TurnOptions {
        model: model.clone(),
        incognito: false,
        surface: Surface::Discord,
        toolset: Toolset::Full,
        tools_enabled: true,
        images,
        abort: rx,
        ide: None,
    };
    let result = agent::run_turn(&app, &history[window_start..], opts, observer).await;
    if let Ok(mut m) = ABORTS.lock() {
        m.remove(&channel.get());
    }
    drop(typing);

    let result = match result {
        Ok(r) => r,
        Err(e) => {
            let _ = channel
                .say(&*http, format!("Something went wrong: {}", crate::tools::truncate(&e, 300)))
                .await;
            return Ok(());
        }
    };
    let mut reply = if result.reply.trim().is_empty() {
        "Done.".to_string()
    } else {
        result.reply.clone()
    };
    if let Some(h) = heard {
        reply = format!("-# heard: {}\n{reply}", crate::tools::truncate(h.trim(), 300).replace('\n', " "));
    }
    send_long(&http, channel, &reply).await?;

    if crate::settings::get().discord.voice_replies && !result.aborted {
        let voice = crate::settings::get().voice;
        if let Ok(ogg) = crate::voice::render_ogg(&result.reply, &voice, &format!("tobybot-reply_{}", crate::uuid_simple())).await {
            if let Ok(file) = CreateAttachment::path(&ogg).await {
                let _ = channel.send_message(&*http, CreateMessage::new().add_file(file)).await;
            }
            let _ = std::fs::remove_file(&ogg);
        }
    }

    history.push(ChatMessage {
        role: "assistant".into(),
        content: result.reply.clone(),
        tools: (!result.tools.is_empty()).then_some(result.tools),
        attachments: None,
    });
    let title = crate::session::load_session(&sid)
        .map(|s| s.title)
        .unwrap_or_else(|_| format!("Discord: {}", crate::tools::truncate(&user_text, 34)));
    let _ = crate::session::save_session(sid, Some(title), history);
    let _ = app.emit("discord-activity", ());

    if !result.aborted {
        // In the background: awaiting it here would hold the channel lock and delay the next message.
        let reply_copy = result.reply.clone();
        tauri::async_runtime::spawn(crate::learning::process_conversation_learning(
            app.clone(),
            user_text,
            reply_copy,
            model,
        ));
    }
    Ok(())
}

async fn handle_button(ctx: &Context, comp: &ComponentInteraction) {
    let Some(rest) = comp.data.custom_id.strip_prefix("hermes:") else {
        return;
    };
    let Some((action, id)) = rest.split_once(':') else { return };
    if Some(comp.user.id) != owner_id() {
        let _ = comp
            .create_response(
                &ctx.http,
                CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new()
                        .content("Only the paired account can do that.")
                        .ephemeral(true),
                ),
            )
            .await;
        return;
    }
    let decision = match action {
        "approve" => Decision::Approve,
        _ => Decision::Deny,
    };
    let delivered = agent::resolve_approval(id, decision, None);
    let verdict = match (delivered, decision) {
        (false, _) => "Expired",
        (true, Decision::Deny) => "Denied",
        (true, _) => "Approved",
    };
    let original = comp.message.content.clone();
    let _ = comp
        .create_response(
            &ctx.http,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .content(format!("{original}\n-# {verdict}"))
                    .components(vec![]),
            ),
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::split_message;

    #[test]
    fn parts_fit_discord_and_are_never_empty() {
        let long_line = "界".repeat(1900);
        let text = format!("intro\n```rust\n{}\n```\n{long_line}\nend", "let x = 1;\n".repeat(400));
        let parts = split_message(&text, 2000);
        assert!(parts.len() > 1);
        for p in &parts {
            assert!(!p.trim().is_empty());
            assert!(p.chars().count() <= 2000, "part too long: {}", p.chars().count());
            assert_eq!(p.matches("```").count() % 2, 0, "unbalanced fence");
        }
    }
}
