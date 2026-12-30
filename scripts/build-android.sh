#!/usr/bin/env bash
# Build Android JNI shared libraries (libmcodec_jni.so) and verify 16 KB ELF page alignment.
# Requires Android NDK r28+ via ANDROID_NDK_HOME or --ndk.
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$REPO_ROOT/dist/android"
API=24

NDK="${ANDROID_NDK_HOME:-}"
ABIS="arm64-v8a,x86_64"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --ndk) NDK="$2"; shift 2 ;;
    --abi) ABIS="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

if [[ -z "$NDK" ]]; then
  SDK_NDK_BASE="${ANDROID_HOME:-$HOME/Android/Sdk}/ndk"
  if [[ -d "$SDK_NDK_BASE" ]]; then
    NDK="$(ls -d "$SDK_NDK_BASE"/2[89].* "$SDK_NDK_BASE"/3[0-9].* 2>/dev/null | sort -V | tail -1 || true)"
  fi
fi

[[ -n "$NDK" && -d "$NDK" ]] || { echo "Error: Android NDK r28+ not found; set ANDROID_NDK_HOME or --ndk" >&2; exit 1; }
TOOLCHAIN="$NDK/toolchains/llvm/prebuilt"
HOST_TAG="$(ls "$TOOLCHAIN" | head -1)"
CC_DIR="$TOOLCHAIN/$HOST_TAG/bin"
READELF="$CC_DIR/llvm-readelf"
[[ -x "$READELF" ]] || { echo "Error: llvm-readelf not found: $READELF" >&2; exit 1; }

target_of() {
  case "$1" in
    arm64-v8a) echo "aarch64-linux-android" ;;
    armeabi-v7a) echo "armv7-linux-androideabi" ;;
    x86_64) echo "x86_64-linux-android" ;;
    i686) echo "i686-linux-android" ;;
    *) echo "" ;;
  esac
}

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"

IFS=',' read -ra ABI_LIST <<< "$ABIS"
for abi in "${ABI_LIST[@]}"; do
  triple="$(target_of "$abi")"
  [[ -n "$triple" ]] || { echo "Skipping unknown ABI: $abi" >&2; continue; }
  api="$API"
  [[ "$abi" == "armeabi-v7a" && "$API" -lt 21 ]] && api=21

  linker="$CC_DIR/${triple}${api}-clang"
  [[ "$abi" == "armeabi-v7a" ]] && linker="$CC_DIR/armv7a-linux-androideabi${api}-clang"
  [[ -x "$linker" ]] || { echo "Error: linker not found: $linker" >&2; exit 1; }

  echo "==> [$abi] cargo build --release --target $triple (NDK: $(basename "$NDK"))"
  triple_under="${triple//-/_}"
  triple_upper="${triple_under^^}"
  (cd "$REPO_ROOT" &&
    env "CARGO_TARGET_${triple_upper}_LINKER=$linker" \
        "CC_${triple_under}=$linker" \
        "AR_${triple_under}=$CC_DIR/llvm-ar" \
        cargo build -p mcodec-jni --release --target "$triple")

  dest="$OUT_DIR/$abi"
  mkdir -p "$dest"
  so_out="$dest/libmcodec_jni.so"
  cp "$REPO_ROOT/target/$triple/release/libmcodec_jni.so" "$so_out"
  echo "    => $so_out"
  "$READELF" -l "$so_out" | grep LOAD
  if "$READELF" -l "$so_out" | grep LOAD | grep -qE '\b0x1000\b'; then
    echo "Error: $so_out has non-16 KB (0x1000) aligned LOAD segment!" >&2
    exit 1
  fi
done

echo "Done. dist/android/ organized by ABI and verified for ELF 16 KB page alignment."
