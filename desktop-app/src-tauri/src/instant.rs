//! Instant commands: a few exact phrases typed in the desktop chat ("open spotify",
//! "volume 30", "add task buy milk") run straight away, without the model.
//!
//! Matching is deliberately strict. Anything that is not clearly one of these commands
//! returns `None` and goes to the model as usual.

use crate::{cron, desktop, tasks};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

#[derive(Debug, PartialEq)]
pub enum Command {
    /// A desktop tool with ready-made arguments.
    Desktop(&'static str, Value),
    /// "open X": only a command if X turns out to be an app or folder.
    Open(String),
    AddTask(String),
    ListTasks,
    Remind {
        message: String,
        minutes: u64,
    },
    RemindAt {
        message: String,
        at: String,
    },
}

/// Words that mean the timing or request is more than these patterns understand.
const NEEDS_MODEL: &[&str] = &[
    "tomorrow",
    "tonight",
    "today",
    "every",
    "daily",
    "weekly",
    "next week",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn media(action: &str) -> Option<Command> {
    Some(Command::Desktop("media", json!({ "action": action })))
}

fn percent(s: &str) -> Option<u64> {
    s.strip_suffix('%').unwrap_or(s).trim().parse().ok().filter(|n| *n <= 100)
}

/// "10 minutes", "1 hour", "an hour" as minutes.
fn duration(s: &str) -> Option<u64> {
    let (count, unit) = s.trim().split_once(' ')?;
    let count: u64 = match count {
        "a" | "an" => 1,
        n => n.parse().ok()?,
    };
    let minutes = match unit {
        "minute" | "minutes" | "min" | "mins" => count,
        "hour" | "hours" | "hr" | "hrs" => count.checked_mul(60)?,
        _ => return None,
    };
    (1..=60 * 24 * 7).contains(&minutes).then_some(minutes)
}

/// A clock time that can't be misread: "17:30", "5pm", "5:30 am". A bare "5" is not.
fn clock(s: &str) -> bool {
    (s.contains(':') || s.ends_with("am") || s.ends_with("pm")) && cron::parse_hhmm(s).is_ok()
}

fn reminder(lower: &str, original: &str) -> Option<Command> {
    // The two strings have the same byte layout, so positions found in one cut the other.
    let slice = |part: &str| {
        let start = part.as_ptr() as usize - lower.as_ptr() as usize;
        original[start..start + part.len()].trim().to_string()
    };
    let rest = lower.strip_prefix("remind me ")?;
    let words = format!(" {lower} ");
    if NEEDS_MODEL.iter().any(|w| words.contains(&format!(" {w} "))) {
        return None;
    }
    // "remind me in 10 minutes to X"
    if let Some(after) = rest.strip_prefix("in ") {
        let (time, message) = after.split_once(" to ")?;
        return Some(Command::Remind {
            minutes: duration(time)?,
            message: slice(message),
        });
    }
    let rest = rest.strip_prefix("to ")?;
    // "remind me to X in 10 minutes"
    if let Some((message, time)) = rest.rsplit_once(" in ") {
        if let Some(minutes) = duration(time) {
            return Some(Command::Remind {
                message: slice(message),
                minutes,
            });
        }
    }
    // "remind me to X at 5pm"
    let (message, time) = rest.rsplit_once(" at ")?;
    clock(time).then(|| Command::RemindAt {
        message: slice(message),
        at: time.to_string(),
    })
}

pub fn parse(text: &str) -> Option<Command> {
    let text = text.trim().trim_end_matches(['.', '!', '?']).trim().replace('’', "'");
    if text.is_empty() || text.len() > 200 || text.contains('\n') {
        return None;
    }
    let mut original = text.as_str();
    // ASCII lowercasing keeps byte positions, so titles can be cut from the original.
    let mut owned_lower = text.to_ascii_lowercase();
    for prefix in ["please ", "can you ", "could you "] {
        if owned_lower.starts_with(prefix) {
            original = &original[prefix.len()..];
            owned_lower = owned_lower[prefix.len()..].to_string();
        }
    }
    if let Some(l) = owned_lower.strip_suffix(" please") {
        original = &original[..l.len()];
        owned_lower = l.to_string();
    }
    let lower = owned_lower.as_str();
    let cut = |rest: &str| original[original.len() - rest.len()..].trim().to_string();

    match lower {
        "pause" | "pause music" | "pause the music" => return media("pause"),
        "play music" | "play the music" | "resume music" | "resume the music" => return media("play"),
        "next song" | "next track" | "skip song" | "skip track" | "skip this song" => return media("next"),
        "previous song" | "previous track" | "last song" => return media("previous"),
        "mute" | "mute the sound" => return media("mute"),
        "unmute" | "unmute the sound" => return media("unmute"),
        "volume up" | "turn up the volume" | "turn the volume up" | "louder" => return media("volume_up"),
        "volume down" | "turn down the volume" | "turn the volume down" | "quieter" => return media("volume_down"),
        "show my tasks" | "list my tasks" | "my tasks" | "what's on my task list" | "what are my tasks" => return Some(Command::ListTasks),
        _ => {}
    }
    for prefix in ["volume ", "set volume to ", "set the volume to "] {
        if let Some(p) = lower.strip_prefix(prefix).and_then(percent) {
            return Some(Command::Desktop("media", json!({ "action": "set_volume", "percent": p })));
        }
    }
    for prefix in ["brightness ", "set brightness to ", "set the brightness to "] {
        if let Some(p) = lower.strip_prefix(prefix).and_then(percent) {
            return Some(Command::Desktop(
                "desktop_settings",
                json!({ "action": "brightness", "percent": p }),
            ));
        }
    }
    for prefix in ["workspace ", "go to workspace ", "switch to workspace "] {
        if let Some(n) = lower
            .strip_prefix(prefix)
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=10).contains(n))
        {
            return Some(Command::Desktop("windows", json!({ "action": "switch_workspace", "workspace": n })));
        }
    }
    for prefix in ["add task ", "add a task to ", "add a task: ", "add a task ", "new task ", "todo "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let title = cut(rest).trim_start_matches(':').trim().to_string();
            return (!title.is_empty()).then_some(Command::AddTask(title));
        }
    }
    if let Some(rest) = lower.strip_prefix("add ") {
        for suffix in [" to my tasks", " to my task list", " to my todo list", " to my to-do list"] {
            if let Some(title) = rest.strip_suffix(suffix) {
                let start = "add ".len();
                return Some(Command::AddTask(original[start..start + title.len()].trim().to_string()));
            }
        }
    }
    for prefix in ["set a timer for ", "timer for ", "timer "] {
        if let Some(minutes) = lower.strip_prefix(prefix).and_then(duration) {
            return Some(Command::Remind {
                message: "Timer finished".into(),
                minutes,
            });
        }
    }
    if lower.starts_with("remind me ") {
        return reminder(lower, original);
    }
    for prefix in ["open ", "launch ", "start "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return Some(Command::Open(cut(rest)));
        }
    }
    None
}

/// What "open X" means, if X is certainly something we can open.
fn open_target(target: &str) -> Option<Value> {
    let lower = target.to_ascii_lowercase();
    if (lower.starts_with("https://") || lower.starts_with("http://")) && !target.contains(' ') {
        return Some(json!({ "kind": "link", "target": target }));
    }
    if let Some(id) = desktop::app_called(target) {
        return Some(json!({ "kind": "app", "target": id }));
    }
    let name = lower.strip_prefix("my ").unwrap_or(&lower);
    let name = name.strip_suffix(" folder").unwrap_or(name);
    desktop::folder_called(name).map(|path| json!({ "kind": "folder", "target": path }))
}

fn open_tasks() -> String {
    let lines: Vec<String> = tasks::load()
        .into_iter()
        .filter(|t| t.status != "done")
        .map(|t| format!("- {}{}", t.title, t.due.map(|d| format!(" (due {d})")).unwrap_or_default()))
        .collect();
    if lines.is_empty() {
        "Your task list is empty.".into()
    } else {
        lines.join("\n")
    }
}

fn schedule(app: &AppHandle, message: &str, at: chrono::DateTime<chrono::Local>) -> Result<String, String> {
    let name: String = message.chars().take(40).collect();
    let job = cron::create_job(&name, "reminder", message, cron::Timing::Once(at), &[])?;
    let _ = app.emit("cron-updated", ());
    let day = if at.date_naive() == chrono::Local::now().date_naive() {
        "today"
    } else {
        "on "
    };
    let date = if day == "today" {
        String::new()
    } else {
        at.format("%-d %B").to_string()
    };
    Ok(format!("I'll remind you {day}{date} at {}: {}", at.format("%H:%M"), job.prompt))
}

/// Runs `text` if it is an instant command. The user typed it, so it needs no approval.
pub async fn run(app: &AppHandle, text: &str) -> Option<String> {
    if !crate::settings::get().tools_enabled {
        return None;
    }
    let result = match parse(text)? {
        Command::Desktop(tool, args) => desktop::execute(tool, &args).await,
        Command::Open(target) => {
            let args = open_target(&target)?;
            desktop::execute("open", &args).await
        }
        Command::AddTask(title) => tasks::add(&title, None, None, None).map(|t| {
            let _ = app.emit("tasks-updated", ());
            format!("Added to your tasks: {}", t.title)
        }),
        Command::ListTasks => Ok(open_tasks()),
        Command::Remind { message, minutes } => schedule(app, &message, chrono::Local::now() + chrono::Duration::minutes(minutes as i64)),
        Command::RemindAt { message, at } => cron::parse_at(&at).and_then(|when| schedule(app, &message, when)),
    };
    Some(result.unwrap_or_else(|e| format!("That didn't work: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_commands_are_recognised() {
        use Command::*;
        let media = |a: &str| Desktop("media", json!({ "action": a }));
        assert_eq!(parse("Pause."), Some(media("pause")));
        assert_eq!(
            parse("volume 30%"),
            Some(Desktop("media", json!({ "action": "set_volume", "percent": 30 })))
        );
        assert_eq!(parse("Can you turn up the volume please?"), Some(media("volume_up")));
        assert_eq!(
            parse("switch to workspace 3"),
            Some(Desktop("windows", json!({ "action": "switch_workspace", "workspace": 3 })))
        );
        assert_eq!(parse("Open Spotify"), Some(Open("Spotify".into())));
        assert_eq!(parse("add task Buy Milk"), Some(AddTask("Buy Milk".into())));
        assert_eq!(parse("Add a task to call Mum."), Some(AddTask("call Mum".into())));
        assert_eq!(parse("add Eggs to my task list"), Some(AddTask("Eggs".into())));
        assert_eq!(parse("What’s on my task list?"), Some(ListTasks));
        assert_eq!(
            parse("Remind me to stretch in 30 minutes"),
            Some(Remind {
                message: "stretch".into(),
                minutes: 30
            })
        );
        assert_eq!(
            parse("remind me in an hour to Ring Bob"),
            Some(Remind {
                message: "Ring Bob".into(),
                minutes: 60
            })
        );
        assert_eq!(
            parse("remind me to meet at the café at 5pm"),
            Some(RemindAt {
                message: "meet at the café".into(),
                at: "5pm".into()
            })
        );
        assert_eq!(
            parse("set a timer for 10 mins"),
            Some(Remind {
                message: "Timer finished".into(),
                minutes: 10
            })
        );
    }

    /// Shows what "open ..." finds on this machine, without opening anything.
    #[test]
    #[ignore = "reads the installed apps and folders"]
    fn live_open_targets() {
        for name in [
            "spotify",
            "chrome",
            "chromium",
            "files",
            "terminal",
            "calculator",
            "obsidian",
            "downloads",
            "my documents folder",
            "file",
            "a new chat",
        ] {
            println!("{name} -> {:?}", open_target(name).map(|a| a["target"].clone()));
        }
    }

    #[test]
    fn everything_else_goes_to_the_model() {
        for text in [
            "next",
            "play",
            "how do I pause a video in mpv?",
            "volume of a sphere",
            "volume 300",
            "workspace 12",
            "remind me to call Sam tomorrow at 5pm",
            "remind me to stretch every day in 30 minutes",
            "remind me to stretch at 5",
            "remind me about the thing",
            "add a column to the table",
            "add task",
            "first line\nsecond line",
            "",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
