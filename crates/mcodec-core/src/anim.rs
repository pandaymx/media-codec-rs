//! Animated image transcoding: `GIF` / `APNG` → animated `WebP` (per-frame + `libwebpmux`).
//!
//! Supports proportional SIMD downscaling, consecutive duplicate frame merging (`dedup_frames`),
//! and frame-rate capping (`max_fps`) with merged frame durations.

use std::io::Cursor;

use image::ImageDecoder;
#[cfg(feature = "native")]
use image::{AnimationDecoder, Frame, RgbaImage};

#[cfg(feature = "native")]
use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// Animated image transcoding options.
#[derive(Copy, Clone, Debug)]
pub struct AnimTranscodeOptions {
    /// Per-frame lossy encoding quality `0..=100` (default: 70).
    pub quality: f32,
    /// Lossless animated WebP encoding (default: `false`).
    pub lossless: bool,
    /// Maximum longest-edge dimension applied uniformly to all frames (never upscales).
    pub max_side: Option<u32>,
    /// Optional frame-rate ceiling (`(0.0, 120.0]`); dropped frames merge their duration into the previous frame.
    pub max_fps: Option<f32>,
    /// Merge consecutive pixel-identical frames by summing their durations (default: `true`).
    pub dedup_frames: bool,
}

impl Default for AnimTranscodeOptions {
    fn default() -> Self {
        Self {
            quality: 70.0,
            lossless: false,
            max_side: None,
            max_fps: None,
            dedup_frames: true,
        }
    }
}

/// Returns `true` if `data` is a PNG file carrying an APNG animation control (`acTL`) chunk.
pub fn is_animated_png(data: &[u8]) -> bool {
    if sniff(data) != MediaKind::Png {
        return false;
    }
    image::codecs::png::PngDecoder::new(Cursor::new(data))
        .and_then(|d| d.is_apng())
        .unwrap_or(false)
}

#[cfg(feature = "native")]
/// Returns `true` if `data` is a supported animated input (`GIF` or `APNG`).
pub fn can_transcode_anim(data: &[u8]) -> bool {
    matches!(sniff(data), MediaKind::Gif) || is_animated_png(data)
}

#[cfg(feature = "native")]
/// Unified animated transcoding entrypoint (`GIF` or `APNG` → animated `WebP`).
pub fn transcode_anim_to_webp(data: &[u8], opts: AnimTranscodeOptions) -> Result<Vec<u8>> {
    match sniff(data) {
        MediaKind::Gif => transcode_gif_to_webp(data, opts),
        MediaKind::Png if is_animated_png(data) => transcode_apng_to_webp(data, opts),
        other => Err(CodecError::UnsupportedTranscode {
            from: other,
            detail: "动图转码仅支持 GIF 或 APNG 源",
        }),
    }
}

#[cfg(feature = "native")]
/// `GIF` → animated `WebP`.
pub fn transcode_gif_to_webp(data: &[u8], opts: AnimTranscodeOptions) -> Result<Vec<u8>> {
    let kind = sniff(data);
    if !matches!(kind, MediaKind::Gif) {
        return Err(CodecError::UnsupportedTranscode {
            from: kind,
            detail: "GIF 转码仅支持 GIF 源",
        });
    }

    let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(data))
        .map_err(|e| CodecError::Backend(format!("GIF 解码失败: {e}")))?;
    let (src_w, src_h) = decoder.dimensions();
    if src_w == 0 || src_h == 0 {
        return Err(CodecError::Backend("GIF 尺寸为 0".into()));
    }

    encode_anim_frames_to_webp(src_w, src_h, decoder.into_frames(), opts, "GIF")
}

#[cfg(feature = "native")]
/// `APNG` → animated `WebP`.
pub fn transcode_apng_to_webp(data: &[u8], opts: AnimTranscodeOptions) -> Result<Vec<u8>> {
    let kind = sniff(data);
    if kind != MediaKind::Png {
        return Err(CodecError::UnsupportedTranscode {
            from: kind,
            detail: "APNG 转码仅支持 PNG/APNG 源",
        });
    }
    let decoder = image::codecs::png::PngDecoder::new(Cursor::new(data))
        .map_err(|e| CodecError::Backend(format!("APNG 解码失败: {e}")))?;
    let is_apng = decoder
        .is_apng()
        .map_err(|e| CodecError::Backend(format!("解析 APNG 元信息失败: {e}")))?;
    if !is_apng {
        return Err(CodecError::UnsupportedTranscode {
            from: kind,
            detail: "输入是静态 PNG 而非 APNG 动图",
        });
    }
    let (src_w, src_h) = decoder.dimensions();
    if src_w == 0 || src_h == 0 {
        return Err(CodecError::Backend("APNG 尺寸为 0".into()));
    }
    let apng = decoder
        .apng()
        .map_err(|e| CodecError::Backend(format!("初始化 APNG 解码器失败: {e}")))?;

    encode_anim_frames_to_webp(src_w, src_h, apng.into_frames(), opts, "APNG")
}

#[cfg(feature = "native")]
fn encode_anim_frames_to_webp(
    src_w: u32,
    src_h: u32,
    frames: image::Frames<'_>,
    opts: AnimTranscodeOptions,
    label: &str,
) -> Result<Vec<u8>> {
    if opts.max_side == Some(0) {
        return Err(CodecError::InvalidArg("max_side 不能为 0"));
    }
    if let Some(fps) = opts.max_fps {
        if !fps.is_finite() || fps <= 0.0 || fps > 120.0 {
            return Err(CodecError::InvalidArg("max_fps must be within (0, 120]"));
        }
    }
    let (dst_w, dst_h) = match opts.max_side {
        Some(max_side) => crate::resize::fit_max_side(src_w, src_h, max_side),
        None => (src_w, src_h),
    };
    let min_interval_ms = opts
        .max_fps
        .map(|fps| (1000.0 / fps).round().max(10.0) as i32);

    // SAFETY: FFI structs are POD numeric fields zero-initialized before libwebp *Init*.
    let mut enc_opts: libwebp_sys::WebPAnimEncoderOptions = unsafe { std::mem::zeroed() };
    unsafe {
        if libwebp_sys::WebPAnimEncoderOptionsInitInternal(
            &mut enc_opts,
            libwebp_sys::WEBP_MUX_ABI_VERSION as i32,
        ) != 1
        {
            return Err(CodecError::Backend("WebPAnimEncoderOptions 初始化失败".into()));
        }
        enc_opts.minimize_size = 1;

        let enc = libwebp_sys::WebPAnimEncoderNewInternal(
            dst_w as i32,
            dst_h as i32,
            &enc_opts,
            libwebp_sys::WEBP_MUX_ABI_VERSION as i32,
        );
        if enc.is_null() {
            return Err(CodecError::Backend("WebPAnimEncoder 创建失败".into()));
        }
        let guard = AnimEncoderGuard { enc };

        let mut config: libwebp_sys::WebPConfig = std::mem::zeroed();
        if libwebp_sys::WebPConfigInitInternal(
            &mut config,
            libwebp_sys::WebPPreset::WEBP_PRESET_DEFAULT,
            opts.quality.clamp(0.0, 100.0),
            libwebp_sys::WEBP_ENCODER_ABI_VERSION as i32,
        ) != 1
        {
            return Err(CodecError::Backend("WebPConfig 初始化失败".into()));
        }
        if opts.lossless {
            config.lossless = 1;
        }

        let mut timestamp_ms = 0i32;
        let mut frame_count = 0usize;
        let mut pending: Option<(RgbaImage, i32)> = None;

        let flush_frame = |rgba: &RgbaImage,
                           delay_ms: i32,
                           ts: &mut i32,
                           cnt: &mut usize|
         -> Result<()> {
            let mut pic: libwebp_sys::WebPPicture = std::mem::zeroed();
            if libwebp_sys::WebPPictureInitInternal(
                &mut pic,
                libwebp_sys::WEBP_ENCODER_ABI_VERSION as i32,
            ) != 1
            {
                return Err(CodecError::Backend("WebPPicture 初始化失败".into()));
            }
            pic.use_argb = 1;
            pic.width = dst_w as i32;
            pic.height = dst_h as i32;

            let stride = (dst_w * 4) as i32;
            if libwebp_sys::WebPPictureImportRGBA(&mut pic, rgba.as_raw().as_ptr(), stride) != 1 {
                libwebp_sys::WebPPictureFree(&mut pic);
                return Err(CodecError::Backend("帧数据导入失败".into()));
            }

            let ok = libwebp_sys::WebPAnimEncoderAdd(guard.enc, &mut pic, *ts, &config);
            libwebp_sys::WebPPictureFree(&mut pic);
            if ok != 1 {
                let err = libwebp_sys::WebPAnimEncoderGetError(guard.enc);
                let msg = if err.is_null() {
                    "WebPAnimEncoderAdd 失败".to_string()
                } else {
                    let cmsg = std::ffi::CStr::from_ptr(err).to_string_lossy();
                    format!("WebPAnimEncoderAdd 失败: {cmsg}")
                };
                return Err(CodecError::Backend(msg));
            }
            *ts += delay_ms;
            *cnt += 1;
            Ok(())
        };

        for frame in frames {
            let frame: Frame =
                frame.map_err(|e| CodecError::Backend(format!("{label} 帧解码失败: {e}")))?;
            let (delay_num, delay_den) = frame.delay().numer_denom_ms();
            let delay_ms = (delay_num / delay_den.max(1)).clamp(10, 60_000) as i32;
            let raw_rgba = frame.buffer();

            let cur_rgba = if (dst_w, dst_h) != (src_w, src_h) {
                crate::resize::resize_rgba(raw_rgba, dst_w, dst_h, false)?
            } else {
                raw_rgba.clone()
            };

            if let Some((prev_rgba, prev_delay)) = pending.as_mut() {
                if opts.dedup_frames && prev_rgba.as_raw() == cur_rgba.as_raw() {
                    *prev_delay = prev_delay.saturating_add(delay_ms);
                    continue;
                }
                if let Some(min_ms) = min_interval_ms {
                    if *prev_delay < min_ms {
                        *prev_delay = prev_delay.saturating_add(delay_ms);
                        continue;
                    }
                }
                let (old_rgba, old_delay) = pending.replace((cur_rgba, delay_ms)).unwrap();
                flush_frame(&old_rgba, old_delay, &mut timestamp_ms, &mut frame_count)?;
            } else {
                pending = Some((cur_rgba, delay_ms));
            }
        }

        if let Some((last_rgba, last_delay)) = pending {
            flush_frame(&last_rgba, last_delay, &mut timestamp_ms, &mut frame_count)?;
        }

        if frame_count == 0 {
            return Err(CodecError::Backend(format!("{label} 不包含任何有效帧")));
        }

        let total = timestamp_ms.max(10);
        if libwebp_sys::WebPAnimEncoderAdd(
            guard.enc,
            std::ptr::null_mut(),
            total,
            std::ptr::null(),
        ) != 1
        {
            return Err(CodecError::Backend("动画收尾失败".into()));
        }

        let mut webp_data = libwebp_sys::WebPData { bytes: std::ptr::null(), size: 0 };
        if libwebp_sys::WebPAnimEncoderAssemble(guard.enc, &mut webp_data) != 1 {
            let err = libwebp_sys::WebPAnimEncoderGetError(guard.enc);
            let msg = if err.is_null() {
                "动画组装失败".to_string()
            } else {
                let cmsg = std::ffi::CStr::from_ptr(err).to_string_lossy();
                format!("动画组装失败: {cmsg}")
            };
            return Err(CodecError::Backend(msg));
        }
        let out = std::slice::from_raw_parts(webp_data.bytes, webp_data.size).to_vec();
        libwebp_sys::WebPFree(webp_data.bytes as *mut core::ffi::c_void);
        drop(guard);

        Ok(out)
    }
}

#[cfg(feature = "native")]
struct AnimEncoderGuard {
    enc: *mut libwebp_sys::WebPAnimEncoder,
}

#[cfg(feature = "native")]
impl Drop for AnimEncoderGuard {
    fn drop(&mut self) {
        if !self.enc.is_null() {
            // SAFETY: enc was allocated by WebPAnimEncoderNewInternal and is freed exactly once.
            unsafe { libwebp_sys::WebPAnimEncoderDelete(self.enc) };
        }
    }
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn count_anmf_chunks(webp: &[u8]) -> usize {
        webp.windows(4).filter(|w| *w == b"ANMF").count()
    }

    fn mock_animated_gif(w: u32, h: u32, frames: u32, delay_ms: u32) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut buf);
            for i in 0..frames {
                let mut img = RgbaImage::new(w, h);
                for (x, y, px) in img.enumerate_pixels_mut() {
                    let band = (x + i * 24) % 256;
                    *px = Rgba([band as u8, (y % 256) as u8, 200 - (band % 200) as u8, 255]);
                }
                encoder
                    .encode_frame(Frame::from_parts(
                        img,
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(delay_ms, 1),
                    ))
                    .unwrap();
            }
        }
        buf.into_inner()
    }

    fn mock_gif_with_duplicates(w: u32, h: u32) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut buf);
            let frame_a = RgbaImage::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, 40, 255]));
            let frame_b = RgbaImage::from_fn(w, h, |x, y| Rgba([255 - x as u8, y as u8, 200, 255]));
            for f in [&frame_a, &frame_a, &frame_a, &frame_b, &frame_b] {
                encoder
                    .encode_frame(Frame::from_parts(
                        f.clone(),
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(50, 1),
                    ))
                    .unwrap();
            }
        }
        buf.into_inner()
    }

    fn mock_apng(w: u32, h: u32, frames: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_animated(frames, 0).unwrap();
            enc.set_frame_delay(1, 10).unwrap();
            let mut writer = enc.write_header().unwrap();
            for i in 0..frames {
                let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                for y in 0..h {
                    for x in 0..w {
                        rgba.push(((x + i * 32) % 256) as u8);
                        rgba.push((y % 256) as u8);
                        rgba.push(((i * 70) % 256) as u8);
                        rgba.push(if x < 8 { 0 } else { 255 });
                    }
                }
                writer.write_image_data(&rgba).unwrap();
            }
        }
        out
    }

    #[test]
    fn gif_to_animated_webp() {
        let gif = mock_animated_gif(256, 256, 4, 100);
        assert_eq!(sniff(&gif), MediaKind::Gif);
        assert!(can_transcode_anim(&gif));

        let webp = transcode_anim_to_webp(&gif, AnimTranscodeOptions::default()).unwrap();
        assert_eq!(&webp[..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        assert!(webp.windows(4).any(|w| w == b"ANMF"));
        assert!(webp.len() < gif.len());
    }

    #[test]
    fn dedup_frames_merges_identical_consecutive_frames() {
        let gif = mock_gif_with_duplicates(64, 64);
        let dedup = transcode_gif_to_webp(
            &gif,
            AnimTranscodeOptions { dedup_frames: true, ..Default::default() },
        )
        .unwrap();
        assert_eq!(count_anmf_chunks(&dedup), 2, "5 frames (A,A,A,B,B) should merge to 2 ANMF");
    }

    #[test]
    fn max_fps_caps_frame_rate_and_rejects_invalid() {
        let gif = mock_animated_gif(64, 64, 10, 50); // 20 fps
        let full = transcode_gif_to_webp(
            &gif,
            AnimTranscodeOptions { max_fps: None, dedup_frames: false, ..Default::default() },
        )
        .unwrap();
        let capped = transcode_gif_to_webp(
            &gif,
            AnimTranscodeOptions { max_fps: Some(5.0), dedup_frames: false, ..Default::default() },
        )
        .unwrap();
        assert!(count_anmf_chunks(&capped) < count_anmf_chunks(&full));

        assert!(transcode_gif_to_webp(
            &gif,
            AnimTranscodeOptions { max_fps: Some(0.0), ..Default::default() },
        )
        .is_err());
        assert!(transcode_gif_to_webp(
            &gif,
            AnimTranscodeOptions { max_fps: Some(200.0), ..Default::default() },
        )
        .is_err());
    }

    #[test]
    fn apng_to_animated_webp() {
        let apng = mock_apng(128, 96, 3);
        assert_eq!(sniff(&apng), MediaKind::Png);
        assert!(is_animated_png(&apng));
        assert!(can_transcode_anim(&apng));

        let webp = transcode_anim_to_webp(&apng, AnimTranscodeOptions::default()).unwrap();
        assert_eq!(&webp[..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        assert!(webp.windows(4).any(|w| w == b"ANMF"));
        assert!(webp.len() < apng.len(), "webp={} vs apng={}", webp.len(), apng.len());

        let decoded = image::load_from_memory(&webp).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (128, 96));

        let scaled = transcode_apng_to_webp(
            &apng,
            AnimTranscodeOptions { max_side: Some(64), ..Default::default() },
        )
        .unwrap();
        let decoded = image::load_from_memory(&scaled).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (64, 48));
    }

    #[test]
    fn animated_webp_first_frame_decodable() {
        let gif = mock_animated_gif(128, 128, 3, 80);
        let webp = transcode_gif_to_webp(&gif, AnimTranscodeOptions::default()).unwrap();
        let decoded = image::load_from_memory(&webp).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (128, 128));
    }

    #[test]
    fn static_png_rejected_as_anim() {
        let png = crate::media::tests::helper_png(64, 64);
        assert!(!is_animated_png(&png));
        assert!(!can_transcode_anim(&png));
        let err = transcode_apng_to_webp(&png, AnimTranscodeOptions::default()).unwrap_err();
        assert!(matches!(err, CodecError::UnsupportedTranscode { .. }));
    }
}
