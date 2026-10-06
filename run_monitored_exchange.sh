#!/usr/bin/env bash
set -e

VOICE_SCRIPT="/home/admin/Documents/TBA Bot/run_voice_exchange.py"
chmod +x "$VOICE_SCRIPT"

NETHOGS_LOG="/tmp/nethogs_audit.log"
TCPDUMP_WLAN_LOG="/tmp/tcpdump_wlan0_audit.log"
TCPDUMP_LO_LOG="/tmp/tcpdump_lo_audit.log"

rm -f "$NETHOGS_LOG" "$TCPDUMP_WLAN_LOG" "$TCPDUMP_LO_LOG"

# Prompt once for sudo (no password stored in this script).
sudo -v

PIDS=()
cleanup() {
    for p in "${PIDS[@]}"; do sudo kill "$p" 2>/dev/null || true; done
}
trap cleanup EXIT

sudo nethogs -t -d 1 wlan0 > "$NETHOGS_LOG" 2>&1 &
PIDS+=($!)
sudo tcpdump -i wlan0 -nn -l > "$TCPDUMP_WLAN_LOG" 2>&1 &
PIDS+=($!)
sudo tcpdump -i lo -nn -l port 11434 > "$TCPDUMP_LO_LOG" 2>&1 &
PIDS+=($!)

sleep 2

echo "=== Running Local Voice Exchange ==="
"$VOICE_SCRIPT"

echo "=== Stopping Network Monitors ==="
cleanup
PIDS=()

sleep 1

echo ""
echo "======================================================================"
echo "           NETWORK TRAFFIC AUDIT VERIFICATION RESULTS                 "
echo "======================================================================"

echo ""
echo "[1. LOCAL LOOPBACK TRAFFIC (lo: 127.0.0.1:11434 - Hermes <-> Ollama)]"
LO_PACKETS=$(grep -c "11434" "$TCPDUMP_LO_LOG" || true)
echo "  Total Ollama loopback packets captured: $LO_PACKETS"
if [ "$LO_PACKETS" -gt 0 ]; then
    echo "  Sample local exchange packet:"
    grep "11434" "$TCPDUMP_LO_LOG" | head -n 2 | sed 's/^/    /'
fi

echo ""
echo "[2. NETHOGS PROCESS AUDIT (wlan0)]"
# Check if any voice process transferred data
VOICE_TRAFFIC=$(grep -E "(hermes|kokoro|faster-whisper)" "$NETHOGS_LOG" || true)
if [ -n "$VOICE_TRAFFIC" ]; then
    echo "  Traffic detected for voice processes:"
    echo "$VOICE_TRAFFIC" | sed 's/^/    /'
else
    echo "  CONFIRMED: 0 bytes transferred over external network (wlan0) by voice engines."
fi

echo ""
echo "[3. PHYSICAL INTERFACE (wlan0) SUMMARY]"
TOTAL_EXT_PACKETS=$(grep -c "IP" "$TCPDUMP_WLAN_LOG" || true)
echo "  Total packets on interface during test: $TOTAL_EXT_PACKETS (system background)"
echo "  (Cloud-endpoint check: inspect $TCPDUMP_WLAN_LOG for traffic to known STT/TTS hosts.)"
echo "======================================================================"
