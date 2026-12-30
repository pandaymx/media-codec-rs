# media-codec-rs

[![License](https://img.shields.io/badge/License-MITNC--1.0-orange.svg)](LICENSE)
[![CI](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/pandaymx/media-codec-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/pandaymx/media-codec-rs)](https://github.com/pandaymx/media-codec-rs/releases)
[![Android 16KB](https://img.shields.io/badge/Android-16KB%20Page%20Aligned-3DDC84.svg)](#制品与包发布)

**[English](README.md) | [简体中文](README.zh-CN.md)**

跨平台 **Rust 多媒体与数据压缩引擎**，统一提供 C ABI、JVM JNI、Android 16 KB 页对齐 AAR 与 CLI。零运行时系统库依赖（`zstd` / `lz4` / `libwebp` 源码级编入；`AVIF` 基于纯 Rust `ravif`；有损 `PNG` 量化基于 `NeuQuant`）。

## 核心能力

| 模块 | 说明 |
| :--- | :--- |
| **通用数据封帧（`MCF1`）** | 统一 `1..=19` 档位封装 `Zstd` / `LZ4` / `Deflate` / `Store`；压缩无收益自动回退 Store、解压炸弹上限（4 GiB）、字典 CRC32 校验。 |
| **媒体嗅探与字典批量压缩** | 按魔数识别 22 种已压缩格式（图片/音视频/压缩容器）；`auto` 模式自动直通已压缩媒体避免空转 CPU；支持 `Zstd` 字典训练（`train`）应对同批次相似样本。 |
| **多格式静图压缩（进阶）** | 支持 `PNG` / `JPEG` / `WebP` 输入，输出 **`WebP`**（有损/无损）、**`AVIF`**（纯 Rust `ravif`，可调速度 `1..=10`）、**`JPEG`**（透明底自动白底合成）及 **`PNG`**（无损 `High + Adaptive` 或 **NeuQuant 调色板量化** `2..=256` 色并保留 `tRNS` 透明通道）。 |
| **EXIF 方向自动纠偏与隐私剥离** | 默认将 EXIF Orientation 旋正烘焙进像素（`auto_orient = true`），并在重编码时自动清除 EXIF / GPS / 机型 / 文本元数据。 |
| **等比降采样与目标体积二分** | Lanczos3 最长边限制（`max_side`，只缩不放大）；`target_kb` 自动二分逼近目标体积（支持 `WebP` / `AVIF` / `JPEG` / 有损量化 `PNG`）。 |
| **动图 `GIF` / `APNG` → 动图 `WebP`** | 基于 `libwebpmux`（`ANMF` chunk）组装全彩动图 WebP，支持 dispose 画布合成、有损/无损及统一 `max_side` 降采样，不丢帧。 |
| **实况照片（Motion Photo）重压** | 支持 GCamera 新旧两代 JPEG 动态照片拆分：仅重压静图，尾部 MP4 视频**逐位原样保留**并重写 XMP 偏移；支持识别三星 SEF 与 iOS `.livp`。 |
| **隐私打码与衍生工具** | 审核打码（高斯 / 像素化 / 像素化+高斯 → WebP）、主色调与折叠渐变洗染色提取、高对比动态反色、显著性智能焦点裁剪与紧凑 `ThumbHash`（~28 字节）编解码预览。 |

## CLI 快速上手

```bash
# 编译桌面端 CLI 与原生库
./scripts/build-desktop.sh
export PATH="$PWD/dist/desktop/linux-x86_64:$PATH"

# 通用压缩 / 解压（auto 自动直通已压缩媒体）
mcodec c app.log app.log.mcf --level 6
mcodec d app.log.mcf app.log.out

# Zstd 字典训练与压缩
mcodec train ./thumbs -o thumbs.dict
mcodec c thumb01.bin thumb01.mcf --codec zstd --level 9 --dict thumbs.dict

# 格式嗅探（可识别 APNG 动图与实况照片）
mcodec sniff photo.jpg

# 静图压缩（默认自动纠偏 EXIF 方向并剥离 GPS/机型等隐私信息）
mcodec t photo.jpg --format webp --max-side 1440 --target-kb 100
mcodec t photo.jpg --format avif --quality 65 --avif-speed 6
mcodec t screenshot.png --format png --png-colors 128
mcodec t screenshot.png --format png --lossless --force
mcodec t photo.jpg --format same --quality 82 -o photo-clean.jpg

# 动图 GIF 或 APNG 转动态 WebP
mcodec t animation.gif --max-side 240 --quality 75
mcodec t sticker.png --quality 75 -o sticker.webp

# 实况照片重压（静图缩小、视频逐位保留）
mcodec t motion.jpg --max-side 1440 --target-kb 150

# 打码 / 调色板 / ThumbHash
mcodec blur sensitive.jpg --mode pixelate-gaussian --div 16 --sigma 24
mcodec palette avatar.jpg
mcodec thumbhash cover.jpg -o preview.webp
```

## 制品与包发布

推送 `v*` Tag 会自动触发 [`.github/workflows/release.yml`](.github/workflows/release.yml) 发布：

- **JVM JAR**（内嵌 `linux-x86_64` JNI 库）：`io.github.pandaymx:media-codec:<version>`
- **Android AAR**（16 KB ELF 页对齐 `arm64-v8a` + `x86_64`）：`io.github.pandaymx:media-codec-android:<version>`
- **C ABI**：`libmcodec-linux-x86_64.so`、`libmcodec-linux-x86_64.a`、`mcodec.h`
- **CLI**：`mcodec-linux-x86_64`

## 本地构建与测试

```bash
cargo test --workspace
./scripts/build-desktop.sh
(cd java && ../android/gradlew build smoke --no-daemon)
./scripts/build-android.sh --abi arm64-v8a,x86_64   # 需 Android NDK r28+
(cd android && ./gradlew :media-codec:assembleRelease --no-daemon)
```

## 许可证

[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)
