# media-codec-rs

[![License](https://img.shields.io/badge/License-MITNC--1.0-orange.svg)](LICENSE)
[![CI](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/pandaymx/media-codec-rs)](https://github.com/pandaymx/media-codec-rs/releases)
[![Playground](https://img.shields.io/badge/WASM%20Playground-Live-38bdf8.svg)](https://pandaymx.github.io/media-codec-rs/)
[![Android 16KB](https://img.shields.io/badge/Android-16KB%20Page%20Aligned-3DDC84.svg)](#制品与包发布)

**[English](README.md) | [简体中文](README.zh-CN.md)** · **[在线 WebAssembly 演示页（本地版 TinyPNG · 零上传）](https://pandaymx.github.io/media-codec-rs/)**

跨平台 **Rust 多媒体与数据压缩引擎**，统一提供 C ABI、多平台 Fat JVM JAR、Android 16 KB 页对齐 AAR、多线程批量 CLI 与纯 Rust **WebAssembly** 绑定。零运行时系统库依赖（`native` feature 源码级编入 `zstd`/`lz4`/`libwebp`；纯 Rust `brotli`/`deflate`/`ravif`/`jpeg-encoder`/`kamadak-exif`/`moxcms`/`fast_image_resize`/`ssimulacra2`/`NeuQuant` 均可直编 WASM）。

## v1.2.0 核心升级（本地版 TinyPNG + 图床工具套件）

- **渐进式 + 优化霍夫曼表 JPEG**：切换至纯 Rust `jpeg-encoder`，默认启用渐进扫描（`SOF2`）、优化霍夫曼表与自适应 `4:2:0`/`4:4:4` 子采样（可用 `--no-progressive` 回退基线）。
- **自动裁切白边/透明边（`--trim`）**：自动剥离图标、截图与商品图四周的纯色或全透明边距，支持 `--trim-fuzz` 容差调节。
- **元数据与隐私体检（`mcodec meta`）**：纯 Rust 解析文件头（无需全图解码），排查 EXIF 机型/作者/方向、GPS 坐标泄漏风险、广色域 ICC、PNG 文本块（`tEXt`/`zTXt`/`iTXt`）、APNG 与实况照片，支持目录并发审计与 `--json`。
- **感知哈希与相似图去重（`mcodec dedup`）**：纯 Rust 64 位 `dHash` / DCT `pHash` + 并查集聚类，按汉明距离阈值自动归并并建议保留最高分辨率原图。
- **响应式多规格生成（`mcodec variants`）**：单次解码同时产出多宽度 × 多格式文件与 `manifest.json`（含 `<picture>`、`srcset`、`ThumbHash`、主色调、智能焦点、`dHash`/`pHash`）。
- **本地版 TinyPNG 网页端**：多图拖拽、多 Web Worker 并发队列、`pHash` 相似图自动提示、隐私体检卡片与零依赖 PKZIP 一键打包下载。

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

### v1.2.0 图像管线实测（`640×480` 场景 PNG `334,923 B` 与带白边 `400×300` PNG `100,814 B`）

| 操作 | 输出大小 | 节省比例 | 耗时 |
| :--- | ---: | ---: | ---: |
| `JPEG q80` 渐进式（`SOF2` + 优化霍夫曼） | 30,992 B | 90.7% | 7.8 ms |
| `JPEG q80` 基线（`SOF0` + 优化霍夫曼） | 28,458 B | 91.5% | 7.9 ms |
| `--trim --trim-fuzz 4` 无损 PNG（`400×300 → 320×240`） | 60,654 B | 39.8% | 98.0 ms |
| `variants 320w`（`AVIF` / `WebP` / `JPEG`） | 1,921 / 2,026 / 6,306 B | — | — |
| `variants 640w`（`AVIF` / `WebP` / `JPEG`） | 18,536 / 21,178 / 30,992 B | — | — |
| `dedup`（原图 vs `320w q60 JPEG`） | `pHash dist = 0` | 精确命中 | — |

## CLI 快速上手

```bash
./scripts/build-desktop.sh
export PATH="$PWD/dist/desktop/linux-x86_64:$PATH"

# 元数据与隐私体检（单图或目录并发扫描）
mcodec meta photo.jpg
mcodec meta ./photos --json

# 感知哈希相似图去重
mcodec dedup ./photos --algo phash --threshold 6 --json

# 响应式多规格导出 + <picture> manifest.json
mcodec variants hero.png ./out --widths 320,640,1280 --formats avif,webp,jpeg --json

# 渐进式优化 JPEG / 自动去白边 / 批量转码 / 智能裁切
mcodec t photo.png --format jpeg --quality 80
mcodec t photo.png --format jpeg --quality 80 --no-progressive
mcodec t icon.png --format png --lossless --trim --trim-fuzz 4
mcodec t ./photos ./optimized --format webp --min-ssim 78 --jobs 4 --json
mcodec crop ./photos ./covers --aspect 1:1 --max-side 1080 --format avif --json
mcodec score original.png compressed.webp --json

# 流式分块压缩 / 解压
mcodec c huge.log huge.mcs --codec zstd --level 6 --stream --chunk-kb 1024
mcodec d huge.mcs huge.out
```

## 制品与包发布

推送 `v*` Tag 会触发 [`.github/workflows/release.yml`](.github/workflows/release.yml) 跨 4 平台矩阵 + Android 自动发布：

- **Fat 多平台 JVM JAR**（内嵌 `linux-x86_64`、`linux-aarch64`、`macos-aarch64`、`windows-x86_64`）：`io.github.pandaymx:media-codec:<version>`
- **Android AAR**（NDK r28，16 KB 页对齐 `arm64-v8a` + `x86_64`）：`io.github.pandaymx:media-codec-android:<version>`
- **C ABI & CLI**：`linux-x86_64`、`linux-aarch64`、`macos-aarch64`、`windows-x86_64` 与 `mcodec.h`
- **在线演示页（本地版 TinyPNG）**：https://pandaymx.github.io/media-codec-rs/

## 许可证

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)
