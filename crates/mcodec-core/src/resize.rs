//! SIMD-accelerated image resizing via `fast_image_resize` (AVX2 / SSE4.1 / NEON / scalar).
//!
//! RGBA resizing premultiplies alpha before convolution and un-premultiplies afterward to prevent
//! dark fringes along transparent edges.

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, MulDiv, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, RgbImage, RgbaImage};

use crate::error::{CodecError, Result};

/// Compute proportional dimensions capped at `max_side` on the longest edge.
/// Never upscales; both dimensions are clamped to at least 1.
pub(crate) fn fit_max_side(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let w = w.max(1);
    let h = h.max(1);
    let long = w.max(h);
    if max_side == 0 || long <= max_side {
        return (w, h);
    }
    let scale = max_side as f64 / long as f64;
    (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    )
}

/// Resize an `RgbaImage` with alpha premultiplication using SIMD-accelerated convolution.
pub(crate) fn resize_rgba(src: &RgbaImage, dst_w: u32, dst_h: u32, lanczos: bool) -> Result<RgbaImage> {
    let (sw, sh) = src.dimensions();
    if dst_w == 0 || dst_h == 0 {
        return Err(CodecError::InvalidArg("target resize dimensions must be > 0"));
    }
    if (sw, sh) == (dst_w, dst_h) {
        return Ok(src.clone());
    }

    let mut src_img = Image::from_vec_u8(sw, sh, src.as_raw().clone(), PixelType::U8x4)
        .map_err(|e| CodecError::Backend(format!("SIMD resize src error: {e}")))?;
    let mul_div = MulDiv::default();
    mul_div
        .multiply_alpha_inplace(&mut src_img)
        .map_err(|e| CodecError::Backend(format!("alpha premultiply failed: {e}")))?;

    let mut dst_img = Image::new(dst_w, dst_h, PixelType::U8x4);
    let filter = if lanczos {
        FilterType::Lanczos3
    } else {
        FilterType::Bilinear
    };
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter));
    let mut resizer = Resizer::new();
    resizer
        .resize(&src_img, &mut dst_img, &opts)
        .map_err(|e| CodecError::Backend(format!("SIMD resize failed: {e}")))?;

    mul_div
        .divide_alpha_inplace(&mut dst_img)
        .map_err(|e| CodecError::Backend(format!("alpha unpremultiply failed: {e}")))?;

    RgbaImage::from_raw(dst_w, dst_h, dst_img.into_vec())
        .ok_or_else(|| CodecError::Backend("failed to construct resized RgbaImage".into()))
}

/// Resize an opaque `RgbImage` using SIMD-accelerated convolution.
pub(crate) fn resize_rgb(src: &RgbImage, dst_w: u32, dst_h: u32, lanczos: bool) -> Result<RgbImage> {
    let (sw, sh) = src.dimensions();
    if dst_w == 0 || dst_h == 0 {
        return Err(CodecError::InvalidArg("target resize dimensions must be > 0"));
    }
    if (sw, sh) == (dst_w, dst_h) {
        return Ok(src.clone());
    }

    let src_img = ImageRef::new(sw, sh, src.as_raw(), PixelType::U8x3)
        .map_err(|e| CodecError::Backend(format!("SIMD resize src error: {e}")))?;
    let mut dst_img = Image::new(dst_w, dst_h, PixelType::U8x3);
    let filter = if lanczos {
        FilterType::Lanczos3
    } else {
        FilterType::Bilinear
    };
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter));
    let mut resizer = Resizer::new();
    resizer
        .resize(&src_img, &mut dst_img, &opts)
        .map_err(|e| CodecError::Backend(format!("SIMD resize failed: {e}")))?;

    RgbImage::from_raw(dst_w, dst_h, dst_img.into_vec())
        .ok_or_else(|| CodecError::Backend("failed to construct resized RgbImage".into()))
}

/// Resize a [`DynamicImage`], preserving alpha when present.
pub(crate) fn resize_dynamic_image(
    img: &DynamicImage,
    dst_w: u32,
    dst_h: u32,
    lanczos: bool,
) -> Result<DynamicImage> {
    if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        Ok(DynamicImage::ImageRgba8(resize_rgba(&rgba, dst_w, dst_h, lanczos)?))
    } else {
        let rgb = img.to_rgb8();
        Ok(DynamicImage::ImageRgb8(resize_rgb(&rgb, dst_w, dst_h, lanczos)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, Rgba};

    #[test]
    fn fit_max_side_behaves() {
        assert_eq!(fit_max_side(2000, 1000, 500), (500, 250));
        assert_eq!(fit_max_side(100, 50, 500), (100, 50));
        assert_eq!(fit_max_side(4000, 10, 100), (100, 1));
    }

    #[test]
    fn rgb_resize_preserves_solid_color() {
        let src = RgbImage::from_pixel(128, 96, Rgb([40, 160, 220]));
        let dst = resize_rgb(&src, 64, 48, true).unwrap();
        assert_eq!(dst.dimensions(), (64, 48));
        assert_eq!(dst.get_pixel(32, 24).0, [40, 160, 220]);
    }

    #[test]
    fn rgba_resize_avoids_dark_fringe() {
        // Left half opaque white, right half transparent black:
        // premultiplied resize keeps RGB near 255 at the transition without dark halo.
        let src = RgbaImage::from_fn(64, 32, |x, _| {
            if x < 32 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        });
        let dst = resize_rgba(&src, 32, 16, false).unwrap();
        assert_eq!(dst.dimensions(), (32, 16));
        let edge = dst.get_pixel(15, 8).0;
        assert!(edge[0] >= 245 && edge[1] >= 245 && edge[2] >= 245, "dark fringe detected: {edge:?}");
    }
}
