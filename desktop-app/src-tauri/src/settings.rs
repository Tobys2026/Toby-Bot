//! App-wide settings shared by the desktop UI, the Discord bot and scheduled jobs.
//! Stored in ~/.tobybot/desktop_settings.json (0600: it may hold the Discord bot token).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, RwLock};

pub const DEFAULT_MODEL: &str = "gemma4:e4b";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordSettings {
    pub enabled: bool,
    pub token: String,
    /// The only Discord user the bot answers. Set by approving a pairing request.
    pub owner_id: Option<String>,
    pub owner_name: Option<String>,
    /// Attach a spoken (Kokoro) version of each reply.
    pub voice_replies: bool,
    /// Lets the owner approve shell commands, file writes and dispatches from Discord.
    /// When off, those tools are denied for Discord turns.
    pub remote_approvals: bool,
    /// Deliver reminders, schedule results and finished dispatches as DMs.
    pub notifications: bool,
}

impl Default for DiscordSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            token: String::new(),
            owner_id: None,
            owner_name: None,
            voice_replies: false,
            remote_approvals: false,
            notifications: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Model used by Discord, schedules and quick capture (follows the desktop picker).
    pub model: String,
    pub num_ctx: u32,
    pub tools_enabled: bool,
    /// Tools the user chose "Always allow" for.
    pub auto_approve: Vec<String>,
    /// Run read-only shell commands (ls, git status, nvidia-smi...) without asking.
    pub auto_approve_safe_shell: bool,
    pub web_enabled: bool,
    pub searxng_url: String,
    pub library_dir: String,
    pub embed_model: String,
    pub voice: String,
    /// faster-whisper model for local speech-to-text (tiny, base, small, medium, large-v3).
    pub stt_model: String,
    /// Where create_document saves files.
    pub documents_dir: String,
    /// Speak focus check-ins and briefings aloud.
    pub speak_alerts: bool,
    /// Closing the window hides it so Discord and schedules keep running.
    pub run_in_background: bool,
    pub discord: DiscordSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: DEFAULT_MODEL.to_string(),
            num_ctx: 16384,
            tools_enabled: true,
            auto_approve: Vec::new(),
            auto_approve_safe_shell: true,
            web_enabled: false,
            searxng_url: String::new(),
            library_dir: home_dir().join("Documents/Toby Bot Library").to_string_lossy().to_string(),
            embed_model: "nomic-embed-text".to_string(),
            voice: "af_heart".to_string(),
            stt_model: "small".to_string(),
            documents_dir: home_dir().join("Documents/Toby Bot Output").to_string_lossy().to_string(),
            speak_alerts: true,
            run_in_background: false,
            discord: DiscordSettings::default(),
        }
    }
}

static CACHE: LazyLock<RwLock<Option<Settings>>> = LazyLock::new(|| RwLock::new(None));
/// Serialises read-modify-write cycles so concurrent updates don't drop each other's changes.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

pub fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/home/admin".to_string()))
}

/// The app's data folder (`~/.tobybot`). The first call copies an older `~/.tobybot` folder
/// into it; the old folder is left untouched as a backup.
pub fn data_dir() -> PathBuf {
    let dir = home_dir().join(".tobybot");
    static MIGRATE: std::sync::Once = std::sync::Once::new();
    MIGRATE.call_once(|| migrate_legacy_dir(&home_dir().join(".hermes"), &dir));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Copies `old` to `new` when `new` does not exist yet. The copy is built in a sibling folder
/// and renamed into place, so an interrupted copy never leaves a half-filled data folder.
/// The speech-to-text virtualenv holds absolute paths, so it is linked rather than copied.
fn migrate_legacy_dir(old: &Path, new: &Path) {
    if new.exists() || !old.is_dir() {
        return;
    }
    let staging = new.with_extension("migrating");
    let _ = std::fs::remove_dir_all(&staging);
    let result = copy_dir(old, &staging, &["stt-venv"]).and_then(|_| {
        if old.join("stt-venv").is_dir() {
            std::os::unix::fs::symlink(old.join("stt-venv"), staging.join("stt-venv"))?;
        }
        std::fs::rename(&staging, new)
    });
    match result {
        Ok(()) => eprintln!(
            "Copied data from {} to {}; the old folder was kept as a backup",
            old.display(),
            new.display()
        ),
        Err(e) => {
            eprintln!("Could not copy data from {}: {e}", old.display());
            let _ = std::fs::remove_dir_all(&staging);
        }
    }
}

fn copy_dir(from: &Path, to: &Path, skip: &[&str]) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip.iter().any(|s| name == std::ffi::OsStr::new(s)) {
            continue;
        }
        let target = to.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&entry.path(), &target, &[])?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn settings_path() -> PathBuf {
    data_dir().join("desktop_settings.json")
}

/// Reads a JSON data file. A missing file gives the default; a file that no longer parses is
/// moved aside (so the next save can't overwrite the user's data) and the default is used.
pub fn load_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    let data = match std::fs::read_to_string(path) {
        Ok(d) => d,
        Err(_) => return T::default(),
    };
    match serde_json::from_str(&data) {
        Ok(v) => v,
        Err(e) => {
            let aside = path.with_extension(format!("corrupt-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S")));
            let moved = std::fs::rename(path, &aside).is_ok();
            let msg = format!(
                "{} could not be read ({e}).{}",
                path.display(),
                if moved {
                    format!(" It was moved to {} and a fresh one was started.", aside.display())
                } else {
                    String::new()
                }
            );
            eprintln!("{msg}");
            crate::cron::send_desktop_notification("Toby Bot data file reset", &msg);
            T::default()
        }
    }
}

pub fn get() -> Settings {
    if let Ok(guard) = CACHE.read() {
        if let Some(s) = guard.as_ref() {
            return s.clone();
        }
    }
    let loaded: Settings = load_json(&settings_path());
    if let Ok(mut guard) = CACHE.write() {
        *guard = Some(loaded.clone());
    }
    loaded
}

pub fn save(settings: &Settings) -> Result<(), String> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    save_locked(settings)
}

fn save_locked(settings: &Settings) -> Result<(), String> {
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    write_private(&settings_path(), &json)?;
    if let Ok(mut guard) = CACHE.write() {
        *guard = Some(settings.clone());
    }
    Ok(())
}

pub fn update(f: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = get();
    f(&mut s);
    save_locked(&s)?;
    Ok(s)
}

/// Atomic write with owner-only permissions. The temp file is unique per call so concurrent
/// writers never interleave, and it is created 0600 so secrets are never briefly world-readable.
pub fn write_private(path: &Path, content: &str) -> Result<(), String> {
    use std::io::Write;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let result = opts
        .open(&tmp)
        .and_then(|mut f| f.write_all(content.as_bytes()).and_then(|_| f.sync_all()))
        .map_err(|e| format!("Failed to write {}: {e}", tmp.display()))
        .and_then(|_| std::fs::rename(&tmp, path).map_err(|e| format!("Failed to replace {}: {e}", path.display())));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tobybot-{name}-{}", crate::uuid_simple()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn old_data_folder_is_copied_and_kept() {
        let root = temp("migrate");
        let (old, new) = (root.join(".hermes"), root.join(".tobybot"));
        std::fs::create_dir_all(old.join("memories")).unwrap();
        std::fs::write(old.join("memories/USER.md"), "- likes tea\n").unwrap();
        std::fs::create_dir_all(old.join("stt-venv")).unwrap();
        std::fs::write(old.join("stt-venv/pyvenv.cfg"), "x").unwrap();

        migrate_legacy_dir(&old, &new);

        assert_eq!(std::fs::read_to_string(new.join("memories/USER.md")).unwrap(), "- likes tea\n");
        assert!(old.join("memories/USER.md").exists(), "the old folder must stay as a backup");
        let venv = std::fs::symlink_metadata(new.join("stt-venv")).unwrap();
        assert!(venv.file_type().is_symlink(), "the venv is linked, not copied");
        assert!(!root.join(".tobybot.migrating").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn existing_new_folder_is_never_overwritten() {
        let root = temp("keep");
        let (old, new) = (root.join(".hermes"), root.join(".tobybot"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a.txt"), "old").unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("a.txt"), "new").unwrap();

        migrate_legacy_dir(&old, &new);

        assert_eq!(std::fs::read_to_string(new.join("a.txt")).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_happens_without_an_old_folder() {
        let root = temp("none");
        migrate_legacy_dir(&root.join(".hermes"), &root.join(".tobybot"));
        assert!(!root.join(".tobybot").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
