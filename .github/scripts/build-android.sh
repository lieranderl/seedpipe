#!/usr/bin/env bash
set -euo pipefail

target=${1:?Specify a Rust Android target}
shift
case "$target" in
  aarch64-linux-android) clang_target=aarch64-linux-android; export ANDROID_ABI=arm64-v8a ;;
  armv7-linux-androideabi) clang_target=armv7a-linux-androideabi; export ANDROID_ABI=armeabi-v7a ;;
  *) echo "Unsupported Android target: $target" >&2; exit 2 ;;
esac
case $(uname -s) in
  Darwin) host=darwin-x86_64 ;;
  Linux) host=linux-x86_64 ;;
  *) echo 'The Android build uses the macOS or Linux NDK' >&2; exit 2 ;;
esac

ndk=${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to the Android NDK directory}
api=${ANDROID_API:-26}
toolchain="$ndk/toolchains/llvm/prebuilt/$host/bin"
clang="$toolchain/$clang_target$api-clang"
triple=${target//-/_}
upper=$(printf '%s' "$triple" | tr '[:lower:]' '[:upper:]')
export ANDROID_NDK_ROOT="$ndk"
export ANDROID_PLATFORM="android-$api"
export CMAKE_TOOLCHAIN_FILE="$ndk/build/cmake/android.toolchain.cmake"

# 16 KB ELF segment alignment: Android 15+ devices with 16 KB pages refuse to
# load a library aligned for 4 KB, and the APK stores the .so page-aligned.
# Packed relocations (Android's APS2 format, read by the loader since API 23;
# minSdk is 26) shrink .rela.dyn about eightfold: on aarch64 to 58 KB in the
# TV .so and from about 570 KB to 70 KB in the executable. Not RELR: that needs
# API 28.
rustflags="-C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,--pack-dyn-relocs=android"
# The TV library logs only warnings and errors (to logcat), so its build
# compiles out the rest (the logcat-warn feature). Without --lib (or --bin) the
# script builds only the executable, so it never relinks
# target/$target/release/libseedpipe.so without that feature.
extra=(--bin seedpipe)
for arg in "$@"; do
  case $arg in
    --lib) extra=(--features logcat-warn) ;;
    --bin|--bin=*|--bins|--all-targets) if [[ ${extra[0]-} == --bin ]]; then extra=(); fi ;;
  esac
done
env "CARGO_TARGET_${upper}_LINKER=$clang" "CC_$triple=$clang" \
  "CARGO_TARGET_${upper}_RUSTFLAGS=$rustflags" \
  "CXX_$triple=$clang++" "AR_$triple=$toolchain/llvm-ar" \
  cargo build --locked --release --target "$target" -p seedpipe ${extra[@]+"${extra[@]}"} "$@"
