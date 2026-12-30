//! zstd 字典压缩: 让通用压缩器在「同批次相似媒体」上产生真实收益。
//!
//! 适用场景: IM 批量缩略图、feeds 封面图集、同设备产出的同类截图等。
//! 单张已压缩图片再压缩无收益, 但**同一批**相似图片共享头部/量化表结构,
//! 用训练出的字典压整批, 通常能再省 10%~30%。批间相似度越高收益越大。

use crate::error::{CodecError, Result};

#[cfg(feature = "native")]
/// 从样本集训练 zstd 字典 (COVER 算法, 由源码级集成的 libzstd 提供)。
///
/// * `samples`: 同类样本, 建议几十到几百条, 每条几 KB 即可。
/// * `max_size`: 字典上限, 推荐常见值: 4KB(嵌入端) / 110KB(默认)。
pub fn train_dictionary(samples: &[&[u8]], max_size: usize) -> Result<Vec<u8>> {
    if samples.is_empty() {
        return Err(CodecError::InvalidArg("字典训练至少需要 1 个样本"));
    }
    zstd::dict::from_samples(samples, max_size).map_err(|e| CodecError::Backend(e.to_string()))
}

/// 字典指纹 (CRC32), 写入 MCF1 帧头的 `dict_id`, 解压侧校验字典一致性。
pub fn dict_id(dict: &[u8]) -> u32 {
    crc32fast::hash(dict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "native")]
    use crate::backends::{compress_raw, decompress_raw};
    #[cfg(feature = "native")]
    use crate::Codec;

    /// 模拟同批次相似图片: 共享头部结构 + 批内渐变内容。
    #[cfg(feature = "native")]
    fn mock_media_batch() -> Vec<Vec<u8>> {
        (0..64)
            .map(|i| {
                let mut v = b"IMGHEADER-mock-jpeg-variant-batch-0\x00\x00\x00".to_vec();
                v.extend_from_slice(format!("seg-{}\n", i % 16).as_bytes());
                v.extend(std::iter::repeat_n(b'x', 600));
                v
            })
            .collect()
    }

    #[cfg(feature = "native")]
    #[test]
    fn dict_shrinks_same_batch() {
        let batch = mock_media_batch();
        let samples: Vec<&[u8]> = batch.iter().take(48).map(|v| v.as_slice()).collect();
        let dict = train_dictionary(&samples, 8 * 1024).unwrap();

        // 留 16 条做"没见过的同批新数据"。
        let target = &batch[50];
        let with_dict = compress_raw(Codec::Zstd, 3, target, &dict).unwrap();
        let plain = compress_raw(Codec::Zstd, 3, target, &[]).unwrap();
        assert!(
            with_dict.len() < plain.len(),
            "字典应缩小相似样本: dict={} vs plain={}",
            with_dict.len(),
            plain.len()
        );

        let back = decompress_raw(Codec::Zstd, &with_dict, Some(target.len()), &dict).unwrap();
        assert_eq!(back, *target);
    }

    #[test]
    fn dict_id_stable_and_differs() {
        let a = b"dict-a".to_vec();
        let b = b"dict-b".to_vec();
        assert_eq!(dict_id(&a), dict_id(&a), "同字典指纹应稳定");
        assert_ne!(dict_id(&a), dict_id(&b));
    }

    #[cfg(feature = "native")]
    #[test]
    fn empty_samples_rejected() {
        assert!(train_dictionary(&[], 1024).is_err());
    }
}
