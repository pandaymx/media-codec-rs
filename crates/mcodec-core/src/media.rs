//! Multi-format static image compression & transcoding (`WebP` / `AVIF` / `JPEG` / `PNG`).
//!
//! Features:
//! - Format sniffing by magic bytes (extension-independent), accepting `PNG` / `JPEG` / `WebP`.
//! - **EXIF orientation auto-correction** (`auto_orient`, default `true`) baked into pixels.
//! - **Privacy metadata stripping**: re-encoding drops EXIF/GPS/camera/text chunks automatically.
//! - **Proportional downscaling** (`max_side`, Lanczos3, never upscales).
//! - **Target file-size budget** (`target_kb`): binary search on quality (WebP/AVIF/JPEG) or
//!   palette size (lossy quantized PNG).
//! - **Pure-Rust AVIF** via `ravif` (no `nasm` or external C library needed).
//! - **Indexed PNG quantization** via NeuQuant (`pngquant`-style) with alpha (`tRNS`) preservation.

use std::io::Cursor;

use image::codecs::avif::AvifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, Rgb, RgbImage};

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// Target output format for static image compression.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum OutputFormat {
    /// WebP (VP8 lossy / VP8L lossless via libwebp).
    #[default]
    Webp = 0,
    /// AVIF (AV1 still image via pure-Rust ravif, lossy only).
    Avif = 1,
    /// JPEG (baseline RGB, alpha flattened onto white, EXIF stripped).
    Jpeg = 2,
    /// PNG (lossless High+Adaptive compression, or NeuQuant indexed quantization when lossy).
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
    /// Target file-size ceiling in KiB (binary-searched in lossy mode; conflicts with `lossless`).
    pub target_kb: Option<u32>,
    /// Bake EXIF orientation into pixels before encoding (default: `true`).
    pub auto_orient: bool,
    /// AVIF encoding speed `1..=10` (1=slowest/smallest, 10=fastest; default: 6).
    pub avif_speed: u8,
    /// Maximum palette size `2..=256` for lossy indexed PNG quantization (default: 256).
    pub png_colors: u16,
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
            avif_speed: 6,
            png_colors: 256,
        }
    }
}

/// Returns `true` if `data` is a supported static image input (`PNG`, `JPEG`, or `WebP`).
pub fn can_transcode(data: &[u8]) -> bool {
    matches!(sniff(data), MediaKind::Jpeg | MediaKind::Png | MediaKind::Webp)
}

/// Decode image bytes and optionally apply EXIF orientation so pixels are upright.
/// Re-encoding the returned `DynamicImage` automatically strips EXIF/GPS/text metadata.
pub(crate) fn decode_oriented_image(data: &[u8], auto_orient: bool) -> Result<DynamicImage> {
    let reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| CodecError::Backend(format!("识别图片格式失败: {e}")))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| CodecError::Backend(format!("创建图片解码器失败: {e}")))?;
    let orientation = if auto_orient {
        decoder.orientation().unwrap_or(Orientation::NoTransforms)
    } else {
        Orientation::NoTransforms
    };
    let mut img = DynamicImage::from_decoder(decoder)
        .map_err(|e| CodecError::Backend(format!("图片解码失败: {e}")))?;
    if auto_orient {
        img.apply_orientation(orientation);
    }
    Ok(img)
}

/// Compress / transcode a static image (`PNG` / `JPEG` / `WebP`) into the configured [`OutputFormat`].
pub fn transcode_image(data: &[u8], opts: TranscodeOptions) -> Result<Vec<u8>> {
    let kind = sniff(data);
    match kind {
        MediaKind::Jpeg | MediaKind::Png | MediaKind::Webp => {}
        MediaKind::Unknown => {
            return Err(CodecError::UnsupportedTranscode {
                from: kind,
                detail: "无法识别的图片格式 (仅支持 PNG/JPEG/WebP)",
            });
        }
        k => {
            return Err(CodecError::UnsupportedTranscode {
                from: k,
                detail: "该格式无需或无法走静图转码路径",
            });
        }
    }

    if !opts.quality.is_finite() {
        return Err(CodecError::InvalidArg("quality 必须为有限数"));
    }
    if opts.lossless && opts.target_kb.is_some() {
        return Err(CodecError::InvalidArg(
            "target_kb 与 lossless 互斥: 无损模式没有质量档位可调",
        ));
    }
    if opts.lossless && matches!(opts.format, OutputFormat::Avif | OutputFormat::Jpeg) {
        return Err(CodecError::InvalidArg(
            "当前 AVIF/JPEG 路径仅支持有损编码, 请关闭 --lossless 或改用 WebP/PNG",
        ));
    }

    let mut img = decode_oriented_image(data, opts.auto_orient)?;

    if let Some(max_side) = opts.max_side {
        if max_side == 0 {
            return Err(CodecError::InvalidArg("max_side 不能为 0"));
        }
        let (w, h) = (img.width(), img.height());
        if w.max(h) > max_side {
            img = img.resize(max_side, max_side, image::imageops::FilterType::Lanczos3);
        }
    }

    match opts.format {
        OutputFormat::Webp => match opts.target_kb {
            Some(kb) => encode_webp_with_target(&img, kb),
            None => encode_webp(&img, opts.quality, opts.lossless),
        },
        OutputFormat::Avif => match opts.target_kb {
            Some(kb) => encode_avif_with_target(&img, kb, opts.avif_speed),
            None => encode_avif(&img, opts.quality, opts.avif_speed),
        },
        OutputFormat::Jpeg => match opts.target_kb {
            Some(kb) => encode_jpeg_with_target(&img, kb),
            None => encode_jpeg(&img, opts.quality),
        },
        OutputFormat::Png => {
            if opts.lossless {
                encode_png_lossless(&img)
            } else {
                match opts.target_kb {
                    Some(kb) => encode_png_with_target(&img, kb, opts.quality, opts.png_colors),
                    None => encode_png_quantized(&img, opts.quality, opts.png_colors),
                }
            }
        }
    }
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

fn encode_webp(img: &DynamicImage, quality: f32, lossless: bool) -> Result<Vec<u8>> {
    let encoder = webp::Encoder::from_image(img)
        .map_err(|e| CodecError::Backend(format!("创建 WebP 编码器失败: {e}")))?;
    let mem = if lossless {
        encoder.encode_lossless()
    } else {
        encoder.encode(quality.clamp(0.0, 100.0))
    };
    Ok(mem.to_vec())
}

fn encode_webp_with_target(img: &DynamicImage, target_kb: u32) -> Result<Vec<u8>> {
    binary_search_quality(5, 95, target_kb, |q| encode_webp(img, q as f32, false))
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
    binary_search_quality(15, 95, target_kb, |q| encode_avif(img, q as f32, probe_speed))
}

fn flatten_to_rgb_white(img: &DynamicImage) -> RgbImage {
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

fn encode_jpeg(img: &DynamicImage, quality: f32) -> Result<Vec<u8>> {
    let rgb = flatten_to_rgb_white(img);
    let q = quality.clamp(1.0, 100.0).round() as u8;
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, q);
    encoder
        .encode(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
        .map_err(|e| CodecError::Backend(format!("JPEG 编码失败: {e}")))?;
    Ok(out)
}

fn encode_jpeg_with_target(img: &DynamicImage, target_kb: u32) -> Result<Vec<u8>> {
    binary_search_quality(5, 95, target_kb, |q| encode_jpeg(img, q as f32))
}

fn encode_png_lossless(img: &DynamicImage) -> Result<Vec<u8>> {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let has_transparency = rgba.pixels().any(|p| p.0[3] < 255);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::Adaptive);
        if has_transparency {
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder
                .write_header()
                .map_err(|e| CodecError::Backend(format!("PNG 头写入失败: {e}")))?;
            writer
                .write_image_data(rgba.as_raw())
                .map_err(|e| CodecError::Backend(format!("PNG 编码失败: {e}")))?;
        } else {
            let rgb = img.to_rgb8();
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder
                .write_header()
                .map_err(|e| CodecError::Backend(format!("PNG 头写入失败: {e}")))?;
            writer
                .write_image_data(rgb.as_raw())
                .map_err(|e| CodecError::Backend(format!("PNG 编码失败: {e}")))?;
        }
    }
    Ok(out)
}

fn encode_png_indexed(img: &DynamicImage, quality: f32, max_colors: u16) -> Result<Vec<u8>> {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let pixel_count = (w as usize).saturating_mul(h as usize);
    let colors = max_colors.clamp(2, 256) as usize;
    if pixel_count < 4 || colors < 2 {
        return encode_png_lossless(img);
    }

    // NeuQuant samplefac: 1 = highest quality (slower), 10 = faster.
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

    let mut indices = Vec::with_capacity(pixel_count);
    for px in rgba.as_raw().chunks_exact(4) {
        indices.push(nq.index_of(px) as u8);
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::Adaptive);
        encoder.set_palette(palette);
        if let Some(last_idx) = last_transparent {
            trns.truncate(last_idx + 1);
            encoder.set_trns(trns);
        }
        let mut writer = encoder
            .write_header()
            .map_err(|e| CodecError::Backend(format!("Indexed PNG 头写入失败: {e}")))?;
        writer
            .write_image_data(&indices)
            .map_err(|e| CodecError::Backend(format!("Indexed PNG 编码失败: {e}")))?;
    }
    Ok(out)
}

fn encode_png_quantized(img: &DynamicImage, quality: f32, max_colors: u16) -> Result<Vec<u8>> {
    let indexed = encode_png_indexed(img, quality, max_colors)?;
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
) -> Result<Vec<u8>> {
    let target_bytes = target_kb as f64 * 1024.0;
    let hi_colors = max_colors.clamp(8, 256) as i32;
    let top = encode_png_quantized(img, quality, hi_colors as u16)?;
    if top.len() as f64 <= target_bytes {
        return Ok(top);
    }

    let mut low = 8i32;
    let mut high = hi_colors;
    let mut best: Option<Vec<u8>> = None;
    while low <= high {
        let mid = (low + high) / 2;
        let data = encode_png_indexed(img, quality, mid as u16)?;
        if data.len() as f64 <= target_bytes {
            best = Some(data);
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    match best {
        Some(data) => Ok(data),
        None => encode_png_indexed(img, quality, 8),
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
            let a = if x < w / 4 { 0 } else if x < w / 2 { 128 } else { 255 };
            *px = Rgba([(x * 3 % 256) as u8, (y * 3 % 256) as u8, 200, a]);
        }
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    fn jpeg_with_exif_orientation_6_and_secret(w: u32, h: u32, secret: &[u8]) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
            Rgb([(x * 5 % 256) as u8, (y * 9 % 256) as u8, 128])
        }));
        let mut raw = Cursor::new(Vec::new());
        img.write_to(&mut raw, image::ImageFormat::Jpeg).unwrap();
        let raw = raw.into_inner();
        assert_eq!(&raw[..2], &[0xFF, 0xD8]);

        // Minimal little-endian TIFF EXIF with tag 0x0112 (Orientation) = 6 (Rotate90 CW)
        let mut app1_payload = Vec::new();
        app1_payload.extend_from_slice(b"Exif\0\0");
        app1_payload.extend_from_slice(b"II"); // little-endian
        app1_payload.extend_from_slice(&42u16.to_le_bytes()); // TIFF magic
        app1_payload.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset
        app1_payload.extend_from_slice(&1u16.to_le_bytes()); // 1 entry
        app1_payload.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation tag
        app1_payload.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        app1_payload.extend_from_slice(&1u32.to_le_bytes()); // count = 1
        app1_payload.extend_from_slice(&6u16.to_le_bytes()); // value = 6 (Rotate 90 CW)
        app1_payload.extend_from_slice(&0u16.to_le_bytes()); // padding
        app1_payload.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0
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

    #[test]
    fn webp_input_recompression_works() {
        let png = mock_photo_png(128, 128);
        let webp_src = transcode_to_webp(&png, TranscodeOptions { quality: 95.0, ..Default::default() }).unwrap();
        assert!(can_transcode(&webp_src));
        let smaller = transcode_to_webp(&webp_src, TranscodeOptions { quality: 50.0, ..Default::default() }).unwrap();
        assert_eq!(sniff(&smaller), MediaKind::Webp);
        assert!(smaller.len() < webp_src.len());
    }

    #[test]
    fn exif_orientation_baked_and_privacy_metadata_stripped() {
        let secret = b"FAKE_GPS_39_9042_CAMERA_SECRET";
        let jpeg = jpeg_with_exif_orientation_6_and_secret(40, 20, secret);
        assert!(jpeg.windows(secret.len()).any(|w| w == secret));

        for fmt in [OutputFormat::Webp, OutputFormat::Jpeg, OutputFormat::Png] {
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
    }

    #[test]
    fn png_quantization_preserves_alpha_and_shrinks() {
        let src = mock_photo_png(256, 256);
        let quantized = transcode_image(
            &src,
            TranscodeOptions {
                format: OutputFormat::Png,
                quality: 75.0,
                png_colors: 128,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sniff(&quantized), MediaKind::Png);
        assert!(
            quantized.len() * 10 < src.len() * 6,
            "quantized PNG should shrink >=40%: {} vs {}",
            quantized.len(),
            src.len()
        );

        let alpha_src = mock_alpha_png(96, 64);
        let alpha_out = transcode_image(
            &alpha_src,
            TranscodeOptions {
                format: OutputFormat::Png,
                quality: 80.0,
                png_colors: 64,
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
    fn png_lossless_strips_text_and_validates() {
        let src = mock_photo_png(64, 64);
        let out = transcode_image(
            &src,
            TranscodeOptions { format: OutputFormat::Png, lossless: true, ..Default::default() },
        )
        .unwrap();
        assert_eq!(sniff(&out), MediaKind::Png);
        let a = image::load_from_memory(&src).unwrap().to_rgba8();
        let b = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(a.as_raw(), b.as_raw());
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
        let webp = transcode_to_webp(
            &big,
            TranscodeOptions { max_side: Some(500), ..Default::default() },
        )
        .unwrap();
        assert_eq!(image::load_from_memory(&webp).unwrap().width(), 500);

        let small = mock_photo_png(100, 50);
        let webp = transcode_to_webp(
            &small,
            TranscodeOptions { max_side: Some(500), ..Default::default() },
        )
        .unwrap();
        assert_eq!(image::load_from_memory(&webp).unwrap().width(), 100);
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
}
