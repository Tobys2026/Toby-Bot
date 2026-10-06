#!/home/admin/.hermes/tools/python-3.14.7+20260901-linux-x64/bin/python3
import os
import sys
import json

os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["TRANSFORMERS_OFFLINE"] = "1"
os.environ["ORT_ENABLE_TELEMETRY"] = "0"
os.environ.pop("PYTHONHOME", None)
os.environ.pop("PYTHONPATH", None)
os.environ.pop("VIRTUAL_ENV", None)

sys.path.insert(0, "/home/admin/.hermes/hermes-agent")

try:
    import hermes_bootstrap
    from tools.voice_mode import transcribe_recording
except Exception as e:
    print(json.dumps({"transcript": "", "error": str(e)}))
    sys.exit(1)

def main():
    if len(sys.argv) < 2:
        print(json.dumps({"transcript": "", "error": "No audio path provided"}))
        sys.exit(1)

    wav_path = sys.argv[1]
    if not os.path.exists(wav_path):
        print(json.dumps({"transcript": "", "error": "File does not exist"}))
        sys.exit(1)

    try:
        res = transcribe_recording(wav_path)
        transcript = (res.get("transcript") or "").strip()
        print(json.dumps({"transcript": transcript, "success": True}))
    except Exception as e:
        print(json.dumps({"transcript": "", "error": str(e)}))

if __name__ == "__main__":
    main()
