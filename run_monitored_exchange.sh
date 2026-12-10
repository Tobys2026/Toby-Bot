#!/usr/bin/env bash
# Network audit for a voice exchange in the Toby Bot desktop app.
#
# Captures all traffic while you talk to the app and lists every address this
# machine sent packets to. It watches the whole machine, so close browsers and
# other networked apps first; it cannot tell which program sent a packet.
#
# Exit status: 0 nothing left the machine, 1 something did (review the list),
# 2 inconclusive (nothing was verified).
set -euo pipefail

inconclusive() { echo "INCONCLUSIVE: $*" >&2; exit 2; }

command -v tcpdump >/dev/null || inconclusive "tcpdump is not installed."
sudo -v || inconclusive "sudo is needed to capture packets."

LOG=$(mktemp)
ERR=$(mktemp)
PID=""
stop_capture() {
    [ -n "$PID" ] || return 0
    sudo kill "$PID" 2>/dev/null || true
    wait "$PID" 2>/dev/null || true
    PID=""
}
trap stop_capture EXIT

sudo tcpdump -i any -nn -l -q >"$LOG" 2>"$ERR" &
PID=$!
sleep 2
capturing() { jobs -rp | grep -qx "$PID"; }
capturing || inconclusive "capture did not start: $(cat "$ERR")"

read -r -p "Do one voice exchange in the app, wait for the spoken reply, then press Enter. "
sleep 1
capturing || inconclusive "capture stopped early: $(cat "$ERR")"
stop_capture

grep -Eq '(127\.0\.0\.1|::1)\.11434' "$LOG" ||
    inconclusive "no traffic to Ollama was captured, so no exchange was observed. Log: $LOG"

# Lines look like: <time> <interface> <In|Out> IP <source> > <destination>: ...
DESTINATIONS=$(awk '$2 != "lo" && $3 == "Out" && $4 ~ /^IP6?$/ { sub(/:$/, "", $7); print $7 }' "$LOG" | sort | uniq -c | sort -rn)

echo "Full capture: $LOG"
if [ -z "$DESTINATIONS" ]; then
    echo "PASS: Ollama was used and no IP packets left this machine."
    exit 0
fi
echo "REVIEW: packets left this machine (count, address.port):"
echo "$DESTINATIONS"
exit 1
