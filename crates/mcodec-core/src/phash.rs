//! Perceptual image hashing (`dHash` & `pHash` 64-bit) and near-duplicate clustering.
//!
//! Pure Rust, zero external dependencies. Used by `mcodec dedup`, `mcodec variants`, C ABI, JNI,
//! and the WebAssembly batch playground.

use std::f64::consts::PI;

use image::DynamicImage;
use serde::Serialize;

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// 64-bit perceptual hash pair computed for an image.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PerceptualHash {
    pub dhash: u64,
    pub phash: u64,
}

impl PerceptualHash {
    pub fn dhash_hex(&self) -> String {
        format!("{:016x}", self.dhash)
    }

    pub fn phash_hex(&self) -> String {
        format!("{:016x}", self.phash)
    }
}

/// Bitwise Hamming distance between two 64-bit hashes (`0..=64`).
pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

fn to_luma_grid(img: &DynamicImage, w: u32, h: u32) -> Vec<f64> {
    let rgb = crate::media::flatten_to_rgb_white(img);
    let resized = crate::resize::resize_rgb(&rgb, w, h, true).unwrap_or_else(|_| {
        DynamicImage::ImageRgb8(rgb)
            .resize_exact(w, h, image::imageops::FilterType::Triangle)
            .to_rgb8()
    });
    resized
        .pixels()
        .map(|p| 0.299 * p.0[0] as f64 + 0.587 * p.0[1] as f64 + 0.114 * p.0[2] as f64)
        .collect()
}

/// Compute a 64-bit difference hash (`dHash`) by comparing horizontal gradients on a `9×8` grid.
pub fn dhash64(img: &DynamicImage) -> u64 {
    let luma = to_luma_grid(img, 9, 8);
    let mut hash = 0u64;
    for y in 0..8usize {
        for x in 0..8usize {
            let left = luma[y * 9 + x];
            let right = luma[y * 9 + x + 1];
            let bit = y * 8 + x;
            if left > right {
                hash |= 1u64 << (63 - bit);
            }
        }
    }
    hash
}

/// Compute a 64-bit DCT perceptual hash (`pHash`) from the top-left `8×8` low-frequency block of a `32×32` 2D DCT-II.
///
/// The 63 AC coefficients (excluding DC `(0, 0)`) are thresholded against their median for
/// strong invariance to brightness shifts, resizing, and lossy re-encoding.
pub fn phash64(img: &DynamicImage) -> u64 {
    let luma = to_luma_grid(img, 32, 32);

    // Precompute cosine table for frequencies 0..8 across 32 samples.
    let mut cos_tbl = [[0.0f64; 32]; 8];
    for (u, row) in cos_tbl.iter_mut().enumerate() {
        for (x, cell) in row.iter_mut().enumerate() {
            *cell = (((2 * x + 1) * u) as f64 * PI / 64.0).cos();
        }
    }

    // Separable 1D DCT along rows (only first 8 horizontal frequencies).
    let mut row_dct = [[0.0f64; 8]; 32];
    for y in 0..32usize {
        let base = y * 32;
        for u in 0..8usize {
            let mut sum = 0.0;
            for x in 0..32usize {
                sum += luma[base + x] * cos_tbl[u][x];
            }
            row_dct[y][u] = sum;
        }
    }

    // 1D DCT along columns for the top-left 8x8 block.
    let mut block = [0.0f64; 64];
    for v in 0..8usize {
        for u in 0..8usize {
            let mut sum = 0.0;
            for y in 0..32usize {
                sum += row_dct[y][u] * cos_tbl[v][y];
            }
            block[v * 8 + u] = sum;
        }
    }

    let mut ac = [0.0f64; 63];
    ac.copy_from_slice(&block[1..64]);
    ac.sort_by(|a, b| a.total_cmp(b));
    let median = ac[31];

    let mut hash = 0u64;
    for idx in 1..64usize {
        if block[idx] > median {
            hash |= 1u64 << idx;
        }
    }
    hash
}

/// Compute both `dHash` and `pHash` for a decoded image.
pub fn hash_image(img: &DynamicImage) -> PerceptualHash {
    PerceptualHash {
        dhash: dhash64(img),
        phash: phash64(img),
    }
}

/// Decode an encoded image (`PNG`/`JPEG`/`WebP`/`GIF`/`BMP`/`TIFF`) and compute its [`PerceptualHash`].
pub fn hash_image_bytes(data: &[u8]) -> Result<PerceptualHash> {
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
                detail: "perceptual hash only supports PNG/JPEG/WebP/GIF/BMP/TIFF input",
            })
        }
    }
    let img = crate::media::decode_oriented_image(data, true)?;
    Ok(hash_image(&img))
}

/// Cluster indices of hashes whose pairwise Hamming distance is `<= max_distance`.
///
/// Uses Union-Find and returns sorted groups with at least 2 members.
pub fn group_similar_hashes(hashes: &[u64], max_distance: u32) -> Vec<Vec<usize>> {
    let n = hashes.len();
    if n < 2 {
        return Vec::new();
    }
    let mut parent: Vec<usize> = (0..n).collect();

    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }

    for i in 0..n {
        for j in (i + 1)..n {
            if hamming_distance(hashes[i], hashes[j]) <= max_distance {
                let ri = find(&mut parent, i);
                let rj = find(&mut parent, j);
                if ri != rj {
                    parent[rj] = ri;
                }
            }
        }
    }

    let mut buckets: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        buckets.entry(r).or_default().push(i);
    }

    let mut groups: Vec<Vec<usize>> = buckets.into_values().filter(|g| g.len() >= 2).collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{transcode_image, OutputFormat, TranscodeOptions};
    use image::{Rgb, RgbImage};

    fn scene_a(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
            let fx = x as f32 / w.max(1) as f32;
            let fy = y as f32 / h.max(1) as f32;
            if (fx - 0.3).powi(2) + (fy - 0.35).powi(2) < 0.05 {
                Rgb([240, 210, 80])
            } else if fy > 0.62 + 0.08 * (fx * 9.0).sin() {
                Rgb([40, 75, 55])
            } else {
                Rgb([(30.0 + fx * 60.0) as u8, (110.0 + fy * 90.0) as u8, 200])
            }
        }))
    }

    fn scene_b(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
            let checker = ((x / 16) + (y / 16)) % 2 == 0;
            let fx = x as f32 / w.max(1) as f32;
            if checker {
                Rgb([220, 40, (fx * 200.0) as u8])
            } else {
                Rgb([20, 20, 35])
            }
        }))
    }

    fn to_png(img: &DynamicImage) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn identical_and_recompressed_images_match() {
        let img = scene_a(160, 120);
        let png = to_png(&img);
        let h1 = hash_image(&img);
        let h2 = hash_image_bytes(&png).unwrap();
        assert_eq!(hamming_distance(h1.phash, h2.phash), 0);
        assert_eq!(hamming_distance(h1.dhash, h2.dhash), 0);

        let recompressed = transcode_image(
            &png,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                quality: 60.0,
                max_side: Some(80),
                ..Default::default()
            },
        )
        .unwrap();
        let h3 = hash_image_bytes(&recompressed).unwrap();
        assert!(
            hamming_distance(h1.phash, h3.phash) <= 6,
            "phash distance too high: {}",
            hamming_distance(h1.phash, h3.phash)
        );
        assert!(
            hamming_distance(h1.dhash, h3.dhash) <= 8,
            "dhash distance too high: {}",
            hamming_distance(h1.dhash, h3.dhash)
        );
    }

    #[test]
    fn distinct_images_have_large_distance_and_clustering_works() {
        let a = hash_image(&scene_a(128, 128));
        let b = hash_image(&scene_b(128, 128));
        assert!(
            hamming_distance(a.phash, b.phash) >= 16,
            "distinct phash distance={}",
            hamming_distance(a.phash, b.phash)
        );

        let hashes = [a.phash, b.phash, a.phash ^ 0b11, a.phash ^ 0b1111];
        let groups = group_similar_hashes(&hashes, 6);
        assert_eq!(groups, vec![vec![0, 2, 3]]);
    }
}
