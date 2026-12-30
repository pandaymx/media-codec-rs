//! 图片打码: 高斯模糊 / 像素化 (审核 / 隐私场景)。
//!
//! 触发时机由调用方决定 (如后端审核不通过、用户隐私保护), 本模块只提供能力:
//! 解码 → 模糊 → WebP 有损编码。打码后图像熵极低, 体积大幅缩小,
//! 打码与瘦身一步完成。
//!
//! 三种模式 ([`BlurMode`]):
//! - **Gaussian** (默认): fast_blur 3 次盒滤波逼近高斯, 耗时与 sigma 无关,
//!   恒定 O(像素数)。强度 `sigma = 最长边 / sigma_div` (自适应, 大小图观感一致),
//!   或用 `sigma` 直接指定绝对像素 sigma。
//! - **Pixelate**: 降采样 d 倍再放大还原 (均值滤波 + 双线性), 即微信封禁图 /
//!   阿里云审核打码的观感; `sigma_div` 在此模式下语义为**降采样倍数 d**
//!   (与常见后端标定体系一致, 越大越糊)。
//! - **PixelateGaussian**: 先像素化再叠一层高斯, 抹掉块状边缘残留的轮廓。
//!   遮蔽要求高于纯像素化时使用; 平滑强度同样可走 `sigma` 或 `sigma_div`。

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// 打码模式。
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum BlurMode {
    /// 高斯模糊 (fast_blur 逼近): 奶油感, 轮廓平滑消失。
    #[default]
    Gaussian,
    /// 像素化: 降采样 d 倍再放大, 马赛克感 (审核打码标准观感)。
    Pixelate,
    /// 像素化 + 高斯: 块状打码后再抹平边缘, 强遮蔽 (审核硬拦截场景)。
    PixelateGaussian,
}

/// 打码参数。
#[derive(Copy, Clone, Debug)]
pub struct BlurOptions {
    /// 输出 WebP 有损质量 0~100, 默认 80 (打码图无需高画质, 可再调低换体积)。
    pub quality: f32,
    /// Gaussian: sigma = 最长边 / 该值 (默认 16, **越小越模糊**)。
    /// Pixelate / PixelateGaussian: 降采样倍数 d (默认 16, **越大越模糊**)。
    pub sigma_div: f32,
    /// 绝对高斯 sigma (像素), 默认 `None` 即不指定。
    /// 给出时**覆盖** `sigma_div` 的自适应刻度, 只作用于高斯那一层
    /// (Gaussian 与 PixelateGaussian); 像素化的 d 仍取 `sigma_div`。
    pub sigma: Option<f32>,
    /// 打码模式, 默认高斯。
    pub mode: BlurMode,
}

impl Default for BlurOptions {
    fn default() -> Self {
        Self { quality: 80.0, sigma_div: 16.0, sigma: None, mode: BlurMode::Gaussian }
    }
}

/// 高斯层的实际 sigma: 绝对值优先, 否则按最长边自适应。
fn resolve_sigma(img: &image::DynamicImage, opts: &BlurOptions) -> f32 {
    opts.sigma.unwrap_or_else(|| img.width().max(img.height()) as f32 / opts.sigma_div)
        .clamp(0.1, 4096.0)
}

/// 像素化层的降采样倍数 (`sigma_div` 在该模式下的语义)。
fn block_size(opts: &BlurOptions) -> u32 {
    opts.sigma_div.round().max(1.0) as u32
}

/// 精确 d×d 块平均 (面积均值) + 双线性放大还原,
/// 与常见后端「降采样 d 倍 (AREA_AVERAGING) 再放大」标定体系观感一致。
fn pixelate(img: &image::DynamicImage, d: u32) -> image::DynamicImage {
    let rgb = img.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let sw = (w / d).max(1);
    let sh = (h / d).max(1);
    let mut small = image::RgbImage::new(sw, sh);
    for (sx, sy, px) in small.enumerate_pixels_mut() {
        let (x0, x1) = (sx * d, ((sx + 1) * d).min(w));
        let (y0, y1) = (sy * d, ((sy + 1) * d).min(h));
        let n = ((x1 - x0) * (y1 - y0)) as u64;
        let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let p = rgb.get_pixel(xx, yy);
                r += u64::from(p[0]);
                g += u64::from(p[1]);
                b += u64::from(p[2]);
            }
        }
        *px = image::Rgb([
            (r / n) as u8,
            (g / n) as u8,
            (b / n) as u8,
        ]);
    }
    image::DynamicImage::ImageRgb8(small).resize_exact(
        w,
        h,
        image::imageops::FilterType::Triangle, // 双线性放大, 对齐 BILINEAR
    )
}


/// Blur/pixelate an image and return the resulting [`image::DynamicImage`].
pub fn blur_image_to_dynamic(data: &[u8], opts: BlurOptions) -> Result<image::DynamicImage> {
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
                detail: "打码仅支持 PNG/JPEG/WebP/BMP/TIFF 输入",
            })
        }
    }
    if !(opts.sigma_div.is_finite() && opts.sigma_div > 0.0) {
        return Err(CodecError::InvalidArg("sigma_div 必须为正数"));
    }
    if let Some(s) = opts.sigma
        && !(s.is_finite() && s > 0.0)
    {
        return Err(CodecError::InvalidArg("sigma 须为正数 (不指定则用 sigma_div 自适应)"));
    }
    if !(opts.quality.is_finite()) {
        return Err(CodecError::InvalidArg("quality 必须为有限数"));
    }

    let img = crate::media::decode_oriented_image(data, true)?;
    let blurred = match opts.mode {
        BlurMode::Gaussian => img.fast_blur(resolve_sigma(&img, &opts)),
        BlurMode::Pixelate => pixelate(&img, block_size(&opts)),
        BlurMode::PixelateGaussian => {
            pixelate(&img, block_size(&opts)).fast_blur(resolve_sigma(&img, &opts))
        }
    };
    Ok(blurred)
}

/// Blur/pixelate an image and encode into the requested [`crate::media::OutputFormat`].
pub fn blur_image_with_format(
    data: &[u8],
    opts: BlurOptions,
    format: crate::media::OutputFormat,
) -> Result<Vec<u8>> {
    let blurred = blur_image_to_dynamic(data, opts)?;
    let (bytes, _) = crate::media::encode_prepared_image(
        blurred,
        crate::media::TranscodeOptions {
            format,
            quality: opts.quality,
            lossless: cfg!(not(feature = "native"))
                && matches!(format, crate::media::OutputFormat::Webp | crate::media::OutputFormat::Png),
            ..Default::default()
        },
    )?;
    Ok(bytes)
}

/// 图片打码: 模糊后输出 WebP (非 `native` 构建如 WASM 回退无损 PNG)。
///
/// * 输入: PNG / JPEG / WebP / BMP / TIFF (按魔数识别, 与扩展名无关)。
/// * 输出: 有损 WebP (`opts.quality`) 或 PNG。
pub fn blur_image(data: &[u8], opts: BlurOptions) -> Result<Vec<u8>> {
    #[cfg(feature = "native")]
    {
        blur_image_with_format(data, opts, crate::media::OutputFormat::Webp)
    }
    #[cfg(not(feature = "native"))]
    {
        blur_image_with_format(data, opts, crate::media::OutputFormat::Png)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 照片感测试 JPEG: 平滑渐变 + 轻噪。
    fn photo_jpeg(w: u32, h: u32) -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        let mut state = 0x9E37_79B9_7F4A_7C15u64 | 1;
        for (x, y, px) in img.enumerate_pixels_mut() {
            let r = (x * 255 / w.max(1)) as u8;
            let g = (y * 255 / h.max(1)) as u8;
            let b = ((x + y) / 3 % 256) as u8;
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = ((state >> 60) % 16) as i16 - 8;
            let cj = |c: u8| (c as i16 + j).clamp(0, 255) as u8;
            *px = image::Rgb([cj(r), cj(g), cj(b)]);
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 95)
            .encode_image(&image::DynamicImage::ImageRgb8(img))
            .unwrap();
        buf.into_inner()
    }

    #[test]
    fn blur_shrinks_and_outputs_webp() {
        let jpeg = photo_jpeg(800, 600);
        let out = blur_image(&jpeg, BlurOptions::default()).unwrap();
        assert_eq!(&out[8..12], b"WEBP", "输出应为 WebP");
        assert!(
            out.len() < jpeg.len() / 3,
            "打码后熵极低应大幅缩小: {} -> {}",
            jpeg.len(),
            out.len()
        );
        let decoded = image::load_from_memory(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (800, 600), "分辨率不变");
    }

    #[test]
    fn blur_actually_blurs() {
        let jpeg = photo_jpeg(128, 128);
        let out = blur_image(&jpeg, BlurOptions::default()).unwrap();
        let src = image::load_from_memory(&jpeg).unwrap().to_luma8();
        let got = image::load_from_memory(&out).unwrap().to_luma8();
        // 高频噪声经模糊应被抹平: 模糊图与自身的局部差分显著小于原图
        let hf = |img: &image::ImageBuffer<image::Luma<u8>, Vec<u8>>| -> i64 {
            let mut s = 0i64;
            for y in 0..128 {
                for x in 1..128 {
                    s += i32::from(img.get_pixel(x, y)[0])
                        .abs_diff(i32::from(img.get_pixel(x - 1, y)[0])) as i64;
                }
            }
            s
        };
        assert!(
            hf(&got) * 4 < hf(&src),
            "模糊后高频能量应显著下降: {} vs {}",
            hf(&got),
            hf(&src)
        );
    }

    #[test]
    fn strength_adapts_to_size() {
        // sigma = 最长边/div: 大图小图的相对模糊程度一致
        let small = blur_image(&photo_jpeg(200, 100), BlurOptions::default()).unwrap();
        let large = blur_image(&photo_jpeg(2000, 1000), BlurOptions::default()).unwrap();
        let s = image::load_from_memory(&small).unwrap().to_luma8();
        let l = image::load_from_memory(&large).unwrap().to_luma8();
        let local_contrast = |img: &image::ImageBuffer<image::Luma<u8>, Vec<u8>>,
                              x: u32,
                              y: u32,
                              step: u32|
         -> i64 {
            let c = |dx: u32, dy: u32| i32::from(img.get_pixel(x + dx, y + dy)[0]);
            i32::from(img.get_pixel(x, y)[0]).abs_diff(c(step, 0)) as i64
        };
        // 200px 图 sigma=12.5, 2000px 图 sigma=125: 归一化位置上的局部对比度衰减应同量级
        let d_small = local_contrast(&s, 50, 50, 10);
        let d_large = local_contrast(&l, 500, 500, 100);
        let ratio = d_large as f64 / (d_small as f64).max(1.0);
        assert!(ratio < 20.0, "自适应强度: 大图相对衰减不应远超小图 (ratio={ratio})");
    }

    #[test]
    fn large_sigma_stays_fast() {
        // 4000px 图 sigma=250: fast_blur 耗时与 sigma 无关, 应秒级内完成
        let jpeg = photo_jpeg(4000, 3000);
        let t0 = std::time::Instant::now();
        let out = blur_image(&jpeg, BlurOptions::default()).unwrap();
        let elapsed = t0.elapsed();
        assert_eq!(image::load_from_memory(&out).unwrap().width(), 4000);
        assert!(
            elapsed.as_secs() < 30,
            "大图大 sigma 应保持线性耗时: {elapsed:?}"
        );
    }

    #[test]
    fn smaller_div_blurs_harder() {
        let jpeg = photo_jpeg(512, 512);
        let soft = blur_image(&jpeg, BlurOptions { sigma_div: 64.0, ..BlurOptions::default() }).unwrap();
        let hard = blur_image(&jpeg, BlurOptions { sigma_div: 8.0, ..BlurOptions::default() }).unwrap();
        // 更强的模糊抹掉更多细节, 产物通常更小
        assert!(
            hard.len() < soft.len(),
            "div=8 (更模糊) 产物应更小: {} vs {}",
            hard.len(),
            soft.len()
        );
    }

    #[test]
    fn accepts_png_and_webp_input() {
        let png = photo_jpeg(64, 64); // 经 img2jpeg 无关, 直接转 PNG
        let img = image::load_from_memory(&png).unwrap();
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img.to_rgb8())
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let png = buf.into_inner();
        let out = blur_image(&png, BlurOptions::default()).unwrap();
        assert_eq!(&out[8..12], b"WEBP");
    }

    #[test]
    fn rejects_non_image_and_bad_args() {
        let err = blur_image(b"not an image", BlurOptions::default()).unwrap_err();
        assert!(matches!(err, CodecError::UnsupportedTranscode { .. }));
        let jpeg = photo_jpeg(64, 64);
        let err = blur_image(&jpeg, BlurOptions { sigma_div: 0.0, ..BlurOptions::default() }).unwrap_err();
        assert!(matches!(err, CodecError::InvalidArg(_)));
        let err = blur_image(&jpeg, BlurOptions { sigma_div: -1.0, ..BlurOptions::default() }).unwrap_err();
        assert!(matches!(err, CodecError::InvalidArg(_)));
    }

    #[test]
    fn pixelate_mode_works() {
        let jpeg = photo_jpeg(600, 900);
        let out = blur_image(
            &jpeg,
            BlurOptions { mode: BlurMode::Pixelate, sigma_div: 24.0, ..BlurOptions::default() },
        )
        .unwrap();
        assert_eq!(&out[8..12], b"WEBP");
        let decoded = image::load_from_memory(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (600, 900), "像素化后分辨率不变");
        // 高频能量应显著下降 (与高斯同判据)
        let src = image::load_from_memory(&jpeg).unwrap().to_luma8();
        let got = image::load_from_memory(&out).unwrap().to_luma8();
        let hf = |img: &image::ImageBuffer<image::Luma<u8>, Vec<u8>>| -> i64 {
            let mut s = 0i64;
            for y in 0..900 {
                for x in 1..600 {
                    s += i32::from(img.get_pixel(x, y)[0])
                        .abs_diff(i32::from(img.get_pixel(x - 1, y)[0])) as i64;
                }
            }
            s
        };
        assert!(hf(&got) * 4 < hf(&src), "像素化后高频能量应显著下降");
    }

    #[test]
    fn pixelate_bigger_d_blurs_harder() {
        let jpeg = photo_jpeg(512, 512);
        let d8 = blur_image(
            &jpeg,
            BlurOptions { mode: BlurMode::Pixelate, sigma_div: 8.0, ..BlurOptions::default() },
        )
        .unwrap();
        let d32 = blur_image(
            &jpeg,
            BlurOptions { mode: BlurMode::Pixelate, sigma_div: 32.0, ..BlurOptions::default() },
        )
        .unwrap();
        assert!(
            d32.len() < d8.len(),
            "d 越大越糊, 产物应越小: {} vs {}",
            d32.len(),
            d8.len()
        );
    }

    #[test]
    fn pixelate_small_image_never_zero_size() {
        // 8x6 图 d=24: 缩后四舍五入到 0 会被钳到 1px, 不能崩
        let jpeg = photo_jpeg(8, 6);
        let out = blur_image(
            &jpeg,
            BlurOptions { mode: BlurMode::Pixelate, sigma_div: 24.0, ..BlurOptions::default() },
        )
        .unwrap();
        let decoded = image::load_from_memory(&out).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (8, 6));
    }

    /// 横向相邻像素差之和: 越大说明残留细节越多。
    fn detail_energy(bytes: &[u8]) -> i64 {
        let img = image::load_from_memory(bytes).unwrap().to_luma8();
        let (w, h) = (img.width(), img.height());
        let mut s = 0i64;
        for y in 0..h {
            for x in 1..w {
                s += i32::from(img.get_pixel(x, y)[0])
                    .abs_diff(i32::from(img.get_pixel(x - 1, y)[0])) as i64;
            }
        }
        s
    }

    #[test]
    fn pixelate_gaussian_hides_more_than_pixelate_alone() {
        let jpeg = photo_jpeg(640, 480);
        let opts = BlurOptions { sigma_div: 16.0, ..BlurOptions::default() };
        let pixelate =
            blur_image(&jpeg, BlurOptions { mode: BlurMode::Pixelate, ..opts }).unwrap();
        let combined =
            blur_image(
                &jpeg,
                BlurOptions { mode: BlurMode::PixelateGaussian, sigma: Some(24.0), ..opts },
            )
            .unwrap();
        assert_eq!(&combined[8..12], b"WEBP");
        let decoded = image::load_from_memory(&combined).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (640, 480), "组合模式分辨率不变");
        let (a, b) = (detail_energy(&pixelate), detail_energy(&combined));
        assert!(b < a, "叠加高斯应抹掉块状边缘: {} -> {}", a, b);
    }

    #[test]
    fn absolute_sigma_blurs_harder_than_small_sigma() {
        let jpeg = photo_jpeg(480, 480);
        let opts = BlurOptions { sigma: Some(4.0), ..BlurOptions::default() };
        let soft = blur_image(&jpeg, opts).unwrap();
        let hard = blur_image(&jpeg, BlurOptions { sigma: Some(48.0), ..opts }).unwrap();
        let (a, b) = (detail_energy(&soft), detail_energy(&hard));
        assert!(b < a, "绝对 sigma 越大越糊: {} -> {}", a, b);
    }

    #[test]
    fn rejects_bad_sigma() {
        let jpeg = photo_jpeg(64, 64);
        for s in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let err = blur_image(
                &jpeg,
                BlurOptions { sigma: Some(s), ..BlurOptions::default() },
            )
            .unwrap_err();
            assert!(matches!(err, CodecError::InvalidArg(_)), "sigma={s} 应被拒绝");
        }
    }
}
