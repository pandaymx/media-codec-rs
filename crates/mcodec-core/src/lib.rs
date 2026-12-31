//! `mcodec-core` — Cross-platform Rust media & data compression core.
//!
//! Unified compression level API (`1..=19`) backed by `zstd` / `lz4` / `deflate` / `brotli`,
//! `MCS1` chunked streaming framing, media sniffing passthrough (including `BMP` / `TIFF`),
//! `zstd` dictionary training, decompression bomb guards ([`DecodeLimits`]), SIMD resizing
//! (`fast_image_resize`), ICC→sRGB conversion (`moxcms`), `SSIMULACRA2` perceptual quality
//! scoring & auto-quality, progressive optimized `JPEG` (`jpeg-encoder`), auto-trim borders,
//! `dHash`/`pHash` near-duplicate clustering, EXIF/GPS/ICC metadata privacy auditing, responsive
//! multi-variant generation, `WebP` / `AVIF` / `PNG` encoding, animated `GIF` / `APNG` → animated
//! `WebP`, Motion Photo recompression, moderation blur, palette extraction, smart focal-point
//! cropping & export, and `ThumbHash` encoding/decoding.

pub mod anim;
pub mod backends;
pub mod blur;
pub mod codec;
pub mod dict;
pub mod error;
pub mod frame;
pub mod media;
pub mod meta;
pub mod motion;
pub mod palette;
pub mod phash;
pub mod quality;
mod resize;
pub mod smart_crop;
pub mod sniff;
pub mod stream;
pub mod thumbhash;
pub mod trim;
pub mod variants;

pub use anim::{is_animated_png, AnimTranscodeOptions};
#[cfg(feature = "native")]
pub use anim::{
    can_transcode_anim, transcode_anim_to_webp, transcode_apng_to_webp, transcode_gif_to_webp,
};
pub use backends::{compress_bound as raw_compress_bound, compress_raw, decompress_raw};
pub use blur::{blur_image, blur_image_to_dynamic, blur_image_with_format, BlurMode, BlurOptions};
pub use codec::{clamp_level, Codec, DEFAULT_LEVEL, MAX_LEVEL, MIN_LEVEL};
pub use dict::dict_id;
#[cfg(feature = "native")]
pub use dict::train_dictionary;
pub use error::{CodecError, Result};
pub use frame::{
    compress, compress_auto, compress_bound, decompress, original_len, FrameHeader, HEADER_LEN,
    MAGIC, MAX_OUTPUT,
};
pub use media::{
    can_transcode, transcode_image, transcode_image_with_report, transcode_to_webp, DecodeLimits,
    OutputFormat, TranscodeOptions, TranscodeReport,
};
pub use meta::{inspect_metadata, inspect_metadata_json, ExifSummary, IccSummary, ImageMetadata};
pub use motion::{
    detect_motion, recompress_motion_photo, repack_motion, split_motion, MotionFlavor, MotionInfo,
    MotionOptions, MotionReport,
};
pub use palette::{
    argb_to_hsv, auto_content_color, color_luminance, color_to_contrast, extract_palette,
    extract_palette_rgba, hsv_to_argb, ImagePalette, DEFAULT_STRIP_COLOR_ARGB,
    DEFAULT_WASH_MID_ARGB, DEFAULT_WASH_TOP_ARGB,
};
pub use phash::{
    dhash64, group_similar_hashes, hamming_distance, hash_image, hash_image_bytes, phash64,
    PerceptualHash,
};
pub use quality::{perceptual_grade, perceptual_score, perceptual_score_bytes};
pub use smart_crop::{
    calculate_smart_crop_rect, extract_focal_point, extract_focal_point_rgba, smart_crop_image,
    SmartCropRect, SmartFocalPoint, PORTRAIT_SKIN_RATIO_THRESHOLD, SMART_CROP_SAMPLE_MAX_SIDE,
};
pub use sniff::{sniff, MediaKind};
pub use stream::{
    compress_stream, decompress_stream, is_stream_frame, StreamStats, DEFAULT_CHUNK_SIZE,
    MAX_CHUNK_SIZE, STREAM_MAGIC,
};
#[cfg(feature = "native")]
pub use thumbhash::{decode_thumbhash_to_webp, thumbhash_to_webp};
pub use thumbhash::{
    decode_thumbhash_rgba, decode_thumbhash_to_png, encode_thumbhash, encode_thumbhash_rgba,
    THUMBHASH_MAX_SIDE,
};
pub use trim::{trim_dynamic_image, trim_image, TrimRect};
pub use variants::{
    generate_variants, GeneratedVariant, VariantAssetMeta, VariantsBundle, VariantsManifest,
    VariantsOptions,
};
