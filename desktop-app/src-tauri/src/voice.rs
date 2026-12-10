//! Local speech: Kokoro TTS for output, the faster-whisper script for input.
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
    let wav = PathBuf::from(format!("/dev/shm/tobybot-tts_{}.wav", crate::uuid_simple()));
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

#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct Transcript {
    #[serde(default)]
    pub transcript: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub segments: Vec<Segment>,
    #[serde(default)]
    error: Option<String>,
}

impl Transcript {
    /// Plain text, with `[mm:ss]` stamps per segment for recordings longer than a minute.
    pub fn render(&self) -> String {
        if self.duration.unwrap_or(0.0) < 60.0 || self.segments.is_empty() {
            return self.transcript.clone();
        }
        self.segments
            .iter()
            .filter(|s| !s.text.is_empty())
            .map(|s| {
                let t = s.start as u64;
                if t >= 3600 {
                    format!("[{}:{:02}:{:02}] {}", t / 3600, (t % 3600) / 60, t % 60, s.text)
                } else {
                    format!("[{:02}:{:02}] {}", t / 60, t % 60, s.text)
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The script ships inside the binary and is written next to the speech venv, so release
/// builds don't depend on the source tree.
const TRANSCRIBE_PY: &str = include_str!("../scripts/transcribe.py");

pub fn stt_venv() -> PathBuf {
    crate::settings::data_dir().join("stt-venv")
}

fn transcribe_script() -> Result<PathBuf, String> {
    let path = crate::settings::data_dir().join("stt").join("transcribe.py");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(TRANSCRIBE_PY) {
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new("/tmp"))).map_err(|e| e.to_string())?;
        std::fs::write(&path, TRANSCRIBE_PY).map_err(|e| format!("Could not install the transcription script: {e}"))?;
    }
    Ok(path)
}

fn stt_python() -> PathBuf {
    let venv = stt_venv().join("bin").join("python");
    if venv.exists() {
        venv
    } else {
        PathBuf::from("python3")
    }
}

/// Whether local speech-to-text is installed (the venv exists).
pub fn stt_available() -> bool {
    stt_venv().join("bin").join("python").exists()
}

/// Converts any audio/video file ffmpeg can read to 16 kHz mono WAV in RAM, then transcribes it.
pub async fn transcribe_detailed(input: &Path) -> Result<Transcript, String> {
    let wav = PathBuf::from(format!("/dev/shm/tobybot-stt_{}.wav", crate::uuid_simple()));
    let input = input.to_path_buf();
    let wav2 = wav.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<Transcript, String> {
        let conv = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(&input)
            .args(["-vn", "-ac", "1", "-ar", "16000"])
            .arg(&wav2)
            .output()
            .map_err(|e| format!("ffmpeg failed: {e}"))?;
        if !conv.status.success() {
            return Err(format!("Could not decode audio: {}", String::from_utf8_lossy(&conv.stderr).trim()));
        }
        run_transcriber(&wav2, true)
    })
    .await
    .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&wav);
    result
}

/// Transcribes any audio file ffmpeg can read.
pub async fn transcribe(input: &Path) -> Result<String, String> {
    transcribe_detailed(input).await.map(|t| t.transcript)
}

fn run_transcriber(wav: &Path, segments: bool) -> Result<Transcript, String> {
    let mut cmd = Command::new(stt_python());
    cmd.arg(transcribe_script()?)
        .arg(wav)
        .args(["--model", &crate::settings::get().stt_model]);
    if segments {
        cmd.arg("--segments");
    }
    // A stray PYTHONHOME/PYTHONPATH from the environment would break the venv.
    cmd.env_remove("PYTHONHOME").env_remove("PYTHONPATH").env_remove("VIRTUAL_ENV");
    let output = cmd.output().map_err(|e| format!("Failed to run the transcription script: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines().map(str::trim).rev() {
        if line.starts_with('{') && line.ends_with('}') {
            if let Ok(parsed) = serde_json::from_str::<Transcript>(line) {
                if let Some(err) = parsed.error.clone().filter(|e| !e.is_empty()) {
                    return Err(err);
                }
                return Ok(parsed);
            }
        }
    }
    let err = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "Transcription produced no result. {}",
        crate::tools::truncate(err.trim(), 400)
    ))
}

/// Downloads a speech model once (the only time transcription touches the network).
pub async fn download_model(model: &str) -> Result<String, String> {
    if !stt_available() {
        return Err(format!(
            "Speech-to-text isn't installed. Create it with: python3 -m venv {v} && {v}/bin/pip install faster-whisper",
            v = stt_venv().display()
        ));
    }
    if !matches!(model, "tiny" | "base" | "small" | "medium" | "large-v3") {
        return Err("Unknown model".into());
    }
    let script = transcribe_script()?;
    let model = model.to_string();
    let out = tokio::task::spawn_blocking(move || {
        Command::new(stt_python())
            .arg(script)
            .args(["--download", "--model", &model])
            .env_remove("PYTHONHOME")
            .env_remove("PYTHONPATH")
            .output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or("");
    let v: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
    match v.get("error").and_then(|e| e.as_str()) {
        Some(e) => Err(e.to_string()),
        None if out.status.success() => Ok(format!(
            "Speech model '{}' is ready.",
            v.get("downloaded").and_then(|d| d.as_str()).unwrap_or("?")
        )),
        None => Err(crate::tools::truncate(String::from_utf8_lossy(&out.stderr).trim(), 300)),
    }
}

pub fn transcribe_wav_blocking(wav: &Path) -> Result<String, String> {
    run_transcriber(wav, false).map(|t| t.transcript)
}
