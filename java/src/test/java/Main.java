import io.github.pandaymx.mediacodec.MediaCodec;

import java.awt.image.BufferedImage;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.util.Arrays;
import java.util.Random;
import javax.imageio.ImageIO;

public class Main {
    public static void main(String[] args) throws Exception {
        System.out.println("mcodec version: " + MediaCodec.version());

        // 1. Zstd roundtrip
        byte[] text = "the quick brown fox jumps over the lazy dog ".repeat(1000).getBytes("UTF-8");
        byte[] comp = MediaCodec.compress(text, MediaCodec.CODEC_ZSTD, 6);
        check("zstd roundtrip", Arrays.equals(text, MediaCodec.decompress(comp)));
        check("mcf1 magic", comp[0] == 'M' && comp[1] == 'C' && comp[2] == 'F' && comp[3] == '1');

        // 2. Auto passthrough for JPEG
        byte[] fakeJpeg = new byte[8192];
        new Random(42).nextBytes(fakeJpeg);
        fakeJpeg[0] = (byte) 0xFF;
        fakeJpeg[1] = (byte) 0xD8;
        fakeJpeg[2] = (byte) 0xFF;
        byte[] autoOut = MediaCodec.compressAuto(fakeJpeg, 6);
        check("jpeg store passthrough", autoOut.length == fakeJpeg.length + 20);
        check("jpeg roundtrip", Arrays.equals(fakeJpeg, MediaCodec.decompress(autoOut)));
        check("jpeg sniff", MediaCodec.sniff(fakeJpeg) == MediaCodec.KIND_JPEG);

        // 3. Invalid level & corrupt detection
        try {
            MediaCodec.compress(text, MediaCodec.CODEC_ZSTD, 0);
            check("invalid level rejected", false);
        } catch (IllegalArgumentException e) {
            check("invalid level rejected", true);
        }
        comp[10] ^= 0x55;
        try {
            MediaCodec.decompress(comp);
            check("corrupt rejected", false);
        } catch (IOException e) {
            check("corrupt rejected", true);
        }

        // 4. Generate test PNG + JPEG
        BufferedImage bi = new BufferedImage(96, 64, BufferedImage.TYPE_INT_RGB);
        Random rnd = new Random(7);
        for (int y = 0; y < 64; y++) {
            for (int x = 0; x < 96; x++) {
                int r = (x * 255) / 96;
                int g = (y * 255) / 64;
                int b = (x + y + rnd.nextInt(16)) & 0xFF;
                bi.setRGB(x, y, (r << 16) | (g << 8) | b);
            }
        }
        ByteArrayOutputStream pngBos = new ByteArrayOutputStream();
        ImageIO.write(bi, "png", pngBos);
        byte[] pngData = pngBos.toByteArray();

        ByteArrayOutputStream jpgBos = new ByteArrayOutputStream();
        ImageIO.write(bi, "jpg", jpgBos);
        byte[] jpegData = jpgBos.toByteArray();

        // 5. Multi-format transcoding (WebP / AVIF / PNG quantized / JPEG)
        byte[] webpOut = MediaCodec.transcodeToWebp(pngData, 80f, false, 0, 0);
        check("transcode WebP", MediaCodec.sniff(webpOut) == MediaCodec.KIND_WEBP);

        byte[] avifOut = MediaCodec.transcodeToAvif(pngData, 65f, 0, 0);
        check("transcode AVIF", MediaCodec.sniff(avifOut) == MediaCodec.KIND_AVIF);

        byte[] optPng = MediaCodec.optimizePng(pngData, false, 75f, 0);
        check("optimize PNG", MediaCodec.sniff(optPng) == MediaCodec.KIND_PNG);
        check("optimize PNG smaller", optPng.length < pngData.length);

        byte[] optJpg = MediaCodec.optimizeJpeg(pngData, 80f, 0, 0);
        check("optimize JPEG", MediaCodec.sniff(optJpg) == MediaCodec.KIND_JPEG);

        // 6. Blur modes
        byte[] blurred = MediaCodec.blurToWebp(jpegData);
        check("blur WebP", MediaCodec.sniff(blurred) == MediaCodec.KIND_WEBP);
        byte[] pix = MediaCodec.blurToWebp(jpegData, MediaCodec.BLUR_PIXELATE, 80f, 16f);
        byte[] combo = MediaCodec.blurToWebp(jpegData, MediaCodec.BLUR_PIXELATE_GAUSSIAN, 80f, 16f, 20f);
        check("pixelate WebP", MediaCodec.sniff(pix) == MediaCodec.KIND_WEBP);
        check("pixelate+gaussian WebP", MediaCodec.sniff(combo) == MediaCodec.KIND_WEBP);

        // 7. Palette & ThumbHash
        BufferedImage blueImg = new BufferedImage(64, 64, BufferedImage.TYPE_INT_RGB);
        for (int y = 0; y < 64; y++) {
            for (int x = 0; x < 64; x++) {
                blueImg.setRGB(x, y, 0x1E88E5);
            }
        }
        ByteArrayOutputStream blueBos = new ByteArrayOutputStream();
        ImageIO.write(blueImg, "png", blueBos);
        MediaCodec.PaletteResult palette = MediaCodec.extractPalette(blueBos.toByteArray());
        check("palette hue", palette.hasHeaderWashHue() && palette.headerWashHue >= 190f && palette.headerWashHue <= 225f);
        check("palette contrast", palette.contrastArgb == MediaCodec.toContrastColor(palette.dominantArgb));
        check("autoContentColor white", MediaCodec.autoContentColor(0xFFFFFFFF) == 0xFF000000);

        byte[] thumbHash = MediaCodec.encodeThumbHash(jpegData);
        check("thumbhash compact", thumbHash.length >= 18 && thumbHash.length <= 36);
        byte[] previewWebp = MediaCodec.decodeThumbHashToWebp(thumbHash, 80);
        check("thumbhash preview", MediaCodec.sniff(previewWebp) == MediaCodec.KIND_WEBP);

        // 8. v1.1.0: Brotli, transcodeImageEx (minSsim), smartCrop, perceptualScore
        byte[] brotli = MediaCodec.compress(text, MediaCodec.CODEC_BROTLI, 6);
        check("brotli roundtrip", Arrays.equals(text, MediaCodec.decompress(brotli)));

        byte[] ssimWebp = MediaCodec.transcodeImageEx(
                pngData, MediaCodec.FMT_WEBP, 80f, false, 0, 0, true, true, 80f, 256, 0.75f, 6);
        check("transcodeImageEx minSsim WebP", MediaCodec.sniff(ssimWebp) == MediaCodec.KIND_WEBP);

        double score = MediaCodec.perceptualScore(pngData, ssimWebp);
        check("perceptualScore >= 79", score >= 79.0);

        MediaCodec.FocalPointResult focal = MediaCodec.extractFocalPoint(jpegData);
        check("focal point bounds", focal.focusX >= 0f && focal.focusX <= 1f && focal.focusY >= 0f && focal.focusY <= 1f);

        byte[] cropped = MediaCodec.smartCropImage(jpegData, 1.0f, MediaCodec.FMT_WEBP, 80f, false, 48, 0);
        check("smartCrop WebP", MediaCodec.sniff(cropped) == MediaCodec.KIND_WEBP);

        // 9. v1.2.0: perceptualHash, hammingDistance, inspectMetadataJson, trimImage, progressive JPEG
        BufferedImage scene = new BufferedImage(128, 96, BufferedImage.TYPE_INT_RGB);
        for (int y = 0; y < 96; y++) {
            for (int x = 0; x < 128; x++) {
                double dx = (x - 36.0) / 128.0;
                double dy = (y - 30.0) / 96.0;
                int rgb;
                if (dx * dx + dy * dy < 0.035) {
                    rgb = 0xF0D250;
                } else if (y > 60 + (int) (8 * Math.sin(x * 0.09))) {
                    rgb = 0x284B37;
                } else {
                    rgb = (0x20 << 16) | (((90 + y) & 0xFF) << 8) | 0xC8;
                }
                scene.setRGB(x, y, rgb);
            }
        }
        ByteArrayOutputStream sceneBos = new ByteArrayOutputStream();
        ImageIO.write(scene, "png", sceneBos);
        byte[] scenePng = sceneBos.toByteArray();
        byte[] sceneJpg = MediaCodec.optimizeJpeg(scenePng, 70f, 0, 0);

        MediaCodec.PerceptualHashResult h1 = MediaCodec.perceptualHash(scenePng);
        MediaCodec.PerceptualHashResult h2 = MediaCodec.perceptualHash(sceneJpg);
        check("phash hex length", h1.phashHex().length() == 16 && h1.dhashHex().length() == 16);
        check("phash self distance 0", MediaCodec.hammingDistance(h1.phash, h1.phash) == 0);
        check("phash similar <= 6", MediaCodec.hammingDistance(h1.phash, h2.phash) <= 6);
        check("dhash similar <= 6", MediaCodec.hammingDistance(h1.dhash, h2.dhash) <= 6);

        String metaJson = MediaCodec.inspectMetadataJson(scenePng);
        check("metadata JSON clean", metaJson.contains("\"has_privacy_risk\":false"));

        boolean hasSof2 = false;
        for (int i = 0; i + 1 < optJpg.length; i++) {
            if ((optJpg[i] & 0xFF) == 0xFF && (optJpg[i + 1] & 0xFF) == 0xC2) {
                hasSof2 = true;
                break;
            }
        }
        check("progressive JPEG SOF2", hasSof2);

        BufferedImage bordered = new BufferedImage(80, 60, BufferedImage.TYPE_INT_RGB);
        for (int y = 0; y < 60; y++) {
            for (int x = 0; x < 80; x++) {
                boolean inside = x >= 20 && x < 60 && y >= 15 && y < 45;
                bordered.setRGB(x, y, inside ? 0x2288EE : 0xFFFFFF);
            }
        }
        ByteArrayOutputStream borderBos = new ByteArrayOutputStream();
        ImageIO.write(bordered, "png", borderBos);
        byte[] trimmedPng = MediaCodec.trimImage(borderBos.toByteArray(), 4, MediaCodec.FMT_PNG, 80f, true, 0);
        BufferedImage decodedTrim = ImageIO.read(new java.io.ByteArrayInputStream(trimmedPng));
        check("trimImage cropped to 40x30", decodedTrim.getWidth() == 40 && decodedTrim.getHeight() == 30);

        System.out.println("ALL JAVA SMOKE TESTS PASSED");
    }

    static void check(String name, boolean ok) {
        if (!ok) {
            throw new AssertionError("FAILED: " + name);
        }
        System.out.println("ok: " + name);
    }
}
