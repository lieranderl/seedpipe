#!/usr/bin/env python3
"""Matched-peer A/B: seedpipe vs the frozen prototype against one local fixture swarm.

Both engines read the same 400 MiB range of a synthetic 512 MiB torrent (256 KiB
pieces) from eight local seeders, through the same tracker, with a 64 MiB cache.
Each arm is a fresh process; engine order alternates by round. Every read is
checked for HTTP 206, the expected Content-Range and the expected SHA-256.

Profiles (all seeders hold each request for at least DELAY before serving it):
  uniform    eight 7 MiB/s seeders, every piece, unchoke on interest
  mixed      25,14,7,4,2,2,1,1 MiB/s, every piece, unchoke on interest
  arrival    eight 7 MiB/s seeders, every piece; seeder i accepts the TCP
             connection but withholds its handshake until i * STAGGER s after
             the torrent is added. The clock starts when the torrent is added,
             so connection setup and late peers count against the read.
  late_unchoke  eight 7 MiB/s seeders, all connected before the read; seeder i
             stays choked until i * STAGGER s after the read opens
  sparse     14,7,7,7,7,4,2,1 MiB/s; each 2 MiB run of pieces has one to three
             holders drawn from a fixed seed (a lone holder is always a 7-14 MiB/s
             seeder), and every 16th run is held only by the 4 MiB/s seeder.
             Unchoke on interest.

For the gated profiles (arrival, late_unchoke), use_ms_* is the delay from a
seeder becoming usable (handshake reply or unchoke) to the engine's first
request to it: the engine-side part of "time to a usable peer".

Usage:
  python3 bench/matched_peers.py [--profiles uniform,mixed,arrival,late_unchoke,sparse]
                                 [--rounds 3] [--engines seedpipe,prototype]
                                 [--out bench/.runs/matched-<stamp>]

Writes <out>/results.tsv (one row per arm) and <out>/ramp.tsv (seeder-side
samples every 250 ms: connections, unchoked peers, unchoked peers with no
request outstanding, outstanding requests, wire bytes, HTTP bytes), plus each arm's logs in <out>/<profile>-<round>-<engine>/.
"""
import argparse
import asyncio
import csv
import hashlib
import itertools
import json
import os
from pathlib import Path
import random
import signal
import socket
from statistics import median
import struct
import time
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
MIB = 1024**2
PIECE = 256 * 1024
PIECES = 2048
READ = 400 * MIB
DELAY = 0.050
STAGGER = 0.5
RUN = 8  # pieces per availability run in the sparse profile (2 MiB)
SAMPLE = 0.25
REQUEST = struct.Struct("!III")
HEADER = struct.Struct("!I")
MAGIC = b"\x13BitTorrent protocol"
DATA = tuple(bytes(range(256))[i:] + bytes(range(256))[:i] for i in range(256))
DATA = tuple(piece * (PIECE // len(piece)) for piece in DATA)
HASHES = b"".join(hashlib.sha1(piece).digest() for piece in DATA) * (PIECES // len(DATA))
INFO = (f"d6:lengthi{PIECE * PIECES}e4:name11:matched.bin12:piece lengthi{PIECE}e"
        f"6:pieces{len(HASHES)}:").encode() + HASHES + b"7:privatei1ee"
INFO_HASH = hashlib.sha1(INFO).digest()
EXPECTED = hashlib.sha256()
for _p in range(READ // PIECE):
    EXPECTED.update(DATA[_p % len(DATA)])
EXPECTED = EXPECTED.hexdigest()



def sparse_holders():
    rng = random.Random(7)
    runs = []
    for run in range(PIECES // RUN):
        if run % 16 == 5:
            runs.append({5})  # the next critical run sits on one 4 MiB/s seeder
        else:
            count = rng.choice((1, 2, 2, 3))
            # A lone copy sits on a 7-14 MiB/s seeder, so the fixture's own ceiling stays
            # near the 56 MiB/s aggregate and the test measures piece routing, not supply.
            runs.append(set(rng.sample(range(5) if count == 1 else range(8), count)))
    return lambda piece: runs[piece // RUN]


STAGGERED = [i * STAGGER for i in range(8)]
PROFILES = {
    "uniform": {"rates": [7] * 8},
    "mixed": {"rates": [25, 14, 7, 4, 2, 2, 1, 1]},
    "arrival": {"rates": [7] * 8, "gate": "arrival", "after": STAGGERED},
    "late_unchoke": {"rates": [7] * 8, "gate": "unchoke", "after": STAGGERED},
    "sparse": {"rates": [14, 7, 7, 7, 7, 4, 2, 1], "holders": sparse_holders()},
}


def packet(msg, body=b""):
    return HEADER.pack(1 + len(body)) + bytes((msg,)) + body


def port(server):
    return server.sockets[0].getsockname()[1]


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def bitfield(seeder, holders):
    bits = bytearray(PIECES // 8)
    for piece in range(PIECES):
        if holders is None or seeder in holders(piece):
            bits[piece // 8] |= 0x80 >> (piece % 8)
    return bytes(bits)


class Connection:
    def __init__(self, index):
        self.index = index
        self.pending = {}
        self.sent = 0
        self.unchoked = False
        self.usable_at = None  # handshake reply (arrival) or unchoke (late_unchoke)
        self.first_request = None


class Swarm:
    def __init__(self, profile, out):
        spec = PROFILES[profile]
        self.rates = spec["rates"]
        self.gate_kind = spec.get("gate")
        self.after = spec.get("after")
        holders = spec.get("holders")
        self.bitfields = [bitfield(i, holders) for i in range(len(self.rates))]
        self.out = out
        self.connections = set()
        self.servers = []
        self.serial = itertools.count()
        self.gates = []
        self.arm_connections = []
        self.wire = 0

    def reset_arm(self):
        """Per-arm state: close every gate (open at once without a stagger), zero the counters."""
        self.gates = [asyncio.Event() for _ in self.rates]
        if self.gate_kind is None:
            for gate in self.gates:
                gate.set()
        self.arm_connections = []
        self.wire = 0

    def open_gates(self, start):
        """Schedule each gate relative to `start` (gated profiles only)."""
        if self.gate_kind is None:
            return []
        loop = asyncio.get_running_loop()
        return [loop.call_at(loop.time() + max(0.0, start + after - time.monotonic()), gate.set)
                for gate, after in zip(self.gates, self.after)]

    def use_delays(self):
        """Per seeder, seconds from becoming usable to the engine's first request (None if never)."""
        best = {}
        for c in self.arm_connections:
            if c.usable_at is None:
                continue
            delay = None if c.first_request is None else c.first_request - c.usable_at
            if c.index not in best or (delay is not None and (best[c.index] is None or delay < best[c.index])):
                best[c.index] = delay
        return [best.get(i) for i in range(len(self.rates))]

    async def start(self):
        for index, rate in enumerate(self.rates):
            async def accept(reader, writer, index=index, rate=rate):
                await self.seed(reader, writer, index, rate)
            self.servers.append(await asyncio.start_server(accept, "127.0.0.1", 0))
        compact = b"".join(socket.inet_aton("127.0.0.1") + struct.pack("!H", port(server))
                           for server in self.servers)
        self.announce = b"d8:intervali30e5:peers" + str(len(compact)).encode() + b":" + compact + b"e"
        http = await asyncio.start_server(self.http, "127.0.0.1", 0)
        self.servers.append(http)
        base = f"http://127.0.0.1:{port(http)}"
        announce = (base + "/announce").encode()
        self.torrent = b"d8:announce" + str(len(announce)).encode() + b":" + announce + b"4:info" + INFO + b"e"
        (self.out / "matched.torrent").write_bytes(self.torrent)
        return base + "/matched.torrent"

    async def http(self, reader, writer):
        try:
            headers = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), 3)
            path = headers.split(b" ", 2)[1]
            payload = self.announce if path.startswith(b"/announce") else self.torrent
            writer.write(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: "
                         + str(len(payload)).encode() + b"\r\n\r\n" + payload)
            await writer.drain()
        except (EOFError, OSError, TimeoutError, asyncio.IncompleteReadError, asyncio.LimitOverrunError):
            pass
        finally:
            writer.close()

    async def seed(self, reader, writer, index, rate):
        state = Connection(index)
        self.arm_connections.append(state)
        queue = asyncio.Queue()
        tasks = []
        have = self.bitfields[index]
        gate = self.gates[index]

        async def send_blocks():
            available = 0
            while True:
                key, stamp = await queue.get()
                if state.pending.get(key) is not stamp:
                    continue
                piece, offset, amount = key
                finish = max(available, stamp[0] + DELAY) + amount / (rate * MIB)
                delay = finish - time.monotonic()
                if delay > 0:
                    await asyncio.sleep(delay)
                if state.pending.get(key) is not stamp:
                    continue
                data = DATA[piece % len(DATA)][offset:offset + amount]
                writer.write(packet(7, struct.pack("!II", piece, offset) + data))
                del state.pending[key]
                state.sent += amount
                self.wire += amount
                await writer.drain()
                available = max(finish, time.monotonic() - 0.001)

        async def unchoke():
            await gate.wait()
            writer.write(packet(1))
            await writer.drain()
            state.unchoked = True
            if self.gate_kind == "unchoke":
                state.usable_at = time.monotonic()

        try:
            handshake = await asyncio.wait_for(reader.readexactly(68), 5)
            if handshake[:20] != MAGIC or handshake[28:48] != INFO_HASH:
                return
            if self.gate_kind == "arrival":
                await gate.wait()  # the peer "arrives": its handshake reply is withheld until now
            peer_id = f"-FX0001-{next(self.serial):012d}".encode()
            writer.write(MAGIC + bytes(8) + INFO_HASH + peer_id + packet(5, have))
            await writer.drain()
            if self.gate_kind == "arrival":
                state.usable_at = time.monotonic()
            self.connections.add(state)
            tasks.append(asyncio.create_task(send_blocks()))
            while True:
                size = HEADER.unpack(await reader.readexactly(4))[0]
                if not size:
                    continue
                if size > MIB:
                    raise ValueError("oversized frame")
                frame = await reader.readexactly(size)
                msg = frame[0]
                if msg == 2 and not tasks[1:]:
                    if self.gate_kind == "unchoke":
                        tasks.append(asyncio.create_task(unchoke()))
                    else:
                        tasks.append(asyncio.create_task(asyncio.sleep(0)))
                        writer.write(packet(1))
                        await writer.drain()
                        state.unchoked = True
                elif msg in (6, 8) and len(frame) == 13:
                    key = REQUEST.unpack(frame[1:])
                    piece, offset, amount = key
                    if msg == 8:
                        state.pending.pop(key, None)
                    elif (state.unchoked and piece < PIECES and have[piece // 8] & (0x80 >> (piece % 8))
                          and 0 < amount <= 16384 and offset + amount <= PIECE and key not in state.pending):
                        stamp = (time.monotonic(),)
                        if state.first_request is None:
                            state.first_request = stamp[0]
                        state.pending[key] = stamp
                        queue.put_nowait((key, stamp))
        except (EOFError, OSError, TimeoutError, ValueError, asyncio.IncompleteReadError):
            pass
        finally:
            for task in tasks:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)
            self.connections.discard(state)
            writer.close()

    def snapshot(self):
        peers = list(self.connections)
        pending = [len(peer.pending) for peer in peers]
        idle = sum(p.unchoked and not p.pending for p in peers)
        return (len(peers), sum(p.unchoked for p in peers), idle, sum(pending), max(pending, default=0),
                self.wire)

    async def close(self):
        for server in self.servers:
            server.close()
            await server.wait_closed()


def request_json(url, body=None):
    req = urllib.request.Request(url, None if body is None else json.dumps(body).encode(),
                                 {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=5) as response:
        return json.load(response)


def fetch(url, progress):
    request = urllib.request.Request(url, headers={"Range": f"bytes=0-{READ - 1}"})
    start = time.monotonic()
    digest = hashlib.sha256()
    length = 0
    first = None
    with urllib.request.urlopen(request, timeout=30) as response:
        expected_range = f"bytes 0-{READ - 1}/{PIECE * PIECES}"
        if response.status != 206 or response.headers.get("Content-Range") != expected_range:
            raise RuntimeError(f"bad range response: {response.status}, {response.headers.get('Content-Range')}")
        while block := response.read(64 * 1024):
            if first is None:
                first = time.monotonic()
            digest.update(block)
            length += len(block)
            progress[0] = length
    elapsed = time.monotonic() - start
    if length != READ or digest.hexdigest() != EXPECTED:
        raise RuntimeError(f"length or SHA-256 mismatch ({length} bytes)")
    return elapsed, first - start, length


async def wait_for(probe, process, limit=12):
    until = time.monotonic() + limit
    while time.monotonic() < until:
        if process.returncode is not None:
            raise RuntimeError(f"engine exited: {process.returncode}")
        try:
            result = await probe()
        except (OSError, ValueError):
            result = None
        if result:
            return result
        await asyncio.sleep(0.1)
    raise RuntimeError("fixture did not become ready")


def median_known(values):
    known = [v for v in values if v is not None]
    return median(known) if known else None


def max_known(values):
    known = [v for v in values if v is not None]
    return max(known) if known else None


def ms(value):
    return "" if value is None else f"{value * 1000:.0f}"


def bytes_by(series, seconds):
    """HTTP bytes at the first sample at or after `seconds` (the read may finish earlier)."""
    for row in series:
        if row[0] >= seconds:
            return row[-1]
    return series[-1][-1]


async def arm(swarm, torrent, out, profile, round_no, engine):
    directory = out / f"{profile}-{round_no}-{engine}"
    directory.mkdir(exist_ok=True)
    api = f"http://127.0.0.1:{free_port()}"
    address = api.removeprefix("http://")
    if engine == "seedpipe":
        command = [
            str(ROOT / "target/release/seedpipe"), "-vv", "--log-file", str(directory / "scheduler.log"),
            "stream", str(out / "matched.torrent"), "--listen", address, "--cache", "64MiB",
            "--no-dht", "--no-upnp", "--print-url",
        ]
    else:
        command = [
            str(ROOT.parent / "silo-rs/target/release/silo-rs"), "serve", "--http", address,
            "--cache-mb", "64", "--no-upnp", "--ipv4-only",
        ]
    swarm.reset_arm()
    with (directory / "stdout.log").open("w") as stdout, (directory / "stderr.log").open("w") as stderr:
        proc = await asyncio.create_subprocess_exec(*command, stdout=stdout, stderr=stderr, cwd=directory,
                                                    env={**os.environ, "RUST_LOG": "warn"})
        timers = []
        try:
            if engine == "seedpipe":
                async def get_url():
                    return (directory / "stdout.log").read_text().strip()
                url = await wait_for(get_url, proc)
            else:
                async def ready():
                    await asyncio.to_thread(request_json, api + "/api/torrents")
                    return True
                await wait_for(ready, proc)
                await asyncio.to_thread(request_json, api + "/api/torrents", {"link": torrent})
                url = f"{api}/stream/{INFO_HASH.hex()}/0"

            if swarm.gate_kind != "arrival":
                async def all_connected():
                    return swarm.snapshot()[0] == len(swarm.rates)
                await wait_for(all_connected, proc)
                await asyncio.sleep(0.5)
            progress = [0]
            start = time.monotonic()
            timers = swarm.open_gates(start)
            series = []
            transfer = asyncio.create_task(asyncio.to_thread(fetch, url, progress))
            while not transfer.done():
                series.append((time.monotonic() - start, *swarm.snapshot(), progress[0]))
                await asyncio.sleep(SAMPLE)
            error = ""
            try:
                elapsed, ttfb, length = await transfer
            except (OSError, RuntimeError, TimeoutError) as exc:
                # Keep the arm: a stall is a result. The read timed out or failed verification.
                error = f"{type(exc).__name__}: {exc}"
                elapsed, ttfb, length = time.monotonic() - start, float("nan"), progress[0]
            series.append((time.monotonic() - start, *swarm.snapshot(), progress[0]))
            wire = series[-1][-2]
            delays = swarm.use_delays() if swarm.gate_kind else []
            row = {
                "profile": profile, "round": round_no, "engine": engine,
                "elapsed_s": f"{elapsed:.4f}", "MiB_s": f"{length / MIB / elapsed:.3f}",
                "first_body_s": f"{ttfb:.4f}",
                "http_MiB_5s": f"{bytes_by(series, 5.0) / MIB:.1f}",
                "http_MiB_10s": f"{bytes_by(series, 10.0) / MIB:.1f}",
                "wire_over_http": f"{wire / max(1, length):.3f}",
                "min_peers": min(s[1] for s in series),
                "use_ms_median": ms(median_known(delays)),
                "use_ms_max": ms(max_known(delays)),
                "unused_peers": sum(d is None for d in delays) if swarm.gate_kind else "",
                "verified_bytes": 0 if error else length,
                "error": error,
            }
            return row, series
        finally:
            for timer in timers:
                timer.cancel()
            if proc.returncode is None:
                proc.send_signal(signal.SIGINT)
                try:
                    await asyncio.wait_for(proc.wait(), 3)
                except TimeoutError:
                    proc.kill()
                    await proc.wait()
            for _ in range(20):
                if not swarm.connections:
                    break
                await asyncio.sleep(0.05)


async def main(args):
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    rows = []
    ramp_cols = ("profile", "round", "engine", "seconds", "peers", "unchoked_peers", "idle_peers", "pending",
                 "max_peer_pending", "wire_bytes", "http_bytes")
    with (out / "results.tsv").open("w", buffering=1) as summary, (out / "ramp.tsv").open("w", buffering=1) as ramp:
        results = None
        ramp_w = csv.writer(ramp, delimiter="\t", lineterminator="\n")
        ramp_w.writerow(ramp_cols)
        for profile in args.profiles:
            swarm = Swarm(profile, out)
            swarm.reset_arm()
            torrent = await swarm.start()
            try:
                for i in range(1, args.rounds + 1):
                    order = args.engines if i % 2 else args.engines[::-1]
                    for engine in order:
                        row, series = await arm(swarm, torrent, out, profile, i, engine)
                        if results is None:
                            results = csv.DictWriter(summary, fieldnames=list(row), delimiter="\t",
                                                     lineterminator="\n")
                            results.writeheader()
                        results.writerow(row)
                        for s in series:
                            ramp_w.writerow((profile, i, engine, f"{s[0]:.3f}", *s[1:]))
                        rows.append(row)
                        print("\t".join(str(v) for v in row.values()), flush=True)
            finally:
                await swarm.close()
    print("\nmedians: profile engine MiB/s http_MiB_5s http_MiB_10s wire/http")
    for profile in args.profiles:
        for engine in args.engines:
            arms = [r for r in rows if r["profile"] == profile and r["engine"] == engine]
            failed = sum(bool(r["error"]) for r in arms)
            # A failed arm counts at the throughput it achieved before the read gave up.
            med = lambda k: median(float(r[k]) for r in arms)
            print(profile, engine, f"{med('MiB_s'):.1f}", f"{med('http_MiB_5s'):.0f}",
                  f"{med('http_MiB_10s'):.0f}", f"{med('wire_over_http'):.2f}",
                  f"{failed} failed" if failed else "", sep="\t")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--profiles", default="uniform,mixed,arrival,late_unchoke,sparse",
                        type=lambda s: [p for p in s.split(",") if p])
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--engines", default="seedpipe,prototype",
                        type=lambda s: tuple(e for e in s.split(",") if e))
    parser.add_argument("--out", type=Path,
                        default=ROOT / "bench/.runs" / time.strftime("matched-%Y%m%d-%H%M%S"))
    ns = parser.parse_args()
    unknown = set(ns.profiles) - set(PROFILES)
    if unknown:
        parser.error(f"unknown profiles: {', '.join(sorted(unknown))}")
    asyncio.run(main(ns))
