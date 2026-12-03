#!/usr/bin/env bash
# Install pinned zig and cargo-zigbuild (both from PyPI wheels) into a venv and
# put it on the GitHub Actions PATH. cargo-zigbuild finds zig through the
# venv's `python3 -m ziglang`. Zig links the static musl binaries for every
# Linux architecture from one x86_64 runner, C dependencies (ring, aws-lc)
# included.
set -euo pipefail

zig_version=${ZIG_VERSION:-0.17.1}
zigbuild_version=${CARGO_ZIGBUILD_VERSION:-0.24.1}
venv="${RUNNER_TEMP:?run this on GitHub Actions}/zigbuild"
python3 -m venv "$venv"
"$venv/bin/pip" install --quiet --disable-pip-version-check \
  "ziglang==$zig_version" "cargo-zigbuild==$zigbuild_version"
echo "$venv/bin" >> "${GITHUB_PATH:?run this on GitHub Actions}"
"$venv/bin/python3" -m ziglang version
"$venv/bin/cargo-zigbuild" --version
