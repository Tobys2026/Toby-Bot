//! Persistent task list (~/.hermes/tasks.json), shared by the Tasks view and the agent's `tasks` tool.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    /// "todo" | "doing" | "done"
    pub status: String,
    #[serde(default)]
    pub due: Option<String>,
    #[serde(default)]
    pub parent: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub completed_at: Option<String>,
}

fn path() -> std::path::PathBuf {
    crate::settings::hermes_dir().join("tasks.json")
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

/// A file that no longer parses is moved aside rather than overwritten (see `load_json`).
pub fn load() -> Vec<Task> {
    crate::settings::load_json(&path())
}

fn store(tasks: &[Task]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(tasks).map_err(|e| e.to_string())?;
    crate::settings::write_private(&path(), &json)
}

fn with_tasks<T>(f: impl FnOnce(&mut Vec<Task>) -> Result<T, String>) -> Result<T, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tasks = load();
    let out = f(&mut tasks)?;
    store(&tasks)?;
    Ok(out)
}

fn normalize_status(s: &str) -> Result<String, String> {
    match s.trim().to_lowercase().as_str() {
        "todo" | "to do" | "open" | "pending" => Ok("todo".into()),
        "doing" | "in progress" | "in_progress" | "active" => Ok("doing".into()),
        "done" | "complete" | "completed" => Ok("done".into()),
        other => Err(format!("Unknown status '{other}' (use todo, doing or done)")),
    }
}

/// Finds a task by id, or by a unique case-insensitive title match.
fn find_index(tasks: &[Task], key: &str) -> Result<usize, String> {
    if let Some(i) = tasks.iter().position(|t| t.id == key) {
        return Ok(i);
    }
    let needle = key.to_lowercase();
    let matches: Vec<usize> = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.status != "done" && t.title.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    match matches.as_slice() {
        [i] => Ok(*i),
        [] => Err(format!("No open task matches '{key}'")),
        _ => Err(format!("'{key}' matches several tasks; use the id")),
    }
}

pub fn add(title: &str, notes: Option<&str>, due: Option<&str>, parent: Option<&str>) -> Result<Task, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("Task title is empty".into());
    }
    with_tasks(|tasks| {
        let parent_id = match parent.filter(|p| !p.trim().is_empty()) {
            Some(p) => Some(tasks[find_index(tasks, p)?].id.clone()),
            None => None,
        };
        let task = Task {
            id: format!("t{}", crate::uuid_simple()),
            title: title.to_string(),
            notes: notes.unwrap_or("").trim().to_string(),
            status: "todo".into(),
            due: due.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()),
            parent: parent_id,
            created_at: now(),
            completed_at: None,
        };
        tasks.push(task.clone());
        Ok(task)
    })
}

pub struct TaskPatch<'a> {
    pub title: Option<&'a str>,
    pub notes: Option<&'a str>,
    pub status: Option<&'a str>,
    pub due: Option<&'a str>,
}

pub fn update(key: &str, patch: TaskPatch) -> Result<Task, String> {
    with_tasks(|tasks| {
        let i = find_index(tasks, key)?;
        let t = &mut tasks[i];
        if let Some(title) = patch.title.filter(|s| !s.trim().is_empty()) {
            t.title = title.trim().to_string();
        }
        if let Some(notes) = patch.notes {
            t.notes = notes.trim().to_string();
        }
        if let Some(due) = patch.due {
            t.due = Some(due.trim().to_string()).filter(|d| !d.is_empty());
        }
        if let Some(status) = patch.status {
            t.status = normalize_status(status)?;
            t.completed_at = (t.status == "done").then(now);
        }
        Ok(t.clone())
    })
}

/// Ids of a task's subtasks at every depth.
fn descendants(tasks: &[Task], id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut frontier = vec![id.to_string()];
    while let Some(parent) = frontier.pop() {
        for t in tasks.iter().filter(|t| t.parent.as_deref() == Some(parent.as_str())) {
            if !out.contains(&t.id) && t.id != id {
                out.push(t.id.clone());
                frontier.push(t.id.clone());
            }
        }
    }
    out
}

/// Removes a task and all of its subtasks.
pub fn remove(key: &str) -> Result<Task, String> {
    with_tasks(|tasks| {
        let i = find_index(tasks, key)?;
        let doomed = descendants(tasks, &tasks[i].id);
        let removed = tasks.remove(i);
        tasks.retain(|t| !doomed.contains(&t.id));
        Ok(removed)
    })
}

/// Drops completed tasks older than today. Their unfinished subtasks move up to the removed
/// task's parent instead of being orphaned.
pub fn clear_done() -> Result<usize, String> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    with_tasks(|tasks| {
        let before = tasks.len();
        let stale: Vec<(String, Option<String>)> = tasks
            .iter()
            .filter(|t| t.status == "done" && !t.completed_at.as_deref().is_some_and(|c| c.starts_with(&today)))
            .map(|t| (t.id.clone(), t.parent.clone()))
            .collect();
        let new_parent = |mut p: Option<String>| {
            while let Some((_, up)) = p.as_ref().and_then(|id| stale.iter().find(|(s, _)| s == id)) {
                p = up.clone();
            }
            p
        };
        tasks.retain(|t| !stale.iter().any(|(id, _)| *id == t.id));
        for t in tasks.iter_mut() {
            t.parent = new_parent(t.parent.take());
        }
        Ok(before - tasks.len())
    })
}

pub fn open_count() -> usize {
    load().iter().filter(|t| t.status != "done").count()
}

/// Compact text listing for the model.
pub fn describe(filter: Option<&str>) -> String {
    let tasks = load();
    let wanted = filter.and_then(|f| normalize_status(f).ok());
    let matches = |t: &Task| wanted.as_ref().is_none_or(|w| &t.status == w);
    // A task whose parent no longer exists is shown as a top-level task, not hidden.
    let roots: Vec<&Task> = tasks
        .iter()
        .filter(|t| t.parent.as_deref().is_none_or(|p| !tasks.iter().any(|o| o.id == p)))
        .collect();

    fn walk<'a>(tasks: &'a [Task], t: &'a Task, depth: usize, matches: &dyn Fn(&Task) -> bool, lines: &mut Vec<String>) -> bool {
        let mut child_lines = Vec::new();
        let mut any_child = false;
        if depth < 16 {
            for c in tasks.iter().filter(|c| c.parent.as_deref() == Some(t.id.as_str())) {
                any_child |= walk(tasks, c, depth + 1, matches, &mut child_lines);
            }
        }
        if matches(t) || any_child {
            lines.push(format_line(t, &"  ".repeat(depth)));
            lines.extend(child_lines);
            true
        } else {
            false
        }
    }

    let mut lines = Vec::new();
    for t in roots {
        walk(&tasks, t, 0, &matches, &mut lines);
    }
    if lines.is_empty() {
        "No tasks.".into()
    } else {
        lines.join("\n")
    }
}

fn format_line(t: &Task, indent: &str) -> String {
    let mut s = format!("{indent}- [{}] {} (id {})", t.status, t.title, t.id);
    if let Some(d) = &t.due {
        s.push_str(&format!(" due {d}"));
    }
    if !t.notes.is_empty() {
        s.push_str(&format!(" — {}", t.notes));
    }
    s
}
