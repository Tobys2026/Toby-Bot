//! Focus blocks: a timer on one task with spoken check-ins and an end-of-block nudge.

use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize)]
pub struct FocusState {
    pub task: String,
    pub started_at: i64,
    pub ends_at: i64,
    pub checkin_every: i64,
    /// Bumped on every start so stale timers stop themselves.
    #[serde(skip)]
    generation: u64,
}

static STATE: Mutex<Option<FocusState>> = Mutex::new(None);
static GENERATION: Mutex<u64> = Mutex::new(0);

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

pub fn current() -> Option<FocusState> {
    STATE.lock().ok().and_then(|s| s.clone())
}

pub fn describe() -> String {
    match current() {
        Some(f) => format!("Focusing on \"{}\": {} min left.", f.task, ((f.ends_at - now()).max(0) + 59) / 60),
        None => "No focus block running.".into(),
    }
}

pub fn start(app: &AppHandle, task: String, minutes: u64, checkin_minutes: u64) -> Result<String, String> {
    let minutes = minutes.clamp(1, 240) as i64;
    let checkin = (checkin_minutes as i64).clamp(0, minutes);
    let generation = {
        let mut g = GENERATION.lock().map_err(|e| e.to_string())?;
        *g += 1;
        *g
    };
    let state = FocusState {
        task: task.clone(),
        started_at: now(),
        ends_at: now() + minutes * 60,
        checkin_every: checkin * 60,
        generation,
    };
    if let Ok(mut s) = STATE.lock() {
        *s = Some(state.clone());
    }
    let _ = app.emit("focus-update", &state);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut next_checkin = if state.checkin_every > 0 {
            state.started_at + state.checkin_every
        } else {
            i64::MAX
        };
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let Some(cur) = current() else { return };
            if cur.generation != generation {
                return;
            }
            let t = now();
            if t >= cur.ends_at {
                if let Ok(mut s) = STATE.lock() {
                    *s = None;
                }
                let _ = app.emit("focus-ended", &cur);
                let ch = crate::notify::Channels {
                    desktop: true,
                    discord: false,
                    speak: true,
                };
                crate::notify::deliver(
                    Some(&app),
                    "Focus block done",
                    &format!("Nice work on {}. Take five, then decide what's next.", cur.task),
                    ch,
                )
                .await;
                return;
            }
            if t >= next_checkin && cur.ends_at - t > 60 {
                next_checkin += cur.checkin_every;
                let left = (cur.ends_at - t + 59) / 60;
                let ch = crate::notify::Channels {
                    desktop: true,
                    discord: false,
                    speak: true,
                };
                crate::notify::deliver(Some(&app), "Check-in", &format!("Still on {}? {left} minutes left.", cur.task), ch).await;
            }
        }
    });
    Ok(format!(
        "Focus block started: \"{task}\" for {minutes} min{}.",
        if checkin > 0 {
            format!(", check-ins every {checkin} min")
        } else {
            String::new()
        }
    ))
}

pub fn stop(app: &AppHandle) -> String {
    let prev = STATE.lock().ok().and_then(|mut s| s.take());
    let _ = app.emit("focus-update", Option::<FocusState>::None);
    match prev {
        Some(f) => format!("Stopped focus on \"{}\".", f.task),
        None => "No focus block was running.".into(),
    }
}
