#!/usr/bin/env bash
# Build the two servers of the LG and Samsung packages, from this checkout or
# another one:
#
#   packaging/webos/servers.sh [CHECKOUT]
#
# They land in target/webos/servers: `seedpipe`, linked against the TV's own C
# library (glibc 2.17 or newer, 32-bit ARM with the soft-float calling
# convention, as LG's programs), and `seedpipe-static`, the release's kind with
# getaddrinfo.c. Needs rustup with both targets, cargo-zigbuild and zig, as
# .github/scripts/install-zigbuild.sh installs them.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
out="$(cd "$here/../.." && pwd)/target/webos/servers"
cd "${1:-$here/../..}"
rm -rf "$out"
mkdir -p "$out"

SEEDPIPE_BUILD_COMMIT="$(git rev-parse --short=12 HEAD)"
SEEDPIPE_BUILD_DATE="$(git log -1 --format=%cs)"
export SEEDPIPE_BUILD_COMMIT SEEDPIPE_BUILD_DATE

# build TARGET NAME [CARGO_OPTION...]
build() {
  cargo zigbuild --locked --release --target "$1" -p seedpipe --bin seedpipe "${@:3}"
  install -m 755 "${CARGO_TARGET_DIR:-target}/${1%.2.17}/release/seedpipe" "$out/$2"
}

build armv7-unknown-linux-gnueabi.2.17 seedpipe

static=armv7-unknown-linux-musleabihf
# Named after its contents: cargo links anew only when an argument has changed.
object="$out/getaddrinfo-$(sha256sum "$here/getaddrinfo.c" | cut -c1-12).o"
python3 -m ziglang cc -target arm-linux-musleabihf -O2 -Wall -c "$here/getaddrinfo.c" -o "$object"
build "$static" seedpipe-static --config \
  "target.$static.rustflags=['-Clink-arg=$object', '-Clink-arg=-Wl,--wrap=getaddrinfo']"
rm "$object"

# What both build.sh put into the packages: the version, and the build, which an
# app compares to see that a server was started by an older package.
build="$SEEDPIPE_BUILD_COMMIT"
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || build+="-$(date -u +%m%d%H%M)"
echo "$build" > "$out/BUILD"
cargo metadata --no-deps --format-version 1 |
  python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "seedpipe"))' > "$out/VERSION"
