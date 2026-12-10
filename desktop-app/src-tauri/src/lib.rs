#![cfg_attr(test, allow(clippy::unwrap_used))]

pub mod agent;
pub mod attachments;
pub mod code;
pub mod cron;
pub mod desktop;
pub mod discord;
pub mod dispatch;
pub mod documents;
pub mod feedback;
pub mod focus;
pub mod ide;
pub mod instant;
pub mod learning;
pub mod library;
pub mod notify;
pub mod ollama;
pub mod session;
pub mod settings;
pub mod tasks;
pub mod tools;
pub mod voice;
pub mod web;

use portable_pty::{native_pty_system, Child as PtyChild, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

pub use session::ChatMessage;

#[derive(Default)]
pub struct AppState {
    record_child: Mutex<Option<Child>>,
    terminal_master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    terminal_writer: Mutex<Option<Box<dyn Write + Send>>>,
    terminal_child: Mutex<Option<Box<dyn PtyChild + Send + Sync>>>,
    pull_abort_sender: Mutex<Option<tokio::sync::watch::Sender<bool>>>,
    pull_in_progress: Mutex<Option<String>>,
    /// Stop handles of running desktop turns, by turn id.
    ai_turns: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    /// Bumped on every terminal start so a previous shell's reader thread goes quiet.
    terminal_gen: Arc<AtomicU64>,
}

impl AppState {
    pub fn cleanup(&self) {
        if let Ok(mut lock) = self.record_child.lock() {
            if let Some(mut child) = lock.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        voice::stop();
        if let Ok(mut lock) = self.terminal_child.lock() {
            if let Some(mut child) = lock.take() {
                let _ = child.kill();
            }
        }
        if let Ok(mut lock) = self.pull_abort_sender.lock() {
            if let Some(tx) = lock.take() {
                let _ = tx.send(true);
            }
        }
        if let Ok(mut turns) = self.ai_turns.lock() {
            for (_, tx) in turns.drain() {
                let _ = tx.send(true);
            }
        }
    }
}

/// Shared HTTP client (connection reuse). Callers set per-request timeouts.
pub(crate) fn http() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("failed to build HTTP client")
    });
    &CLIENT
}

/// Decodes the longest valid UTF-8 prefix of `pending`, keeping an incomplete trailing
/// sequence for the next read so multi-byte characters split across reads stay intact.
pub(crate) fn take_utf8(pending: &mut Vec<u8>) -> String {
    let valid = match std::str::from_utf8(pending) {
        Ok(_) => pending.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => pending.len(),
    };
    let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
    pending.drain(..valid);
    text
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceInfo {
    pub id: String,
    pub name: String,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub name: String,
    pub display_name: String,
    pub size: Option<u64>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
    pub family: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaModelDetails {
    parameter_size: Option<String>,
    quantization_level: Option<String>,
    family: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaModelItem {
    name: String,
    size: Option<u64>,
    details: Option<OllamaModelDetails>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    models: Option<Vec<OllamaModelItem>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInstallProgress {
    pub model: String,
    pub status: String,
    pub digest: Option<String>,
    pub completed: Option<u64>,
    pub total: Option<u64>,
    pub percent: Option<f64>,
    pub done: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaSystemStatus {
    pub is_online: bool,
    pub version: Option<String>,
    pub installed_count: usize,
    pub total_size_bytes: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalContext {
    pub user_profile: String,
    pub agent_memory: String,
    pub soul_directives: String,
    pub user_facts: Vec<String>,
    pub memory_facts: Vec<String>,
    pub updated_at: String,
    pub path: String,
}

// -------------------------------------------------------------
// 1. Personal Context & Knowledge Commands
// -------------------------------------------------------------

#[tauri::command]
fn get_personal_context() -> Result<PersonalContext, String> {
    learning::init_memories_if_missing();
    let user_profile = learning::read_user_profile();
    let agent_memory = learning::read_agent_memory();
    // The same persona the agent actually uses.
    let soul_directives = agent::base_persona();

    let user_facts = learning::parse_facts_from_markdown(&user_profile);
    let memory_facts = learning::parse_facts_from_markdown(&agent_memory);
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    Ok(PersonalContext {
        user_profile,
        agent_memory,
        soul_directives,
        user_facts,
        memory_facts,
        updated_at: now,
        path: learning::get_user_profile_path().to_string_lossy().to_string(),
    })
}

#[tauri::command]
fn save_personal_context(app: AppHandle, user_profile: Option<String>, agent_memory: Option<String>) -> Result<(), String> {
    learning::init_memories_if_missing();
    // Only the file being edited is written, so the other one can't be clobbered with a stale copy.
    if let Some(profile) = user_profile {
        learning::write_memory_file(&learning::get_user_profile_path(), &profile).map_err(|e| format!("Failed to write USER.md: {e}"))?;
    }
    if let Some(mem) = agent_memory {
        learning::write_memory_file(&learning::get_agent_memory_path(), &mem).map_err(|e| format!("Failed to write MEMORY.md: {e}"))?;
    }

    let _ = app.emit("context-updated", ());
    Ok(())
}

#[tauri::command]
fn add_personal_fact(app: AppHandle, fact: String, target: Option<String>) -> Result<Vec<String>, String> {
    let t = target.unwrap_or_else(|| "user".to_string());
    learning::append_fact(&app, &fact, &t)
}

#[tauri::command]
fn delete_personal_fact(app: AppHandle, index: usize, target: Option<String>, fact: Option<String>) -> Result<Vec<String>, String> {
    let t = target.unwrap_or_else(|| "user".to_string());
    match fact {
        // The text identifies the entry even if the list changed since the UI rendered it.
        Some(f) => learning::delete_fact_by_text(&app, &f, &t),
        None => learning::delete_fact_by_index(&app, index, &t),
    }
}

#[tauri::command]
fn learn_rule(app: AppHandle, rule: String, target: Option<String>) -> Result<Vec<String>, String> {
    let t = target.unwrap_or_else(|| "memory".to_string());
    let clean = rule.trim();
    let facts = learning::append_fact(&app, clean, &t)?;

    let _ = app.emit(
        "context-learned",
        learning::LearnedFactEvent {
            fact: clean.to_string(),
            target: t,
            category: "explicit".to_string(),
        },
    );

    Ok(facts)
}

// -------------------------------------------------------------
// 2. Cross-Session Memory Persistence Commands
// -------------------------------------------------------------

#[tauri::command]
fn save_chat_session(session_id: String, title: Option<String>, messages: Vec<ChatMessage>) -> Result<String, String> {
    session::save_session(session_id, title, messages)
}

#[tauri::command]
fn load_chat_session(session_id: String) -> Result<session::ChatSession, String> {
    session::load_session(&session_id)
}

#[tauri::command]
fn list_chat_sessions() -> Result<Vec<session::SessionSummary>, String> {
    session::list_sessions()
}

#[tauri::command]
fn get_latest_chat_session() -> Result<Option<session::ChatSession>, String> {
    session::get_latest_session()
}

#[tauri::command]
fn delete_chat_session(session_id: String) -> Result<(), String> {
    session::delete_session(&session_id)
}

// -------------------------------------------------------------
// 3. Dispatch & Tool Execution Commands
// -------------------------------------------------------------

#[tauri::command]
fn propose_dispatch(tool_name: String, task: String, directory: Option<String>) -> Result<dispatch::ToolProposal, String> {
    let target_dir = dispatch::resolve_directory(directory)?;
    let rules = dispatch::collect_rules_for_dispatch();

    let proposal = dispatch::ToolProposal {
        call_id: format!("call_{}", uuid_simple()),
        tool_name,
        task,
        directory: target_dir.to_string_lossy().to_string(),
        injected_rules: rules,
    };
    dispatch::register_proposal(&proposal);
    Ok(proposal)
}

/// Runs a previously proposed dispatch. The tool, task and directory come from
/// the stored proposal; the proposal can be executed only once.
#[tauri::command]
async fn execute_dispatch(app: AppHandle, call_id: String) -> Result<dispatch::DispatchResult, String> {
    let proposal = dispatch::take_proposal(&call_id)?;
    let result = dispatch::execute_dispatch_tool(
        Some(app),
        &proposal.tool_name,
        proposal.task.clone(),
        PathBuf::from(&proposal.directory),
    )
    .await;

    match result {
        Ok(out) => Ok(dispatch::DispatchResult {
            call_id,
            tool_name: proposal.tool_name,
            success: true,
            output: out,
            error: None,
        }),
        Err(err) => Ok(dispatch::DispatchResult {
            call_id,
            tool_name: proposal.tool_name,
            success: false,
            output: String::new(),
            error: Some(err),
        }),
    }
}

#[tauri::command]
fn get_dispatch_rules() -> Vec<String> {
    dispatch::collect_rules_for_dispatch()
}

/// Starts an approved dispatch in the background (Agents view).
#[tauri::command]
fn start_dispatch(app: AppHandle, call_id: String) -> Result<String, String> {
    let proposal = dispatch::take_proposal(&call_id)?;
    dispatch::spawn_job(Some(app), proposal.tool_name, proposal.task, PathBuf::from(proposal.directory))
}

#[tauri::command]
fn dispatch_jobs() -> Vec<dispatch::DispatchJob> {
    dispatch::recent_jobs(15)
}

#[tauri::command]
fn dispatch_job_log(id: String) -> Vec<String> {
    dispatch::job_log(&id)
}

#[tauri::command]
fn cancel_dispatch_job(id: String) -> bool {
    dispatch::cancel_job(&id)
}

pub(crate) fn uuid_simple() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = chrono::Local::now().timestamp_nanos_opt().unwrap_or_default();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{:x}{:x}", nanos, n)
}

// -------------------------------------------------------------
// 4. Cron & Scheduled Notifications Commands
// -------------------------------------------------------------

#[tauri::command]
fn get_cron_config() -> cron::CronConfig {
    cron::load_cron_config()
}

#[tauri::command]
fn save_cron_config(config: cron::CronConfig) -> Result<(), String> {
    let _guard = cron::lock_config();
    cron::save_cron_config(&config)
}

/// `when` is "every" (uses interval_minutes), "daily" (uses at = "HH:MM") or "once" (uses at).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn add_cron_job(
    name: String,
    prompt: String,
    interval_minutes: u64,
    deliver_discord: bool,
    kind: Option<String>,
    when: Option<String>,
    at: Option<String>,
    deliver_desktop: Option<bool>,
    speak: Option<bool>,
) -> Result<Vec<cron::CronJob>, String> {
    let timing = match when.as_deref().unwrap_or("every") {
        "daily" => cron::Timing::Daily(cron::parse_hhmm(at.as_deref().unwrap_or("08:30"))?),
        "once" => cron::Timing::Once(cron::parse_at(at.as_deref().ok_or("Pick a time")?)?),
        _ => cron::Timing::Every(interval_minutes.max(1)),
    };
    let mut deliver = Vec::new();
    if deliver_discord {
        deliver.push("discord".to_string());
    }
    if deliver_desktop.unwrap_or(true) {
        deliver.push("desktop".to_string());
    }
    if speak.unwrap_or(false) {
        deliver.push("speak".to_string());
    }
    if deliver.is_empty() {
        deliver.push("desktop".to_string());
    }
    cron::create_job(&name, kind.as_deref().unwrap_or("prompt"), &prompt, timing, &deliver)?;
    Ok(cron::load_cron_config().jobs)
}

#[tauri::command]
fn delete_cron_job(id: String) -> Result<Vec<cron::CronJob>, String> {
    let _guard = cron::lock_config();
    let mut config = cron::load_cron_config();
    config.jobs.retain(|j| j.id != id);
    cron::save_cron_config(&config)?;
    Ok(config.jobs)
}

#[tauri::command]
fn toggle_cron_job(id: String, enabled: bool) -> Result<Vec<cron::CronJob>, String> {
    let _guard = cron::lock_config();
    let mut config = cron::load_cron_config();
    if let Some(j) = config.jobs.iter_mut().find(|j| j.id == id) {
        j.enabled = enabled;
    }
    cron::save_cron_config(&config)?;
    Ok(config.jobs)
}

#[tauri::command]
async fn run_cron_job_now(app: AppHandle, id: String) -> Result<String, String> {
    let config = cron::load_cron_config();
    let job = config.jobs.iter().find(|j| j.id == id).ok_or("Job not found")?.clone();
    cron::run_job(&app, &job).await
}

/// Sets only the webhook URL, so a stale copy of the jobs list can't overwrite newer job state.
#[tauri::command]
fn set_discord_webhook(url: Option<String>) -> Result<(), String> {
    let _guard = cron::lock_config();
    let mut config = cron::load_cron_config();
    config.discord_webhook_url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    cron::save_cron_config(&config)
}

#[tauri::command]
async fn test_discord_webhook(webhook_url: String) -> Result<String, String> {
    cron::send_discord_notification(
        &webhook_url,
        "Toby Bot connected successfully! Notifications and scheduled briefing dispatches are active.",
        "System Test",
    )
    .await?;
    Ok("Discord test notification sent successfully!".to_string())
}

// -------------------------------------------------------------
// 5. Model Management Commands
// -------------------------------------------------------------

#[tauri::command]
async fn get_models() -> Result<Vec<ModelInfo>, String> {
    let mut model_list = Vec::new();

    // An error (rather than a placeholder list) lets the UI keep the user's saved model while Ollama is down.
    let res = http()
        .get("http://localhost:11434/api/tags")
        .timeout(std::time::Duration::from_secs(4))
        .send()
        .await
        .map_err(|e| format!("Ollama is not reachable: {e}"))?;
    {
        if res.status().is_success() {
            if let Ok(parsed) = res.json::<OllamaTagsResponse>().await {
                if let Some(models) = parsed.models {
                    for m in models {
                        let param = m.details.as_ref().and_then(|d| d.parameter_size.clone());
                        let quant = m.details.as_ref().and_then(|d| d.quantization_level.clone());
                        let fam = m.details.as_ref().and_then(|d| d.family.clone());

                        let display_name = if m.name == "gemma4:e4b" || m.name.contains("gemma4:e4b") {
                            "Gemma 4 e4b".to_string()
                        } else if m.name == "gemma4:26b" || m.name.contains("gemma4:26b") {
                            "Gemma 4 26b".to_string()
                        } else {
                            let short_name = m.name.rsplit('/').next().unwrap_or(&m.name);
                            if let Some(ref p) = param {
                                format!("{short_name} ({p})")
                            } else {
                                short_name.to_string()
                            }
                        };

                        model_list.push(ModelInfo {
                            name: m.name,
                            display_name,
                            size: m.size,
                            parameter_size: param,
                            quantization: quant,
                            family: fam,
                        });
                    }
                }
            }
        }
    }

    Ok(model_list)
}

#[tauri::command]
async fn uninstall_model(model: String) -> Result<String, String> {
    let clean_model = model.trim().to_string();
    if clean_model.is_empty() {
        return Err("Model name cannot be empty".to_string());
    }

    let timeout = std::time::Duration::from_secs(30);
    let unload_payload = serde_json::json!({
        "model": clean_model,
        "keep_alive": 0
    });
    let _ = http()
        .post("http://localhost:11434/api/generate")
        .json(&unload_payload)
        .timeout(timeout)
        .send()
        .await;

    let delete_payload = serde_json::json!({
        "model": clean_model
    });
    let res = http()
        .delete("http://localhost:11434/api/delete")
        .json(&delete_payload)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| format!("Failed to reach Ollama delete service: {e}"))?;

    if res.status().is_success() {
        Ok(format!("Model '{clean_model}' uninstalled successfully from system."))
    } else {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        Err(format!("Ollama delete error (HTTP {status}): {body}"))
    }
}

#[tauri::command]
async fn install_model(app: AppHandle, state: State<'_, AppState>, model: String) -> Result<String, String> {
    let clean_model = model.trim().to_string();
    if clean_model.is_empty() {
        return Err("Model name cannot be empty".to_string());
    }

    {
        let mut in_prog = state.pull_in_progress.lock().map_err(|e| e.to_string())?;
        if let Some(ref existing) = *in_prog {
            return Err(format!("An installation for '{existing}' is already in progress."));
        }
        *in_prog = Some(clean_model.clone());
    }

    let (tx, mut rx) = tokio::sync::watch::channel(false);
    {
        if let Ok(mut lock) = state.pull_abort_sender.lock() {
            *lock = Some(tx);
        }
    }

    let payload = serde_json::json!({
        "model": clean_model,
        "stream": true
    });

    let res_result = http()
        .post("http://localhost:11434/api/pull")
        .json(&payload)
        .timeout(std::time::Duration::from_secs(6 * 3600))
        .send()
        .await;

    let mut res = match res_result {
        Ok(r) => {
            if !r.status().is_success() {
                let err_text = r.text().await.unwrap_or_else(|_| "Failed to initiate pull".to_string());
                if let Ok(mut lock) = state.pull_in_progress.lock() {
                    *lock = None;
                }
                if let Ok(mut lock) = state.pull_abort_sender.lock() {
                    *lock = None;
                }
                let _ = app.emit(
                    "model-install-progress",
                    ModelInstallProgress {
                        model: clean_model.clone(),
                        status: "Error".to_string(),
                        digest: None,
                        completed: None,
                        total: None,
                        percent: None,
                        done: true,
                        error: Some(err_text.clone()),
                    },
                );
                return Err(err_text);
            }
            r
        }
        Err(e) => {
            if let Ok(mut lock) = state.pull_in_progress.lock() {
                *lock = None;
            }
            if let Ok(mut lock) = state.pull_abort_sender.lock() {
                *lock = None;
            }
            let err_msg = format!("Could not reach Ollama: {e}");
            let _ = app.emit(
                "model-install-progress",
                ModelInstallProgress {
                    model: clean_model.clone(),
                    status: "Error".to_string(),
                    digest: None,
                    completed: None,
                    total: None,
                    percent: None,
                    done: true,
                    error: Some(err_msg.clone()),
                },
            );
            return Err(err_msg);
        }
    };

    let mut buffer: Vec<u8> = Vec::new();
    let mut last_percent: Option<f64> = None;
    let mut is_completed = false;

    loop {
        tokio::select! {
            _ = rx.changed() => {
                if *rx.borrow() {
                    if let Ok(mut lock) = state.pull_in_progress.lock() { *lock = None; }
                    if let Ok(mut lock) = state.pull_abort_sender.lock() { *lock = None; }
                    let _ = app.emit("model-install-progress", ModelInstallProgress {
                        model: clean_model.clone(),
                        status: "Cancelled".to_string(),
                        digest: None,
                        completed: None,
                        total: None,
                        percent: None,
                        done: true,
                        error: Some("Installation cancelled by user".to_string()),
                    });
                    return Err("Installation cancelled by user".to_string());
                }
            }
            chunk_result = res.chunk() => {
                match chunk_result {
                    Ok(Some(chunk)) => {
                        buffer.extend_from_slice(&chunk);

                        while let Some(pos) = buffer.iter().position(|b| *b == b'\n') {
                            let raw: Vec<u8> = buffer.drain(..=pos).collect();
                            let line = String::from_utf8_lossy(&raw).trim().to_string();

                            if line.is_empty() {
                                continue;
                            }

                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) {
                                if let Some(err_val) = val.get("error").and_then(|v| v.as_str()) {
                                    if let Ok(mut lock) = state.pull_in_progress.lock() { *lock = None; }
                                    if let Ok(mut lock) = state.pull_abort_sender.lock() { *lock = None; }
                                    let _ = app.emit("model-install-progress", ModelInstallProgress {
                                        model: clean_model.clone(),
                                        status: "Error".to_string(),
                                        digest: None,
                                        completed: None,
                                        total: None,
                                        percent: None,
                                        done: true,
                                        error: Some(err_val.to_string()),
                                    });
                                    return Err(err_val.to_string());
                                }

                                let status = val.get("status").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                let digest = val.get("digest").and_then(|v| v.as_str()).map(|s| s.to_string());
                                let completed = val.get("completed").and_then(|v| v.as_u64());
                                let total = val.get("total").and_then(|v| v.as_u64());

                                let percent = match (completed, total) {
                                    (Some(c), Some(t)) if t > 0 => {
                                        let p = ((c as f64 / t as f64) * 100.0 * 10.0).round() / 10.0;
                                        Some(p)
                                    }
                                    _ => None,
                                };

                                if status == "success" {
                                    is_completed = true;
                                    let _ = app.emit("model-install-progress", ModelInstallProgress {
                                        model: clean_model.clone(),
                                        status: "Installation complete".to_string(),
                                        digest,
                                        completed,
                                        total,
                                        percent: Some(100.0),
                                        done: true,
                                        error: None,
                                    });
                                    break;
                                }

                                if percent != last_percent || digest.is_none() {
                                    last_percent = percent;
                                    let _ = app.emit("model-install-progress", ModelInstallProgress {
                                        model: clean_model.clone(),
                                        status,
                                        digest,
                                        completed,
                                        total,
                                        percent,
                                        done: false,
                                        error: None,
                                    });
                                }
                            }
                        }
                        if is_completed {
                            break;
                        }
                    }
                    Ok(None) => {
                        if !is_completed {
                            // The stream ended without Ollama's "success": the download is incomplete.
                            if let Ok(mut lock) = state.pull_in_progress.lock() { *lock = None; }
                            if let Ok(mut lock) = state.pull_abort_sender.lock() { *lock = None; }
                            let err_msg = "Ollama closed the download before it finished".to_string();
                            let _ = app.emit("model-install-progress", ModelInstallProgress {
                                model: clean_model.clone(),
                                status: "Interrupted".to_string(),
                                digest: None,
                                completed: None,
                                total: None,
                                percent: None,
                                done: true,
                                error: Some(err_msg.clone()),
                            });
                            return Err(err_msg);
                        }
                        break;
                    }
                    Err(e) => {
                        if let Ok(mut lock) = state.pull_in_progress.lock() { *lock = None; }
                        if let Ok(mut lock) = state.pull_abort_sender.lock() { *lock = None; }
                        let err_msg = format!("Download interrupted: {e}");
                        let _ = app.emit("model-install-progress", ModelInstallProgress {
                            model: clean_model.clone(),
                            status: "Interrupted".to_string(),
                            digest: None,
                            completed: None,
                            total: None,
                            percent: None,
                            done: true,
                            error: Some(err_msg.clone()),
                        });
                        return Err(err_msg);
                    }
                }
            }
        }
    }

    if let Ok(mut lock) = state.pull_in_progress.lock() {
        *lock = None;
    }
    if let Ok(mut lock) = state.pull_abort_sender.lock() {
        *lock = None;
    }

    Ok(format!("Model '{clean_model}' installed successfully."))
}

#[tauri::command]
async fn cancel_install_model(state: State<'_, AppState>) -> Result<String, String> {
    let mut sender_opt = None;
    if let Ok(mut lock) = state.pull_abort_sender.lock() {
        sender_opt = lock.take();
    }
    if let Some(sender) = sender_opt {
        let _ = sender.send(true);
        if let Ok(mut lock) = state.pull_in_progress.lock() {
            *lock = None;
        }
        Ok("Model installation cancelled".to_string())
    } else {
        Err("No active model installation to cancel".to_string())
    }
}

#[tauri::command]
async fn get_install_status(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let lock = state.pull_in_progress.lock().map_err(|e| e.to_string())?;
    Ok(lock.clone())
}

#[tauri::command]
async fn check_ollama_status() -> Result<OllamaSystemStatus, String> {
    let timeout = std::time::Duration::from_secs(3);
    let version_res = http().get("http://localhost:11434/api/version").timeout(timeout).send().await;
    let mut version = None;
    if let Ok(res) = version_res {
        if res.status().is_success() {
            if let Ok(v_json) = res.json::<serde_json::Value>().await {
                version = v_json.get("version").and_then(|v| v.as_str()).map(|s| s.to_string());
            }
        }
    }

    let tags_res = http().get("http://localhost:11434/api/tags").timeout(timeout).send().await;
    match tags_res {
        Ok(res) if res.status().is_success() => {
            if let Ok(parsed) = res.json::<OllamaTagsResponse>().await {
                let models = parsed.models.unwrap_or_default();
                let count = models.len();
                let total_size = models.iter().filter_map(|m| m.size).sum();
                Ok(OllamaSystemStatus {
                    is_online: true,
                    version,
                    installed_count: count,
                    total_size_bytes: total_size,
                    error: None,
                })
            } else {
                Ok(OllamaSystemStatus {
                    is_online: true,
                    version,
                    installed_count: 0,
                    total_size_bytes: 0,
                    error: None,
                })
            }
        }
        Ok(res) => Ok(OllamaSystemStatus {
            is_online: false,
            version: None,
            installed_count: 0,
            total_size_bytes: 0,
            error: Some(format!("Ollama HTTP {}", res.status())),
        }),
        Err(e) => Ok(OllamaSystemStatus {
            is_online: false,
            version: None,
            installed_count: 0,
            total_size_bytes: 0,
            error: Some(format!("Cannot connect to Ollama (http://localhost:11434): {e}")),
        }),
    }
}

#[tauri::command]
async fn switch_model(old_model: Option<String>, new_model: String) -> Result<String, String> {
    if let Some(old) = old_model {
        if !old.is_empty() && old != new_model {
            let unload_payload = serde_json::json!({
                "model": old,
                "keep_alive": 0
            });
            let _ = http()
                .post("http://localhost:11434/api/generate")
                .json(&unload_payload)
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await;
        }
    }

    // Warm up with the same context size and keep-alive as chat turns; a different num_ctx
    // would make Ollama reload the model on the first real message.
    let warm_payload = serde_json::json!({
        "model": new_model,
        "keep_alive": agent::KEEP_ALIVE,
        "options": { "num_ctx": settings::get().num_ctx }
    });
    let _ = http()
        .post("http://localhost:11434/api/generate")
        .json(&warm_payload)
        .timeout(std::time::Duration::from_secs(180))
        .send()
        .await;

    let follows = set_active_model(new_model.clone()).await.unwrap_or(false);
    Ok(if follows {
        format!("Model switched to {new_model} and pre-warmed in VRAM")
    } else {
        format!("Model switched to {new_model} for this chat. It can't use tools, so Discord and schedules keep the previous model.")
    })
}

#[tauri::command]
fn stop_response(state: State<'_, AppState>, turn_id: Option<String>) -> Result<bool, String> {
    let turns = state.ai_turns.lock().map_err(|e| e.to_string())?;
    let mut stopped = false;
    for (id, tx) in turns.iter() {
        if turn_id.as_deref().is_none_or(|t| t == id) {
            stopped |= tx.send(true).is_ok();
        }
    }
    Ok(stopped)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn ask_ai(
    app: AppHandle,
    state: State<'_, AppState>,
    messages: Vec<ChatMessage>,
    model: Option<String>,
    incognito: Option<bool>,
    images: Option<Vec<String>>,
    use_tools: Option<bool>,
    turn_id: Option<String>,
    learn: Option<bool>,
) -> Result<agent::TurnResult, String> {
    let is_incognito = incognito.unwrap_or(false);
    let learn = learn.unwrap_or(true) && !is_incognito;
    let turn_id = turn_id.filter(|t| !t.is_empty()).unwrap_or_else(uuid_simple);
    let (abort_tx, abort_rx) = tokio::sync::watch::channel(false);
    if let Ok(mut turns) = state.ai_turns.lock() {
        turns.insert(turn_id.clone(), abort_tx);
    }

    let chosen_model = match model {
        Some(ref m) if !m.trim().is_empty() => m.trim().to_string(),
        _ => settings::get().model,
    };

    let last_user = messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.content.clone())
        .unwrap_or_default();
    // Explicit facts ("my name is…", "always use…") are saved before the reply (never in incognito).
    if learn && !last_user.is_empty() {
        learning::pre_extract_immediate_facts(&app, &last_user);
    }

    let observer = Arc::new(agent::DesktopObserver {
        app: app.clone(),
        turn_id: turn_id.clone(),
    });
    let opts = agent::TurnOptions {
        model: chosen_model.clone(),
        incognito: is_incognito,
        surface: agent::Surface::Desktop,
        toolset: tools::Toolset::Full,
        tools_enabled: use_tools.unwrap_or(true),
        images: images.unwrap_or_default(),
        abort: abort_rx,
        ide: None,
    };
    let result = agent::run_turn(&app, &messages, opts, observer).await;

    // Only this turn's handle is removed; a newer turn stays stoppable.
    if let Ok(mut turns) = state.ai_turns.lock() {
        turns.remove(&turn_id);
    }
    let result = result?;
    let payload = serde_json::json!({ "turn": turn_id, "reply": result.reply });
    let _ = app.emit(if result.aborted { "ai-aborted" } else { "ai-done" }, payload);

    if learn && !result.aborted && !last_user.is_empty() {
        let app_handle = app.clone();
        let reply_copy = result.reply.clone();
        tokio::spawn(async move {
            learning::process_conversation_learning(app_handle, last_user, reply_copy, chosen_model).await;
        });
    }
    Ok(result)
}

#[tauri::command]
fn resolve_approval(id: String, decision: agent::Decision, reason: Option<String>) -> bool {
    agent::resolve_approval(&id, decision, reason)
}

/// Reverts a change Toby Bot made. Reverting is feedback too: the change wasn't wanted.
#[tauri::command]
fn revert_change(app: AppHandle, id: String, reason: Option<String>) -> Result<String, String> {
    // Toby Bot's version is what's on disk now; read it before restoring the original.
    let snapshot = tools::checkpoint_snapshot(&id).map(|(path, original)| {
        let changed = std::fs::read_to_string(&path).unwrap_or_default();
        (path, original, changed)
    });
    let result = tools::revert_checkpoint(&id)?;
    if let Some((path, original, changed)) = snapshot {
        let (before, proposed) = feedback::changed_region(&original, &changed);
        if !proposed.is_empty() || !before.is_empty() {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            feedback::record(
                &app,
                feedback::FeedbackEvent {
                    lang: feedback::section_for(Some(&name), None),
                    kind: "reverted".into(),
                    file: tools::display_path(&path),
                    before,
                    proposed,
                    reason: reason.unwrap_or_default(),
                    ..Default::default()
                },
                None,
            );
        }
    }
    Ok(result)
}

#[tauri::command]
async fn model_capabilities(model: String) -> Vec<String> {
    agent::model_capabilities(&model).await
}

/// Files a quick thought (task, reminder or memory) in the background.
#[tauri::command]
async fn quick_capture(app: AppHandle, text: String) -> Result<String, String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Nothing to capture".into());
    }
    let reply = agent::run_background(&app, &text, tools::Toolset::Capture).await;
    let (title, body) = match &reply {
        Ok(r) => ("Captured", if r.trim().is_empty() { text.clone() } else { r.clone() }),
        Err(e) => ("Capture failed", e.clone()),
    };
    cron::send_desktop_notification(title, &body);
    let _ = app.emit("tasks-updated", ());
    let _ = app.emit("toby-notice", serde_json::json!({ "title": title, "body": body }));
    reply
}

// -------------------------------------------------------------
// 6b. Settings, Tasks, Focus, Library & Discord Commands
// -------------------------------------------------------------

const TOKEN_MASK: &str = "••••••••";

#[tauri::command]
fn get_settings() -> settings::Settings {
    let mut s = settings::get();
    if !s.discord.token.is_empty() {
        s.discord.token = TOKEN_MASK.to_string();
    }
    s
}

#[tauri::command]
fn save_settings(app: AppHandle, mut new: settings::Settings) -> Result<settings::Settings, String> {
    let mut reconnect = false;
    // Merged under the settings lock so a concurrent update (e.g. "Always allow") isn't lost.
    settings::update(|old| {
        if new.discord.token == TOKEN_MASK {
            new.discord.token = old.discord.token.clone();
        }
        // Pairing is only changed through the pairing commands.
        new.discord.owner_id = old.discord.owner_id.clone();
        new.discord.owner_name = old.discord.owner_name.clone();
        new.num_ctx = new.num_ctx.clamp(2048, 131072);
        reconnect = new.discord.enabled != old.discord.enabled || new.discord.token != old.discord.token;
        *old = new;
    })?;
    if reconnect {
        tauri::async_runtime::spawn(discord::restart(app));
    }
    Ok(get_settings())
}

/// Discord, schedules and quick capture follow the desktop model, but only when it can use tools.
#[tauri::command]
async fn set_active_model(model: String) -> Result<bool, String> {
    let caps = agent::model_capabilities(&model).await;
    if !caps.iter().any(|c| c == "tools") {
        return Ok(false);
    }
    settings::update(|s| s.model = model)?;
    Ok(true)
}

#[tauri::command]
fn tasks_list() -> Vec<tasks::Task> {
    tasks::load()
}

#[tauri::command]
fn task_add(title: String, due: Option<String>, parent: Option<String>) -> Result<tasks::Task, String> {
    tasks::add(&title, None, due.as_deref(), parent.as_deref())
}

#[tauri::command]
fn task_update(
    id: String,
    title: Option<String>,
    status: Option<String>,
    due: Option<String>,
    notes: Option<String>,
) -> Result<tasks::Task, String> {
    tasks::update(
        &id,
        tasks::TaskPatch {
            title: title.as_deref(),
            notes: notes.as_deref(),
            status: status.as_deref(),
            due: due.as_deref(),
        },
    )
}

#[tauri::command]
fn task_remove(id: String) -> Result<(), String> {
    tasks::remove(&id).map(|_| ())
}

#[tauri::command]
fn tasks_clear_done() -> Result<usize, String> {
    tasks::clear_done()
}

#[tauri::command]
fn focus_start(app: AppHandle, task: String, minutes: u64, checkin_minutes: u64) -> Result<String, String> {
    focus::start(&app, task, minutes, checkin_minutes)
}

#[tauri::command]
fn focus_stop(app: AppHandle) -> String {
    focus::stop(&app)
}

#[tauri::command]
fn focus_status() -> Option<focus::FocusState> {
    focus::current()
}

#[tauri::command]
fn library_status() -> library::LibraryStatus {
    library::status()
}

#[tauri::command]
async fn library_reindex() -> Result<library::LibraryStatus, String> {
    library::reindex().await
}

#[tauri::command]
fn discord_status() -> discord::DiscordStatus {
    discord::status()
}

#[tauri::command]
async fn discord_connect(app: AppHandle) -> Result<(), String> {
    settings::update(|s| s.discord.enabled = true)?;
    discord::restart(app).await;
    Ok(())
}

#[tauri::command]
async fn discord_disconnect(app: AppHandle) -> Result<(), String> {
    settings::update(|s| s.discord.enabled = false)?;
    discord::stop(&app).await;
    Ok(())
}

#[tauri::command]
fn discord_pair_requests() -> Vec<discord::PairRequest> {
    discord::pair_requests()
}

#[tauri::command]
async fn discord_approve_pair(app: AppHandle, user_id: String) -> Result<(), String> {
    discord::approve_pairing(&app, &user_id).await
}

#[tauri::command]
fn discord_unpair() -> Result<(), String> {
    discord::unpair()
}

#[tauri::command]
fn discord_invite_url() -> Option<String> {
    discord::invite_url(&settings::get().discord.token)
}

#[tauri::command]
async fn discord_test() -> Result<(), String> {
    discord::dm_owner("Test from Toby Bot. Notifications will arrive here.").await
}

#[tauri::command]
fn capture_command() -> String {
    std::env::current_exe()
        .map(|p| format!("'{}' --capture", p.display().to_string().replace('\'', r"'\''")))
        .unwrap_or_else(|_| "desktop-app --capture".into())
}

#[tauri::command]
fn open_capture_window(app: AppHandle) -> Result<(), String> {
    show_capture(&app)
}

/// Opens the library folder or a Discord URL in the user's default app.
#[tauri::command]
fn open_link(target: String) -> Result<(), String> {
    let arg = if target == "library" {
        library::library_dir().to_string_lossy().to_string()
    } else if target.starts_with("https://discord.com/") {
        target
    } else {
        return Err("Unsupported link".into());
    };
    Command::new("xdg-open").arg(arg).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn close_capture_window(app: AppHandle) {
    if let Some(w) = app.get_webview_window("capture") {
        let _ = w.hide();
    }
}

#[tauri::command]
async fn start_ollama() -> Result<(), String> {
    ollama::ensure_running().await
}

/// A typed command that needs no model, or None to send the text to the model.
#[tauri::command]
async fn instant_command(app: AppHandle, text: String) -> Option<String> {
    instant::run(&app, &text).await
}

#[tauri::command]
fn open_web_link(url: String) -> Result<(), String> {
    desktop::open_web(&url)
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

fn show_capture(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("capture") {
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit("capture-reset", ());
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(app, "capture", tauri::WebviewUrl::App("capture.html".into()))
        .title("Quick capture")
        .inner_size(560.0, 64.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .center()
        .focused(true)
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

// -------------------------------------------------------------
// 7. TTS & Audio Playback Commands
// -------------------------------------------------------------

#[tauri::command]
fn get_voices() -> Vec<VoiceInfo> {
    vec![
        VoiceInfo {
            id: "af_heart".into(),
            name: "Heart (US Female - Default)".into(),
            category: "US Female".into(),
        },
        VoiceInfo {
            id: "af_bella".into(),
            name: "Bella (US Female)".into(),
            category: "US Female".into(),
        },
        VoiceInfo {
            id: "af_nicole".into(),
            name: "Nicole (US Female)".into(),
            category: "US Female".into(),
        },
        VoiceInfo {
            id: "af_sarah".into(),
            name: "Sarah (US Female)".into(),
            category: "US Female".into(),
        },
        VoiceInfo {
            id: "af_sky".into(),
            name: "Sky (US Female)".into(),
            category: "US Female".into(),
        },
        VoiceInfo {
            id: "af_alloy".into(),
            name: "Alloy (US Female)".into(),
            category: "US Female".into(),
        },
        VoiceInfo {
            id: "af_jessica".into(),
            name: "Jessica (US Female)".into(),
            category: "US Female".into(),
        },
        VoiceInfo {
            id: "am_adam".into(),
            name: "Adam (US Male)".into(),
            category: "US Male".into(),
        },
        VoiceInfo {
            id: "am_michael".into(),
            name: "Michael (US Male)".into(),
            category: "US Male".into(),
        },
        VoiceInfo {
            id: "am_echo".into(),
            name: "Echo (US Male)".into(),
            category: "US Male".into(),
        },
        VoiceInfo {
            id: "am_eric".into(),
            name: "Eric (US Male)".into(),
            category: "US Male".into(),
        },
        VoiceInfo {
            id: "am_fenrir".into(),
            name: "Fenrir (US Male)".into(),
            category: "US Male".into(),
        },
        VoiceInfo {
            id: "am_liam".into(),
            name: "Liam (US Male)".into(),
            category: "US Male".into(),
        },
        VoiceInfo {
            id: "am_onyx".into(),
            name: "Onyx (US Male)".into(),
            category: "US Male".into(),
        },
        VoiceInfo {
            id: "bf_alice".into(),
            name: "Alice (British Female)".into(),
            category: "British Female".into(),
        },
        VoiceInfo {
            id: "bf_emma".into(),
            name: "Emma (British Female)".into(),
            category: "British Female".into(),
        },
        VoiceInfo {
            id: "bf_isabella".into(),
            name: "Isabella (British Female)".into(),
            category: "British Female".into(),
        },
        VoiceInfo {
            id: "bf_lily".into(),
            name: "Lily (British Female)".into(),
            category: "British Female".into(),
        },
        VoiceInfo {
            id: "bm_daniel".into(),
            name: "Daniel (British Male)".into(),
            category: "British Male".into(),
        },
        VoiceInfo {
            id: "bm_fable".into(),
            name: "Fable (British Male)".into(),
            category: "British Male".into(),
        },
        VoiceInfo {
            id: "bm_george".into(),
            name: "George (British Male)".into(),
            category: "British Male".into(),
        },
        VoiceInfo {
            id: "bm_lewis".into(),
            name: "Lewis (British Male)".into(),
            category: "British Male".into(),
        },
    ]
}

#[tauri::command]
fn start_recording(state: State<'_, AppState>) -> Result<(), String> {
    let mut lock = state.record_child.lock().map_err(|e| e.to_string())?;

    if let Some(mut existing) = lock.take() {
        let _ = existing.kill();
        let _ = existing.wait();
    }

    let mic_wav = "/dev/shm/tobybot-user_mic.wav";
    if Path::new(mic_wav).exists() {
        let _ = std::fs::remove_file(mic_wav);
    }

    let child = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "pulse",
            "-i",
            "default",
            "-ac",
            "1",
            "-ar",
            "16000",
            mic_wav,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to start microphone recording via ffmpeg: {e}"))?;

    *lock = Some(child);
    Ok(())
}

#[tauri::command]
async fn stop_recording(state: State<'_, AppState>) -> Result<String, String> {
    {
        let mut lock = state.record_child.lock().map_err(|e| e.to_string())?;
        if let Some(mut child) = lock.take() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            let _ = child.wait();
        }
    }

    let mic_wav = "/dev/shm/tobybot-user_mic.wav".to_string();
    if !Path::new(&mic_wav).exists() {
        return Err("No recorded audio file found in RAM.".to_string());
    }

    let wav = PathBuf::from(&mic_wav);
    let transcript = tokio::task::spawn_blocking(move || voice::transcribe_wav_blocking(&wav))
        .await
        .map_err(|e| format!("Transcription task failed: {e}"));

    // Scrub the audio from RAM whether or not transcription worked.
    let _ = std::fs::remove_file(mic_wav);
    transcript?
}

#[tauri::command]
fn is_recording(state: State<'_, AppState>) -> bool {
    if let Ok(lock) = state.record_child.lock() {
        lock.is_some()
    } else {
        false
    }
}

#[tauri::command]
fn stop_speaking() -> Result<(), String> {
    voice::stop();
    Ok(())
}

#[tauri::command]
async fn speak_text(text: String, voice: String) -> Result<(), String> {
    if !voice.is_empty() && settings::get().voice != voice {
        let v = voice.clone();
        let _ = settings::update(|s| s.voice = v);
    }
    voice::speak(&text, &voice).await
}

#[tauri::command]
fn purge_incognito_ram() -> Result<(), String> {
    voice::stop();
    if let Ok(entries) = std::fs::read_dir("/dev/shm") {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("tobybot-")
                || name.starts_with("hermes_tts")
                || name.starts_with("hermes_user_mic")
                || name.starts_with("hermes_stt_")
                || name.starts_with("hermes_reply_")
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    attachments::purge_incognito();
    Ok(())
}

// -------------------------------------------------------------
// Attachments, documents & coding feedback
// -------------------------------------------------------------

#[derive(Serialize)]
struct AttachResult {
    name: String,
    attachment: Option<attachments::Attachment>,
    error: Option<String>,
}

/// Files from the picker or drag-and-drop.
#[tauri::command]
async fn attach_paths(paths: Vec<String>, incognito: Option<bool>, vision: Option<bool>) -> Vec<AttachResult> {
    let mut out = Vec::new();
    for p in paths.into_iter().take(10) {
        let name = Path::new(&p)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| p.clone());
        match attachments::ingest_path(Path::new(&p), incognito.unwrap_or(false), vision.unwrap_or(false)).await {
            Ok(a) => out.push(AttachResult {
                name,
                attachment: Some(a),
                error: None,
            }),
            Err(e) => out.push(AttachResult {
                name,
                attachment: None,
                error: Some(e),
            }),
        }
    }
    out
}

/// A pasted file (base64).
#[tauri::command]
async fn attach_bytes(
    name: String,
    data: String,
    mime: Option<String>,
    incognito: Option<bool>,
    vision: Option<bool>,
) -> Result<attachments::Attachment, String> {
    let bytes = attachments::decode_b64(&data)?;
    attachments::ingest_bytes(&name, &bytes, mime.as_deref(), incognito.unwrap_or(false), vision.unwrap_or(false)).await
}

#[tauri::command]
async fn pick_files(app: AppHandle) -> Result<Vec<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_directory(settings::home_dir())
            .blocking_pick_files()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// Opens a file Toby Bot created (a document, an edited file) in the default app.
#[tauri::command]
fn open_file(path: String) -> Result<(), String> {
    let p = tools::resolve_path(&path)?;
    tools::check_readable(&p)?;
    let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    // Never launch anything: only documents and media open this way.
    if !meta.is_file()
        || executable
        || matches!(
            ext.as_str(),
            "desktop" | "sh" | "bash" | "run" | "appimage" | "exe" | "bat" | "cmd" | "jar" | "py" | "pl"
        )
    {
        return Err("Only documents can be opened this way".into());
    }
    tauri_plugin_opener::open_path(&p, None::<&str>).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct SttStatus {
    available: bool,
    model: String,
}

#[tauri::command]
fn stt_status() -> SttStatus {
    SttStatus {
        available: voice::stt_available(),
        model: settings::get().stt_model,
    }
}

#[tauri::command]
async fn stt_download_model() -> Result<String, String> {
    voice::download_model(&settings::get().stt_model).await
}

#[derive(Serialize)]
struct CodingRules {
    sections: Vec<feedback::RuleSection>,
    stats: feedback::FeedbackStats,
    path: String,
}

#[tauri::command]
fn coding_rules() -> CodingRules {
    CodingRules {
        sections: feedback::all_rules(),
        stats: feedback::stats(),
        path: feedback::rules_path().to_string_lossy().to_string(),
    }
}

#[tauri::command]
fn coding_rule_add(app: AppHandle, section: String, rule: String) -> Result<bool, String> {
    let added = feedback::add_rule(&section, &rule)?;
    let _ = app.emit("coding-rules-updated", ());
    Ok(added)
}

#[tauri::command]
fn coding_rule_remove(app: AppHandle, section: String, rule: String) -> Result<(), String> {
    feedback::remove_rule(&section, &rule)?;
    let _ = app.emit("coding-rules-updated", ());
    Ok(())
}

// -------------------------------------------------------------
// Code view
// -------------------------------------------------------------

#[derive(Deserialize)]
struct IdeBuffer {
    id: String,
    name: String,
    path: Option<String>,
    language: Option<String>,
    content: String,
}

#[derive(Deserialize)]
struct IdeAskRequest {
    buffer: IdeBuffer,
    /// Lines the change is limited to (1-based, inclusive).
    selection: Option<(usize, usize)>,
    messages: Vec<ChatMessage>,
    model: Option<String>,
    turn_id: String,
    incognito: Option<bool>,
}

#[derive(Serialize)]
struct IdeAskResult {
    reply: String,
    tools: Vec<agent::ToolTrace>,
    aborted: bool,
    /// The buffer after the changes the user accepted.
    content: String,
}

#[tauri::command]
async fn ide_ask(app: AppHandle, state: State<'_, AppState>, request: IdeAskRequest) -> Result<IdeAskResult, String> {
    let IdeAskRequest {
        buffer,
        selection,
        messages,
        model,
        turn_id,
        incognito,
    } = request;
    let incognito = incognito.unwrap_or(false);
    let model = model.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| settings::get().model);
    let path = match buffer.path.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => {
            let p = tools::resolve_path(p)?;
            tools::check_readable(&p)?;
            Some(p)
        }
        None => None,
    };
    let total = buffer.content.lines().count().max(1);
    let scope = selection.filter(|(a, b)| *a >= 1 && a <= b).map(|(a, b)| (a, b.min(total)));
    let lang = code::Lang::detect(Some(&buffer.name), buffer.language.as_deref(), &buffer.content);

    let last_user = messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.content.clone())
        .unwrap_or_default();
    if !incognito && !last_user.is_empty() {
        ide::learn_from_message(&app, &buffer.id, &buffer.name, buffer.language.as_deref(), &last_user, &model);
    }

    let (abort_tx, abort_rx) = tokio::sync::watch::channel(false);
    if let Ok(mut turns) = state.ai_turns.lock() {
        turns.insert(turn_id.clone(), abort_tx);
    }
    let session = Arc::new(ide::IdeSession {
        buffer_id: buffer.id,
        name: buffer.name,
        path,
        lang,
        content: Mutex::new(buffer.content),
        scope,
        incognito,
        model: model.clone(),
        turn_id: turn_id.clone(),
    });
    let observer = Arc::new(agent::DesktopObserver {
        app: app.clone(),
        turn_id: turn_id.clone(),
    });
    let opts = agent::TurnOptions {
        model,
        incognito,
        surface: agent::Surface::Desktop,
        toolset: tools::Toolset::Ide,
        tools_enabled: true,
        images: Vec::new(),
        abort: abort_rx,
        ide: Some(session.clone()),
    };
    let result = agent::run_turn(&app, &messages, opts, observer).await;
    if let Ok(mut turns) = state.ai_turns.lock() {
        turns.remove(&turn_id);
    }
    let result = result?;
    Ok(IdeAskResult {
        reply: result.reply,
        tools: result.tools,
        aborted: result.aborted,
        content: session.text(),
    })
}

#[tauri::command]
fn ide_review(app: AppHandle, id: String, decision: ide::ReviewDecision) -> Result<String, String> {
    ide::resolve_review(&app, &id, decision)
}

#[tauri::command]
async fn ide_open_dialog(app: AppHandle) -> Result<Option<ide::OpenedFile>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tokio::task::spawn_blocking(move || app.dialog().file().set_directory(settings::home_dir()).blocking_pick_file())
        .await
        .map_err(|e| e.to_string())?;
    match picked.and_then(|f| f.into_path().ok()) {
        Some(p) => ide::read_file(&p.to_string_lossy()).map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
fn ide_read_file(path: String) -> Result<ide::OpenedFile, String> {
    ide::read_file(&path)
}

#[tauri::command]
fn ide_save_file(path: String, content: String) -> Result<(), String> {
    ide::save_file(&path, &content)
}

#[tauri::command]
async fn ide_save_dialog(app: AppHandle, name: String) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_directory(settings::home_dir())
            .set_file_name(name)
            .blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(picked.and_then(|f| f.into_path().ok()).map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
async fn ide_diagnostics(
    name: Option<String>,
    language: Option<String>,
    content: String,
    deep: Option<bool>,
) -> Result<ide::Diagnostics, String> {
    tokio::task::spawn_blocking(move || ide::diagnostics(name.as_deref(), language.as_deref(), &content, deep.unwrap_or(false)))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn ide_run(app: AppHandle, request: ide::RunRequest) -> Result<(), String> {
    ide::run(app, request).await
}

#[tauri::command]
fn ide_run_stop(run_id: String) -> bool {
    ide::stop_run(&run_id)
}

/// The user changed code Toby Bot wrote before saving it: a strong hint about how they want it.
#[tauri::command]
fn ide_record_rewrite(app: AppHandle, name: String, language: Option<String>, proposed: String, user_version: String) {
    ide::record_rewrite(&app, &name, language.as_deref(), &proposed, &user_version);
}

#[tauri::command]
fn ide_language_for(name: String, content: Option<String>) -> String {
    ide::language_for(&name, content.as_deref().unwrap_or(""))
}

// -------------------------------------------------------------
// 8. Terminal PTY Commands
// -------------------------------------------------------------

#[tauri::command]
fn terminal_start(app: AppHandle, state: State<'_, AppState>, cols: u16, rows: u16) -> Result<(), String> {
    let mut master_guard = state.terminal_master.lock().map_err(|e| e.to_string())?;
    let mut writer_guard = state.terminal_writer.lock().map_err(|e| e.to_string())?;
    let mut child_guard = state.terminal_child.lock().map_err(|e| e.to_string())?;

    if master_guard.is_some() && writer_guard.is_some() {
        if let Some(child) = child_guard.as_mut() {
            if let Ok(Some(_)) = child.try_wait() {
                *child_guard = None;
                *writer_guard = None;
                *master_guard = None;
            } else {
                return Ok(());
            }
        } else {
            return Ok(());
        }
    }

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: if rows > 0 { rows } else { 24 },
            cols: if cols > 0 { cols } else { 80 },
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("Failed to open PTY: {e}"))?;

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
    let mut cmd = CommandBuilder::new(&shell);

    if let Ok(cwd) = std::env::current_dir() {
        cmd.cwd(cwd);
    }

    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");

    let child = pair.slave.spawn_command(cmd).map_err(|e| format!("Failed to spawn shell: {e}"))?;

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("Failed to clone PTY reader: {e}"))?;

    let writer = pair.master.take_writer().map_err(|e| format!("Failed to take PTY writer: {e}"))?;

    *master_guard = Some(pair.master);
    *writer_guard = Some(writer);
    *child_guard = Some(child);

    let generation = state.terminal_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let current_gen = state.terminal_gen.clone();
    let app_handle = app.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        // After a restart this reader belongs to the old shell; it must not write into the new one.
        let is_current = || current_gen.load(Ordering::SeqCst) == generation;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let text = take_utf8(&mut pending);
                    if !text.is_empty() && is_current() {
                        let _ = app_handle.emit("terminal-data", text);
                    }
                }
                Err(_) => break,
            }
        }
        if is_current() {
            let _ = app_handle.emit("terminal-exit", ());
        }
    });

    Ok(())
}

#[tauri::command]
fn terminal_write(state: State<'_, AppState>, data: String) -> Result<(), String> {
    let mut writer_guard = state.terminal_writer.lock().map_err(|e| e.to_string())?;
    if let Some(writer) = writer_guard.as_mut() {
        writer
            .write_all(data.as_bytes())
            .map_err(|e| format!("Failed to write to terminal: {e}"))?;
        writer.flush().map_err(|e| format!("Failed to flush terminal: {e}"))?;
        Ok(())
    } else {
        Err("Terminal is not active".to_string())
    }
}

#[tauri::command]
fn terminal_resize(state: State<'_, AppState>, cols: u16, rows: u16) -> Result<(), String> {
    let mut master_guard = state.terminal_master.lock().map_err(|e| e.to_string())?;
    if let Some(master) = master_guard.as_mut() {
        let _ = master.resize(PtySize {
            rows: if rows > 0 { rows } else { 24 },
            cols: if cols > 0 { cols } else { 80 },
            pixel_width: 0,
            pixel_height: 0,
        });
    }
    Ok(())
}

#[tauri::command]
fn terminal_restart(app: AppHandle, state: State<'_, AppState>, cols: u16, rows: u16) -> Result<(), String> {
    {
        let mut child_guard = state.terminal_child.lock().map_err(|e| e.to_string())?;
        if let Some(mut child) = child_guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Silence the old reader before the new shell starts.
        state.terminal_gen.fetch_add(1, Ordering::SeqCst);
        let mut writer_guard = state.terminal_writer.lock().map_err(|e| e.to_string())?;
        *writer_guard = None;
        let mut master_guard = state.terminal_master.lock().map_err(|e| e.to_string())?;
        *master_guard = None;
    }
    terminal_start(app, state, cols, rows)
}

// -------------------------------------------------------------
// Application Entry Point & Setup
// -------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // A second launch (e.g. a desktop shortcut running `desktop-app --capture`) is routed here.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if argv.iter().any(|a| a == "--capture") {
                let _ = show_capture(app);
            } else {
                show_main(app);
            }
        }))
        .manage(AppState::default())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async {
                if let Err(e) = ollama::ensure_running().await {
                    eprintln!("{e}");
                }
            });
            cron::start_cron_scheduler(handle.clone());
            tauri::async_runtime::spawn(discord::restart(handle.clone()));
            if std::env::args().any(|a| a == "--capture") {
                let _ = show_capture(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } if window.label() == "main" && settings::get().run_in_background => {
                // Keep Discord, schedules and focus timers alive; relaunching shows the window again.
                api.prevent_close();
                let _ = window.hide();
            }
            tauri::WindowEvent::Destroyed if window.label() == "main" => {
                let state: State<'_, AppState> = window.state();
                state.cleanup();
                // The hidden quick capture window would otherwise keep an invisible app running.
                window.app_handle().exit(0);
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            start_ollama,
            ask_ai,
            stop_response,
            resolve_approval,
            revert_change,
            model_capabilities,
            quick_capture,
            switch_model,
            set_active_model,
            get_models,
            uninstall_model,
            install_model,
            cancel_install_model,
            get_install_status,
            check_ollama_status,
            get_voices,
            start_recording,
            stop_recording,
            is_recording,
            speak_text,
            stop_speaking,
            terminal_start,
            terminal_write,
            terminal_resize,
            terminal_restart,
            get_personal_context,
            save_personal_context,
            add_personal_fact,
            delete_personal_fact,
            learn_rule,
            save_chat_session,
            load_chat_session,
            list_chat_sessions,
            get_latest_chat_session,
            delete_chat_session,
            propose_dispatch,
            execute_dispatch,
            start_dispatch,
            dispatch_jobs,
            dispatch_job_log,
            cancel_dispatch_job,
            get_dispatch_rules,
            get_cron_config,
            save_cron_config,
            add_cron_job,
            delete_cron_job,
            toggle_cron_job,
            run_cron_job_now,
            test_discord_webhook,
            set_discord_webhook,
            purge_incognito_ram,
            get_settings,
            save_settings,
            tasks_list,
            task_add,
            task_update,
            task_remove,
            tasks_clear_done,
            focus_start,
            focus_stop,
            focus_status,
            library_status,
            library_reindex,
            discord_status,
            discord_connect,
            discord_disconnect,
            discord_pair_requests,
            discord_approve_pair,
            discord_unpair,
            discord_invite_url,
            discord_test,
            capture_command,
            open_capture_window,
            close_capture_window,
            open_link,
            open_web_link,
            instant_command,
            quit_app,
            attach_paths,
            attach_bytes,
            pick_files,
            open_file,
            stt_status,
            stt_download_model,
            coding_rules,
            coding_rule_add,
            coding_rule_remove,
            ide_ask,
            ide_review,
            ide_open_dialog,
            ide_read_file,
            ide_save_file,
            ide_save_dialog,
            ide_diagnostics,
            ide_run,
            ide_run_stop,
            ide_record_rewrite,
            ide_language_for
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                ollama::stop();
            }
        });
}
