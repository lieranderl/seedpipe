#!/usr/bin/env bash
# Run one shard of the seedpipe-testkit tests: seeds, long or rest. Further
# arguments go to the test programs (--list prints the shard's tests instead).
#
# `rest` runs every test and doctest that the lists below do not name, so a new
# or renamed test always runs. The lists only balance the time: when `rest`
# becomes the slowest shard, move its longest tests to `long`.
set -euo pipefail
shard=${1:?expected seeds, long or rest}
shift

seeds=(sim_random_seeds)
long=(sim_seek_desktop sim_seek_tv sim_seek_tv_open sim_cold_start_tv)

case "$shard" in
  seeds) filter=("${seeds[@]}") ;;
  long) filter=("${long[@]}") ;;
  rest)
    filter=()
    for name in "${seeds[@]}" "${long[@]}"; do filter+=(--skip "$name"); done
    ;;
  *)
    echo "unknown shard: $shard" >&2
    exit 2
    ;;
esac
cargo test --locked -p seedpipe-testkit --all-features --no-fail-fast -- --exact "${filter[@]}" "$@"
