#!/usr/bin/env python3
"""Seek-only A/B of two seedpipe CLI builds on the Android box.

usage: ab_seek.py ORDER OUT.jsonl    (ORDER like "old new new old ...")
Binaries must be at /data/local/tmp/sp-<name>. One engine runs at a time on
127.0.0.1:7390 with its own state dir (kept across runs, so DHT stays warm).
"""
import json, os, re, subprocess, sys, time

IH = "5b1e0d988fc7a0c9e99bd852071681a59974b39f"
MAGNET = f"magnet:?xt=urn:btih:{IH}&tr=https%3A%2F%2Ftorrent.ubuntu.com%2Fannounce"
BASE = "http://127.0.0.1:7390"
SEEKS = [0.30, 0.62, 0.15, 0.91, 0.47, 0.78, 0.05, 0.55, 0.38, 0.70, 0.22, 0.85, 0.10, 0.66, 0.42, 0.96]
MIB = 1 << 20


def sh(cmd, timeout=200):
    return subprocess.run(["adb", "shell", cmd], capture_output=True, text=True, timeout=timeout).stdout


def api(method, path, body=None):
    data = "" if body is None else f"-H 'Content-Type: application/json' -d '{json.dumps(body)}'"
    out = sh(f"curl -s -m 60 -X {method} {data} -w '\\n%{{http_code}}' {BASE}{path}")
    text, _, code = out.rpartition("\n")
    try:
        return int(code), json.loads(text) if text.strip() else None
    except ValueError:
        return int(code or 0), text


def curl(url, rng, max_time=60):
    out = sh(f"curl -s -o /dev/null -m {max_time} -r {rng} -w '%{{http_code}} %{{size_download}} %{{time_total}}' '{url}'",
             timeout=max_time + 30)
    code, size, t = out.split()
    return int(code), int(size), float(t)


def stop_all():
    sh("for n in old new fix fixa head softa ramp; do pkill -x sp-$n; done; sleep 1")
    left = [l for l in sh("ps -A -o NAME").split() if l.startswith("sp-")]
    assert not left, f"engines still running: {left}"


def start(name):
    stop_all()
    sh(f"cd /data/local/tmp && (nohup ./sp-{name} serve --profile tv --cache 64MiB --listen 127.0.0.1:7390 "
       f"--state-dir /data/local/tmp/state-{os.environ.get('STATE') or name} > /data/local/tmp/sp-{name}.log 2>&1 &)")
    for _ in range(100):
        if sh(f"curl -s -m 2 {BASE}/healthz").strip() == "ok":
            running = [l for l in sh("ps -A -o NAME").split() if l.startswith("sp-")]
            assert running == [f"sp-{name}"], f"wrong engine on the port: {running}"
            return
        time.sleep(0.2)
    raise SystemExit(f"sp-{name} did not start:\n" + sh(f"tail -20 /data/local/tmp/sp-{name}.log"))


def run(name):
    start(name)
    api("DELETE", f"/api/v1/torrents/{IH}")
    time.sleep(10)
    t0 = time.monotonic()
    code, body = api("POST", "/api/v1/torrents", {"link": MAGNET})
    assert code in (200, 201), (code, body)
    while True:
        code, files = api("GET", f"/api/v1/torrents/{IH}/files")
        if code == 200 and files:
            break
        time.sleep(0.1)
    meta = time.monotonic() - t0
    f = max(files, key=lambda x: x["bytes"])
    size = f["bytes"]
    url = BASE + f["stream"]
    code, n, first = curl(url, f"0-{16 * MIB - 1}")
    assert code == 206 and n == 16 * MIB, (code, n)
    seeks = []
    for frac in SEEKS:
        a = int(size * frac) & ~0xFFFF
        code, n, t = curl(url, f"{a}-{a + 4 * MIB - 1}")
        assert code == 206 and n == 4 * MIB, (code, n)
        seeks.append(round(t, 2))
    code, st = api("GET", f"/api/v1/torrents/{IH}/status")
    peers = {k: v for k, v in (st or {}).items() if isinstance(v, (int, float)) and "peer" in k} if isinstance(st, dict) else {}
    api("DELETE", f"/api/v1/torrents/{IH}")
    stop_all()
    return {"build": name, "at": time.strftime("%H:%M:%S"), "metadata_s": round(meta, 2),
            "first16_s": round(first, 2), "seeks_s": seeks, "peers": peers}


if __name__ == "__main__":
    order, out = sys.argv[1].split(), sys.argv[2]
    for name in order:
        r = run(name)
        print(json.dumps(r), flush=True)
        with open(out, "a") as fh:
            fh.write(json.dumps(r) + "\n")
