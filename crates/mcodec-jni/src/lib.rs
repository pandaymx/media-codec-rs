//! JNI bindings for `io.github.pandaymx.mediacodec.MediaCodec`.

use jni::{
    objects::{JByteArray, JClass, JFloatArray, JIntArray, JLongArray, JString},
    sys::{jboolean, jbyte, jdouble, jfloat, jint, jlong, JNI_TRUE},
    JNIEnv,
};

use mcodec_core::{AnimTranscodeOptions, Codec, OutputFormat, TranscodeOptions};

fn null_array<'local>() -> JByteArray<'local> {
    unsafe { JByteArray::from_raw(std::ptr::null_mut()) }
}

fn null_int_array<'local>() -> JIntArray<'local> {
    unsafe { JIntArray::from_raw(std::ptr::null_mut()) }
}

fn io_err(env: &mut JNIEnv, msg: String) {
    let _ = env.throw_new("java/io/IOException", &msg);
}

fn arg_err(env: &mut JNIEnv, msg: &str) {
    let _ = env.throw_new("java/lang/IllegalArgumentException", msg);
}

fn to_bytes(env: &mut JNIEnv, arr: &JByteArray, arg_name: &str) -> Option<Vec<u8>> {
    if arr.is_null() {
        arg_err(env, &format!("{arg_name} must not be null"));
        return None;
    }
    match env.convert_byte_array(arr) {
        Ok(v) => Some(v),
        Err(e) => {
            io_err(env, format!("failed to read {arg_name}: {e}"));
            None
        }
    }
}

fn to_java_bytes<'local>(env: &mut JNIEnv<'local>, data: &[u8]) -> JByteArray<'local> {
    let created = (|| -> jni::errors::Result<JByteArray> {
        let arr = env.new_byte_array(data.len() as i32)?;
        let as_i8 =
            unsafe { std::slice::from_raw_parts(data.as_ptr() as *const jbyte, data.len()) };
        env.set_byte_array_region(&arr, 0, as_i8)?;
        Ok(arr)
    })();
    match created {
        Ok(arr) => arr,
        Err(e) => {
            io_err(env, format!("failed to allocate byte[]: {e}"));
            null_array()
        }
    }
}

fn codec_from_jint(env: &mut JNIEnv, codec: jint) -> Option<Codec> {
    match u8::try_from(codec).ok().and_then(|id| Codec::from_id(id).ok()) {
        Some(c) => Some(c),
        None => {
            arg_err(env, &format!("invalid codec id: {codec} (expected 0..4)"));
            None
        }
    }
}

fn level_to_u8(env: &mut JNIEnv, level: jint) -> Option<u8> {
    match u8::try_from(level) {
        Ok(l) if (1..=19).contains(&l) => Some(l),
        _ => {
            arg_err(env, &format!("invalid level: {level} (expected 1..19)"));
            None
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_compress<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    codec: jint,
    level: jint,
    dict: JByteArray<'local>,
) -> JByteArray<'local> {
    let Some(codec) = codec_from_jint(&mut env, codec) else {
        return null_array();
    };
    let Some(level) = level_to_u8(&mut env, level) else {
        return null_array();
    };
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let dict = if dict.is_null() {
        None
    } else {
        match to_bytes(&mut env, &dict, "dict") {
            Some(v) => Some(v),
            None => return null_array(),
        }
    };
    match mcodec_core::compress(codec, level, &src, dict.as_deref()) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_compressAuto<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    level: jint,
    dict: JByteArray<'local>,
) -> JByteArray<'local> {
    let Some(level) = level_to_u8(&mut env, level) else {
        return null_array();
    };
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let dict = if dict.is_null() {
        None
    } else {
        match to_bytes(&mut env, &dict, "dict") {
            Some(v) => Some(v),
            None => return null_array(),
        }
    };
    match mcodec_core::compress_auto(level, &src, dict.as_deref()) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_decompress<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    dict: JByteArray<'local>,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let dict = if dict.is_null() {
        None
    } else {
        match to_bytes(&mut env, &dict, "dict") {
            Some(v) => Some(v),
            None => return null_array(),
        }
    };
    match mcodec_core::decompress(&src, dict.as_deref()) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_sniff<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
) -> jint {
    match to_bytes(&mut env, &src, "src") {
        Some(src) => mcodec_core::sniff(&src) as jint,
        None => 0,
    }
}

#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_transcodeImage<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    format: jint,
    quality: jfloat,
    lossless: jboolean,
    max_side: jint,
    target_kb: jint,
    auto_orient: jboolean,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let fmt = match u8::try_from(format).ok().and_then(|id| OutputFormat::from_id(id).ok()) {
        Some(f) => f,
        None => {
            arg_err(&mut env, &format!("invalid output format id: {format} (expected 0..3)"));
            return null_array();
        }
    };
    if max_side < 0 || target_kb < 0 {
        arg_err(&mut env, "maxSide and targetKb must be >= 0");
        return null_array();
    }
    let opts = TranscodeOptions {
        format: fmt,
        quality,
        lossless: lossless == JNI_TRUE,
        max_side: if max_side == 0 { None } else { Some(max_side as u32) },
        target_kb: if target_kb == 0 { None } else { Some(target_kb as u32) },
        auto_orient: auto_orient == JNI_TRUE,
        ..TranscodeOptions::default()
    };
    match mcodec_core::transcode_image(&src, opts) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_transcodeAnimToWebp<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    quality: jfloat,
    lossless: jboolean,
    max_side: jint,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    if max_side < 0 {
        arg_err(&mut env, "maxSide must be >= 0");
        return null_array();
    }
    let opts = AnimTranscodeOptions {
        quality,
        lossless: lossless == JNI_TRUE,
        max_side: if max_side == 0 { None } else { Some(max_side as u32) },
        max_fps: None,
        dedup_frames: true,
    };
    match mcodec_core::transcode_anim_to_webp(&src, opts) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_transcodeImageEx<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    format: jint,
    quality: jfloat,
    lossless: jboolean,
    max_side: jint,
    target_kb: jint,
    auto_orient: jboolean,
    convert_icc: jboolean,
    min_ssim: jfloat,
    png_colors: jint,
    png_dither: jfloat,
    avif_speed: jint,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let fmt = match u8::try_from(format).ok().and_then(|id| OutputFormat::from_id(id).ok()) {
        Some(f) => f,
        None => {
            arg_err(&mut env, &format!("invalid output format id: {format} (expected 0..3)"));
            return null_array();
        }
    };
    if max_side < 0 || target_kb < 0 {
        arg_err(&mut env, "maxSide and targetKb must be >= 0");
        return null_array();
    }
    let opts = TranscodeOptions {
        format: fmt,
        quality,
        lossless: lossless == JNI_TRUE,
        max_side: if max_side == 0 { None } else { Some(max_side as u32) },
        target_kb: if target_kb == 0 { None } else { Some(target_kb as u32) },
        auto_orient: auto_orient == JNI_TRUE,
        convert_icc_to_srgb: convert_icc == JNI_TRUE,
        avif_speed: avif_speed.clamp(1, 10) as u8,
        png_colors: if png_colors <= 0 { 256 } else { png_colors.clamp(2, 256) as u16 },
        png_dither,
        min_ssim: if min_ssim > 0.0 { Some(min_ssim) } else { None },
        ..TranscodeOptions::default()
    };
    match mcodec_core::transcode_image(&src, opts) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_transcodeAnimToWebpEx<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    quality: jfloat,
    lossless: jboolean,
    max_side: jint,
    max_fps: jfloat,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    if max_side < 0 {
        arg_err(&mut env, "maxSide must be >= 0");
        return null_array();
    }
    let opts = AnimTranscodeOptions {
        quality,
        lossless: lossless == JNI_TRUE,
        max_side: if max_side == 0 { None } else { Some(max_side as u32) },
        max_fps: if max_fps > 0.0 { Some(max_fps) } else { None },
        dedup_frames: true,
    };
    match mcodec_core::transcode_anim_to_webp(&src, opts) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_extractFocalPointRaw<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
) -> JFloatArray<'local> {
    let null_float = || unsafe { JFloatArray::from_raw(std::ptr::null_mut()) };
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_float();
    };
    match mcodec_core::extract_focal_point(&src) {
        Ok(f) => {
            let vals: [jfloat; 4] = [
                f.focus_x,
                f.focus_y,
                if f.is_portrait_subject { 1.0 } else { 0.0 },
                f.confidence,
            ];
            let created = (|| -> jni::errors::Result<JFloatArray> {
                let arr = env.new_float_array(4)?;
                env.set_float_array_region(&arr, 0, &vals)?;
                Ok(arr)
            })();
            match created {
                Ok(arr) => arr,
                Err(e) => {
                    io_err(&mut env, format!("failed to allocate float[]: {e}"));
                    null_float()
                }
            }
        }
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_float()
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_smartCropImage<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    aspect_ratio: jfloat,
    format: jint,
    quality: jfloat,
    lossless: jboolean,
    max_side: jint,
    target_kb: jint,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let fmt = match u8::try_from(format).ok().and_then(|id| OutputFormat::from_id(id).ok()) {
        Some(f) => f,
        None => {
            arg_err(&mut env, &format!("invalid output format id: {format} (expected 0..3)"));
            return null_array();
        }
    };
    if max_side < 0 || target_kb < 0 {
        arg_err(&mut env, "maxSide and targetKb must be >= 0");
        return null_array();
    }
    let opts = TranscodeOptions {
        format: fmt,
        quality,
        lossless: lossless == JNI_TRUE,
        max_side: if max_side == 0 { None } else { Some(max_side as u32) },
        target_kb: if target_kb == 0 { None } else { Some(target_kb as u32) },
        ..TranscodeOptions::default()
    };
    match mcodec_core::smart_crop_image(&src, aspect_ratio, opts) {
        Ok((bytes, _, _)) => to_java_bytes(&mut env, &bytes),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_perceptualScore<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    reference: JByteArray<'local>,
    candidate: JByteArray<'local>,
) -> jdouble {
    let Some(ref_bytes) = to_bytes(&mut env, &reference, "reference") else {
        return 0.0;
    };
    let Some(cand_bytes) = to_bytes(&mut env, &candidate, "candidate") else {
        return 0.0;
    };
    match mcodec_core::perceptual_score_bytes(&ref_bytes, &cand_bytes) {
        Ok(score) => score,
        Err(e) => {
            io_err(&mut env, e.to_string());
            0.0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_blurToWebp<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    mode: jint,
    quality: jfloat,
    sigma_div: jfloat,
    sigma: jfloat,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let blur_mode = match mode {
        0 => mcodec_core::BlurMode::Gaussian,
        1 => mcodec_core::BlurMode::Pixelate,
        2 => mcodec_core::BlurMode::PixelateGaussian,
        _ => {
            arg_err(&mut env, &format!("invalid blur mode: {mode} (expected 0..2)"));
            return null_array();
        }
    };
    if !sigma_div.is_finite() || sigma_div <= 0.0 {
        arg_err(&mut env, "sigmaDiv must be positive");
        return null_array();
    }
    let sigma = if sigma.is_finite() && sigma > 0.0 { Some(sigma) } else { None };
    match mcodec_core::blur_image(
        &src,
        mcodec_core::BlurOptions { quality, sigma_div, sigma, mode: blur_mode },
    ) {
        Ok(out) => to_java_bytes(&mut env, &out),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_version<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    match env.new_string(env!("CARGO_PKG_VERSION")) {
        Ok(s) => s,
        Err(e) => {
            io_err(&mut env, format!("failed to allocate version string: {e}"));
            unsafe { JString::from_raw(std::ptr::null_mut()) }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_extractPaletteRaw<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
) -> JIntArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_int_array();
    };
    match mcodec_core::extract_palette(&src) {
        Ok(p) => {
            let vals: [jint; 6] = [
                p.dominant_argb as jint,
                p.header_wash_hue.to_bits() as jint,
                p.wash_top_argb as jint,
                p.wash_mid_argb as jint,
                p.contrast_argb as jint,
                p.content_text_argb as jint,
            ];
            let created = (|| -> jni::errors::Result<JIntArray> {
                let arr = env.new_int_array(6)?;
                env.set_int_array_region(&arr, 0, &vals)?;
                Ok(arr)
            })();
            match created {
                Ok(arr) => arr,
                Err(e) => {
                    io_err(&mut env, format!("failed to allocate int[]: {e}"));
                    null_int_array()
                }
            }
        }
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_int_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_toContrastColor<
    'local,
>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
    argb: jint,
    hue_offset: jfloat,
    contrast_factor: jfloat,
) -> jint {
    mcodec_core::color_to_contrast(argb as u32, hue_offset, contrast_factor) as jint
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_autoContentColor<
    'local,
>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
    argb: jint,
) -> jint {
    mcodec_core::auto_content_color(argb as u32) as jint
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_encodeThumbHash<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    match mcodec_core::encode_thumbhash(&src) {
        Ok(hash) => to_java_bytes(&mut env, &hash),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_decodeThumbHashToWebp<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    hash: JByteArray<'local>,
    quality: jfloat,
) -> JByteArray<'local> {
    let Some(hash) = to_bytes(&mut env, &hash, "hash") else {
        return null_array();
    };
    if !quality.is_finite() || !(0.0..=100.0).contains(&quality) {
        arg_err(&mut env, "quality must be within 0..100");
        return null_array();
    }
    match mcodec_core::decode_thumbhash_to_webp(&hash, quality) {
        Ok(webp) => to_java_bytes(&mut env, &webp),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_perceptualHashRaw<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
) -> JLongArray<'local> {
    let null_long = || unsafe { JLongArray::from_raw(std::ptr::null_mut()) };
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_long();
    };
    match mcodec_core::hash_image_bytes(&src) {
        Ok(h) => {
            let vals: [jlong; 2] = [h.dhash as jlong, h.phash as jlong];
            let created = (|| -> jni::errors::Result<JLongArray> {
                let arr = env.new_long_array(2)?;
                env.set_long_array_region(&arr, 0, &vals)?;
                Ok(arr)
            })();
            match created {
                Ok(arr) => arr,
                Err(e) => {
                    io_err(&mut env, format!("failed to allocate long[]: {e}"));
                    null_long()
                }
            }
        }
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_long()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_hammingDistance<
    'local,
>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
    a: jlong,
    b: jlong,
) -> jint {
    mcodec_core::hamming_distance(a as u64, b as u64) as jint
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_inspectMetadataJson<
    'local,
>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
) -> JString<'local> {
    let null_str = || unsafe { JString::from_raw(std::ptr::null_mut()) };
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_str();
    };
    match mcodec_core::inspect_metadata_json(&src) {
        Ok(json) => match env.new_string(json) {
            Ok(s) => s,
            Err(e) => {
                io_err(&mut env, format!("failed to allocate metadata JSON string: {e}"));
                null_str()
            }
        },
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_str()
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_pandaymx_mediacodec_MediaCodec_trimImage<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    src: JByteArray<'local>,
    fuzz: jint,
    format: jint,
    quality: jfloat,
    lossless: jboolean,
    max_side: jint,
) -> JByteArray<'local> {
    let Some(src) = to_bytes(&mut env, &src, "src") else {
        return null_array();
    };
    let fmt = match u8::try_from(format).ok().and_then(|id| OutputFormat::from_id(id).ok()) {
        Some(f) => f,
        None => {
            arg_err(&mut env, &format!("invalid output format id: {format} (expected 0..3)"));
            return null_array();
        }
    };
    if max_side < 0 {
        arg_err(&mut env, "maxSide must be >= 0");
        return null_array();
    }
    let opts = TranscodeOptions {
        format: fmt,
        quality,
        lossless: lossless == JNI_TRUE,
        max_side: if max_side == 0 { None } else { Some(max_side as u32) },
        ..TranscodeOptions::default()
    };
    match mcodec_core::trim_image(&src, fuzz.clamp(0, 255) as u8, opts) {
        Ok((bytes, _)) => to_java_bytes(&mut env, &bytes),
        Err(e) => {
            io_err(&mut env, e.to_string());
            null_array()
        }
    }
}
