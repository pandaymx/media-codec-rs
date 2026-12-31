//! Pure-Rust image metadata & privacy risk auditor (`EXIF` / `GPS` / `ICC` / `PNG text` / `Motion`).
//!
//! Reads container headers and metadata chunks without performing a full pixel decode.

use std::io::Cursor;

use exif::{In, Tag, Value};
use image::{ImageDecoder, ImageReader, Limits};
use moxcms::{ColorProfile, ProfileText};
use serde::Serialize;

use crate::error::{CodecError, Result};
use crate::media::DecodeLimits;
use crate::sniff::{sniff, MediaKind};

/// Parsed EXIF metadata summary.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ExifSummary {
    pub has_exif: bool,
    pub orientation: Option<u32>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens_model: Option<String>,
    pub software: Option<String>,
    pub datetime: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub has_gps: bool,
    pub gps_lat: Option<f64>,
    pub gps_lon: Option<f64>,
}

/// Embedded ICC color profile summary.
#[derive(Clone, Debug, Default, Serialize)]
pub struct IccSummary {
    pub present: bool,
    pub bytes: usize,
    pub color_space: Option<String>,
    pub description: Option<String>,
    pub is_wide_gamut: bool,
}

/// Full metadata & privacy audit summary for an encoded image file.
#[derive(Clone, Debug, Serialize)]
pub struct ImageMetadata {
    pub kind: String,
    pub bytes: usize,
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
    pub is_apng: bool,
    pub motion_flavor: Option<String>,
    pub icc: IccSummary,
    pub exif: ExifSummary,
    pub png_text_keys: Vec<String>,
    pub privacy_risks: Vec<String>,
    pub has_privacy_risk: bool,
}

/// Inspect image metadata, color profile, animation/motion markers, and privacy risks.
pub fn inspect_metadata(data: &[u8]) -> Result<ImageMetadata> {
    let kind = sniff(data);
    let is_apng = kind == MediaKind::Png && crate::anim::is_animated_png(data);
    let motion_flavor = crate::motion::detect_motion(data).map(|m| format!("{:?}", m.flavor));

    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| CodecError::Backend(format!("failed to sniff metadata format: {e}")))?;
    let def_limits = DecodeLimits::default();
    let mut img_limits = Limits::default();
    img_limits.max_image_width = Some(def_limits.max_width);
    img_limits.max_image_height = Some(def_limits.max_height);
    img_limits.max_alloc = Some(def_limits.max_alloc);
    reader.limits(img_limits);

    let mut decoder = reader
        .into_decoder()
        .map_err(|e| CodecError::Backend(format!("failed to open image header: {e}")))?;
    let (width, height) = decoder.dimensions();
    let has_alpha = decoder.color_type().has_alpha();
    let icc_bytes = decoder.icc_profile().ok().flatten();

    let icc = parse_icc(icc_bytes.as_deref());
    let exif = parse_exif(data);
    let png_text_keys = if kind == MediaKind::Png {
        scan_png_text_keys(data)
    } else {
        Vec::new()
    };

    let mut privacy_risks = Vec::new();
    if exif.has_gps {
        privacy_risks.push("GPS coordinates embedded".to_string());
    }
    if exif.make.is_some() || exif.model.is_some() {
        privacy_risks.push("Camera/device EXIF metadata".to_string());
    }
    if exif.artist.is_some() || exif.software.is_some() || exif.datetime.is_some() {
        privacy_risks.push("Author/software/timestamp EXIF".to_string());
    }
    if !png_text_keys.is_empty() {
        privacy_risks.push(format!("PNG text chunks ({})", png_text_keys.join(", ")));
    }
    if motion_flavor.is_some() {
        privacy_risks.push("Embedded Motion Photo video tail".to_string());
    }
    let has_privacy_risk = !privacy_risks.is_empty();

    Ok(ImageMetadata {
        kind: format!("{kind:?}"),
        bytes: data.len(),
        width,
        height,
        has_alpha,
        is_apng,
        motion_flavor,
        icc,
        exif,
        png_text_keys,
        privacy_risks,
        has_privacy_risk,
    })
}

/// Inspect image metadata and serialize the result as UTF-8 JSON.
pub fn inspect_metadata_json(data: &[u8]) -> Result<String> {
    let meta = inspect_metadata(data)?;
    serde_json::to_string(&meta).map_err(|e| CodecError::Backend(format!("JSON serialize failed: {e}")))
}

fn profile_text_to_string(text: &ProfileText) -> Option<String> {
    let raw = match text {
        ProfileText::PlainString(s) => s.as_str(),
        ProfileText::Localizable(list) => list.first().map(|l| l.value.as_str()).unwrap_or(""),
        ProfileText::Description(d) => {
            if !d.unicode_string.trim().is_empty() {
                d.unicode_string.as_str()
            } else {
                d.ascii_string.as_str()
            }
        }
    };
    let trimmed = raw.trim().trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn parse_icc(bytes: Option<&[u8]>) -> IccSummary {
    let Some(icc_bytes) = bytes.filter(|b| !b.is_empty()) else {
        return IccSummary::default();
    };
    let mut summary = IccSummary {
        present: true,
        bytes: icc_bytes.len(),
        ..Default::default()
    };
    if let Ok(profile) = ColorProfile::new_from_slice(icc_bytes) {
        summary.color_space = Some(format!("{:?}", profile.color_space));
        summary.description = profile.description.as_ref().and_then(profile_text_to_string);
        summary.is_wide_gamut = summary
            .description
            .as_deref()
            .map(|d| !d.to_ascii_lowercase().contains("srgb"))
            .unwrap_or(false);
    }
    summary
}

fn clean_exif_str(exif: &exif::Exif, tag: Tag) -> Option<String> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    let s = field.display_value().to_string();
    let trimmed = s.trim().trim_matches('"').trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn parse_gps_coord(exif: &exif::Exif, coord_tag: Tag, ref_tag: Tag, neg_ref: &str) -> Option<f64> {
    let field = exif.get_field(coord_tag, In::PRIMARY)?;
    let Value::Rational(vals) = &field.value else {
        return None;
    };
    if vals.len() < 3 || vals[0].denom == 0 || vals[1].denom == 0 || vals[2].denom == 0 {
        return None;
    }
    let deg = vals[0].num as f64 / vals[0].denom as f64;
    let min = vals[1].num as f64 / vals[1].denom as f64;
    let sec = vals[2].num as f64 / vals[2].denom as f64;
    let mut decimal = deg + min / 60.0 + sec / 3600.0;
    if let Some(ref_field) = exif.get_field(ref_tag, In::PRIMARY) {
        let r = ref_field.display_value().to_string();
        if r.trim().trim_matches('"').eq_ignore_ascii_case(neg_ref) {
            decimal = -decimal;
        }
    }
    decimal.is_finite().then_some(decimal)
}

fn parse_exif(data: &[u8]) -> ExifSummary {
    let Ok(exif) = exif::Reader::new().read_from_container(&mut Cursor::new(data)) else {
        return ExifSummary::default();
    };
    let orientation = exif
        .get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0));
    let gps_lat = parse_gps_coord(&exif, Tag::GPSLatitude, Tag::GPSLatitudeRef, "S");
    let gps_lon = parse_gps_coord(&exif, Tag::GPSLongitude, Tag::GPSLongitudeRef, "W");
    let has_gps = gps_lat.is_some()
        || gps_lon.is_some()
        || exif.get_field(Tag::GPSLatitude, In::PRIMARY).is_some()
        || exif.get_field(Tag::GPSLongitude, In::PRIMARY).is_some();

    ExifSummary {
        has_exif: true,
        orientation,
        make: clean_exif_str(&exif, Tag::Make),
        model: clean_exif_str(&exif, Tag::Model),
        lens_model: clean_exif_str(&exif, Tag::LensModel),
        software: clean_exif_str(&exif, Tag::Software),
        datetime: clean_exif_str(&exif, Tag::DateTimeOriginal)
            .or_else(|| clean_exif_str(&exif, Tag::DateTime)),
        artist: clean_exif_str(&exif, Tag::Artist),
        copyright: clean_exif_str(&exif, Tag::Copyright),
        has_gps,
        gps_lat,
        gps_lon,
    }
}

fn scan_png_text_keys(data: &[u8]) -> Vec<String> {
    const SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if data.len() < 8 || &data[..8] != SIG {
        return Vec::new();
    }
    let mut keys = Vec::new();
    let mut pos = 8usize;
    while pos + 12 <= data.len() && keys.len() < 64 {
        let len = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
            as usize;
        let tag = &data[pos + 4..pos + 8];
        let payload_start = pos + 8;
        let Some(payload_end) = payload_start.checked_add(len) else {
            break;
        };
        if payload_end + 4 > data.len() {
            break;
        }
        if matches!(tag, b"tEXt" | b"zTXt" | b"iTXt") {
            let chunk = &data[payload_start..payload_end];
            let nul = chunk.iter().position(|&b| b == 0).unwrap_or(chunk.len());
            if let Ok(key) = std::str::from_utf8(&chunk[..nul]) {
                let k = key.trim();
                if !k.is_empty() && !keys.iter().any(|existing| existing == k) {
                    keys.push(k.to_string());
                }
            }
        }
        if tag == b"IEND" {
            break;
        }
        pos = payload_end + 4;
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{transcode_image, OutputFormat, TranscodeOptions};
    use image::{DynamicImage, Rgb, RgbImage};

    fn insert_png_chunk(png_bytes: &[u8], tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut chunk = Vec::with_capacity(payload.len() + 12);
        chunk.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        chunk.extend_from_slice(tag);
        chunk.extend_from_slice(payload);
        let crc = crc32fast::hash(&chunk[4..]);
        chunk.extend_from_slice(&crc.to_be_bytes());

        let split = 8 + 25; // signature + IHDR
        let mut out = Vec::with_capacity(png_bytes.len() + chunk.len());
        out.extend_from_slice(&png_bytes[..split]);
        out.extend_from_slice(&chunk);
        out.extend_from_slice(&png_bytes[split..]);
        out
    }

    fn jpeg_with_exif_and_gps() -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(32, 24, Rgb([100, 150, 200])));
        let mut raw = Cursor::new(Vec::new());
        img.write_to(&mut raw, image::ImageFormat::Jpeg).unwrap();
        let raw = raw.into_inner();

        // Build minimal little-endian TIFF EXIF with Make, Orientation=6, and GPS IFD (lat 39°N, lon 116°E).
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset

        // IFD0: 3 entries (Make=0x010F, Orientation=0x0112, GPSInfoIFDPointer=0x8825)
        // IFD0 size: 2 + 3*12 + 4 = 42 bytes -> starts at 8, ends at 50
        let make_bytes = b"DemoCam\0"; // 8 bytes at offset 50
        let gps_ifd_off = 58u32;

        tiff.extend_from_slice(&3u16.to_le_bytes());
        // Make (ASCII, count=8, offset=50)
        tiff.extend_from_slice(&0x010Fu16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&50u32.to_le_bytes());
        // Orientation (SHORT, count=1, value=6)
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&6u16.to_le_bytes());
        tiff.extend_from_slice(&0u16.to_le_bytes());
        // GPSInfoIFDPointer (LONG, count=1, offset=58)
        tiff.extend_from_slice(&0x8825u16.to_le_bytes());
        tiff.extend_from_slice(&4u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&gps_ifd_off.to_le_bytes());
        // next IFD = 0
        tiff.extend_from_slice(&0u32.to_le_bytes());

        // offset 50: Make string
        tiff.extend_from_slice(make_bytes);
        assert_eq!(tiff.len(), gps_ifd_off as usize);

        // GPS IFD at offset 58: 4 entries (LatRef, Lat, LonRef, Lon)
        // size: 2 + 4*12 + 4 = 54 bytes -> ends at 112
        let lat_off = 112u32; // 3 rationals = 24 bytes
        let lon_off = 136u32; // 3 rationals = 24 bytes
        tiff.extend_from_slice(&4u16.to_le_bytes());
        // GPSLatitudeRef = "N\0"
        tiff.extend_from_slice(&0x0001u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&2u32.to_le_bytes());
        tiff.extend_from_slice(b"N\0\0\0");
        // GPSLatitude (RATIONAL, count=3)
        tiff.extend_from_slice(&0x0002u16.to_le_bytes());
        tiff.extend_from_slice(&5u16.to_le_bytes());
        tiff.extend_from_slice(&3u32.to_le_bytes());
        tiff.extend_from_slice(&lat_off.to_le_bytes());
        // GPSLongitudeRef = "E\0"
        tiff.extend_from_slice(&0x0003u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&2u32.to_le_bytes());
        tiff.extend_from_slice(b"E\0\0\0");
        // GPSLongitude (RATIONAL, count=3)
        tiff.extend_from_slice(&0x0004u16.to_le_bytes());
        tiff.extend_from_slice(&5u16.to_le_bytes());
        tiff.extend_from_slice(&3u32.to_le_bytes());
        tiff.extend_from_slice(&lon_off.to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());

        assert_eq!(tiff.len(), lat_off as usize);
        for (n, d) in [(39u32, 1u32), (54, 1), (15, 1)] {
            tiff.extend_from_slice(&n.to_le_bytes());
            tiff.extend_from_slice(&d.to_le_bytes());
        }
        assert_eq!(tiff.len(), lon_off as usize);
        for (n, d) in [(116u32, 1u32), (24, 1), (26, 1)] {
            tiff.extend_from_slice(&n.to_le_bytes());
            tiff.extend_from_slice(&d.to_le_bytes());
        }

        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let seg_len = (app1.len() + 2) as u16;
        let mut out = Vec::with_capacity(raw.len() + app1.len() + 4);
        out.extend_from_slice(&raw[..2]);
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&raw[2..]);
        out
    }

    #[test]
    fn clean_png_reports_no_privacy_risk() {
        let png = crate::media::tests::helper_png(32, 32);
        let meta = inspect_metadata(&png).unwrap();
        assert_eq!(meta.kind, "Png");
        assert_eq!((meta.width, meta.height), (32, 32));
        assert!(!meta.has_privacy_risk);
        assert!(meta.privacy_risks.is_empty());
    }

    #[test]
    fn detects_icc_and_png_text_chunks() {
        use std::io::Write;
        let base = crate::media::tests::helper_png(16, 16);
        let icc = ColorProfile::new_display_p3().encode().unwrap();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&icc).unwrap();
        let mut iccp = b"DisplayP3\0\0".to_vec();
        iccp.extend_from_slice(&z.finish().unwrap());

        let with_icc = insert_png_chunk(&base, b"iCCP", &iccp);
        let with_text = insert_png_chunk(&with_icc, b"tEXt", b"Author\0TestUser");

        let meta = inspect_metadata(&with_text).unwrap();
        assert!(meta.icc.present);
        assert_eq!(meta.png_text_keys, vec!["Author".to_string()]);
        assert!(meta.has_privacy_risk);
    }

    #[test]
    fn detects_exif_gps_and_verifies_strip_on_transcode() {
        let jpeg = jpeg_with_exif_and_gps();
        let meta = inspect_metadata(&jpeg).unwrap();
        assert!(meta.exif.has_exif);
        assert_eq!(meta.exif.orientation, Some(6));
        assert_eq!(meta.exif.make.as_deref(), Some("DemoCam"));
        assert!(meta.exif.has_gps);
        assert!((meta.exif.gps_lat.unwrap() - 39.904166).abs() < 0.01);
        assert!((meta.exif.gps_lon.unwrap() - 116.407222).abs() < 0.01);
        assert!(meta.has_privacy_risk);

        let cleaned = transcode_image(
            &jpeg,
            TranscodeOptions {
                format: OutputFormat::Jpeg,
                auto_orient: true,
                ..Default::default()
            },
        )
        .unwrap();
        let clean_meta = inspect_metadata(&cleaned).unwrap();
        assert!(!clean_meta.exif.has_exif);
        assert!(!clean_meta.exif.has_gps);
        assert!(!clean_meta.has_privacy_risk);
        assert_eq!((clean_meta.width, clean_meta.height), (24, 32));
    }
}
