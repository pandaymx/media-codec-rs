//! 图片主色调提取、个人主页折叠渐变洗染色与动态高对比度色彩计算。
//!
//! 严格 `DynamicColorUtils.kt` 与 `autoContentColor.kt`:
//! - **主色提取 (`extract_palette`)**:
//!   - 整图最长边等比降采样至 32×32 提取 `dominant_argb` (分区卡片装饰色条/动态主题色);
//!   - 居中正方形裁切并缩至 32×32 提取 `header_wash_hue` (个人主页顶部折叠背景色相);
//!   - 过滤掉 `alpha <= 128` 及 `HSV saturation < 0.08` 的透明/近灰/近白像素;
//!   - 在 Oklab + HSV 感知空间完成颜色量化、色相邻域激励与主色评分;
//!   - 无合格彩色像素时主色回退 `0xFF84714A` (`DEFAULT_STRIP_COLOR_ARGB`),
//!     顶部/中段洗染渐变色回退默认浅蓝 `0xFFC6D8EA` / `0xFFF2F7FC`。
//! - **动态对比色 (`color_to_contrast`)**:
//!   - 按背景 WCAG 相对亮度自适应明度与饱和度, 并主动避开 `10°~48°` 低明度暗褐色区间。
//! - **自适应内容文字色 (`auto_content_color`)**:
//!   - `luminance > 0.5` 返回纯黑 `0xFF000000`, 否则返回纯白 `0xFFFFFFFF`。

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// 默认分区卡片装饰条颜色 (`DefaultProfileStripColor = 0xFF84714A`)。
pub const DEFAULT_STRIP_COLOR_ARGB: u32 = 0xFF84_714A;

/// 默认个人主页折叠背景顶部浅色 (`0xFFC6D8EA`)。
pub const DEFAULT_WASH_TOP_ARGB: u32 = 0xFFC6_D8EA;

/// 默认个人主页折叠背景中段浅色 (`0xFFF2F7FC`)。
pub const DEFAULT_WASH_MID_ARGB: u32 = 0xFFF2_F7FC;

/// 个人主页折叠背景顶部渐变固定饱和度与明度。
pub const WASH_TOP_SATURATION: f32 = 0.15;
pub const WASH_TOP_VALUE: f32 = 0.92;

/// 个人主页折叠背景中段渐变固定饱和度与明度。
pub const WASH_MID_SATURATION: f32 = 0.04;
pub const WASH_MID_VALUE: f32 = 0.99;

/// 参与主色评分的最低 HSV 饱和度阈值 (过滤近白/近灰像素)。
pub const SOURCE_COLOR_MIN_SATURATION: f32 = 0.08;

/// 取色降采样目标边长 (32×32)。
pub const SOURCE_COLOR_SAMPLE_SIZE: u32 = 32;

/// 最大量化聚类数。
const MAX_QUANTIZED_COLORS: usize = 64;

/// 图片调色板与衍生色彩分析结果。
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ImagePalette {
    /// 最佳主色 ARGB (`0xFFRRGGBB`); 无合格彩色像素时回退 `0xFF84714A`。
    pub dominant_argb: u32,
    /// 个人主页折叠背景色相 (`0.0..360.0`); 无合格主色时为 `-1.0`。
    pub header_wash_hue: f32,
    /// 个人主页顶部浅色渐变 ARGB (保留色相, `S=0.15, V=0.92`; 无主色回退 `0xFFC6D8EA`)。
    pub wash_top_argb: u32,
    /// 个人主页中段浅色渐变 ARGB (保留色相, `S=0.04, V=0.99`; 无主色回退 `0xFFF2F7FC`)。
    pub wash_mid_argb: u32,
    /// 基于主色计算的动态高对比色 ARGB (含 `10°~48°` 暗褐色区间修正)。
    pub contrast_argb: u32,
    /// 基于主色 WCAG 相对亮度的自适应文字颜色 ARGB (`0xFF000000` 或 `0xFFFFFFFF`)。
    pub content_text_argb: u32,
}

/// 从编码图片字节流 (PNG / JPEG / WebP / GIF / BMP / TIFF) 提取完整调色板。
pub fn extract_palette(data: &[u8]) -> Result<ImagePalette> {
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
                detail: "调色板提取仅支持 PNG/JPEG/WebP/GIF/BMP/TIFF 图片输入",
            })
        }
    }

    let img = crate::media::decode_oriented_image(data, true)?;
    let rgba = img.to_rgba8();
    Ok(extract_palette_from_image(&rgba))
}

/// 直接从 RGBA 像素缓冲提取完整调色板 (`rgba.len()` 必须等于 `width * height * 4`)。
pub fn extract_palette_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<ImagePalette> {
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
    Ok(extract_palette_from_image(&img))
}

fn extract_palette_from_image(img: &image::RgbaImage) -> ImagePalette {
    let full_sample = to_full_frame_sample(img, SOURCE_COLOR_SAMPLE_SIZE);
    let dominant_opt = extract_material_source_argb(&full_sample);
    let dominant_argb = dominant_opt.unwrap_or(DEFAULT_STRIP_COLOR_ARGB);

    let wash_sample = to_header_wash_sample(img, SOURCE_COLOR_SAMPLE_SIZE);
    let wash_source_opt = extract_material_source_argb(&wash_sample);
    let (header_wash_hue, wash_top_argb, wash_mid_argb) = match wash_source_opt {
        Some(source_argb) => {
            let (hue, _, _) = argb_to_hsv(source_argb);
            let top = hsv_to_argb(hue, WASH_TOP_SATURATION, WASH_TOP_VALUE);
            let mid = hsv_to_argb(hue, WASH_MID_SATURATION, WASH_MID_VALUE);
            (hue, top, mid)
        }
        None => (-1.0, DEFAULT_WASH_TOP_ARGB, DEFAULT_WASH_MID_ARGB),
    };

    let contrast_argb = color_to_contrast(dominant_argb, 35.0, 1.0);
    let content_text_argb = auto_content_color(dominant_argb);

    ImagePalette {
        dominant_argb,
        header_wash_hue,
        wash_top_argb,
        wash_mid_argb,
        contrast_argb,
        content_text_argb,
    }
}

/// 整图按最长边等比缩放到 `sample_size` (只缩不放大, 对齐 `Bitmap.toFullFrameSample`)。
fn to_full_frame_sample(img: &image::RgbaImage, sample_size: u32) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    let long_side = w.max(h);
    if long_side <= sample_size {
        return img.clone();
    }
    let target_w = (w * sample_size / long_side).max(1);
    let target_h = (h * sample_size / long_side).max(1);
    image::imageops::resize(img, target_w, target_h, image::imageops::FilterType::Nearest)
}

/// 居中裁剪正方形区域并缩放到 `sample_size × sample_size` (对齐 `Bitmap.toHeaderWashSample`)。
fn to_header_wash_sample(img: &image::RgbaImage, sample_size: u32) -> image::RgbaImage {
    let (w, h) = (img.width(), img.height());
    if w == sample_size && h == sample_size {
        return img.clone();
    }
    let side = w.min(h);
    let left = (w - side) / 2;
    let top = (h - side) / 2;
    let cropped = image::imageops::crop_imm(img, left, top, side, side).to_image();
    if side == sample_size {
        cropped
    } else {
        image::imageops::resize(
            &cropped,
            sample_size,
            sample_size,
            image::imageops::FilterType::Nearest,
        )
    }
}

#[derive(Clone, Debug)]
struct ColorCluster {
    count: u32,
    sum_r: u64,
    sum_g: u64,
    sum_b: u64,
    ok_l: f32,
    ok_a: f32,
    ok_b: f32,
}

impl ColorCluster {
    fn mean_rgb(&self) -> (u8, u8, u8) {
        let c = self.count.max(1) as u64;
        (
            ((self.sum_r + c / 2) / c).min(255) as u8,
            ((self.sum_g + c / 2) / c).min(255) as u8,
            ((self.sum_b + c / 2) / c).min(255) as u8,
        )
    }

    fn mean_argb(&self) -> u32 {
        let (r, g, b) = self.mean_rgb();
        0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    }

    fn chroma(&self) -> f32 {
        (self.ok_a * self.ok_a + self.ok_b * self.ok_b).sqrt()
    }
}

/// 从采样图中提取最佳主色 ARGB; 无合格彩色像素时返回 `None`。
fn extract_material_source_argb(sample: &image::RgbaImage) -> Option<u32> {
    // 1. 过滤透明像素 (alpha <= 128) 与近灰/近白像素 (HSV saturation < 0.08),
    //    并在 Oklab 感知网格 (10 × 12 × 12) 内做第一阶段快速体素聚合。
    const L_BINS: usize = 10;
    const AB_BINS: usize = 12;
    const TOTAL_BINS: usize = L_BINS * AB_BINS * AB_BINS;

    let mut bins: Vec<Option<ColorCluster>> = vec![None; TOTAL_BINS];
    let mut chromatic_total = 0u32;

    for px in sample.pixels() {
        let [r, g, b, a] = px.0;
        if a <= 128 {
            continue;
        }
        let argb = 0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        let (_, sat, _) = argb_to_hsv(argb);
        if sat < SOURCE_COLOR_MIN_SATURATION {
            continue;
        }
        chromatic_total += 1;

        let (ok_l, ok_a, ok_b) = srgb_to_oklab(r, g, b);
        let li = ((ok_l.clamp(0.0, 1.0) * (L_BINS as f32 - 1e-4)) as usize).min(L_BINS - 1);
        let ai = (((ok_a + 0.4) / 0.8 * (AB_BINS as f32 - 1e-4))
            .clamp(0.0, (AB_BINS - 1) as f32) as usize)
            .min(AB_BINS - 1);
        let bi = (((ok_b + 0.4) / 0.8 * (AB_BINS as f32 - 1e-4))
            .clamp(0.0, (AB_BINS - 1) as f32) as usize)
            .min(AB_BINS - 1);
        let idx = (li * AB_BINS + ai) * AB_BINS + bi;

        match &mut bins[idx] {
            Some(c) => {
                c.count += 1;
                c.sum_r += r as u64;
                c.sum_g += g as u64;
                c.sum_b += b as u64;
            }
            None => {
                bins[idx] = Some(ColorCluster {
                    count: 1,
                    sum_r: r as u64,
                    sum_g: g as u64,
                    sum_b: b as u64,
                    ok_l,
                    ok_a,
                    ok_b,
                });
            }
        }
    }

    if chromatic_total == 0 {
        return None;
    }

    let mut raw_clusters: Vec<ColorCluster> = bins.into_iter().flatten().collect();
    for c in &mut raw_clusters {
        let (r, g, b) = c.mean_rgb();
        let (ok_l, ok_a, ok_b) = srgb_to_oklab(r, g, b);
        c.ok_l = ok_l;
        c.ok_a = ok_a;
        c.ok_b = ok_b;
    }
    // 按像素数量降序排列, 将感知距离接近的簇凝聚到最多 64 个代表色。
    raw_clusters.sort_by_key(|a| std::cmp::Reverse(a.count));

    let mut clusters: Vec<ColorCluster> = Vec::with_capacity(MAX_QUANTIZED_COLORS);
    const MERGE_DIST_SQ: f32 = 0.045 * 0.045;
    for cand in raw_clusters {
        let mut merged = false;
        for existing in &mut clusters {
            let dl = cand.ok_l - existing.ok_l;
            let da = cand.ok_a - existing.ok_a;
            let db = cand.ok_b - existing.ok_b;
            if dl * dl + da * da + db * db <= MERGE_DIST_SQ {
                existing.count += cand.count;
                existing.sum_r += cand.sum_r;
                existing.sum_g += cand.sum_g;
                existing.sum_b += cand.sum_b;
                let (r, g, b) = existing.mean_rgb();
                let (ok_l, ok_a, ok_b) = srgb_to_oklab(r, g, b);
                existing.ok_l = ok_l;
                existing.ok_a = ok_a;
                existing.ok_b = ok_b;
                merged = true;
                break;
            }
        }
        if !merged {
            if clusters.len() < MAX_QUANTIZED_COLORS {
                clusters.push(cand);
            } else if let Some(last) = clusters.last_mut() {
                last.count += cand.count;
                last.sum_r += cand.sum_r;
                last.sum_g += cand.sum_g;
                last.sum_b += cand.sum_b;
            }
        }
    }

    if clusters.is_empty() {
        return None;
    }

    // 2. 构建 360° 色相占比直方图与 ±15° 邻域激励占比 (对齐 Material Score 思想)。
    let mut hue_proportions = [0.0f32; 360];
    let total_f = chromatic_total as f32;
    let mut cluster_hues = Vec::with_capacity(clusters.len());
    for c in &clusters {
        let argb = c.mean_argb();
        let (h, s, v) = argb_to_hsv(argb);
        let hue_deg = (h.round() as i32).rem_euclid(360) as usize;
        hue_proportions[hue_deg] += c.count as f32 / total_f;
        cluster_hues.push((argb, h, s, v, hue_deg));
    }

    let mut excited_proportions = [0.0f32; 360];
    for (deg, prop) in hue_proportions.iter().copied().enumerate() {
        if prop <= 0.0 {
            continue;
        }
        for offset in -15i32..=15i32 {
            let neighbor = (deg as i32 + offset).rem_euclid(360) as usize;
            excited_proportions[neighbor] += prop;
        }
    }

    // 3. 综合评分: 兼顾色相邻域像素占比 (70%)、Oklab/HSV 彩度与适中明度。
    let score_cluster = |idx: usize, strict_filter: bool| -> Option<f32> {
        let c = &clusters[idx];
        let (_, _, s, v, hue_deg) = cluster_hues[idx];
        let proportion = excited_proportions[hue_deg];
        if strict_filter && (proportion <= 0.01 || s < 0.10 || v < 0.12) {
            return None;
        }
        let proportion_score = proportion * 100.0 * 0.70;
        // Oklab 彩度典型范围 0.02~0.32, 结合 HSV 饱和度共同度量鲜艳度
        let effective_chroma = (c.chroma() * 320.0 * 0.65 + s * 100.0 * 0.35).clamp(0.0, 100.0);
        let target_chroma = 48.0f32;
        let chroma_weight = if effective_chroma < target_chroma { 0.15 } else { 0.30 };
        let chroma_score = (effective_chroma - target_chroma) * chroma_weight;

        // 适中明度奖励: 避免极暗黑块或过曝惨白压过主体色彩
        let lightness_penalty = if c.ok_l < 0.25 {
            (0.25 - c.ok_l) * 40.0
        } else if c.ok_l > 0.92 {
            (c.ok_l - 0.92) * 35.0
        } else {
            0.0
        };

        Some(proportion_score + chroma_score - lightness_penalty)
    };

    let mut best_argb: Option<(f32, u32)> = None;
    for (idx, &(argb, ..)) in cluster_hues.iter().enumerate() {
        if let Some(sc) = score_cluster(idx, true)
            && best_argb.is_none_or(|(best_sc, _)| sc > best_sc)
        {
            best_argb = Some((sc, argb));
        }
    }

    if let Some((_, argb)) = best_argb {
        return Some(argb);
    }

    // 若全部簇被严格过滤剔除 (例如整图皆为低彩度莫兰迪色), 放宽阈值选最高分簇
    for (idx, &(argb, ..)) in cluster_hues.iter().enumerate() {
        if let Some(sc) = score_cluster(idx, false)
            && best_argb.is_none_or(|(best_sc, _)| sc > best_sc)
        {
            best_argb = Some((sc, argb));
        }
    }

    best_argb.map(|(_, argb)| argb)
}

/// 计算 ARGB 颜色的 WCAG 2.1 相对亮度 (`0.0..=1.0`, 对齐 Compose `Color.luminance()`)。
pub fn color_luminance(argb: u32) -> f32 {
    let r = srgb_channel_to_linear(((argb >> 16) & 0xFF) as u8);
    let g = srgb_channel_to_linear(((argb >> 8) & 0xFF) as u8);
    let b = srgb_channel_to_linear((argb & 0xFF) as u8);
    (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0)
}

/// 根据背景色相对亮度自动选择高可读性前景文字色 (对齐 `autoContentColor.kt`):
/// `luminance > 0.5` 返回纯黑 `0xFF000000`, 否则返回纯白 `0xFFFFFFFF`。
pub fn auto_content_color(argb: u32) -> u32 {
    if color_luminance(argb) > 0.5 {
        0xFF00_0000
    } else {
        0xFFFF_FFFF
    }
}

/// 根据输入的基准颜色计算高对比度、高鲜艳度且绝不沉闷发棕的反色/对比色。
///
/// 严格对齐 `DynamicColorUtils.kt` 的 `Color.toContrastColor(hueOffset = 35f, contrastFactor = 1.0f)`:
/// - `currentLuminance > 0.5` 时压低明度 (`0.42..=0.62`) 并提升饱和度 (`0.68..=0.95`);
/// - `currentLuminance <= 0.5` 时拉高明度 (`0.82..=0.98`) 并保持适度高饱和 (`0.50..=0.90`);
/// - 落入 `10°~48°` 且 `targetValue < 0.70` 的易发褐色泥土色区间时, 自动偏移色相并抬升明度至 `>= 0.65`。
pub fn color_to_contrast(argb: u32, hue_offset: f32, contrast_factor: f32) -> u32 {
    let (hue, saturation, value) = argb_to_hsv(argb);
    let current_luminance = color_luminance(argb);

    let offset = if hue_offset.is_finite() { hue_offset } else { 35.0 };
    let factor = if contrast_factor.is_finite() { contrast_factor } else { 1.0 };

    let mut target_hue = (hue + offset).rem_euclid(360.0);
    let (mut target_value, target_saturation) = if current_luminance > 0.5 {
        // 浅色/高亮背景 -> 产生浓郁、鲜艳且清爽的半深色
        let tv = (0.55 - (value * 0.15 * factor)).clamp(0.42, 0.62);
        let ts = (saturation + 0.35).clamp(0.68, 0.95);
        (tv, ts)
    } else {
        // 深色/暗色背景 -> 产生高亮、明快且鲜艳的色彩
        let tv = (0.85 + (1.0 - value) * 0.10 * factor).clamp(0.82, 0.98);
        let ts = saturation.clamp(0.50, 0.90);
        (tv, ts)
    };

    // 避开暗褐色区间 (10°~48° 的红橙/棕黄色在低明度下极易显脏变褐色)
    if (10.0..=48.0).contains(&target_hue) && target_value < 0.70 {
        if target_hue < 28.0 {
            target_hue = (target_hue - 18.0 + 360.0).rem_euclid(360.0); // 偏向鲜蔷薇/玫瑰红
        } else {
            target_hue = (target_hue + 22.0).rem_euclid(360.0); // 偏向亮黄绿
        }
        target_value = target_value.max(0.65);
    }

    hsv_to_argb(target_hue, target_saturation, target_value)
}

/// ARGB (`0xAARRGGBB`) 转 HSV (`hue: 0..360`, `saturation: 0..1`, `value: 0..1`)。
pub fn argb_to_hsv(argb: u32) -> (f32, f32, f32) {
    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let b = (argb & 0xFF) as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    let v = max;
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), v.clamp(0.0, 1.0))
}

/// HSV (`hue: 0..360`, `saturation: 0..1`, `value: 0..1`) 转不透明 ARGB (`0xFFRRGGBB`)。
pub fn hsv_to_argb(hue: f32, saturation: f32, value: f32) -> u32 {
    let h = if hue.is_finite() { hue.rem_euclid(360.0) } else { 0.0 };
    let s = if saturation.is_finite() { saturation.clamp(0.0, 1.0) } else { 0.0 };
    let v = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };

    let c = v * s;
    let sector = h / 60.0;
    let x = c * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = if sector < 1.0 {
        (c, x, 0.0)
    } else if sector < 2.0 {
        (x, c, 0.0)
    } else if sector < 3.0 {
        (0.0, c, x)
    } else if sector < 4.0 {
        (0.0, x, c)
    } else if sector < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

fn srgb_channel_to_linear(c: u8) -> f32 {
    let v = c as f32 / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_to_oklab(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let lr = srgb_channel_to_linear(r);
    let lg = srgb_channel_to_linear(g);
    let lb = srgb_channel_to_linear(b);

    let l = (0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb).cbrt();
    let m = (0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb).cbrt();
    let s = (0.088_302_46 * lr + 0.281_718_85 * lg + 0.629_978_7 * lb).cbrt();

    let ok_l = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let ok_a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let ok_b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    (ok_l, ok_a, ok_b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn encode_png(img: &RgbaImage) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    #[test]
    fn vibrant_blue_image_extracts_blue_palette() {
        let img = RgbaImage::from_fn(64, 64, |_, _| Rgba([30, 136, 229, 255])); // 鲜蓝色 #1E88E5
        let png = encode_png(&img);
        let p = extract_palette(&png).unwrap();

        let (h, s, v) = argb_to_hsv(p.dominant_argb);
        assert!((195.0..=220.0).contains(&h), "主色色相应在蓝色区间: h={h}");
        assert!(s > 0.70 && v > 0.75);
        assert!((195.0..=220.0).contains(&p.header_wash_hue));

        let (_, top_s, top_v) = argb_to_hsv(p.wash_top_argb);
        assert!((top_s - WASH_TOP_SATURATION).abs() < 0.02);
        assert!((top_v - WASH_TOP_VALUE).abs() < 0.02);

        let (_, mid_s, mid_v) = argb_to_hsv(p.wash_mid_argb);
        assert!((mid_s - WASH_MID_SATURATION).abs() < 0.02);
        assert!((mid_v - WASH_MID_VALUE).abs() < 0.02);

        // #1E88E5 的相对亮度约 0.22 <= 0.5 -> 前景文字色应为纯白
        assert_eq!(p.content_text_argb, 0xFFFF_FFFF);
    }

    #[test]
    fn grayscale_and_transparent_image_falls_back_to_defaults() {
        let img = RgbaImage::from_fn(48, 48, |x, y| {
            if (x + y) % 2 == 0 {
                Rgba([200, 200, 200, 255]) // 纯灰 (saturation = 0)
            } else {
                Rgba([255, 0, 0, 64]) // 半透明红 (alpha <= 128 被过滤)
            }
        });
        let png = encode_png(&img);
        let p = extract_palette(&png).unwrap();

        assert_eq!(p.dominant_argb, DEFAULT_STRIP_COLOR_ARGB);
        assert_eq!(p.header_wash_hue, -1.0);
        assert_eq!(p.wash_top_argb, DEFAULT_WASH_TOP_ARGB);
        assert_eq!(p.wash_mid_argb, DEFAULT_WASH_MID_ARGB);
    }

    #[test]
    fn contrast_color_avoids_muddy_brown_zone() {
        // 选取浅色背景 (luminance > 0.5), 使其 +35° 落入 10°~48° 区间且 targetValue < 0.70
        let light_rose = hsv_to_argb(350.0, 0.25, 0.98); // 350 + 35 = 25° (落入 10°~48°)
        assert!(color_luminance(light_rose) > 0.5);

        let contrast = color_to_contrast(light_rose, 35.0, 1.0);
        let (ch, cs, cv) = argb_to_hsv(contrast);
        // 25° < 28°, 应向玫瑰红方向偏移 -18° -> ~7°, 且明度被抬升到 >= 0.65
        assert!(
            !(10.0..=48.0).contains(&ch),
            "应避开 10°~48° 暗褐色区间, 实际 hue={ch}"
        );
        assert!(cv >= 0.64, "避开暗褐色时明度应 >= 0.65, 实际 v={cv}");
        assert!(cs >= 0.55);

        // 测试 28°~48° 分支: 5° + 35° = 40° >= 28° -> +22° = 62°
        let light_peach = hsv_to_argb(5.0, 0.25, 0.98);
        assert!(color_luminance(light_peach) > 0.5);
        let contrast2 = color_to_contrast(light_peach, 35.0, 1.0);
        let (ch2, _, cv2) = argb_to_hsv(contrast2);
        assert!(
            (55.0..=68.0).contains(&ch2),
            "40° 应向亮黄绿偏移 +22° -> ~62°, 实际 hue={ch2}"
        );
        assert!(cv2 >= 0.64);
    }

    #[test]
    fn auto_content_color_follows_wcag_luminance() {
        assert_eq!(auto_content_color(0xFFFF_FFFF), 0xFF00_0000); // 白底黑字
        assert_eq!(auto_content_color(0xFFFF_EB3B), 0xFF00_0000); // 亮黄底黑字
        assert_eq!(auto_content_color(0xFF00_0000), 0xFFFF_FFFF); // 黑底白字
        assert_eq!(auto_content_color(0xFF1A_237E), 0xFFFF_FFFF); // 深蓝底白字
    }
}
