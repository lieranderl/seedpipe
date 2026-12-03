#!/usr/bin/env bash
# Build the static Linux `seedpipe` binary for one musl target (or the
# FreeBSD binary, linked against FreeBSD's libc) with
# cargo-zigbuild (install-zigbuild.sh); extra arguments go to cargo. The
# binary lands in target/TARGET/release/seedpipe.
set -euo pipefail

target=${1:?Specify a musl target}
shift
case "$target" in
  x86_64-unknown-linux-musl | aarch64-unknown-linux-musl | armv7-unknown-linux-musleabihf | \
  i686-unknown-linux-musl | riscv64gc-unknown-linux-musl | x86_64-unknown-freebsd) ;;
  *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac
# Only the binary: a cdylib cannot be built for a static musl target.
cargo zigbuild --locked --release --target "$target" -p seedpipe --bin seedpipe "$@"
binary=${CARGO_TARGET_DIR:-target}/$target/release/seedpipe
if command -v file >/dev/null; then
  file "$binary"
fi
