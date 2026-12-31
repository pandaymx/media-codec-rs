//! Automatic uniform/transparent border trimming (`trim`).
//!
//! Trims redundant margins around UI icons, screenshots, and product shots before resizing or
//! encoding. Guards against degenerate all-solid or all-transparent images by leaving them intact.

use image::DynamicImage;
use serde::Serialize;

use crate::error::Result;
use crate::media::{encode_prepared_image, validate_transcode_options, DecodeLimits, TranscodeOptions};

/// Bounding rectangle produced by [`trim_dynamic_image`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrimRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub trimmed: bool,
}

#[derive(Copy, Clone)]
enum BorderMode {
    Transparent,
    Color([u8; 4]),
}

fn pixel_matches(px: [u8; 4], mode: BorderMode, fuzz: u8) -> bool {
    match mode {
        BorderMode::Transparent => px[3] <= fuzz,
        BorderMode::Color(bg) => {
            px[0].abs_diff(bg[0]) <= fuzz
                && px[1].abs_diff(bg[1]) <= fuzz
                && px[2].abs_diff(bg[2]) <= fuzz
                && px[3].abs_diff(bg[3]) <= fuzz
        }
    }
}

/// Detect and crop uniform or transparent outer borders from a decoded [`DynamicImage`].
///
/// If the four corners do not share a matching border within `fuzz`, or if the entire image
/// matches the border, the original image is returned untouched with `trimmed = false`.
pub fn trim_dynamic_image(img: &DynamicImage, fuzz: u8) -> (DynamicImage, TrimRect) {
    let w = img.width();
    let h = img.height();
    let unchanged = TrimRect {
        x: 0,
        y: 0,
        width: w,
        height: h,
        trimmed: false,
    };
    if w <= 1 || h <= 1 {
        return (img.clone(), unchanged);
    }

    let rgba = img.to_rgba8();
    let corners = [
        rgba.get_pixel(0, 0).0,
        rgba.get_pixel(w - 1, 0).0,
        rgba.get_pixel(0, h - 1).0,
        rgba.get_pixel(w - 1, h - 1).0,
    ];

    let mode = if corners.iter().all(|c| c[3] <= fuzz) {
        BorderMode::Transparent
    } else {
        let bg = corners[0];
        let uniform = corners[1..].iter().all(|c| {
            c[0].abs_diff(bg[0]) <= fuzz
                && c[1].abs_diff(bg[1]) <= fuzz
                && c[2].abs_diff(bg[2]) <= fuzz
                && c[3].abs_diff(bg[3]) <= fuzz
        });
        if !uniform {
            return (img.clone(), unchanged);
        }
        BorderMode::Color(bg)
    };

    let row_matches = |y: u32| -> bool {
        (0..w).all(|x| pixel_matches(rgba.get_pixel(x, y).0, mode, fuzz))
    };

    let mut top = 0u32;
    while top < h && row_matches(top) {
        top += 1;
    }
    if top == h {
        // Entire image matches the border color/transparency: leave untouched.
        return (img.clone(), unchanged);
    }

    let mut bottom = h - 1;
    while bottom > top && row_matches(bottom) {
        bottom -= 1;
    }

    let col_matches = |x: u32| -> bool {
        (top..=bottom).all(|y| pixel_matches(rgba.get_pixel(x, y).0, mode, fuzz))
    };

    let mut left = 0u32;
    while left < w && col_matches(left) {
        left += 1;
    }
    if left == w {
        return (img.clone(), unchanged);
    }

    let mut right = w - 1;
    while right > left && col_matches(right) {
        right -= 1;
    }

    let tw = right - left + 1;
    let th = bottom - top + 1;
    if left == 0 && top == 0 && tw == w && th == h {
        return (img.clone(), unchanged);
    }

    let cropped = img.crop_imm(left, top, tw, th);
    (
        cropped,
        TrimRect {
            x: left,
            y: top,
            width: tw,
            height: th,
            trimmed: true,
        },
    )
}

/// Decode an image, trim uniform/transparent borders within `fuzz`, and encode using `opts`.
pub fn trim_image(data: &[u8], fuzz: u8, mut opts: TranscodeOptions) -> Result<(Vec<u8>, TrimRect)> {
    validate_transcode_options(&opts)?;
    let (img, _) = crate::media::decode_oriented_image_with_options(
        data,
        opts.auto_orient,
        opts.convert_icc_to_srgb,
        DecodeLimits::default(),
    )?;
    let (trimmed, rect) = trim_dynamic_image(&img, fuzz);
    opts.trim = false;
    let (bytes, _) = encode_prepared_image(trimmed, opts)?;
    Ok((bytes, rect))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    #[test]
    fn trims_transparent_border_around_center() {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(64, 48, |x, y| {
            if (12..44).contains(&x) && (8..32).contains(&y) {
                Rgba([220, 60, 40, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        }));
        let (out, rect) = trim_dynamic_image(&img, 4);
        assert!(rect.trimmed);
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (12, 8, 32, 24));
        assert_eq!((out.width(), out.height()), (32, 24));
    }

    #[test]
    fn trims_solid_white_border_with_fuzz() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(50, 40, |x, y| {
            if (10..35).contains(&x) && (6..26).contains(&y) {
                Rgb([20, 80, 180])
            } else if x % 2 == 0 {
                Rgb([255, 255, 255])
            } else {
                Rgb([253, 254, 252])
            }
        }));
        let (out, rect) = trim_dynamic_image(&img, 4);
        assert!(rect.trimmed);
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (10, 6, 25, 20));
        assert_eq!((out.width(), out.height()), (25, 20));
    }

    #[test]
    fn leaves_textured_or_all_solid_images_untouched() {
        let textured = DynamicImage::ImageRgb8(RgbImage::from_fn(32, 32, |x, y| {
            Rgb([(x * 8) as u8, (y * 8) as u8, 100])
        }));
        let (_, r1) = trim_dynamic_image(&textured, 4);
        assert!(!r1.trimmed);
        assert_eq!((r1.width, r1.height), (32, 32));

        let solid = DynamicImage::ImageRgba8(RgbaImage::from_pixel(24, 24, Rgba([0, 0, 0, 0])));
        let (out2, r2) = trim_dynamic_image(&solid, 4);
        assert!(!r2.trimmed);
        assert_eq!((out2.width(), out2.height()), (24, 24));
    }
}
