/*
 * mcodec.h — Cross-platform media & data compression library C ABI header
 *
 * Thread-safe. Caller owns output buffers (no cross-allocator free issues).
 *
 * Frame format MCF1 (20-byte header):
 *   [0..4)   magic "MCF1"
 *   [4]      codec   (0=Store 1=zstd 2=lz4 3=deflate 4=brotli)
 *   [5]      level   (unified 1..=19, Store is 0)
 *   [6]      flags   (bit0: dictionary used)
 *   [7]      reserved
 *   [8..16)  orig_len (u64 LE)
 *   [16..20) dict_id  (CRC32 of dictionary, 0 when unused)
 *
 * Sniffed MediaKind IDs:
 *   0=Unknown 1=JPEG 2=PNG 3=GIF 4=WebP 5=AVIF 6=HEIC
 *   7=MP4 8=MOV 9=MKV 10=WebM 11=MP3 12=FLAC 13=OGG 14=WAV
 *   15=ZipFamily 16=7z 17=Gzip 18=Zstd 19=Xz 20=Bzip2 21=Woff2
 *   22=BMP 23=TIFF
 */
#ifndef MCODEC_H
#define MCODEC_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Status / error codes */
#define MCODEC_OK                        0
#define MCODEC_ERR_INVALID_ARG          -1
#define MCODEC_ERR_INVALID_CODEC        -2
#define MCODEC_ERR_OUTPUT_TOO_SMALL     -3
#define MCODEC_ERR_CORRUPT              -4
#define MCODEC_ERR_LIMIT_EXCEEDED       -5
#define MCODEC_ERR_UNSUPPORTED_DICT     -6
#define MCODEC_ERR_BACKEND              -7
#define MCODEC_ERR_IO                   -8
#define MCODEC_ERR_UNSUPPORTED_TRANSCODE -9
#define MCODEC_ERR_UNSUPPORTED_MOTION   -10

/* Output image format IDs for mcodec_transcode_image* / mcodec_smart_crop_image */
#define MCODEC_FMT_WEBP 0
#define MCODEC_FMT_AVIF 1
#define MCODEC_FMT_JPEG 2
#define MCODEC_FMT_PNG  3

/* Codec IDs */
#define MCODEC_CODEC_STORE   0
#define MCODEC_CODEC_ZSTD    1
#define MCODEC_CODEC_LZ4     2
#define MCODEC_CODEC_DEFLATE 3
#define MCODEC_CODEC_BROTLI  4

/* MCF1 frame header size */
#define MCODEC_HEADER_LEN 20

int32_t mcodec_compress(const uint8_t *src, size_t src_len,
                        int32_t codec_id, int32_t level,
                        const uint8_t *dict, size_t dict_len,
                        uint8_t *dst, size_t dst_cap, size_t *out_len);

int32_t mcodec_compress_auto(const uint8_t *src, size_t src_len,
                             int32_t codec_id, int32_t level,
                             const uint8_t *dict, size_t dict_len,
                             uint8_t *dst, size_t dst_cap, size_t *out_len);

int32_t mcodec_decompress(const uint8_t *src, size_t src_len,
                          const uint8_t *dict, size_t dict_len,
                          uint8_t *dst, size_t dst_cap, size_t *out_len);

int32_t mcodec_original_len(const uint8_t *src, size_t src_len, uint64_t *out_len);

int32_t mcodec_sniff(const uint8_t *src, size_t src_len,
                     int32_t *out_kind, int32_t *out_compressible);

int32_t mcodec_compress_bound(int32_t codec_id, size_t src_len, size_t *out_bound);

const char *mcodec_version(void);

/*
 * Transcode/optimize a static image (PNG/JPEG/WebP/BMP/TIFF) to WebP/AVIF/JPEG/PNG.
 *   format:      MCODEC_FMT_* (0=WebP 1=AVIF 2=JPEG 3=PNG)
 *   quality:     0..=100
 *   lossless:    0=lossy, non-zero=lossless (WebP/PNG only)
 *   max_side:    0=keep original, >0=proportional downscale cap
 *   target_kb:   0=unused, >0=binary-search budget in KiB (lossy only)
 *   auto_orient: 0=skip EXIF rotation, non-zero=bake EXIF orientation into pixels
 * Metadata (EXIF/GPS/text chunks) is stripped on re-encode; RGB ICC profiles convert to sRGB.
 */
int32_t mcodec_transcode_image(const uint8_t *src, size_t src_len,
                               int32_t format, float quality,
                               int32_t lossless, uint32_t max_side,
                               uint32_t target_kb, int32_t auto_orient,
                               uint8_t *dst, size_t dst_cap, size_t *out_len);

/*
 * Extended static image transcoding (v1.1.0+).
 *   convert_icc: 0=keep raw RGB, non-zero=convert embedded RGB ICC profile (e.g. Display P3) to sRGB
 *   min_ssim:    <=0 unused, >0 SSIMULACRA2 perceptual target (0..=100; WebP/JPEG/PNG only)
 *   png_colors:  2..=256 (0 defaults to 256)
 *   png_dither:  0.0..=1.0 Floyd-Steinberg dithering strength
 *   avif_speed:  1..=10 (0 defaults to 6)
 */
int32_t mcodec_transcode_image_ex(const uint8_t *src, size_t src_len,
                                  int32_t format, float quality,
                                  int32_t lossless, uint32_t max_side,
                                  uint32_t target_kb, int32_t auto_orient,
                                  int32_t convert_icc, float min_ssim,
                                  uint16_t png_colors, float png_dither,
                                  uint8_t avif_speed,
                                  uint8_t *dst, size_t dst_cap, size_t *out_len);

/*
 * Transcode animated GIF or APNG to animated WebP.
 *   max_side: 0=keep original, >0=proportional downscale cap
 */
int32_t mcodec_transcode_anim_to_webp(const uint8_t *src, size_t src_len,
                                      float quality, int32_t lossless, uint32_t max_side,
                                      uint8_t *dst, size_t dst_cap, size_t *out_len);

/*
 * Extended animated GIF/APNG -> animated WebP transcoding (v1.1.0+).
 *   max_fps: <=0 keep original frame cadence, >0 cap frame rate (<=120) merging durations
 */
int32_t mcodec_transcode_anim_to_webp_ex(const uint8_t *src, size_t src_len,
                                         float quality, int32_t lossless,
                                         uint32_t max_side, float max_fps,
                                         uint8_t *dst, size_t dst_cap, size_t *out_len);

typedef struct mcodec_focal_point {
    float   focus_x;
    float   focus_y;
    int32_t is_portrait_subject;
    float   confidence;
} mcodec_focal_point_t;

typedef struct mcodec_crop_rect {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    float    bias_x;
    float    bias_y;
} mcodec_crop_rect_t;

int32_t mcodec_extract_focal_point(const uint8_t *src, size_t src_len,
                                   mcodec_focal_point_t *out_focal);

int32_t mcodec_smart_crop_image(const uint8_t *src, size_t src_len,
                                float aspect_ratio, int32_t format,
                                float quality, int32_t lossless,
                                uint32_t max_side, uint32_t target_kb,
                                mcodec_crop_rect_t *out_rect,
                                uint8_t *dst, size_t dst_cap, size_t *out_len);

int32_t mcodec_perceptual_score(const uint8_t *ref_src, size_t ref_len,
                                const uint8_t *cand_src, size_t cand_len,
                                double *out_score);

typedef struct mcodec_palette {
    uint32_t dominant_argb;
    float    header_wash_hue;
    uint32_t wash_top_argb;
    uint32_t wash_mid_argb;
    uint32_t contrast_argb;
    uint32_t content_text_argb;
} mcodec_palette_t;

int32_t mcodec_extract_palette(const uint8_t *src, size_t src_len, mcodec_palette_t *out_palette);

uint32_t mcodec_color_to_contrast(uint32_t argb, float hue_offset, float contrast_factor);

int32_t mcodec_encode_thumbhash(const uint8_t *src, size_t src_len,
                                uint8_t *dst, size_t dst_cap, size_t *out_len);

int32_t mcodec_decode_thumbhash_to_webp(const uint8_t *hash, size_t hash_len, float quality,
                                        uint8_t *dst, size_t dst_cap, size_t *out_len);

/*
 * v1.2.0 APIs: perceptual hash, metadata privacy auditor JSON, and auto-trim.
 */
typedef struct mcodec_phash {
    uint64_t dhash;
    uint64_t phash;
} mcodec_phash_t;

typedef struct mcodec_trim_rect {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    int32_t  trimmed;
} mcodec_trim_rect_t;

int32_t mcodec_perceptual_hash(const uint8_t *src, size_t src_len, mcodec_phash_t *out_hash);

uint32_t mcodec_hamming_distance(uint64_t a, uint64_t b);

int32_t mcodec_inspect_metadata_json(const uint8_t *src, size_t src_len,
                                     uint8_t *dst, size_t dst_cap, size_t *out_len);

int32_t mcodec_trim_image(const uint8_t *src, size_t src_len,
                          uint8_t fuzz, int32_t format,
                          float quality, int32_t lossless,
                          uint32_t max_side,
                          mcodec_trim_rect_t *out_rect,
                          uint8_t *dst, size_t dst_cap, size_t *out_len);

#ifdef __cplusplus
}
#endif

#endif /* MCODEC_H */
