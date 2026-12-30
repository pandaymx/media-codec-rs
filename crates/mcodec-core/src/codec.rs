//! 编解码器枚举与统一档位映射。
//!
//! 对外暴露统一的 1~19 档位, 由各后端自行解释:
//! - `Zstd`   : 1~19 直传 zstd 压缩级
//! - `Lz4`    : 1~3 走 LZ4 Fast (加速系数 1/4/16), 4~19 走 LZ4 HC (level-3)
//! - `Deflate`: 1~19 收敛到 zlib 的 1~9
//! - `Brotli` : 1~19 单调映射到 brotli 的 1~11
//! - `Store`  : 只封帧不压缩 (用于已压缩媒体的直通)

use crate::error::{CodecError, Result};

/// 统一档位下限。
pub const MIN_LEVEL: u8 = 1;
/// 统一档位上限。
pub const MAX_LEVEL: u8 = 19;
/// 默认档位 (平衡档)。
pub const DEFAULT_LEVEL: u8 = 6;

/// 编解码器。帧格式中的 codec 字节直接使用本枚举的判别值。
#[repr(u8)]
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum Codec {
    /// 仅封帧不压缩 (媒体直通 / 保底回退)。
    Store = 0,
    /// zstd, 默认推荐。
    Zstd = 1,
    /// lz4, 极速档。
    Lz4 = 2,
    /// deflate/zlib, 兼容存量系统。
    Deflate = 3,
    /// brotli, 纯 Rust 实现 (Web/文本/JSON 高压缩比)。
    Brotli = 4,
}

impl Codec {
    /// 按帧格式中的 codec 字节还原枚举。
    pub fn from_id(id: u8) -> Result<Codec> {
        match id {
            0 => Ok(Codec::Store),
            1 => Ok(Codec::Zstd),
            2 => Ok(Codec::Lz4),
            3 => Ok(Codec::Deflate),
            4 => Ok(Codec::Brotli),
            other => Err(CodecError::InvalidCodec(other)),
        }
    }

    /// 各编解码器的默认档位。
    pub fn default_level(self) -> u8 {
        match self {
            Codec::Store => 0,
            Codec::Zstd => 3,
            Codec::Lz4 => 1,
            Codec::Deflate => 6,
            Codec::Brotli => 4,
        }
    }

    /// 是否支持外挂字典。
    pub fn supports_dict(self) -> bool {
        matches!(self, Codec::Zstd)
    }

    /// 将统一档位收敛到该编解码器的有效范围。
    pub fn map_level(self, level: u8) -> u8 {
        match self {
            Codec::Store => 0,
            Codec::Zstd => level.clamp(MIN_LEVEL, MAX_LEVEL),
            Codec::Lz4 => level.clamp(MIN_LEVEL, MAX_LEVEL),
            Codec::Deflate => level.clamp(MIN_LEVEL, MAX_LEVEL).min(9),
            Codec::Brotli => {
                (((level.clamp(MIN_LEVEL, MAX_LEVEL) - 1) as u16 * 10 + 9) / 18 + 1).clamp(1, 11)
                    as u8
            }
        }
    }
}

/// 收敛任意输入档位到统一范围 1~19。
pub fn clamp_level(level: u8) -> u8 {
    level.clamp(MIN_LEVEL, MAX_LEVEL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_ids_roundtrip() {
        for id in [0u8, 1, 2, 3, 4] {
            let c = Codec::from_id(id).unwrap();
            assert_eq!(c as u8, id);
        }
        assert!(Codec::from_id(5).is_err());
        assert!(Codec::from_id(255).is_err());
    }

    #[test]
    fn level_mapping() {
        assert_eq!(Codec::Deflate.map_level(19), 9);
        assert_eq!(Codec::Deflate.map_level(1), 1);
        assert_eq!(Codec::Zstd.map_level(19), 19);
        assert_eq!(Codec::Lz4.map_level(200), 19);
        assert_eq!(Codec::Brotli.map_level(1), 1);
        assert_eq!(Codec::Brotli.map_level(6), 4);
        assert_eq!(Codec::Brotli.map_level(19), 11);
        assert_eq!(Codec::Store.map_level(9), 0);
    }

    #[test]
    fn dict_support() {
        assert!(Codec::Zstd.supports_dict());
        assert!(!Codec::Lz4.supports_dict());
        assert!(!Codec::Deflate.supports_dict());
        assert!(!Codec::Brotli.supports_dict());
        assert!(!Codec::Store.supports_dict());
    }
}
