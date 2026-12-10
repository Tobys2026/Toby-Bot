use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolProposal {
    pub call_id: String,
    pub tool_name: String, // "claude_code" or "antigravity"
    pub task: String,
    pub directory: String,
    pub injected_rules: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DispatchResult {
    pub call_id: String,
    pub tool_name: String,
    pub success: bool,
    pub output: String,
    pub error: Option<String>,
}

const PROPOSAL_TTL: Duration = Duration::from_secs(15 * 60);
const RULES_START: &str = "<!-- HERMES-RULES-START -->";
const RULES_END: &str = "<!-- HERMES-RULES-END -->";

/// Proposals registered by `propose_dispatch`. `execute_dispatch` only runs a
/// proposal that exists here, exactly once, using the stored (validated) values
/// rather than whatever the frontend sends back.
static PENDING: LazyLock<Mutex<HashMap<String, (ToolProposal, Instant)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/home/admin".to_string()))
}

pub fn register_proposal(proposal: &ToolProposal) {
    if let Ok(mut map) = PENDING.lock() {
        map.retain(|_, (_, t)| t.elapsed() < PROPOSAL_TTL);
        map.insert(proposal.call_id.clone(), (proposal.clone(), Instant::now()));
    }
}

pub fn take_proposal(call_id: &str) -> Result<ToolProposal, String> {
    let mut map = PENDING.lock().map_err(|e| e.to_string())?;
    match map.remove(call_id) {
        Some((p, t)) if t.elapsed() < PROPOSAL_TTL => Ok(p),
        Some(_) => Err("Dispatch proposal expired; please propose again".to_string()),
        None => Err("Unknown or already-used dispatch proposal".to_string()),
    }
}

/// Expands a leading `~` and ensures the result is inside the user's home
/// directory with no `..` components.
pub fn resolve_directory(directory: Option<String>) -> Result<PathBuf, String> {
    let home = home_dir();
    let raw = directory.unwrap_or_else(|| home.join("toby-scratch").to_string_lossy().to_string());

    let expanded = if raw == "~" {
        home.clone()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(&raw)
    };

    if !expanded.is_absolute() {
        return Err(format!("Dispatch directory must be an absolute path: {raw}"));
    }
    if expanded.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("Dispatch directory must not contain '..'".to_string());
    }
    if !expanded.starts_with(&home) {
        return Err(format!("Dispatch directory must be inside {}", home.display()));
    }
    Ok(expanded)
}

/// Rules from MEMORY.md and the coding rules learned from feedback (CODING.md). These are
/// written into the target project's AGENTS.md, which is often committed, so they never
/// include facts from the personal profile (USER.md).
pub fn collect_project_rules() -> Vec<String> {
    let mut rules: Vec<String> = Vec::new();
    let memory = crate::learning::parse_facts_from_markdown(&crate::learning::read_agent_memory());
    for f in memory.into_iter().chain(crate::feedback::rules_for_dispatch()) {
        if !rules.contains(&f) {
            rules.push(f);
        }
    }
    rules
}

/// Project rules plus the user's working-style preferences; only sent in the agent's prompt.
pub fn collect_rules_for_dispatch() -> Vec<String> {
    let mut rules = collect_project_rules();
    let user_content = crate::learning::read_user_profile();
    for f in crate::learning::parse_facts_from_markdown(&user_content) {
        let lower = f.to_lowercase();
        let relevant = ["style", "architecture", "preference", "stack"].iter().any(|k| lower.contains(k));
        if relevant && !rules.contains(&f) {
            rules.push(f);
        }
    }
    rules
}

pub fn sync_agents_md_in_dir(target_dir: &Path, rules: &[String]) -> Result<(), String> {
    let agents_file = target_dir.join("AGENTS.md");
    let content = if agents_file.exists() {
        std::fs::read_to_string(&agents_file).unwrap_or_default()
    } else {
        "# AGENTS.md — Project Instructions & Constraints\n\n".to_string()
    };

    // Legacy block (no markers) written by older versions: leave it untouched.
    if content.contains("Hermes Injected Project Rules") && !content.contains(RULES_START) {
        return Ok(());
    }

    let mut block = String::new();
    block.push_str(RULES_START);
    block.push_str("\n## Hermes Injected Project Rules & Constraints\n");
    for r in rules {
        block.push_str(&format!("- {r}\n"));
    }
    block.push_str(RULES_END);
    block.push('\n');

    let new_content = match (content.find(RULES_START), content.find(RULES_END)) {
        (Some(s), Some(e)) if e > s => {
            let end = e + RULES_END.len();
            let tail = content[end..].trim_start_matches('\n');
            format!("{}{}{}", &content[..s], block, tail)
        }
        _ => format!("{}\n{}", content.trim_end(), block),
    };

    if new_content == content {
        return Ok(());
    }
    std::fs::write(&agents_file, new_content).map_err(|e| format!("Failed to write {}: {e}", agents_file.display()))
}

pub fn format_prompt_with_rules(task: &str, rules: &[String]) -> String {
    if rules.is_empty() {
        return task.to_string();
    }

    let mut full = String::from("CRITICAL RULES & CONSTRAINTS (Automatically injected by Toby Bot from past learnings):\n");
    for r in rules {
        full.push_str(&format!("- {r}\n"));
    }
    full.push_str("\nTASK TO EXECUTE:\n");
    full.push_str(task);
    full
}

fn locate_binary(name: &str) -> String {
    let local = home_dir().join(".local").join("bin").join(name);
    if local.exists() {
        local.to_string_lossy().to_string()
    } else {
        name.to_string()
    }
}

pub fn build_path_env() -> String {
    let home = home_dir();
    let mut parts: Vec<String> = Vec::new();
    if let Ok(p) = std::env::var("PATH") {
        if !p.is_empty() {
            parts.push(p);
        }
    }
    parts.push(home.join(".local/bin").to_string_lossy().to_string());
    parts.push(home.join(".cargo/bin").to_string_lossy().to_string());
    if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
        for e in entries.flatten() {
            let bin = e.path().join("bin");
            if bin.is_dir() {
                parts.push(bin.to_string_lossy().to_string());
            }
        }
    }
    parts.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(String::from));
    parts.join(":")
}

// --- Background jobs -------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DispatchJob {
    pub id: String,
    pub engine: String,
    pub task: String,
    pub directory: String,
    /// "running" | "done" | "failed" | "cancelled"
    pub status: String,
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub diffstat: Option<String>,
    #[serde(default, skip_serializing)]
    pub log: Vec<String>,
}

static JOBS: LazyLock<Mutex<Vec<DispatchJob>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static CANCEL: LazyLock<Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn log_path() -> PathBuf {
    crate::settings::data_dir().join("dispatch_log.jsonl")
}

fn engine_label(engine: &str) -> &'static str {
    if engine.to_lowercase().contains("claude") {
        "Claude Code"
    } else {
        "Antigravity"
    }
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Running jobs plus the most recent finished ones from the log, newest first.
pub fn recent_jobs(limit: usize) -> Vec<DispatchJob> {
    let mut jobs: Vec<DispatchJob> = JOBS.lock().map(|j| j.clone()).unwrap_or_default();
    if let Ok(data) = std::fs::read_to_string(log_path()) {
        for line in data.lines().rev().take(limit * 2) {
            if let Ok(job) = serde_json::from_str::<DispatchJob>(line) {
                if !jobs.iter().any(|j| j.id == job.id) {
                    jobs.push(job);
                }
            }
        }
    }
    jobs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    jobs.truncate(limit);
    jobs
}

pub fn job_log(id: &str) -> Vec<String> {
    JOBS.lock()
        .ok()
        .and_then(|jobs| jobs.iter().find(|j| j.id == id).map(|j| j.log.clone()))
        .unwrap_or_default()
}

pub fn cancel_job(id: &str) -> bool {
    CANCEL
        .lock()
        .ok()
        .and_then(|mut m| m.remove(id))
        .map(|tx| tx.send(true).is_ok())
        .unwrap_or(false)
}

fn update_job(app: &Option<AppHandle>, id: &str, f: impl FnOnce(&mut DispatchJob)) {
    let snapshot = JOBS.lock().ok().and_then(|mut jobs| {
        jobs.iter_mut().find(|j| j.id == id).map(|j| {
            f(j);
            j.clone()
        })
    });
    if let (Some(app), Some(job)) = (app, snapshot) {
        let _ = app.emit("dispatch-update", &job);
    }
}

fn push_log(app: &Option<AppHandle>, id: &str, line: String) {
    if line.trim().is_empty() {
        return;
    }
    if let Ok(mut jobs) = JOBS.lock() {
        if let Some(j) = jobs.iter_mut().find(|j| j.id == id) {
            j.log.push(line.clone());
            if j.log.len() > 400 {
                j.log.drain(..100);
            }
        }
    }
    if let Some(app) = app {
        let _ = app.emit("dispatch-log", serde_json::json!({ "id": id, "line": line }));
    }
}

/// Turns one line of `claude --output-format stream-json` into something readable.
fn summarize_stream_line(line: &str) -> (Option<String>, Option<String>) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return (Some(line.to_string()), None);
    };
    match v.get("type").and_then(|t| t.as_str()) {
        Some("assistant") => {
            let mut parts = Vec::new();
            if let Some(content) = v.pointer("/message/content").and_then(|c| c.as_array()) {
                for item in content {
                    match item.get("type").and_then(|t| t.as_str()) {
                        Some("text") => {
                            if let Some(t) = item.get("text").and_then(|t| t.as_str()) {
                                parts.push(crate::tools::truncate(t.trim(), 300));
                            }
                        }
                        Some("tool_use") => {
                            let name = item.get("name").and_then(|n| n.as_str()).unwrap_or("tool");
                            let input = item.get("input");
                            let detail = ["command", "file_path", "pattern", "path", "url", "description"]
                                .iter()
                                .find_map(|k| input.and_then(|i| i.get(*k)).and_then(|x| x.as_str()))
                                .unwrap_or("");
                            parts.push(format!("> {name} {}", crate::tools::truncate(detail, 160)));
                        }
                        _ => {}
                    }
                }
            }
            (Some(parts.join("\n")).filter(|s| !s.is_empty()), None)
        }
        Some("result") => {
            let result = v.get("result").and_then(|r| r.as_str()).unwrap_or("").to_string();
            (None, Some(result))
        }
        _ => (None, None),
    }
}

fn git_diffstat(dir: &Path) -> Option<String> {
    // fsmonitor comes from repo config and runs an arbitrary program.
    let out = Command::new("git")
        .args(["-c", "core.fsmonitor=false", "status", "--short"])
        .current_dir(dir)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let status = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if status.is_empty() {
        return Some("No uncommitted changes.".into());
    }
    let stat = Command::new("git")
        .args(["-c", "core.fsmonitor=false", "diff", "--no-ext-diff", "--stat"])
        .current_dir(dir)
        .output()
        .ok();
    let stat = stat
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    Some(crate::tools::truncate(format!("{status}\n{stat}").trim(), 1500))
}

fn persist(job: &DispatchJob) {
    use std::io::Write as _;
    if let Ok(line) = serde_json::to_string(job) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path()) {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn register_job(app: &Option<AppHandle>, engine: &str, task: String, directory: &Path) -> Result<String, String> {
    let target = resolve_directory(Some(directory.to_string_lossy().to_string()))?;
    let id = format!("job_{}", crate::uuid_simple());
    let job = DispatchJob {
        id: id.clone(),
        engine: engine.to_string(),
        task,
        directory: target.to_string_lossy().to_string(),
        status: "running".into(),
        started_at: now(),
        finished_at: None,
        result: None,
        diffstat: None,
        log: Vec::new(),
    };
    if let Ok(mut jobs) = JOBS.lock() {
        // Keep finished jobs (and their logs) around for a while.
        while jobs.len() >= 20 {
            match jobs.iter().position(|j| j.status != "running") {
                Some(i) => drop(jobs.remove(i)),
                None => break,
            }
        }
        jobs.push(job.clone());
    }
    if let Some(app) = app {
        let _ = app.emit("dispatch-update", &job);
    }
    Ok(id)
}

/// Starts a dispatch job and returns its id immediately; progress arrives as events and
/// the result is delivered as a notification.
pub fn spawn_job(app: Option<AppHandle>, engine: String, task: String, directory: PathBuf) -> Result<String, String> {
    let id = register_job(&app, &engine, task, &directory)?;
    let id_clone = id.clone();
    tauri::async_runtime::spawn(async move {
        let _ = run_job(app, id_clone).await;
    });
    Ok(id)
}

/// Runs a registered job to completion. Returns the agent's final result text.
pub async fn run_job(app: Option<AppHandle>, id: String) -> Result<String, String> {
    let job = JOBS
        .lock()
        .ok()
        .and_then(|jobs| jobs.iter().find(|j| j.id == id).cloned())
        .ok_or("Unknown dispatch job")?;
    let label = engine_label(&job.engine);
    let is_claude = label == "Claude Code";
    let target = PathBuf::from(&job.directory);

    let outcome: Result<String, String> = async {
        std::fs::create_dir_all(&target).map_err(|e| format!("Failed to create {}: {e}", target.display()))?;
        sync_agents_md_in_dir(&target, &collect_project_rules())?;
        let prompt = format_prompt_with_rules(&job.task, &collect_rules_for_dispatch());

        let mut cmd = tokio::process::Command::new(locate_binary(if is_claude { "claude" } else { "agy" }));
        cmd.arg("--dangerously-skip-permissions").arg("-p").arg(&prompt);
        if is_claude {
            cmd.args(["--output-format", "stream-json", "--verbose"]);
        } else {
            cmd.args(["--output-format", "json"]);
        }
        cmd.env("PATH", build_path_env())
            .current_dir(&target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        // Own process group, so cancelling also stops the tools the agent spawned.
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd.spawn().map_err(|e| format!("Failed to start {label}: {e}"))?;
        push_log(&app, &id, format!("Started {label} in {}", target.display()));

        let (tx, rx) = tokio::sync::watch::channel(false);
        if let Ok(mut m) = CANCEL.lock() {
            m.insert(id.clone(), tx);
        }

        use tokio::io::AsyncBufReadExt;
        let stdout = child.stdout.take().ok_or("No stdout")?;
        let stderr = child.stderr.take().ok_or("No stderr")?;
        let mut out_lines = tokio::io::BufReader::new(stdout).lines();
        let mut err_lines = tokio::io::BufReader::new(stderr).lines();
        let mut raw_stdout = String::new();
        let mut final_result: Option<String> = None;
        let mut stderr_tail: Vec<String> = Vec::new();
        let (mut out_done, mut err_done) = (false, false);

        while !(out_done && err_done) {
            tokio::select! {
                line = out_lines.next_line(), if !out_done => match line {
                    Ok(Some(l)) => {
                        if is_claude {
                            let (readable, result) = summarize_stream_line(&l);
                            if let Some(r) = readable { push_log(&app, &id, r); }
                            if result.is_some() { final_result = result; }
                        } else {
                            raw_stdout.push_str(&l);
                            raw_stdout.push('\n');
                            push_log(&app, &id, crate::tools::truncate(&l, 300));
                        }
                    }
                    _ => out_done = true,
                },
                line = err_lines.next_line(), if !err_done => match line {
                    Ok(Some(l)) => {
                        stderr_tail.push(l.clone());
                        if stderr_tail.len() > 20 { stderr_tail.remove(0); }
                        push_log(&app, &id, crate::tools::truncate(&l, 300));
                    }
                    _ => err_done = true,
                },
                _ = crate::agent::aborted(rx.clone()) => {
                    crate::tools::kill_process_group(&mut child);
                    let _ = child.wait().await;
                    return Err("Cancelled".to_string());
                }
            }
        }
        let status = child.wait().await.map_err(|e| e.to_string())?;

        if final_result.is_none() && !raw_stdout.trim().is_empty() {
            final_result = Some(
                serde_json::from_str::<serde_json::Value>(raw_stdout.trim())
                    .ok()
                    .and_then(|v| v.get("result").and_then(|r| r.as_str()).map(String::from))
                    .unwrap_or_else(|| raw_stdout.trim().to_string()),
            );
        }
        match final_result {
            Some(r) if status.success() || !r.trim().is_empty() => Ok(r),
            _ => Err(format!("{label} failed ({status}): {}", stderr_tail.join("\n"))),
        }
    }
    .await;

    if let Ok(mut m) = CANCEL.lock() {
        m.remove(&id);
    }
    let diffstat = git_diffstat(&target);
    let (status, result) = match &outcome {
        Ok(r) => ("done", r.clone()),
        Err(e) if e == "Cancelled" => ("cancelled", e.clone()),
        Err(e) => ("failed", e.clone()),
    };
    update_job(&app, &id, |j| {
        j.status = status.to_string();
        j.finished_at = Some(now());
        j.result = Some(crate::tools::truncate(&result, 6000));
        j.diffstat = diffstat.clone();
    });
    if let Some(job) = JOBS.lock().ok().and_then(|jobs| jobs.iter().find(|j| j.id == id).cloned()) {
        persist(&job);
    }

    if status != "cancelled" {
        let title = if status == "done" {
            format!("{label} finished")
        } else {
            format!("{label} failed")
        };
        let mut body = format!(
            "Task: {}\n\n{}",
            crate::tools::truncate(&job.task, 200),
            crate::tools::truncate(&result, 1200)
        );
        if let Some(d) = &diffstat {
            body.push_str(&format!("\n\nChanges in {}:\n{d}", job.directory));
        }
        crate::notify::deliver(app.as_ref(), &title, &body, crate::notify::Channels::all_quiet()).await;
    }
    outcome
}

/// Runs a dispatch and waits for it (used by the intake pipeline and approval cards).
pub async fn execute_dispatch_tool(app: Option<AppHandle>, tool_name: &str, task: String, directory: PathBuf) -> Result<String, String> {
    let id = register_job(&app, tool_name, task, &directory)?;
    run_job(app, id).await
}
