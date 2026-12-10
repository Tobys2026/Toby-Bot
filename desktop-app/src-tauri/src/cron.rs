use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use tauri::{AppHandle, Emitter};

static CONFIG_LOCK: Mutex<()> = Mutex::new(());
/// Jobs currently running, so a slow run isn't started again on the next tick.
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn mark_running(id: &str, running: bool) -> bool {
    let mut guard = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if running {
        set.insert(id.to_string())
    } else {
        set.remove(id)
    }
}

fn is_running(id: &str) -> bool {
    RUNNING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|s| s.contains(id))
}

const TIME_FMT: &str = "%Y-%m-%d %H:%M:%S";

/// Serialises load-modify-save cycles on cron_jobs.json. Never hold across `.await`.
pub fn lock_config() -> MutexGuard<'static, ()> {
    CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Truncates to at most `max` characters without splitting a UTF-8 sequence.
fn truncate_chars(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Records the outcome of a run (output or error text) and the run time.
pub fn record_job_result(id: &str, output: Option<String>) {
    let _guard = lock_config();
    let mut config = load_cron_config();
    if let Some(j) = config.jobs.iter_mut().find(|j| j.id == id) {
        j.last_run = Some(chrono::Local::now().format(TIME_FMT).to_string());
        if output.is_some() {
            j.last_output = output;
        }
        let _ = save_cron_config(&config);
    }
}

fn default_kind() -> String {
    "prompt".into()
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronJob {
    pub id: String,
    pub name: String,
    /// The prompt (kind "prompt") or the reminder text (kind "reminder").
    pub prompt: String,
    #[serde(default)]
    pub interval_minutes: u64,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub deliver_discord: bool,
    #[serde(default)]
    pub last_run: Option<String>,
    #[serde(default)]
    pub last_output: Option<String>,
    /// "prompt" runs through the agent; "reminder" delivers the text as-is.
    #[serde(default = "default_kind")]
    pub kind: String,
    /// Daily at "HH:MM".
    #[serde(default)]
    pub daily_at: Option<String>,
    /// One-shot at "YYYY-MM-DD HH:MM:SS"; the job disables itself after running.
    #[serde(default)]
    pub run_at: Option<String>,
    #[serde(default = "yes")]
    pub deliver_desktop: bool,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CronConfig {
    pub discord_webhook_url: Option<String>,
    pub jobs: Vec<CronJob>,
}

pub enum Timing {
    Once(chrono::DateTime<chrono::Local>),
    Daily(chrono::NaiveTime),
    Every(u64),
}

pub fn get_cron_file_path() -> PathBuf {
    crate::settings::data_dir().join("cron_jobs.json")
}

/// A file that no longer parses is moved aside rather than overwritten (see `load_json`).
pub fn load_cron_config() -> CronConfig {
    crate::settings::load_json(&get_cron_file_path())
}

pub fn save_cron_config(config: &CronConfig) -> Result<(), String> {
    let json = serde_json::to_string_pretty(config).map_err(|e| format!("Serialization error: {e}"))?;
    // Config may hold a Discord webhook URL; keep it private.
    crate::settings::write_private(&get_cron_file_path(), &json)
}

pub fn parse_hhmm(s: &str) -> Result<chrono::NaiveTime, String> {
    let s = s.trim().to_lowercase();
    let (body, pm, am) = if let Some(b) = s.strip_suffix("pm") {
        (b.trim().to_string(), true, false)
    } else if let Some(b) = s.strip_suffix("am") {
        (b.trim().to_string(), false, true)
    } else {
        (s.clone(), false, false)
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (
            h.trim().parse::<u32>().map_err(|_| format!("Bad time '{s}'"))?,
            m.trim().parse::<u32>().map_err(|_| format!("Bad time '{s}'"))?,
        ),
        None => (body.trim().parse::<u32>().map_err(|_| format!("Bad time '{s}' (use HH:MM)"))?, 0),
    };
    let h = match (h, pm, am) {
        (12, false, true) => 0,
        (h, true, _) if h < 12 => h + 12,
        (h, _, _) => h,
    };
    chrono::NaiveTime::from_hms_opt(h, m, 0).ok_or_else(|| format!("Bad time '{s}'"))
}

/// "HH:MM" (next occurrence) or "YYYY-MM-DD HH:MM".
pub fn parse_at(s: &str) -> Result<chrono::DateTime<chrono::Local>, String> {
    let s = s.trim();
    for fmt in ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return dt.and_local_timezone(chrono::Local).single().ok_or("Ambiguous local time".into());
        }
    }
    let t = parse_hhmm(s)?;
    let now = chrono::Local::now();
    let today = now
        .date_naive()
        .and_time(t)
        .and_local_timezone(chrono::Local)
        .single()
        .ok_or("Ambiguous local time")?;
    Ok(if today > now { today } else { today + chrono::Duration::days(1) })
}

pub fn create_job(name: &str, kind: &str, message: &str, timing: Timing, deliver: &[String]) -> Result<CronJob, String> {
    let has = |c: &str| deliver.iter().any(|d| d == c);
    let mut job = CronJob {
        id: format!("job_{}", crate::uuid_simple()),
        name: name.trim().to_string(),
        prompt: message.trim().to_string(),
        interval_minutes: 0,
        enabled: true,
        deliver_discord: if deliver.is_empty() {
            crate::discord::is_configured()
        } else {
            has("discord")
        },
        last_run: None,
        last_output: None,
        kind: if kind == "prompt" { "prompt".into() } else { "reminder".into() },
        daily_at: None,
        run_at: None,
        deliver_desktop: deliver.is_empty() || has("desktop"),
        speak: has("speak"),
    };
    match timing {
        Timing::Once(dt) => job.run_at = Some(dt.format(TIME_FMT).to_string()),
        Timing::Daily(t) => {
            job.daily_at = Some(t.format("%H:%M").to_string());
            // A time that already passed today means tomorrow, not "catch up now".
            job.last_run = Some(chrono::Local::now().format(TIME_FMT).to_string());
        }
        Timing::Every(m) => {
            job.interval_minutes = m;
            // Interval jobs start counting from now instead of firing immediately.
            job.last_run = Some(chrono::Local::now().format(TIME_FMT).to_string());
        }
    }
    let _guard = lock_config();
    let mut config = load_cron_config();
    config.jobs.push(job.clone());
    save_cron_config(&config)?;
    Ok(job)
}

pub fn remove_job(key: &str) -> Result<String, String> {
    let _guard = lock_config();
    let mut config = load_cron_config();
    let needle = key.to_lowercase();
    let idx = config
        .jobs
        .iter()
        .position(|j| j.id == key)
        .or_else(|| config.jobs.iter().position(|j| j.name.to_lowercase().contains(&needle)))
        .ok_or_else(|| format!("No schedule matches '{key}'"))?;
    let removed = config.jobs.remove(idx);
    save_cron_config(&config)?;
    Ok(removed.name)
}

pub fn describe_timing(j: &CronJob) -> String {
    if let Some(at) = &j.run_at {
        format!("once at {}", at.get(..16).unwrap_or(at))
    } else if let Some(d) = &j.daily_at {
        format!("daily at {d}")
    } else {
        format!("every {} min", j.interval_minutes)
    }
}

pub fn describe_jobs() -> String {
    let config = load_cron_config();
    if config.jobs.is_empty() {
        return "No schedules.".into();
    }
    config
        .jobs
        .iter()
        .map(|j| {
            format!(
                "- {} [{}{}] {} — {} (id {})",
                j.name,
                j.kind,
                if j.enabled { "" } else { ", paused" },
                describe_timing(j),
                crate::tools::truncate(&j.prompt, 120),
                j.id
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn send_discord_notification(webhook_url: &str, content: &str, title: &str) -> Result<(), String> {
    if webhook_url.trim().is_empty() {
        return Err("Discord Webhook URL is empty".to_string());
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;

    let payload = serde_json::json!({
        "username": "Toby Bot",
        "embeds": [{
            "title": title,
            "description": truncate_chars(content, 3900),
            "color": 0x4fd1b0,
            "timestamp": chrono::Utc::now().to_rfc3339()
        }]
    });

    let res = client
        .post(webhook_url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Failed to send Discord webhook: {e}"))?;

    if res.status().is_success() {
        Ok(())
    } else {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        Err(format!("Discord webhook error (HTTP {status}): {body}"))
    }
}

/// Fire-and-forget: notify-send can block for a while, and callers are often async.
pub fn send_desktop_notification(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let _ = std::process::Command::new("notify-send")
            .args(["-a", "Toby Bot", &title, &body])
            .output();
    });
}

fn parse_local(s: &str) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::NaiveDateTime::parse_from_str(s, TIME_FMT)
        .ok()?
        .and_local_timezone(chrono::Local)
        .single()
}

fn is_due(job: &CronJob, now: chrono::DateTime<chrono::Local>) -> bool {
    let last = job.last_run.as_deref().and_then(parse_local);
    if let Some(at) = job.run_at.as_deref().and_then(parse_local) {
        // Late reminders still fire (the app may have been closed at the time).
        return now >= at && last.is_none_or(|l| l < at);
    }
    if let Some(t) = job.daily_at.as_deref().and_then(|d| parse_hhmm(d).ok()) {
        let Some(today) = now.date_naive().and_time(t).and_local_timezone(chrono::Local).single() else {
            return false;
        };
        // Catch up within three hours, e.g. if the PC was asleep at briefing time.
        return now >= today && now - today < chrono::Duration::hours(3) && last.is_none_or(|l| l < today);
    }
    match last {
        None => true,
        Some(l) => (now - l).num_minutes() >= job.interval_minutes.max(1) as i64,
    }
}

/// Runs a job now and delivers its result. Returns the delivered text.
pub async fn run_job(app: &AppHandle, job: &CronJob) -> Result<String, String> {
    if !mark_running(&job.id, true) {
        return Err(format!("\"{}\" is already running", job.name));
    }
    let output = if job.kind == "reminder" {
        Ok(job.prompt.clone())
    } else {
        crate::agent::run_background(app, &job.prompt, crate::tools::Toolset::Full).await
    };
    mark_running(&job.id, false);
    let output = output?;
    record_job_result(&job.id, Some(output.clone()));
    let title = if job.kind == "reminder" {
        format!("Reminder: {}", job.name)
    } else {
        job.name.clone()
    };
    let ch = crate::notify::Channels {
        desktop: job.deliver_desktop,
        discord: job.deliver_discord,
        speak: job.speak,
    };
    crate::notify::deliver(Some(app), &title, &output, ch).await;
    let _ = app.emit("cron-job-completed", serde_json::json!({ "name": job.name, "output": output }));
    Ok(output)
}

pub fn start_cron_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(20));
        loop {
            interval.tick().await;
            let due: Vec<CronJob> = {
                let _guard = lock_config();
                let mut config = load_cron_config();
                let now = chrono::Local::now();
                let mut due = Vec::new();
                for job in config.jobs.iter_mut().filter(|j| j.enabled) {
                    if is_due(job, now) && !is_running(&job.id) {
                        job.last_run = Some(now.format(TIME_FMT).to_string());
                        if job.run_at.is_some() {
                            job.enabled = false;
                        }
                        due.push(job.clone());
                    }
                }
                if !due.is_empty() {
                    let _ = save_cron_config(&config);
                }
                due
            };
            for job in due {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = run_job(&app, &job).await {
                        eprintln!("Scheduled job '{}' failed: {e}", job.name);
                        record_job_result(&job.id, Some(format!("Error: {e}")));
                    }
                });
            }
        }
    });
}
