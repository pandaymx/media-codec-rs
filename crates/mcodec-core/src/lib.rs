//! `mcodec-core` — Cross-platform Rust media & data compression core.
//!
//! Unified compression level API (`1..=19`) backed by source-compiled `zstd` / `lz4` / `deflate`,
//! built-in media sniffing passthrough, `zstd` dictionary training, multi-format static image
//! compression (`WebP` / `AVIF` / `JPEG` / quantized `PNG`) with EXIF auto-orient & privacy
//! stripping, animated `GIF` / `APNG` → animated `WebP`, Motion Photo recompression, moderation
//! blur, palette extraction, smart focal-point cropping, and `ThumbHash` encoding/decoding.

pub mod anim;
pub mod backends;
pub mod blur;
pub mod codec;
pub mod dict;
pub mod error;
pub mod frame;
pub mod media;
pub mod motion;
pub mod palette;
pub mod smart_crop;
pub mod sniff;
pub mod thumbhash;

pub use anim::{
    can_transcode_anim, is_animated_png, transcode_anim_to_webp, transcode_apng_to_webp,
    transcode_gif_to_webp, AnimTranscodeOptions,
};
pub use backends::{compress_bound as raw_compress_bound, compress_raw, decompress_raw};
pub use blur::{blur_image, BlurMode, BlurOptions};
pub use codec::{clamp_level, Codec, DEFAULT_LEVEL, MAX_LEVEL, MIN_LEVEL};
pub use dict::{dict_id, train_dictionary};
pub use error::{CodecError, Result};
pub use frame::{
    compress, compress_auto, compress_bound, decompress, original_len, FrameHeader, HEADER_LEN,
    MAGIC, MAX_OUTPUT,
};
pub use media::{
    can_transcode, transcode_image, transcode_to_webp, OutputFormat, TranscodeOptions,
};
pub use motion::{
    detect_motion, recompress_motion_photo, repack_motion, split_motion, MotionFlavor, MotionInfo,
    MotionOptions, MotionReport,
};
pub use palette::{
    argb_to_hsv, auto_content_color, color_luminance, color_to_contrast, extract_palette,
    extract_palette_rgba, hsv_to_argb, ImagePalette, DEFAULT_STRIP_COLOR_ARGB,
    DEFAULT_WASH_MID_ARGB, DEFAULT_WASH_TOP_ARGB,
};
pub use smart_crop::{
    calculate_smart_crop_rect, extract_focal_point, extract_focal_point_rgba, SmartCropRect,
    SmartFocalPoint, PORTRAIT_SKIN_RATIO_THRESHOLD, SMART_CROP_SAMPLE_MAX_SIDE,
};
pub use sniff::{sniff, MediaKind};
pub use thumbhash::{
    decode_thumbhash_rgba, decode_thumbhash_to_webp, encode_thumbhash, encode_thumbhash_rgba,
    thumbhash_to_webp, THUMBHASH_MAX_SIDE,
};
