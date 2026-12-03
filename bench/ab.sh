#!/usr/bin/env bash
# Interleaved A/B benchmark (DESIGN §13.6): seedpipe vs the frozen prototype.
#
# Each round runs every engine as a fresh process with an empty cache, on the same
# torrent; the order alternates between rounds. Per run:
#   speed:  time to metadata, sequential 400MB from 0 (and its first byte),
#           first 1MB at 5 fixed seek points, 300MB from 60%, two parallel 150MB
#           streams, 15 seeks 1s apart, 15 seeks 10s apart (golden-ratio offsets)
#   RAM:    peak RSS and phys_footprint while streaming, both again after IDLE_WAIT
#   health: failed or short reads, process alive, CPU time
# Results go to bench/history/<stamp>.tsv and .json; a summary with medians and
# the §12 targets is printed at the end.
#
# Env: ROUNDS (3), ENGINES ("sp proto"), CACHE_MB (64), WARM (20), IDLE_WAIT (75),
#      SEEK10 (1: run the 10s-spaced series), SP_BIN, PROTO_BIN, BENCH_MAGNET,
#      SP_EXTRA (extra `seedpipe stream` flags), SPX_EXTRA (flags for the `spx`
#      variant), PROTO_EXTRA.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
H="$ROOT/bench/history"
RUNS="$ROOT/bench/.runs"
SP_BIN="${SP_BIN:-$ROOT/target/release/seedpipe}"
PROTO_BIN="${PROTO_BIN:-$ROOT/../silo-rs/target/release/silo-rs}"
ROUNDS="${ROUNDS:-3}"
ENGINES="${ENGINES:-sp proto}"
CACHE_MB="${CACHE_MB:-64}"
WARM="${WARM:-20}"
IDLE_WAIT="${IDLE_WAIT:-75}"
SEEK10="${SEEK10:-1}"
SP_HTTP="${SP_HTTP:-127.0.0.1:8097}"
PROTO_HTTP=127.0.0.1:8098
# Ubuntu live-server ISO: large, well seeded, legal (the prototype's bench torrent).
BENCH_MAGNET="${BENCH_MAGNET:-magnet:?xt=urn:btih:e4f19cf636409b72571766c2ae89c98fc21a109d&dn=ubuntu-26.04.1-live-server-amd64.iso&tr=https%3A%2F%2Ftorrent.ubuntu.com%2Fannounce&tr=https%3A%2F%2Fipv6.torrent.ubuntu.com%2Fannounce}"

MB=1048576
die() { echo "error: $*" >&2; exit 1; }
log() { echo "  $*"; }

command -v jq >/dev/null || die "jq not found"
mkdir -p "$H" "$RUNS"
HASH="$(echo "$BENCH_MAGNET" | sed -E 's/.*btih:([0-9a-fA-F]{40}).*/\1/' | tr 'A-F' 'a-f')"
[ ${#HASH} -eq 40 ] || die "BENCH_MAGNET needs a hex btih"

to_mb() { awk '{v=$1; u=$2; if (u=="KB") v/=1024; else if (u=="GB") v*=1024; else if (u=="B") v/=1048576; printf "%.0f", v}'; }
footprint_mb() {
  command -v footprint >/dev/null || { echo 0; return; }
  footprint -p "$1" 2>/dev/null | awk '/phys_footprint:/{print $2, $3; exit}' | to_mb
}
rss_mb() { ps -o rss= -p "$1" 2>/dev/null | awk '{printf "%.0f", $1/1024}'; }
cpu_s() { ps -o time= -p "$1" 2>/dev/null | awk -F: '{s=0; for(i=1;i<=NF;i++) s=s*60+$i; printf "%.1f", s}'; }
now() { perl -MTime::HiRes=time -e 'printf "%.3f", time'; }
mbs() { awk -v b="$1" -v t="$2" 'BEGIN{printf "%.1f", (t>0 ? b/1048576/t : 0)}'; }

wait_http() {
  local i
  for i in $(seq 1 100); do curl -s -m 1 -o /dev/null "$1" && return 0; sleep 0.1; done
  return 1
}

# ---- engine adapters: start_<e> DIR sets PID; add_<e> sets URL ----

start_proto() {
  # shellcheck disable=SC2086
  nohup "$PROTO_BIN" serve --http "$PROTO_HTTP" --cache-mb "$CACHE_MB" --idle-secs 60 ${PROTO_EXTRA:-} \
    >"$1/server.log" 2>&1 &
  PID=$!
  API="http://$PROTO_HTTP"
  wait_http "$API/api/torrents"
}
add_proto() {
  curl -s -m 300 -X POST "$API/api/torrents" -H 'Content-Type: application/json' \
    -d "$(jq -n --arg l "$BENCH_MAGNET" '{link:$l}')" | jq -e .hash >/dev/null || return 1
  URL="$API/stream/$HASH/0"
}

start_sp() {
  SP_DIR="$1"
  # shellcheck disable=SC2086
  nohup "$SP_BIN" stream "$BENCH_MAGNET" --listen "$SP_HTTP" --cache "${CACHE_MB}MiB" \
    --print-url ${SP_EXTRA:-} >"$1/url.txt" 2>"$1/server.log" &
  PID=$!
}
add_sp() {
  local i
  for i in $(seq 1 3000); do
    if [ -s "$SP_DIR/url.txt" ]; then URL="$(head -1 "$SP_DIR/url.txt")"; return 0; fi
    kill -0 "$PID" 2>/dev/null || return 1
    sleep 0.1
  done
  return 1
}

# A second seedpipe variant for A/B of flags: SPX_EXTRA, on its own port.
start_spx() {
  local saved="${SP_EXTRA:-}"
  SP_EXTRA="${SPX_EXTRA:-}" SP_HTTP=127.0.0.1:8096 start_sp "$1"
  SP_EXTRA="$saved"
}
add_spx() { add_sp; }

# ---- measurements ----

ERRORS=0
# fetch START LEN TIMEOUT -> "seconds ttfb"; counts errors (non-206, short read, timeout)
fetch() {
  local out code size t ttfb
  out="$(curl -s -o /dev/null -m "$3" -r "$1-$(($1 + $2 - 1))" \
    -w '%{http_code} %{size_download} %{time_total} %{time_starttransfer}' "$URL")"
  read -r code size t ttfb <<<"$out"
  if [ "$code" != 206 ] || [ "$size" != "$2" ]; then
    ERRORS=$((ERRORS + 1))
    echo "    request $1+$2: code=$code size=$size (expected $2)" >&2
    echo "$3 $3"
    return
  fi
  echo "$t $ttfb"
}

sampler() {
  while kill -0 "$1" 2>/dev/null; do
    echo "$(rss_mb "$1") $(footprint_mb "$1")" >>"$2"
    sleep 1
  done
}

# stats over whitespace-separated numbers -> "p50 p90 max"
stats() {
  echo "$@" | tr ' ' '\n' | grep . | sort -n | awk '{a[NR]=$1} END {
    if (NR == 0) { print "0 0 0"; exit }
    i90 = int(NR * 0.9 + 0.999); if (i90 > NR) i90 = NR
    printf "%.3f %.3f %.3f", a[int((NR + 1) / 2)], a[i90], a[NR] }'
}

# N seeks, SPACING seconds apart, at golden-ratio offsets (seeded so runs differ
# from the 5 fixed points but engines get the same offsets).
seek_series() {
  local n="$1" spacing="$2" seed="$3" i off t ttfb times=""
  for i in $(seq 1 "$n"); do
    off="$(awk -v l="$LEN" -v i="$((i + seed))" 'BEGIN{x = (i * 0.6180339887) % 1; printf "%d", x * (l - 2097152)}')"
    read -r t ttfb <<<"$(fetch "$off" "$MB" 60)"
    times="$times $t"
    sleep "$spacing"
  done
  echo "$times"
}

run_one() {
  local engine="$1" round="$2" dir t0 meta r t ttfb
  dir="$RUNS/$STAMP-$round-$engine"
  mkdir -p "$dir"
  ERRORS=0
  echo "== round $round: $engine"
  if ! "start_$engine" "$dir"; then
    log "FAILED to start (see $dir/server.log)"
    printf '%s\t%s\tstart-failed\n' "$engine" "$round" >>"$RESULTS"
    return
  fi
  : >"$dir/mem.txt"
  sampler "$PID" "$dir/mem.txt" &
  local spid=$!
  t0="$(now)"
  if ! "add_$engine"; then
    log "FAILED: no metadata (see $dir/server.log)"
    kill "$PID" "$spid" 2>/dev/null
    printf '%s\t%s\tno-metadata\n' "$engine" "$round" >>"$RESULTS"
    return
  fi
  meta="$(awk -v a="$t0" -v b="$(now)" 'BEGIN{printf "%.2f", b-a}')"
  LEN="$(curl -sI "$URL" | tr -d '\r' | awk -F': ' 'tolower($1)=="content-length"{print $2}')"
  log "metadata in ${meta}s, file $((LEN / MB)) MB; warming ${WARM}s"
  sleep "$WARM"

  read -r t ttfb <<<"$(fetch 0 $((400 * MB)) 300)"
  local seq0 seq0_ttfb="$ttfb"
  seq0="$(mbs $((400 * MB)) "$t")"
  log "sequential 400MB @0: $seq0 MB/s (first byte ${ttfb}s)"

  local seeks="" s off
  for s in 15 35 55 75 90; do
    off=$((LEN / 100 * s))
    read -r t ttfb <<<"$(fetch "$off" "$MB" 60)"
    seeks="$seeks $t"
  done
  local fixed_p50 fixed_p90 fixed_max
  read -r fixed_p50 fixed_p90 fixed_max <<<"$(stats $seeks)"
  log "seek first 1MB at 15/35/55/75/90%:$seeks s"

  read -r t ttfb <<<"$(fetch $((LEN / 100 * 60)) $((300 * MB)) 300)"
  local seq2
  seq2="$(mbs $((300 * MB)) "$t")"
  log "sequential 300MB @60%: $seq2 MB/s"

  fetch $((LEN / 100 * 20)) $((150 * MB)) 300 >"$dir/c1" &
  local a=$!
  fetch $((LEN / 100 * 45)) $((150 * MB)) 300 >"$dir/c2" &
  local b=$!
  wait "$a" "$b"
  local tmax conc
  tmax="$(cat "$dir/c1" "$dir/c2" | awk '$1>m{m=$1} END{print m}')"
  conc="$(mbs $((300 * MB)) "$tmax")"
  log "2 parallel streams x150MB: $conc MB/s combined"

  local s1 s1_p50 s1_p90 s1_max
  s1="$(seek_series 15 1 0)"
  read -r s1_p50 s1_p90 s1_max <<<"$(stats $s1)"
  log "15 seeks 1s apart: p50 ${s1_p50}s p90 ${s1_p90}s max ${s1_max}s"
  local s10_p50=0 s10_p90=0 s10_max=0
  if [ "$SEEK10" = 1 ]; then
    local s10
    s10="$(seek_series 15 10 100)"
    read -r s10_p50 s10_p90 s10_max <<<"$(stats $s10)"
    log "15 seeks 10s apart: p50 ${s10_p50}s p90 ${s10_p90}s max ${s10_max}s"
  fi

  local peak_rss peak_fp
  peak_rss="$(awk '$1>m{m=$1} END{print m+0}' "$dir/mem.txt")"
  peak_fp="$(awk '$2>m{m=$2} END{print m+0}' "$dir/mem.txt")"
  log "waiting ${IDLE_WAIT}s idle"
  sleep "$IDLE_WAIT"
  local idle_rss idle_fp cpu alive=yes
  idle_rss="$(rss_mb "$PID")"
  idle_fp="$(footprint_mb "$PID")"
  cpu="$(cpu_s "$PID")"
  kill -0 "$PID" 2>/dev/null || alive=no
  log "memory peak rss ${peak_rss}MB footprint ${peak_fp}MB; idle rss ${idle_rss}MB footprint ${idle_fp}MB; cpu ${cpu}s; errors $ERRORS; alive $alive"
  kill -INT "$PID" 2>/dev/null
  for _ in $(seq 1 50); do kill -0 "$PID" 2>/dev/null || break; sleep 0.1; done
  kill "$PID" "$spid" 2>/dev/null
  printf '%s\t%s\tok\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "$engine" "$round" "$meta" "$seq0" "$seq0_ttfb" "$seq2" "$conc" "$fixed_p50" "$fixed_max" \
    "$s1_p50" "$s1_p90" "$s1_max" "$s10_p50" "$s10_p90" "$s10_max" \
    "$peak_rss" "$peak_fp" "$idle_rss" "$idle_fp" "$cpu" "$ERRORS" "$alive" >>"$RESULTS"
}

COLS="meta_s seq400_MBs seq_ttfb_s seq300_MBs parallel_MBs seek5_p50_s seek5_max_s seek1_p50_s seek1_p90_s seek1_max_s seek10_p50_s seek10_p90_s seek10_max_s peak_rss_MB peak_fp_MB idle_rss_MB idle_fp_MB cpu_s errors"

summary() {
  echo
  echo "Results: $RESULTS"
  echo "Median per engine (min-max). Higher is better for MB/s, lower for the rest."
  awk -F'\t' -v cols="$COLS" -v engines="$ENGINES" '
    BEGIN { nc = split(cols, names, " "); ne = split(engines, E, " ") }
    $3 == "ok" { e = $1; n[e]++; for (i = 1; i <= nc; i++) v[e, i, n[e]] = $(i + 3); if ($(nc + 4) != "yes") dead[e]++ }
    $3 != "ok" && NR > 1 { fail[$1]++ }
    function med(e, i,   k, j, t, a, c) {
      c = n[e]; for (k = 1; k <= c; k++) a[k] = v[e, i, k]
      for (k = 1; k <= c; k++) for (j = k + 1; j <= c; j++) if (a[j] + 0 < a[k] + 0) { t = a[k]; a[k] = a[j]; a[j] = t }
      return sprintf("%s (%s-%s)", a[int((c + 1) / 2)], a[1], a[c])
    }
    END {
      printf "%-14s", "metric"; for (k = 1; k <= ne; k++) printf " %-24s", E[k]; printf "\n"
      for (i = 1; i <= nc; i++) {
        printf "%-14s", names[i]
        for (k = 1; k <= ne; k++) printf " %-24s", (n[E[k]] ? med(E[k], i) : "-")
        printf "\n"
      }
      printf "%-14s", "runs ok"; for (k = 1; k <= ne; k++) printf " %-24s", n[E[k]] + 0 "/" n[E[k]] + fail[E[k]]; printf "\n"
      printf "%-14s", "crashed"; for (k = 1; k <= ne; k++) printf " %-24s", dead[E[k]] + 0; printf "\n"
    }' "$RESULTS"
  # JSON next to the TSV, one object per run.
  awk -F'\t' -v cols="engine round status $COLS alive" '
    BEGIN { nc = split(cols, names, " "); print "[" }
    NR > 1 { printf "%s{", (NR > 2 ? ",\n" : ""); for (i = 1; i <= NF && i <= nc; i++) {
      v = $i; q = (v ~ /^-?[0-9.]+$/) ? v : "\"" v "\""; printf "%s\"%s\":%s", (i > 1 ? "," : ""), names[i], q }
      printf "}" }
    END { print "\n]" }' "$RESULTS" >"${RESULTS%.tsv}.json"
  echo "JSON: ${RESULTS%.tsv}.json"
}

STAMP="$(date +%Y%m%d-%H%M%S)"
RESULTS="$H/$STAMP.tsv"
printf 'engine\tround\tstatus\t%s\talive\n' "$(echo $COLS | tr ' ' '\t')" >"$RESULTS"
echo "Benchmark: $ROUNDS rounds, cache ${CACHE_MB}MB, torrent $HASH, engines: $ENGINES"
for round in $(seq 1 "$ROUNDS"); do
  order="$ENGINES"
  if [ $((round % 2)) -eq 0 ]; then order="$(echo "$ENGINES" | awk '{for (i = NF; i > 0; i--) printf "%s ", $i}')"; fi
  for e in $order; do run_one "$e" "$round"; done
done
summary
