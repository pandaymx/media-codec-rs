//! Streaming chunked framing (`MCS1`) for large files and pipes.
//!
//! ```text
//! Stream header (12 bytes):
//!   [0..4)  magic "MCS1"
//!   [4]     codec   (0=Store 1=Zstd 2=Lz4 3=Deflate 4=Brotli)
//!   [5]     level   (1..=19, Store is 0)
//!   [6]     flags   (bit0: dictionary used)
//!   [7]     reserved
//!   [8..12) dict_id (u32 LE CRC32 of dictionary, 0 when unused)
//!
//! Per chunk:
//!   orig_len:    u32 LE (0 marks clean EOF sentinel)
//!   chunk_codec: u8     (Codec::Store when compression gives no savings)
//!   comp_len:    u32 LE
//!   crc32:       u32 LE (CRC32 of original uncompressed chunk)
//!   payload:     [u8; comp_len]
//! ```

use std::io::{Read, Write};

use crate::backends;
use crate::codec::Codec;
use crate::error::{CodecError, Result};
use crate::frame::MAX_OUTPUT;

/// Stream magic header.
pub const STREAM_MAGIC: [u8; 4] = *b"MCS1";
/// Default chunk size (1 MiB).
pub const DEFAULT_CHUNK_SIZE: usize = 1024 * 1024;
/// Maximum allowed chunk size (64 MiB).
pub const MAX_CHUNK_SIZE: usize = 64 * 1024 * 1024;

/// Summary statistics returned by [`compress_stream`] and [`decompress_stream`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub chunks: u64,
    pub stored_chunks: u64,
}

/// Returns `true` if `head` starts with the `MCS1` stream magic.
pub fn is_stream_frame(head: &[u8]) -> bool {
    head.len() >= 4 && head[..4] == STREAM_MAGIC
}

/// Compress data from `reader` into `writer` using chunked `MCS1` framing.
pub fn compress_stream<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    codec: Codec,
    level: u8,
    chunk_size: usize,
    dict: Option<&[u8]>,
) -> Result<StreamStats> {
    if chunk_size == 0 || chunk_size > MAX_CHUNK_SIZE {
        return Err(CodecError::InvalidArg("chunk_size must be in 1..=64 MiB"));
    }
    let dict_bytes = dict.unwrap_or(&[]);
    if !dict_bytes.is_empty() && !codec.supports_dict() {
        return Err(CodecError::UnsupportedDict { codec });
    }

    let mapped_level = codec.map_level(level);
    let has_dict = codec.supports_dict() && !dict_bytes.is_empty();
    let d_id = if has_dict { crate::dict::dict_id(dict_bytes) } else { 0 };

    let mut header = [0u8; 12];
    header[..4].copy_from_slice(&STREAM_MAGIC);
    header[4] = codec as u8;
    header[5] = mapped_level;
    header[6] = if has_dict { 1 } else { 0 };
    header[8..12].copy_from_slice(&d_id.to_le_bytes());
    writer.write_all(&header)?;

    let mut stats = StreamStats { bytes_out: 12, ..Default::default() };
    let mut buf = vec![0u8; chunk_size];

    loop {
        let n = read_full_or_eof(reader, &mut buf)?;
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        let crc = crc32fast::hash(chunk);
        let compressed = backends::compress_raw(codec, level, chunk, dict_bytes)?;
        let (chunk_codec, payload) = if codec != Codec::Store && compressed.len() >= n {
            stats.stored_chunks += 1;
            (Codec::Store, chunk)
        } else if codec == Codec::Store {
            stats.stored_chunks += 1;
            (Codec::Store, compressed.as_slice())
        } else {
            (codec, compressed.as_slice())
        };

        writer.write_all(&(n as u32).to_le_bytes())?;
        writer.write_all(&[chunk_codec as u8])?;
        writer.write_all(&(payload.len() as u32).to_le_bytes())?;
        writer.write_all(&crc.to_le_bytes())?;
        writer.write_all(payload)?;

        stats.bytes_in += n as u64;
        stats.bytes_out += (13 + payload.len()) as u64;
        stats.chunks += 1;
    }

    // EOF sentinel
    writer.write_all(&0u32.to_le_bytes())?;
    stats.bytes_out += 4;
    Ok(stats)
}

/// Decompress an `MCS1` chunked stream from `reader` into `writer`.
pub fn decompress_stream<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    dict: Option<&[u8]>,
) -> Result<StreamStats> {
    let mut header = [0u8; 12];
    reader.read_exact(&mut header).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            CodecError::Corrupt("stream header truncated")
        } else {
            CodecError::Io(e)
        }
    })?;
    if !is_stream_frame(&header) {
        return Err(CodecError::Corrupt("magic is not MCS1"));
    }
    let stream_codec = Codec::from_id(header[4])?;
    let has_dict = header[6] & 1 != 0;
    let expected_dict_id = u32::from_le_bytes(header[8..12].try_into().unwrap());
    let dict_bytes = dict.unwrap_or(&[]);

    if has_dict {
        if !stream_codec.supports_dict() {
            return Err(CodecError::Corrupt("stream claims dict for unsupported codec"));
        }
        if dict_bytes.is_empty() {
            return Err(CodecError::InvalidArg("stream requires a dictionary for decompression"));
        }
        if crate::dict::dict_id(dict_bytes) != expected_dict_id {
            return Err(CodecError::Corrupt("dictionary CRC32 mismatch"));
        }
    }

    let mut stats = StreamStats { bytes_in: 12, ..Default::default() };
    let mut payload_buf = Vec::new();

    loop {
        let mut orig_len_buf = [0u8; 4];
        reader.read_exact(&mut orig_len_buf).map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                CodecError::Corrupt("truncated stream: missing EOF sentinel")
            } else {
                CodecError::Io(e)
            }
        })?;
        stats.bytes_in += 4;
        let orig_len = u32::from_le_bytes(orig_len_buf) as usize;
        if orig_len == 0 {
            break;
        }
        if orig_len > MAX_CHUNK_SIZE {
            return Err(CodecError::OutputLimitExceeded { limit: MAX_CHUNK_SIZE as u64 });
        }
        let next_total = stats
            .bytes_out
            .checked_add(orig_len as u64)
            .ok_or(CodecError::OutputLimitExceeded { limit: MAX_OUTPUT })?;
        if next_total > MAX_OUTPUT {
            return Err(CodecError::OutputLimitExceeded { limit: MAX_OUTPUT });
        }

        let mut meta = [0u8; 9];
        reader.read_exact(&mut meta).map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                CodecError::Corrupt("truncated stream chunk header")
            } else {
                CodecError::Io(e)
            }
        })?;
        stats.bytes_in += 9;

        let chunk_codec = Codec::from_id(meta[0])?;
        if chunk_codec != Codec::Store && chunk_codec != stream_codec {
            return Err(CodecError::Corrupt("unexpected chunk codec in stream"));
        }
        let comp_len = u32::from_le_bytes(meta[1..5].try_into().unwrap()) as usize;
        let expected_crc = u32::from_le_bytes(meta[5..9].try_into().unwrap());
        let max_comp = backends::compress_bound(chunk_codec, orig_len).saturating_add(64);
        if comp_len > max_comp {
            return Err(CodecError::Corrupt("chunk compressed length exceeds bound"));
        }

        payload_buf.resize(comp_len, 0);
        reader.read_exact(&mut payload_buf).map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                CodecError::Corrupt("truncated stream chunk payload")
            } else {
                CodecError::Io(e)
            }
        })?;
        stats.bytes_in += comp_len as u64;

        let chunk_dict = if chunk_codec.supports_dict() && has_dict {
            dict_bytes
        } else {
            &[]
        };
        let raw = backends::decompress_raw(chunk_codec, &payload_buf, Some(orig_len), chunk_dict)?;
        if raw.len() != orig_len {
            return Err(CodecError::Corrupt("decompressed chunk length mismatch"));
        }
        if crc32fast::hash(&raw) != expected_crc {
            return Err(CodecError::Corrupt("chunk CRC32 mismatch"));
        }
        if chunk_codec == Codec::Store {
            stats.stored_chunks += 1;
        }
        writer.write_all(&raw)?;
        stats.bytes_out = next_total;
        stats.chunks += 1;
    }

    Ok(stats)
}

fn read_full_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn multi_chunk_roundtrip_all_codecs() {
        let mut src = Vec::new();
        for i in 0..4000u32 {
            src.extend_from_slice(format!("stream-record-{i:04}-payload-abcdef012345\n").as_bytes());
        }
        let mut codecs = vec![Codec::Store, Codec::Deflate, Codec::Brotli];
        #[cfg(feature = "native")]
        {
            codecs.push(Codec::Zstd);
            codecs.push(Codec::Lz4);
        }
        for codec in codecs {
            let mut compressed = Vec::new();
            let cstats =
                compress_stream(&mut Cursor::new(&src), &mut compressed, codec, 6, 4096, None)
                    .unwrap();
            assert!(is_stream_frame(&compressed));
            assert!(cstats.chunks > 2);
            if codec != Codec::Store {
                assert!(compressed.len() < src.len() / 2, "{codec:?} should shrink stream");
            }

            let mut back = Vec::new();
            let dstats = decompress_stream(&mut Cursor::new(&compressed), &mut back, None).unwrap();
            assert_eq!(back, src, "{codec:?} stream mismatch");
            assert_eq!(dstats.chunks, cstats.chunks);
            assert_eq!(dstats.bytes_out, src.len() as u64);
        }
    }

    #[test]
    fn empty_stream_roundtrip() {
        let mut compressed = Vec::new();
        let cstats =
            compress_stream(&mut Cursor::new(&[]), &mut compressed, Codec::Brotli, 4, 1024, None)
                .unwrap();
        assert_eq!(cstats.chunks, 0);
        let mut back = Vec::new();
        let dstats = decompress_stream(&mut Cursor::new(&compressed), &mut back, None).unwrap();
        assert!(back.is_empty());
        assert_eq!(dstats.chunks, 0);
    }

    #[test]
    fn incompressible_chunk_falls_back_to_store() {
        let mut state = 0xDEAD_BEEF_CAFE_BABEu64;
        let noise: Vec<u8> = (0..8192)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state & 0xFF) as u8
            })
            .collect();
        let mut compressed = Vec::new();
        let cstats =
            compress_stream(&mut Cursor::new(&noise), &mut compressed, Codec::Deflate, 6, 4096, None)
                .unwrap();
        assert_eq!(cstats.stored_chunks, 2);
        let mut back = Vec::new();
        decompress_stream(&mut Cursor::new(&compressed), &mut back, None).unwrap();
        assert_eq!(back, noise);
    }

    #[test]
    fn crc_corruption_and_truncation_rejected() {
        let src = b"repeat-me-".repeat(500);
        let mut compressed = Vec::new();
        compress_stream(&mut Cursor::new(&src), &mut compressed, Codec::Store, 0, 1024, None)
            .unwrap();

        let mut bad = compressed.clone();
        bad[30] ^= 0x01;
        let mut out = Vec::new();
        assert!(matches!(
            decompress_stream(&mut Cursor::new(&bad), &mut out, None),
            Err(CodecError::Corrupt(_))
        ));

        let truncated = &compressed[..compressed.len() - 4];
        out.clear();
        assert!(matches!(
            decompress_stream(&mut Cursor::new(truncated), &mut out, None),
            Err(CodecError::Corrupt(_))
        ));
    }

    #[cfg(feature = "native")]
    #[test]
    fn zstd_dictionary_stream_roundtrip() {
        let samples: Vec<Vec<u8>> = (0..48)
            .map(|i| format!("common-header-prefix-xyz-{i:02}-{}", "abcd".repeat(64)).into_bytes())
            .collect();
        let refs: Vec<&[u8]> = samples.iter().map(|s| s.as_slice()).collect();
        let dict = crate::dict::train_dictionary(&refs, 4096).unwrap();

        let src = samples[0].repeat(10);
        let mut compressed = Vec::new();
        compress_stream(&mut Cursor::new(&src), &mut compressed, Codec::Zstd, 4, 1024, Some(&dict))
            .unwrap();

        let mut back = Vec::new();
        decompress_stream(&mut Cursor::new(&compressed), &mut back, Some(&dict)).unwrap();
        assert_eq!(back, src);

        assert!(decompress_stream(&mut Cursor::new(&compressed), &mut Vec::new(), None).is_err());
    }
}
