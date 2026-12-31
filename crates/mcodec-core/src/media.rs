//! Multi-format static image compression & transcoding (`WebP` / `AVIF` / `JPEG` / `PNG`).
//!
//! Features:
//! - Magic-byte sniffing accepting `PNG` / `JPEG` / `WebP` / `BMP` / `TIFF`.
//! - **Decompression bomb protection** ([`DecodeLimits`]) enforced before allocating pixels.
//! - **EXIF orientation auto-correction** (`auto_orient`, default `true`) baked into pixels.
//! - **ICC Profile → sRGB conversion** (`convert_icc_to_srgb`, default `true`) via pure-Rust `moxcms`
//!   so wide-gamut Display P3 photos do not wash out when metadata is stripped.
//! - **Privacy metadata stripping**: re-encoding drops EXIF/GPS/camera/text chunks automatically.
//! - **SIMD-accelerated proportional downscaling** (`max_side`, Lanczos3 via `fast_image_resize`).
//! - **Target file-size budget** (`target_kb`): binary search on quality or palette size.
//! - **Perceptual auto-quality** (`min_ssim`): SSIMULACRA2-guided search for `WebP` / `JPEG` / `PNG`.
//! - **Pure-Rust AVIF** via `ravif` (no `nasm` or external C library needed).
//! - **Lossless PNG auto-reduction** (exact indexed 1/2/4/8-bit + Grayscale/GrayAlpha/RGB/RGBA + multi-filter).
//! - **Quantized PNG with Floyd-Steinberg dithering** and alpha (`tRNS`) preservation.

use std::collections::HashMap;
use std::io::Cursor;

use image::codecs::avif::AvifEncoder;
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, Limits, Rgb, RgbImage,
};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// Target output format for static image compression.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum OutputFormat {
    /// WebP (VP8 lossy / VP8L lossless via libwebp on native; lossless via pure-Rust `image-webp` on WASM).
    #[default]
    Webp = 0,
    /// AVIF (AV1 still image via pure-Rust `ravif`, lossy only).
    Avif = 1,
    /// JPEG (baseline RGB, alpha flattened onto white, EXIF stripped).
    Jpeg = 2,
    /// PNG (auto-reduced lossless multi-filter, or NeuQuant + Floyd-Steinberg quantized PNG when lossy).
    Png = 3,
}

impl OutputFormat {
    pub fn from_id(id: u8) -> Result<Self> {
        match id {
            0 => Ok(Self::Webp),
            1 => Ok(Self::Avif),
            2 => Ok(Self::Jpeg),
            3 => Ok(Self::Png),
            other => Err(CodecError::InvalidCodec(other)),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }
}

/// Safe decoding bounds protecting against image decompression bombs.
#[derive(Copy, Clone, Debug)]
pub struct DecodeLimits {
    /// Maximum allowed width in pixels (default: 16384).
    pub max_width: u32,
    /// Maximum allowed height in pixels (default: 16384).
    pub max_height: u32,
    /// Maximum allowed total pixel count `width * height` (default: 64 MP).
    pub max_pixels: u64,
    /// Maximum allowed decoder memory allocation in bytes (default: 512 MiB).
    pub max_alloc: u64,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            max_width: 16_384,
            max_height: 16_384,
            max_pixels: 64_000_000,
            max_alloc: 512 * 1024 * 1024,
        }
    }
}

/// Static image compression & transcoding options.
#[derive(Copy, Clone, Debug)]
pub struct TranscodeOptions {
    /// Target output format (default: WebP).
    pub format: OutputFormat,
    /// Lossy quality `0..=100` (default: 80). For lossy PNG this tunes NeuQuant sampling factor.
    pub quality: f32,
    /// Lossless mode (supported for WebP and PNG; rejected for AVIF and JPEG).
    pub lossless: bool,
    /// Maximum longest-edge dimension (proportional downscale only; never upscales).
    pub max_side: Option<u32>,
    /// Target file-size ceiling in KiB (binary-searched in lossy mode; conflicts with `lossless` and `min_ssim`).
    pub target_kb: Option<u32>,
    /// Bake EXIF orientation into pixels before encoding (default: `true`).
    pub auto_orient: bool,
    /// Convert embedded RGB ICC profiles (e.g. Display P3, Adobe RGB) to sRGB (default: `true`).
    pub convert_icc_to_srgb: bool,
    /// AVIF encoding speed `1..=10` (1=slowest/smallest, 10=fastest; default: 6).
    pub avif_speed: u8,
    /// Maximum palette size `2..=256` for lossy indexed PNG quantization (default: 256).
    pub png_colors: u16,
    /// Floyd-Steinberg dithering strength `0.0..=1.0` for lossy quantized PNG (default: `0.75`).
    pub png_dither: f32,
    /// Perceptual quality floor (`SSIMULACRA2` `0..=100`); conflicts with `lossless` and `target_kb`.
    pub min_ssim: Option<f32>,
    /// Encode JPEG using progressive scans + optimized Huffman tables (default: `true`).
    pub jpeg_progressive: bool,
    /// Trim uniform or transparent outer borders before resizing/encoding (default: `false`).
    pub trim: bool,
    /// Per-channel tolerance (`0..=255`) for border trimming (default: `4`).
    pub trim_fuzz: u8,
}

impl Default for TranscodeOptions {
    fn default() -> Self {
        Self {
            format: OutputFormat::Webp,
            quality: 80.0,
            lossless: false,
            max_side: None,
            target_kb: None,
            auto_orient: true,
            convert_icc_to_srgb: true,
            avif_speed: 6,
            png_colors: 256,
            png_dither: 0.75,
            min_ssim: None,
            jpeg_progressive: true,
            trim: false,
            trim_fuzz: 4,
        }
    }
}

/// Detailed encoding metadata emitted by [`transcode_image_with_report`].
#[derive(Copy, Clone, Debug)]
pub struct TranscodeReport {
    pub orig_width: u32,
    pub orig_height: u32,
    pub out_width: u32,
    pub out_height: u32,
    pub format: OutputFormat,
    pub bytes_in: usize,
    pub bytes_out: usize,
    pub icc_converted: bool,
    pub ssimulacra2: Option<f64>,
    pub trimmed: bool,
}

/// Returns `true` if `data` is a supported static image input (`PNG`, `JPEG`, `WebP`, `BMP`, `TIFF`).
pub fn can_transcode(data: &[u8]) -> bool {
    matches!(
        sniff(data),
        MediaKind::Jpeg | MediaKind::Png | MediaKind::Webp | MediaKind::Bmp | MediaKind::Tiff
    )
}

/// Decode image bytes enforcing [`DecodeLimits`], applying EXIF orientation and converting
/// embedded RGB ICC profiles (e.g. Display P3) to sRGB when requested.
///
/// Returns `(decoded_image, icc_was_converted)`.
pub(crate) fn decode_oriented_image_with_options(
    data: &[u8],
    auto_orient: bool,
    convert_icc_to_srgb: bool,
    limits: DecodeLimits,
) -> Result<(DynamicImage, bool)> {
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| CodecError::Backend(format!("识别图片格式失败: {e}")))?;

    let mut img_limits = Limits::default();
    img_limits.max_image_width = Some(limits.max_width);
    img_limits.max_image_height = Some(limits.max_height);
    img_limits.max_alloc = Some(limits.max_alloc);
    reader.limits(img_limits);

    let mut decoder = reader
        .into_decoder()
        .map_err(|e| CodecError::Backend(format!("创建图片解码器失败: {e}")))?;

    let (w, h) = decoder.dimensions();
    if w > limits.max_width || h > limits.max_height {
        return Err(CodecError::OutputLimitExceeded {
            limit: (limits.max_width as u64).max(limits.max_height as u64),
        });
    }
    let pixels = (w as u64).saturating_mul(h as u64);
    if pixels > limits.max_pixels {
        return Err(CodecError::OutputLimitExceeded {
            limit: limits.max_pixels,
        });
    }

    let orientation = if auto_orient {
        decoder.orientation().unwrap_or(Orientation::NoTransforms)
    } else {
        Orientation::NoTransforms
    };
    let icc_bytes = if convert_icc_to_srgb {
        decoder.icc_profile().ok().flatten()
    } else {
        None
    };

    let mut img = DynamicImage::from_decoder(decoder)
        .map_err(|e| CodecError::Backend(format!("图片解码失败: {e}")))?;
    if auto_orient {
        img.apply_orientation(orientation);
    }

    let icc_converted = match icc_bytes {
        Some(bytes) if !bytes.is_empty() => convert_rgb_icc_to_srgb(&mut img, &bytes),
        _ => false,
    };

    Ok((img, icc_converted))
}

/// Convert an image carrying an embedded RGB ICC profile into sRGB.
///
/// Only transforms when `src_profile.color_space == DataColorSpace::Rgb` so CMYK JPEGs (already
/// converted to RGB by `image`'s JPEG decoder) are never fed through a CMYK transform.
fn convert_rgb_icc_to_srgb(img: &mut DynamicImage, icc_bytes: &[u8]) -> bool {
    let Ok(src_profile) = ColorProfile::new_from_slice(icc_bytes) else {
        return false;
    };
    if src_profile.color_space != DataColorSpace::Rgb {
        return false;
    }
    let dst_profile = ColorProfile::new_srgb();
    if img.color().has_alpha() {
        let mut rgba = img.to_rgba8();
        let Ok(transform) = src_profile.create_transform_8bit(
            Layout::Rgba,
            &dst_profile,
            Layout::Rgba,
            TransformOptions::default(),
        ) else {
            return false;
        };
        let src = rgba.as_raw().clone();
        if transform.transform(&src, rgba.as_mut()).is_err() {
            return false;
        }
        *img = DynamicImage::ImageRgba8(rgba);
        true
    } else {
        let mut rgb = img.to_rgb8();
        let Ok(transform) = src_profile.create_transform_8bit(
            Layout::Rgb,
            &dst_profile,
            Layout::Rgb,
            TransformOptions::default(),
        ) else {
            return false;
        };
        let src = rgb.as_raw().clone();
        if transform.transform(&src, rgb.as_mut()).is_err() {
            return false;
        }
        *img = DynamicImage::ImageRgb8(rgb);
        true
    }
}

/// Convenience decoder using default limits, EXIF auto-orient, and optional ICC→sRGB conversion.
pub(crate) fn decode_oriented_image(data: &[u8], auto_orient: bool) -> Result<DynamicImage> {
    let (img, _) =
        decode_oriented_image_with_options(data, auto_orient, true, DecodeLimits::default())?;
    Ok(img)
}

/// Validate [`TranscodeOptions`] before decoding or encoding.
pub(crate) fn validate_transcode_options(opts: &TranscodeOptions) -> Result<()> {
    if !opts.quality.is_finite() {
        return Err(CodecError::InvalidArg("quality 必须为有限数"));
    }
    if !opts.png_dither.is_finite() {
        return Err(CodecError::InvalidArg("png_dither 必须为有限数"));
    }
    if opts.lossless && opts.target_kb.is_some() {
        return Err(CodecError::InvalidArg(
            "target_kb 与 lossless 互斥: 无损模式没有质量档位可调",
        ));
    }
    if let Some(score) = opts.min_ssim {
        if !score.is_finite() || !(0.0..=100.0).contains(&score) {
            return Err(CodecError::InvalidArg("min_ssim 必须在 0..=100 范围内"));
        }
        if opts.lossless {
            return Err(CodecError::InvalidArg("min_ssim 与 lossless 互斥"));
        }
        if opts.target_kb.is_some() {
            return Err(CodecError::InvalidArg("min_ssim 与 target_kb 互斥"));
        }
        if opts.format == OutputFormat::Avif {
            return Err(CodecError::InvalidArg(
                "AVIF perceptual auto-quality (--min-ssim) is not available without a native AV1 decoder; use --quality or --target-kb for AVIF, or --min-ssim with WebP/JPEG/PNG",
            ));
        }
        #[cfg(not(feature = "native"))]
        if opts.format == OutputFormat::Webp {
            return Err(CodecError::InvalidArg(
                "lossy WebP requires native libwebp; use --min-ssim with JPEG/PNG in WASM",
            ));
        }
    }
    if opts.lossless && matches!(opts.format, OutputFormat::Avif | OutputFormat::Jpeg) {
        return Err(CodecError::InvalidArg(
            "当前 AVIF/JPEG 路径仅支持有损编码, 请关闭 --lossless 或改用 WebP/PNG",
        ));
    }
    if opts.max_side == Some(0) {
        return Err(CodecError::InvalidArg("max_side 不能为 0"));
    }
    Ok(())
}

/// Compress / transcode a static image (`PNG`/`JPEG`/`WebP`/`BMP`/`TIFF`) into [`OutputFormat`].
pub fn transcode_image(data: &[u8], opts: TranscodeOptions) -> Result<Vec<u8>> {
    let (bytes, _) = transcode_image_with_report(data, opts)?;
    Ok(bytes)
}

/// Like [`transcode_image`], but also returns a [`TranscodeReport`] with dimensions,
/// ICC conversion status, and `SSIMULACRA2` score (when `min_ssim` search ran).
pub fn transcode_image_with_report(
    data: &[u8],
    opts: TranscodeOptions,
) -> Result<(Vec<u8>, TranscodeReport)> {
    let kind = sniff(data);
    match kind {
        MediaKind::Jpeg | MediaKind::Png | MediaKind::Webp | MediaKind::Bmp | MediaKind::Tiff => {}
        MediaKind::Unknown => {
            return Err(CodecError::UnsupportedTranscode {
                from: kind,
                detail: "无法识别的图片格式 (仅支持 PNG/JPEG/WebP/BMP/TIFF)",
            });
        }
        k => {
            return Err(CodecError::UnsupportedTranscode {
                from: k,
                detail: "该格式无需或无法走静图转码路径",
            });
        }
    }

    validate_transcode_options(&opts)?;

    let (img, icc_converted) = decode_oriented_image_with_options(
        data,
        opts.auto_orient,
        opts.convert_icc_to_srgb,
        DecodeLimits::default(),
    )?;
    let (orig_width, orig_height) = (img.width(), img.height());

    let (img, trimmed) = if opts.trim {
        let (t_img, rect) = crate::trim::trim_dynamic_image(&img, opts.trim_fuzz);
        (t_img, rect.trimmed)
    } else {
        (img, false)
    };

    let prepared = if let Some(max_side) = opts.max_side {
        let (nw, nh) = crate::resize::fit_max_side(img.width(), img.height(), max_side);
        if (nw, nh) != (img.width(), img.height()) {
            crate::resize::resize_dynamic_image(&img, nw, nh, true)?
        } else {
            img
        }
    } else {
        img
    };
    let (out_width, out_height) = (prepared.width(), prepared.height());

    let mut enc_opts = opts;
    enc_opts.trim = false;
    enc_opts.max_side = None;
    let (bytes, ssimulacra2) = encode_prepared_image(prepared, enc_opts)?;
    let report = TranscodeReport {
        orig_width,
        orig_height,
        out_width,
        out_height,
        format: opts.format,
        bytes_in: data.len(),
        bytes_out: bytes.len(),
        icc_converted,
        ssimulacra2,
        trimmed,
    };
    Ok((bytes, report))
}

/// Encode an already-decoded (and optionally cropped/oriented) image according to `opts`.
pub(crate) fn encode_prepared_image(
    mut img: DynamicImage,
    opts: TranscodeOptions,
) -> Result<(Vec<u8>, Option<f64>)> {
    validate_transcode_options(&opts)?;

    if let Some(max_side) = opts.max_side {
        let (w, h) = (img.width(), img.height());
        let (nw, nh) = crate::resize::fit_max_side(w, h, max_side);
        if (nw, nh) != (w, h) {
            img = crate::resize::resize_dynamic_image(&img, nw, nh, true)?;
        }
    }

    if let Some(min_ssim) = opts.min_ssim {
        if img.width() >= 8 && img.height() >= 8 {
            return encode_with_min_ssim(&img, opts, min_ssim as f64);
        }
    }

    let bytes = match opts.format {
        OutputFormat::Webp => match opts.target_kb {
            Some(kb) => encode_webp_with_target(&img, kb)?,
            None => encode_webp(&img, opts.quality, opts.lossless)?,
        },
        OutputFormat::Avif => match opts.target_kb {
            Some(kb) => encode_avif_with_target(&img, kb, opts.avif_speed)?,
            None => encode_avif(&img, opts.quality, opts.avif_speed)?,
        },
        OutputFormat::Jpeg => match opts.target_kb {
            Some(kb) => encode_jpeg_with_target(&img, kb, opts.jpeg_progressive)?,
            None => encode_jpeg(&img, opts.quality, opts.jpeg_progressive)?,
        },
        OutputFormat::Png => {
            if opts.lossless {
                encode_png_lossless(&img)?
            } else {
                match opts.target_kb {
                    Some(kb) => {
                        encode_png_with_target(&img, kb, opts.quality, opts.png_colors, opts.png_dither)?
                    }
                    None => {
                        encode_png_quantized(&img, opts.quality, opts.png_colors, opts.png_dither)?
                    }
                }
            }
        }
    };
    Ok((bytes, None))
}

/// Convenience wrapper for `WebP` output (keeps backward-compatible signature).
pub fn transcode_to_webp(data: &[u8], opts: TranscodeOptions) -> Result<Vec<u8>> {
    transcode_image(
        data,
        TranscodeOptions {
            format: OutputFormat::Webp,
            ..opts
        },
    )
}

#[cfg(feature = "native")]
pub(crate) fn encode_webp(img: &DynamicImage, quality: f32, lossless: bool) -> Result<Vec<u8>> {
    let encoder = webp::Encoder::from_image(img)
        .map_err(|e| CodecError::Backend(format!("创建 WebP 编码器失败: {e}")))?;
    let mem = if lossless {
        encoder.encode_lossless()
    } else {
        encoder.encode(quality.clamp(0.0, 100.0))
    };
    Ok(mem.to_vec())
}

#[cfg(not(feature = "native"))]
pub(crate) fn encode_webp(img: &DynamicImage, _quality: f32, lossless: bool) -> Result<Vec<u8>> {
    if !lossless {
        return Err(CodecError::InvalidArg(
            "lossy WebP requires native libwebp; use lossless WebP, AVIF, JPEG, or PNG in WASM",
        ));
    }
    let mut out = Vec::new();
    let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
    if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        encoder
            .encode(rgba.as_raw(), rgba.width(), rgba.height(), ExtendedColorType::Rgba8)
            .map_err(|e| CodecError::Backend(format!("lossless WebP encode failed: {e}")))?;
    } else {
        let rgb = img.to_rgb8();
        encoder
            .encode(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
            .map_err(|e| CodecError::Backend(format!("lossless WebP encode failed: {e}")))?;
    }
    Ok(out)
}

fn encode_webp_with_target(img: &DynamicImage, target_kb: u32) -> Result<Vec<u8>> {
    #[cfg(not(feature = "native"))]
    {
        let _ = (img, target_kb);
        Err(CodecError::InvalidArg(
            "lossy WebP requires native libwebp; use lossless WebP, AVIF, JPEG, or PNG in WASM",
        ))
    }
    #[cfg(feature = "native")]
    {
        binary_search_quality(5, 95, target_kb, |q| encode_webp(img, q as f32, false))
    }
}

fn encode_avif(img: &DynamicImage, quality: f32, speed: u8) -> Result<Vec<u8>> {
    let speed = speed.clamp(1, 10);
    let q = quality.clamp(1.0, 100.0).round() as u8;
    let mut out = Vec::new();
    let encoder = AvifEncoder::new_with_speed_quality(&mut out, speed, q);
    if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        encoder
            .write_image(rgba.as_raw(), rgba.width(), rgba.height(), ExtendedColorType::Rgba8)
            .map_err(|e| CodecError::Backend(format!("AVIF 编码失败: {e}")))?;
    } else {
        let rgb = img.to_rgb8();
        encoder
            .write_image(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
            .map_err(|e| CodecError::Backend(format!("AVIF 编码失败: {e}")))?;
    }
    Ok(out)
}

fn encode_avif_with_target(img: &DynamicImage, target_kb: u32, speed: u8) -> Result<Vec<u8>> {
    let probe_speed = speed.clamp(1, 10).max(7);
    let req_speed = speed.clamp(1, 10);
    let target_bytes = target_kb as f64 * 1024.0;
    let top = encode_avif(img, 95.0, probe_speed)?;
    if top.len() as f64 <= target_bytes {
        return if req_speed < probe_speed {
            encode_avif(img, 95.0, req_speed)
        } else {
            Ok(top)
        };
    }

    let mut low = 15i32;
    let mut high = 95i32;
    let mut best: Option<(i32, Vec<u8>)> = None;
    while low <= high {
        let mid = (low + high) / 2;
        let data = encode_avif(img, mid as f32, probe_speed)?;
        if data.len() as f64 <= target_bytes {
            best = Some((mid, data));
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    match best {
        Some((q, data)) => {
            if req_speed < probe_speed {
                encode_avif(img, q as f32, req_speed)
            } else {
                Ok(data)
            }
        }
        None => encode_avif(img, 15.0, req_speed),
    }
}

pub(crate) fn flatten_to_rgb_white(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        let alpha = a as u16;
        let inv = 255 - alpha;
        let blend = |c: u8| ((c as u16 * alpha + 255 * inv + 127) / 255) as u8;
        out.put_pixel(x, y, Rgb([blend(r), blend(g), blend(b)]));
    }
    out
}

fn encode_jpeg(img: &DynamicImage, quality: f32, progressive: bool) -> Result<Vec<u8>> {
    let rgb = flatten_to_rgb_white(img);
    let w = u16::try_from(rgb.width())
        .map_err(|_| CodecError::InvalidArg("JPEG width exceeds 65535"))?;
    let h = u16::try_from(rgb.height())
        .map_err(|_| CodecError::InvalidArg("JPEG height exceeds 65535"))?;
    let q = quality.clamp(1.0, 100.0).round() as u8;
    let mut out = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, q);
    encoder.set_progressive(progressive);
    encoder.set_optimized_huffman_tables(true);
    encoder.set_sampling_factor(if q >= 94 {
        jpeg_encoder::SamplingFactor::R_4_4_4
    } else {
        jpeg_encoder::SamplingFactor::R_4_2_0
    });
    encoder
        .encode(rgb.as_raw(), w, h, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| CodecError::Backend(format!("JPEG 编码失败: {e}")))?;
    Ok(out)
}

fn encode_jpeg_with_target(img: &DynamicImage, target_kb: u32, progressive: bool) -> Result<Vec<u8>> {
    binary_search_quality(5, 95, target_kb, |q| encode_jpeg(img, q as f32, progressive))
}

fn encode_with_min_ssim(
    img: &DynamicImage,
    opts: TranscodeOptions,
    target_score: f64,
) -> Result<(Vec<u8>, Option<f64>)> {
    let (min_param, max_param): (i32, i32) = match opts.format {
        OutputFormat::Webp => (15, 95),
        OutputFormat::Jpeg => (25, 96),
        OutputFormat::Png => (16, opts.png_colors.clamp(16, 256) as i32),
        OutputFormat::Avif => {
            return Err(CodecError::InvalidArg(
                "AVIF perceptual auto-quality (--min-ssim) is not available without a native AV1 decoder",
            ));
        }
    };

    let encode_param = |p: i32| -> Result<Vec<u8>> {
        match opts.format {
            OutputFormat::Webp => encode_webp(img, p as f32, false),
            OutputFormat::Jpeg => encode_jpeg(img, p as f32, opts.jpeg_progressive),
            OutputFormat::Png => encode_png_indexed(img, opts.quality, p as u16, opts.png_dither),
            OutputFormat::Avif => unreachable!(),
        }
    };

    let mut low = min_param;
    let mut high = max_param;
    let mut best: Option<(Vec<u8>, f64)> = None;

    while low <= high {
        let mid = (low + high) / 2;
        let bytes = encode_param(mid)?;
        let decoded = image::load_from_memory(&bytes)
            .map_err(|e| CodecError::Backend(format!("decode candidate for SSIMULACRA2 failed: {e}")))?;
        let score = crate::quality::perceptual_score(img, &decoded)?;
        if score >= target_score {
            best = Some((bytes, score));
            high = mid - 1;
        } else {
            low = mid + 1;
        }
    }

    if let Some((bytes, score)) = best {
        if opts.format == OutputFormat::Png {
            let lossless = encode_png_lossless(img)?;
            if lossless.len() < bytes.len() {
                return Ok((lossless, Some(100.0)));
            }
        }
        Ok((bytes, Some(score)))
    } else {
        let bytes = encode_param(max_param)?;
        let decoded = image::load_from_memory(&bytes)
            .map_err(|e| CodecError::Backend(format!("decode candidate for SSIMULACRA2 failed: {e}")))?;
        let score = crate::quality::perceptual_score(img, &decoded)?;
        if opts.format == OutputFormat::Png {
            let lossless = encode_png_lossless(img)?;
            if lossless.len() < bytes.len() {
                return Ok((lossless, Some(100.0)));
            }
        }
        Ok((bytes, Some(score)))
    }
}

/// Pack 8-bit palette indices into PNG MSB-first scanlines for bit depths 1, 2, 4, or 8.
fn pack_indexed_rows(width: u32, height: u32, indices: &[u8], bit_depth: u8) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if bit_depth == 8 {
        return indices.to_vec();
    }
    let ppb = (8 / bit_depth) as usize; // pixels per byte
    let row_bytes = w.div_ceil(ppb);
    let mask = (1u8 << bit_depth) - 1;
    let mut out = vec![0u8; row_bytes * h];
    for y in 0..h {
        let row_src = &indices[y * w..(y + 1) * w];
        let row_dst = &mut out[y * row_bytes..(y + 1) * row_bytes];
        for (x, &idx) in row_src.iter().enumerate() {
            let byte_i = x / ppb;
            let shift = 8 - bit_depth as usize * ((x % ppb) + 1);
            row_dst[byte_i] |= (idx & mask) << shift;
        }
    }
    out
}

fn minimal_bit_depth(color_count: usize) -> (png::BitDepth, u8) {
    if color_count <= 2 {
        (png::BitDepth::One, 1)
    } else if color_count <= 4 {
        (png::BitDepth::Two, 2)
    } else if color_count <= 16 {
        (png::BitDepth::Four, 4)
    } else {
        (png::BitDepth::Eight, 8)
    }
}

fn encode_png_indexed_raw(
    w: u32,
    h: u32,
    palette: &[u8],
    trns: Option<&[u8]>,
    indices: &[u8],
    color_count: usize,
    filter: png::Filter,
) -> Result<Vec<u8>> {
    let (depth_enum, depth_bits) = minimal_bit_depth(color_count);
    let packed = pack_indexed_rows(w, h, indices, depth_bits);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(depth_enum);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(filter);
        encoder.set_palette(palette.to_vec());
        if let Some(t) = trns {
            encoder.set_trns(t.to_vec());
        }
        let mut writer = encoder
            .write_header()
            .map_err(|e| CodecError::Backend(format!("Indexed PNG 头写入失败: {e}")))?;
        writer
            .write_image_data(&packed)
            .map_err(|e| CodecError::Backend(format!("Indexed PNG 编码失败: {e}")))?;
    }
    Ok(out)
}

fn encode_png_direct(
    w: u32,
    h: u32,
    color_type: png::ColorType,
    raw: &[u8],
    filter: png::Filter,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(color_type);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(filter);
        let mut writer = encoder
            .write_header()
            .map_err(|e| CodecError::Backend(format!("PNG 头写入失败: {e}")))?;
        writer
            .write_image_data(raw)
            .map_err(|e| CodecError::Backend(format!("PNG 编码失败: {e}")))?;
    }
    Ok(out)
}

pub(crate) fn encode_png_lossless(img: &DynamicImage) -> Result<Vec<u8>> {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let pixel_count = (w as usize).saturating_mul(h as usize);

    let mut has_alpha = false;
    let mut is_gray = true;
    let mut palette_map: HashMap<[u8; 4], u8> = HashMap::new();
    let mut exact_palette_rgba: Vec<[u8; 4]> = Vec::new();
    let mut exact_indices: Vec<u8> = Vec::new();
    let mut can_index = true;

    for px in rgba.pixels() {
        let p = px.0;
        if p[3] < 255 {
            has_alpha = true;
        }
        if p[0] != p[1] || p[1] != p[2] {
            is_gray = false;
        }
        if can_index {
            if let Some(&idx) = palette_map.get(&p) {
                exact_indices.push(idx);
            } else if exact_palette_rgba.len() < 256 {
                let idx = exact_palette_rgba.len() as u8;
                palette_map.insert(p, idx);
                exact_palette_rgba.push(p);
                exact_indices.push(idx);
            } else {
                can_index = false;
                exact_indices.clear();
            }
        }
    }

    let mut best: Option<Vec<u8>> = None;
    let mut consider = |cand: Vec<u8>| {
        if best.as_ref().is_none_or(|b| cand.len() < b.len()) {
            best = Some(cand);
        }
    };

    // Candidate 1: exact lossless indexed PNG (1/2/4/8-bit packed)
    if can_index && !exact_palette_rgba.is_empty() {
        let mut pal = Vec::with_capacity(exact_palette_rgba.len() * 3);
        let mut trns = Vec::with_capacity(exact_palette_rgba.len());
        let mut last_trans: Option<usize> = None;
        for (i, c) in exact_palette_rgba.iter().enumerate() {
            pal.extend_from_slice(&c[..3]);
            trns.push(c[3]);
            if c[3] < 255 {
                last_trans = Some(i);
            }
        }
        let trns_slice = last_trans.map(|last| {
            trns.truncate(last + 1);
            trns.as_slice()
        });
        for filter in [png::Filter::NoFilter, png::Filter::Adaptive] {
            consider(encode_png_indexed_raw(
                w,
                h,
                &pal,
                trns_slice,
                &exact_indices,
                exact_palette_rgba.len(),
                filter,
            )?);
        }
    }

    // Candidate 2: minimal direct color type across multiple filters
    let (color_type, raw_buf): (png::ColorType, Vec<u8>) = match (is_gray, has_alpha) {
        (true, false) => (
            png::ColorType::Grayscale,
            rgba.pixels().map(|p| p.0[0]).collect(),
        ),
        (true, true) => (
            png::ColorType::GrayscaleAlpha,
            rgba.pixels().flat_map(|p| [p.0[0], p.0[3]]).collect(),
        ),
        (false, false) => (
            png::ColorType::Rgb,
            rgba.pixels().flat_map(|p| [p.0[0], p.0[1], p.0[2]]).collect(),
        ),
        (false, true) => (png::ColorType::Rgba, rgba.as_raw().clone()),
    };

    let mut filters = vec![png::Filter::Adaptive, png::Filter::Paeth];
    if pixel_count <= 4_000_000 {
        filters.push(png::Filter::Sub);
    }
    for filter in filters {
        consider(encode_png_direct(w, h, color_type, &raw_buf, filter)?);
    }

    Ok(best.unwrap())
}

fn encode_png_indexed(
    img: &DynamicImage,
    quality: f32,
    max_colors: u16,
    dither: f32,
) -> Result<Vec<u8>> {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let pixel_count = (w as usize).saturating_mul(h as usize);
    let colors = max_colors.clamp(2, 256) as usize;
    if pixel_count < 4 || colors < 2 {
        return encode_png_lossless(img);
    }

    let samplefac = if quality >= 85.0 {
        1
    } else if quality >= 60.0 {
        5
    } else {
        10
    };
    let nq = color_quant::NeuQuant::new(samplefac, colors, rgba.as_raw());
    let cmap = nq.color_map_rgba();
    let actual_colors = cmap.len() / 4;

    let mut palette = Vec::with_capacity(actual_colors * 3);
    let mut trns = Vec::with_capacity(actual_colors);
    let mut last_transparent: Option<usize> = None;
    for (idx, chunk) in cmap.chunks_exact(4).enumerate() {
        palette.extend_from_slice(&chunk[..3]);
        trns.push(chunk[3]);
        if chunk[3] < 255 {
            last_transparent = Some(idx);
        }
    }
    let trns_slice = last_transparent.map(|last| {
        trns.truncate(last + 1);
        trns.as_slice()
    });

    let strength = dither.clamp(0.0, 1.0);
    let indices = if strength <= 0.001 {
        rgba.as_raw()
            .chunks_exact(4)
            .map(|px| nq.index_of(px) as u8)
            .collect::<Vec<_>>()
    } else {
        quantize_floyd_steinberg(w as usize, h as usize, rgba.as_raw(), &nq, &cmap, strength)
    };

    let no_filter = encode_png_indexed_raw(
        w,
        h,
        &palette,
        trns_slice,
        &indices,
        actual_colors,
        png::Filter::NoFilter,
    )?;
    let adaptive = encode_png_indexed_raw(
        w,
        h,
        &palette,
        trns_slice,
        &indices,
        actual_colors,
        png::Filter::Adaptive,
    )?;
    if adaptive.len() < no_filter.len() {
        Ok(adaptive)
    } else {
        Ok(no_filter)
    }
}

fn quantize_floyd_steinberg(
    w: usize,
    h: usize,
    rgba: &[u8],
    nq: &color_quant::NeuQuant,
    cmap: &[u8],
    strength: f32,
) -> Vec<u8> {
    let mut indices = vec![0u8; w * h];
    let mut cur_err = vec![[0.0f32; 4]; w + 2];
    let mut next_err = vec![[0.0f32; 4]; w + 2];

    for y in 0..h {
        next_err.fill([0.0f32; 4]);
        for x in 0..w {
            let off = (y * w + x) * 4;
            let orig = &rgba[off..off + 4];
            if orig[3] == 0 {
                // Keep fully transparent pixels crisp with zero error bleed.
                indices[y * w + x] = nq.index_of(orig) as u8;
                continue;
            }
            let e = cur_err[x + 1];
            let adj = [
                (orig[0] as f32 + e[0]).clamp(0.0, 255.0).round() as u8,
                (orig[1] as f32 + e[1]).clamp(0.0, 255.0).round() as u8,
                (orig[2] as f32 + e[2]).clamp(0.0, 255.0).round() as u8,
                (orig[3] as f32 + e[3]).clamp(0.0, 255.0).round() as u8,
            ];
            let idx = nq.index_of(&adj);
            indices[y * w + x] = idx as u8;

            let mapped = &cmap[idx * 4..idx * 4 + 4];
            let err = [
                (adj[0] as f32 - mapped[0] as f32) * strength,
                (adj[1] as f32 - mapped[1] as f32) * strength,
                (adj[2] as f32 - mapped[2] as f32) * strength,
                (adj[3] as f32 - mapped[3] as f32) * strength,
            ];
            for c in 0..4 {
                cur_err[x + 2][c] += err[c] * (7.0 / 16.0);
                next_err[x][c] += err[c] * (3.0 / 16.0);
                next_err[x + 1][c] += err[c] * (5.0 / 16.0);
                next_err[x + 2][c] += err[c] * (1.0 / 16.0);
            }
        }
        std::mem::swap(&mut cur_err, &mut next_err);
    }
    indices
}

fn encode_png_quantized(
    img: &DynamicImage,
    quality: f32,
    max_colors: u16,
    dither: f32,
) -> Result<Vec<u8>> {
    let indexed = encode_png_indexed(img, quality, max_colors, dither)?;
    let lossless = encode_png_lossless(img)?;
    if lossless.len() < indexed.len() {
        Ok(lossless)
    } else {
        Ok(indexed)
    }
}

fn encode_png_with_target(
    img: &DynamicImage,
    target_kb: u32,
    quality: f32,
    max_colors: u16,
    dither: f32,
) -> Result<Vec<u8>> {
    let target_bytes = target_kb as f64 * 1024.0;
    let hi_colors = max_colors.clamp(8, 256) as i32;
    let top = encode_png_quantized(img, quality, hi_colors as u16, dither)?;
    if top.len() as f64 <= target_bytes {
        return Ok(top);
    }

    let mut low = 8i32;
    let mut high = hi_colors;
    let mut best: Option<Vec<u8>> = None;
    while low <= high {
        let mid = (low + high) / 2;
        let data = encode_png_indexed(img, quality, mid as u16, dither)?;
        if data.len() as f64 <= target_bytes {
            best = Some(data);
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    match best {
        Some(data) => Ok(data),
        None => encode_png_indexed(img, quality, 8, dither),
    }
}

fn binary_search_quality<F>(min_q: i32, max_q: i32, target_kb: u32, mut encode: F) -> Result<Vec<u8>>
where
    F: FnMut(i32) -> Result<Vec<u8>>,
{
    let target_bytes = target_kb as f64 * 1024.0;
    let top = encode(max_q)?;
    if top.len() as f64 <= target_bytes {
        return Ok(top);
    }

    let mut low = min_q;
    let mut high = max_q;
    let mut best: Option<Vec<u8>> = None;
    while low <= high {
        let mid = (low + high) / 2;
        let data = encode(mid)?;
        if data.len() as f64 <= target_bytes {
            best = Some(data);
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }

    match best {
        Some(data) => Ok(data),
        None => encode(min_q),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sniff;
    use image::{Rgba, RgbaImage};

    pub(crate) fn helper_png(w: u32, h: u32) -> Vec<u8> {
        mock_photo_png(w, h)
    }

    fn mock_photo_png(w: u32, h: u32) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        let mut state = 0x1234_5678u64 | 1;
        for (x, y, px) in img.enumerate_pixels_mut() {
            let r = (x * 255 / w.max(1)) as u8;
            let g = (y * 255 / h.max(1)) as u8;
            let b = ((x + y) / 2 % 256) as u8;
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let jitter = ((state >> 56) % 24) as i16 - 12;
            let cj = |c: u8| (c as i16 + jitter).clamp(0, 255) as u8;
            *px = Rgba([cj(r), cj(g), cj(b), 255]);
        }
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    fn mock_alpha_png(w: u32, h: u32) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let a = if x < w / 4 {
                0
            } else if x < w / 2 {
                128
            } else {
                255
            };
            *px = Rgba([(x * 3 % 256) as u8, (y * 3 % 256) as u8, 200, a]);
        }
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    fn inject_png_icc_chunk(png_bytes: &[u8], icc_bytes: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(icc_bytes).unwrap();
        let compressed = z.finish().unwrap();

        let mut payload = Vec::new();
        payload.extend_from_slice(b"DisplayP3\0");
        payload.push(0); // deflate compression method
        payload.extend_from_slice(&compressed);

        let mut chunk = Vec::with_capacity(payload.len() + 12);
        chunk.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"iCCP");
        chunk.extend_from_slice(&payload);
        let crc = crc32fast::hash(&chunk[4..]);
        chunk.extend_from_slice(&crc.to_be_bytes());

        // Insert right after signature (8 bytes) + IHDR chunk (4 len + 4 type + 13 data + 4 crc = 25 bytes).
        let split = 8 + 25;
        let mut out = Vec::with_capacity(png_bytes.len() + chunk.len());
        out.extend_from_slice(&png_bytes[..split]);
        out.extend_from_slice(&chunk);
        out.extend_from_slice(&png_bytes[split..]);
        out
    }

    fn jpeg_with_exif_orientation_6_and_secret(w: u32, h: u32, secret: &[u8]) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
            Rgb([(x * 5 % 256) as u8, (y * 9 % 256) as u8, 128])
        }));
        let mut raw = Cursor::new(Vec::new());
        img.write_to(&mut raw, image::ImageFormat::Jpeg).unwrap();
        let raw = raw.into_inner();
        assert_eq!(&raw[..2], &[0xFF, 0xD8]);

        let mut app1_payload = Vec::new();
        app1_payload.extend_from_slice(b"Exif\0\0");
        app1_payload.extend_from_slice(b"II");
        app1_payload.extend_from_slice(&42u16.to_le_bytes());
        app1_payload.extend_from_slice(&8u32.to_le_bytes());
        app1_payload.extend_from_slice(&1u16.to_le_bytes());
        app1_payload.extend_from_slice(&0x0112u16.to_le_bytes());
        app1_payload.extend_from_slice(&3u16.to_le_bytes());
        app1_payload.extend_from_slice(&1u32.to_le_bytes());
        app1_payload.extend_from_slice(&6u16.to_le_bytes());
        app1_payload.extend_from_slice(&0u16.to_le_bytes());
        app1_payload.extend_from_slice(&0u32.to_le_bytes());
        app1_payload.extend_from_slice(secret);

        let seg_len = (app1_payload.len() + 2) as u16;
        let mut out = Vec::with_capacity(raw.len() + app1_payload.len() + 4);
        out.extend_from_slice(&raw[..2]);
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(&app1_payload);
        out.extend_from_slice(&raw[2..]);
        out
    }

    #[cfg(feature = "native")]
    #[test]
    fn png_to_webp_lossy_shrinks() {
        let png = mock_photo_png(512, 512);
        assert_eq!(sniff(&png), MediaKind::Png);

        let webp = transcode_to_webp(&png, TranscodeOptions::default()).unwrap();
        assert!(webp.len() > 12);
        assert_eq!(&webp[..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        assert!(webp.len() < png.len() / 2);
    }

    #[cfg(feature = "native")]
    #[test]
    fn webp_input_recompression_works() {
        let png = mock_photo_png(128, 128);
        let webp_src =
            transcode_to_webp(&png, TranscodeOptions { quality: 95.0, ..Default::default() })
                .unwrap();
        assert!(can_transcode(&webp_src));
        let smaller =
            transcode_to_webp(&webp_src, TranscodeOptions { quality: 50.0, ..Default::default() })
                .unwrap();
        assert_eq!(sniff(&smaller), MediaKind::Webp);
        assert!(smaller.len() < webp_src.len());
    }

    #[test]
    fn display_p3_icc_converts_to_srgb() {
        let base_png = {
            let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(16, 16, Rgb([230, 60, 40])));
            let mut buf = Cursor::new(Vec::new());
            img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
            buf.into_inner()
        };
        let p3_icc = ColorProfile::new_display_p3().encode().unwrap();
        let p3_png = inject_png_icc_chunk(&base_png, &p3_icc);

        let (converted_bytes, report) = transcode_image_with_report(
            &p3_png,
            TranscodeOptions {
                format: OutputFormat::Png,
                lossless: true,
                convert_icc_to_srgb: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(report.icc_converted, "expected Display P3 ICC to convert");

        let raw_bytes = transcode_image(
            &p3_png,
            TranscodeOptions {
                format: OutputFormat::Png,
                lossless: true,
                convert_icc_to_srgb: false,
                ..Default::default()
            },
        )
        .unwrap();

        let p_conv = image::load_from_memory(&converted_bytes).unwrap().to_rgb8();
        let p_raw = image::load_from_memory(&raw_bytes).unwrap().to_rgb8();
        assert_ne!(p_conv.get_pixel(0, 0).0, p_raw.get_pixel(0, 0).0);
    }

    #[test]
    fn decode_limits_reject_bomb() {
        let png = mock_photo_png(100, 100);
        let err = decode_oriented_image_with_options(
            &png,
            true,
            true,
            DecodeLimits {
                max_pixels: 5000,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(err, CodecError::OutputLimitExceeded { .. }));
    }

    #[test]
    fn bmp_and_tiff_inputs_transcode() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(48, 32, |x, y| {
            Rgb([(x * 5) as u8, (y * 7) as u8, 120])
        }));
        let mut bmp = Cursor::new(Vec::new());
        img.write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
        let bmp = bmp.into_inner();
        assert!(can_transcode(&bmp));
        let out_jpg = transcode_image(
            &bmp,
            TranscodeOptions { format: OutputFormat::Jpeg, ..Default::default() },
        )
        .unwrap();
        assert_eq!(sniff(&out_jpg), MediaKind::Jpeg);

        let mut tiff = Cursor::new(Vec::new());
        img.write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
        let tiff = tiff.into_inner();
        assert!(can_transcode(&tiff));
        let out_png = transcode_image(
            &tiff,
            TranscodeOptions { format: OutputFormat::Png, lossless: true, ..Default::default() },
        )
        .unwrap();
        assert_eq!(sniff(&out_png), MediaKind::Png);
    }

    #[test]
    fn exif_orientation_baked_and_privacy_metadata_stripped() {
        let secret = b"FAKE_GPS_39_9042_CAMERA_SECRET";
        let jpeg = jpeg_with_exif_orientation_6_and_secret(40, 20, secret);
        assert!(jpeg.windows(secret.len()).any(|w| w == secret));

        let fmts: Vec<OutputFormat> = if cfg!(feature = "native") {
            vec![OutputFormat::Webp, OutputFormat::Jpeg, OutputFormat::Png]
        } else {
            vec![OutputFormat::Jpeg, OutputFormat::Png]
        };
        for fmt in fmts {
            let out = transcode_image(
                &jpeg,
                TranscodeOptions { format: fmt, auto_orient: true, ..Default::default() },
            )
            .unwrap();
            let decoded = image::load_from_memory(&out).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (20, 40), "fmt={fmt:?} should rotate");
            assert!(!out.windows(secret.len()).any(|w| w == secret), "fmt={fmt:?} leaked metadata");
            assert!(!out.windows(6).any(|w| w == b"Exif\0\0"), "fmt={fmt:?} kept Exif header");
        }

        let unrotated = transcode_image(
            &jpeg,
            TranscodeOptions { format: OutputFormat::Jpeg, auto_orient: false, ..Default::default() },
        )
        .unwrap();
        let decoded = image::load_from_memory(&unrotated).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (40, 20));
    }

    #[test]
    fn avif_transcode_works() {
        let png = mock_photo_png(96, 64);
        let avif = transcode_image(
            &png,
            TranscodeOptions {
                format: OutputFormat::Avif,
                quality: 65.0,
                avif_speed: 8,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sniff(&avif), MediaKind::Avif);
        assert!(avif.len() < png.len(), "avif={} vs png={}", avif.len(), png.len());

        let err = transcode_image(
            &png,
            TranscodeOptions { format: OutputFormat::Avif, lossless: true, ..Default::default() },
        )
        .unwrap_err();
        assert!(matches!(err, CodecError::InvalidArg(_)));

        let err = transcode_image(
            &png,
            TranscodeOptions { format: OutputFormat::Avif, min_ssim: Some(80.0), ..Default::default() },
        )
        .unwrap_err();
        assert!(matches!(err, CodecError::InvalidArg(_)));
    }

    #[test]
    fn png_lossless_auto_reduces_palette_bit_depth() {
        let img = RgbaImage::from_fn(64, 64, |x, y| match ((x / 16) + (y / 16)) % 4 {
            0 => Rgba([255, 0, 0, 255]),
            1 => Rgba([0, 255, 0, 255]),
            2 => Rgba([0, 0, 255, 255]),
            _ => Rgba([255, 255, 0, 128]),
        });
        let mut raw = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut raw, image::ImageFormat::Png)
            .unwrap();
        let raw = raw.into_inner();

        let opt = transcode_image(
            &raw,
            TranscodeOptions { format: OutputFormat::Png, lossless: true, ..Default::default() },
        )
        .unwrap();
        assert!(opt.len() < raw.len(), "opt={} vs raw={}", opt.len(), raw.len());
        let decoded = image::load_from_memory(&opt).unwrap().to_rgba8();
        assert_eq!(decoded.as_raw(), img.as_raw());
    }

    #[test]
    fn png_quantization_dither_and_alpha() {
        let src = mock_photo_png(256, 256);
        let dithered = transcode_image(
            &src,
            TranscodeOptions {
                format: OutputFormat::Png,
                quality: 75.0,
                png_colors: 128,
                png_dither: 0.75,
                ..Default::default()
            },
        )
        .unwrap();
        let plain = transcode_image(
            &src,
            TranscodeOptions {
                format: OutputFormat::Png,
                quality: 75.0,
                png_colors: 128,
                png_dither: 0.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sniff(&dithered), MediaKind::Png);
        let d_img = image::load_from_memory(&dithered).unwrap();
        assert_eq!((d_img.width(), d_img.height()), (256, 256));
        let p_img = image::load_from_memory(&plain).unwrap();
        assert_eq!((p_img.width(), p_img.height()), (256, 256));

        let alpha_src = mock_alpha_png(96, 64);
        let alpha_out = transcode_image(
            &alpha_src,
            TranscodeOptions {
                format: OutputFormat::Png,
                quality: 80.0,
                png_colors: 64,
                png_dither: 0.5,
                ..Default::default()
            },
        )
        .unwrap();
        let decoded = image::load_from_memory(&alpha_out).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (96, 64));
        assert!(decoded.get_pixel(4, 10).0[3] < 20, "transparent region should stay transparent");
        assert!(decoded.get_pixel(80, 10).0[3] > 235, "opaque region should stay opaque");
    }

    #[test]
    fn min_ssim_auto_quality_works() {
        let png = mock_photo_png(128, 96);
        let (jpeg_low, r_low) = transcode_image_with_report(
            &png,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                min_ssim: Some(65.0),
                ..Default::default()
            },
        )
        .unwrap();
        let (jpeg_high, r_high) = transcode_image_with_report(
            &png,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                min_ssim: Some(85.0),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(r_low.ssimulacra2.unwrap() >= 64.5);
        assert!(r_high.ssimulacra2.unwrap() >= 84.5);
        assert!(jpeg_low.len() < jpeg_high.len(), "low={} vs high={}", jpeg_low.len(), jpeg_high.len());

        #[cfg(feature = "native")]
        {
            let (_, r_webp) = transcode_image_with_report(
                &png,
                TranscodeOptions {
                    format: OutputFormat::Webp,
                    min_ssim: Some(75.0),
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(r_webp.ssimulacra2.unwrap() >= 74.5);
        }

        let (_, r_png) = transcode_image_with_report(
            &png,
            TranscodeOptions {
                format: OutputFormat::Png,
                min_ssim: Some(70.0),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(r_png.ssimulacra2.is_some());
    }

    #[test]
    fn jpeg_flattens_alpha_to_white_and_hits_target() {
        let alpha_png = mock_alpha_png(128, 128);
        let jpg = transcode_image(
            &alpha_png,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                target_kb: Some(10),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sniff(&jpg), MediaKind::Jpeg);
        assert!(jpg.len() <= 10 * 1024);
        let decoded = image::load_from_memory(&jpg).unwrap().to_rgb8();
        let corner = decoded.get_pixel(2, 2).0;
        assert!(corner[0] > 240 && corner[1] > 240 && corner[2] > 240, "alpha -> white: {corner:?}");
    }

    #[test]
    fn lossless_webp_pixel_identical() {
        let png = mock_photo_png(96, 96);
        let webp = transcode_to_webp(
            &png,
            TranscodeOptions { quality: 100.0, lossless: true, ..Default::default() },
        )
        .unwrap();
        let src = image::load_from_memory(&png).unwrap().to_rgba8();
        let back = image::load_from_memory(&webp).unwrap().to_rgba8();
        assert_eq!(src.as_raw(), back.as_raw());
    }

    #[test]
    fn non_image_input_rejected() {
        let err = transcode_to_webp(b"not an image", TranscodeOptions::default()).unwrap_err();
        assert!(matches!(err, CodecError::UnsupportedTranscode { .. }));
        let mut mp4 = b"\x00\x00\x00\x20ftypisom\x00\x00\x02\x00isomiso2".to_vec();
        mp4.extend(std::iter::repeat_n(0u8, 64));
        let err = transcode_to_webp(&mp4, TranscodeOptions::default()).unwrap_err();
        assert!(matches!(err, CodecError::UnsupportedTranscode { from: MediaKind::Mp4, .. }));
    }

    #[test]
    fn max_side_downscales_and_never_upscales() {
        let big = mock_photo_png(2000, 1000);
        let jpg = transcode_image(
            &big,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                max_side: Some(500),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(image::load_from_memory(&jpg).unwrap().width(), 500);

        let small = mock_photo_png(100, 50);
        let jpg = transcode_image(
            &small,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                max_side: Some(500),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(image::load_from_memory(&jpg).unwrap().width(), 100);
    }

    #[test]
    fn target_kb_conflicts_with_lossless() {
        let png = mock_photo_png(64, 64);
        let err = transcode_to_webp(
            &png,
            TranscodeOptions { lossless: true, target_kb: Some(10), ..Default::default() },
        )
        .unwrap_err();
        assert!(matches!(err, CodecError::InvalidArg(_)));
    }

    #[test]
    fn progressive_and_baseline_jpeg_markers() {
        let png = mock_photo_png(96, 64);
        let prog = transcode_image(
            &png,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                quality: 80.0,
                jpeg_progressive: true,
                ..Default::default()
            },
        )
        .unwrap();
        let base = transcode_image(
            &png,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                quality: 80.0,
                jpeg_progressive: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(prog.windows(2).any(|w| w == [0xFF, 0xC2]), "expected SOF2 marker");
        assert!(base.windows(2).any(|w| w == [0xFF, 0xC0]), "expected SOF0 marker");
        let dp = image::load_from_memory(&prog).unwrap();
        let db = image::load_from_memory(&base).unwrap();
        assert_eq!((dp.width(), dp.height()), (96, 64));
        assert_eq!((db.width(), db.height()), (96, 64));
    }

    #[test]
    fn trim_option_crops_white_border_and_reports() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(80, 60, |x, y| {
            if (15..65).contains(&x) && (10..50).contains(&y) {
                Rgb([(x * 3) as u8, (y * 4) as u8, 120])
            } else {
                Rgb([255, 255, 255])
            }
        }));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let raw = buf.into_inner();

        let (out, report) = transcode_image_with_report(
            &raw,
            TranscodeOptions {
                format: OutputFormat::Png,
                lossless: true,
                trim: true,
                trim_fuzz: 4,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(report.trimmed);
        assert_eq!((report.out_width, report.out_height), (50, 40));
        let decoded = image::load_from_memory(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (50, 40));
    }
}
