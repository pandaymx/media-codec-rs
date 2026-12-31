package io.github.pandaymx.mediacodec;

import java.io.IOException;

/**
 * Cross-platform Rust + JNI media and data compression library.
 *
 * <p>Supports unified-level Zstd/LZ4/Deflate framing (MCF1), media sniffing passthrough,
 * multi-format static image compression (WebP/AVIF/JPEG/quantized PNG) with EXIF auto-orient
 * and metadata stripping, GIF/APNG animated WebP transcoding, moderation blur, palette extraction,
 * and ThumbHash encoding/decoding.
 *
 * <p>All methods are thread-safe. Native errors throw {@link IOException} and invalid arguments
 * throw {@link IllegalArgumentException}.
 */
public final class MediaCodec {
    public static final int CODEC_STORE = 0;
    public static final int CODEC_ZSTD = 1;
    public static final int CODEC_LZ4 = 2;
    public static final int CODEC_DEFLATE = 3;
    public static final int CODEC_BROTLI = 4;

    public static final int FMT_WEBP = 0;
    public static final int FMT_AVIF = 1;
    public static final int FMT_JPEG = 2;
    public static final int FMT_PNG = 3;

    public static final int KIND_UNKNOWN = 0;
    public static final int KIND_JPEG = 1;
    public static final int KIND_PNG = 2;
    public static final int KIND_GIF = 3;
    public static final int KIND_WEBP = 4;
    public static final int KIND_AVIF = 5;
    public static final int KIND_HEIC = 6;
    public static final int KIND_MP4 = 7;
    public static final int KIND_MOV = 8;
    public static final int KIND_MKV = 9;
    public static final int KIND_WEBM = 10;
    public static final int KIND_MP3 = 11;
    public static final int KIND_FLAC = 12;
    public static final int KIND_OGG = 13;
    public static final int KIND_WAV = 14;
    public static final int KIND_ZIP_FAMILY = 15;
    public static final int KIND_7Z = 16;
    public static final int KIND_GZIP = 17;
    public static final int KIND_ZSTD = 18;
    public static final int KIND_XZ = 19;
    public static final int KIND_BZIP2 = 20;
    public static final int KIND_WOFF2 = 21;
    public static final int KIND_BMP = 22;
    public static final int KIND_TIFF = 23;

    public static final int BLUR_GAUSSIAN = 0;
    public static final int BLUR_PIXELATE = 1;
    public static final int BLUR_PIXELATE_GAUSSIAN = 2;

    public static final int DEFAULT_STRIP_COLOR_ARGB = 0xFF84714A;
    public static final int DEFAULT_WASH_TOP_ARGB = 0xFFC6D8EA;
    public static final int DEFAULT_WASH_MID_ARGB = 0xFFF2F7FC;

    private MediaCodec() {}

    static {
        MediaCodecNative.load();
    }

    public static native byte[] compress(byte[] src, int codecId, int level, byte[] dict) throws IOException;

    public static native byte[] compressAuto(byte[] src, int level, byte[] dict) throws IOException;

    public static native byte[] decompress(byte[] src, byte[] dict) throws IOException;

    public static native int sniff(byte[] src);

    public static native byte[] transcodeImage(
            byte[] src,
            int format,
            float quality,
            boolean lossless,
            int maxSide,
            int targetKb,
            boolean autoOrient) throws IOException;

    public static native byte[] transcodeAnimToWebp(
            byte[] src,
            float quality,
            boolean lossless,
            int maxSide) throws IOException;

    public static native byte[] transcodeImageEx(
            byte[] src,
            int format,
            float quality,
            boolean lossless,
            int maxSide,
            int targetKb,
            boolean autoOrient,
            boolean convertIcc,
            float minSsim,
            int pngColors,
            float pngDither,
            int avifSpeed) throws IOException;

    public static native byte[] transcodeAnimToWebpEx(
            byte[] src,
            float quality,
            boolean lossless,
            int maxSide,
            float maxFps) throws IOException;

    public static native float[] extractFocalPointRaw(byte[] src) throws IOException;

    public static native byte[] smartCropImage(
            byte[] src,
            float aspectRatio,
            int format,
            float quality,
            boolean lossless,
            int maxSide,
            int targetKb) throws IOException;

    public static native double perceptualScore(byte[] reference, byte[] candidate) throws IOException;

    public static native long[] perceptualHashRaw(byte[] src) throws IOException;

    public static native int hammingDistance(long a, long b);

    public static native String inspectMetadataJson(byte[] src) throws IOException;

    public static native byte[] trimImage(
            byte[] src,
            int fuzz,
            int format,
            float quality,
            boolean lossless,
            int maxSide) throws IOException;

    public static native byte[] blurToWebp(
            byte[] src, int mode, float quality, float sigmaDiv, float sigma) throws IOException;

    public static native String version();

    public static native int[] extractPaletteRaw(byte[] src) throws IOException;

    public static native int toContrastColor(int argb, float hueOffset, float contrastFactor);

    public static native int autoContentColor(int argb);

    public static native byte[] encodeThumbHash(byte[] src) throws IOException;

    public static native byte[] decodeThumbHashToWebp(byte[] hash, float quality) throws IOException;

    // ---------- Convenience overloads ----------

    public static byte[] compress(byte[] src, int codecId, int level) throws IOException {
        return compress(src, codecId, level, null);
    }

    public static byte[] compressAuto(byte[] src, int level) throws IOException {
        return compressAuto(src, level, null);
    }

    public static byte[] decompress(byte[] src) throws IOException {
        return decompress(src, null);
    }

    public static byte[] transcodeToWebp(byte[] src, float quality, boolean lossless, int maxSide, int targetKb)
            throws IOException {
        return transcodeImage(src, FMT_WEBP, quality, lossless, maxSide, targetKb, true);
    }

    public static byte[] transcodeToAvif(byte[] src, float quality, int maxSide, int targetKb)
            throws IOException {
        return transcodeImage(src, FMT_AVIF, quality, false, maxSide, targetKb, true);
    }

    public static byte[] optimizePng(byte[] src, boolean lossless, float quality, int maxSide)
            throws IOException {
        return transcodeImage(src, FMT_PNG, quality, lossless, maxSide, 0, true);
    }

    public static byte[] optimizeJpeg(byte[] src, float quality, int maxSide, int targetKb)
            throws IOException {
        return transcodeImage(src, FMT_JPEG, quality, false, maxSide, targetKb, true);
    }

    public static byte[] blurToWebp(byte[] src, int mode, float quality, float sigmaDiv) throws IOException {
        return blurToWebp(src, mode, quality, sigmaDiv, 0f);
    }

    public static byte[] blurToWebp(byte[] src) throws IOException {
        return blurToWebp(src, BLUR_GAUSSIAN, 80.0f, 16.0f);
    }

    public static PaletteResult extractPalette(byte[] src) throws IOException {
        int[] raw = extractPaletteRaw(src);
        return new PaletteResult(
                raw[0],
                Float.intBitsToFloat(raw[1]),
                raw[2],
                raw[3],
                raw[4],
                raw[5]);
    }

    public static FocalPointResult extractFocalPoint(byte[] src) throws IOException {
        float[] raw = extractFocalPointRaw(src);
        return new FocalPointResult(raw[0], raw[1], raw[2] >= 0.5f, raw[3]);
    }

    public static PerceptualHashResult perceptualHash(byte[] src) throws IOException {
        long[] raw = perceptualHashRaw(src);
        return new PerceptualHashResult(raw[0], raw[1]);
    }

    public static final class PerceptualHashResult {
        public final long dhash;
        public final long phash;

        public PerceptualHashResult(long dhash, long phash) {
            this.dhash = dhash;
            this.phash = phash;
        }

        public String dhashHex() {
            return String.format("%016x", dhash);
        }

        public String phashHex() {
            return String.format("%016x", phash);
        }

        @Override
        public String toString() {
            return String.format("PerceptualHashResult{dhash=%016x, phash=%016x}", dhash, phash);
        }
    }

    public static final class FocalPointResult {
        public final float focusX;
        public final float focusY;
        public final boolean isPortraitSubject;
        public final float confidence;

        public FocalPointResult(float focusX, float focusY, boolean isPortraitSubject, float confidence) {
            this.focusX = focusX;
            this.focusY = focusY;
            this.isPortraitSubject = isPortraitSubject;
            this.confidence = confidence;
        }

        @Override
        public String toString() {
            return String.format(
                    "FocalPointResult{x=%.3f, y=%.3f, portrait=%s, confidence=%.3f}",
                    focusX, focusY, isPortraitSubject, confidence);
        }
    }

    public static int toContrastColor(int argb) {
        return toContrastColor(argb, 35.0f, 1.0f);
    }

    public static byte[] decodeThumbHashToWebp(byte[] hash, int quality) throws IOException {
        return decodeThumbHashToWebp(hash, (float) quality);
    }

    public static byte[] decodeThumbHashToWebp(byte[] hash) throws IOException {
        return decodeThumbHashToWebp(hash, 80.0f);
    }

    public static final class PaletteResult {
        public final int dominantArgb;
        public final float headerWashHue;
        public final int washTopArgb;
        public final int washMidArgb;
        public final int contrastArgb;
        public final int contentTextArgb;

        public PaletteResult(
                int dominantArgb,
                float headerWashHue,
                int washTopArgb,
                int washMidArgb,
                int contrastArgb,
                int contentTextArgb) {
            this.dominantArgb = dominantArgb;
            this.headerWashHue = headerWashHue;
            this.washTopArgb = washTopArgb;
            this.washMidArgb = washMidArgb;
            this.contrastArgb = contrastArgb;
            this.contentTextArgb = contentTextArgb;
        }

        public boolean hasHeaderWashHue() {
            return headerWashHue >= 0.0f;
        }

        @Override
        public String toString() {
            return String.format(
                    "PaletteResult{dominant=#%08X, hue=%.1f, washTop=#%08X, washMid=#%08X, contrast=#%08X, text=#%08X}",
                    dominantArgb, headerWashHue, washTopArgb, washMidArgb, contrastArgb, contentTextArgb);
        }
    }
}
