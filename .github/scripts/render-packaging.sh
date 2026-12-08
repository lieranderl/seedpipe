#!/usr/bin/env bash
# Render the package-manager templates in packaging/ for one release: the
# Homebrew formulae and Scoop manifests for Seedpipe and Seedpipe HLS.
#
#   render-packaging.sh VERSION SHA256SUMS REPO_URL OUT_DIR
#
# REPO_URL is the project's page (https://github.com/OWNER/REPO); release
# assets are under REPO_URL/releases/download/vVERSION/. Every archive the
# templates name must be listed in SHA256SUMS ("HASH  FILE" lines).
set -euo pipefail

version=${1:?usage: render-packaging.sh VERSION SHA256SUMS REPO_URL OUT_DIR}
sums=${2:?usage: render-packaging.sh VERSION SHA256SUMS REPO_URL OUT_DIR}
homepage=${3:?usage: render-packaging.sh VERSION SHA256SUMS REPO_URL OUT_DIR}
out=${4:?usage: render-packaging.sh VERSION SHA256SUMS REPO_URL OUT_DIR}
root=$(cd "$(dirname "$0")/../.." && pwd)
homepage=${homepage%/}
base="$homepage/releases/download/v$version"

# The SHA-256 of release file $1, or a failure naming it.
sum() {
  local hash
  hash=$(awk -v f="$1" '$2 == f || $2 == "*" f { print $1; exit }' "$sums")
  if [[ ! "$hash" =~ ^[0-9a-f]{64}$ ]]; then
    echo "no SHA-256 for $1 in $sums" >&2
    return 1
  fi
  printf '%s' "$hash"
}

# A sed replacement that keeps the value literal.
literal() {
  printf '%s' "$1" | sed -e 's/[\\|&]/\\&/g'
}

subst=(
  -e "s|@VERSION@|$(literal "$version")|g"
  -e "s|@HOMEPAGE@|$(literal "$homepage")|g"
  -e "s|@BASE_URL@|$(literal "$base")|g"
)
for pair in MACOS_UNIVERSAL:macos-universal.tar.gz LINUX_X86_64:linux-x86_64.tar.gz \
  LINUX_AARCH64:linux-aarch64.tar.gz WINDOWS_X86_64:windows-x86_64.zip \
  WINDOWS_ARM64:windows-arm64.zip \
  HLS_MACOS_UNIVERSAL:macos-universal-hls.tar.gz HLS_LINUX_X86_64:linux-x86_64-hls.tar.gz \
  HLS_LINUX_AARCH64:linux-aarch64-hls.tar.gz HLS_WINDOWS_X86_64:windows-x86_64-hls.zip \
  HLS_WINDOWS_ARM64:windows-arm64-hls.zip; do
  hash=$(sum "seedpipe-$version-${pair#*:}")
  subst+=(-e "s|@SHA256_${pair%%:*}@|$hash|g")
done

mkdir -p "$out"
files=()
for package in seedpipe seedpipe-hls; do
  sed "${subst[@]}" "$root/packaging/homebrew/$package.rb.in" > "$out/$package.rb"
  sed "${subst[@]}" "$root/packaging/scoop/$package.json.in" > "$out/$package.json"
  files+=("$out/$package.rb" "$out/$package.json")
done
if grep -nE '@[A-Z0-9_]+@' "${files[@]}"; then
  echo "unrendered placeholders above" >&2
  exit 1
fi
printf '%s\n' "${files[@]}"
