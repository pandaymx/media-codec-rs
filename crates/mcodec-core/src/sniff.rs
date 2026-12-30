//! 多媒体格式嗅探。
//!
//! JPEG / PNG / MP4 / H.264 等格式内部已经是压缩数据, 再用通用压缩器压第二遍
//! 几乎没有收益 (通常 0~3%), 还白白消耗 CPU。本模块通过魔数识别这些格式,
//! 让上层在 `Auto` 模式下直接走 Store 直通, 避免无效压缩。

/// 媒体大类。数值即对外 (C ABI / JNI) 的 kind id, 保持稳定。
#[repr(i32)]
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum MediaKind {
    /// 无法识别, 视作可压缩的普通数据。
    Unknown = 0,
    // ---- 图片 (内部已压缩) ----
    Jpeg = 1,
    Png = 2,
    Gif = 3,
    Webp = 4,
    /// AVIF 静图 / 动图。
    Avif = 5,
    /// HEIC / HEIF (iPhone 默认格式)。
    Heic = 6,
    // ---- 音视频 (内部已压缩) ----
    /// MP4 容器 (含 H.264 / H.265 / AV1 等编码的视频)。
    Mp4 = 7,
    /// QuickTime 容器。
    Mov = 8,
    /// Matroska 容器。
    Mkv = 9,
    /// WebM (本质是 Matroska 子集)。
    Webm = 10,
    Mp3 = 11,
    Flac = 12,
    Ogg = 13,
    Wav = 14,
    // ---- 其他已压缩容器 ----
    /// zip / jar / apk / docx / xlsx 等 zip 系。
    ZipFamily = 15,
    SevenZip = 16,
    Gzip = 17,
    Zstd = 18,
    Xz = 19,
    Bzip2 = 20,
    /// woff2 字体 (brotli 内置)。
    Woff2 = 21,
    /// BMP 未压缩位图。
    Bmp = 22,
    /// TIFF 图片 (可能未压缩或 LZW/Deflate)。
    Tiff = 23,
}

impl MediaKind {
    pub fn from_id(id: i32) -> MediaKind {
        match id {
            1 => MediaKind::Jpeg,
            2 => MediaKind::Png,
            3 => MediaKind::Gif,
            4 => MediaKind::Webp,
            5 => MediaKind::Avif,
            6 => MediaKind::Heic,
            7 => MediaKind::Mp4,
            8 => MediaKind::Mov,
            9 => MediaKind::Mkv,
            10 => MediaKind::Webm,
            11 => MediaKind::Mp3,
            12 => MediaKind::Flac,
            13 => MediaKind::Ogg,
            14 => MediaKind::Wav,
            15 => MediaKind::ZipFamily,
            16 => MediaKind::SevenZip,
            17 => MediaKind::Gzip,
            18 => MediaKind::Zstd,
            19 => MediaKind::Xz,
            20 => MediaKind::Bzip2,
            21 => MediaKind::Woff2,
            22 => MediaKind::Bmp,
            23 => MediaKind::Tiff,
            _ => MediaKind::Unknown,
        }
    }

    /// 该格式内部是否已是压缩数据 (通用压缩器再压无收益)。
    pub fn is_incompressible(self) -> bool {
        !matches!(self, MediaKind::Unknown | MediaKind::Bmp | MediaKind::Tiff)
    }

    /// 是否为音视频 / 图片等多媒体容器 (区别于 zip 等通用压缩容器)。
    pub fn is_multimedia(self) -> bool {
        matches!(
            self,
            MediaKind::Jpeg
                | MediaKind::Png
                | MediaKind::Gif
                | MediaKind::Webp
                | MediaKind::Avif
                | MediaKind::Heic
                | MediaKind::Bmp
                | MediaKind::Tiff
                | MediaKind::Mp4
                | MediaKind::Mov
                | MediaKind::Mkv
                | MediaKind::Webm
                | MediaKind::Mp3
                | MediaKind::Flac
                | MediaKind::Ogg
                | MediaKind::Wav
        )
    }
}

fn starts_with(data: &[u8], magic: &[u8]) -> bool {
    data.len() >= magic.len() && &data[..magic.len()] == magic
}

/// 判定 ISO-BMFF 的 ftyp brand, 区分 MP4 / MOV / AVIF / HEIC。
/// brand 位于 4~7 字节的 "ftyp" 之后, 即字节 8~11。
fn iso_bmff_kind(data: &[u8]) -> Option<MediaKind> {
    if data.len() < 12 || &data[4..8] != b"ftyp" {
        return None;
    }
    let brand = &data[8..12.min(data.len())];
    let kind = match brand {
        b"avif" | b"avis" | b"av01" => MediaKind::Avif,
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs"
        | b"mif1" | b"msf1" | b"mif2" => MediaKind::Heic,
        b"qt  " => MediaKind::Mov,
        // isom / iso2 / mp41 / mp42 / mp4v / dash / msdh / avc1 等一律视作 MP4。
        _ => MediaKind::Mp4,
    };
    Some(kind)
}

/// 根据魔数嗅探媒体格式。数据不足 (长度 < 8) 一律返回 `Unknown`。
pub fn sniff(data: &[u8]) -> MediaKind {
    if data.len() < 8 {
        return MediaKind::Unknown;
    }
    // ---- 固定魔数优先 ----
    if starts_with(data, &[0xFF, 0xD8, 0xFF]) {
        return MediaKind::Jpeg;
    }
    if starts_with(data, &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return MediaKind::Png;
    }
    if starts_with(data, b"GIF87a") || starts_with(data, b"GIF89a") {
        return MediaKind::Gif;
    }
    // RIFF 系: WebP / WAV
    if starts_with(data, b"RIFF") {
        if data.len() >= 12 && &data[8..12] == b"WEBP" {
            return MediaKind::Webp;
        }
        if data.len() >= 12 && &data[8..12] == b"WAVE" {
            return MediaKind::Wav;
        }
        return MediaKind::Unknown;
    }
    // ISO-BMFF 系: MP4 / MOV / AVIF / HEIC
    if let Some(kind) = iso_bmff_kind(data) {
        return kind;
    }
    // EBML 系: Matroska / WebM (在前 96 字节内找 DocType 字符串)
    if starts_with(data, &[0x1A, 0x45, 0xDF, 0xA3]) {
        let head = &data[..data.len().min(96)];
        if window_contains(head, b"webm") {
            return MediaKind::Webm;
        }
        return MediaKind::Mkv;
    }
    // MP3: ID3v2 标签或 MPEG 帧头 (111x 同步 + 3 个版本位)
    if starts_with(data, b"ID3") {
        return MediaKind::Mp3;
    }
    if data[0] == 0xFF && (data[1] & 0xE0) == 0xE0 && (data[1] & 0x06) != 0 {
        return MediaKind::Mp3;
    }
    if starts_with(data, b"fLaC") {
        return MediaKind::Flac;
    }
    if starts_with(data, b"OggS") {
        return MediaKind::Ogg;
    }
    // 其他已压缩容器
    if starts_with(data, b"PK\x03\x04")
        || starts_with(data, b"PK\x05\x06")
        || starts_with(data, b"PK\x07\x08")
    {
        return MediaKind::ZipFamily;
    }
    if starts_with(data, b"7z\xBC\xAF\x27\x1C") {
        return MediaKind::SevenZip;
    }
    if starts_with(data, &[0x1F, 0x8B]) {
        return MediaKind::Gzip;
    }
    if starts_with(data, &[0x28, 0xB5, 0x2F, 0xFD]) {
        return MediaKind::Zstd;
    }
    if starts_with(data, &[0xFD, b'7', b'z', b'X', b'Z', 0x00]) {
        return MediaKind::Xz;
    }
    if starts_with(data, b"BZh") {
        return MediaKind::Bzip2;
    }
    if starts_with(data, b"wOF2") {
        return MediaKind::Woff2;
    }
    if data.len() >= 14 && &data[..2] == b"BM" && data[6..10] == [0, 0, 0, 0] {
        return MediaKind::Bmp;
    }
    if starts_with(data, b"II\x2A\x00") || starts_with(data, b"MM\x00\x2A") {
        return MediaKind::Tiff;
    }
    MediaKind::Unknown
}

fn window_contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_images() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0]), MediaKind::Jpeg);
        assert_eq!(
            sniff(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2]),
            MediaKind::Png
        );
        assert_eq!(sniff(b"GIF89a\xff\xff\xff"), MediaKind::Gif);
        let mut webp = b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec();
        webp.extend(std::iter::repeat_n(0, 16));
        assert_eq!(sniff(&webp), MediaKind::Webp);
        assert_eq!(
            sniff(b"BM\x36\x00\x00\x00\x00\x00\x00\x00\x36\x00\x00\x00"),
            MediaKind::Bmp
        );
        assert_eq!(sniff(b"II\x2A\x00\x08\x00\x00\x00"), MediaKind::Tiff);
        assert_eq!(sniff(b"MM\x00\x2A\x00\x00\x00\x08"), MediaKind::Tiff);
    }

    #[test]
    fn detects_video_containers() {
        let mp4 = b"\x00\x00\x00\x20ftypisom\x00\x00\x02\x00isomiso2avc1mp41".to_vec();
        assert_eq!(sniff(&mp4), MediaKind::Mp4);
        let mov = b"\x00\x00\x00\x20ftypqt  \x00\x00\x02\x00qt  ".to_vec();
        assert_eq!(sniff(&mov), MediaKind::Mov);
        let avif = b"\x00\x00\x00\x20ftypavif\x00\x00\x00\x00avifmif1miaf".to_vec();
        assert_eq!(sniff(&avif), MediaKind::Avif);
        let heic = b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00heicmif1heic".to_vec();
        assert_eq!(sniff(&heic), MediaKind::Heic);
        let webm = {
            let mut v = vec![0x1A, 0x45, 0xDF, 0xA3];
            v.extend(b"\x42\x82\x18\x53\x80\x67\x42\xB0\x81webm");
            v
        };
        assert_eq!(sniff(&webm), MediaKind::Webm);
        let mkv = {
            let mut v = vec![0x1A, 0x45, 0xDF, 0xA3];
            v.extend(b"\x42\x82\x18\x53\x80\x67\x42\xB0\x81matroska");
            v
        };
        assert_eq!(sniff(&mkv), MediaKind::Mkv);
    }

    #[test]
    fn detects_audio() {
        assert_eq!(sniff(b"ID3\x03\x00\x00\x00\x00\x00\x00"), MediaKind::Mp3);
        assert_eq!(sniff(&[0xFF, 0xFB, 0x90, 0x00, 0, 0, 0, 0]), MediaKind::Mp3);
        assert_eq!(sniff(b"fLaC\x00\x00\x00\x22"), MediaKind::Flac);
        assert_eq!(sniff(b"OggS\x00\x02\x00\x00"), MediaKind::Ogg);
        let wav = b"RIFF\x24\x00\x00\x00WAVEfmt ".to_vec();
        assert_eq!(sniff(&wav), MediaKind::Wav);
    }

    #[test]
    fn detects_compressed_containers() {
        assert_eq!(sniff(b"PK\x03\x04\x14\x00\x00\x00"), MediaKind::ZipFamily);
        assert_eq!(sniff(b"7z\xBC\xAF\x27\x1C\x00\x03"), MediaKind::SevenZip);
        assert_eq!(sniff(&[0x1F, 0x8B, 0x08, 0x00, 0, 0, 0, 0]), MediaKind::Gzip);
        assert_eq!(sniff(&[0x28, 0xB5, 0x2F, 0xFD, 0x00, 0, 0, 0]), MediaKind::Zstd);
        assert_eq!(sniff(&[0xFD, b'7', b'z', b'X', b'Z', 0x00, 0, 0]), MediaKind::Xz);
        assert_eq!(sniff(b"BZh91AY&SY"), MediaKind::Bzip2);
        assert_eq!(sniff(b"wOF2\x00\x01\x00\x00"), MediaKind::Woff2);
    }

    #[test]
    fn unknown_for_plain_data() {
        assert_eq!(sniff(b"hello world, plain text"), MediaKind::Unknown);
        assert_eq!(sniff(b"[]"), MediaKind::Unknown);
        assert_eq!(sniff(b"{\"json\":1}"), MediaKind::Unknown);
        // 短数据不嗅探
        assert_eq!(sniff(&[0xFF, 0xD8]), MediaKind::Unknown);
        assert_eq!(sniff(&[]), MediaKind::Unknown);
    }

    #[test]
    fn kind_ids_stable() {
        // 对外 ABI 稳定性: id 与枚举一一对应
        for id in 0..=23i32 {
            let k = MediaKind::from_id(id);
            assert_eq!(k as i32, id, "MediaKind id {id} 映射异常");
        }
        assert_eq!(MediaKind::from_id(999), MediaKind::Unknown);
        assert!(MediaKind::Png.is_incompressible());
        assert!(MediaKind::Png.is_multimedia());
        assert!(!MediaKind::Bmp.is_incompressible());
        assert!(MediaKind::Bmp.is_multimedia());
        assert!(!MediaKind::Tiff.is_incompressible());
        assert!(MediaKind::Tiff.is_multimedia());
        assert!(MediaKind::ZipFamily.is_incompressible());
        assert!(!MediaKind::ZipFamily.is_multimedia());
        assert!(!MediaKind::Unknown.is_incompressible());
    }
}
