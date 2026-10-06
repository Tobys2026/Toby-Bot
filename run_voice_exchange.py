#!/home/admin/.hermes/tools/python-3.14.7+20260901-linux-x64/bin/python3
import os, sys, time, json, subprocess

os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["TRANSFORMERS_OFFLINE"] = "1"
os.environ["ORT_ENABLE_TELEMETRY"] = "0"
os.environ.pop('PYTHONHOME', None)
os.environ.pop('PYTHONPATH', None)
os.environ.pop('VIRTUAL_ENV', None)
sys.path.insert(0, '/home/admin/.hermes/hermes-agent')
import hermes_bootstrap

from tools.voice_mode import AudioRecorder, transcribe_recording, play_audio_file
from tools.tts_tool import text_to_speech_tool
from openai import OpenAI
from hermes_cli.config import load_config

def main():
    print("=" * 70)
    print("HERMES AGENT LOCAL VOICE EXCHANGE")
    print(f"Process PID: {os.getpid()}")
    print("Engines:")
    print("  STT: faster-whisper (local, base model, int8 CPU)")
    print("  LLM: Hermes-4-14B (local, Ollama at 127.0.0.1:11434)")
    print("  TTS: Kokoro v1.0 ONNX (local, af_heart voice)")
    print("=" * 70)

    query_wav = "/tmp/query_france.wav"
    if not os.path.exists(query_wav):
        print("Preparing spoken query audio...")
        subprocess.run(["/home/admin/.local/bin/kokoro-tts", "--text", "What is the capital of France?", "--out", query_wav], check=True)

    start_time = time.time()
    print(f"\n[TIME {time.strftime('%X')}] ---> STARTING COMPLETE VOICE EXCHANGE LOOP <---")

    # Step 1: Microphone recording loop
    print("\n[STEP 1 - MICROPHONE INPUT]")
    print("  Initializing AudioRecorder (sounddevice stream + VAD)...")
    rec = AudioRecorder()
    silence_detected = []
    def on_silence():
        print("  ✓ AudioRecorder detected silence after speech!")
        silence_detected.append(True)

    rec.start(on_silence_stop=on_silence)
    print("  Streaming speech query into default microphone via VirtualMic...")
    subprocess.run(["paplay", "-d", "VirtualMic", query_wav], check=True)

    wait_start = time.time()
    while not silence_detected and time.time() - wait_start < 8:
        time.sleep(0.15)

    recorded_wav = rec.stop()
    print(f"  ✓ Microphone captured audio saved to: {recorded_wav} ({os.path.getsize(recorded_wav):,} bytes)")

    # Step 2: Local STT (faster-whisper)
    print("\n[STEP 2 - LOCAL STT (faster-whisper)]")
    stt_start = time.time()
    stt_result = transcribe_recording(recorded_wav)
    stt_dur = time.time() - stt_start
    transcript = stt_result.get("transcript", "").strip()
    print(f"  ✓ Transcribed in {stt_dur:.2f}s")
    print(f"  ✓ Provider: {stt_result.get('provider')} (model: faster-whisper base)")
    print(f"  ✓ Transcript text: \"{transcript}\"")

    # Step 3: Local LLM Inference (Hermes-4-14B via Ollama)
    print("\n[STEP 3 - LOCAL LLM INFERENCE (Hermes-4-14B via Ollama)]")
    cfg = load_config()
    model_name = cfg.get("model", {}).get("default", "hf.co/gabriellarson/Hermes-4-14B-GGUF:Q4_K_M")
    base_url = cfg.get("model", {}).get("base_url", "http://localhost:11434/v1")
    print(f"  Connecting to local endpoint: {base_url} (model: {model_name})")

    client = OpenAI(base_url=base_url, api_key="no-key")
    llm_start = time.time()
    completion = client.chat.completions.create(
        model=model_name,
        messages=[
            {"role": "user", "content": f"{transcript} Answer concisely in one sentence."}
        ],
        max_tokens=600
    )
    llm_dur = time.time() - llm_start
    reply = completion.choices[0].message.content.strip()
    print(f"  ✓ Response received in {llm_dur:.2f}s")
    print(f"  ✓ LLM Output: \"{reply}\"")

    # Step 4: Local TTS (Kokoro)
    print("\n[STEP 4 - LOCAL TTS (Kokoro)]")
    tts_start = time.time()
    tts_raw = text_to_speech_tool(text=reply)
    tts_dur = time.time() - tts_start
    tts_res = json.loads(tts_raw) if isinstance(tts_raw, str) else tts_raw
    tts_file = tts_res.get("file_path", "")
    print(f"  ✓ Synthesized in {tts_dur:.2f}s")
    print(f"  ✓ Provider: {tts_res.get('provider')}")
    print(f"  ✓ Audio output: {tts_file} ({os.path.getsize(tts_file):,} bytes)")

    # Step 5: Playback
    print("\n[STEP 5 - AUDIO PLAYBACK]")
    play_audio_file(tts_file)
    print("  ✓ Audio playback completed.")

    total_dur = time.time() - start_time
    print(f"\n[TIME {time.strftime('%X')}] ---> VOICE EXCHANGE FINISHED SUCCESSFULLY ({total_dur:.2f}s) <---")

if __name__ == "__main__":
    main()
