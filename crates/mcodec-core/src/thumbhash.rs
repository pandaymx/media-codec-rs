//! ThumbHash 紧凑图像占位符编解码 (纯 Rust 零外部新依赖实现)。
//!
//! 标准 ThumbHash 算法将任意图片在感知 LPQA 色彩空间下做二维离散余弦变换 (DCT),
//! 编码为约 **24~28 字节** (含透明通道时约 28~35 字节) 的二进制摘要:
//! - 自带原始图片宽高比 (解码时自动还原对应的预览图宽高比, 无需额外字段存储尺寸);
//! - 支持 Alpha 透明通道;
//! - 边缘平滑、色彩过渡自然, 可直接随列表接口 JSON (Base64/Hex) 下发,
//!   在客户端/服务端毫秒级还原为 RGBA 像素或极小 WebP 预览图。

use std::f32::consts::PI;

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// ThumbHash 编码允许的最大输入边长 (超出时自动等比缩放到 100 以内)。
pub const THUMBHASH_MAX_SIDE: u32 = 100;

/// 从编码图片字节流 (PNG / JPEG / WebP / GIF / BMP / TIFF) 生成紧凑 ThumbHash 字节数组。
pub fn encode_thumbhash(data: &[u8]) -> Result<Vec<u8>> {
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
                detail: "ThumbHash 编码仅支持 PNG/JPEG/WebP/GIF/BMP/TIFF 图片输入",
            })
        }
    }

    let img = crate::media::decode_oriented_image(data, true)?;
    let (w, h) = (img.width(), img.height());
    let rgba = if w.max(h) > THUMBHASH_MAX_SIDE {
        img.resize(
            THUMBHASH_MAX_SIDE,
            THUMBHASH_MAX_SIDE,
            image::imageops::FilterType::Triangle,
        )
        .to_rgba8()
    } else {
        img.to_rgba8()
    };

    encode_thumbhash_rgba(rgba.width(), rgba.height(), rgba.as_raw())
}

/// 从 RGBA 像素生成紧凑 ThumbHash 字节数组。
///
/// 若 `width` 或 `height` 超过 100, 内部自动等比降采样至最长边 100。
pub fn encode_thumbhash_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(CodecError::InvalidArg("ThumbHash 输入宽高必须大于 0"));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or(CodecError::InvalidArg("图片尺寸溢出"))?;
    if rgba.len() != expected {
        return Err(CodecError::InvalidArg("RGBA 缓冲区长度与 width*height*4 不匹配"));
    }

    // 超出 100×100 时自动降采样, 避免高频 DCT 无意义膨胀耗时
    if width > THUMBHASH_MAX_SIDE || height > THUMBHASH_MAX_SIDE {
        let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())
            .ok_or(CodecError::InvalidArg("无法构造 RGBA 图像"))?;
        let long_side = width.max(height);
        let tw = (width * THUMBHASH_MAX_SIDE / long_side).max(1);
        let th = (height * THUMBHASH_MAX_SIDE / long_side).max(1);
        let resized =
            image::imageops::resize(&img, tw, th, image::imageops::FilterType::Triangle);
        return encode_thumbhash_rgba_inner(
            resized.width() as usize,
            resized.height() as usize,
            resized.as_raw(),
        );
    }

    encode_thumbhash_rgba_inner(width as usize, height as usize, rgba)
}

fn encode_thumbhash_rgba_inner(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>> {
    let num_pixels = w * h;
    let mut avg_r = 0.0f32;
    let mut avg_g = 0.0f32;
    let mut avg_b = 0.0f32;
    let mut avg_a = 0.0f32;

    for chunk in rgba.as_chunks::<4>().0 {
        let alpha = chunk[3] as f32 / 255.0;
        avg_r += alpha / 255.0 * chunk[0] as f32;
        avg_g += alpha / 255.0 * chunk[1] as f32;
        avg_b += alpha / 255.0 * chunk[2] as f32;
        avg_a += alpha;
    }
    if avg_a > 0.0 {
        avg_r /= avg_a;
        avg_g /= avg_a;
        avg_b /= avg_a;
    }

    let has_alpha = avg_a < num_pixels as f32;
    let l_limit = if has_alpha { 5usize } else { 7usize };
    let max_wh = w.max(h) as f32;
    let lx = (((l_limit * w) as f32 / max_wh).round() as usize).max(1);
    let ly = (((l_limit * h) as f32 / max_wh).round() as usize).max(1);

    let mut l = Vec::with_capacity(num_pixels);
    let mut p = Vec::with_capacity(num_pixels);
    let mut q = Vec::with_capacity(num_pixels);
    let mut a = Vec::with_capacity(num_pixels);

    for chunk in rgba.as_chunks::<4>().0 {
        let alpha = chunk[3] as f32 / 255.0;
        let r = avg_r * (1.0 - alpha) + alpha / 255.0 * chunk[0] as f32;
        let g = avg_g * (1.0 - alpha) + alpha / 255.0 * chunk[1] as f32;
        let b = avg_b * (1.0 - alpha) + alpha / 255.0 * chunk[2] as f32;
        l.push((r + g + b) / 3.0);
        p.push((r + g) / 2.0 - b);
        q.push(r - g);
        a.push(alpha);
    }

    let (l_dc, l_ac, l_scale) = encode_channel(&l, w, h, lx.max(3), ly.max(3));
    let (p_dc, p_ac, p_scale) = encode_channel(&p, w, h, 3, 3);
    let (q_dc, q_ac, q_scale) = encode_channel(&q, w, h, 3, 3);
    let (a_dc, a_ac, a_scale) = if has_alpha {
        encode_channel(&a, w, h, 5, 5)
    } else {
        (1.0, Vec::new(), 1.0)
    };

    let is_landscape = w > h;
    let header24 = ((63.0 * l_dc).round().clamp(0.0, 63.0) as u32)
        | (((31.5 + 31.5 * p_dc).round().clamp(0.0, 63.0) as u32) << 6)
        | (((31.5 + 31.5 * q_dc).round().clamp(0.0, 63.0) as u32) << 12)
        | (((31.0 * l_scale).round().clamp(0.0, 31.0) as u32) << 18)
        | ((has_alpha as u32) << 23);
    let header16 = (if is_landscape { ly } else { lx } as u16)
        | (((63.0 * p_scale).round().clamp(0.0, 63.0) as u16) << 3)
        | (((63.0 * q_scale).round().clamp(0.0, 63.0) as u16) << 9)
        | ((is_landscape as u16) << 15);

    let mut hash = Vec::with_capacity(28);
    hash.extend_from_slice(&[
        header24 as u8,
        (header24 >> 8) as u8,
        (header24 >> 16) as u8,
        header16 as u8,
        (header16 >> 8) as u8,
    ]);
    if has_alpha {
        hash.push(
            ((15.0 * a_dc).round().clamp(0.0, 15.0) as u8)
                | (((15.0 * a_scale).round().clamp(0.0, 15.0) as u8) << 4),
        );
    }

    let mut is_odd = false;
    for ac in [&l_ac, &p_ac, &q_ac, &a_ac] {
        for &f in ac {
            let q_nibble = (15.0 * f).round().clamp(0.0, 15.0) as u8;
            if is_odd {
                if let Some(last) = hash.last_mut() {
                    *last |= q_nibble << 4;
                }
            } else {
                hash.push(q_nibble);
            }
            is_odd = !is_odd;
        }
    }

    Ok(hash)
}

fn encode_channel(channel: &[f32], w: usize, h: usize, nx: usize, ny: usize) -> (f32, Vec<f32>, f32) {
    let mut dc = 0.0f32;
    let mut ac = Vec::new();
    let mut scale = 0.0f32;
    let mut fx = vec![0.0f32; w];

    for cy in 0..ny {
        let mut cx = 0;
        while cx * ny < nx * (ny - cy) {
            let mut f = 0.0f32;
            for (x, fx_val) in fx.iter_mut().enumerate() {
                *fx_val = (PI / w as f32 * cx as f32 * (x as f32 + 0.5)).cos();
            }
            for y in 0..h {
                let fy = (PI / h as f32 * cy as f32 * (y as f32 + 0.5)).cos();
                let row = &channel[y * w..(y + 1) * w];
                for x in 0..w {
                    f += row[x] * fx[x] * fy;
                }
            }
            f /= (w * h) as f32;
            if cx > 0 || cy > 0 {
                ac.push(f);
                scale = scale.max(f.abs());
            } else {
                dc = f;
            }
            cx += 1;
        }
    }

    if scale > 0.0 {
        for f in &mut ac {
            *f = 0.5 + 0.5 / scale * *f;
        }
    }

    (dc, ac, scale)
}

/// 将 ThumbHash 二进制字节流解码还原为小尺寸 RGBA 预览图像素 (`(width, height, rgba_bytes)`)。
///
/// 输出图像的最长边固定为 32px, 短边按编码时记录的原始宽高比自动还原。
pub fn decode_thumbhash_rgba(hash: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    if hash.len() < 5 {
        return Err(CodecError::Corrupt("ThumbHash 字节流长度不足 5 字节"));
    }

    let header24 =
        (hash[0] as u32) | ((hash[1] as u32) << 8) | ((hash[2] as u32) << 16);
    let header16 = (hash[3] as u16) | ((hash[4] as u16) << 8);

    let l_dc = (header24 & 63) as f32 / 63.0;
    let p_dc = ((header24 >> 6) & 63) as f32 / 31.5 - 1.0;
    let q_dc = ((header24 >> 12) & 63) as f32 / 31.5 - 1.0;
    let l_scale = ((header24 >> 18) & 31) as f32 / 31.0;
    let has_alpha = (header24 >> 23) != 0;
    let p_scale = ((header16 >> 3) & 63) as f32 / 63.0;
    let q_scale = ((header16 >> 9) & 63) as f32 / 63.0;
    let is_landscape = (header16 >> 15) != 0;

    let l_max = if has_alpha { 5usize } else { 7usize };
    let ratio_bits = (header16 & 7) as usize;
    let lx = 3usize.max(if is_landscape { l_max } else { ratio_bits });
    let ly = 3usize.max(if is_landscape { ratio_bits } else { l_max });

    let (a_dc, a_scale) = if has_alpha {
        if hash.len() < 6 {
            return Err(CodecError::Corrupt("含透明通道的 ThumbHash 长度不足 6 字节"));
        }
        (
            (hash[5] & 15) as f32 / 15.0,
            (hash[5] >> 4) as f32 / 15.0,
        )
    } else {
        (1.0, 1.0)
    };

    let ac_start = if has_alpha { 6usize } else { 5usize };
    let mut ac_index = 0usize;

    let mut decode_channel = |nx: usize, ny: usize, scale: f32| -> Result<Vec<f32>> {
        let mut ac = Vec::new();
        for cy in 0..ny {
            let mut cx = if cy > 0 { 0 } else { 1 };
            while cx * ny < nx * (ny - cy) {
                let byte_idx = ac_start + (ac_index >> 1);
                if byte_idx >= hash.len() {
                    return Err(CodecError::Corrupt("ThumbHash 数据被截断, AC 系数不足"));
                }
                let data = (hash[byte_idx] >> ((ac_index & 1) << 2)) & 15;
                ac.push((data as f32 / 7.5 - 1.0) * scale);
                ac_index += 1;
                cx += 1;
            }
        }
        Ok(ac)
    };

    let l_ac = decode_channel(lx, ly, l_scale)?;
    let p_ac = decode_channel(3, 3, p_scale)?;
    let q_ac = decode_channel(3, 3, q_scale)?;
    let a_ac = if has_alpha {
        decode_channel(5, 5, a_scale)?
    } else {
        Vec::new()
    };

    let ratio = lx as f32 / ly as f32;
    let (w, h) = if ratio > 1.0 {
        (32usize, (32.0 / ratio).round().max(1.0) as usize)
    } else {
        ((32.0 * ratio).round().max(1.0) as usize, 32usize)
    };

    let mut rgba = vec![0u8; w * h * 4];
    let mut fx = Vec::with_capacity(lx.max(5));
    let mut fy = Vec::with_capacity(ly.max(5));

    for y in 0..h {
        for x in 0..w {
            let mut l = l_dc;
            let mut p = p_dc;
            let mut q = q_dc;
            let mut a = a_dc;

            fx.clear();
            for cx in 0..lx.max(if has_alpha { 5 } else { 3 }) {
                fx.push((PI / w as f32 * (x as f32 + 0.5) * cx as f32).cos());
            }
            fy.clear();
            for cy in 0..ly.max(if has_alpha { 5 } else { 3 }) {
                fy.push((PI / h as f32 * (y as f32 + 0.5) * cy as f32).cos());
            }

            // Reconstruct L
            let mut j = 0;
            for (cy, &fy_v) in fy.iter().enumerate().take(ly) {
                let mut cx = if cy > 0 { 0 } else { 1 };
                let fy2 = fy_v * 2.0;
                while cx * ly < lx * (ly - cy) {
                    l += l_ac[j] * fx[cx] * fy2;
                    j += 1;
                    cx += 1;
                }
            }

            // Reconstruct P and Q
            let mut j = 0;
            for (cy, &fy_v) in fy.iter().enumerate().take(3) {
                let mut cx = if cy > 0 { 0 } else { 1 };
                let fy2 = fy_v * 2.0;
                while cx < 3 - cy {
                    let f = fx[cx] * fy2;
                    p += p_ac[j] * f;
                    q += q_ac[j] * f;
                    j += 1;
                    cx += 1;
                }
            }

            // Reconstruct A
            if has_alpha {
                let mut j = 0;
                for (cy, &fy_v) in fy.iter().enumerate().take(5) {
                    let mut cx = if cy > 0 { 0 } else { 1 };
                    let fy2 = fy_v * 2.0;
                    while cx < 5 - cy {
                        a += a_ac[j] * fx[cx] * fy2;
                        j += 1;
                        cx += 1;
                    }
                }
            }

            let b = l - 2.0 / 3.0 * p;
            let r = (3.0 * l - b + q) / 2.0;
            let g = r - q;

            let offset = (x + y * w) * 4;
            rgba[offset] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[offset + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[offset + 2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[offset + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    Ok((w as u32, h as u32, rgba))
}

/// Decode a ThumbHash into a compact lossless PNG preview (pure Rust, works in WASM).
pub fn decode_thumbhash_to_png(hash: &[u8]) -> Result<Vec<u8>> {
    let (w, h, rgba) = decode_thumbhash_rgba(hash)?;
    let img = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| CodecError::Backend("构造 ThumbHash RGBA 图像失败".into()))?;
    let dyn_img = image::DynamicImage::ImageRgba8(img);
    crate::media::encode_png_lossless(&dyn_img)
}

#[cfg(feature = "native")]
/// 将 ThumbHash 字节流解码并直接编码为小尺寸 WebP 预览图。
pub fn decode_thumbhash_to_webp(hash: &[u8], quality: f32) -> Result<Vec<u8>> {
    if !quality.is_finite() {
        return Err(CodecError::InvalidArg("quality 必须为有限数"));
    }
    let (w, h, rgba) = decode_thumbhash_rgba(hash)?;
    let img = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| CodecError::Backend("构造 ThumbHash RGBA 图像失败".into()))?;
    let dyn_img = image::DynamicImage::ImageRgba8(img);
    crate::media::encode_webp(&dyn_img, quality, false)
}

#[cfg(feature = "native")]
/// [`decode_thumbhash_to_webp`] 的便捷同名别名。
pub fn thumbhash_to_webp(hash: &[u8], quality: f32) -> Result<Vec<u8>> {
    decode_thumbhash_to_webp(hash, quality)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn gradient_png(w: u32, h: u32, with_alpha: bool) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, y| {
            let r = (x * 255 / w.max(1)) as u8;
            let g = (y * 255 / h.max(1)) as u8;
            let b = 180u8;
            let a = if with_alpha && x < w / 3 { 120u8 } else { 255u8 };
            Rgba([r, g, b, a])
        });
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    #[test]
    fn thumbhash_roundtrip_opaque_and_webp() {
        let png = gradient_png(160, 90, false);
        let hash = encode_thumbhash(&png).unwrap();
        assert!(
            (18..=28).contains(&hash.len()),
            "不透明图片的 ThumbHash 长度应在 18~28 字节内, 实际 {}",
            hash.len()
        );

        let (w, h, rgba) = decode_thumbhash_rgba(&hash).unwrap();
        assert_eq!(w, 32, "横图最长边应为 32");
        assert!(h < w && h >= 16, "应保留横图比例: {w}x{h}");
        assert_eq!(rgba.len(), (w * h * 4) as usize);

        let png_prev = decode_thumbhash_to_png(&hash).unwrap();
        assert_eq!(sniff(&png_prev), MediaKind::Png);
        let decoded_png = image::load_from_memory(&png_prev).unwrap();
        assert_eq!((decoded_png.width(), decoded_png.height()), (w, h));

        #[cfg(feature = "native")]
        {
            let webp = decode_thumbhash_to_webp(&hash, 80.0).unwrap();
            assert_eq!(&webp[..4], b"RIFF");
            assert_eq!(&webp[8..12], b"WEBP");
            let decoded = image::load_from_memory(&webp).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (w, h));
        }
    }

    #[test]
    fn thumbhash_roundtrip_with_alpha() {
        let png = gradient_png(64, 96, true);
        let hash = encode_thumbhash(&png).unwrap();
        assert!(hash.len() >= 20 && hash.len() <= 36);

        let (w, h, rgba) = decode_thumbhash_rgba(&hash).unwrap();
        assert_eq!(h, 32, "竖图最长边应为 32");
        assert!(w < h);
        // 含透明区域的解码结果应存在非 255 alpha 像素
        assert!(rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 240));
    }

    #[test]
    fn rejects_invalid_or_truncated_hash() {
        assert!(matches!(
            decode_thumbhash_rgba(&[1, 2, 3]),
            Err(CodecError::Corrupt(_))
        ));
        assert!(matches!(
            decode_thumbhash_rgba(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]),
            Err(CodecError::Corrupt(_))
        ));
    }
}
