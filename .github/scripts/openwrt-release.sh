#!/usr/bin/env bash
# Build a release's OpenWrt packages from its Linux archives: an .ipk and an
# .apk for every architecture. packaging/openwrt/install.sh finds them by name.
#
#   openwrt-release.sh VERSION ARCHIVES_DIR OUT_DIR
#
# ARCHIVES_DIR holds seedpipe-VERSION-linux-aarch64.tar.gz and -linux-x86_64.
set -euo pipefail

version=${1:?Specify the version}
archives=${2:?Specify the directory with the Linux archives}
out=${3:?Specify the output directory}
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/openwrt.XXXXXX")
trap 'rm -rf "$work"' EXIT

package() {
  local archive=seedpipe-$version-$1 arch
  shift
  tar -C "$work" -xzf "$archives/$archive.tar.gz"
  for arch in "$@"; do
    python3 "$root/.github/scripts/build-openwrt.py" "$work/$archive" "$version" "$arch" "$out"
  done
}
package linux-aarch64 aarch64_cortex-a53 aarch64_cortex-a72 aarch64_cortex-a76 aarch64_generic
package linux-x86_64 x86_64
