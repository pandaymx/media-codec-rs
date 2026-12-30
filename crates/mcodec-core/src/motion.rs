//! 实况照片 (Motion Photo / Live Photo) 的解析、拆分与重组。
//!
//! 「实况照片」= 一张静图 + 一段短视频的组合封装, 常见三种容器形态:
//! - **GCamera 动态照片** (Google / Pixel / 大多数国产安卓 / 微信实况):
//!   一张 JPEG, 末尾 (EOI 之后) 追加 MP4, 由 XMP 元数据标记视频位置。
//!   新版用 `GCamera:MotionPhoto` + Container Item 目录; 旧版用
//!   `GCamera:MicroVideo` + `MicroVideoOffset` (文件尾到视频起点的距离)。
//! - **Samsung**: JPEG + SEF 封装的视频, 尾部有 `SEFH` / `SEFT` 标记。
//! - **iOS .livp**: zip 封装的 `HEIC + MOV` 对 (导出产物)。
//!
//! 压缩策略: 视频部分 (H.264/HEVC) 已是重压缩数据, v1 **原样保留**;
//! 静图部分重新编码 (JPEG→JPEG 有损, 保持容器兼容性——回填 WebP 会破坏
//! 相册/微信对动态照片的识别)。重组时视频封装字节逐位不动, 仅重写 XMP
//! 中的偏移/长度属性, 产物仍是相册可识别的动态照片。

use crate::error::{CodecError, Result};
use crate::sniff::{sniff, MediaKind};

/// 实况照片容器变体。数值不对外承诺稳定 (仅 Rust 层使用)。
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum MotionFlavor {
    /// GCamera 新版: XMP 含 `GCamera:MotionPhoto` + Container 目录。
    GCameraMotionPhoto,
    /// GCamera 旧版: XMP 含 `GCamera:MicroVideo` + `MicroVideoOffset`。
    GCameraMicroVideo,
    /// 三星 SEF 封装 (尾部 `SEFT` 标记)。
    SamsungSeft,
    /// iOS `.livp`: zip 封装的 HEIC + MOV 对。
    LivpZip,
}

/// 检测出的实况照片布局信息。
#[derive(Copy, Clone, Debug)]
pub struct MotionInfo {
    pub flavor: MotionFlavor,
    /// 静图部分长度: 对 JPEG 形态即 EOI 结束位置 `[0, still_len)`。
    /// LivpZip 恒为 0 (zip 整体语义, v1 不拆)。
    pub still_len: usize,
    /// 视频封装起点 (含厂商 wrapper, 如 SEF / padding 之后的 ftyp box)。
    /// LivpZip 恒为 0。
    pub tail_start: usize,
    /// `[tail_start, 文件尾)` 的字节数。
    pub tail_len: usize,
}

/// 实况照片静图重压参数。
#[derive(Copy, Clone, Debug)]
pub struct MotionOptions {
    /// 静图 JPEG 重编码质量 0~100, 默认 80。JPEG 无无损重编码 (会原样退出, 无意义)。
    pub quality: f32,
    /// 最长边降采样上限 (只缩不放大), 作用于静图部分。
    pub max_side: Option<u32>,
    /// 目标体积 (KB): 对「静图 + 视频封装」总体积二分 quality 逼近。
    /// 视频部分不参与压缩, 目标过小时会自然收敛到 q5 尽力而为。
    pub target_kb: Option<u32>,
}

impl Default for MotionOptions {
    fn default() -> Self {
        Self { quality: 80.0, max_side: None, target_kb: None }
    }
}

/// 一次实况照片重压的统计。
#[derive(Copy, Clone, Debug)]
pub struct MotionReport {
    pub flavor: MotionFlavor,
    pub still_before: usize,
    pub still_after: usize,
    /// 视频封装字节数 (v1 原样保留, 压缩前后一致)。
    pub tail_len: usize,
    pub total_before: usize,
    pub total_after: usize,
}

const XMP_NS: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// ftyp 搜索窗口: 视频封装起点距离静图 EOI 不会太远 (padding + SEF 头)。
const FTYP_WINDOW: usize = 1 << 20;

/// 检测是否为实况照片。非实况 (普通 JPEG / 其他格式) 返回 None。
pub fn detect_motion(data: &[u8]) -> Option<MotionInfo> {
    match sniff(data) {
        MediaKind::Jpeg => detect_jpeg_motion(data),
        // .livp: zip 里装着 HEIC + MOV
        MediaKind::ZipFamily
            if window_contains(data, b".HEIC") || window_contains(data, b".heic") =>
        {
            Some(MotionInfo { flavor: MotionFlavor::LivpZip, still_len: 0, tail_start: 0, tail_len: data.len() })
        }
        _ => None,
    }
}

fn detect_jpeg_motion(data: &[u8]) -> Option<MotionInfo> {
    let layout = parse_jpeg(data)?;
    let xmp = layout.xmp.as_ref().map(|x| &data[x.content.clone()]);
    let xmp_str = xmp.and_then(|b| std::str::from_utf8(b).ok());

    // ---- 变体判定: XMP 标记优先, 其次三星 SEFT ----
    let flavor = if xmp_str.is_some_and(|s| s.contains("GCamera:MotionPhoto")) {
        MotionFlavor::GCameraMotionPhoto
    } else if xmp_str.is_some_and(|s| s.contains("GCamera:MicroVideo")) {
        MotionFlavor::GCameraMicroVideo
    } else {
        let tail_window = &data[data.len().saturating_sub(8192)..];
        if window_contains(tail_window, b"SEFT") {
            MotionFlavor::SamsungSeft
        } else {
            return None; // 无任何实况标记: 就是普通 JPEG, 宁可放过不可错杀
        }
    };

    // ---- 视频封装定位: EOI 之后找 ftyp box (其前 4 字节是 box size) ----
    let search_end = data.len().min(layout.eoi_end + FTYP_WINDOW);
    let tail_start = find_ftyp(&data[layout.eoi_end..search_end])
        .map(|i| layout.eoi_end + i - 4)
        // MicroVideo 有偏移属性可兜底 (offset = 文件尾到视频起点的距离)
        .or_else(|| {
            if flavor == MotionFlavor::GCameraMicroVideo {
                let s = xmp_str?;
                let off: usize = attr_value(s, "GCamera:MicroVideoOffset")?.parse().ok()?;
                let start = data.len().checked_sub(off)?;
                (start >= layout.eoi_end).then_some(start)
            } else {
                None
            }
        })?;

    if data.len() - tail_start < 32 {
        return None; // 视频封装不至于这么小, 判定失败
    }
    Some(MotionInfo {
        flavor,
        still_len: layout.eoi_end,
        tail_start,
        tail_len: data.len() - tail_start,
    })
}

/// 拆分实况照片为 (静图, 视频封装, 布局信息)。
/// 视频封装字节原样返回 (含厂商 wrapper), 调用方可整体透传或另存。
pub fn split_motion(data: &[u8]) -> Result<(Vec<u8>, Vec<u8>, MotionInfo)> {
    let info =
        detect_motion(data).ok_or(CodecError::Corrupt("不是实况照片 (未检测到动图标记)"))?;
    if info.flavor == MotionFlavor::LivpZip {
        return Err(CodecError::UnsupportedMotion {
            flavor: info.flavor,
            detail: "v1 暂不支持 .livp 拆分 (需真实样本验证 zip 内部结构)",
        });
    }
    Ok((data[..info.still_len].to_vec(), data[info.tail_start..].to_vec(), info))
}

/// 重组实况照片: 重压后的静图 + 原样视频封装 + 重写 XMP 偏移。
///
/// * `still_jpeg`: 重编码后的完整 JPEG (可含/不含 XMP, 旧 XMP 会被替换)。
/// * `tail`: 拆分时得到的视频封装字节, **逐位原样回填**。
pub fn repack_motion(still_jpeg: &[u8], tail: &[u8], flavor: MotionFlavor) -> Result<Vec<u8>> {
    if tail.is_empty() {
        return Err(CodecError::InvalidArg("视频封装为空"));
    }
    match flavor {
        f @ (MotionFlavor::GCameraMotionPhoto | MotionFlavor::GCameraMicroVideo) => {
            repack_gcamera(still_jpeg, tail, f)
        }
        MotionFlavor::SamsungSeft => Err(CodecError::UnsupportedMotion {
            flavor: MotionFlavor::SamsungSeft,
            detail: "SEF 封装内部含偏移/校验字段, 回填需真实样本验证",
        }),
        MotionFlavor::LivpZip => Err(CodecError::UnsupportedMotion {
            flavor: MotionFlavor::LivpZip,
            detail: "v1 暂不支持 .livp 重组",
        }),
    }
}

fn repack_gcamera(still_jpeg: &[u8], tail: &[u8], flavor: MotionFlavor) -> Result<Vec<u8>> {
    let layout = parse_jpeg(still_jpeg).ok_or(CodecError::Corrupt("静图不是合法 JPEG"))?;
    // XMP 改写: 尽量原位修补 (保留拍摄时间等属性), 修补不了就整体合成。
    let old_xmp = layout
        .xmp
        .as_ref()
        .map(|x| std::str::from_utf8(&still_jpeg[x.content.clone()]).unwrap_or("").to_string());
    let new_xmp = match old_xmp.as_deref() {
        Some(x) if x.contains("GCamera:") => patch_gcamera_xmp(x, tail, flavor),
        _ => synthesize_gcamera_xmp(tail, flavor),
    };
    let still = rebuild_still_with_xmp(still_jpeg, &layout, new_xmp.as_bytes());
    Ok([still, tail.to_vec()].concat())
}

/// 一站式: 检测 → 拆分 → 静图重压 → 重组。输出仍是可识别的实况照片。
pub fn recompress_motion_photo(data: &[u8], opts: MotionOptions) -> Result<(Vec<u8>, MotionReport)> {
    let (still, tail, info) = split_motion(data)?;

    let still_new = match opts.target_kb {
        Some(kb) => encode_still_with_target(&still, &tail, kb, opts.max_side)?,
        None => {
            let img = decode_still(&still)?;
            let img = maybe_downscale(img, opts.max_side)?;
            encode_still_jpeg(&img, quality_u8(opts.quality))?
        }
    };

    let out = repack_motion(&still_new, &tail, info.flavor)?;
    let report = MotionReport {
        flavor: info.flavor,
        still_before: still.len(),
        still_after: still_new.len(),
        tail_len: tail.len(),
        total_before: data.len(),
        total_after: out.len(),
    };
    Ok((out, report))
}

// ---------------------------------------------------------------------------
// 内部: JPEG 分段解析与 XMP 操作
// ---------------------------------------------------------------------------

struct XmpSeg {
    /// 段起始 (FF E1 处)。
    seg_start: usize,
    /// XMP 包内容 (去掉 ns 头之后) 的字节范围。
    content: std::ops::Range<usize>,
}

struct JpegLayout {
    /// 扫描式数据起点 (SOS 段起始)。
    entropy_start: usize,
    /// EOI 之后的位置。
    eoi_end: usize,
    xmp: Option<XmpSeg>,
}

/// 解析 JPEG 分段, 定位 SOS 扫描数据、EOI 与 XMP APP1。
/// 借助熵编码的字节填充规则 (FF 后必跟 00 / RSTn), 扫描找 FFD9 是安全的。
fn parse_jpeg(data: &[u8]) -> Option<JpegLayout> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    let mut xmp = None;
    loop {
        if pos + 2 > data.len() || data[pos] != 0xFF {
            return None; // 分段流被破坏
        }
        let marker = data[pos + 1];
        if marker == 0xD9 {
            // EOI 出现在 SOS 之前: 非常规结构, 按损坏处理
            return None;
        }
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            pos += 2; // 独立标记, 无长度
            continue;
        }
        if pos + 4 > data.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        if seg_len < 2 || pos + 2 + seg_len > data.len() {
            return None;
        }
        if marker == 0xE1
            && xmp.is_none()
            && data[pos + 4..].starts_with(XMP_NS)
        {
            xmp = Some(XmpSeg {
                seg_start: pos,
                content: pos + 4 + XMP_NS.len()..pos + 2 + seg_len,
            });
        }
        if marker == 0xDA {
            // SOS: 其后是扫描式数据, 直接扫到 EOI。熵数据起点即 SOS 段起始。
            if let Some(i) = find_eoi(&data[pos + 2 + seg_len..]) {
                return Some(JpegLayout {
                    entropy_start: pos,
                    eoi_end: pos + 2 + seg_len + i + 2,
                    xmp,
                });
            }
            return None; // 找不到 EOI
        }
        pos += 2 + seg_len;
    }
}

fn find_eoi(data: &[u8]) -> Option<usize> {
    data.windows(2).position(|w| w == [0xFF, 0xD9])
}

/// 找 ISO-BMFF ftyp box: 返回 "ftyp" 的位置 (box size 在其前 4 字节)。
fn find_ftyp(data: &[u8]) -> Option<usize> {
    data.windows(4).position(|w| w == b"ftyp")
}

/// 用新 XMP 重建静图: 头部区段去掉旧 XMP、插入新 APP1, 熵数据 + EOI 原样拷贝。
fn rebuild_still_with_xmp(data: &[u8], layout: &JpegLayout, xmp_content: &[u8]) -> Vec<u8> {
    let mut seg = Vec::with_capacity(2 + 2 + XMP_NS.len() + xmp_content.len());
    seg.extend_from_slice(&[0xFF, 0xE1]);
    let seg_len = (2 + XMP_NS.len() + xmp_content.len()) as u16;
    seg.extend_from_slice(&seg_len.to_be_bytes());
    seg.extend_from_slice(XMP_NS);
    seg.extend_from_slice(xmp_content);

    let mut out = data[..2].to_vec(); // SOI
    let mut pos = 2usize;
    let mut inserted = false;
    while pos + 4 <= layout.entropy_start {
        let seg_len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        let seg_end = pos + 2 + seg_len;
        let is_old_xmp =
            layout.xmp.as_ref().is_some_and(|x| x.seg_start == pos);
        if !is_old_xmp && seg_end <= layout.entropy_start {
            out.extend_from_slice(&data[pos..seg_end]);
        }
        pos = seg_end;
        if !inserted {
            out.extend_from_slice(&seg); // 插在第一个段之后 (APP0/EXIF 之后亦合规)
            inserted = true;
        }
    }
    out.extend_from_slice(&data[layout.entropy_start..layout.eoi_end]);
    out
}

/// 原位修补 GCamera XMP 的偏移/长度属性; 找不到修补点则整体合成。
fn patch_gcamera_xmp(xmp: &str, tail: &[u8], flavor: MotionFlavor) -> String {
    let mut s = xmp.to_string();
    // MicroVideoOffset: 文件尾到视频起点的距离 = 视频封装长度 (视频紧贴文件尾)。
    if flavor == MotionFlavor::GCameraMicroVideo {
        s = match replace_num_attr(&s, "GCamera:MicroVideoOffset", tail.len()) {
            Some(v) => v,
            None => return synthesize_gcamera_xmp(tail, flavor),
        };
    }
    // Container 目录里 MotionPhoto 条目的 ItemLength。
    if flavor == MotionFlavor::GCameraMotionPhoto {
        s = match patch_item_length(&s, tail.len()) {
            Some(v) => v,
            None => return synthesize_gcamera_xmp(tail, flavor),
        };
    }
    s
}

/// 合成同时携带新旧两套标记的兼容 XMP (新式 Container + 旧式 MicroVideo)。
fn synthesize_gcamera_xmp(tail: &[u8], _flavor: MotionFlavor) -> String {
    format!(
        r#"<?xpacket begin="﻿" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:GCamera="http://ns.google.com/photos/1.0/camera/"
    GCamera:MotionPhoto="1"
    GCamera:MotionPhotoVersion="1"
    GCamera:MotionPhotoRecoverable="1"
    GCamera:MicroVideo="1"
    GCamera:MicroVideoVersion="1"
    GCamera:MicroVideoOffset="{offset}">
   <GCamera:Container>
    <rdf:Bag>
     <rdf:li GCamera:ItemQualifier="0" GCamera:ItemSemantic="MotionPhoto" GCamera:ItemLength="{len}"/>
    </rdf:Bag>
   </GCamera:Container>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#,
        offset = tail.len(),
        len = tail.len()
    )
}

/// 替换 `name="数字"` 形式的属性值。
fn replace_num_attr(xmp: &str, name: &str, value: usize) -> Option<String> {
    let pat = format!("{name}\"");
    let i = xmp.find(&pat)? + pat.len();
    let j = xmp[i..].find('"')? + i;
    if xmp[i..j].parse::<usize>().is_err() {
        return None; // 不是纯数字, 属性结构异常, 放弃修补
    }
    Some(format!("{}{}{}", &xmp[..i], value, &xmp[j..]))
}

/// 修补 Container 目录中 MotionPhoto 条目的 ItemLength (语义在前、长度在后的顺序)。
fn patch_item_length(xmp: &str, value: usize) -> Option<String> {
    let anchor = xmp.find("GCamera:ItemSemantic=\"MotionPhoto\"")? + "GCamera:ItemSemantic=\"MotionPhoto\"".len();
    let rest = &xmp[anchor..];
    let pat = "GCamera:ItemLength=\"";
    let k = rest.find(pat)? + pat.len();
    let start = anchor + k;
    let end = xmp[start..].find('"')? + start;
    if xmp[start..end].parse::<usize>().is_err() {
        return None;
    }
    Some(format!("{}{}{}", &xmp[..start], value, &xmp[end..]))
}

/// 取 `name="值"` 的属性值。
fn attr_value<'a>(xmp: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}\"");
    let i = xmp.find(&pat)? + pat.len();
    let j = xmp[i..].find('"')? + i;
    Some(&xmp[i..j])
}

// ---------------------------------------------------------------------------
// 内部: 静图重压 (JPEG→JPEG)
// ---------------------------------------------------------------------------

fn decode_still(still: &[u8]) -> Result<image::DynamicImage> {
    image::load_from_memory(still).map_err(|e| CodecError::Backend(format!("静图解码失败: {e}")))
}

fn maybe_downscale(
    mut img: image::DynamicImage,
    max_side: Option<u32>,
) -> Result<image::DynamicImage> {
    if let Some(ms) = max_side {
        if ms == 0 {
            return Err(CodecError::InvalidArg("max_side 不能为 0"));
        }
        let (w, h) = (img.width(), img.height());
        if w.max(h) > ms {
            img = img.resize(ms, ms, image::imageops::FilterType::Lanczos3);
        }
    }
    Ok(img)
}

fn quality_u8(q: f32) -> u8 {
    q.round().clamp(1.0, 100.0) as u8
}

fn encode_still_jpeg(img: &image::DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    enc.encode(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| CodecError::Backend(format!("JPEG 重编码失败: {e}")))?;
    Ok(out)
}

/// 目标体积: 对「静图 + 视频封装」总体积二分 quality (视频恒定, 实际在压静图)。
fn encode_still_with_target(
    still: &[u8],
    tail: &[u8],
    target_kb: u32,
    max_side: Option<u32>,
) -> Result<Vec<u8>> {
    let target = target_kb as f64 * 1024.0;
    let img = decode_still(still)?;
    let img = maybe_downscale(img, max_side)?;

    let attempt = |q: u8| -> Result<Vec<u8>> { encode_still_jpeg(&img, q) };

    // Luban 策略: q95 达标直用, 否则二分, 全超退 q5。
    let q95 = attempt(95)?;
    if (q95.len() + tail.len()) as f64 <= target {
        return Ok(q95);
    }
    let mut low = 5i32;
    let mut high = 95i32;
    let mut best: Option<Vec<u8>> = None;
    while low <= high {
        let mid = (low + high) / 2;
        let data = attempt(mid as u8)?;
        if (data.len() + tail.len()) as f64 <= target {
            best = Some(data);
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    match best {
        Some(data) => Ok(data),
        None => attempt(5),
    }
}

fn window_contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 照片感测试 JPEG: 平滑渐变 + 轻噪 (与 media 测试同款统计特性)。
    fn photo_jpeg(w: u32, h: u32) -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        let mut state = 0x9E37_79B9_7F4A_7C15u64 | 1;
        for (x, y, px) in img.enumerate_pixels_mut() {
            let r = (x * 255 / w.max(1)) as u8;
            let g = (y * 255 / h.max(1)) as u8;
            let b = ((x + y) / 3 % 256) as u8;
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let j = ((state >> 60) % 16) as i16 - 8;
            let cj = |c: u8| (c as i16 + j).clamp(0, 255) as u8;
            *px = image::Rgb([cj(r), cj(g), cj(b)]);
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        // q95 编码源, 给 q80 重压留出缩小空间 (write_to 默认 q75 会越压越大)
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 95)
            .encode_image(&image::DynamicImage::ImageRgb8(img))
            .unwrap();
        buf.into_inner()
    }

    /// 假 MP4: ftyp box + mdat 随机负载。
    fn fake_mp4() -> Vec<u8> {
        let mut v = b"\x00\x00\x00\x20ftypisom\x00\x00\x02\x00isomiso2avc1mp41".to_vec();
        v.extend_from_slice(b"\x00\x00\x00\x08free");
        let mdat_len = 2048u32 + 8;
        v.extend_from_slice(&mdat_len.to_be_bytes());
        v.extend_from_slice(b"mdat");
        let mut state = 0xDEAD_BEEFu64;
        for _ in 0..2048 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            v.push((state >> 24) as u8);
        }
        v
    }

    /// 往 JPEG 里注入带 GCamera XMP 的 APP1 段 (模拟厂商封装)。
    fn with_xmp(jpeg: &[u8], xmp_body: &str) -> Vec<u8> {
        let mut seg = Vec::new();
        seg.extend_from_slice(&[0xFF, 0xE1]);
        let seg_len = (2 + XMP_NS.len() + xmp_body.len()) as u16;
        seg.extend_from_slice(&seg_len.to_be_bytes());
        seg.extend_from_slice(XMP_NS);
        seg.extend_from_slice(xmp_body.as_bytes());
        // 插在 SOI 之后
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&seg);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    fn micro_video_xmp(mp4_len: usize) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:GCamera="http://ns.google.com/photos/1.0/camera/"
 GCamera:MicroVideo="1" GCamera:MicroVideoVersion="1" GCamera:MicroVideoOffset="{len}"/></rdf:RDF></x:xmpmeta>"#,
            len = mp4_len
        )
    }

    fn motion_photo_xmp(mp4_len: usize, still_len: usize) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:GCamera="http://ns.google.com/photos/1.0/camera/"
 GCamera:MotionPhoto="1" GCamera:MotionPhotoVersion="1"><GCamera:Container><rdf:Bag>
<rdf:li GCamera:ItemQualifier="0" GCamera:ItemSemantic="Generic" GCamera:ItemLength="{still}"/>
<rdf:li GCamera:ItemQualifier="1" GCamera:ItemSemantic="MotionPhoto" GCamera:ItemLength="{len}"/>
</rdf:Bag></GCamera:Container></rdf:Description></rdf:RDF></x:xmpmeta>"#,
            len = mp4_len,
            still = still_len
        )
    }

    #[test]
    fn plain_jpeg_not_motion() {
        let jpeg = photo_jpeg(64, 64);
        assert!(detect_motion(&jpeg).is_none());
        // 尾部有随机数据但无实况标记: 不算
        let mut junk = jpeg.clone();
        junk.extend_from_slice(&fake_mp4());
        assert!(detect_motion(&junk).is_none(), "无标记不判实况 (宁可放过)");
    }

    #[test]
    fn detects_micro_video() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(96, 96);
        let mut data = with_xmp(&jpeg, &micro_video_xmp(mp4.len()));
        data.extend_from_slice(&mp4);

        let info = detect_motion(&data).expect("应识别为 MicroVideo 实况");
        assert_eq!(info.flavor, MotionFlavor::GCameraMicroVideo);
        assert_eq!(info.tail_len, mp4.len());
        assert!(info.tail_start >= info.still_len);

        let (still, tail, _) = split_motion(&data).unwrap();
        assert_eq!(sniff(&still), MediaKind::Jpeg);
        assert_eq!(tail, mp4, "视频封装必须逐位一致");
    }

    #[test]
    fn detects_motion_photo_container() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(96, 96);
        let mut data = with_xmp(&jpeg, &motion_photo_xmp(mp4.len(), jpeg.len()));
        data.extend_from_slice(&mp4);

        let info = detect_motion(&data).expect("应识别为 MotionPhoto 实况");
        assert_eq!(info.flavor, MotionFlavor::GCameraMotionPhoto);
        assert_eq!(info.tail_len, mp4.len());
    }

    #[test]
    fn detects_samsung_seft() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(64, 64);
        let mut data = jpeg.clone();
        data.extend_from_slice(&mp4);
        data.extend_from_slice(b"SEFH\x00\x00\x00\x10dummy-sef-body");
        data.extend_from_slice(b"SEFT\x00\x00\x00\x08tail");

        let info = detect_motion(&data).expect("应识别为三星 SEF 实况");
        assert_eq!(info.flavor, MotionFlavor::SamsungSeft);
        let (still, tail, _) = split_motion(&data).unwrap();
        assert_eq!(sniff(&still), MediaKind::Jpeg);
        assert!(tail.starts_with(&mp4[..8]), "视频封装应从 ftyp box 开始");
    }

    #[test]
    fn detects_livp() {
        let mut zip = b"PK\x03\x04dummy".to_vec();
        zip.extend(std::iter::repeat_n(b'x', 64));
        zip.extend_from_slice(b"IMG_0001.HEIC PK\x01\x02 ...");
        let info = detect_motion(&zip).expect("应识别为 livp");
        assert_eq!(info.flavor, MotionFlavor::LivpZip);
        assert!(matches!(
            split_motion(&zip),
            Err(CodecError::UnsupportedMotion { flavor: MotionFlavor::LivpZip, .. })
        ));
    }

    #[test]
    fn recompress_micro_video_roundtrip() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(512, 384);
        let mut data = with_xmp(&jpeg, &micro_video_xmp(mp4.len()));
        data.extend_from_slice(&mp4);

        let (out, report) = recompress_motion_photo(&data, MotionOptions::default()).unwrap();
        assert_eq!(report.flavor, MotionFlavor::GCameraMicroVideo);
        assert_eq!(report.tail_len, mp4.len());
        assert!(
            out.len() < data.len(),
            "静图 q92→q80 重压应缩小: {} -> {}",
            data.len(),
            out.len()
        );

        // 产物仍被识别, 且视频封装逐位不变
        // (静图重编码会剥离原 XMP, 回填时合成双标记兼容 XMP, 故两种 flavor 均合法)
        let info2 = detect_motion(&out).expect("重组产物应仍是实况照片");
        assert!(
            matches!(info2.flavor, MotionFlavor::GCameraMicroVideo | MotionFlavor::GCameraMotionPhoto),
            "意外 flavor: {:?}", info2.flavor
        );
        let (_, tail2, _) = split_motion(&out).unwrap();
        assert_eq!(tail2, mp4, "重组后视频封装必须逐位一致");
    }

    #[test]
    fn recompress_container_roundtrip() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(512, 384);
        let mut data = with_xmp(&jpeg, &motion_photo_xmp(mp4.len(), jpeg.len()));
        data.extend_from_slice(&mp4);

        let (out, _) = recompress_motion_photo(&data, MotionOptions::default()).unwrap();
        let info2 = detect_motion(&out).expect("重组产物应仍是实况照片");
        assert_eq!(info2.flavor, MotionFlavor::GCameraMotionPhoto);
        let (_, tail2, _) = split_motion(&out).unwrap();
        assert_eq!(tail2, mp4);

        // XMP 里的 MotionPhoto ItemLength 应被更新为新封装长度
        let layout = parse_jpeg(&out).expect("重组产物静图应可解析");
        let xmp_content = &out[layout.xmp.expect("应含 XMP").content];
        let xmp_str = std::str::from_utf8(xmp_content).unwrap();
        assert!(xmp_str.contains(&format!("GCamera:ItemLength=\"{}\"", mp4.len())));
    }

    #[test]
    fn repack_into_bare_still_synthesizes_xmp() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(128, 128); // 无 XMP 的普通 JPEG
        let out = repack_motion(&jpeg, &mp4, MotionFlavor::GCameraMotionPhoto).unwrap();
        let info = detect_motion(&out).expect("合成 XMP 后应可识别");
        assert_eq!(info.flavor, MotionFlavor::GCameraMotionPhoto);
        assert_eq!(&out[out.len() - mp4.len()..], &mp4[..], "尾部逐位一致");
    }

    #[test]
    fn max_side_downscales_still_only() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(1000, 500);
        let mut data = with_xmp(&jpeg, &micro_video_xmp(mp4.len()));
        data.extend_from_slice(&mp4);

        let (out, _) = recompress_motion_photo(
            &data,
            MotionOptions { max_side: Some(250), ..MotionOptions::default() },
        )
        .unwrap();
        // 静图首帧分辨率应等比缩到 250x125
        let still_len = detect_motion(&out).unwrap().still_len;
        let img = image::load_from_memory(&out[..still_len]).unwrap();
        assert_eq!((img.width(), img.height()), (250, 125));
    }

    #[test]
    fn target_kb_counts_video_in() {
        let mp4 = fake_mp4(); // 2KB 视频
        let jpeg = photo_jpeg(1024, 768);
        let mut data = with_xmp(&jpeg, &micro_video_xmp(mp4.len()));
        data.extend_from_slice(&mp4);

        let (out, _) = recompress_motion_photo(
            &data,
            MotionOptions { target_kb: Some(60), ..MotionOptions::default() },
        )
        .unwrap();
        assert!(
            out.len() <= 60 * 1024,
            "总体积目标 60KB (含 2KB 视频): 实际 {} bytes",
            out.len()
        );
        assert!(detect_motion(&out).is_some(), "目标体积路径产物应仍可识别");
    }

    #[test]
    fn samsung_repack_rejected_but_split_ok() {
        let mp4 = fake_mp4();
        let jpeg = photo_jpeg(64, 64);
        let mut data = jpeg;
        data.extend_from_slice(&mp4);
        data.extend_from_slice(b"SEFT\x00\x00\x00\x08tail");
        let (still, tail, info) = split_motion(&data).unwrap();
        assert_eq!(info.flavor, MotionFlavor::SamsungSeft);
        assert!(!still.is_empty() && !tail.is_empty());
        let err = repack_motion(&still, &tail, MotionFlavor::SamsungSeft).unwrap_err();
        assert!(matches!(err, CodecError::UnsupportedMotion { .. }));
    }

    #[test]
    fn corrupt_jpeg_rejected() {
        let mp4 = fake_mp4();
        let err = split_motion(&mp4).unwrap_err();
        assert!(matches!(err, CodecError::Corrupt(_)));
    }
}
