#!/usr/bin/env bash
# Print the workspace version (`[workspace.package]` in Cargo.toml) and the
# Android versionCode derived from it, as KEY=VALUE lines for $GITHUB_OUTPUT.
#
#   version.sh [Cargo.toml]
#
# versionCode = major*10000000 + minor*10000 + patch*100 + suffix, where the
# suffix is 99 for a release and N for a release candidate `-rc.N` (1..98), so
# every later version (and a release after its candidates) gets a larger code
# and Android installs it as an update. 0.1.0 is 10099.
set -euo pipefail

manifest=${1:-"$(cd "$(dirname "$0")/../.." && pwd)/Cargo.toml"}
version=$(awk '
  /^\[/ { section = $0; next }
  section == "[workspace.package]" && $1 == "version" {
    value = $3; gsub(/"/, "", value); print value; exit
  }
' "$manifest")
if [[ -z "$version" ]]; then
  echo "no version in [workspace.package] of $manifest" >&2
  exit 1
fi
if [[ ! "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-rc\.([1-9][0-9]?))?$ ]]; then
  echo "version $version is not MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-rc.N" >&2
  exit 1
fi
major=${BASH_REMATCH[1]} minor=${BASH_REMATCH[2]} patch=${BASH_REMATCH[3]} rc=${BASH_REMATCH[5]}
suffix=${rc:-99}
if (( major > 209 || minor > 999 || patch > 99 || suffix > 99 || (${rc:-0} > 98) )); then
  echo "version $version does not fit an Android versionCode (major <= 209, minor <= 999, patch <= 99, rc <= 98)" >&2
  exit 1
fi
echo "version=$version"
echo "android_version_code=$(( major * 10000000 + minor * 10000 + patch * 100 + suffix ))"
