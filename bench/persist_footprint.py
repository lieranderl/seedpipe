#!/usr/bin/env python3
"""Measure macOS TV-profile startup and RSS using two release binaries.

Pass the build with --no-default-features first and the default build second.
"""
import argparse
import http.client
import json
import os
import select
import statistics
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit


def release_sizes(disabled, enabled, directory):
    stripped = directory / "stripped"
    for binary in (disabled, enabled):
        subprocess.run(["/usr/bin/strip", "-o", stripped, binary], check=True)
        print(binary, f"bytes={binary.stat().st_size}",
              f"stripped_bytes={stripped.stat().st_size}", flush=True)
        stripped.unlink()


def start(binary, state):
    env = {**os.environ, "SEEDPIPE_TOKEN": "footprint-fixture"}
    env.pop("SEEDPIPE_CONFIG", None)
    started = time.monotonic()
    child = subprocess.Popen([binary, "serve", "--profile", "tv", "--listen",
                              "127.0.0.1:0", "--no-dht", "--no-upnp",
                              "--state-dir", state],
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             env=env)
    try:
        if not select.select([child.stdout], [], [], 15)[0]:
            raise RuntimeError("daemon startup timed out")
        url = child.stdout.readline().decode().strip()
        if not url.startswith("http://"):
            raise RuntimeError(child.stderr.read().decode())
        socket = urlsplit(url)
        return child, http.client.HTTPConnection(socket.hostname, socket.port, timeout=15), started
    except BaseException:
        child.kill()
        child.wait()
        raise

def stop(child, conn):
    conn.close()
    if child.poll() is None:
        child.terminate()
    _, err = child.communicate(timeout=10)
    if child.returncode:
        raise RuntimeError(err.decode())

def request(conn, method, path, body=None):
    conn.request(method, path, body, {"Authorization": "Bearer footprint-fixture",
                                    "Content-Type": "application/x-bittorrent"})
    response = conn.getresponse()
    return response.status, json.loads(response.read())

def measure(binary, state, n):
    sizes, times = [], []
    for _ in range(5):
        child, conn, start_time = start(binary, state)
        try:
            status, records = request(conn, "GET", "/api/v1/torrents")
            times.append((time.monotonic() - start_time) * 1000)
            assert status == 200 and len(records) == n
            assert all(not r["loaded"] for r in records)
            time.sleep(0.4)
            sizes.append(int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(child.pid)])) / 1024)
        finally:
            stop(child, conn)
    db = Path(state) / "seedpipe.redb"
    print(f"n={n} median_rss_mib={statistics.median(sizes):.2f} runs={sizes} "
          f"median_ready_ms={statistics.median(times):.1f} "
          f"ready_runs={[round(t, 1) for t in times]} "
          f"db_bytes={db.stat().st_size if db.exists() else 0}", flush=True)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("disabled", type=Path)
    parser.add_argument("enabled", type=Path)
    args = parser.parse_args()
    disabled = args.disabled.resolve()
    enabled = args.enabled.resolve()
    with tempfile.TemporaryDirectory(prefix="seedpipe-persist-footprint-") as tmp:
        release_sizes(disabled, enabled, Path(tmp))
        measure(disabled, Path(tmp) / "disabled", 0)
        measure(enabled, Path(tmp) / "enabled", 0)
        state = Path(tmp) / "populated"
        count = 0
        for n in (100, 1000):
            child, conn, _ = start(enabled, state)
            try:
                for i in range(count, n):
                    torrent = (f"d4:infod6:lengthi5368709120e4:name12:fixture-{i:04d}"
                               "12:piece lengthi4194304e6:pieces25600:").encode() + b"\0" * 25600 + b"ee"
                    status, result = request(conn, "POST", "/api/v1/torrents", torrent)
                    assert status == 201 and result["persisted"], (status, result)
            finally:
                stop(child, conn)
            count = n
            measure(enabled, state, n)


if __name__ == "__main__":
    main()
