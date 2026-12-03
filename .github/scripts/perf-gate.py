#!/usr/bin/env python3
"""Nightly perf gate: compare this run's benchmark numbers with the last
accepted run's and fail on a large regression.

    perf-gate.py BASELINE CURRENT HISTORY [--max-ratio 1.5]

BASELINE and CURRENT hold `metric<TAB>value` lines, written by the benchmarks
when SEEDPIPE_BENCH_OUT names the file (`sched` fill benchmark, loopback
throughput, cache-hit TTFB). Every value is a cost: larger is worse. A metric
seen twice keeps its smallest value. Only medians and throughput are gated;
tails (p99) are recorded but too noisy on shared runners to fail on. A gated
baseline metric missing from CURRENT fails (a benchmark stopped reporting). A
missing BASELINE (the first run) passes. Each CURRENT value is appended to HISTORY as
`unix_time<TAB>commit<TAB>metric<TAB>value`, for the artifact.
"""

import os
import sys
import time

GATED_SUFFIXES = ("p50_ns", "ns_per_mib")


def read(path):
    values = {}
    try:
        with open(path, encoding="utf-8") as f:
            for line in f:
                parts = line.rstrip("\n").split("\t")
                if len(parts) != 2:
                    continue
                try:
                    value = int(parts[1])
                except ValueError:
                    continue
                values[parts[0]] = min(value, values.get(parts[0], value))
    except FileNotFoundError:
        return None
    return values


def main(argv):
    args = [a for a in argv if not a.startswith("--")]
    max_ratio = 1.5
    for a in argv:
        if a.startswith("--max-ratio="):
            max_ratio = float(a.split("=", 1)[1])
    if len(args) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    baseline_path, current_path, history_path = args
    current = read(current_path)
    if not current:
        print(f"perf-gate: no metrics in {current_path}", file=sys.stderr)
        return 2
    baseline = read(baseline_path) or {}

    now = int(time.time())
    commit = os.environ.get("GITHUB_SHA", "local")
    with open(history_path, "a", encoding="utf-8") as history:
        for metric, value in sorted(current.items()):
            history.write(f"{now}\t{commit}\t{metric}\t{value}\n")

    failed = []
    print(f"{'metric':40} {'baseline':>14} {'current':>14} {'ratio':>7}")
    for metric, value in sorted(current.items()):
        base = baseline.get(metric)
        ratio = value / base if base else None
        gated = metric.endswith(GATED_SUFFIXES)
        mark = ""
        if gated and ratio is not None and ratio > max_ratio:
            failed.append(metric)
            mark = "  REGRESSION"
        elif not gated:
            mark = "  (not gated)"
        shown = f"{ratio:7.2f}" if ratio is not None else "      -"
        print(f"{metric:40} {base if base else '-':>14} {value:>14} {shown}{mark}")
    for metric in sorted(baseline):
        if metric.endswith(GATED_SUFFIXES) and metric not in current:
            failed.append(metric)
            print(f"{metric:40} {baseline[metric]:>14} {'missing':>14}")
    if failed:
        print(
            f"perf-gate: {', '.join(failed)} missing or slower than {max_ratio}x the baseline",
            file=sys.stderr,
        )
        return 1
    if not baseline:
        print("perf-gate: no baseline yet; this run becomes it")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
