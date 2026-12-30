# media-codec-rs

[![License](https://img.shields.io/badge/License-MITNC--1.0-orange.svg)](LICENSE)
[![CI](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/pandaymx/media-codec-rs)](https://github.com/pandaymx/media-codec-rs/releases)
[![Playground](https://img.shields.io/badge/WASM%20Playground-Live-38bdf8.svg)](https://pandaymx.github.io/media-codec-rs/)
[![Android 16KB](https://img.shields.io/badge/Android-16KB%20Page%20Aligned-3DDC84.svg)](#artifacts--packages)

**[English](README.md) | [简体中文](README.zh-CN.md)** · **[Live WebAssembly Playground (Zero Upload)](https://pandaymx.github.io/media-codec-rs/)**

A cross-platform **Rust media & data compression engine** with C ABI, Fat Multi-Platform JVM JAR, Android 16 KB page-size-aligned AAR, multithreaded batch CLI, and a pure-Rust **WebAssembly** frontend. Zero runtime system library dependencies (`zstd`, `lz4`, `libwebp` compiled from source via `cc` under the `native` feature; pure-Rust `brotli`, `deflate`, `ravif`, `moxcms`, `fast_image_resize`, `ssimulacra2`, and `NeuQuant` run natively and in WASM).

## What's New in v1.1.0

- **Color & Safety**: Embedded RGB ICC profile → sRGB conversion (`moxcms`) prevents Display P3 wash-out on metadata strip; `DecodeLimits` decompression bomb guard (`16384×16384`, `64 MP`, `512 MiB` default); added `BMP` and `TIFF` input support.
- **Perceptual Quality & PNG**: Pure-Rust `SSIMULACRA2` scoring (`mcodec score`) and perceptual auto-quality search (`--min-ssim` for `WebP` / `JPEG` / `PNG`); lossless PNG auto-reduction (exact 1/2/4/8-bit indexed + Grayscale/GrayAlpha/RGB/RGBA + multi-filter); Floyd-Steinberg dithering (`--png-dither`) for quantized PNG.
- **Performance & Batch CLI**: SIMD-accelerated resizing (`fast_image_resize`) with alpha premultiplication; multithreaded directory batching (`-j / --jobs`, `--dry-run`, `--json`) for `mcodec t` and `mcodec crop`.
- **Data & Streaming**: Pure-Rust **`Brotli`** codec (`codec=4`) and chunked **`MCS1`** streaming format (`--stream --chunk-kb`) with per-chunk CRC32 & Store fallback.
- **Smart Crop & Animated WebP**: End-to-end focal-point crop & export (`mcodec crop`, C ABI `mcodec_smart_crop_image`, JNI `smartCropImage`, WASM); GIF/APNG consecutive duplicate frame merging (`dedup_frames`) and `--max-fps` frame-rate capping.
- **WebAssembly & Multi-Platform**: Pure-Rust `mcodec-wasm` crate + interactive local-only GitHub Pages playground, plus Release matrix for `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `windows-x86_64`, and Android `arm64-v8a`/`x86_64`.

## Capabilities

| Category | Features |
| :--- | :--- |
| **Framing (`MCF1` / `MCS1`)** | Unified level `1..=19` across `Zstd`, `LZ4`, `Deflate`, `Brotli`, and `Store`. Single-frame `MCF1` + low-memory chunked `MCS1` streaming with per-chunk CRC32, Store fallback when incompressible, and decompression bomb guards. |
| **Media Sniffing & Zstd Dict** | Magic-byte detection for 24 formats (22 incompressible media/archive formats + compressible `BMP` and `TIFF`). `auto` passes compressed media straight through; `train` builds Zstd dictionaries for homogeneous batches. |
| **Static Image Pipeline** | Inputs: `PNG` / `JPEG` / `WebP` / `BMP` / `TIFF`. Outputs: `WebP` (lossy/lossless; lossless-only in WASM), `AVIF` (`ravif`), `JPEG` (alpha flattened to white), and `PNG` (auto-reduced lossless multi-filter or NeuQuant + Floyd-Steinberg quantized with `tRNS` alpha). |
| **Color, EXIF & Budget** | EXIF orientation baking (`auto_orient`), RGB ICC → sRGB (`moxcms`), metadata stripping, SIMD Lanczos3 `max_side`, `target_kb` budget search, and `SSIMULACRA2` `--min-ssim` search (`WebP`/`JPEG`/`PNG`). |
| **Animated `GIF` / `APNG` → `WebP`** | `libwebpmux` assembly with frame-disposal compositing, SIMD scaling, duplicate frame merging, and `--max-fps` capping. |
| **Motion Photo** | Splits GCamera `MotionPhoto` / `MicroVideo`, recompresses only the still JPEG, preserves MP4 verbatim, rewrites XMP offsets. Detects Samsung SEF and iOS `.livp`. |
| **Smart Crop, Blur, Palette & ThumbHash** | Saliency/skin-tone focal point crop & export, privacy blur (`Gaussian` / `Pixelate` / `PixelateGaussian`), dominant palette + gradient wash + contrast color, and compact `ThumbHash` (~28 B) encode/decode. |

## Measured Benchmarks (Linux `x86_64` release build)

### Data Compression (`1.20 MB` structured log sample, `mcodec bench`)

| Codec | Level | Compressed | Ratio | Encode | Decode |
| :--- | :---: | ---: | ---: | ---: | ---: |
| `zstd` | 1 | 210 B | 5,714.3× | 0.23 ms | 0.49 ms |
| `zstd` | 6 | 209 B | 5,741.6× | 1.60 ms | 0.12 ms |
| `zstd` | 19 | 195 B | 6,153.8× | 17.07 ms | 0.12 ms |
| `lz4` | 1 | 4,800 B | 250.0× | 0.22 ms | 0.12 ms |
| `lz4` | 3 | 4,979 B | 241.0× | 0.17 ms | 0.06 ms |
| `deflate` | 6 | 3,589 B | 334.4× | 2.06 ms | 0.43 ms |
| `brotli` | 6 | 83 B | 14,457.8× | 4.18 ms | 0.25 ms |
| `brotli` | 19 | 83 B | 14,457.8× | 22.47 ms | 0.25 ms |

Streaming `MCS1` (`brotli` level 6, `128 KiB` chunks): `1,200,000 B → 812 B` (`1,477.8×`, 10 chunks, `8.7 ms` enc / `1.6 ms` dec).

### Image Transcoding (`640×480` noisy gradient PNG, `747,337 B`)

| Mode | Output Size | Saved | Time |
| :--- | ---: | ---: | ---: |
| `AVIF q65 speed=8` | 16,810 B | 97.8% | 931.6 ms |
| `WebP q95` (`min_ssim` search ceiling) | 41,592 B | 94.4% | 2,127 ms |
| `JPEG q80` | 44,413 B | 94.1% | 10.8 ms |
| `PNG <= 128c dither=0.75` | 74,564 B | 90.0% | 1,026 ms |
| `Smart Crop 1:1 -> WebP` (`max_side=256`) | 2,900 B | 99.6% | 12.2 ms |

## Quick Start (CLI)

```bash
./scripts/build-desktop.sh
export PATH="$PWD/dist/desktop/linux-x86_64:$PATH"

# Single-frame MCF1 & chunked MCS1 streaming (auto-detected on decompress)
mcodec c app.log app.log.mcf --codec brotli --level 6
mcodec c huge.log huge.mcs --codec zstd --level 6 --stream --chunk-kb 1024
mcodec d huge.mcs huge.out

# Zstd dictionary training
mcodec train ./thumbs -o thumbs.dict
mcodec c thumb01.bin thumb01.mcf --codec zstd --level 9 --dict thumbs.dict

# Static image transcoding (single file or parallel directory batch)
mcodec t photo.jpg --format webp --min-ssim 80
mcodec t photo.jpg --format avif --quality 65 --avif-speed 6
mcodec t ui.png --format png --png-colors 128 --png-dither 0.75
mcodec t ui.png --format png --lossless --force
mcodec t ./photos ./optimized --format webp --min-ssim 78 --jobs 4 --json

# Animated GIF / APNG -> WebP with FPS cap & automatic duplicate frame merging
mcodec t anim.gif --max-side 360 --max-fps 15 --quality 75

# Smart focal-point crop & perceptual scoring
mcodec crop ./photos ./covers --aspect 1:1 --max-side 1080 --format avif --json
mcodec score original.png compressed.webp --json

# Motion Photo / Blur / Palette / ThumbHash
mcodec t motion.jpg --max-side 1440 --target-kb 150
mcodec blur sensitive.jpg --mode pixelate-gaussian --div 16 --sigma 24
mcodec palette avatar.jpg
mcodec thumbhash cover.jpg -o preview.webp
```

## Artifacts & Packages

Every `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) across 4 desktop runners + Android:

- **Fat Multi-Platform JVM JAR** (`linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `windows-x86_64`): `io.github.pandaymx:media-codec:<version>`
- **Android AAR** (16 KB ELF page-size aligned `arm64-v8a` + `x86_64`): `io.github.pandaymx:media-codec-android:<version>`
- **C ABI & CLI**: binaries & libs for `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `windows-x86_64` + `mcodec.h`
- **WebAssembly Playground**: https://pandaymx.github.io/media-codec-rs/ (built cleanly by [`.github/workflows/pages.yml`](.github/workflows/pages.yml))

> **Note on WASM & AVIF**: `mcodec-wasm` builds with zero C dependencies (`default-features = false`). It supports `Brotli` / `Deflate` / `Store`, `AVIF` / `JPEG` / `PNG` / lossless `WebP`, ICC→sRGB, Floyd-Steinberg PNG, smart crop, blur, palette, ThumbHash, and `SSIMULACRA2` for `JPEG`/`PNG`/`WebP`. Lossy `WebP`, `Zstd`, `LZ4`, and animated `WebP` require the `native` feature (`libwebp`/`zstd`/`lz4`). `AVIF` decoding is not included in pure Rust, so `--min-ssim` applies to `WebP`/`JPEG`/`PNG`.

### Java / Android Usage

```java
import io.github.pandaymx.mediacodec.MediaCodec;

byte[] br = MediaCodec.compress(data, MediaCodec.CODEC_BROTLI, 6);
byte[] restored = MediaCodec.decompress(br);

byte[] webp = MediaCodec.transcodeImageEx(
    imgBytes, MediaCodec.FMT_WEBP, 80f, false, 1440, 0,
    true, true, 80f, 256, 0.75f, 6);
double ssim = MediaCodec.perceptualScore(imgBytes, webp);

MediaCodec.FocalPointResult focal = MediaCodec.extractFocalPoint(imgBytes);
byte[] cover = MediaCodec.smartCropImage(imgBytes, 1.0f, MediaCodec.FMT_AVIF, 65f, false, 1080, 0);
byte[] anim = MediaCodec.transcodeAnimToWebpEx(gifOrApngBytes, 75f, false, 360, 15f);
```

### C ABI Usage

```c
#include "mcodec.h"

size_t out_len = 0;
int32_t rc = mcodec_transcode_image_ex(
    src, src_len,
    MCODEC_FMT_JPEG, /*quality=*/80.0f, /*lossless=*/0,
    /*max_side=*/1440, /*target_kb=*/0, /*auto_orient=*/1,
    /*convert_icc=*/1, /*min_ssim=*/80.0f,
    /*png_colors=*/256, /*png_dither=*/0.75f, /*avif_speed=*/6,
    dst, dst_cap, &out_len);
```

## Project Structure

```text
├── crates/
│   ├── mcodec-core/   # Core library (framing, MCS1 stream, codecs, SIMD resize, ICC, SSIMULACRA2, media, anim, motion, smart_crop, blur, palette, thumbhash)
│   ├── mcodec-ffi/    # C ABI cdylib/staticlib + include/mcodec.h
│   ├── mcodec-jni/    # JNI cdylib (multi-platform JVM & Android 16 KB aligned)
│   ├── mcodec-cli/    # `mcodec` CLI binary (batch rayon + JSON reports)
│   └── mcodec-wasm/   # Pure-Rust wasm-bindgen crate (zero C dependencies)
├── web/               # Zero-upload GitHub Pages WebAssembly Playground
├── java/              # Fat multi-platform JVM JAR & JNI smoke test
├── android/           # Android Library AAR module (NDK r28, 16 KB page aligned)
└── scripts/           # build-desktop.sh & build-android.sh
```

## Building & Testing

```bash
cargo test --workspace
cargo build -p mcodec-wasm --target wasm32-unknown-unknown --release
./scripts/build-desktop.sh
(cd java && ../android/gradlew build smoke --no-daemon)
./scripts/build-android.sh --abi arm64-v8a,x86_64   # Requires Android NDK r28+
(cd android && ./gradlew :media-codec:assembleRelease --no-daemon)
```

## License

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)
