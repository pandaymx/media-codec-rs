//! C ABI exports for `media-codec-rs` (`mcodec.h`).

use std::os::raw::{c_char, c_int};

use mcodec_core::{AnimTranscodeOptions, Codec, CodecError, OutputFormat, TranscodeOptions};

pub mod err {
    pub const OK: i32 = 0;
    pub const INVALID_ARG: i32 = -1;
    pub const INVALID_CODEC: i32 = -2;
    pub const OUTPUT_TOO_SMALL: i32 = -3;
    pub const CORRUPT: i32 = -4;
    pub const LIMIT_EXCEEDED: i32 = -5;
    pub const UNSUPPORTED_DICT: i32 = -6;
    pub const BACKEND: i32 = -7;
    pub const IO: i32 = -8;
    pub const UNSUPPORTED_TRANSCODE: i32 = -9;
    pub const UNSUPPORTED_MOTION: i32 = -10;
}

pub fn error_code(e: &CodecError) -> i32 {
    match e {
        CodecError::InvalidCodec(_) => err::INVALID_CODEC,
        CodecError::InvalidLevel { .. } | CodecError::InvalidArg(_) => err::INVALID_ARG,
        CodecError::OutputTooSmall { .. } => err::OUTPUT_TOO_SMALL,
        CodecError::Corrupt(_) => err::CORRUPT,
        CodecError::OutputLimitExceeded { .. } => err::LIMIT_EXCEEDED,
        CodecError::UnsupportedDict { .. } => err::UNSUPPORTED_DICT,
        CodecError::UnsupportedTranscode { .. } => err::UNSUPPORTED_TRANSCODE,
        CodecError::UnsupportedMotion { .. } => err::UNSUPPORTED_MOTION,
        CodecError::Backend(_) => err::BACKEND,
        CodecError::Io(_) => err::IO,
    }
}

fn codec_from_id(id: c_int) -> Result<Codec, i32> {
    let id = u8::try_from(id).map_err(|_| err::INVALID_CODEC)?;
    Codec::from_id(id).map_err(|_| err::INVALID_CODEC)
}

unsafe fn write_output(data: &[u8], dst: *mut u8, dst_cap: usize, out_len: *mut usize) -> c_int {
    unsafe {
        if data.len() > dst_cap {
            *out_len = data.len();
            return err::OUTPUT_TOO_SMALL;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
        *out_len = data.len();
        err::OK
    }
}

/// # Safety
/// `dst` and `out_len` must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_compress(
    src: *const u8,
    src_len: usize,
    codec_id: c_int,
    level: c_int,
    dict: *const u8,
    dict_len: usize,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        compress_impl(src, src_len, codec_id, level, dict, dict_len, dst, dst_cap, out_len, false)
    }
}

/// # Safety
/// `dst` and `out_len` must be valid writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_compress_auto(
    src: *const u8,
    src_len: usize,
    _codec_id: c_int,
    level: c_int,
    dict: *const u8,
    dict_len: usize,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        compress_impl(src, src_len, 1, level, dict, dict_len, dst, dst_cap, out_len, true)
    }
}

/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_decompress(
    src: *const u8,
    src_len: usize,
    dict: *const u8,
    dict_len: usize,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() {
            return err::INVALID_ARG;
        }
        let src_slice = if src_len == 0 { &[][..] } else { std::slice::from_raw_parts(src, src_len) };
        let dict_slice = if dict.is_null() || dict_len == 0 {
            None
        } else {
            Some(std::slice::from_raw_parts(dict, dict_len))
        };
        let h = match mcodec_core::frame::parse_header(src_slice) {
            Ok(h) => h,
            Err(e) => return error_code(&e),
        };
        let need = h.orig_len.min(usize::MAX as u64) as usize;
        if need > dst_cap {
            *out_len = need;
            return err::OUTPUT_TOO_SMALL;
        }
        match mcodec_core::decompress(src_slice, dict_slice) {
            Ok(out) => write_output(&out, dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

/// # Safety
/// `src` and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_original_len(
    src: *const u8,
    src_len: usize,
    out_len: *mut u64,
) -> c_int {
    unsafe {
        if src.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        match mcodec_core::original_len(src_slice) {
            Ok(len) => {
                *out_len = len;
                err::OK
            }
            Err(e) => error_code(&e),
        }
    }
}

/// # Safety
/// `out_kind`/`out_compressible` may be null individually.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_sniff(
    src: *const u8,
    src_len: usize,
    out_kind: *mut c_int,
    out_compressible: *mut c_int,
) -> c_int {
    unsafe {
        if src.is_null() || (out_kind.is_null() && out_compressible.is_null()) {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        let kind = mcodec_core::sniff(src_slice);
        if !out_kind.is_null() {
            *out_kind = kind as i32;
        }
        if !out_compressible.is_null() {
            *out_compressible = if kind.is_incompressible() { 0 } else { 1 };
        }
        err::OK
    }
}

/// # Safety
/// `out_bound` must be a valid writable pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_compress_bound(
    codec_id: c_int,
    src_len: usize,
    out_bound: *mut usize,
) -> c_int {
    unsafe {
        if out_bound.is_null() {
            return err::INVALID_ARG;
        }
        let codec = match codec_from_id(codec_id) {
            Ok(c) => c,
            Err(code) => return code,
        };
        *out_bound = mcodec_core::compress_bound(codec, src_len);
        err::OK
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mcodec_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
}

/// Transcode/optimize a static image (`PNG`/`JPEG`/`WebP`) to `WebP`/`AVIF`/`JPEG`/`PNG`.
///
/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_transcode_image(
    src: *const u8,
    src_len: usize,
    format: c_int,
    quality: f32,
    lossless: c_int,
    max_side: u32,
    target_kb: u32,
    auto_orient: c_int,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let fmt_id = match u8::try_from(format) {
            Ok(id) => id,
            Err(_) => return err::INVALID_CODEC,
        };
        let fmt = match OutputFormat::from_id(fmt_id) {
            Ok(f) => f,
            Err(e) => return error_code(&e),
        };
        let src_slice = std::slice::from_raw_parts(src, src_len);
        let opts = TranscodeOptions {
            format: fmt,
            quality,
            lossless: lossless != 0,
            max_side: if max_side == 0 { None } else { Some(max_side) },
            target_kb: if target_kb == 0 { None } else { Some(target_kb) },
            auto_orient: auto_orient != 0,
            ..TranscodeOptions::default()
        };
        match mcodec_core::transcode_image(src_slice, opts) {
            Ok(out) => write_output(&out, dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_transcode_image_ex(
    src: *const u8,
    src_len: usize,
    format: c_int,
    quality: f32,
    lossless: c_int,
    max_side: u32,
    target_kb: u32,
    auto_orient: c_int,
    convert_icc: c_int,
    min_ssim: f32,
    png_colors: u16,
    png_dither: f32,
    avif_speed: u8,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let fmt_id = match u8::try_from(format) {
            Ok(id) => id,
            Err(_) => return err::INVALID_CODEC,
        };
        let fmt = match OutputFormat::from_id(fmt_id) {
            Ok(f) => f,
            Err(e) => return error_code(&e),
        };
        let src_slice = std::slice::from_raw_parts(src, src_len);
        let opts = TranscodeOptions {
            format: fmt,
            quality,
            lossless: lossless != 0,
            max_side: if max_side == 0 { None } else { Some(max_side) },
            target_kb: if target_kb == 0 { None } else { Some(target_kb) },
            auto_orient: auto_orient != 0,
            convert_icc_to_srgb: convert_icc != 0,
            avif_speed: if avif_speed == 0 { 6 } else { avif_speed },
            png_colors: if png_colors == 0 { 256 } else { png_colors },
            png_dither,
            min_ssim: if min_ssim > 0.0 { Some(min_ssim) } else { None },
            ..TranscodeOptions::default()
        };
        match mcodec_core::transcode_image(src_slice, opts) {
            Ok(out) => write_output(&out, dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

/// Transcode animated `GIF` or `APNG` into animated `WebP`.
///
/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_transcode_anim_to_webp(
    src: *const u8,
    src_len: usize,
    quality: f32,
    lossless: c_int,
    max_side: u32,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        mcodec_transcode_anim_to_webp_ex(
            src, src_len, quality, lossless, max_side, 0.0, dst, dst_cap, out_len,
        )
    }
}

/// Extended animated `GIF`/`APNG` → animated `WebP` transcoding with optional FPS cap.
///
/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_transcode_anim_to_webp_ex(
    src: *const u8,
    src_len: usize,
    quality: f32,
    lossless: c_int,
    max_side: u32,
    max_fps: f32,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        let opts = AnimTranscodeOptions {
            quality,
            lossless: lossless != 0,
            max_side: if max_side == 0 { None } else { Some(max_side) },
            max_fps: if max_fps > 0.0 { Some(max_fps) } else { None },
            dedup_frames: true,
        };
        match mcodec_core::transcode_anim_to_webp(src_slice, opts) {
            Ok(out) => write_output(&out, dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct McFocalPoint {
    pub focus_x: f32,
    pub focus_y: f32,
    pub is_portrait_subject: i32,
    pub confidence: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct McCropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub bias_x: f32,
    pub bias_y: f32,
}

/// Extract smart visual focal point from an encoded image.
///
/// # Safety
/// `src` and `out_focal` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_extract_focal_point(
    src: *const u8,
    src_len: usize,
    out_focal: *mut McFocalPoint,
) -> c_int {
    unsafe {
        if src.is_null() || out_focal.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        match mcodec_core::extract_focal_point(src_slice) {
            Ok(f) => {
                *out_focal = McFocalPoint {
                    focus_x: f.focus_x,
                    focus_y: f.focus_y,
                    is_portrait_subject: if f.is_portrait_subject { 1 } else { 0 },
                    confidence: f.confidence,
                };
                err::OK
            }
            Err(e) => error_code(&e),
        }
    }
}

/// Smart-crop an image to `aspect_ratio` (`width / height`) and encode into `format`.
///
/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers (`out_rect` may be null).
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_smart_crop_image(
    src: *const u8,
    src_len: usize,
    aspect_ratio: f32,
    format: c_int,
    quality: f32,
    lossless: c_int,
    max_side: u32,
    target_kb: u32,
    out_rect: *mut McCropRect,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let fmt_id = match u8::try_from(format) {
            Ok(id) => id,
            Err(_) => return err::INVALID_CODEC,
        };
        let fmt = match OutputFormat::from_id(fmt_id) {
            Ok(f) => f,
            Err(e) => return error_code(&e),
        };
        let src_slice = std::slice::from_raw_parts(src, src_len);
        let opts = TranscodeOptions {
            format: fmt,
            quality,
            lossless: lossless != 0,
            max_side: if max_side == 0 { None } else { Some(max_side) },
            target_kb: if target_kb == 0 { None } else { Some(target_kb) },
            ..TranscodeOptions::default()
        };
        match mcodec_core::smart_crop_image(src_slice, aspect_ratio, opts) {
            Ok((bytes, _focal, rect)) => {
                let rc = write_output(&bytes, dst, dst_cap, out_len);
                if rc == err::OK && !out_rect.is_null() {
                    *out_rect = McCropRect {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        bias_x: rect.bias_x,
                        bias_y: rect.bias_y,
                    };
                }
                rc
            }
            Err(e) => error_code(&e),
        }
    }
}

/// Compute perceptual `SSIMULACRA2` score between two encoded images.
///
/// # Safety
/// `ref_src`, `cand_src`, and `out_score` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_perceptual_score(
    ref_src: *const u8,
    ref_len: usize,
    cand_src: *const u8,
    cand_len: usize,
    out_score: *mut f64,
) -> c_int {
    unsafe {
        if ref_src.is_null()
            || cand_src.is_null()
            || out_score.is_null()
            || ref_len == 0
            || cand_len == 0
        {
            return err::INVALID_ARG;
        }
        let r = std::slice::from_raw_parts(ref_src, ref_len);
        let c = std::slice::from_raw_parts(cand_src, cand_len);
        match mcodec_core::perceptual_score_bytes(r, c) {
            Ok(s) => {
                *out_score = s;
                err::OK
            }
            Err(e) => error_code(&e),
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct McPalette {
    pub dominant_argb: u32,
    pub header_wash_hue: f32,
    pub wash_top_argb: u32,
    pub wash_mid_argb: u32,
    pub contrast_argb: u32,
    pub content_text_argb: u32,
}

/// # Safety
/// `src` and `out_palette` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_extract_palette(
    src: *const u8,
    src_len: usize,
    out_palette: *mut McPalette,
) -> c_int {
    unsafe {
        if src.is_null() || out_palette.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        match mcodec_core::extract_palette(src_slice) {
            Ok(p) => {
                *out_palette = McPalette {
                    dominant_argb: p.dominant_argb,
                    header_wash_hue: p.header_wash_hue,
                    wash_top_argb: p.wash_top_argb,
                    wash_mid_argb: p.wash_mid_argb,
                    contrast_argb: p.contrast_argb,
                    content_text_argb: p.content_text_argb,
                };
                err::OK
            }
            Err(e) => error_code(&e),
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mcodec_color_to_contrast(
    argb: u32,
    hue_offset: f32,
    contrast_factor: f32,
) -> u32 {
    mcodec_core::color_to_contrast(argb, hue_offset, contrast_factor)
}

/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_encode_thumbhash(
    src: *const u8,
    src_len: usize,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        match mcodec_core::encode_thumbhash(src_slice) {
            Ok(hash) => write_output(&hash, dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

/// # Safety
/// `hash`, `dst`, and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_decode_thumbhash_to_webp(
    hash: *const u8,
    hash_len: usize,
    quality: f32,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if hash.is_null() || dst.is_null() || out_len.is_null() || hash_len == 0 {
            return err::INVALID_ARG;
        }
        let hash_slice = std::slice::from_raw_parts(hash, hash_len);
        match mcodec_core::decode_thumbhash_to_webp(hash_slice, quality) {
            Ok(webp) => write_output(&webp, dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct McPerceptualHash {
    pub dhash: u64,
    pub phash: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct McTrimRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub trimmed: i32,
}

/// Compute 64-bit `dHash` and `pHash` for an encoded image.
///
/// # Safety
/// `src` and `out_hash` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_perceptual_hash(
    src: *const u8,
    src_len: usize,
    out_hash: *mut McPerceptualHash,
) -> c_int {
    unsafe {
        if src.is_null() || out_hash.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        match mcodec_core::hash_image_bytes(src_slice) {
            Ok(h) => {
                *out_hash = McPerceptualHash {
                    dhash: h.dhash,
                    phash: h.phash,
                };
                err::OK
            }
            Err(e) => error_code(&e),
        }
    }
}

/// Compute Hamming distance between two 64-bit perceptual hashes.
#[unsafe(no_mangle)]
pub extern "C" fn mcodec_hamming_distance(a: u64, b: u64) -> u32 {
    mcodec_core::hamming_distance(a, b)
}

/// Inspect image metadata, ICC, EXIF/GPS, and privacy risks, writing UTF-8 JSON to `dst`.
///
/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_inspect_metadata_json(
    src: *const u8,
    src_len: usize,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let src_slice = std::slice::from_raw_parts(src, src_len);
        match mcodec_core::inspect_metadata_json(src_slice) {
            Ok(json) => write_output(json.as_bytes(), dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

/// Trim uniform or transparent outer borders within `fuzz` and encode into `format`.
///
/// # Safety
/// `src`, `dst`, and `out_len` must be valid pointers (`out_rect` may be null).
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mcodec_trim_image(
    src: *const u8,
    src_len: usize,
    fuzz: u8,
    format: c_int,
    quality: f32,
    lossless: c_int,
    max_side: u32,
    out_rect: *mut McTrimRect,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() || src_len == 0 {
            return err::INVALID_ARG;
        }
        let fmt_id = match u8::try_from(format) {
            Ok(id) => id,
            Err(_) => return err::INVALID_CODEC,
        };
        let fmt = match OutputFormat::from_id(fmt_id) {
            Ok(f) => f,
            Err(e) => return error_code(&e),
        };
        let src_slice = std::slice::from_raw_parts(src, src_len);
        let opts = TranscodeOptions {
            format: fmt,
            quality,
            lossless: lossless != 0,
            max_side: if max_side == 0 { None } else { Some(max_side) },
            ..TranscodeOptions::default()
        };
        match mcodec_core::trim_image(src_slice, fuzz, opts) {
            Ok((bytes, rect)) => {
                let rc = write_output(&bytes, dst, dst_cap, out_len);
                if rc == err::OK && !out_rect.is_null() {
                    *out_rect = McTrimRect {
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                        trimmed: if rect.trimmed { 1 } else { 0 },
                    };
                }
                rc
            }
            Err(e) => error_code(&e),
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn compress_impl(
    src: *const u8,
    src_len: usize,
    codec_id: c_int,
    level: c_int,
    dict: *const u8,
    dict_len: usize,
    dst: *mut u8,
    dst_cap: usize,
    out_len: *mut usize,
    auto: bool,
) -> c_int {
    unsafe {
        if src.is_null() || dst.is_null() || out_len.is_null() {
            return err::INVALID_ARG;
        }
        let codec = match codec_from_id(codec_id) {
            Ok(c) => c,
            Err(code) => return code,
        };
        let level = match u8::try_from(level) {
            Ok(l) => l,
            Err(_) => return err::INVALID_ARG,
        };
        let src_slice = if src_len == 0 { &[][..] } else { std::slice::from_raw_parts(src, src_len) };
        let dict_slice = if dict.is_null() || dict_len == 0 {
            None
        } else {
            Some(std::slice::from_raw_parts(dict, dict_len))
        };
        let r = if auto {
            mcodec_core::compress_auto(level, src_slice, dict_slice)
        } else {
            mcodec_core::compress(codec, level, src_slice, dict_slice)
        };
        match r {
            Ok(out) => write_output(&out, dst, dst_cap, out_len),
            Err(e) => error_code(&e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_webp() -> Vec<u8> {
        let mut rgba = vec![0u8; 48 * 32 * 4];
        for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = ((i * 7) % 256) as u8;
            px[1] = 180;
            px[2] = ((i * 13) % 256) as u8;
            px[3] = 255;
        }
        let hash = mcodec_core::encode_thumbhash_rgba(48, 32, &rgba).unwrap();
        mcodec_core::decode_thumbhash_to_webp(&hash, 90.0).unwrap()
    }

    #[test]
    fn ffi_roundtrip() {
        let text = b"mcodec ffi roundtrip payload ".repeat(400);
        let mut dst = vec![0u8; mcodec_core::compress_bound(Codec::Zstd, text.len())];
        let mut out_len = 0usize;
        let rc = unsafe {
            mcodec_compress(
                text.as_ptr(),
                text.len(),
                1,
                6,
                std::ptr::null(),
                0,
                dst.as_mut_ptr(),
                dst.len(),
                &mut out_len,
            )
        };
        assert_eq!(rc, err::OK);
        dst.truncate(out_len);

        let mut orig_len = 0u64;
        assert_eq!(unsafe { mcodec_original_len(dst.as_ptr(), dst.len(), &mut orig_len) }, err::OK);
        assert_eq!(orig_len as usize, text.len());

        let mut back = vec![0u8; orig_len as usize];
        let mut back_len = 0usize;
        let rc = unsafe {
            mcodec_decompress(
                dst.as_ptr(),
                dst.len(),
                std::ptr::null(),
                0,
                back.as_mut_ptr(),
                back.len(),
                &mut back_len,
            )
        };
        assert_eq!(rc, err::OK);
        back.truncate(back_len);
        assert_eq!(back, text);
    }

    #[test]
    fn ffi_sniff_and_null_safety() {
        let jpeg = [0xFFu8, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0];
        let mut kind = -1;
        let mut compressible = -1;
        assert_eq!(
            unsafe { mcodec_sniff(jpeg.as_ptr(), jpeg.len(), &mut kind, &mut compressible) },
            err::OK
        );
        assert_eq!(kind, 1);
        assert_eq!(compressible, 0);

        let mut out = 0usize;
        assert_eq!(
            unsafe {
                mcodec_compress(
                    std::ptr::null(),
                    8,
                    1,
                    6,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut out,
                )
            },
            err::INVALID_ARG
        );
    }

    #[test]
    fn ffi_transcode_image_formats() {
        let img = sample_webp();
        let mut out = vec![0u8; 64 * 1024];
        for fmt in [0, 2, 3] {
            let mut out_len = 0usize;
            let rc = unsafe {
                mcodec_transcode_image(
                    img.as_ptr(),
                    img.len(),
                    fmt,
                    75.0,
                    0,
                    0,
                    0,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut out_len,
                )
            };
            assert_eq!(rc, err::OK, "fmt={fmt} failed with {rc}");
            assert!(out_len > 12);
        }
    }

    #[test]
    fn ffi_palette_and_thumbhash() {
        let img = sample_webp();
        let mut pal = McPalette::default();
        assert_eq!(unsafe { mcodec_extract_palette(img.as_ptr(), img.len(), &mut pal) }, err::OK);
        assert_ne!(pal.dominant_argb, 0);
        assert_eq!(mcodec_color_to_contrast(pal.dominant_argb, 35.0, 1.0), pal.contrast_argb);

        let mut th_buf = [0u8; 64];
        let mut th_len = 0usize;
        assert_eq!(
            unsafe {
                mcodec_encode_thumbhash(
                    img.as_ptr(),
                    img.len(),
                    th_buf.as_mut_ptr(),
                    th_buf.len(),
                    &mut th_len,
                )
            },
            err::OK
        );
        assert!((18..=36).contains(&th_len));

        let mut webp_buf = vec![0u8; 4096];
        let mut webp_len = 0usize;
        assert_eq!(
            unsafe {
                mcodec_decode_thumbhash_to_webp(
                    th_buf.as_ptr(),
                    th_len,
                    80.0,
                    webp_buf.as_mut_ptr(),
                    webp_buf.len(),
                    &mut webp_len,
                )
            },
            err::OK
        );
        assert_eq!(&webp_buf[8..12], b"WEBP");
    }

    #[test]
    fn ffi_v110_brotli_ex_crop_and_score() {
        let text = b"media-codec-rs brotli ffi payload ".repeat(200);
        let mut dst = vec![0u8; mcodec_core::compress_bound(Codec::Brotli, text.len())];
        let mut out_len = 0usize;
        assert_eq!(
            unsafe {
                mcodec_compress(
                    text.as_ptr(),
                    text.len(),
                    4,
                    6,
                    std::ptr::null(),
                    0,
                    dst.as_mut_ptr(),
                    dst.len(),
                    &mut out_len,
                )
            },
            err::OK
        );
        dst.truncate(out_len);
        let mut back = vec![0u8; text.len()];
        let mut back_len = 0usize;
        assert_eq!(
            unsafe {
                mcodec_decompress(
                    dst.as_ptr(),
                    dst.len(),
                    std::ptr::null(),
                    0,
                    back.as_mut_ptr(),
                    back.len(),
                    &mut back_len,
                )
            },
            err::OK
        );
        assert_eq!(&back[..back_len], text.as_slice());

        let img = sample_webp();
        let mut out = vec![0u8; 64 * 1024];
        let mut enc_len = 0usize;
        assert_eq!(
            unsafe {
                mcodec_transcode_image_ex(
                    img.as_ptr(),
                    img.len(),
                    2, // JPEG
                    80.0,
                    0,
                    0,
                    0,
                    1,
                    1,
                    70.0,
                    256,
                    0.75,
                    6,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut enc_len,
                )
            },
            err::OK
        );

        let mut score = 0.0f64;
        assert_eq!(
            unsafe {
                mcodec_perceptual_score(
                    img.as_ptr(),
                    img.len(),
                    out.as_ptr(),
                    enc_len,
                    &mut score,
                )
            },
            err::OK
        );
        assert!(score > 65.0, "score={score}");

        let mut focal = McFocalPoint::default();
        assert_eq!(
            unsafe { mcodec_extract_focal_point(img.as_ptr(), img.len(), &mut focal) },
            err::OK
        );
        assert!((0.0..=1.0).contains(&focal.focus_x));

        let mut rect = McCropRect::default();
        let mut crop_len = 0usize;
        assert_eq!(
            unsafe {
                mcodec_smart_crop_image(
                    img.as_ptr(),
                    img.len(),
                    1.0,
                    0,
                    80.0,
                    0,
                    32,
                    0,
                    &mut rect,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut crop_len,
                )
            },
            err::OK
        );
        assert_eq!(rect.width, rect.height);
        assert!(crop_len > 12);
    }

    #[test]
    fn ffi_v120_phash_meta_and_trim() {
        let img = sample_webp();
        let mut ph = McPerceptualHash::default();
        assert_eq!(unsafe { mcodec_perceptual_hash(img.as_ptr(), img.len(), &mut ph) }, err::OK);
        assert_eq!(mcodec_hamming_distance(ph.phash, ph.phash), 0);
        assert_eq!(mcodec_hamming_distance(0b1010, 0b0101), 4);

        let mut json_buf = vec![0u8; 8192];
        let mut json_len = 0usize;
        assert_eq!(
            unsafe {
                mcodec_inspect_metadata_json(
                    img.as_ptr(),
                    img.len(),
                    json_buf.as_mut_ptr(),
                    json_buf.len(),
                    &mut json_len,
                )
            },
            err::OK
        );
        let json_str = std::str::from_utf8(&json_buf[..json_len]).unwrap();
        assert!(json_str.contains("\"has_privacy_risk\":false"));

        let mut out = vec![0u8; 64 * 1024];
        let mut out_len = 0usize;
        let mut rect = McTrimRect::default();
        assert_eq!(
            unsafe {
                mcodec_trim_image(
                    img.as_ptr(),
                    img.len(),
                    4,
                    2, // JPEG
                    80.0,
                    0,
                    0,
                    &mut rect,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut out_len,
                )
            },
            err::OK
        );
        assert!(out_len > 12);
        assert_eq!(rect.width, 32);
    }
}
