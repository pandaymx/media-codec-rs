//! Responsive multi-variant image generator (`mcodec variants`).
//!
//! Decodes an image once, applies optional trim / ICC->sRGB / smart crop, computes shared metadata
//! (`palette`, `ThumbHash`, `dHash`/`pHash`, focal point), resizes via SIMD once per unique width
//! (never upscaling), encodes each requested format, and emits a ready-to-use `<picture>` snippet
//! plus JSON manifest.

use serde::Serialize;

use crate::error::{CodecError, Result};
use crate::media::{
    decode_oriented_image_with_options, encode_prepared_image, DecodeLimits, OutputFormat,
    TranscodeOptions,
};
use crate::palette::extract_palette_rgba;
use crate::phash::hash_image;
use crate::resize::resize_dynamic_image;
use crate::smart_crop::{calculate_smart_crop_rect, extract_focal_point_rgba};
use crate::thumbhash::encode_thumbhash_rgba;
use crate::trim::trim_dynamic_image;

/// Configuration for [`generate_variants`].
#[derive(Clone, Debug)]
pub struct VariantsOptions {
    pub widths: Vec<u32>,
    pub formats: Vec<OutputFormat>,
    pub quality: f32,
    pub avif_speed: u8,
    pub png_colors: u16,
    pub png_dither: f32,
    pub jpeg_progressive: bool,
    /// Optional SSIMULACRA2 threshold applied to `WebP`/`JPEG`/`PNG` (AVIF falls back to `quality`).
    pub min_ssim: Option<f32>,
    pub auto_orient: bool,
    pub convert_icc_to_srgb: bool,
    pub trim: bool,
    pub trim_fuzz: u8,
    /// Optional smart-crop aspect ratio (`width / height`) applied before responsive resizing.
    pub aspect_ratio: Option<f32>,
    /// Output filename prefix (e.g. `"hero"` -> `"hero-640w.webp"`).
    pub base_name: String,
}

impl Default for VariantsOptions {
    fn default() -> Self {
        #[cfg(feature = "native")]
        let formats = vec![OutputFormat::Avif, OutputFormat::Webp, OutputFormat::Jpeg];
        #[cfg(not(feature = "native"))]
        let formats = vec![OutputFormat::Avif, OutputFormat::Jpeg];
        Self {
            widths: vec![320, 640, 1280],
            formats,
            quality: 80.0,
            avif_speed: 6,
            png_colors: 256,
            png_dither: 0.75,
            jpeg_progressive: true,
            min_ssim: None,
            auto_orient: true,
            convert_icc_to_srgb: true,
            trim: false,
            trim_fuzz: 4,
            aspect_ratio: None,
            base_name: "image".to_string(),
        }
    }
}

/// Metadata for a single generated variant file.
#[derive(Clone, Debug, Serialize)]
pub struct VariantAssetMeta {
    pub filename: String,
    pub format: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

/// Generated variant asset bytes paired with its metadata.
#[derive(Clone, Debug)]
pub struct GeneratedVariant {
    pub meta: VariantAssetMeta,
    pub data: Vec<u8>,
}

/// JSON manifest describing a responsive image variant set.
#[derive(Clone, Debug, Serialize)]
pub struct VariantsManifest {
    pub orig_width: u32,
    pub orig_height: u32,
    pub bytes_in: usize,
    pub icc_converted: bool,
    pub trimmed: bool,
    pub dominant_hex: String,
    pub wash_top_hex: String,
    pub wash_mid_hex: String,
    pub contrast_hex: String,
    pub thumbhash_base64: String,
    pub dhash_hex: String,
    pub phash_hex: String,
    pub focal_x: f32,
    pub focal_y: f32,
    pub is_portrait_subject: bool,
    pub variants: Vec<VariantAssetMeta>,
    pub picture_html: String,
}

/// Full output of [`generate_variants`]: manifest + encoded byte payloads.
pub struct VariantsBundle {
    pub manifest: VariantsManifest,
    pub files: Vec<GeneratedVariant>,
}

fn format_meta(fmt: OutputFormat) -> (&'static str, &'static str, &'static str) {
    match fmt {
        OutputFormat::Avif => ("avif", "image/avif", "avif"),
        OutputFormat::Webp => ("webp", "image/webp", "webp"),
        OutputFormat::Jpeg => ("jpeg", "image/jpeg", "jpg"),
        OutputFormat::Png => ("png", "image/png", "png"),
    }
}

fn hex_rgb(argb: u32) -> String {
    format!("#{:06X}", argb & 0x00FF_FFFF)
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
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Generate responsive multi-width × multi-format image variants and an HTML `<picture>` manifest.
pub fn generate_variants(data: &[u8], opts: &VariantsOptions) -> Result<VariantsBundle> {
    if opts.widths.is_empty() || opts.widths.iter().any(|&w| w == 0) {
        return Err(CodecError::InvalidArg("widths must be non-empty and > 0"));
    }
    if opts.formats.is_empty() {
        return Err(CodecError::InvalidArg("formats must be non-empty"));
    }
    if let Some(ar) = opts.aspect_ratio {
        if !ar.is_finite() || ar <= 0.0 {
            return Err(CodecError::InvalidArg("aspect_ratio must be finite and > 0"));
        }
    }

    let (decoded, icc_converted) = decode_oriented_image_with_options(
        data,
        opts.auto_orient,
        opts.convert_icc_to_srgb,
        DecodeLimits::default(),
    )?;
    let (orig_width, orig_height) = (decoded.width(), decoded.height());

    let (after_trim, trimmed) = if opts.trim {
        let (t_img, rect) = trim_dynamic_image(&decoded, opts.trim_fuzz);
        (t_img, rect.trimmed)
    } else {
        (decoded, false)
    };

    let rgba_for_focal = after_trim.to_rgba8();
    let focal = extract_focal_point_rgba(
        after_trim.width(),
        after_trim.height(),
        rgba_for_focal.as_raw(),
    )?;

    let base_img = if let Some(aspect) = opts.aspect_ratio {
        let rect = calculate_smart_crop_rect(
            after_trim.width(),
            after_trim.height(),
            aspect,
            focal.focus_x,
            focal.focus_y,
        );
        after_trim.crop_imm(rect.x, rect.y, rect.width, rect.height)
    } else {
        after_trim
    };

    let base_w = base_img.width();
    let base_h = base_img.height();
    let base_rgba = base_img.to_rgba8();
    let pal = extract_palette_rgba(base_w, base_h, base_rgba.as_raw())?;
    let th = encode_thumbhash_rgba(base_w, base_h, base_rgba.as_raw())?;
    let ph = hash_image(&base_img);

    // Clamp widths to base_w (never upscale) and deduplicate while preserving ascending order.
    let mut widths: Vec<u32> = opts.widths.iter().map(|&w| w.min(base_w)).collect();
    widths.sort_unstable();
    widths.dedup();

    let mut formats = Vec::new();
    for &f in &opts.formats {
        if !formats.contains(&f) {
            formats.push(f);
        }
    }

    let safe_base = if opts.base_name.trim().is_empty() {
        "image"
    } else {
        opts.base_name.trim()
    };

    let mut files = Vec::with_capacity(widths.len() * formats.len());
    let mut metas = Vec::with_capacity(widths.len() * formats.len());

    for target_w in widths {
        let target_h = if target_w == base_w {
            base_h
        } else {
            ((base_h as f64 * target_w as f64 / base_w as f64).round() as u32).max(1)
        };
        let resized = if target_w == base_w {
            base_img.clone()
        } else {
            resize_dynamic_image(&base_img, target_w, target_h, true)?
        };

        for &fmt in &formats {
            let (fmt_name, mime, ext) = format_meta(fmt);
            let enc_opts = TranscodeOptions {
                format: fmt,
                quality: opts.quality,
                lossless: cfg!(not(feature = "native")) && fmt == OutputFormat::Webp,
                max_side: None,
                target_kb: None,
                auto_orient: false,
                convert_icc_to_srgb: false,
                avif_speed: opts.avif_speed,
                png_colors: opts.png_colors,
                png_dither: opts.png_dither,
                jpeg_progressive: opts.jpeg_progressive,
                trim: false,
                trim_fuzz: 0,
                // AVIF has no pure-Rust decoder, so fall back to explicit quality for AVIF.
                min_ssim: if fmt == OutputFormat::Avif {
                    None
                } else {
                    opts.min_ssim
                },
            };
            let (encoded, _) = encode_prepared_image(resized.clone(), enc_opts)?;
            let filename = format!("{safe_base}-{target_w}w.{ext}");
            let meta = VariantAssetMeta {
                filename,
                format: fmt_name.to_string(),
                mime: mime.to_string(),
                width: target_w,
                height: target_h,
                bytes: encoded.len(),
            };
            metas.push(meta.clone());
            files.push(GeneratedVariant { meta, data: encoded });
        }
    }

    let picture_html = build_picture_html(&metas, &formats);
    let manifest = VariantsManifest {
        orig_width,
        orig_height,
        bytes_in: data.len(),
        icc_converted,
        trimmed,
        dominant_hex: hex_rgb(pal.dominant_argb),
        wash_top_hex: hex_rgb(pal.wash_top_argb),
        wash_mid_hex: hex_rgb(pal.wash_mid_argb),
        contrast_hex: hex_rgb(pal.contrast_argb),
        thumbhash_base64: to_base64(&th),
        dhash_hex: ph.dhash_hex(),
        phash_hex: ph.phash_hex(),
        focal_x: focal.focus_x,
        focal_y: focal.focus_y,
        is_portrait_subject: focal.is_portrait_subject,
        variants: metas,
        picture_html,
    };

    Ok(VariantsBundle { manifest, files })
}

fn build_picture_html(metas: &[VariantAssetMeta], formats: &[OutputFormat]) -> String {
    let preferred = [
        OutputFormat::Avif,
        OutputFormat::Webp,
        OutputFormat::Jpeg,
        OutputFormat::Png,
    ];
    let ordered: Vec<OutputFormat> = preferred
        .into_iter()
        .filter(|f| formats.contains(f))
        .collect();
    let fallback_fmt = if ordered.contains(&OutputFormat::Jpeg) {
        OutputFormat::Jpeg
    } else if ordered.contains(&OutputFormat::Png) {
        OutputFormat::Png
    } else {
        *ordered.last().unwrap_or(&OutputFormat::Jpeg)
    };

    let mut lines = vec!["<picture>".to_string()];
    for fmt in &ordered {
        let (fmt_name, mime, _) = format_meta(*fmt);
        let group: Vec<&VariantAssetMeta> = metas.iter().filter(|m| m.format == fmt_name).collect();
        if group.is_empty() {
            continue;
        }
        let srcset = group
            .iter()
            .map(|m| format!("{} {}w", m.filename, m.width))
            .collect::<Vec<_>>()
            .join(", ");
        if *fmt != fallback_fmt {
            lines.push(format!("  <source type=\"{mime}\" srcset=\"{srcset}\">"));
        }
    }

    let (fb_name, _, _) = format_meta(fallback_fmt);
    let fb_group: Vec<&VariantAssetMeta> = metas.iter().filter(|m| m.format == fb_name).collect();
    if let Some(largest) = fb_group.last() {
        let srcset = fb_group
            .iter()
            .map(|m| format!("{} {}w", m.filename, m.width))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "  <img src=\"{}\" srcset=\"{srcset}\" width=\"{}\" height=\"{}\" loading=\"lazy\" decoding=\"async\" alt=\"\">",
            largest.filename, largest.width, largest.height
        ));
    }
    lines.push("</picture>".to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_deduped_widths_and_picture_manifest() {
        let png = crate::media::tests::helper_png(640, 360);
        let bundle = generate_variants(
            &png,
            &VariantsOptions {
                widths: vec![320, 640, 1280], // 1280 clamps to 640 and dedups -> [320, 640]
                formats: vec![
                    OutputFormat::Avif,
                    #[cfg(feature = "native")]
                    OutputFormat::Webp,
                    OutputFormat::Jpeg,
                ],
                avif_speed: 8,
                base_name: "hero".into(),
                ..Default::default()
            },
        )
        .unwrap();

        #[cfg(feature = "native")]
        assert_eq!(bundle.files.len(), 6);
        #[cfg(not(feature = "native"))]
        assert_eq!(bundle.files.len(), 4);

        let html = &bundle.manifest.picture_html;
        assert!(html.contains("<picture>"));
        assert!(html.contains("type=\"image/avif\""));
        #[cfg(feature = "native")]
        assert!(html.contains("type=\"image/webp\""));
        assert!(html.contains("srcset="));
        assert!(html.contains("hero-640w.jpg"));
        assert!(!bundle.manifest.thumbhash_base64.is_empty());
        assert_eq!(bundle.manifest.phash_hex.len(), 16);
        assert_eq!(bundle.manifest.dhash_hex.len(), 16);
    }
}
