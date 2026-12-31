# media-codec-rs

[![License](https://img.shields.io/badge/License-MITNC--1.0-orange.svg)](LICENSE)
[![CI](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/pandaymx/media-codec-rs)](https://github.com/pandaymx/media-codec-rs/releases)
[![Playground](https://img.shields.io/badge/WASM%20Playground-Live-38bdf8.svg)](https://pandaymx.github.io/media-codec-rs/)
[![Android 16KB](https://img.shields.io/badge/Android-16KB%20Page%20Aligned-3DDC84.svg)](#artifacts--packages)

**[English](README.md) | [简体中文](README.zh-CN.md)** · **[Live WebAssembly Playground (Local TinyPNG · Zero Upload)](https://pandaymx.github.io/media-codec-rs/)**

A cross-platform **Rust media & data compression engine** with C ABI, Fat Multi-Platform JVM JAR, Android 16 KB page-size-aligned AAR, multithreaded batch CLI, and a pure-Rust **WebAssembly** frontend. Zero runtime system library dependencies (`zstd`, `lz4`, `libwebp` compiled from source via `cc` under the `native` feature; pure-Rust `brotli`, `deflate`, `ravif`, `jpeg-encoder`, `kamadak-exif`, `moxcms`, `fast_image_resize`, `ssimulacra2`, and `NeuQuant` run natively and in WASM).

## What's New in v1.2.0 ("Local TinyPNG + Image CDN Kit")

- **Progressive + Optimized Huffman JPEG**: Replaced default baseline JPEG encoding with pure-Rust `jpeg-encoder` supporting progressive scans (`SOF2`), optimized Huffman tables, and adaptive `4:2:0`/`4:4:4` chroma subsampling (`--no-progressive` opt-out).
- **Auto-Trim Borders (`--trim`)**: Automatically trims uniform or transparent outer margins around UI icons, screenshots, and product photos with configurable per-channel tolerance (`--trim-fuzz`).
- **Privacy & Metadata Auditor (`mcodec meta`)**: Pure-Rust header-level audit for EXIF camera/author/orientation, embedded GPS coordinates, wide-gamut ICC profiles, PNG text chunks (`tEXt`/`zTXt`/`iTXt`), APNG, and Motion Photo tails (single file or parallel directory audit with `--json`).
- **Perceptual Hashing & Near-Duplicate Clustering (`mcodec dedup`)**: Pure-Rust 64-bit `dHash` / DCT `pHash` + Union-Find grouping with Hamming distance threshold, suggesting the highest-resolution copy to keep.
- **Responsive Multi-Variant Generator (`mcodec variants`)**: Single-decode multi-width × multi-format export with JSON `manifest.json` (`<picture>` HTML, `srcset`, `ThumbHash`, dominant palette, focal point, `dHash`/`pHash`).
- **"Local TinyPNG" WebAssembly Playground**: Multi-file drag-and-drop, parallel Web Worker pool, automatic `pHash` near-duplicate badges, privacy audit card, Progressive JPEG & Auto-Trim controls, and zero-dependency PKZIP batch download.

## Capabilities

| Category | Features |
| :--- | :--- |
| **Framing (`MCF1` / `MCS1`)** | Unified level `1..=19` across `Zstd`, `LZ4`, `Deflate`, `Brotli`, and `Store`. Single-frame `MCF1` + chunked `MCS1` streaming with per-chunk CRC32, Store fallback, and decompression bomb guards. |
| **Media Sniffing & Zstd Dict** | Magic-byte detection for 24 formats (22 incompressible media/archive formats + compressible `BMP`/`TIFF`). `auto` passes compressed media straight through; `train` builds Zstd dictionaries for homogeneous batches. |
| **Static Image Pipeline** | Inputs: `PNG` / `JPEG` / `WebP` / `BMP` / `TIFF`. Outputs: `WebP` (lossy/lossless; lossless-only in WASM), `AVIF` (`ravif`), progressive/baseline optimized `JPEG`, and auto-reduced lossless or NeuQuant + Floyd-Steinberg quantized `PNG` (`tRNS` alpha). |
| **Color, EXIF, Trim & Budget** | Auto-trim (`--trim`), EXIF orientation baking (`auto_orient`), RGB ICC → sRGB (`moxcms`), privacy strip, SIMD Lanczos3 `max_side`, `target_kb` search, and `SSIMULACRA2` `--min-ssim` search (`WebP`/`JPEG`/`PNG`). |
| **Audit, Dedup & Variants** | `mcodec meta` privacy audit, `mcodec dedup` 64-bit `pHash`/`dHash` clustering, `mcodec variants` responsive assets + `<picture>` manifest. |
| **Animated `GIF`/`APNG` & Motion Photo** | Animated WebP via `libwebpmux` (SIMD scaling, duplicate frame merge, `--max-fps`); GCamera `MotionPhoto`/`MicroVideo` still recompression keeping MP4 verbatim. |
| **Smart Crop, Blur, Palette & ThumbHash** | Saliency/skin-tone focal point crop & export, privacy blur (`Gaussian`/`Pixelate`/`PixelateGaussian`), dominant palette + wash + contrast, and compact `ThumbHash` (~28 B) encode/decode. |

## Measured Benchmarks (Linux `x86_64` release build)

### Data Compression (`1.20 MB` structured log sample, `mcodec bench`)

| Codec | Level | Compressed | Ratio | Encode | Decode |
| :--- | :---: | ---: | ---: | ---: | ---: |
| `zstd` | 1 | 210 B | 5,714.3× | 0.23 ms | 0.49 ms |
| `zstd` | 6 | 209 B | 5,741.6× | 1.60 ms | 0.12 ms |
| `zstd` | 19 | 195 B | 6,153.8× | 17.07 ms | 0.12 ms |
| `lz4` | 1 | 4,800 B | 250.0× | 0.22 ms | 0.12 ms |
| `deflate` | 6 | 3,589 B | 334.4× | 2.06 ms | 0.43 ms |
| `brotli` | 6 | 83 B | 14,457.8× | 4.18 ms | 0.25 ms |

Streaming `MCS1` (`brotli` level 6, `128 KiB` chunks): `1,200,000 B → 812 B` (`1,477.8×`, 10 chunks, `8.7 ms` enc / `1.6 ms` dec).

### v1.2.0 Image Pipeline (`640×480` scene PNG `334,923 B` & bordered `400×300` PNG `100,814 B`)

| Operation | Output Size | Saved | Time |
| :--- | ---: | ---: | ---: |
| `JPEG q80` progressive (`SOF2`, opt. Huffman) | 30,992 B | 90.7% | 7.8 ms |
| `JPEG q80` baseline (`SOF0`, opt. Huffman) | 28,458 B | 91.5% | 7.9 ms |
| `--trim --trim-fuzz 4` lossless PNG (`400×300 → 320×240`) | 60,654 B | 39.8% | 98.0 ms |
| `variants 320w` (`AVIF` / `WebP` / `JPEG`) | 1,921 / 2,026 / 6,306 B | — | — |
| `variants 640w` (`AVIF` / `WebP` / `JPEG`) | 18,536 / 21,178 / 30,992 B | — | — |
| `dedup` (`scene_a.png` vs `320w q60 JPEG`) | `pHash dist = 0` | Matched | — |

## Quick Start (CLI)

```bash
./scripts/build-desktop.sh
export PATH="$PWD/dist/desktop/linux-x86_64:$PATH"

# Metadata & privacy audit (single file or directory)
mcodec meta photo.jpg
mcodec meta ./photos --json

# Near-duplicate detection (pHash / dHash)
mcodec dedup ./photos --algo phash --threshold 6 --json

# Responsive multi-width x multi-format generator + <picture> manifest.json
mcodec variants hero.png ./out --widths 320,640,1280 --formats avif,webp,jpeg --json

# Progressive optimized JPEG / auto-trim / batch transcode / smart crop
mcodec t photo.png --format jpeg --quality 80
mcodec t photo.png --format jpeg --quality 80 --no-progressive
mcodec t icon.png --format png --lossless --trim --trim-fuzz 4
mcodec t ./photos ./optimized --format webp --min-ssim 78 --jobs 4 --json
mcodec crop ./photos ./covers --aspect 1:1 --max-side 1080 --format avif --json
mcodec score original.png compressed.webp --json

# Single-frame MCF1 & chunked MCS1 streaming
mcodec c huge.log huge.mcs --codec zstd --level 6 --stream --chunk-kb 1024
mcodec d huge.mcs huge.out
```

## Artifacts & Packages

Every `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) across 4 desktop runners + Android:

- **Fat Multi-Platform JVM JAR** (`linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `windows-x86_64`): `io.github.pandaymx:media-codec:<version>`
- **Android AAR** (16 KB ELF page-size aligned `arm64-v8a` + `x86_64`): `io.github.pandaymx:media-codec-android:<version>`
- **C ABI & CLI**: binaries & libs for `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `windows-x86_64` + `mcodec.h`
- **Local TinyPNG Playground (WASM)**: https://pandaymx.github.io/media-codec-rs/

### Java / Android Usage

```java
import io.github.pandaymx.mediacodec.MediaCodec;

MediaCodec.PerceptualHashResult h = MediaCodec.perceptualHash(imgBytes);
int dist = MediaCodec.hammingDistance(h.phash, other.phash);
String metaJson = MediaCodec.inspectMetadataJson(imgBytes);
byte[] trimmed = MediaCodec.trimImage(imgBytes, 4, MediaCodec.FMT_PNG, 80f, true, 0);
```

### C ABI Usage

```c
#include "mcodec.h"

mcodec_phash_t ph;
mcodec_perceptual_hash(src, src_len, &ph);
uint32_t dist = mcodec_hamming_distance(ph.phash, other.phash);

size_t out_len = 0;
mcodec_inspect_metadata_json(src, src_len, buf, sizeof(buf), &out_len);

mcodec_trim_rect_t rect;
mcodec_trim_image(src, src_len, 4, MCODEC_FMT_PNG, 80.0f, 1, 0, &rect, dst, dst_cap, &out_len);
```

## License

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)
