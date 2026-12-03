#!/usr/bin/env bash
# Seeks after idle (diagnosis): N seeks SPACING s apart on a fresh seedpipe with -vv
# logs, then each seek's time next to the scheduler's view just before it.
# Env: N (6), SPACING (10), WARM (20), SP_EXTRA, BENCH_MAGNET.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
N="${N:-6}"; SPACING="${SPACING:-10}"; WARM="${WARM:-20}"
MAGNET="${BENCH_MAGNET:-magnet:?xt=urn:btih:e4f19cf636409b72571766c2ae89c98fc21a109d&tr=https%3A%2F%2Ftorrent.ubuntu.com%2Fannounce}"
D="$ROOT/bench/.runs/seek-idle-$(date +%H%M%S)"; mkdir -p "$D"
# shellcheck disable=SC2086
"$ROOT/target/release/seedpipe" -vv stream "$MAGNET" --listen 127.0.0.1:8095 --print-url ${SP_EXTRA:-} \
  >"$D/url.txt" 2>"$D/log.txt" &
PID=$!; trap 'kill -INT $PID 2>/dev/null' EXIT
for _ in $(seq 1 600); do [ -s "$D/url.txt" ] && break; sleep 0.1; done
URL="$(head -1 "$D/url.txt")"
LEN="$(curl -sI "$URL" | tr -d '\r' | awk -F': ' 'tolower($1)=="content-length"{print $2}')"
sleep "$WARM"
for i in $(seq 1 "$N"); do
  off="$(awk -v l="$LEN" -v i="$((i + 50))" 'BEGIN{x = (i * 0.6180339887) % 1; printf "%d", x * (l - 2097152)}')"
  before="$(grep ' sched ' "$D/log.txt" | tail -1 | grep -oE 'peers=[0-9]+ unchoked=[0-9]+')"
  t="$(curl -s -o /dev/null -m 60 -r "$off-$((off + 1048575))" -w '%{time_total}' "$URL")"
  echo "seek $i: ${t}s   (before: $before)"
  sleep "$SPACING"
done
echo "log: $D/log.txt"
