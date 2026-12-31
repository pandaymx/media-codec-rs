//! Pure-Rust WebAssembly bindings for `media-codec-rs` (v1.2.0).

use std::io::Cursor;

use mcodec_core::{
    blur_image_with_format, calculate_smart_crop_rect, compress, decode_thumbhash_to_png,
    decompress, encode_thumbhash, extract_focal_point_rgba, extract_palette_rgba,
    hamming_distance, hash_image, inspect_metadata as core_inspect_metadata, inspect_metadata_json, perceptual_grade,
    perceptual_score_bytes, smart_crop_image as core_smart_crop, sniff,
    transcode_image as core_transcode, BlurMode, BlurOptions, Codec, ImageMetadata, OutputFormat,
    TranscodeOptions,
};
use serde::Serialize;
use wasm_bindgen::prelude::*;

fn js_err(msg: impl ToString) -> JsValue {
    JsValue::from_str(&msg.to_string())
}

fn parse_format(fmt: &str) -> Result<OutputFormat, JsValue> {
    match fmt.to_ascii_lowercase().as_str() {
        "webp" => Ok(OutputFormat::Webp),
        "avif" => Ok(OutputFormat::Avif),
        "jpeg" | "jpg" => Ok(OutputFormat::Jpeg),
        "png" => Ok(OutputFormat::Png),
        other => Err(js_err(format!("unsupported format: {other}"))),
    }
}

fn parse_codec(name: &str) -> Result<Codec, JsValue> {
    match name.to_ascii_lowercase().as_str() {
        "store" => Ok(Codec::Store),
        "deflate" | "zlib" => Ok(Codec::Deflate),
        "brotli" | "br" => Ok(Codec::Brotli),
        other => Err(js_err(format!(
            "unsupported WASM codec: {other} (use brotli, deflate, or store)"
        ))),
    }
}

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[allow(clippy::too_many_arguments)]
#[wasm_bindgen]
pub fn transcode_image(
    data: &[u8],
    format: &str,
    quality: f32,
    lossless: bool,
    max_side: u32,
    target_kb: u32,
    min_ssim: f32,
    png_colors: u16,
    png_dither: f32,
    avif_speed: u8,
    auto_orient: bool,
    convert_icc: bool,
    jpeg_progressive: bool,
    trim: bool,
    trim_fuzz: u8,
) -> Result<Vec<u8>, JsValue> {
    let fmt = parse_format(format)?;
    let opts = TranscodeOptions {
        format: fmt,
        quality,
        lossless,
        max_side: (max_side > 0).then_some(max_side),
        target_kb: (target_kb > 0).then_some(target_kb),
        auto_orient,
        convert_icc_to_srgb: convert_icc,
        avif_speed: if avif_speed == 0 { 6 } else { avif_speed },
        png_colors: if png_colors == 0 { 256 } else { png_colors },
        png_dither,
        min_ssim: (min_ssim > 0.0).then_some(min_ssim),
        jpeg_progressive,
        trim,
        trim_fuzz,
    };
    core_transcode(data, opts).map_err(js_err)
}

#[allow(clippy::too_many_arguments)]
#[wasm_bindgen]
pub fn smart_crop_image(
    data: &[u8],
    aspect_ratio: f32,
    format: &str,
    quality: f32,
    lossless: bool,
    max_side: u32,
    target_kb: u32,
    min_ssim: f32,
) -> Result<Vec<u8>, JsValue> {
    let fmt = parse_format(format)?;
    let opts = TranscodeOptions {
        format: fmt,
        quality,
        lossless,
        max_side: (max_side > 0).then_some(max_side),
        target_kb: (target_kb > 0).then_some(target_kb),
        min_ssim: (min_ssim > 0.0).then_some(min_ssim),
        ..TranscodeOptions::default()
    };
    core_smart_crop(data, aspect_ratio, opts)
        .map(|(bytes, _, _)| bytes)
        .map_err(js_err)
}

#[wasm_bindgen]
pub fn blur_image_png(data: &[u8], mode: u8, sigma_div: f32) -> Result<Vec<u8>, JsValue> {
    let blur_mode = match mode {
        0 => BlurMode::Gaussian,
        1 => BlurMode::Pixelate,
        2 => BlurMode::PixelateGaussian,
        _ => return Err(js_err("invalid blur mode (expected 0..2)")),
    };
    blur_image_with_format(
        data,
        BlurOptions {
            quality: 80.0,
            sigma_div: if sigma_div > 0.0 { sigma_div } else { 16.0 },
            sigma: None,
            mode: blur_mode,
        },
        OutputFormat::Png,
    )
    .map_err(js_err)
}

#[wasm_bindgen]
pub fn inspect_metadata(data: &[u8]) -> Result<String, JsValue> {
    inspect_metadata_json(data).map_err(js_err)
}

#[derive(Serialize)]
struct HashJson {
    dhash_hex: String,
    phash_hex: String,
}

#[wasm_bindgen]
pub fn perceptual_hash(data: &[u8]) -> Result<String, JsValue> {
    let h = mcodec_core::hash_image_bytes(data).map_err(js_err)?;
    serde_json::to_string(&HashJson {
        dhash_hex: h.dhash_hex(),
        phash_hex: h.phash_hex(),
    })
    .map_err(js_err)
}

#[wasm_bindgen]
pub fn hamming_distance_hex(a_hex: &str, b_hex: &str) -> Result<u32, JsValue> {
    let a = u64::from_str_radix(a_hex.trim(), 16).map_err(js_err)?;
    let b = u64::from_str_radix(b_hex.trim(), 16).map_err(js_err)?;
    Ok(hamming_distance(a, b))
}

#[derive(Serialize)]
struct PaletteJson {
    dominant: String,
    header_wash_hue: f32,
    wash_top: String,
    wash_mid: String,
    contrast: String,
    content_text: String,
}

#[derive(Serialize)]
struct FocalJson {
    focus_x: f32,
    focus_y: f32,
    is_portrait_subject: bool,
    confidence: f32,
}

#[derive(Serialize)]
struct CropRectJson {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    bias_x: f32,
    bias_y: f32,
}

#[derive(Serialize)]
struct InspectJson {
    width: u32,
    height: u32,
    kind: String,
    has_icc: bool,
    palette: PaletteJson,
    focal: FocalJson,
    crop_rect: CropRectJson,
    thumbhash_hex: String,
    thumbhash_base64: String,
    thumbhash_len: usize,
    dhash_hex: String,
    phash_hex: String,
    metadata: ImageMetadata,
}

#[wasm_bindgen]
pub fn inspect_image(data: &[u8], aspect_ratio: f32) -> Result<String, JsValue> {
    let kind = sniff(data);
    let metadata = core_inspect_metadata(data).map_err(js_err)?;
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(js_err)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);

    let mut decoder = reader.into_decoder().map_err(js_err)?;
    let (dw, dh) = image::ImageDecoder::dimensions(&decoder);
    if (dw as u64).saturating_mul(dh as u64) > 64_000_000 {
        return Err(js_err("image exceeds 64 MP safety limit"));
    }
    let has_icc = metadata.icc.present;
    let orientation = image::ImageDecoder::orientation(&mut decoder)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(js_err)?;
    img.apply_orientation(orientation);

    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let pal = extract_palette_rgba(w, h, rgba.as_raw()).map_err(js_err)?;
    let focal = extract_focal_point_rgba(w, h, rgba.as_raw()).map_err(js_err)?;
    let ph = hash_image(&img);
    let ratio = if aspect_ratio.is_finite() && aspect_ratio > 0.0 {
        aspect_ratio
    } else {
        1.0
    };
    let rect = calculate_smart_crop_rect(w, h, ratio, focal.focus_x, focal.focus_y);
    let hash = encode_thumbhash(data).map_err(js_err)?;

    let out = InspectJson {
        width: w,
        height: h,
        kind: format!("{kind:?}"),
        has_icc,
        palette: PaletteJson {
            dominant: hex_rgb(pal.dominant_argb),
            header_wash_hue: pal.header_wash_hue,
            wash_top: hex_rgb(pal.wash_top_argb),
            wash_mid: hex_rgb(pal.wash_mid_argb),
            contrast: hex_rgb(pal.contrast_argb),
            content_text: hex_rgb(pal.content_text_argb),
        },
        focal: FocalJson {
            focus_x: focal.focus_x,
            focus_y: focal.focus_y,
            is_portrait_subject: focal.is_portrait_subject,
            confidence: focal.confidence,
        },
        crop_rect: CropRectJson {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            bias_x: rect.bias_x,
            bias_y: rect.bias_y,
        },
        thumbhash_hex: to_hex(&hash),
        thumbhash_base64: to_base64(&hash),
        thumbhash_len: hash.len(),
        dhash_hex: ph.dhash_hex(),
        phash_hex: ph.phash_hex(),
        metadata,
    };
    serde_json::to_string(&out).map_err(js_err)
}

#[wasm_bindgen]
pub fn decode_thumbhash_png(hash: &[u8]) -> Result<Vec<u8>, JsValue> {
    decode_thumbhash_to_png(hash).map_err(js_err)
}

#[wasm_bindgen]
pub fn perceptual_score(ref_bytes: &[u8], cand_bytes: &[u8]) -> Result<f64, JsValue> {
    perceptual_score_bytes(ref_bytes, cand_bytes).map_err(js_err)
}

#[wasm_bindgen]
pub fn score_grade(score: f64) -> String {
    perceptual_grade(score).to_string()
}

#[wasm_bindgen]
pub fn compress_data(data: &[u8], codec: &str, level: u8) -> Result<Vec<u8>, JsValue> {
    let c = parse_codec(codec)?;
    compress(c, level, data, None).map_err(js_err)
}

#[wasm_bindgen]
pub fn decompress_data(data: &[u8]) -> Result<Vec<u8>, JsValue> {
    decompress(data, None).map_err(js_err)
}

fn hex_rgb(argb: u32) -> String {
    format!("#{:06X}", argb & 0x00FF_FFFF)
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn to_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
