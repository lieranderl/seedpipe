#!/usr/bin/env bash
# Lay out the build context the Dockerfile expects, from static Linux
# binaries already built:
#   OUT/<arch>/seedpipe   one per ARCH=BINARY pair (amd64, arm64 or armv7)
#   OUT/arm64v8/seedpipe  a copy of arm64, for builders that report linux/arm64/v8
#   OUT/data/             empty: the volume's mount point
#   OUT/LICENSE, OUT/NOTICE (from the repository)
#   OUT/THIRD-PARTY-LICENSES.txt  from SEEDPIPE_THIRD_PARTY, default the
#                         repository root's (third-party-licenses.sh writes it)
# Used by the release workflow's image job and by `make image`.
set -euo pipefail

out=${1:?usage: oci-context.sh OUT ARCH=BINARY...}
shift
if [[ $# -eq 0 ]]; then
  echo "Give at least one ARCH=BINARY pair (arch: amd64, arm64 or armv7)" >&2
  exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
third_party=${SEEDPIPE_THIRD_PARTY:-$root/THIRD-PARTY-LICENSES.txt}
if [[ ! -s "$third_party" ]]; then
  echo "No third-party notices at $third_party: run .github/scripts/third-party-licenses.sh" >&2
  exit 2
fi

rm -rf "$out"
mkdir -p "$out/data"
for pair in "$@"; do
  arch=${pair%%=*}
  binary=${pair#*=}
  case "$arch" in
    amd64 | arm64 | armv7) ;;
    *) echo "Unknown architecture: $arch (amd64, arm64 or armv7)" >&2; exit 2 ;;
  esac
  if [[ ! -f "$binary" ]]; then
    echo "No binary at $binary" >&2
    exit 2
  fi
  mkdir -p "$out/$arch"
  cp "$binary" "$out/$arch/seedpipe"
  chmod 0755 "$out/$arch/seedpipe"
done
if [[ -d "$out/arm64" ]]; then
  cp -R "$out/arm64" "$out/arm64v8"
fi
cp "$root/LICENSE" "$root/NOTICE" "$out/"
cp "$third_party" "$out/THIRD-PARTY-LICENSES.txt"
