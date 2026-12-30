package io.github.pandaymx.mediacodec;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

final class MediaCodecNative {

    private static volatile boolean loaded;

    private MediaCodecNative() {}

    static void load() {
        if (loaded) {
            return;
        }
        synchronized (MediaCodecNative.class) {
            if (loaded) {
                return;
            }
            try {
                System.loadLibrary("mcodec_jni");
                loaded = true;
                return;
            } catch (UnsatisfiedLinkError ignore) {
                // Fall through to embedded native resource extraction.
            }
            String resource = embeddedResourcePath();
            try (InputStream in = MediaCodecNative.class.getResourceAsStream(resource)) {
                if (in == null) {
                    throw new UnsatisfiedLinkError(
                            "libmcodec_jni not found on java.library.path or classpath resource " + resource);
                }
                Path dir = Files.createTempDirectory("mcodec-native-");
                Path target = dir.resolve(embeddedLibName());
                Files.copy(in, target, StandardCopyOption.REPLACE_EXISTING);
                target.toFile().deleteOnExit();
                dir.toFile().deleteOnExit();
                System.load(target.toAbsolutePath().toString());
                loaded = true;
            } catch (IOException e) {
                throw new UnsatisfiedLinkError("Failed to extract embedded native lib: " + e.getMessage());
            }
        }
    }

    private static String embeddedLibName() {
        String os = System.getProperty("os.name", "").toLowerCase();
        if (os.contains("win")) {
            return "mcodec_jni.dll";
        }
        if (os.contains("mac") || os.contains("darwin")) {
            return "libmcodec_jni.dylib";
        }
        return "libmcodec_jni.so";
    }

    private static String embeddedResourcePath() {
        String arch = System.getProperty("os.arch", "").toLowerCase();
        String dir = arch.contains("aarch64") || arch.contains("arm64") ? "aarch64" : "x86_64";
        return "/native/" + dir + "/" + embeddedLibName();
    }
}
