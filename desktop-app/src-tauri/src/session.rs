use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    /// Tool calls made while producing this (assistant) message, for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<crate::agent::ToolTrace>>,
    /// Files attached to this (user) message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<crate::attachments::AttachmentRef>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub message_count: usize,
    /// Start of the first user message, for the history list and its search.
    #[serde(default)]
    pub preview: String,
}

pub fn get_sessions_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/admin".to_string());
    let dir = PathBuf::from(home).join(".hermes").join("sessions");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Session IDs become file names, so only allow a conservative character set.
fn session_file_path(session_id: &str) -> Result<PathBuf, String> {
    let valid = !session_id.is_empty()
        && session_id.len() <= 128
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(format!("Invalid session id '{session_id}'"));
    }
    Ok(get_sessions_dir().join(format!("{session_id}.json")))
}

pub fn save_session(
    session_id: String,
    title: Option<String>,
    messages: Vec<ChatMessage>,
) -> Result<String, String> {
    let file_path = session_file_path(&session_id)?;
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let existing: Option<ChatSession> = if file_path.exists() {
        std::fs::read_to_string(&file_path)
            .ok()
            .and_then(|data| serde_json::from_str(&data).ok())
    } else {
        None
    };

    let session_title = if let Some(t) = title {
        if !t.trim().is_empty() {
            t
        } else {
            generate_title(&messages)
        }
    } else if let Some(ref ex) = existing {
        ex.title.clone()
    } else {
        generate_title(&messages)
    };

    let created_at = existing
        .map(|e| e.created_at)
        .unwrap_or_else(|| now.clone());

    let session = ChatSession {
        id: session_id.clone(),
        title: session_title,
        created_at,
        updated_at: now,
        messages,
    };

    let json = serde_json::to_string_pretty(&session)
        .map_err(|e| format!("Serialization error: {e}"))?;
    // Atomic, so a crash mid-write can't leave a truncated (and then silently skipped) session.
    crate::settings::write_private(&file_path, &json).map_err(|e| format!("Failed to write session file: {e}"))?;

    Ok(session_id)
}

pub fn load_session(session_id: &str) -> Result<ChatSession, String> {
    let file_path = session_file_path(session_id)?;
    if !file_path.exists() {
        return Err(format!("Session '{session_id}' not found"));
    }

    let data = std::fs::read_to_string(&file_path)
        .map_err(|e| format!("Failed to read session: {e}"))?;
    serde_json::from_str(&data).map_err(|e| format!("Parse error: {e}"))
}

/// Every readable session, newest first (each file is parsed once).
pub fn load_all_sessions() -> Vec<ChatSession> {
    let mut sessions: Vec<ChatSession> = std::fs::read_dir(get_sessions_dir())
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
                .filter_map(|p| std::fs::read_to_string(p).ok())
                .filter_map(|data| serde_json::from_str::<ChatSession>(&data).ok())
                .collect()
        })
        .unwrap_or_default();
    sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    sessions
}

pub fn list_sessions() -> Result<Vec<SessionSummary>, String> {
    Ok(load_all_sessions()
        .into_iter()
        .map(|sess| SessionSummary {
            preview: sess
                .messages
                .iter()
                .find(|m| m.role == "user")
                .map(|m| m.content.chars().take(200).collect())
                .unwrap_or_default(),
            message_count: sess.messages.len(),
            id: sess.id,
            title: sess.title,
            updated_at: sess.updated_at,
        })
        .collect())
}

/// The most recent desktop conversation. Discord conversations are excluded: they are updated
/// in the background, and resuming one would mix desktop messages into the Discord thread.
pub fn get_latest_session() -> Result<Option<ChatSession>, String> {
    Ok(load_all_sessions().into_iter().find(|s| !s.id.starts_with("discord_")))
}

pub fn delete_session(session_id: &str) -> Result<(), String> {
    let file_path = session_file_path(session_id)?;
    if file_path.exists() {
        std::fs::remove_file(file_path).map_err(|e| format!("Failed to delete session: {e}"))?;
    }
    Ok(())
}

fn generate_title(messages: &[ChatMessage]) -> String {
    for msg in messages {
        if msg.role == "user" && !msg.content.trim().is_empty() {
            let text = msg.content.trim();
            let first_line = text.lines().next().unwrap_or(text);
            let cleaned = first_line.trim_start_matches('/').trim();
            if cleaned.chars().count() > 40 {
                let truncated: String = cleaned.chars().take(40).collect();
                return format!("{truncated}...");
            } else if !cleaned.is_empty() {
                return cleaned.to_string();
            }
        }
    }
    "New Conversation".to_string()
}
