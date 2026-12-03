#!/usr/bin/env python3
"""Scrape seedpipe /metrics into JSON lines and summarise them later.

Standard library only. Usage:

  python3 monitoring/collect.py collect --url http://<tv-ip>:7373/metrics
  python3 monitoring/collect.py report monitoring/data/<tv-ip>.jsonl --since 6h
  python3 monitoring/collect.py --selftest

Each scrape appends one line:
  {"ts": unix_seconds, "ok": bool, "error"?: str, "samples": {"name{labels}": value}}
Non-finite values are stored as the strings "NaN", "+Inf" and "-Inf" so the
file stays strict JSON. The bearer token comes from --token-file, else
$SEEDPIPE_TOKEN, else monitoring/.token; it is never printed or logged.
"""

from __future__ import annotations

import argparse
import http.client
import io
import json
import math
import os
import re
import signal
import socket
import stat
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from array import array
from bisect import bisect_left, bisect_right
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_TOKEN_FILE = HERE / ".token"
DATA_DIR = HERE / "data"
TIMEOUT = 5.0
MAX_BODY = 4 << 20

# ---------------------------------------------------------------------------
# Prometheus text format


class ParseError(ValueError):
    pass


_NAME_CHARS = frozenset("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_:")
_UNESCAPE = {"n": "\n", "\\": "\\", '"': '"'}


def _skip_ws(line: str, k: int) -> int:
    while k < len(line) and line[k] in " \t":
        k += 1
    return k


def parse_sample(line: str):
    """Parse one sample line into (name, [(label, value)], float)."""
    n = len(line)
    k = 0
    while k < n and line[k] in _NAME_CHARS:
        k += 1
    name = line[:k]
    if not name or name[0].isdigit():
        raise ParseError("bad metric name")
    labels = []
    k = _skip_ws(line, k)
    if k < n and line[k] == "{":
        k += 1
        while True:
            k = _skip_ws(line, k)
            if k >= n:
                raise ParseError("unterminated labels")
            if line[k] == "}":
                k += 1
                break
            start = k
            while k < n and line[k] in _NAME_CHARS:
                k += 1
            label = line[start:k]
            k = _skip_ws(line, k)
            if not label or k >= n or line[k] != "=":
                raise ParseError("bad label")
            k = _skip_ws(line, k + 1)
            if k >= n or line[k] != '"':
                raise ParseError("label value not quoted")
            k += 1
            buf = []
            while True:
                if k >= n:
                    raise ParseError("unterminated label value")
                c = line[k]
                if c == "\\" and k + 1 < n:
                    buf.append(_UNESCAPE.get(line[k + 1], "\\" + line[k + 1]))
                    k += 2
                elif c == '"':
                    k += 1
                    break
                else:
                    buf.append(c)
                    k += 1
            labels.append((label, "".join(buf)))
            k = _skip_ws(line, k)
            if k < n and line[k] == ",":
                k += 1
            elif k < n and line[k] == "}":
                k += 1
                break
            else:
                raise ParseError("expected , or }")
    rest = line[k:].split()
    if not rest or len(rest) > 2:
        raise ParseError("bad value")
    try:
        value = float(rest[0])  # accepts +Inf, -Inf, NaN, exponents
    except ValueError as e:
        raise ParseError("bad value") from e
    return name, labels, value


def _escape(v: str) -> str:
    return v.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")


def series_key(name: str, labels) -> str:
    """Canonical key: labels sorted by name, values re-escaped."""
    if not labels:
        return name
    inner = ",".join(f'{k}="{_escape(v)}"' for k, v in sorted(labels))
    return f"{name}{{{inner}}}"


def parse_key(key: str):
    name, labels, _ = parse_sample(key + " 0")
    return name, dict(labels)


def parse_text(text: str):
    """Return ({key: value}, skipped_line_count)."""
    samples: dict[str, float] = {}
    skipped = 0
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        try:
            name, labels, value = parse_sample(line)
        except ParseError:
            skipped += 1
            continue
        samples[series_key(name, labels)] = value
    return samples, skipped


def encode_value(v: float):
    if math.isnan(v):
        return "NaN"
    if math.isinf(v):
        return "+Inf" if v > 0 else "-Inf"
    if v.is_integer() and abs(v) < 2**53:
        return int(v)
    return v


def decode_value(v) -> float:
    if isinstance(v, str):
        return float(v)
    return float(v)


# ---------------------------------------------------------------------------
# collect


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """Never follow redirects: urllib would forward the Authorization header."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


# No proxies from the environment either: the token must go only to --url.
_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}), _NoRedirect())


def _log(msg: str) -> None:
    print(time.strftime("%Y-%m-%d %H:%M:%S"), msg, file=sys.stderr, flush=True)


# A token is one line of printable ASCII. Anything else would make http.client
# raise (and print the header, token included, in the traceback).
_TOKEN_RE = re.compile(r"[\x21-\x7e]+")


class TokenSource:
    def __init__(self, token_file: str | None):
        self.explicit = token_file is not None
        self.path = Path(token_file) if token_file else DEFAULT_TOKEN_FILE
        self.warned_mode = False
        self.warned_bad = False

    def _checked(self, token: str, source: str) -> str:
        if not token or _TOKEN_RE.fullmatch(token):
            self.warned_bad = False
            return token
        if not self.warned_bad:
            _log(f"warning: token in {source} is malformed (not one line of printable ASCII); scraping without it")
            self.warned_bad = True
        return ""

    def get(self) -> str:
        """Re-read on each scrape so a new sign-in code needs no restart."""
        env = os.environ.get("SEEDPIPE_TOKEN", "").strip()
        if env and not self.explicit:
            return self._checked(env, "$SEEDPIPE_TOKEN")
        try:
            st = self.path.stat()
            token = self.path.read_text(encoding="utf-8").strip()
        except (OSError, UnicodeDecodeError):
            return ""
        if st.st_mode & (stat.S_IRWXG | stat.S_IRWXO) and not self.warned_mode:
            _log(f"warning: {self.path} is readable by others; run chmod 600 on it")
            self.warned_mode = True
        return self._checked(token, str(self.path))


def scrape(url: str, token: str) -> tuple[bool, dict, str | None, int]:
    req = urllib.request.Request(
        url, headers={"Accept": "text/plain; version=0.0.4", "User-Agent": "seedpipe-collect/1"}
    )
    if token:
        req.add_header("Authorization", "Bearer " + token)
    deadline = time.monotonic() + TIMEOUT
    try:
        with _OPENER.open(req, timeout=TIMEOUT) as resp:
            chunks, size = [], 0
            while True:
                chunk = resp.read(65536)
                if not chunk:
                    break
                size += len(chunk)
                if size > MAX_BODY:
                    return False, {}, "response too large", 0
                if time.monotonic() > deadline:
                    return False, {}, "timed out", 0
                chunks.append(chunk)
            # read(amt) returns short data at EOF without raising, so check that
            # the whole body arrived: a cut-off last line would look like a
            # counter reset and inflate the totals.
            truncated = bool(resp.length)
    except urllib.error.HTTPError as e:
        hint = {401: " (token missing or wrong)", 403: " (forbidden)", 429: " (throttled)"}
        return False, {}, f"HTTP {e.code}{hint.get(e.code, '')}", 0
    except urllib.error.URLError as e:
        reason = e.reason
        if isinstance(reason, socket.timeout | TimeoutError):
            return False, {}, "timed out", 0
        return False, {}, str(reason)[:160], 0
    except (socket.timeout, TimeoutError):
        return False, {}, "timed out", 0
    except OSError as e:
        return False, {}, str(e)[:160], 0
    except (http.client.HTTPException, ValueError) as e:
        # Not HTTP (another service, a captive portal) or a cut-off chunked
        # body. Only the type: the message could quote request headers.
        return False, {}, f"bad response ({type(e).__name__})", 0
    body = b"".join(chunks)
    if truncated or (body and not body.endswith(b"\n")):
        return False, {}, "truncated response", 0
    samples, skipped = parse_text(body.decode("utf-8", "replace"))
    if not samples:
        return False, {}, "no samples in response", skipped
    return True, samples, None, skipped


def default_out(url: str) -> Path:
    """<host>.jsonl, or <host>_<port>.jsonl when the URL names a port, so two
    servers behind one address (desktop daemon, adb-forwarded TV) never share
    a file."""
    parts = urllib.parse.urlsplit(url)
    host = (parts.hostname or "metrics").replace(":", "_")
    try:
        port = parts.port
    except ValueError:
        port = None
    return DATA_DIR / (f"{host}_{port}.jsonl" if port else f"{host}.jsonl")


def cmd_collect(args) -> int:
    url = args.url
    parts = urllib.parse.urlsplit(url)
    if parts.scheme not in ("http", "https") or not parts.hostname:
        print("--url must be an http(s) URL", file=sys.stderr)
        return 2
    out = Path(args.out) if args.out else default_out(url)
    out.parent.mkdir(parents=True, exist_ok=True)
    tokens = TokenSource(args.token_file)
    if tokens.explicit and not os.access(tokens.path, os.R_OK):
        print(f"cannot read token file {tokens.path}", file=sys.stderr)
        return 2
    if not tokens.get() and parts.hostname not in ("127.0.0.1", "localhost", "::1"):
        _log("warning: no token (set SEEDPIPE_TOKEN or create monitoring/.token); a remote server will refuse")

    stop = threading.Event()

    def on_signal(signum, _frame):
        stop.set()

    signal.signal(signal.SIGTERM, on_signal)
    signal.signal(signal.SIGINT, on_signal)

    _log(f"collecting {url} every {args.interval:g}s into {out}")
    fd = os.open(out, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
    last_state: bool | None = None
    count = 0
    next_at = time.monotonic()
    try:
        while not stop.is_set():
            ts = time.time()
            try:
                ok, samples, error, skipped = scrape(url, tokens.get())
            except Exception as e:  # keep an unattended collector alive
                ok, samples, error, skipped = False, {}, f"scrape error ({type(e).__name__})", 0
            rec: dict = {"ts": round(ts, 3), "ok": ok}
            if error:
                rec["error"] = error
            if skipped:
                rec["skipped"] = skipped
            rec["samples"] = {k: encode_value(v) for k, v in samples.items()}
            os.write(fd, (json.dumps(rec, separators=(",", ":")) + "\n").encode())
            if ok != last_state:
                _log(f"ok: {len(samples)} series" if ok else f"failed: {error}")
                last_state = ok
            count += 1
            if args.count and count >= args.count:
                break
            next_at += args.interval
            now = time.monotonic()
            if next_at < now:  # fell behind (slow scrape, suspend): skip ahead
                next_at = now + args.interval
            stop.wait(next_at - now)
    finally:
        os.close(fd)
    _log(f"stopped after {count} scrapes")
    return 0


# ---------------------------------------------------------------------------
# report


class Data:
    """Scrapes loaded from a JSONL file, as per-series arrays."""

    def __init__(self, records):
        # records: sorted list of (ts, ok, samples|None, error)
        self.records = records
        self.ok_ts = [r[0] for r in records if r[1]]
        self.ts: dict[str, array] = {}
        self.vals: dict[str, array] = {}
        for ts, ok, samples, _ in records:
            if not ok:
                continue
            for key, v in samples.items():
                if key not in self.ts:
                    self.ts[key] = array("d")
                    self.vals[key] = array("d")
                self.ts[key].append(ts)
                self.vals[key].append(v)
        self.by_name: dict[str, list[tuple[str, dict]]] = {}
        for key in self.ts:
            try:
                name, labels = parse_key(key)
            except ParseError:
                continue
            self.by_name.setdefault(name, []).append((key, labels))
        dts = [b[0] - a[0] for a, b in zip(records, records[1:])]
        self.interval = sorted(dts)[len(dts) // 2] if dts else 30.0
        self.engine_resets, self.process_resets = self._restarts()

    @classmethod
    def load(cls, path: str, since: float | None):
        records, bad = [], 0
        with open(path, encoding="utf-8", errors="replace") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    r = json.loads(line)
                    ts = float(r["ts"])
                    ok = bool(r.get("ok"))
                    samples = {k: decode_value(v) for k, v in (r.get("samples") or {}).items()}
                except (ValueError, KeyError, TypeError, AttributeError):
                    bad += 1
                    continue
                if since is not None and ts < since:
                    continue
                records.append((ts, ok and bool(samples), samples, r.get("error")))
        records.sort(key=lambda r: r[0])
        d = cls(records)
        d.bad_lines = bad
        return d

    # -- series access
    def keys(self, name: str, **match) -> list[str]:
        return [k for k, labels in self.by_name.get(name, []) if all(labels.get(a) == b for a, b in match.items())]

    def labels_of(self, name: str, label: str) -> list[str]:
        return sorted({labels.get(label, "") for _, labels in self.by_name.get(name, [])})

    def points(self, key: str):
        return self.ts.get(key, ()), self.vals.get(key, ())

    def has(self, name: str) -> bool:
        return name in self.by_name

    # -- restarts
    def _restarts(self):
        """Timestamps of ok scrapes that follow an engine or process restart."""
        engine, process = [], []
        prev_up = prev_start = None
        for ts, ok, s, _ in self.records:
            if not ok:
                continue
            up = s.get("seedpipe_engine_uptime_seconds")
            start = s.get("process_start_time_seconds")
            proc = prev_start is not None and start is not None and abs(start - prev_start) > 2
            eng = proc or (prev_up is not None and up is not None and up < prev_up)
            if proc:
                process.append(ts)
            if eng:
                engine.append(ts)
            prev_up = up if up is not None else prev_up
            prev_start = start if start is not None else prev_start
        return engine, process

    def _resets_for(self, key: str) -> list[float]:
        return self.process_resets if key.startswith("process_") else self.engine_resets

    # -- counters
    def increase(self, key: str) -> float:
        ts, vs = self.points(key)
        resets = self._resets_for(key)
        total = 0.0
        for i in range(1, len(vs)):
            prev, cur = vs[i - 1], vs[i]
            if not (math.isfinite(prev) and math.isfinite(cur)):
                continue
            restarted = bisect_right(resets, ts[i]) > bisect_right(resets, ts[i - 1])
            total += cur if (restarted or cur < prev) else cur - prev
        return total

    def increase_sum(self, name: str, **match) -> float:
        return sum(self.increase(k) for k in self.keys(name, **match))

    def rate_stats(self, name: str, **match):
        """(total increase, average per second, peak per second) summed over matching series."""
        keys = self.keys(name, **match)
        if not keys:
            return None
        total = 0.0
        span_lo, span_hi = math.inf, -math.inf
        steps: dict[float, float] = {}
        limit = max(2.5 * self.interval, self.interval + 5)
        for key in keys:
            ts, vs = self.points(key)
            resets = self._resets_for(key)
            if len(ts) < 2:
                continue
            span_lo, span_hi = min(span_lo, ts[0]), max(span_hi, ts[-1])
            for i in range(1, len(vs)):
                prev, cur = vs[i - 1], vs[i]
                if not (math.isfinite(prev) and math.isfinite(cur)):
                    continue
                restarted = bisect_right(resets, ts[i]) > bisect_right(resets, ts[i - 1])
                inc = cur if (restarted or cur < prev) else cur - prev
                total += inc
                dt = ts[i] - ts[i - 1]
                if 0 < dt <= limit and not restarted:
                    steps[ts[i]] = steps.get(ts[i], 0.0) + inc / dt
        span = span_hi - span_lo
        avg = total / span if span > 0 else 0.0
        return total, avg, max(steps.values(), default=0.0)

    # -- gauges
    def gauge_stats(self, name: str, **match):
        """(avg, min, max, last) of the sum over matching series per scrape."""
        keys = self.keys(name, **match)
        if not keys:
            return None
        per_ts: dict[float, float] = {}
        for key in keys:
            ts, vs = self.points(key)
            for t, v in zip(ts, vs):
                if math.isfinite(v):
                    per_ts[t] = per_ts.get(t, 0.0) + v
        if not per_ts:
            return None
        vals = [per_ts[t] for t in sorted(per_ts)]
        return sum(vals) / len(vals), min(vals), max(vals), vals[-1]

    def last_labels(self, name: str) -> dict | None:
        best = None
        for key, labels in self.by_name.get(name, []):
            ts, _ = self.points(key)
            if ts and (best is None or ts[-1] > best[0]):
                best = (ts[-1], labels)
        return best[1] if best else None

    # -- histogram
    def quantiles(self, name: str, qs):
        """Estimate quantiles from the increase of cumulative buckets."""
        buckets = []
        for key, labels in self.by_name.get(name + "_bucket", []):
            le = labels.get("le")
            if le is None:
                continue
            try:
                bound = float(le)
            except ValueError:
                continue
            buckets.append((bound, self.increase(key)))
        if not buckets:
            return None, []
        buckets.sort()
        cum, running = [], 0.0
        for bound, inc in buckets:  # enforce monotonic after reset handling
            running = max(running, inc)
            cum.append((bound, running))
        n = cum[-1][1]
        out = []
        for q in qs:
            out.append(histogram_quantile(q, cum) if n > 0 else None)
        return n, out

    # -- gaps
    def gaps(self):
        """Offline periods: (start, end, reason). A gap is a run of failed
        scrapes, or a stretch with no scrapes (collector not running)."""
        out = []
        limit = max(3 * self.interval, self.interval + 10)
        start = None
        reason = None
        last_ok_ts = None
        prev_ts = None
        for ts, ok, _, error in self.records:
            if prev_ts is not None and ts - prev_ts > limit and start is None:
                if ok:
                    out.append((prev_ts, ts, "no scrapes"))
                else:  # one gap from the last scrape through the failures
                    start = prev_ts
                    reason = "no scrapes, then " + (error or "failed")
            if not ok:
                if start is None:
                    start = last_ok_ts if last_ok_ts is not None else ts
                    reason = error or "failed"
            else:
                if start is not None:
                    out.append((start, ts, reason))
                    start = None
                last_ok_ts = ts
            prev_ts = ts
        if start is not None and prev_ts is not None:
            out.append((start, prev_ts, (reason or "failed") + ", still down"))
        return out


def histogram_quantile(q: float, cum: list[tuple[float, float]]):
    """Prometheus-style estimate. Returns (value, above_last_bound)."""
    n = cum[-1][1]
    rank = q * n
    prev_bound, prev_count = 0.0, 0.0
    for bound, count in cum:
        if count >= rank and count > prev_count:
            if math.isinf(bound):
                return prev_bound, True
            return prev_bound + (bound - prev_bound) * (rank - prev_count) / (count - prev_count), False
        prev_bound, prev_count = (bound if math.isfinite(bound) else prev_bound), count
    return prev_bound, True


# -- formatting


def fmt_bytes(v: float | None) -> str:
    if v is None:
        return "n/a"
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if abs(v) < 1024 or unit == "TiB":
            return f"{v:.0f} {unit}" if unit == "B" else f"{v:.1f} {unit}"
        v /= 1024
    return str(v)


def fmt_rate(v: float | None) -> str:
    return "n/a" if v is None else fmt_bytes(v) + "/s"


def fmt_num(v: float | None) -> str:
    if v is None:
        return "n/a"
    if abs(v) >= 1e6:
        return f"{v / 1e6:.1f}M"
    if abs(v) >= 1e4:
        return f"{v / 1e3:.1f}k"
    return f"{v:.0f}" if float(v).is_integer() or abs(v) >= 100 else f"{v:.1f}"


def fmt_dur(s: float | None) -> str:
    if s is None:
        return "n/a"
    s = int(round(s))
    if s < 60:
        return f"{s}s"
    m, s = divmod(s, 60)
    if m < 60:
        return f"{m}m {s}s" if s else f"{m}m"
    h, m = divmod(m, 60)
    if h < 24:
        return f"{h}h {m}m"
    d, h = divmod(h, 24)
    return f"{d}d {h}h"


def fmt_pct(part: float, whole: float) -> str:
    return f"{100 * part / whole:.1f}%" if whole > 0 else "n/a"


def fmt_ts(ts: float) -> str:
    return time.strftime("%m-%d %H:%M", time.localtime(ts))


def fmt_secs(qv) -> str:
    if qv is None:
        return "n/a"
    v, above = qv
    return f">{v:g}s" if above else f"{v:.2f}s"


def parse_since(text: str | None, now: float) -> float | None:
    if not text or text == "all":
        return None
    units = {"s": 1, "m": 60, "h": 3600, "d": 86400, "w": 604800}
    unit = text[-1].lower()
    try:
        if unit in units:
            return now - float(text[:-1]) * units[unit]
        return now - float(text)
    except ValueError:
        raise SystemExit(f"bad --since {text!r}: use e.g. 90m, 6h, 2d, 1w or all")


def render_report(d: Data, title: str) -> str:
    out = io.StringIO()

    def p(line: str = "") -> None:
        print(line.rstrip(), file=out)

    def c(name: str, **match) -> str:
        """Counter increase, or n/a when the server does not export it."""
        return fmt_num(d.increase_sum(name, **match)) if d.keys(name, **match) else "n/a"

    recs = d.records
    if not recs:
        p(f"{title}: no scrapes in the window")
        return out.getvalue()
    nok = sum(1 for r in recs if r[1])
    t0, t1 = recs[0][0], recs[-1][0]
    p(f"seedpipe report: {title}")
    p(f"window   {fmt_ts(t0)} -> {fmt_ts(t1)} ({fmt_dur(t1 - t0)}), {len(recs)} scrapes "
      f"({nok} ok, {len(recs) - nok} failed), every ~{fmt_dur(d.interval)}"
      + (f", {d.bad_lines} bad lines" if getattr(d, "bad_lines", 0) else ""))
    if not nok:
        p("no successful scrapes; nothing to summarise")
    build = d.last_labels("seedpipe_build_info")
    if build:
        extra = f" profile={build['profile']}" if "profile" in build else ""
        p(f"build    {build.get('version', '?')}{extra}")

    up = d.gauge_stats("seedpipe_engine_uptime_seconds")
    app = len(d.process_resets)
    process_resets = set(d.process_resets)
    eng_only = sum(1 for t in d.engine_resets if t not in process_resets)
    if up:
        p(f"uptime   engine {fmt_dur(up[3])} now, longest seen {fmt_dur(up[2])}; "
          f"restarts: {app} app (process), {eng_only} engine-only")
    gaps = d.gaps()
    if gaps:
        total = sum(e - s for s, e, _ in gaps)
        longest = sorted(gaps, key=lambda g: g[1] - g[0], reverse=True)[:3]
        p(f"offline  {len(gaps)} gap(s), {fmt_dur(total)} total; longest:")
        for s, e, why in longest:
            p(f"           {fmt_ts(s)} for {fmt_dur(e - s)} ({why})")
    else:
        p("offline  no gaps")

    # throughput
    p()
    p(f"{'Throughput':<18}{'total':>11}{'avg':>13}{'peak':>13}")
    rates = {}
    for label, name in (("downloaded", "seedpipe_downloaded_bytes_total"),
                        ("uploaded", "seedpipe_uploaded_bytes_total"),
                        ("served", "seedpipe_stream_served_bytes_total"),
                        ("duplicate rx", "seedpipe_duplicate_received_bytes_total")):
        r = d.rate_stats(name)
        rates[label] = r
        if r:
            p(f"  {label:<16}{fmt_bytes(r[0]):>11}{fmt_rate(r[1]):>13}{fmt_rate(r[2]):>13}")
    if rates.get("downloaded") and rates.get("duplicate rx"):
        dup, down = rates["duplicate rx"][0], rates["downloaded"][0]
        p(f"  duplicate share {fmt_pct(dup, dup + down)} of received; pieces verified "
          f"{c('seedpipe_pieces_verified_total')}, hash failures "
          f"{c('seedpipe_hash_failures_total')}")

    # peers
    p()
    p(f"{'Peers':<18}{'avg':>9}{'peak':>9}{'last':>9}")
    for label, name in (("connected", "seedpipe_peers"), ("seeders", "seedpipe_peers_seeders"),
                        ("unchoking us", "seedpipe_peers_unchoked"), ("dials in flight", "seedpipe_dials_in_flight"),
                        ("DHT nodes", "seedpipe_dht_nodes")):
        g = d.gauge_stats(name)
        if g:
            p(f"  {label:<16}{fmt_num(g[0]):>9}{fmt_num(g[2]):>9}{fmt_num(g[3]):>9}")
    results = d.labels_of("seedpipe_peer_dials_total", "result")
    dials = {r: d.increase_sum("seedpipe_peer_dials_total", result=r) for r in results}
    all_dials = sum(dials.values())
    if results:
        mix = ", ".join(f"{r} {fmt_pct(v, all_dials)}" for r, v in sorted(dials.items(), key=lambda x: -x[1]) if v)
        p(f"  dials {fmt_num(all_dials)}: {mix or 'none'}")
    if d.has("seedpipe_known_peer_dials_total"):
        kok = d.increase_sum("seedpipe_known_peer_dials_total", result="ok")
        kfail = d.increase_sum("seedpipe_known_peer_dials_total", result="failed")
        p(f"  known-peer dials {fmt_num(kok + kfail)}: {fmt_pct(kok, kok + kfail)} ok "
          f"(all dials {fmt_pct(dials.get('ok', 0.0), all_dials)} ok)")
    disc = d.rate_stats("seedpipe_peers_discovered_total")
    inbound = []
    for r in d.labels_of("seedpipe_inbound_connections_total", "result"):
        inbound.append(f"{r} {c('seedpipe_inbound_connections_total', result=r)}")
    if disc or inbound:
        line = f"  discovered {fmt_num(disc[0])} addrs ({disc[1] * 60:.1f}/min)" if disc else "  "
        if inbound:
            line += "; inbound " + ", ".join(inbound)
        p(line)

    # streams
    if d.has("seedpipe_stream_opens_total"):
        p()
        p("Streams")
        opens = ", ".join(f"{k} {c('seedpipe_stream_opens_total', kind=k)}"
                          for k in d.labels_of("seedpipe_stream_opens_total", "kind"))
        p(f"  opens {opens}; failures {c('seedpipe_stream_failures_total')}; "
          f"stall warnings {c('seedpipe_stall_warnings_total')}")
        levels = ", ".join(
            f"L{lv} {c('seedpipe_stream_watchdog_escalations_total', level=lv)}"
            for lv in d.labels_of("seedpipe_stream_watchdog_escalations_total", "level"))
        if levels:
            p(f"  watchdog escalations {levels}")
        n, qv = d.quantiles("seedpipe_stream_first_byte_seconds", (0.5, 0.9))
        if n is not None:
            p(f"  first byte (n={fmt_num(n)}): p50 {fmt_secs(qv[0])}, p90 {fmt_secs(qv[1])}")
        peaks = []
        for label, name in (("active", "seedpipe_streams_active"), ("stalled", "seedpipe_streams_stalled"),
                            ("slow", "seedpipe_streams_slow"), ("prebuffers", "seedpipe_prebuffers_active")):
            g = d.gauge_stats(name)
            if g:
                peaks.append(f"{label} {fmt_num(g[2])}")
        if peaks:
            p("  peak concurrent: " + ", ".join(peaks))

    # cache
    if d.has("seedpipe_cache_charged_bytes"):
        p()
        p(f"{'Cache':<18}{'avg':>11}{'peak':>11}{'last':>11}")
        for label, name in (("charged", "seedpipe_cache_charged_bytes"), ("live", "seedpipe_cache_live_bytes"),
                            ("capacity", "seedpipe_cache_capacity_bytes")):
            g = d.gauge_stats(name)
            if g:
                p(f"  {label:<16}{fmt_bytes(g[0]):>11}{fmt_bytes(g[2]):>11}{fmt_bytes(g[3]):>11}")
        p(f"  evictions {c('seedpipe_sched_evictions_total')}, steals "
          f"{c('seedpipe_cache_steals_total')}, decommits "
          f"{c('seedpipe_cache_decommits_total')}")

    # scheduler
    if d.has("seedpipe_sched_requests_total"):
        req = d.increase_sum("seedpipe_sched_requests_total")
        dup = d.increase_sum("seedpipe_sched_duplicate_requests_total")
        cancels = ", ".join(f"{k} {c('seedpipe_sched_cancels_total', kind=k)}"
                            for k in d.labels_of("seedpipe_sched_cancels_total", "kind"))
        p(f"Scheduler requests {fmt_num(req)} (dup {fmt_pct(dup, req)}), timeouts "
          f"{c('seedpipe_sched_request_timeouts_total')}, cancels {cancels or 'n/a'}, "
          f"piece resets {c('seedpipe_sched_piece_resets_total')}")

    # process & host
    rows = []
    for label, name in (("RSS", "process_resident_memory_bytes"),
                        ("RSS high-water", "seedpipe_process_resident_memory_peak_bytes"),
                        ("host available", "seedpipe_host_memory_available_bytes")):
        g = d.gauge_stats(name)
        if g:
            rows.append(f"  {label:<16}{fmt_bytes(g[0]):>11}{fmt_bytes(g[1]):>11}{fmt_bytes(g[2]):>11}{fmt_bytes(g[3]):>11}")
    host = []
    for label, name in (("host total", "seedpipe_host_memory_total_bytes"),
                        ("cache limit", "seedpipe_host_cache_limit_bytes"),
                        ("virtual", "process_virtual_memory_bytes")):
        g = d.gauge_stats(name)
        if g:
            host.append(f"{label} {fmt_bytes(g[3])}")
    fds, maxfds = d.gauge_stats("process_open_fds"), d.gauge_stats("process_max_fds")
    threads = d.gauge_stats("seedpipe_process_threads")
    cpu = d.rate_stats("process_cpu_seconds_total")
    if rows or host or fds or threads or cpu:
        p()
        p(f"{'Process & host':<18}{'avg':>11}{'min':>11}{'peak':>11}{'last':>11}" if rows else "Process & host")
        for r in rows:
            p(r)
        if host:
            p("  " + ", ".join(host))
        misc = []
        if fds:
            misc.append(f"open fds avg {fmt_num(fds[0])}, peak {fmt_num(fds[2])}"
                        + (f" of {fmt_num(maxfds[3])}" if maxfds else ""))
        if threads:
            misc.append(f"threads avg {fmt_num(threads[0])}, peak {fmt_num(threads[2])}")
        if misc:
            p("  " + "; ".join(misc))
        if cpu:
            p(f"  CPU avg {100 * cpu[1]:.1f}%, peak {100 * cpu[2]:.1f}% of one core "
              f"({fmt_dur(cpu[0])} CPU time)")
    return out.getvalue()


def cmd_report(args) -> int:
    since = parse_since(args.since, time.time())
    try:
        d = Data.load(args.file, since)
    except OSError as e:
        print(f"cannot read {args.file}: {e.strerror}", file=sys.stderr)
        return 1
    title = Path(args.file).name + (f" (last {args.since})" if since is not None else "")
    sys.stdout.write(render_report(d, title))
    return 0


# ---------------------------------------------------------------------------
# selftest

_FIXTURE = """\
# HELP seedpipe_build_info Build of this server (always 1).
# TYPE seedpipe_build_info gauge
seedpipe_build_info{{version="0.9.0",profile="tv"}} 1
# TYPE seedpipe_engine_uptime_seconds gauge
seedpipe_engine_uptime_seconds {up}
process_start_time_seconds {start}
process_cpu_seconds_total {cpu}
process_resident_memory_bytes {rss}
seedpipe_host_memory_total_bytes 2000000000
seedpipe_peers {peers}
seedpipe_downloaded_bytes_total {down}
seedpipe_duplicate_received_bytes_total {dup}
seedpipe_peer_dials_total{{result="ok"}} {dok}
seedpipe_peer_dials_total{{result="timeout"}} {dto}
seedpipe_known_peer_dials_total{{result="ok"}} {kok}
seedpipe_known_peer_dials_total{{result="failed"}} 0
seedpipe_stream_opens_total{{kind="player"}} {opens}
seedpipe_stream_first_byte_seconds_bucket{{le="0.1"}} {b1}
seedpipe_stream_first_byte_seconds_bucket{{le="1"}} {b2}
seedpipe_stream_first_byte_seconds_bucket{{le="30"}} {b3}
seedpipe_stream_first_byte_seconds_bucket{{le="+Inf"}} {b3}
seedpipe_stream_first_byte_seconds_sum 1.5
seedpipe_stream_first_byte_seconds_count {b3}
seedpipe_cache_charged_bytes 1048576
seedpipe_odd{{path="a \\"quoted\\", value",x="b\\\\c",y="line\\nbreak",}} NaN 1700000000000
seedpipe_weird_gauge +Inf
this is not a sample
"""


def _selftest() -> int:
    failures = []

    def check(cond: bool, what: str) -> None:
        if not cond:
            failures.append(what)

    # parser
    one = _FIXTURE.format(up=100, start=1000, cpu=1.0, rss=50e6, peers=3, down=0, dup=0, dok=0, dto=0,
                          kok=0, opens=0, b1=0, b2=0, b3=0)
    samples, skipped = parse_text(one)
    check(skipped == 1, f"skipped {skipped} != 1")
    odd = 'seedpipe_odd{path="a \\"quoted\\", value",x="b\\\\c",y="line\\nbreak"}'
    check(odd in samples and math.isnan(samples[odd]), "escaped label key / NaN")
    check(parse_key(odd)[1] == {"path": 'a "quoted", value', "x": "b\\c", "y": "line\nbreak"}, "label unescape")
    check(samples.get("seedpipe_weird_gauge") == math.inf, "+Inf value")
    check('seedpipe_stream_first_byte_seconds_bucket{le="+Inf"}' in samples, "+Inf bucket key")
    check(samples.get('seedpipe_build_info{profile="tv",version="0.9.0"}') == 1, "sorted labels")
    enc = json.dumps({k: encode_value(v) for k, v in samples.items()})
    check("NaN" in enc and '"+Inf"' in enc and json.loads(enc), "JSON encode of non-finite values")
    for bad in ('x{a="1"', 'x{a=1} 2', "x", '{a="b"} 1', 'x{a="1"} 1 2 3'):
        try:
            parse_sample(bad)
            failures.append(f"accepted bad line {bad!r}")
        except ParseError:
            pass

    # a run: 4 ok scrapes, 2 offline, app restart (counters reset), 4 ok scrapes
    t0 = 1_700_000_000.0
    recs = []
    plan = [
        # up, start, cpu, down, dok, dto, kok, opens, b1, b2, b3
        (100, 1000, 10, 0, 0, 0, 0, 0, 0, 0, 0),
        (130, 1000, 13, 3000, 2, 8, 1, 1, 0, 1, 1),
        (160, 1000, 16, 6000, 4, 16, 2, 2, 1, 2, 2),
        (190, 1000, 19, 9000, 6, 24, 3, 3, 1, 3, 3),
        None,
        None,
        (10, 9000, 1, 500, 1, 1, 1, 1, 0, 1, 1),
        (40, 9000, 4, 3500, 2, 2, 1, 2, 0, 2, 2),
        (70, 9000, 7, 6500, 3, 3, 1, 3, 0, 2, 3),
        (100, 9000, 10, 9500, 4, 4, 1, 4, 0, 3, 4),
    ]
    for i, row in enumerate(plan):
        ts = t0 + 30 * i
        if row is None:
            recs.append((ts, False, {}, "timed out"))
            continue
        up, start, cpu, down, dok, dto, kok, opens, b1, b2, b3 = row
        text = _FIXTURE.format(up=up, start=start, cpu=cpu, rss=50e6 + i * 1e6, peers=i, down=down, dup=down // 100,
                               dok=dok, dto=dto, kok=kok, opens=opens, b1=b1, b2=b2, b3=b3)
        recs.append((ts, True, parse_text(text)[0], None))
    # one engine-only restart in the second run: uptime drops, start time same
    d = Data(recs)
    check(d.process_resets == [t0 + 180], f"process resets {d.process_resets}")
    check(d.engine_resets == [t0 + 180], f"engine resets {d.engine_resets}")
    check(d.increase("seedpipe_downloaded_bytes_total") == 9000 + 500 + 9000, "counter increase across reset")
    check(d.increase("process_cpu_seconds_total") == 9 + 1 + 9, "cpu increase across process reset")
    total, avg, peak = d.rate_stats("seedpipe_downloaded_bytes_total")
    check(total == 18500 and abs(peak - 100.0) < 1e-9, f"rate stats {total} {peak}")
    check(abs(d.rate_stats("process_cpu_seconds_total")[2] - 0.1) < 1e-9, "cpu peak rate")
    check(d.increase_sum("seedpipe_peer_dials_total") == (6 + 24) + (1 + 1) + (3 + 3), "dial sum")
    n, qv = d.quantiles("seedpipe_stream_first_byte_seconds", (0.5, 0.9))
    # increases: le=0.1 -> 1, le=1 -> 3+1+2=6, le=30 -> 3+1+3=7, +Inf -> 7
    check(n == 7, f"histogram n {n}")
    check(qv[0] is not None and abs(qv[0][0] - (0.1 + 0.9 * (3.5 - 1) / 5)) < 1e-9, f"p50 {qv[0]}")
    check(qv[1] is not None and abs(qv[1][0] - (1 + 29 * (6.3 - 6) / 1)) < 1e-9, f"p90 {qv[1]}")
    check(histogram_quantile(0.99, [(1.0, 1.0), (math.inf, 10.0)]) == (1.0, True), "+Inf bucket quantile")
    gaps = d.gaps()
    check(len(gaps) == 1 and gaps[0][0] == t0 + 90 and gaps[0][1] == t0 + 180, f"gaps {gaps}")

    # engine-only restart: uptime drops but the process start time stays
    recs2 = list(recs)
    text = _FIXTURE.format(up=5, start=9000, cpu=12, rss=60e6, peers=1, down=100, dup=1, dok=0, dto=0,
                           kok=0, opens=0, b1=0, b2=0, b3=0)
    recs2.append((t0 + 300, True, parse_text(text)[0], None))
    recs2.append((t0 + 1000, True, parse_text(text)[0], None))  # collector stopped: no-scrape gap
    d2 = Data(recs2)
    check(d2.engine_resets == [t0 + 180, t0 + 300] and d2.process_resets == [t0 + 180], "engine-only restart")
    check(d2.increase("process_cpu_seconds_total") == 9 + 1 + 9 + 2, "cpu not reset by engine restart")
    check(d2.increase("seedpipe_downloaded_bytes_total") == 18500 + 100, "engine counter reset")
    check(any(g[2] == "no scrapes" for g in d2.gaps()), "no-scrape gap")

    report = render_report(d2, "selftest")
    lines = report.splitlines()
    check(len(lines) <= 60, f"report has {len(lines)} lines")
    for needle in ("restarts: 1 app (process), 1 engine-only", "offline  2 gap(s)", "downloaded",
                   "known-peer dials 4: 100.0% ok", "first byte (n=7)", "CPU avg", "profile=tv"):
        check(needle in report, f"report lacks {needle!r}")
    check("seedpipe_odd" not in report, "report leaks raw series")

    # JSONL round trip through Data.load
    import tempfile

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "x.jsonl"
        with open(path, "w", encoding="utf-8") as f:
            for ts, ok, s, err in recs:
                rec = {"ts": ts, "ok": ok, "samples": {k: encode_value(v) for k, v in s.items()}}
                if err:
                    rec["error"] = err
                f.write(json.dumps(rec, separators=(",", ":")) + "\n")
            f.write("{not json\n")
        d3 = Data.load(str(path), None)
        check(d3.bad_lines == 1 and len(d3.records) == len(recs), "load with a bad line")
        check(d3.increase("seedpipe_downloaded_bytes_total") == 18500, "load round trip")
        check(len(Data.load(str(path), t0 + 175).records) == 4, "--since filter")

    # collector restarted while the server is still down: one gap, not two overlapping
    ok_s = parse_text(one)[0]
    recs4 = [(t0, True, ok_s, None), (t0 + 30, True, ok_s, None), (t0 + 60, True, ok_s, None),
             (t0 + 3660, False, {}, "timed out"), (t0 + 3690, False, {}, "timed out"),
             (t0 + 3720, True, ok_s, None), (t0 + 3750, True, ok_s, None)]
    gaps4 = Data(recs4).gaps()
    check(gaps4 == [(t0 + 60, t0 + 3720, "no scrapes, then timed out")], f"overlapping gaps {gaps4}")

    # token sanity and output naming
    ts_ = TokenSource(None)
    check(ts_._checked("AURJ-78DD", "x") == "AURJ-78DD", "good token")
    ts_.warned_bad = True  # keep the selftest output quiet
    for bad in ("TOK\nsecond", "TOK\u2013X", "two words"):
        check(ts_._checked(bad, "x") == "", f"bad token accepted {bad!r}")
    check(default_out("http://127.0.0.1:18092/metrics").name == "127.0.0.1_18092.jsonl", "out name with port")
    check(default_out("http://[::1]:7373/metrics").name == "__1_7373.jsonl", "out name ipv6")
    check(default_out("http://tv.lan/metrics").name == "tv.lan.jsonl", "out name without port")

    check(parse_since("2d", 1000000.0) == 1000000.0 - 172800, "parse --since")
    if failures:
        for f in failures:
            print("FAIL:", f)
        return 1
    print(f"selftest ok ({len(lines)}-line report)")
    return 0


# ---------------------------------------------------------------------------


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="Collect and summarise seedpipe /metrics.")
    ap.add_argument("--selftest", action="store_true", help="run built-in checks and exit 0/1")
    sub = ap.add_subparsers(dest="cmd")
    c = sub.add_parser("collect", help="scrape /metrics into a JSON-lines file")
    c.add_argument("--url", required=True, help="e.g. http://192.168.1.50:7373/metrics")
    c.add_argument("--interval", type=float, default=30.0, help="seconds between scrapes (default 30)")
    c.add_argument("--out", help="output file (default monitoring/data/<host>.jsonl)")
    c.add_argument("--token-file", help="file holding the bearer token (default $SEEDPIPE_TOKEN, else monitoring/.token)")
    c.add_argument("--count", type=int, default=0, help="stop after N scrapes (default: run until signalled)")
    r = sub.add_parser("report", help="summarise a JSON-lines file")
    r.add_argument("file")
    r.add_argument("--since", default="all", help="window such as 90m, 6h, 2d, 1w (default all)")
    args = ap.parse_args(argv)
    if args.selftest:
        return _selftest()
    if args.cmd == "collect":
        if args.interval < 1:
            ap.error("--interval must be at least 1 second")
        return cmd_collect(args)
    if args.cmd == "report":
        return cmd_report(args)
    ap.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
