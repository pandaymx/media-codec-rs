# media-codec-rs

[![License](https://img.shields.io/badge/License-MITNC--1.0-orange.svg)](LICENSE)
[![CI](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/pandaymx/media-codec-rs)](https://github.com/pandaymx/media-codec-rs/releases)
[![Playground](https://img.shields.io/badge/WASM%20Playground-Live-38bdf8.svg)](https://pandaymx.github.io/media-codec-rs/)
[![Android 16KB](https://img.shields.io/badge/Android-16KB%20Page%20Aligned-3DDC84.svg)](#制品与包发布)

**[English](README.md) | [简体中文](README.zh-CN.md)** · **[在线 WebAssembly 演示页（零上传纯本地）](https://pandaymx.github.io/media-codec-rs/)**

跨平台 **Rust 多媒体与数据压缩引擎**，统一提供 C ABI、多平台 Fat JVM JAR、Android 16 KB 页对齐 AAR、多线程批量 CLI 与纯 Rust **WebAssembly** 绑定。零运行时系统库依赖（`native` feature 源码级编入 `zstd`/`lz4`/`libwebp`；纯 Rust `brotli`/`deflate`/`ravif`/`moxcms`/`fast_image_resize`/`ssimulacra2`/`NeuQuant` 可直编 WASM）。

## v1.1.0 核心升级

- **色彩准确与安全护栏**：基于纯 Rust `moxcms` 自动将内嵌 RGB ICC Profile（如 iPhone Display P3）转换到 sRGB，避免剥离元数据后偏灰；新增 `DecodeLimits` 解压炸弹上限（默认 `16384×16384` / `64 MP` / `512 MiB`）；新增 `BMP` / `TIFF` 输入解码。
- **感知画质与 PNG 深度优化**：集成纯 Rust `SSIMULACRA2` 评估（`mcodec score`）与 `--min-ssim` 自动寻优（`WebP` / `JPEG` / `PNG`）；无损 PNG 支持 1/2/4/8-bit 精确索引降维、Grayscale/GrayAlpha/RGB/RGBA 自动降通道与多滤镜竞选；有损量化 PNG 新增 Floyd-Steinberg 抖动（`--png-dither`）。
- **SIMD 缩放与并发批处理**：`fast_image_resize` SIMD 缩放（RGBA 预乘 Alpha 防暗边）；CLI 新增目录级多线程并发（`-j / --jobs`、`--dry-run`、`--json` 汇总报告）。
- **Brotli 与流式分块**：新增纯 Rust `Brotli`（`codec=4`）与低内存分块流格式 `MCS1`（`--stream --chunk-kb`，逐块 CRC32 校验与 Store 回退）。
- **智能裁切导出与动图优化**：打通 `mcodec crop` / C ABI / JNI / WASM 一站式焦点裁切导出；GIF/APNG 转动态 WebP 支持连续重复帧合并（`dedup_frames`）与 `--max-fps` 降帧。
- **WASM 演示页与全平台发布**：新增 `mcodec-wasm` 与纯前端零上传 GitHub Pages 演示页；Release 扩展至 `linux-x86_64`、`linux-aarch64`、`macos-aarch64`、`windows-x86_64` 与 Android `arm64-v8a`/`x86_64`。

## 实测基准（Linux `x86_64` Release 构建）

### 通用数据压缩（`1.20 MB` 结构化日志，`mcodec bench`）

| 算法 | 档位 | 压缩后 | 压缩比 | 编码耗时 | 解码耗时 |
| :--- | :---: | ---: | ---: | ---: | ---: |
| `zstd` | 1 | 210 B | 5,714.3× | 0.23 ms | 0.49 ms |
| `zstd` | 6 | 209 B | 5,741.6× | 1.60 ms | 0.12 ms |
| `zstd` | 19 | 195 B | 6,153.8× | 17.07 ms | 0.12 ms |
| `lz4` | 1 | 4,800 B | 250.0× | 0.22 ms | 0.12 ms |
| `deflate` | 6 | 3,589 B | 334.4× | 2.06 ms | 0.43 ms |
| `brotli` | 6 | 83 B | 14,457.8× | 4.18 ms | 0.25 ms |

流式分块 `MCS1`（`brotli` level 6，`128 KiB` 分块）：`1,200,000 B → 812 B`（`1,477.8×`，10 分块，编码 `8.7 ms` / 解码 `1.6 ms`）。

### 图像转码（`640×480` 噪点渐变 PNG，`747,337 B`）

| 模式 | 输出大小 | 节省比例 | 耗时 |
| :--- | ---: | ---: | ---: |
| `AVIF q65 speed=8` | 16,810 B | 97.8% | 931.6 ms |
| `WebP q95`（`min_ssim` 寻优上限） | 41,592 B | 94.4% | 2,127 ms |
| `JPEG q80` | 44,413 B | 94.1% | 10.8 ms |
| `PNG <= 128c dither=0.75` | 74,564 B | 90.0% | 1,026 ms |
| `Smart Crop 1:1 -> WebP`（`max_side=256`） | 2,900 B | 99.6% | 12.2 ms |

## CLI 快速上手

```bash
./scripts/build-desktop.sh
export PATH="$PWD/dist/desktop/linux-x86_64:$PATH"

# 单帧 MCF1 与流式分块 MCS1（解压自动识别魔数）
mcodec c app.log app.log.mcf --codec brotli --level 6
mcodec c huge.log huge.mcs --codec zstd --level 6 --stream --chunk-kb 1024
mcodec d huge.mcs huge.out

# 静图压缩与目录级多线程批处理
mcodec t photo.jpg --format webp --min-ssim 80
mcodec t photo.jpg --format avif --quality 65 --avif-speed 6
mcodec t ui.png --format png --png-colors 128 --png-dither 0.75
mcodec t ui.png --format png --lossless --force
mcodec t ./photos ./optimized --format webp --min-ssim 78 --jobs 4 --json

# 动图 GIF/APNG 转动态 WebP（支持降帧与自动合并重复帧）
mcodec t anim.gif --max-side 360 --max-fps 15 --quality 75

# 智能焦点裁切导出与感知画质评分
mcodec crop ./photos ./covers --aspect 1:1 --max-side 1080 --format avif --json
mcodec score original.png compressed.webp --json

# 实况照片 / 打码 / 调色板 / ThumbHash
mcodec t motion.jpg --max-side 1440 --target-kb 150
mcodec blur sensitive.jpg --mode pixelate-gaussian --div 16 --sigma 24
mcodec palette avatar.jpg
mcodec thumbhash cover.jpg -o preview.webp
```

## 制品与包发布

推送 `v*` Tag 会触发 [`.github/workflows/release.yml`](.github/workflows/release.yml) 跨 4 平台矩阵 + Android 自动发布：

- **Fat 多平台 JVM JAR**（内嵌 `linux-x86_64`、`linux-aarch64`、`macos-aarch64`、`windows-x86_64`）：`io.github.pandaymx:media-codec:<version>`
- **Android AAR**（NDK r28，16 KB 页对齐 `arm64-v8a` + `x86_64`）：`io.github.pandaymx:media-codec-android:<version>`
- **C ABI & CLI**：`linux-x86_64`、`linux-aarch64`、`macos-aarch64`、`windows-x86_64` 与 `mcodec.h`
- **在线 WebAssembly 演示页**：https://pandaymx.github.io/media-codec-rs/

> **WASM / AVIF 边界说明**：`mcodec-wasm` 关闭 `native` feature（零 C 依赖），支持 `Brotli`/`Deflate`/`Store`、`AVIF`/`JPEG`/`PNG`/无损 `WebP`、ICC→sRGB、Floyd-Steinberg 量化 PNG、智能裁切、打码、调色板、ThumbHash 及 `JPEG`/`PNG`/`WebP` 的 `SSIMULACRA2`；有损 `WebP`、`Zstd`、`LZ4`、动图 `WebP` 需启用 `native` feature；由于纯 Rust 不含 AV1 解码器，`--min-ssim` 仅适用于 `WebP`/`JPEG`/`PNG`。

## 本地构建与测试

```bash
cargo test --workspace
cargo build -p mcodec-wasm --target wasm32-unknown-unknown --release
./scripts/build-desktop.sh
(cd java && ../android/gradlew build smoke --no-daemon)
./scripts/build-android.sh --abi arm64-v8a,x86_64   # 需 Android NDK r28+
(cd android && ./gradlew :media-codec:assembleRelease --no-daemon)
```

## 许可证

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)
