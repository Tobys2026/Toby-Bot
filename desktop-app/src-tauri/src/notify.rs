//! One place to tell the user something: desktop notification, in-app toast, Discord DM
//! (bot, or the legacy webhook as a fallback) and optionally speech.

use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Copy)]
pub struct Channels {
    pub desktop: bool,
    pub discord: bool,
    pub speak: bool,
}

impl Channels {
    /// Desktop + Discord, no speech.
    pub fn all_quiet() -> Self {
        Self {
            desktop: true,
            discord: true,
            speak: false,
        }
    }
}

pub async fn deliver(app: Option<&AppHandle>, title: &str, body: &str, ch: Channels) {
    if ch.desktop {
        crate::cron::send_desktop_notification(title, &crate::tools::truncate(body, 400));
        if let Some(app) = app {
            let _ = app.emit("toby-notice", serde_json::json!({ "title": title, "body": body }));
        }
    }
    if ch.discord {
        let _ = send_discord(title, body).await;
    }
    if ch.speak && crate::settings::get().speak_alerts {
        crate::voice::speak_detached(format!("{title}. {body}"));
    }
}

/// DMs the paired owner through the bot; falls back to the webhook if the bot is offline.
pub async fn send_discord(title: &str, body: &str) -> Result<(), String> {
    let s = crate::settings::get();
    if s.discord.notifications && crate::discord::is_connected() {
        return crate::discord::dm_owner(&format!("**{title}**\n{body}")).await;
    }
    let webhook = crate::cron::load_cron_config().discord_webhook_url;
    match webhook.filter(|w| !w.trim().is_empty()) {
        Some(url) => crate::cron::send_discord_notification(&url, body, title).await,
        None => Err("Discord is not configured".into()),
    }
}
