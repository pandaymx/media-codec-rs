# media-codec-rs

[![License](https://img.shields.io/badge/License-MITNC--1.0-orange.svg)](LICENSE)
[![CI](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/pandaymx/media-codec-rs)](https://github.com/pandaymx/media-codec-rs/releases)
[![Android 16KB](https://img.shields.io/badge/Android-16KB%20Page%20Aligned-3DDC84.svg)](#artifacts--packages)

**[English](README.md) | [简体中文](README.zh-CN.md)**

A cross-platform **Rust media & data compression engine** with C ABI, JVM JNI, Android 16 KB page-size-aligned AAR, and CLI frontends. Zero external runtime system library dependencies (`zstd`, `lz4`, `libwebp` compiled from source via `cc`; `AVIF` via pure-Rust `ravif`; `PNG` quantization via `NeuQuant`).

## Capabilities

| Category | Features |
| :--- | :--- |
| **Generic Data Framing (`MCF1`)** | Unified compression level `1..=19` across `Zstd`, `LZ4`, `Deflate`, and `Store`. Automatic fallback to `Store` when compression does not shrink output, decompression bomb guard (`4 GiB` cap), and CRC32 dictionary verification. |
| **Media Sniffing & Dictionary Batch** | Magic-byte detection for 22 already-compressed formats (`JPEG`, `PNG`, `GIF`, `WebP`, `AVIF`, `HEIC`, `MP4`, `MOV`, `MKV`, `WebM`, `MP3`, `FLAC`, `OGG`, `WAV`, `ZIP` family, `7z`, `Gzip`, `Zstd`, `XZ`, `Bzip2`, `WOFF2`). `auto` mode passes media straight through without wasting CPU. Zstd dictionary training (`train`) for homogeneous batches (thumbnails, screenshots). |
| **Multi-Format Static Image Compression** | Accepts `PNG` / `JPEG` / `WebP` input and outputs **`WebP`** (lossy/lossless), **`AVIF`** (pure-Rust `ravif`, configurable speed `1..=10`), **`JPEG`** (alpha flattened onto white), or **`PNG`** (lossless `High + Adaptive` or **NeuQuant indexed quantization** `2..=256` colors with `tRNS` alpha preservation). |
| **EXIF Auto-Orient & Privacy Strip** | Automatically bakes EXIF orientation into decoded pixels (`auto_orient`, default `true`) and strips EXIF/GPS/camera/text metadata on re-encode across static image codecs. |
| **Proportional Resize & Target Budget** | Lanczos3 longest-edge cap (`max_side`, never upscales) and binary-search file-size budget (`target_kb`) for `WebP`, `AVIF`, `JPEG`, and quantized `PNG`. |
| **Animated `GIF` / `APNG` → Animated `WebP`** | Full-color animated WebP assembly via `libwebpmux` (`ANMF` chunks) with frame-disposal compositing, lossless/lossy modes, and uniform `max_side` downscaling — no frame dropping. |
| **Motion Photo Recompression** | Splits GCamera Motion Photos (`MotionPhoto` Container & legacy `MicroVideo`), recompresses only the still JPEG, preserves the embedded MP4 verbatim, and rewrites XMP offsets cleanly. Detects Samsung SEF and iOS `.livp`. |
| **Privacy Blur & Media Utilities** | Moderation blur (`Gaussian`, `Pixelate`, `PixelateGaussian` → WebP), dominant color & header gradient wash palette extraction, high-contrast color computation, saliency-based smart focal point crop, and compact `ThumbHash` (~28 bytes) encode/decode to WebP preview. |

## Quick Start (CLI)

```bash
# Build release CLI & native libraries
./scripts/build-desktop.sh
export PATH="$PWD/dist/desktop/linux-x86_64:$PATH"

# Generic framing (auto passthrough for already-compressed media)
mcodec c app.log app.log.mcf --level 6
mcodec d app.log.mcf app.log.out

# Zstd dictionary training & compression
mcodec train ./thumbs -o thumbs.dict
mcodec c thumb01.bin thumb01.mcf --codec zstd --level 9 --dict thumbs.dict

# Sniff format (also detects APNG & Motion Photos)
mcodec sniff photo.jpg

# Static image compression (EXIF orientation auto-baked & GPS/EXIF stripped)
mcodec t photo.jpg --format webp --max-side 1440 --target-kb 100
mcodec t photo.jpg --format avif --quality 65 --avif-speed 6
mcodec t screenshot.png --format png --png-colors 128
mcodec t screenshot.png --format png --lossless --force
mcodec t photo.jpg --format same --quality 82 -o photo-clean.jpg

# Animated GIF or APNG -> animated WebP
mcodec t animation.gif --max-side 240 --quality 75
mcodec t sticker.png --quality 75 -o sticker.webp

# Motion Photo (still JPEG recompressed, MP4 kept bit-for-bit)
mcodec t motion.jpg --max-side 1440 --target-kb 150

# Blur / Palette / ThumbHash
mcodec blur sensitive.jpg --mode pixelate-gaussian --div 16 --sigma 24
mcodec palette avatar.jpg
mcodec thumbhash cover.jpg -o preview.webp
```

## Artifacts & Packages

Every `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) to publish:

- **JVM JAR** (embedded `linux-x86_64` JNI library): `io.github.pandaymx:media-codec:<version>`
- **Android AAR** (16 KB ELF page-size aligned `arm64-v8a` + `x86_64`): `io.github.pandaymx:media-codec-android:<version>`
- **C ABI**: `libmcodec-linux-x86_64.so`, `libmcodec-linux-x86_64.a`, `mcodec.h`
- **CLI binary**: `mcodec-linux-x86_64`

### Java / Android Usage

```java
import io.github.pandaymx.mediacodec.MediaCodec;

byte[] packed = MediaCodec.compressAuto(data, 6);
byte[] restored = MediaCodec.decompress(packed);

byte[] webp = MediaCodec.transcodeToWebp(imgBytes, 80f, false, 1440, 100);
byte[] avif = MediaCodec.transcodeToAvif(imgBytes, 65f, 1440, 0);
byte[] png  = MediaCodec.optimizePng(pngBytes, false, 75f, 0);
byte[] jpg  = MediaCodec.optimizeJpeg(imgBytes, 82f, 1440, 0);
byte[] anim = MediaCodec.transcodeAnimToWebp(gifOrApngBytes, 75f, false, 240);

MediaCodec.PaletteResult pal = MediaCodec.extractPalette(imgBytes);
byte[] thumbHash = MediaCodec.encodeThumbHash(imgBytes);
byte[] preview = MediaCodec.decodeThumbHashToWebp(thumbHash, 80);
```

### C ABI Usage

```c
#include "mcodec.h"

size_t out_len = 0;
int32_t rc = mcodec_transcode_image(
    src, src_len,
    MCODEC_FMT_AVIF, /*quality=*/65.0f, /*lossless=*/0,
    /*max_side=*/1440, /*target_kb=*/0, /*auto_orient=*/1,
    dst, dst_cap, &out_len);
```

## MCF1 Frame Format

| Offset | Bytes | Field |
| :---: | :---: | :--- |
| 0 | 4 | Magic `MCF1` |
| 4 | 1 | Codec (`0`=Store, `1`=Zstd, `2`=LZ4, `3`=Deflate) |
| 5 | 1 | Unified level (`1..=19`, `0` for Store) |
| 6 | 1 | Flags (`bit0`: dictionary used) |
| 7 | 1 | Reserved |
| 8 | 8 | `orig_len` (`u64` LE) |
| 16 | 4 | `dict_id` (CRC32 of dictionary, `0` if unused) |
| 20 | … | Payload |

## Project Structure

```text
├── crates/
│   ├── mcodec-core/   # Core Rust library (framing, codecs, media, anim, motion, blur, palette, smart_crop, thumbhash)
│   ├── mcodec-ffi/    # C ABI cdylib/staticlib + include/mcodec.h
│   ├── mcodec-jni/    # JNI cdylib (JVM & Android 16 KB aligned)
│   └── mcodec-cli/    # `mcodec` CLI binary
├── java/              # JVM JAR wrapper & JNI smoke test (io.github.pandaymx:media-codec)
├── android/           # Android Library AAR module (io.github.pandaymx:media-codec-android)
└── scripts/           # build-desktop.sh & build-android.sh (NDK r28 + 16 KB ELF check)
```

## Building & Testing

```bash
cargo test --workspace
./scripts/build-desktop.sh
(cd java && ../android/gradlew build smoke --no-daemon)
./scripts/build-android.sh --abi arm64-v8a,x86_64   # Requires Android NDK r28+
(cd android && ./gradlew :media-codec:assembleRelease --no-daemon)
```

## License

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)
