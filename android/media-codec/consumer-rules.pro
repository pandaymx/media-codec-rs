# Keep JNI entry class and native methods intact under R8/ProGuard
-keep class io.github.pandaymx.mediacodec.MediaCodec {
    public static final <fields>;
    public static native <methods>;
}
-keep class io.github.pandaymx.mediacodec.MediaCodec$PaletteResult {
    *;
}
-keep class io.github.pandaymx.mediacodec.MediaCodec$FocalPointResult {
    *;
}
-keep class io.github.pandaymx.mediacodec.MediaCodec$PerceptualHashResult {
    *;
}
-keep class io.github.pandaymx.mediacodec.MediaCodecNative {
    *;
}
