//! 统一错误类型。

use thiserror::Error;

pub type Result<T> = std::result::Result<T, CodecError>;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("未知的编解码器 id: {0}")]
    InvalidCodec(u8),

    #[error("档位超出范围: {level} (有效范围 {min}~{max})")]
    InvalidLevel { level: u8, min: u8, max: u8 },

    #[error("输出缓冲区不足: 需要 {need} 字节, 实际 {have} 字节")]
    OutputTooSmall { need: usize, have: usize },

    #[error("数据损坏或不是 MCF1 格式: {0}")]
    Corrupt(&'static str),

    #[error("解压结果超过安全上限 ({limit} 字节), 疑似压缩炸弹")]
    OutputLimitExceeded { limit: u64 },

    #[error("不支持图片转码 (来源: {from:?}): {detail}")]
    UnsupportedTranscode {
        from: crate::MediaKind,
        detail: &'static str,
    },

    #[error("编解码器 {codec:?} 不支持字典压缩")]
    UnsupportedDict { codec: crate::Codec },

    #[error("后端压缩失败: {0}")]
    Backend(String),

    #[error("参数错误: {0}")]
    InvalidArg(&'static str),

    #[error("不支持该实况照片操作 (容器: {flavor:?}): {detail}")]
    UnsupportedMotion {
        flavor: crate::motion::MotionFlavor,
        detail: &'static str,
    },

    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
}
