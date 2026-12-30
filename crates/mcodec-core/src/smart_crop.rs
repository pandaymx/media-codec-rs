//! 帖子预览图与个人主页封面智能焦点检测与最佳裁切框计算 (`smart_crop`)。
//!
//! 核心目标:
//! - **人像主体优先聚焦**: 通过 RGB + YCbCr 肤色椭球模型与上三分之一人像先验识别画面中的人物区域,
//!   当存在显著人像时自动将焦点对准人物面部/上半身重心;
//! - **非人像场景居中显著主体聚焦**: 当画面为风景、骑行车、美食、宠物等无显著人像场景时,
//!   结合 Sobel 边缘梯度细节能量、HSV 饱和度与中心高斯权重, 自动聚焦于画面中间的核心主体,
//!   过滤掉顶部纯色天空或底部留白;
//! - **Compose `BiasAlignment` 与像素裁切框反解**: 根据原图尺寸、目标容器宽高比 (`1:1`、`3:4`~`4:3`) 与归一化焦点
//!   `(focus_x, focus_y) ∈ [0.0, 1.0]`, 精确计算不越界的 `SmartCropRect` 与 `bias_x, bias_y ∈ [-1.0, 1.0]`。

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};
use image::imageops::FilterType;

/// 智能焦点分析的最大采样边长 (64×64)。
pub const SMART_CROP_SAMPLE_MAX_SIDE: u32 = 64;

/// 判定包含显著人像簇的最低肤色加权覆盖率阈值。
pub const PORTRAIT_SKIN_RATIO_THRESHOLD: f32 = 0.035;

/// 智能视觉焦点检测结果。
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SmartFocalPoint {
    /// 归一化水平焦点坐标 (`0.0..=1.0`, `0.5` 为水平正中)。
    pub focus_x: f32,
    /// 归一化垂直焦点坐标 (`0.0..=1.0`, `0.5` 为垂直正中)。
    pub focus_y: f32,
    /// 是否检测到显著人像主体。
    pub is_portrait_subject: bool,
    /// 焦点置信度 (`0.0..=1.0`)。
    pub confidence: f32,
}

/// 针对指定目标宽高比计算出的最佳内切裁剪框与 Compose 对齐偏置。
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SmartCropRect {
    /// 裁剪框左上角 X 像素坐标。
    pub x: u32,
    /// 裁剪框左上角 Y 像素坐标。
    pub y: u32,
    /// 裁剪框像素宽度。
    pub width: u32,
    /// 裁剪框像素高度。
    pub height: u32,
    /// 对应 Jetpack Compose `BiasAlignment` 的 `horizontalBias` (`-1.0..=1.0`)。
    pub bias_x: f32,
    /// 对应 Jetpack Compose `BiasAlignment` 的 `verticalBias` (`-1.0..=1.0`)。
    pub bias_y: f32,
}

/// 从编码图片字节流 (PNG / JPEG / WebP / GIF / BMP / TIFF) 提取智能视觉焦点。
pub fn extract_focal_point(data: &[u8]) -> Result<SmartFocalPoint> {
    let kind = sniff(data);
    match kind {
        MediaKind::Jpeg
        | MediaKind::Png
        | MediaKind::Webp
        | MediaKind::Gif
        | MediaKind::Bmp
        | MediaKind::Tiff => {}
        _ => {
            return Err(CodecError::UnsupportedTranscode {
                from: kind,
                detail: "智能焦点提取仅支持 PNG/JPEG/WebP/GIF/BMP/TIFF 图片输入",
            })
        }
    }

    let img = crate::media::decode_oriented_image(data, true)?;
    let rgba = img.to_rgba8();
    Ok(extract_focal_point_from_image(&rgba))
}

/// Detect the smart focal point, crop to `target_aspect_ratio` (`width / height`), and encode
/// according to `opts` (supports `max_side`, `target_kb`, `min_ssim`, `png_dither`, ICC→sRGB).
pub fn smart_crop_image(
    data: &[u8],
    target_aspect_ratio: f32,
    opts: crate::media::TranscodeOptions,
) -> Result<(Vec<u8>, SmartFocalPoint, SmartCropRect)> {
    let kind = sniff(data);
    match kind {
        MediaKind::Jpeg
        | MediaKind::Png
        | MediaKind::Webp
        | MediaKind::Bmp
        | MediaKind::Tiff => {}
        _ => {
            return Err(CodecError::UnsupportedTranscode {
                from: kind,
                detail: "smart crop only supports PNG/JPEG/WebP/BMP/TIFF input",
            })
        }
    }
    if !target_aspect_ratio.is_finite() || target_aspect_ratio <= 0.0 {
        return Err(CodecError::InvalidArg("target_aspect_ratio must be finite and > 0"));
    }
    crate::media::validate_transcode_options(&opts)?;

    let (img, _) = crate::media::decode_oriented_image_with_options(
        data,
        opts.auto_orient,
        opts.convert_icc_to_srgb,
        crate::media::DecodeLimits::default(),
    )?;
    let rgba = img.to_rgba8();
    let focal = extract_focal_point_from_image(&rgba);
    let rect = calculate_smart_crop_rect(
        img.width(),
        img.height(),
        target_aspect_ratio,
        focal.focus_x,
        focal.focus_y,
    );
    let cropped = img.crop_imm(rect.x, rect.y, rect.width, rect.height);
    let (bytes, _) = crate::media::encode_prepared_image(cropped, opts)?;
    Ok((bytes, focal, rect))
}

/// 直接从 RGBA 像素缓冲区提取智能视觉焦点 (`rgba.len()` 必须等于 `width * height * 4`)。
pub fn extract_focal_point_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<SmartFocalPoint> {
    if width == 0 || height == 0 {
        return Err(CodecError::InvalidArg("图片宽高必须大于 0"));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or(CodecError::InvalidArg("图片尺寸溢出"))?;
    if rgba.len() != expected {
        return Err(CodecError::InvalidArg("RGBA 缓冲区长度与 width*height*4 不匹配"));
    }
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or(CodecError::InvalidArg("无法构造 RGBA 图像"))?;
    Ok(extract_focal_point_from_image(&img))
}

/// 根据原图宽高、目标容器宽高比 (`target_aspect_ratio = width / height`) 与归一化焦点 `(focus_x, focus_y)`,
/// 计算不越界的最佳内切裁剪框与 Compose `BiasAlignment(bias_x, bias_y)`。
pub fn calculate_smart_crop_rect(
    image_width: u32,
    image_height: u32,
    target_aspect_ratio: f32,
    focus_x: f32,
    focus_y: f32,
) -> SmartCropRect {
    let safe_w = image_width.max(1);
    let safe_h = image_height.max(1);
    let safe_aspect = if target_aspect_ratio > 0.0 {
        target_aspect_ratio
    } else {
        1.0
    };
    let fx = focus_x.clamp(0.0, 1.0);
    let fy = focus_y.clamp(0.0, 1.0);

    let img_aspect = safe_w as f32 / safe_h as f32;
    let (crop_w, crop_h, bias_x, bias_y) = if (img_aspect - safe_aspect).abs() <= 1e-4 {
        (safe_w, safe_h, 0.0, 0.0)
    } else if img_aspect < safe_aspect {
        // 竖图裁入较宽容器: 宽度铺满, 垂直方向裁剪
        let cw = safe_w;
        let ch = ((safe_w as f32 / safe_aspect).round() as u32).clamp(1, safe_h);
        let vis_h = img_aspect / safe_aspect;
        let overflow = (1.0 - vis_h).max(1e-4);
        let by = ((2.0 * fy - 1.0) / overflow).clamp(-1.0, 1.0);
        (cw, ch, 0.0, by)
    } else {
        // 横图裁入较窄容器: 高度铺满, 水平方向裁剪
        let ch = safe_h;
        let cw = ((safe_h as f32 * safe_aspect).round() as u32).clamp(1, safe_w);
        let vis_w = safe_aspect / img_aspect;
        let overflow = (1.0 - vis_w).max(1e-4);
        let bx = ((2.0 * fx - 1.0) / overflow).clamp(-1.0, 1.0);
        (cw, ch, bx, 0.0)
    };

    let ideal_x = (fx * safe_w as f32 - crop_w as f32 * 0.5).round() as i64;
    let ideal_y = (fy * safe_h as f32 - crop_h as f32 * 0.5).round() as i64;
    let max_x = (safe_w - crop_w) as i64;
    let max_y = (safe_h - crop_h) as i64;
    let x = ideal_x.clamp(0, max_x) as u32;
    let y = ideal_y.clamp(0, max_y) as u32;

    SmartCropRect {
        x,
        y,
        width: crop_w,
        height: crop_h,
        bias_x,
        bias_y,
    }
}

fn extract_focal_point_from_image(img: &image::RgbaImage) -> SmartFocalPoint {
    let (src_w, src_h) = img.dimensions();
    if src_w == 0 || src_h == 0 {
        return SmartFocalPoint {
            focus_x: 0.5,
            focus_y: 0.5,
            is_portrait_subject: false,
            confidence: 0.0,
        };
    }

    let max_side = src_w.max(src_h);
    let sample = if max_side > SMART_CROP_SAMPLE_MAX_SIDE {
        let scale = SMART_CROP_SAMPLE_MAX_SIDE as f32 / max_side as f32;
        let dst_w = ((src_w as f32 * scale).round() as u32).max(8);
        let dst_h = ((src_h as f32 * scale).round() as u32).max(8);
        image::imageops::resize(img, dst_w, dst_h, FilterType::Triangle)
    } else {
        img.clone()
    };

    let (w, h) = sample.dimensions();
    let total_px = (w * h) as usize;
    let mut luma = vec![0.0f32; total_px];
    let mut sat = vec![0.0f32; total_px];

    let mut total_skin_weight = 0.0f32;
    let mut skin_sum_x = 0.0f32;
    let mut skin_sum_y = 0.0f32;

    for y in 0..h {
        let norm_y = (y as f32 + 0.5) / h as f32;
        let portrait_prior = gaussian_prior(norm_y, 0.38, 0.32);
        for x in 0..w {
            let p = sample.get_pixel(x, y).0;
            let r = p[0];
            let g = p[1];
            let b = p[2];
            let a = p[3];
            let idx = (y * w + x) as usize;
            if a < 64 {
                continue;
            }
            let y_val = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
            luma[idx] = y_val;

            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            sat[idx] = if max_c == 0 {
                0.0
            } else {
                (max_c - min_c) as f32 / max_c as f32
            };

            let skin = evaluate_skin_tone(r, g, b, y_val) * portrait_prior;
            if skin > 0.25 {
                let norm_x = (x as f32 + 0.5) / w as f32;
                total_skin_weight += skin;
                skin_sum_x += norm_x * skin;
                skin_sum_y += norm_y * skin;
            }
        }
    }

    let skin_coverage = total_skin_weight / total_px as f32;
    if skin_coverage >= PORTRAIT_SKIN_RATIO_THRESHOLD && total_skin_weight > 1e-4 {
        let cx = (skin_sum_x / total_skin_weight).clamp(0.15, 0.85);
        // 略微向头顶方向偏移 4%, 避免特写半身照切到额头
        let cy = (skin_sum_y / total_skin_weight - 0.04).clamp(0.15, 0.85);
        return SmartFocalPoint {
            focus_x: cx,
            focus_y: cy,
            is_portrait_subject: true,
            confidence: (skin_coverage * 5.0).clamp(0.0, 1.0),
        };
    }

    if w < 3 || h < 3 {
        return SmartFocalPoint {
            focus_x: 0.5,
            focus_y: 0.5,
            is_portrait_subject: false,
            confidence: 0.0,
        };
    }

    let mut sal_sum = 0.0f32;
    let mut sal_sum_x = 0.0f32;
    let mut sal_sum_y = 0.0f32;
    let w_usize = w as usize;

    for y in 1..(h - 1) {
        let norm_y = (y as f32 + 0.5) / h as f32;
        let prior_y = gaussian_prior(norm_y, 0.50, 0.28);
        for x in 1..(w - 1) {
            let norm_x = (x as f32 + 0.5) / w as f32;
            let prior_x = gaussian_prior(norm_x, 0.50, 0.28);
            let center_prior = prior_x * prior_y;

            let i = (y * w + x) as usize;
            let gx = -luma[i - w_usize - 1] + luma[i - w_usize + 1]
                - 2.0 * luma[i - 1]
                + 2.0 * luma[i + 1]
                - luma[i + w_usize - 1]
                + luma[i + w_usize + 1];
            let gy = -luma[i - w_usize - 1]
                - 2.0 * luma[i - w_usize]
                - luma[i - w_usize + 1]
                + luma[i + w_usize - 1]
                + 2.0 * luma[i + w_usize]
                + luma[i + w_usize + 1];
            let edge = gx.hypot(gy).min(1.0);
            let weight = (edge * 0.72 + sat[i] * 0.28) * (0.35 + 0.65 * center_prior);
            if weight > 0.08 {
                sal_sum += weight;
                sal_sum_x += norm_x * weight;
                sal_sum_y += norm_y * weight;
            }
        }
    }

    if sal_sum <= 1e-3 {
        return SmartFocalPoint {
            focus_x: 0.5,
            focus_y: 0.5,
            is_portrait_subject: false,
            confidence: 0.0,
        };
    }

    let raw_x = sal_sum_x / sal_sum;
    let raw_y = sal_sum_y / sal_sum;
    let final_x = (0.5 + (raw_x - 0.5) * 0.75).clamp(0.20, 0.80);
    let final_y = (0.5 + (raw_y - 0.5) * 0.75).clamp(0.20, 0.80);

    SmartFocalPoint {
        focus_x: final_x,
        focus_y: final_y,
        is_portrait_subject: false,
        confidence: (sal_sum / total_px as f32).clamp(0.0, 1.0),
    }
}

fn evaluate_skin_tone(r: u8, g: u8, b: u8, luma: f32) -> f32 {
    if !(0.18..=0.92).contains(&luma) {
        return 0.0;
    }
    if r <= 85 || g <= 38 || b <= 20 || r <= g || r <= b || (r - g) < 12 {
        return 0.0;
    }
    let rf = r as f32;
    let gf = g as f32;
    let bf = b as f32;
    let cb = 128.0 - 0.168_736 * rf - 0.331_264 * gf + 0.5 * bf;
    let cr = 128.0 + 0.5 * rf - 0.418_688 * gf - 0.081_312 * bf;
    if !(77.0..=127.0).contains(&cb) || !(133.0..=173.0).contains(&cr) {
        return 0.0;
    }
    let norm_cb = (cb - 105.0) / 22.0;
    let norm_cr = (cr - 152.0) / 20.0;
    let dist_sq = norm_cb * norm_cb + norm_cr * norm_cr;
    if dist_sq >= 1.5 {
        0.0
    } else {
        (1.0 - dist_sq / 1.5).max(0.0)
    }
}

fn gaussian_prior(x: f32, center: f32, sigma: f32) -> f32 {
    let d = (x - center) / sigma;
    (-0.5 * d * d).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_skin_region_locks_onto_person() {
        let w = 32u32;
        let h = 32u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            rgba[i * 4] = 30;
            rgba[i * 4 + 1] = 55;
            rgba[i * 4 + 2] = 95;
            rgba[i * 4 + 3] = 255;
        }
        for y in 6..=14 {
            for x in 11..=20 {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = 225;
                rgba[idx + 1] = 172;
                rgba[idx + 2] = 142;
            }
        }
        let focal = extract_focal_point_rgba(w, h, &rgba).unwrap();
        assert!(focal.is_portrait_subject);
        assert!(focal.focus_y < 0.40);

        let crop = calculate_smart_crop_rect(1000, 2000, 1.0, 0.5, 0.35);
        assert_eq!(crop.width, 1000);
        assert_eq!(crop.height, 1000);
        assert_eq!(crop.y, 200);
        assert!((crop.bias_y - (-0.60)).abs() < 1e-4);
    }

    #[test]
    fn non_portrait_image_centers_on_middle_subject() {
        let w = 32u32;
        let h = 32u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            rgba[i * 4] = 210;
            rgba[i * 4 + 1] = 220;
            rgba[i * 4 + 2] = 230;
            rgba[i * 4 + 3] = 255;
        }
        for y in 13..=19 {
            for x in 13..=19 {
                let idx = ((y * w + x) * 4) as usize;
                let alt = ((x + y) & 1) == 0;
                rgba[idx] = if alt { 25 } else { 235 };
                rgba[idx + 1] = if alt { 185 } else { 40 };
                rgba[idx + 2] = if alt { 65 } else { 25 };
            }
        }
        let focal = extract_focal_point_rgba(w, h, &rgba).unwrap();
        assert!(!focal.is_portrait_subject);
        assert!((focal.focus_x - 0.5).abs() < 0.08);
        assert!((focal.focus_y - 0.5).abs() < 0.08);
    }

    #[test]
    fn smart_crop_image_exports_aspect_and_max_side() {
        let png = crate::media::tests::helper_png(160, 90);
        for fmt in [
            crate::media::OutputFormat::Jpeg,
            crate::media::OutputFormat::Png,
            #[cfg(feature = "native")]
            crate::media::OutputFormat::Webp,
        ] {
            let (out, focal, rect) = smart_crop_image(
                &png,
                1.0,
                crate::media::TranscodeOptions {
                    format: fmt,
                    max_side: Some(64),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(rect.width, rect.height);
            assert!((0.0..=1.0).contains(&focal.focus_x));
            let decoded = image::load_from_memory(&out).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (64, 64));
        }
    }
}
