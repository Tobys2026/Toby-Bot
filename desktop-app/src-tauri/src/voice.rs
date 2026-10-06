//! Local speech: Kokoro TTS for output, the Hermes faster-whisper script for input.
//! Audio buffers live in /dev/shm so nothing touches the disk.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static PLAYBACK: Mutex<Option<Child>> = Mutex::new(None);
/// Bumped by `stop`; a speak call that sees a newer value has been superseded.
static SPEECH_GEN: AtomicU64 = AtomicU64::new(0);
/// One synthesis + playback at a time, so two callers never share a file or talk over each other.
static SPEAK_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn clean_for_speech(text: &str) -> String {
    let mut clean = text.to_string();
    if clean.contains("```") {
        // Speak the prose only; code blocks are unreadable aloud.
        clean = clean
            .split("```")
            .enumerate()
            .filter(|(i, _)| i % 2 == 0)
            .map(|(_, s)| s)
            .collect::<Vec<_>>()
            .join(" ");
    }
    clean.replace(['*', '#', '`'], "").trim().to_string()
}

/// Renders `text` to a WAV file with Kokoro.
pub fn synthesize(text: &str, voice: &str, out: &Path) -> Result<(), String> {
    let voice = if voice.is_empty() { "af_heart" } else { voice };
    let res = Command::new(crate::settings::home_dir().join(".local/bin/kokoro-tts"))
        .args(["--voice", voice, "--text", text, "--out"])
        .arg(out)
        .output()
        .map_err(|e| format!("Failed to run Kokoro TTS: {e}"))?;
    if !res.status.success() {
        return Err(format!("Kokoro TTS failed: {}", String::from_utf8_lossy(&res.stderr)));
    }
    Ok(())
}

pub fn stop() {
    SPEECH_GEN.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut lock) = PLAYBACK.lock() {
        if let Some(mut child) = lock.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Speaks `text` through the default output, replacing anything already playing.
/// Returns when playback ends (or is stopped).
pub async fn speak(text: &str, voice: &str) -> Result<(), String> {
    stop();
    let generation = SPEECH_GEN.load(Ordering::SeqCst);
    let clean = clean_for_speech(text);
    if clean.is_empty() {
        return Ok(());
    }
    let _turn = SPEAK_LOCK.lock().await;
    let current = move || SPEECH_GEN.load(Ordering::SeqCst) == generation;
    if !current() {
        return Ok(());
    }
    let wav = PathBuf::from(format!("/dev/shm/hermes_tts_{}.wav", crate::uuid_simple()));
    let (voice, wav_clone) = (voice.to_string(), wav.clone());
    let synth = tokio::task::spawn_blocking(move || synthesize(&clean, &voice, &wav_clone))
        .await
        .map_err(|e| format!("TTS task failed: {e}"));
    let played = match synth {
        Ok(Ok(())) if current() => play_until_done(&wav, generation).await,
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) | Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(&wav);
    played
}

async fn play_until_done(wav: &Path, generation: u64) -> Result<(), String> {
    let current = || SPEECH_GEN.load(Ordering::SeqCst) == generation;
    let child = Command::new("paplay")
        .arg(wav)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to spawn audio playback: {e}"))?;
    if let Ok(mut lock) = PLAYBACK.lock() {
        *lock = Some(child);
    }
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        if !current() {
            return Ok(());
        }
        let mut lock = PLAYBACK.lock().map_err(|e| e.to_string())?;
        let finished = match lock.as_mut() {
            Some(c) => !matches!(c.try_wait(), Ok(None)),
            None => true,
        };
        if finished {
            lock.take();
            return Ok(());
        }
    }
}

/// Speaks in the background using the configured voice; errors are only logged.
pub fn speak_detached(text: String) {
    let voice = crate::settings::get().voice;
    tauri::async_runtime::spawn(async move {
        if let Err(e) = speak(&text, &voice).await {
            eprintln!("speak failed: {e}");
        }
    });
}

/// Renders `text` to an Ogg/Opus file (for Discord attachments). Caller deletes it.
pub async fn render_ogg(text: &str, voice: &str, stem: &str) -> Result<PathBuf, String> {
    let clean = clean_for_speech(text);
    if clean.is_empty() {
        return Err("Nothing to speak".into());
    }
    let wav = PathBuf::from(format!("/dev/shm/{stem}.wav"));
    let ogg = PathBuf::from(format!("/dev/shm/{stem}.ogg"));
    let (voice, wav2, ogg2) = (voice.to_string(), wav.clone(), ogg.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        synthesize(&clean, &voice, &wav2)?;
        let out = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(&wav2)
            .args(["-c:a", "libopus", "-b:a", "48k"])
            .arg(&ogg2)
            .output()
            .map_err(|e| format!("ffmpeg failed: {e}"))?;
        let _ = std::fs::remove_file(&wav2);
        if !out.status.success() {
            return Err(format!("ffmpeg failed: {}", String::from_utf8_lossy(&out.stderr)));
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(ogg)
}

#[derive(serde::Deserialize)]
struct TranscribeOutput {
    transcript: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

fn transcribe_script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts").join("transcribe.py")
}

/// Transcribes any audio file ffmpeg can read (converted to 16 kHz mono first).
pub async fn transcribe(input: &Path) -> Result<String, String> {
    let wav = PathBuf::from(format!("/dev/shm/hermes_stt_{}.wav", crate::uuid_simple()));
    let input = input.to_path_buf();
    let wav2 = wav.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let conv = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(&input)
            .args(["-ac", "1", "-ar", "16000"])
            .arg(&wav2)
            .output()
            .map_err(|e| format!("ffmpeg failed: {e}"))?;
        if !conv.status.success() {
            return Err(format!("Could not decode audio: {}", String::from_utf8_lossy(&conv.stderr)));
        }
        transcribe_wav_blocking(&wav2)
    })
    .await
    .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&wav);
    result
}

pub fn transcribe_wav_blocking(wav: &Path) -> Result<String, String> {
    let output = Command::new(transcribe_script())
        .arg(wav)
        .output()
        .map_err(|e| format!("Failed to run transcription script: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines().map(str::trim) {
        if line.starts_with('{') && line.ends_with('}') {
            if let Ok(parsed) = serde_json::from_str::<TranscribeOutput>(line) {
                if let Some(err) = parsed.error.filter(|e| !e.is_empty()) {
                    return Err(err);
                }
                return Ok(parsed.transcript.unwrap_or_default());
            }
        }
    }
    Ok(String::new())
}
