#!/usr/bin/env bash
# Build desktop artifacts: C dynamic/static libs (mcodec) + JNI lib (mcodec_jni) + CLI (mcodec).
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) TARGET="$2"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

cd "$REPO_ROOT"

if [[ -z "$TARGET" ]]; then
  HOST="$(rustc -vV | awk '/^host:/ {print $2}')"
  TARGET="$HOST"
fi

echo "==> cargo build --release --target $TARGET"
cargo build -p mcodec-ffi -p mcodec-jni -p mcodec-cli --release --target "$TARGET"

case "$TARGET" in
  x86_64-unknown-linux-gnu) plat="linux-x86_64" ;;
  aarch64-unknown-linux-gnu) plat="linux-aarch64" ;;
  x86_64-apple-darwin) plat="macos-x86_64" ;;
  aarch64-apple-darwin) plat="macos-aarch64" ;;
  x86_64-pc-windows-msvc|x86_64-pc-windows-gnu) plat="windows-x86_64" ;;
  *) plat="$TARGET" ;;
esac

dest="dist/desktop/$plat"
mkdir -p "$dest"
for f in \
  "target/$TARGET/release/libmcodec.so" \
  "target/$TARGET/release/libmcodec.a" \
  "target/$TARGET/release/libmcodec_jni.so" \
  "target/$TARGET/release/mcodec"; do
  [[ -f "$f" ]] && cp "$f" "$dest/"
done
for f in mcodec.dll mcodec.dll.lib mcodec.lib mcodec_jni.dll mcodec.exe; do
  [[ -f "target/$TARGET/release/$f" ]] && cp "target/$TARGET/release/$f" "$dest/"
done
for f in libmcodec.dylib libmcodec_jni.dylib; do
  [[ -f "target/$TARGET/release/$f" ]] && cp "target/$TARGET/release/$f" "$dest/"
done

echo "Done: $dest"
ls -la "$dest"
