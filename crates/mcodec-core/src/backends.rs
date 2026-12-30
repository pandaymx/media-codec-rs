//! 各编解码后端的 one-shot 压缩 / 解压实现。
//!
//! 源码级集成说明:
//! - `zstd-sys` / `lz4-sys` (`native` feature) 默认通过 `cc` 把官方 C 源码直接编进产物,
//!   不依赖系统安装的任何压缩库, 各平台行为一致。
//! - `flate2` 默认后端为 `miniz_oxide` (纯 Rust 的 zlib 兼容实现), `brotli` 同样纯 Rust,
//!   因此关闭 `native` feature 后 (`mcodec-wasm`) 零 C 依赖可直编 `wasm32-unknown-unknown`。
//!
//! lz4 块开启 `prepend_size`, 输出自带原始长度前缀, 裸块也能独立解压;
//! zstd 解压需要容量提示 (帧头 orig_len), 无提示时退化为流式解码 (不支持字典)。

use crate::codec::Codec;
use crate::error::{CodecError, Result};

/// 原始压缩 (不带 MCF 封帧)。
///
/// `dict` 仅 Zstd 支持; 传空切片表示不使用字典。
pub fn compress_raw(codec: Codec, level: u8, src: &[u8], dict: &[u8]) -> Result<Vec<u8>> {
    if !dict.is_empty() && !codec.supports_dict() {
        return Err(CodecError::UnsupportedDict { codec });
    }
    let level = codec.map_level(level);
    match codec {
        Codec::Store => Ok(src.to_vec()),
        Codec::Zstd => zstd_compress(src, level, dict),
        Codec::Lz4 => lz4_compress(src, level),
        Codec::Deflate => deflate_compress(src, level),
        Codec::Brotli => brotli_compress(src, level),
    }
}

/// 原始解压 (不带 MCF 封帧)。
///
/// `cap_hint` 为期望输出大小提示 (通常取帧头的 orig_len)。
/// lz4 块自带长度前缀, 提示仅作校验; zstd 无提示时走流式解码。
pub fn decompress_raw(
    codec: Codec,
    src: &[u8],
    cap_hint: Option<usize>,
    dict: &[u8],
) -> Result<Vec<u8>> {
    if !dict.is_empty() && !codec.supports_dict() {
        return Err(CodecError::UnsupportedDict { codec });
    }
    match codec {
        Codec::Store => Ok(src.to_vec()),
        Codec::Zstd => zstd_decompress(src, cap_hint, dict),
        Codec::Lz4 => lz4_decompress(src),
        Codec::Deflate => deflate_decompress(src, cap_hint),
        Codec::Brotli => brotli_decompress(src, cap_hint),
    }
}

/// 各后端的原始压缩最坏情况大小 (不含帧头)。
/// 封帧层在此基础上加帧头, 并保证 Store 回退后必然放得下。
pub fn compress_bound(codec: Codec, src_len: usize) -> usize {
    match codec {
        Codec::Store => src_len,
        Codec::Zstd => zstd_compress_bound(src_len),
        Codec::Lz4 => lz4_compress_bound(src_len),
        Codec::Deflate => src_len + (src_len >> 12) + (src_len >> 14) + (src_len >> 25) + 13,
        Codec::Brotli => src_len + (src_len >> 7) + 64,
    }
}

// ---------- zstd ----------

#[cfg(feature = "native")]
fn zstd_compress(src: &[u8], level: u8, dict: &[u8]) -> Result<Vec<u8>> {
    if dict.is_empty() {
        zstd::bulk::compress(src, level as i32)
    } else {
        zstd::bulk::Compressor::with_dictionary(level as i32, dict)
            .and_then(|mut c| c.compress(src))
    }
    .map_err(|e| CodecError::Backend(e.to_string()))
}

#[cfg(not(feature = "native"))]
fn zstd_compress(_src: &[u8], _level: u8, _dict: &[u8]) -> Result<Vec<u8>> {
    Err(CodecError::Backend("zstd requires native feature".into()))
}

#[cfg(feature = "native")]
fn zstd_decompress(src: &[u8], cap_hint: Option<usize>, dict: &[u8]) -> Result<Vec<u8>> {
    match cap_hint {
        Some(cap) => {
            let r = if dict.is_empty() {
                zstd::bulk::decompress(src, cap)
            } else {
                zstd::bulk::Decompressor::with_dictionary(dict)
                    .and_then(|mut d| d.decompress(src, cap))
            };
            r.map_err(|e| CodecError::Backend(e.to_string()))
        }
        // 无大小提示时走流式解码自愈 (仅无字典场景)。
        None => {
            if !dict.is_empty() {
                return Err(CodecError::InvalidArg("zstd 带字典解压需要输出大小提示"));
            }
            zstd::stream::decode_all(std::io::Cursor::new(src))
                .map_err(|e| CodecError::Backend(e.to_string()))
        }
    }
}

#[cfg(not(feature = "native"))]
fn zstd_decompress(_src: &[u8], _cap_hint: Option<usize>, _dict: &[u8]) -> Result<Vec<u8>> {
    Err(CodecError::Backend("zstd requires native feature".into()))
}

/// zstd 官方文档给出的最坏情况压缩大小公式。
/// `ZSTD_COMPRESSBOUND(n) = n + (n >> 8) + (n < 128KB ? ((128KB - n) >> 11) : 0)`
pub fn zstd_compress_bound(n: usize) -> usize {
    const KB: usize = 1024;
    let v = n + (n >> 8);
    if n < 128 * KB {
        v + ((128 * KB - n) >> 11)
    } else {
        v
    }
}

// ---------- lz4 ----------

#[cfg(feature = "native")]
fn lz4_compress_bound(src_len: usize) -> usize {
    lz4::block::compress_bound(src_len).unwrap_or(src_len.saturating_mul(2)) + 8
}

#[cfg(not(feature = "native"))]
fn lz4_compress_bound(src_len: usize) -> usize {
    src_len + (src_len / 255) + 24
}

#[cfg(feature = "native")]
fn lz4_compress(src: &[u8], level: u8) -> Result<Vec<u8>> {
    // 上游 lz4 1.10.0 的 LZ4_compress_HC 对空输入 (srcSize=0) 会段错误。
    if src.is_empty() {
        return lz4::block::compress(src, Some(lz4::block::CompressionMode::DEFAULT), true)
            .map_err(|e| CodecError::Backend(e.to_string()));
    }
    // 统一档位语义: 1~3 Fast 档 (加速系数越大越快、比越低), 4~19 HC 档。
    let mode = if level == 0 {
        lz4::block::CompressionMode::DEFAULT
    } else if level <= 3 {
        let accel: i32 = [1, 4, 16][(level - 1) as usize];
        lz4::block::CompressionMode::FAST(accel)
    } else {
        // HC 有效范围 3~12 (LZ4HC_CLEVEL_MAX), 超出部分收敛。
        lz4::block::CompressionMode::HIGHCOMPRESSION((level as i32 - 3).min(12))
    };
    lz4::block::compress(src, Some(mode), true).map_err(|e| CodecError::Backend(e.to_string()))
}

#[cfg(not(feature = "native"))]
fn lz4_compress(_src: &[u8], _level: u8) -> Result<Vec<u8>> {
    Err(CodecError::Backend("lz4 requires native feature".into()))
}

#[cfg(feature = "native")]
fn lz4_decompress(src: &[u8]) -> Result<Vec<u8>> {
    // compress 时 prepend_size=true, 这里传 None 由块前缀自描述。
    lz4::block::decompress(src, None).map_err(|e| CodecError::Backend(e.to_string()))
}

#[cfg(not(feature = "native"))]
fn lz4_decompress(_src: &[u8]) -> Result<Vec<u8>> {
    Err(CodecError::Backend("lz4 requires native feature".into()))
}

// ---------- deflate ----------

fn deflate_compress(src: &[u8], level: u8) -> Result<Vec<u8>> {
    let mut enc = flate2::write::ZlibEncoder::new(
        Vec::with_capacity(src.len() / 2 + 64),
        flate2::Compression::new(level as u32),
    );
    std::io::Write::write_all(&mut enc, src)?;
    enc.finish().map_err(|e| CodecError::Backend(e.to_string()))
}

fn deflate_decompress(src: &[u8], cap_hint: Option<usize>) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut dec = flate2::read::ZlibDecoder::new(src);
    let mut out = Vec::new();
    match cap_hint {
        // 有限流: 超过帧头声明长度即判损坏, 防压缩炸弹。
        Some(cap) => {
            dec.take(cap as u64 + 1).read_to_end(&mut out)?;
            if out.len() > cap {
                return Err(CodecError::Corrupt("解压结果超出帧头声明长度"));
            }
        }
        None => {
            dec.read_to_end(&mut out)?;
        }
    }
    Ok(out)
}

// ---------- brotli ----------

fn brotli_compress(src: &[u8], level: u8) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut out = Vec::with_capacity(src.len() / 2 + 64);
    {
        let mut enc = brotli::CompressorWriter::new(&mut out, 4096, level as u32, 22);
        enc.write_all(src)?;
        enc.flush()?;
    }
    Ok(out)
}

fn brotli_decompress(src: &[u8], cap_hint: Option<usize>) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut dec = brotli::Decompressor::new(src, 4096);
    let mut out = Vec::new();
    match cap_hint {
        Some(cap) => {
            dec.take(cap as u64 + 1).read_to_end(&mut out)?;
            if out.len() > cap {
                return Err(CodecError::Corrupt("解压结果超出帧头声明长度"));
            }
        }
        None => {
            dec.read_to_end(&mut out)?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_codecs() -> Vec<(Codec, u8)> {
        let mut v = vec![
            (Codec::Store, 0),
            (Codec::Deflate, 3),
            (Codec::Brotli, 4),
        ];
        #[cfg(feature = "native")]
        {
            v.push((Codec::Zstd, 1));
            v.push((Codec::Lz4, 2));
        }
        v
    }

    fn sample() -> Vec<u8> {
        let mut v = Vec::new();
        for i in 0..100_000u32 {
            v.extend_from_slice(
                format!("log-line-{}: user=active score={}\n", i % 997, i % 13).as_bytes(),
            );
        }
        v
    }

    #[test]
    fn roundtrip_all_codecs_all_level_ranges() {
        let data = sample();
        for (codec, _) in all_codecs() {
            for level in [1u8, 3, 6, 10, 19] {
                let comp = compress_raw(codec, level, &data, &[]).unwrap();
                let back = decompress_raw(codec, &comp, Some(data.len()), &[]).unwrap();
                assert_eq!(back, data, "{codec:?} level={level} roundtrip 失败");
            }
        }
    }

    #[test]
    fn compressible_data_shrinks() {
        let data = sample();
        for (codec, _) in all_codecs() {
            if codec == Codec::Store {
                continue;
            }
            let comp = compress_raw(codec, 6, &data, &[]).unwrap();
            assert!(
                comp.len() < data.len() / 4,
                "{codec:?} 压缩比异常: {} -> {}",
                data.len(),
                comp.len()
            );
        }
    }

    #[test]
    fn empty_input_roundtrip() {
        for (codec, _) in all_codecs() {
            let comp = compress_raw(codec, 3, &[], &[]).unwrap();
            let back = decompress_raw(codec, &comp, Some(0), &[]).unwrap();
            assert!(back.is_empty(), "{codec:?} 空输入 roundtrip 失败");
        }
    }

    #[test]
    fn unsupported_backends_reject_dict() {
        let target = b"IMGHEADER-mock-jpeg-variant\n".to_vec();
        for c in [Codec::Lz4, Codec::Deflate, Codec::Brotli, Codec::Store] {
            let err = compress_raw(c, 3, &target, &[0x01, 0x02, 0x03]).unwrap_err();
            assert!(
                matches!(err, CodecError::UnsupportedDict { .. }),
                "{c:?} 应拒绝字典, 实际: {err}"
            );
            assert!(decompress_raw(c, &target, Some(target.len()), &[0x01]).is_err());
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn lz4_level_segments_differ() {
        let data = sample();
        let fast = compress_raw(Codec::Lz4, 2, &data, &[]).unwrap();
        let hc = compress_raw(Codec::Lz4, 12, &data, &[]).unwrap();
        assert_ne!(fast, hc);
        assert!(decompress_raw(Codec::Lz4, &hc, Some(data.len()), &[]).unwrap() == data);
    }

    #[test]
    fn bounds_are_sufficient() {
        let data = sample();
        for (codec, _) in all_codecs() {
            for level in [1u8, 6, 19] {
                let bound = compress_bound(codec, data.len());
                let comp = compress_raw(codec, level, &data, &[]).unwrap();
                assert!(
                    comp.len() <= bound,
                    "{codec:?} level={level} 超出 bound: {} > {}",
                    comp.len(),
                    bound
                );
            }
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn lz4_empty_input_all_levels_regression() {
        for level in 1..=19u8 {
            let comp = compress_raw(Codec::Lz4, level, &[], &[]).unwrap();
            let back = decompress_raw(Codec::Lz4, &comp, Some(0), &[]).unwrap();
            assert!(back.is_empty(), "lz4 level={level} 空输入 roundtrip 失败");
        }
    }

    #[test]
    fn deflate_and_brotli_corrupt_rejected() {
        let comp = compress_raw(Codec::Deflate, 6, b"hello world hello world", &[]).unwrap();
        let mut corrupt = comp.clone();
        corrupt[2] ^= 0xff;
        assert!(deflate_decompress(&corrupt, None).is_err());

        let bcomp = compress_raw(Codec::Brotli, 6, b"hello world hello world", &[]).unwrap();
        let mut bcorrupt = bcomp.clone();
        bcorrupt[0] ^= 0xff;
        assert!(brotli_decompress(&bcorrupt, Some(23)).is_err());
    }
}
