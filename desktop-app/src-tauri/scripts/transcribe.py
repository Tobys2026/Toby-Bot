"""Local speech-to-text with faster-whisper. Runs offline once the model is cached.

Usage:
    transcribe.py AUDIO [--model small] [--segments]
    transcribe.py --download [--model small]

Prints one JSON line: {"transcript", "language", "duration", "segments"} or {"error"}.
The app runs this with ~/.tobybot/stt-venv/bin/python (see voice.rs).
"""

import json
import os
import sys


def emit(obj):
    print(json.dumps(obj), flush=True)


def load_wav(path):
    """16 kHz mono 16-bit WAV (the app converts with ffmpeg first) as float32 samples.

    Read with the standard library rather than faster-whisper's PyAV decoder, whose API
    changes between PyAV releases.
    """
    import wave

    import numpy as np

    with wave.open(path, "rb") as w:
        if w.getsampwidth() != 2 or w.getnchannels() != 1 or w.getframerate() != 16000:
            raise ValueError("expected 16 kHz mono 16-bit WAV")
        frames = w.readframes(w.getnframes())
    return np.frombuffer(frames, dtype=np.int16).astype(np.float32) / 32768.0


def main():
    args = sys.argv[1:]
    model_name = os.environ.get("TOBYBOT_STT_MODEL", "small")
    if "--model" in args:
        i = args.index("--model")
        if i + 1 < len(args):
            model_name = args[i + 1]
        del args[i : i + 2]
    download = "--download" in args
    want_segments = "--segments" in args
    paths = [a for a in args if not a.startswith("--")]

    # Never reach the network while transcribing; only an explicit --download may fetch the model.
    if not download:
        os.environ["HF_HUB_OFFLINE"] = "1"
    os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"

    try:
        from faster_whisper import WhisperModel
    except Exception as e:  # noqa: BLE001
        emit({"error": f"faster-whisper is not installed in this Python ({sys.executable}): {e}"})
        return 1

    try:
        model = WhisperModel(
            model_name,
            device=os.environ.get("TOBYBOT_STT_DEVICE", "cpu"),
            compute_type=os.environ.get("TOBYBOT_STT_COMPUTE", "int8"),
        )
    except Exception as e:  # noqa: BLE001
        hint = "" if download else f" Download it once with: {sys.executable} {__file__} --download --model {model_name}"
        emit({"error": f"Could not load speech model '{model_name}': {e}.{hint}"})
        return 1

    if download:
        emit({"transcript": "", "downloaded": model_name})
        return 0

    if not paths or not os.path.exists(paths[0]):
        emit({"error": "No audio file given or it does not exist"})
        return 1

    try:
        audio = load_wav(paths[0])
        # vad_filter stays off: it would load a bundled third-party VAD model.
        segments, info = model.transcribe(audio, beam_size=5, vad_filter=False)
        # Whisper invents words ("You", "Thank you.") for silence and noise; drop segments it
        # rates as probably not speech.
        segs = [
            {"start": round(s.start, 2), "end": round(s.end, 2), "text": s.text.strip()}
            for s in segments
            if not (s.no_speech_prob > 0.5 and s.avg_logprob < -0.7)
        ]
    except Exception as e:  # noqa: BLE001
        emit({"error": f"Transcription failed: {e}"})
        return 1

    emit(
        {
            "transcript": " ".join(s["text"] for s in segs if s["text"]).strip(),
            "language": info.language,
            "duration": round(info.duration, 2),
            "segments": segs if want_segments else [],
        }
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
