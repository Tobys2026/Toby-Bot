//! Starts Ollama when the app opens and nothing is serving it yet, and stops it again on quit.
//! An Ollama that was already running (such as the system service) is used and left alone.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// The server this app started.
static CHILD: Mutex<Option<Child>> = Mutex::new(None);
/// Callers that arrive together wait for one start instead of each launching a server.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn answers() -> bool {
    crate::http()
        .get("http://localhost:11434/api/version")
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

fn spawn() -> Result<Child, String> {
    let dir = crate::settings::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let log = std::fs::File::create(dir.join("ollama.log")).map_err(|e| e.to_string())?;
    Command::new("ollama")
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(spawn_error)
}

/// A missing program is the common first-run problem, so it gets its own plain message.
fn spawn_error(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "Ollama is not installed. Install it from https://ollama.com, then press Start Ollama.".to_string()
    } else {
        format!("Could not start Ollama: {e}")
    }
}

/// Returns once Ollama answers.
pub async fn ensure_running() -> Result<(), String> {
    let _one_at_a_time = STARTING.lock().await;
    if answers().await {
        return Ok(());
    }
    {
        let mut child = CHILD.lock().map_err(|e| e.to_string())?;
        let alive = child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !alive {
            *child = Some(spawn()?);
        }
    }
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if answers().await {
            return Ok(());
        }
    }
    Err("Ollama did not start. See ~/.tobybot/ollama.log".into())
}

pub fn stop() {
    if let Some(mut child) = CHILD.lock().ok().and_then(|mut c| c.take()) {
        // Ask politely so it can shut down its model processes.
        // SAFETY: the pid belongs to our own child, which has not been waited on.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::spawn_error;
    use std::io::{Error, ErrorKind};

    #[test]
    fn a_missing_binary_says_to_install_ollama() {
        let msg = spawn_error(Error::from(ErrorKind::NotFound));
        assert!(msg.contains("not installed") && msg.contains("ollama.com"));
    }

    #[test]
    fn other_errors_keep_their_detail() {
        let msg = spawn_error(Error::new(ErrorKind::PermissionDenied, "denied"));
        assert!(msg.contains("denied"));
    }
}
