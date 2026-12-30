//! Perceptual image quality evaluation using pure-Rust `SSIMULACRA2`.
//!
//! Reference score guidance (same scale as libjxl/Squoosh):
//! - `>= 90`: Visually lossless
//! - `80..90`: High quality
//! - `70..80`: Medium-high (web standard)
//! - `55..70`: Medium
//! - `< 55`: Low quality / visible artifacts

use image::DynamicImage;
use ssimulacra2::{compute_frame_ssimulacra2, ColorPrimaries, Rgb, TransferCharacteristic, Xyb};

use crate::error::{CodecError, Result};
use crate::media::{decode_oriented_image_with_options, flatten_to_rgb_white, DecodeLimits};

/// Compute the `SSIMULACRA2` perceptual similarity score between two decoded images.
///
/// Images are flattened onto white if they carry alpha, and must have identical dimensions
/// of at least `8×8`.
pub fn perceptual_score(reference: &DynamicImage, candidate: &DynamicImage) -> Result<f64> {
    let (rw, rh) = (reference.width(), reference.height());
    let (cw, ch) = (candidate.width(), candidate.height());
    if (rw, rh) != (cw, ch) {
        return Err(CodecError::InvalidArg("reference and candidate dimensions must match"));
    }
    if rw < 8 || rh < 8 {
        return Err(CodecError::InvalidArg("SSIMULACRA2 requires images >= 8x8"));
    }

    let ref_xyb = to_xyb(reference)?;
    let cand_xyb = to_xyb(candidate)?;
    compute_frame_ssimulacra2(ref_xyb, cand_xyb)
        .map_err(|e| CodecError::Backend(format!("SSIMULACRA2 error: {e}")))
}

/// Compute `SSIMULACRA2` score directly from two encoded image byte slices (`PNG`/`JPEG`/`WebP`/`BMP`/`TIFF`).
pub fn perceptual_score_bytes(ref_bytes: &[u8], cand_bytes: &[u8]) -> Result<f64> {
    let (ref_img, _) =
        decode_oriented_image_with_options(ref_bytes, true, true, DecodeLimits::default())?;
    let (cand_img, _) =
        decode_oriented_image_with_options(cand_bytes, true, true, DecodeLimits::default())?;
    perceptual_score(&ref_img, &cand_img)
}

/// Human-readable quality tier for a `SSIMULACRA2` score.
pub fn perceptual_grade(score: f64) -> &'static str {
    if score >= 90.0 {
        "Visually Lossless"
    } else if score >= 80.0 {
        "High"
    } else if score >= 70.0 {
        "Medium-High"
    } else if score >= 55.0 {
        "Medium"
    } else {
        "Low"
    }
}

fn to_xyb(img: &DynamicImage) -> Result<Xyb> {
    let rgb = flatten_to_rgb_white(img);
    let (w, h) = rgb.dimensions();
    let pixels: Vec<[f32; 3]> = rgb
        .as_raw()
        .chunks_exact(3)
        .map(|c| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0])
        .collect();
    let frame = Rgb::new(
        pixels,
        w as usize,
        h as usize,
        TransferCharacteristic::SRGB,
        ColorPrimaries::BT709,
    )
    .map_err(|e| CodecError::Backend(format!("failed to build SSIMULACRA2 frame: {e}")))?;
    Xyb::try_from(frame)
        .map_err(|e| CodecError::Backend(format!("XYB conversion failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{transcode_image, OutputFormat, TranscodeOptions};

    #[test]
    fn identical_scores_near_100_and_quality_is_monotonic() {
        let png = crate::media::tests::helper_png(96, 96);
        let decoded = image::load_from_memory(&png).unwrap();
        let self_score = perceptual_score(&decoded, &decoded).unwrap();
        assert!(self_score > 99.0, "identical image score={self_score}");

        let high = transcode_image(
            &png,
            TranscodeOptions { format: OutputFormat::Jpeg, quality: 92.0, ..Default::default() },
        )
        .unwrap();
        let low = transcode_image(
            &png,
            TranscodeOptions { format: OutputFormat::Jpeg, quality: 25.0, ..Default::default() },
        )
        .unwrap();

        let s_high = perceptual_score_bytes(&png, &high).unwrap();
        let s_low = perceptual_score_bytes(&png, &low).unwrap();
        assert!(s_high > s_low, "expected s_high({s_high}) > s_low({s_low})");
        assert_eq!(perceptual_grade(95.0), "Visually Lossless");
        assert_eq!(perceptual_grade(82.0), "High");
    }

    #[test]
    fn rejects_mismatched_and_tiny_images() {
        let a = DynamicImage::new_rgb8(32, 32);
        let b = DynamicImage::new_rgb8(16, 16);
        assert!(perceptual_score(&a, &b).is_err());

        let tiny = DynamicImage::new_rgb8(4, 4);
        assert!(perceptual_score(&tiny, &tiny).is_err());
    }
}
