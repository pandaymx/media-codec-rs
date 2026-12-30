//! MCF1 封帧格式与对外统一入口。
//!
//! ```text
//! offset  size  field
//! 0       4     magic "MCF1"
//! 4       1     codec   (0=Store 1=zstd 2=lz4 3=deflate)
//! 5       1     level   (统一档位, Store 恒为 0)
//! 6       1     flags   (bit0: 携带字典)
//! 7       1     reserved
//! 8       8     orig_len (u64 LE)
//! 16      4     dict_id  (字典的 CRC32, 无字典为 0)
//! 20      ...   payload
//! ```
//!
//! 帧头自描述, 便于跨端互操作与安全解压 (orig_len 校验 + 压缩炸弹防护)。
//! 压缩结果若大于原始数据 (已压缩媒体二次压缩的典型表现), 自动回退 Store 直通。

use crate::backends;
use crate::codec::Codec;
use crate::error::{CodecError, Result};
use crate::sniff::sniff;

/// 帧魔数。
pub const MAGIC: [u8; 4] = *b"MCF1";
/// 帧头长度。
pub const HEADER_LEN: usize = 20;
/// 解压输出安全上限, 防御畸形帧造成的内存耗尽。
pub const MAX_OUTPUT: u64 = 4 << 30; // 4 GiB

/// 解析出的帧头。
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct FrameHeader {
    pub codec: Codec,
    pub level: u8,
    pub has_dict: bool,
    pub orig_len: u64,
    pub dict_id: u32,
}

/// 编码帧头 (20 字节)。
pub fn encode_header(h: &FrameHeader) -> [u8; HEADER_LEN] {
    let mut out = [0u8; HEADER_LEN];
    out[..4].copy_from_slice(&MAGIC);
    out[4] = h.codec as u8;
    out[5] = h.level;
    out[6] = if h.has_dict { 0b0000_0001 } else { 0 };
    out[8..16].copy_from_slice(&h.orig_len.to_le_bytes());
    out[16..20].copy_from_slice(&h.dict_id.to_le_bytes());
    out
}

/// 解析帧头。
pub fn parse_header(data: &[u8]) -> Result<FrameHeader> {
    if data.len() < HEADER_LEN {
        return Err(CodecError::Corrupt("长度不足帧头"));
    }
    if data[..4] != MAGIC {
        return Err(CodecError::Corrupt("魔数不是 MCF1"));
    }
    let codec = Codec::from_id(data[4])?;
    Ok(FrameHeader {
        codec,
        level: data[5],
        has_dict: data[6] & 1 != 0,
        orig_len: u64::from_le_bytes(data[8..16].try_into().unwrap()),
        dict_id: u32::from_le_bytes(data[16..20].try_into().unwrap()),
    })
}

/// 带帧压缩 (统一入口)。
///
/// * `dict`: 仅 zstd 支持; `Some` 且非空时启用字典压缩。
/// * 压缩无收益时 (输出 >= 原始大小) 自动回退 Store 直通,
///   因此本函数的输出永远 <= `HEADER_LEN + src.len()`。
pub fn compress(codec: Codec, level: u8, src: &[u8], dict: Option<&[u8]>) -> Result<Vec<u8>> {
    let dict_bytes = dict.unwrap_or(&[]);
    let payload = backends::compress_raw(codec, level, src, dict_bytes)?;

    // 无收益回退: 典型场景是已压缩媒体二次压缩。
    let (codec_used, payload) = if codec != Codec::Store && payload.len() >= src.len() {
        (Codec::Store, src.to_vec())
    } else {
        (codec, payload)
    };

    let has_dict = codec_used.supports_dict() && !dict_bytes.is_empty();
    let header = FrameHeader {
        codec: codec_used,
        level: if codec_used == Codec::Store { 0 } else { codec_used.map_level(level) },
        has_dict,
        orig_len: src.len() as u64,
        dict_id: if has_dict { crate::dict::dict_id(dict_bytes) } else { 0 },
    };

    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&encode_header(&header));
    out.extend_from_slice(&payload);
    Ok(out)
}

/// `Auto` 模式: 先嗅探媒体格式, 已压缩格式直接 Store 直通,
/// 其余数据用指定编解码器压缩。多媒体场景的推荐入口。
pub fn compress_auto(level: u8, src: &[u8], dict: Option<&[u8]>) -> Result<Vec<u8>> {
    if sniff(src).is_incompressible() {
        return compress(Codec::Store, 0, src, None);
    }
    #[cfg(feature = "native")]
    {
        compress(Codec::Zstd, level, src, dict)
    }
    #[cfg(not(feature = "native"))]
    {
        let _ = dict;
        compress(Codec::Brotli, level, src, None)
    }
}

/// 带帧解压 (统一入口)。`dict` 为压缩时使用的同一份字典, 无字典传 `None`。
pub fn decompress(data: &[u8], dict: Option<&[u8]>) -> Result<Vec<u8>> {
    let h = parse_header(data)?;
    if h.orig_len > MAX_OUTPUT {
        return Err(CodecError::OutputLimitExceeded { limit: MAX_OUTPUT });
    }
    let payload = &data[HEADER_LEN..];

    let dict_bytes = if h.has_dict {
        let dict_bytes = dict.unwrap_or(&[]);
        if dict_bytes.is_empty() {
            return Err(CodecError::InvalidArg("该帧携带字典压缩, 必须提供字典"));
        }
        if crate::dict::dict_id(dict_bytes) != h.dict_id {
            return Err(CodecError::Corrupt("字典与帧头 dict_id 不匹配"));
        }
        dict_bytes
    } else {
        &[][..]
    };

    let out = backends::decompress_raw(h.codec, payload, Some(h.orig_len as usize), dict_bytes)?;
    if out.len() as u64 != h.orig_len {
        return Err(CodecError::Corrupt("解压结果长度与帧头不一致"));
    }
    Ok(out)
}

/// 带帧压缩的最坏情况大小 (含帧头)。
pub fn compress_bound(codec: Codec, src_len: usize) -> usize {
    HEADER_LEN + backends::compress_bound(codec, src_len)
}

/// 从帧头读出原始大小, 供接收方预分配缓冲。
pub fn original_len(data: &[u8]) -> Result<u64> {
    Ok(parse_header(data)?.orig_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deterministic_bytes(n: usize, seed: u64) -> Vec<u8> {
        // 无 rand 依赖的伪随机数据 (LFSR), 模拟不可压缩输入。
        let mut state = seed | 1;
        (0..n)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn header_roundtrip() {
        let h = FrameHeader {
            codec: Codec::Zstd,
            level: 7,
            has_dict: true,
            orig_len: 0x0123456789ABCDEF,
            dict_id: 0xDEADBEEF,
        };
        let bytes = encode_header(&h);
        assert_eq!(parse_header(&bytes).unwrap(), h);
        assert_eq!(HEADER_LEN, 20);
    }

    #[test]
    fn bad_magic_rejected() {
        let mut data = vec![0u8; 40];
        data[0] = b'X';
        assert!(parse_header(&data).is_err());
        assert!(parse_header(&[0u8; 3]).is_err());
    }

    #[test]
    fn framed_roundtrip_and_fallback() {
        // 可压缩数据: 正常压缩。
        let text = "the quick brown fox ".repeat(1000);
        let comp = compress(Codec::Zstd, 6, text.as_bytes(), None).unwrap();
        assert_eq!(original_len(&comp).unwrap() as usize, text.len());
        assert_eq!(decompress(&comp, None).unwrap(), text.as_bytes());

        // 不可压缩数据: 自动回退 Store, 输出只多 20 字节帧头。
        let noise = deterministic_bytes(64 * 1024, 42);
        let comp = compress(Codec::Zstd, 6, &noise, None).unwrap();
        let h = parse_header(&comp).unwrap();
        assert_eq!(h.codec, Codec::Store, "随机数据应回退 Store");
        assert_eq!(comp.len(), HEADER_LEN + noise.len());
        assert_eq!(decompress(&comp, None).unwrap(), noise);
    }

    #[test]
    fn auto_mode_stores_media_directly() {
        // 一段伪 JPEG: Auto 模式应识别并直通。
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpg.extend(deterministic_bytes(4096, 7));
        let comp = compress_auto(6, &jpg, None).unwrap();
        assert_eq!(parse_header(&comp).unwrap().codec, Codec::Store);
        assert_eq!(decompress(&comp, None).unwrap(), jpg);

        // 普通文本: Auto 模式正常用 zstd。
        let text = "hello compressed world ".repeat(100);
        let comp = compress_auto(3, text.as_bytes(), None).unwrap();
        assert_eq!(parse_header(&comp).unwrap().codec, Codec::Zstd);
        assert_eq!(decompress(&comp, None).unwrap(), text.as_bytes());
    }

    #[test]
    fn dict_frame_requires_matching_dict() {
        // 用可压缩的相似数据, 避免触发 Store 回退干扰字典路径的验证。
        let data: Vec<u8> = "IMGHEADER-mock-jpeg-variant-batch-2\nxxxxxxxx"
            .repeat(64)
            .into_bytes();
        let dict = vec![0u8; 512];
        let comp = compress(Codec::Zstd, 3, &data, Some(dict.as_slice())).unwrap();
        assert!(parse_header(&comp).unwrap().has_dict);

        // 缺字典 / 错字典 / 对字典
        assert!(decompress(&comp, None).is_err());
        let wrong = vec![1u8; 512];
        assert!(decompress(&comp, Some(wrong.as_slice())).is_err());
        assert_eq!(decompress(&comp, Some(dict.as_slice())).unwrap(), data);
    }

    #[test]
    fn store_fallback_drops_dict() {
        // 不可压缩数据 + 字典: 应触发 Store 回退, 且回退帧不携带字典。
        let noise = deterministic_bytes(64 * 1024, 4242);
        let dict = vec![0u8; 512];
        let comp = compress(Codec::Zstd, 3, &noise, Some(dict.as_slice())).unwrap();
        let h = parse_header(&comp).unwrap();
        assert_eq!(h.codec, Codec::Store);
        assert!(!h.has_dict);
        assert_eq!(decompress(&comp, Some(dict.as_slice())).unwrap(), noise);
    }

    #[test]
    fn bomb_protection() {
        // 伪帧: 声明 orig_len 超过 MAX_OUTPUT。
        let mut evil = Vec::new();
        evil.extend_from_slice(&encode_header(&FrameHeader {
            codec: Codec::Zstd,
            level: 3,
            has_dict: false,
            orig_len: (MAX_OUTPUT + 1),
            dict_id: 0,
        }));
        evil.extend_from_slice(b"junk");
        match decompress(&evil, None) {
            Err(CodecError::OutputLimitExceeded { .. }) => {}
            other => panic!("应触发压缩炸弹防护, 实际: {other:?}"),
        }
    }

    #[test]
    fn framed_bound_always_sufficient() {
        for &n in &[0usize, 1, 100, 64 * 1024] {
            let data = deterministic_bytes(n, 11);
            for codec in [Codec::Zstd, Codec::Lz4, Codec::Deflate, Codec::Store] {
                let bound = compress_bound(codec, n);
                let comp = compress(codec, 19, &data, None).unwrap();
                assert!(comp.len() <= bound, "{codec:?} n={n}: {} > {bound}", comp.len());
            }
        }
    }
}
