//! `mcodec` — Cross-platform media & data compression CLI (`media-codec-rs`).

use std::fs::File;
use std::io::{BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use mcodec_core::{
    compress_auto, compress_bound, compress_stream, decompress, decompress_stream,
    generate_variants, group_similar_hashes, hamming_distance, hash_image_bytes, is_animated_png,
    inspect_metadata, is_stream_frame, perceptual_grade, perceptual_score_bytes, smart_crop_image,
    sniff, train_dictionary, Codec, ImageMetadata, MediaKind, OutputFormat, TranscodeOptions,
    VariantsOptions,
};
use rayon::prelude::*;
use serde::Serialize;

#[derive(Parser)]
#[command(
    name = "mcodec",
    version,
    about = "Cross-platform media & data compression CLI (Zstd/LZ4/Deflate/Brotli + WebP/AVIF/JPEG/PNG + GIF/APNG + Motion Photo + Smart Crop + SSIMULACRA2)",
    subcommand_required = true,
    arg_required_else_help = true
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CodecArg {
    /// Auto: passthrough already-compressed media, Zstd for compressible data.
    Auto,
    Zstd,
    Lz4,
    Deflate,
    Brotli,
    Store,
}

impl CodecArg {
    fn codec(&self) -> Option<Codec> {
        match self {
            CodecArg::Auto => None,
            CodecArg::Zstd => Some(Codec::Zstd),
            CodecArg::Lz4 => Some(Codec::Lz4),
            CodecArg::Deflate => Some(Codec::Deflate),
            CodecArg::Brotli => Some(Codec::Brotli),
            CodecArg::Store => Some(Codec::Store),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum FormatArg {
    Webp,
    Avif,
    Jpeg,
    Png,
    /// Preserve input image format (PNG->PNG, JPEG->JPEG, WebP->WebP; BMP/TIFF->WebP).
    Same,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Gaussian,
    Pixelate,
    PixelateGaussian,
}

impl From<ModeArg> for mcodec_core::BlurMode {
    fn from(m: ModeArg) -> Self {
        match m {
            ModeArg::Gaussian => mcodec_core::BlurMode::Gaussian,
            ModeArg::Pixelate => mcodec_core::BlurMode::Pixelate,
            ModeArg::PixelateGaussian => mcodec_core::BlurMode::PixelateGaussian,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Compress a file into an MCF1 frame or chunked MCS1 stream [alias: c]
    #[command(alias = "c")]
    Compress {
        input: PathBuf,
        output: PathBuf,
        #[arg(short, long, value_enum, default_value = "auto")]
        codec: CodecArg,
        /// Unified level 1..=19
        #[arg(short, long, default_value_t = mcodec_core::DEFAULT_LEVEL)]
        level: u8,
        /// Optional Zstd dictionary file
        #[arg(short, long)]
        dict: Option<PathBuf>,
        /// Use chunked MCS1 streaming format (low memory for large files)
        #[arg(long)]
        stream: bool,
        /// Chunk size in KiB for --stream mode (default: 1024 KiB)
        #[arg(long, default_value_t = 1024)]
        chunk_kb: usize,
    },
    /// Decompress an MCF1 frame or MCS1 stream (auto-detected by magic bytes) [alias: d]
    #[command(alias = "d")]
    Decompress {
        input: PathBuf,
        output: PathBuf,
        #[arg(short, long)]
        dict: Option<PathBuf>,
    },
    /// Sniff file format by magic bytes and suggest compression strategy
    Sniff { input: PathBuf },
    /// Train a Zstd dictionary from sample files/directories
    Train {
        #[arg(required = true)]
        samples: Vec<PathBuf>,
        #[arg(short, long, default_value = "dict.bin")]
        output: PathBuf,
        #[arg(long, default_value_t = 110 * 1024)]
        max_size: usize,
    },
    /// Benchmark codecs x levels on a sample file
    Bench {
        input: PathBuf,
        #[arg(short, long)]
        dict: Option<PathBuf>,
    },
    /// Transcode/optimize static images (file or directory batch), GIF/APNG, or Motion Photos [alias: t]
    #[command(alias = "t")]
    Transcode {
        /// Input file or directory (detected by magic bytes, extension-independent)
        input: PathBuf,
        /// Output file or directory (defaults to sibling file with target extension)
        output: Option<PathBuf>,
        /// Target format for static images
        #[arg(short, long, value_enum, default_value = "webp")]
        format: FormatArg,
        /// Lossy quality 0..=100 (for lossy PNG, tunes NeuQuant sampling factor)
        #[arg(long, default_value_t = 80.0)]
        quality: f32,
        /// Lossless mode (WebP / PNG only; conflicts with --target-kb / --min-ssim)
        #[arg(long)]
        lossless: bool,
        /// Proportional longest-edge downscale cap (never upscales)
        #[arg(long)]
        max_side: Option<u32>,
        /// Target file-size ceiling in KiB (lossy mode; conflicts with --lossless / --min-ssim)
        #[arg(long, conflicts_with_all = ["lossless", "min_ssim"])]
        target_kb: Option<u32>,
        /// Target minimum SSIMULACRA2 score 0..=100 (WebP/JPEG/PNG; conflicts with --lossless / --target-kb)
        #[arg(long, conflicts_with_all = ["lossless", "target_kb"])]
        min_ssim: Option<f32>,
        /// AVIF encoder speed 1..=10 (1=slowest/smallest, 10=fastest)
        #[arg(long, default_value_t = 6)]
        avif_speed: u8,
        /// Maximum palette colors 2..=256 for lossy quantized PNG
        #[arg(long, default_value_t = 256)]
        png_colors: u16,
        /// Floyd-Steinberg dithering strength 0.0..=1.0 for quantized PNG
        #[arg(long, default_value_t = 0.75)]
        png_dither: f32,
        /// Cap animated GIF/APNG frame rate (<=120 fps), merging frame durations
        #[arg(long)]
        max_fps: Option<f32>,
        /// Disable EXIF orientation baking (metadata is still stripped on re-encode)
        #[arg(long)]
        no_auto_orient: bool,
        /// Disable automatic RGB ICC profile -> sRGB conversion
        #[arg(long)]
        no_icc_srgb: bool,
        /// Disable progressive scans (use baseline JPEG with optimized Huffman tables)
        #[arg(long)]
        no_progressive: bool,
        /// Trim uniform or transparent outer borders before resizing/encoding
        #[arg(long)]
        trim: bool,
        /// Per-channel tolerance (0..=64) for --trim
        #[arg(long, default_value_t = 4)]
        trim_fuzz: u8,
        /// Write output even if encoded size >= input size
        #[arg(long)]
        force: bool,
        /// Worker threads for directory batch mode (0 = auto)
        #[arg(short = 'j', long, default_value_t = 0)]
        jobs: usize,
        /// Preview savings without writing output files
        #[arg(long)]
        dry_run: bool,
        /// Emit machine-readable JSON summary report
        #[arg(long)]
        json: bool,
    },
    /// Smart focal-point crop and encode (file or directory batch)
    Crop {
        /// Input image file or directory
        input: PathBuf,
        /// Output file or directory
        output: Option<PathBuf>,
        /// Target aspect ratio (e.g. 1:1, 4:3, 16:9, or decimal like 1.5)
        #[arg(long, default_value = "1:1")]
        aspect: String,
        /// Target output format
        #[arg(short, long, value_enum, default_value = "webp")]
        format: FormatArg,
        /// Lossy quality 0..=100
        #[arg(long, default_value_t = 80.0)]
        quality: f32,
        /// Lossless mode (WebP / PNG only)
        #[arg(long)]
        lossless: bool,
        /// Proportional longest-edge cap after cropping
        #[arg(long)]
        max_side: Option<u32>,
        /// Target file-size ceiling in KiB
        #[arg(long, conflicts_with_all = ["lossless", "min_ssim"])]
        target_kb: Option<u32>,
        /// Target minimum SSIMULACRA2 score 0..=100 (WebP/JPEG/PNG)
        #[arg(long, conflicts_with_all = ["lossless", "target_kb"])]
        min_ssim: Option<f32>,
        /// AVIF encoder speed 1..=10
        #[arg(long, default_value_t = 6)]
        avif_speed: u8,
        /// Maximum palette colors 2..=256 for lossy quantized PNG
        #[arg(long, default_value_t = 256)]
        png_colors: u16,
        /// Floyd-Steinberg dithering strength 0.0..=1.0
        #[arg(long, default_value_t = 0.75)]
        png_dither: f32,
        /// Disable EXIF orientation baking
        #[arg(long)]
        no_auto_orient: bool,
        /// Disable RGB ICC -> sRGB conversion
        #[arg(long)]
        no_icc_srgb: bool,
        /// Disable progressive JPEG scans
        #[arg(long)]
        no_progressive: bool,
        /// Trim uniform or transparent outer borders before cropping
        #[arg(long)]
        trim: bool,
        /// Per-channel tolerance (0..=64) for --trim
        #[arg(long, default_value_t = 4)]
        trim_fuzz: u8,
        /// Worker threads for directory batch mode (0 = auto)
        #[arg(short = 'j', long, default_value_t = 0)]
        jobs: usize,
        /// Preview without writing files
        #[arg(long)]
        dry_run: bool,
        /// Emit JSON report
        #[arg(long)]
        json: bool,
    },
    /// Compute SSIMULACRA2 perceptual quality score between two images
    Score {
        reference: PathBuf,
        candidate: PathBuf,
        /// Emit JSON output
        #[arg(long)]
        json: bool,
    },
    /// Inspect EXIF, GPS privacy risks, ICC gamut, PNG text chunks & motion markers (file or directory)
    Meta {
        input: PathBuf,
        /// Emit JSON report
        #[arg(long)]
        json: bool,
    },
    /// Find duplicate or visually similar images in a directory via perceptual hashing (pHash/dHash)
    Dedup {
        dir: PathBuf,
        /// Hashing algorithm: phash (DCT, default) or dhash (gradient)
        #[arg(long, default_value = "phash")]
        algo: String,
        /// Maximum Hamming distance (0..=64) to group as similar
        #[arg(long, default_value_t = 6)]
        threshold: u32,
        /// Worker threads (0 = auto)
        #[arg(short = 'j', long, default_value_t = 0)]
        jobs: usize,
        /// Emit JSON report
        #[arg(long)]
        json: bool,
    },
    /// Generate responsive multi-width x multi-format image variants + <picture> manifest.json
    Variants {
        /// Input image file or directory
        input: PathBuf,
        /// Output directory (defaults to <stem>-variants/ for single file)
        output: Option<PathBuf>,
        /// Comma-separated target widths (never upscales)
        #[arg(long, default_value = "320,640,1280")]
        widths: String,
        /// Comma-separated target formats (avif,webp,jpeg,png)
        #[arg(long, default_value = "avif,webp,jpeg")]
        formats: String,
        /// Lossy quality 0..=100
        #[arg(long, default_value_t = 80.0)]
        quality: f32,
        /// Optional minimum SSIMULACRA2 score for WebP/JPEG/PNG (AVIF uses --quality)
        #[arg(long)]
        min_ssim: Option<f32>,
        /// Optional smart-crop aspect ratio (e.g. 1:1, 16:9, 1.5)
        #[arg(long)]
        aspect: Option<String>,
        /// AVIF encoder speed 1..=10
        #[arg(long, default_value_t = 6)]
        avif_speed: u8,
        /// Maximum palette colors 2..=256 for quantized PNG
        #[arg(long, default_value_t = 256)]
        png_colors: u16,
        /// Floyd-Steinberg dithering strength 0.0..=1.0
        #[arg(long, default_value_t = 0.75)]
        png_dither: f32,
        /// Disable progressive JPEG scans
        #[arg(long)]
        no_progressive: bool,
        /// Trim uniform or transparent outer borders first
        #[arg(long)]
        trim: bool,
        /// Per-channel tolerance (0..=64) for --trim
        #[arg(long, default_value_t = 4)]
        trim_fuzz: u8,
        /// Worker threads for directory mode (0 = auto)
        #[arg(short = 'j', long, default_value_t = 0)]
        jobs: usize,
        /// Emit JSON summary report
        #[arg(long)]
        json: bool,
    },
    /// Blur/pixelate an image and emit WebP (privacy / moderation)
    Blur {
        input: PathBuf,
        output: Option<PathBuf>,
        #[arg(long, default_value_t = 80.0)]
        quality: f32,
        #[arg(long, default_value_t = 16.0)]
        div: f32,
        #[arg(long, default_value_t = 0.0)]
        sigma: f32,
        #[arg(long, value_enum, default_value = "gaussian")]
        mode: ModeArg,
    },
    /// Extract dominant color, gradient wash colors, contrast color & ThumbHash
    Palette { input: PathBuf },
    /// Encode image to compact ThumbHash (~28 bytes), optionally decoding back to a WebP preview
    Thumbhash {
        input: PathBuf,
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(long, default_value_t = 80.0)]
        quality: f32,
    },
}

#[derive(Serialize)]
struct BatchItem {
    input: String,
    output: Option<String>,
    status: String,
    mode: String,
    bytes_in: usize,
    bytes_out: usize,
    saved_pct: f64,
    elapsed_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    ssimulacra2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct BatchSummary {
    processed: usize,
    skipped: usize,
    failed: usize,
    bytes_before: u64,
    bytes_after: u64,
    saved_pct: f64,
    elapsed_ms: f64,
    dry_run: bool,
    items: Vec<BatchItem>,
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    match run(cli.command) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn resolve_target_format(arg: FormatArg, kind: MediaKind) -> OutputFormat {
    match arg {
        FormatArg::Webp => OutputFormat::Webp,
        FormatArg::Avif => OutputFormat::Avif,
        FormatArg::Jpeg => OutputFormat::Jpeg,
        FormatArg::Png => OutputFormat::Png,
        FormatArg::Same => match kind {
            MediaKind::Jpeg => OutputFormat::Jpeg,
            MediaKind::Png => OutputFormat::Png,
            _ => OutputFormat::Webp,
        },
    }
}

fn parse_aspect_ratio(spec: &str) -> Result<f32, Box<dyn std::error::Error>> {
    let trimmed = spec.trim();
    if let Some((w_str, h_str)) = trimmed.split_once(':') {
        let w: f32 = w_str.trim().parse()?;
        let h: f32 = h_str.trim().parse()?;
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
            return Err(format!("invalid aspect ratio '{spec}'").into());
        }
        return Ok(w / h);
    }
    let val: f32 = trimmed.parse()?;
    if !val.is_finite() || val <= 0.0 {
        return Err(format!("invalid aspect ratio '{spec}'").into());
    }
    Ok(val)
}

fn run(cmd: Command) -> Result<(), Box<dyn std::error::Error>> {
    match cmd {
        Command::Compress {
            input,
            output,
            codec,
            level,
            dict,
            stream,
            chunk_kb,
        } => {
            let dict = read_opt(dict)?;
            let t0 = Instant::now();
            if stream {
                let chunk_bytes = chunk_kb.saturating_mul(1024);
                let mut reader = BufReader::new(File::open(&input)?);
                let mut writer = BufWriter::new(File::create(&output)?);
                let use_codec = codec.codec().unwrap_or(Codec::Zstd);
                let stats = compress_stream(
                    &mut reader,
                    &mut writer,
                    use_codec,
                    level,
                    chunk_bytes,
                    dict.as_deref(),
                )?;
                std::io::Write::flush(&mut writer)?;
                let elapsed = t0.elapsed();
                eprintln!(
                    "{}: {} -> {} bytes ({:.1}x, {} chunks, {} stored, {:.1?}) -> {}",
                    input.display(),
                    stats.bytes_in,
                    stats.bytes_out,
                    stats.bytes_in as f64 / stats.bytes_out.max(1) as f64,
                    stats.chunks,
                    stats.stored_chunks,
                    elapsed,
                    output.display()
                );
            } else {
                let src = std::fs::read(&input)?;
                let out = match codec.codec() {
                    Some(c) => mcodec_core::compress(c, level, &src, dict.as_deref())?,
                    None => compress_auto(level, &src, dict.as_deref())?,
                };
                let elapsed = t0.elapsed();
                std::fs::write(&output, &out)?;
                eprintln!(
                    "{}: {} -> {} bytes ({:.1}x, {:.1?}) -> {}",
                    input.display(),
                    src.len(),
                    out.len(),
                    src.len() as f64 / out.len().max(1) as f64,
                    elapsed,
                    output.display()
                );
            }
        }
        Command::Decompress { input, output, dict } => {
            let dict = read_opt(dict)?;
            let t0 = Instant::now();
            let mut head = [0u8; 4];
            let head_len = File::open(&input)?.read(&mut head)?;
            if head_len >= 4 && is_stream_frame(&head) {
                let mut reader = BufReader::new(File::open(&input)?);
                let mut writer = BufWriter::new(File::create(&output)?);
                let stats = decompress_stream(&mut reader, &mut writer, dict.as_deref())?;
                std::io::Write::flush(&mut writer)?;
                eprintln!(
                    "{}: {} -> {} bytes ({} chunks, MCS1, {:.1?}) -> {}",
                    input.display(),
                    stats.bytes_in,
                    stats.bytes_out,
                    stats.chunks,
                    t0.elapsed(),
                    output.display()
                );
            } else {
                let src = std::fs::read(&input)?;
                let out = decompress(&src, dict.as_deref())?;
                std::fs::write(&output, &out)?;
                eprintln!(
                    "{}: {} -> {} bytes (MCF1, {:.1?}) -> {}",
                    input.display(),
                    src.len(),
                    out.len(),
                    t0.elapsed(),
                    output.display()
                );
            }
        }
        Command::Sniff { input } => {
            let src = std::fs::read(&input)?;
            let kind = sniff(&src);
            let is_apng = kind == MediaKind::Png && is_animated_png(&src);
            let (label, advice): (String, &str) = match kind {
                MediaKind::Unknown => {
                    ("Unknown".into(), "Compressible; recommend Zstd/Brotli level 3..9")
                }
                MediaKind::Bmp | MediaKind::Tiff => (
                    format!("{kind:?} (uncompressed/raw image)"),
                    "Compressible or transcode via `mcodec t` to WebP/AVIF/PNG/JPEG",
                ),
                MediaKind::Png if is_apng => (
                    "Png (APNG animated)".into(),
                    "Animated PNG; use `mcodec t` to transcode to animated WebP",
                ),
                k if k.is_multimedia() => (
                    format!("{k:?} (multimedia)"),
                    "Already compressed; transcode/optimize via `mcodec t` or batch with a Zstd dict",
                ),
                k => (format!("{k:?} (compressed container)"), "Store passthrough recommended"),
            };
            println!("file:   {}", input.display());
            println!("size:   {} bytes", src.len());
            println!("format: {label}");
            if let Some(info) = mcodec_core::detect_motion(&src) {
                match info.flavor {
                    mcodec_core::MotionFlavor::LivpZip => {
                        println!("motion: iOS .livp (zip HEIC+MOV), detection only");
                    }
                    f => println!(
                        "motion: {f:?}, still {} bytes + video tail {} bytes (`mcodec t` keeps video verbatim)",
                        info.still_len, info.tail_len
                    ),
                }
            }
            println!("advice: {advice}");
        }
        Command::Train { samples, output, max_size } => {
            let files = collect_files(&samples)?;
            if files.is_empty() {
                return Err("no sample files collected".into());
            }
            eprintln!("training Zstd dictionary from {} files...", files.len());
            let owned: Vec<Vec<u8>> = files
                .iter()
                .map(|f| {
                    std::fs::read(f)
                        .map(|d| d.into_iter().take(1024 * 1024).collect::<Vec<u8>>())
                })
                .collect::<Result<_, _>>()?;
            let slices: Vec<&[u8]> = owned.iter().map(|v| v.as_slice()).collect();
            let trained = train_dictionary(&slices, max_size)?;
            std::fs::write(&output, &trained)?;
            eprintln!("dictionary written to {}: {} bytes", output.display(), trained.len());
        }
        Command::Transcode {
            input,
            output,
            format,
            quality,
            lossless,
            max_side,
            target_kb,
            min_ssim,
            avif_speed,
            png_colors,
            png_dither,
            max_fps,
            no_auto_orient,
            no_icc_srgb,
            no_progressive,
            trim,
            trim_fuzz,
            force,
            jobs,
            dry_run,
            json,
        } => {
            let cfg = TranscodeCfg {
                format,
                quality,
                lossless,
                max_side,
                target_kb,
                min_ssim,
                avif_speed,
                png_colors,
                png_dither,
                max_fps,
                auto_orient: !no_auto_orient,
                convert_icc_to_srgb: !no_icc_srgb,
                jpeg_progressive: !no_progressive,
                trim,
                trim_fuzz: trim_fuzz.min(64),
                force,
                dry_run,
            };
            if input.is_dir() {
                run_batch_transcode(&input, output.as_deref(), cfg, jobs, json)?;
            } else {
                let item = process_single_transcode(&input, output.as_deref(), cfg);
                if json {
                    println!("{}", serde_json::to_string_pretty(&item)?);
                } else if item.status == "failed" {
                    return Err(item.error.unwrap_or_else(|| "transcode failed".into()).into());
                } else if item.status == "skipped" {
                    eprintln!(
                        "warning: {} ({} bytes) -> {} bytes (not smaller); skipping write (pass --force to override)",
                        item.input, item.bytes_in, item.bytes_out
                    );
                } else {
                    let prefix = if dry_run { "[dry-run] " } else { "" };
                    let ssim_note = item
                        .ssimulacra2
                        .map(|s| format!(", SSIMULACRA2={s:.2}"))
                        .unwrap_or_default();
                    println!(
                        "{prefix}{}: {} -> {} bytes (saved {:.1}%, {}{ssim_note}, {:.1}ms) -> {}",
                        item.input,
                        item.bytes_in,
                        item.bytes_out,
                        item.saved_pct,
                        item.mode,
                        item.elapsed_ms,
                        item.output.unwrap_or_default()
                    );
                }
            }
        }
        Command::Crop {
            input,
            output,
            aspect,
            format,
            quality,
            lossless,
            max_side,
            target_kb,
            min_ssim,
            avif_speed,
            png_colors,
            png_dither,
            no_auto_orient,
            no_icc_srgb,
            no_progressive,
            trim,
            trim_fuzz,
            jobs,
            dry_run,
            json,
        } => {
            let aspect_ratio = parse_aspect_ratio(&aspect)?;
            let cfg = CropCfg {
                aspect_ratio,
                format,
                quality,
                lossless,
                max_side,
                target_kb,
                min_ssim,
                avif_speed,
                png_colors,
                png_dither,
                auto_orient: !no_auto_orient,
                convert_icc_to_srgb: !no_icc_srgb,
                jpeg_progressive: !no_progressive,
                trim,
                trim_fuzz: trim_fuzz.min(64),
                dry_run,
            };
            if input.is_dir() {
                run_batch_crop(&input, output.as_deref(), cfg, jobs, json)?;
            } else {
                let item = process_single_crop(&input, output.as_deref(), cfg);
                if json {
                    println!("{}", serde_json::to_string_pretty(&item)?);
                } else if item.status == "failed" {
                    return Err(item.error.unwrap_or_else(|| "crop failed".into()).into());
                } else {
                    let prefix = if dry_run { "[dry-run] " } else { "" };
                    println!(
                        "{prefix}{}: {} -> {} bytes ({}, {:.1}ms) -> {}",
                        item.input,
                        item.bytes_in,
                        item.bytes_out,
                        item.mode,
                        item.elapsed_ms,
                        item.output.unwrap_or_default()
                    );
                }
            }
        }
        Command::Score { reference, candidate, json } => {
            let ref_bytes = std::fs::read(&reference)?;
            let cand_bytes = std::fs::read(&candidate)?;
            let score = perceptual_score_bytes(&ref_bytes, &cand_bytes)?;
            let grade = perceptual_grade(score);
            if json {
                let v = serde_json::json!({
                    "reference": reference.display().to_string(),
                    "candidate": candidate.display().to_string(),
                    "ssimulacra2": score,
                    "grade": grade,
                });
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!("SSIMULACRA2: {:.4} ({grade})", score);
            }
        }
        Command::Meta { input, json } => {
            run_meta(&input, json)?;
        }
        Command::Dedup {
            dir,
            algo,
            threshold,
            jobs,
            json,
        } => {
            run_dedup(&dir, &algo, threshold, jobs, json)?;
        }
        Command::Variants {
            input,
            output,
            widths,
            formats,
            quality,
            min_ssim,
            aspect,
            avif_speed,
            png_colors,
            png_dither,
            no_progressive,
            trim,
            trim_fuzz,
            jobs,
            json,
        } => {
            let width_list = parse_widths(&widths)?;
            let format_list = parse_formats(&formats)?;
            let aspect_ratio = match aspect.as_deref() {
                Some(s) => Some(parse_aspect_ratio(s)?),
                None => None,
            };
            let vopts = VariantsOptions {
                widths: width_list,
                formats: format_list,
                quality,
                avif_speed,
                png_colors,
                png_dither,
                jpeg_progressive: !no_progressive,
                min_ssim,
                auto_orient: true,
                convert_icc_to_srgb: true,
                trim,
                trim_fuzz: trim_fuzz.min(64),
                aspect_ratio,
                base_name: String::new(),
            };
            run_variants(&input, output.as_deref(), vopts, jobs, json)?;
        }
        Command::Blur { input, output, quality, div, sigma, mode } => {
            let src = std::fs::read(&input)?;
            let t0 = Instant::now();
            let sigma_opt = if sigma > 0.0 { Some(sigma) } else { None };
            let out_bytes = mcodec_core::blur_image(
                &src,
                mcodec_core::BlurOptions {
                    quality,
                    sigma_div: div,
                    sigma: sigma_opt,
                    mode: mode.into(),
                },
            )?;
            let elapsed = t0.elapsed();
            let out = output.unwrap_or_else(|| input.with_extension("webp"));
            std::fs::write(&out, &out_bytes)?;
            println!(
                "{}: {} -> {} bytes (saved {:.1}%, {:.1?}) -> {}",
                input.display(),
                src.len(),
                out_bytes.len(),
                (1.0 - out_bytes.len() as f64 / src.len().max(1) as f64) * 100.0,
                elapsed,
                out.display()
            );
        }
        Command::Palette { input } => {
            let src = std::fs::read(&input)?;
            let t0 = Instant::now();
            let pal = mcodec_core::extract_palette(&src)?;
            let th = mcodec_core::encode_thumbhash(&src)?;
            let elapsed = t0.elapsed();

            println!("file:     {} ({} bytes, {:.1?})", input.display(), src.len(), elapsed);
            println!("dominant: {} (ARGB: 0x{:08X})", fmt_rgb_hex(pal.dominant_argb), pal.dominant_argb);
            if pal.header_wash_hue >= 0.0 {
                println!("wash_hue: {:.1}°", pal.header_wash_hue);
            } else {
                println!("wash_hue: -1.0 (fallback)");
            }
            println!("wash_top: {} (ARGB: 0x{:08X})", fmt_rgb_hex(pal.wash_top_argb), pal.wash_top_argb);
            println!("wash_mid: {} (ARGB: 0x{:08X})", fmt_rgb_hex(pal.wash_mid_argb), pal.wash_mid_argb);
            println!("contrast: {} (ARGB: 0x{:08X})", fmt_rgb_hex(pal.contrast_argb), pal.contrast_argb);
            println!("content:  {} (ARGB: 0x{:08X})", fmt_rgb_hex(pal.content_text_argb), pal.content_text_argb);
            println!("thumbhash ({} bytes):", th.len());
            println!("  hex:    {}", to_hex(&th));
            println!("  base64: {}", to_base64(&th));
        }
        Command::Thumbhash { input, output, quality } => {
            let src = std::fs::read(&input)?;
            let kind = sniff(&src);
            let t0 = Instant::now();
            let hash = if matches!(
                kind,
                MediaKind::Jpeg
                    | MediaKind::Png
                    | MediaKind::Webp
                    | MediaKind::Gif
                    | MediaKind::Bmp
                    | MediaKind::Tiff
            ) {
                mcodec_core::encode_thumbhash(&src)?
            } else {
                src.clone()
            };
            let encode_elapsed = t0.elapsed();
            println!(
                "file: {} ({} bytes -> ThumbHash {} bytes, {:.1?})",
                input.display(),
                src.len(),
                hash.len(),
                encode_elapsed
            );
            println!("hex:    {}", to_hex(&hash));
            println!("base64: {}", to_base64(&hash));

            if let Some(out_path) = output {
                let t1 = Instant::now();
                let webp = mcodec_core::decode_thumbhash_to_webp(&hash, quality)?;
                let decode_elapsed = t1.elapsed();
                std::fs::write(&out_path, &webp)?;
                println!(
                    "preview: {} ({} bytes, WebP q{quality:.0}, {:.1?})",
                    out_path.display(),
                    webp.len(),
                    decode_elapsed
                );
            }
        }
        Command::Bench { input, dict } => {
            let src = std::fs::read(&input)?;
            let dict = read_opt(dict)?;
            println!("sample: {} ({} bytes)", input.display(), src.len());
            if let Some(d) = &dict {
                println!("dict:   {} bytes", d.len());
            }
            println!(
                "{:<10} {:>5} {:>12} {:>10} {:>12} {:>12}",
                "codec", "level", "compressed", "ratio", "enc(ms)", "dec(ms)"
            );
            let codecs = [
                ("zstd", Codec::Zstd),
                ("lz4", Codec::Lz4),
                ("deflate", Codec::Deflate),
                ("brotli", Codec::Brotli),
            ];
            for (name, codec) in codecs {
                for level in [1u8, 3, 6, 12, 19] {
                    let t0 = Instant::now();
                    let use_dict = dict.as_deref().filter(|_| codec.supports_dict());
                    let comp = mcodec_core::compress(codec, level, &src, use_dict)?;
                    let ct = t0.elapsed();
                    let t1 = Instant::now();
                    let back = decompress(&comp, use_dict)?;
                    let dt = t1.elapsed();
                    if back != src {
                        return Err(format!("{name} level={level} roundtrip mismatch").into());
                    }
                    debug_assert!(comp.len() <= compress_bound(codec, src.len()));
                    println!(
                        "{:<10} {:>5} {:>12} {:>9.1}x {:>12.2} {:>12.2}",
                        name,
                        level,
                        comp.len(),
                        src.len() as f64 / comp.len().max(1) as f64,
                        ct.as_secs_f64() * 1000.0,
                        dt.as_secs_f64() * 1000.0
                    );
                }
            }
            let t0 = Instant::now();
            let auto = compress_auto(6, &src, None)?;
            let dt = t0.elapsed();
            let kind = sniff(&src);
            println!(
                "\nauto(level=6): {} bytes, sniff={:?}, {:.2?}{}",
                auto.len(),
                kind,
                dt,
                if kind.is_incompressible() { " (passthrough)" } else { "" }
            );
        }
    }
    Ok(())
}

#[derive(Copy, Clone)]
struct TranscodeCfg {
    format: FormatArg,
    quality: f32,
    lossless: bool,
    max_side: Option<u32>,
    target_kb: Option<u32>,
    min_ssim: Option<f32>,
    avif_speed: u8,
    png_colors: u16,
    png_dither: f32,
    max_fps: Option<f32>,
    auto_orient: bool,
    convert_icc_to_srgb: bool,
    jpeg_progressive: bool,
    trim: bool,
    trim_fuzz: u8,
    force: bool,
    dry_run: bool,
}

#[derive(Copy, Clone)]
struct CropCfg {
    aspect_ratio: f32,
    format: FormatArg,
    quality: f32,
    lossless: bool,
    max_side: Option<u32>,
    target_kb: Option<u32>,
    min_ssim: Option<f32>,
    avif_speed: u8,
    png_colors: u16,
    png_dither: f32,
    auto_orient: bool,
    convert_icc_to_srgb: bool,
    jpeg_progressive: bool,
    trim: bool,
    trim_fuzz: u8,
    dry_run: bool,
}

fn process_single_transcode(input: &Path, output: Option<&Path>, cfg: TranscodeCfg) -> BatchItem {
    let t0 = Instant::now();
    let res = (|| -> Result<(PathBuf, usize, usize, String, Option<f64>, bool), Box<dyn std::error::Error>> {
        let src = std::fs::read(input)?;
        let bytes_in = src.len();
        let kind = sniff(&src);
        let (out_bytes, mode, default_ext, ssim) = if let Some(info) = mcodec_core::detect_motion(&src)
        {
            if info.flavor == mcodec_core::MotionFlavor::LivpZip {
                return Err(".livp (iOS Live Photo) transcoding is not supported yet".into());
            }
            if cfg.lossless {
                return Err("Motion Photo still recompression is lossy JPEG; --lossless unsupported".into());
            }
            let (out_bytes, report) = mcodec_core::recompress_motion_photo(
                &src,
                mcodec_core::MotionOptions {
                    quality: cfg.quality,
                    max_side: cfg.max_side,
                    target_kb: cfg.target_kb,
                },
            )?;
            let m = format!(
                "motion {:?}: {}->{}B + video {}B",
                report.flavor, report.still_before, report.still_after, report.tail_len
            );
            (out_bytes, m, "jpg", None)
        } else if mcodec_core::can_transcode_anim(&src) {
            if cfg.target_kb.is_some() || cfg.min_ssim.is_some() {
                return Err("animated transcoding does not support --target-kb / --min-ssim".into());
            }
            let src_label = if kind == MediaKind::Gif { "GIF" } else { "APNG" };
            let out_bytes = mcodec_core::transcode_anim_to_webp(
                &src,
                mcodec_core::AnimTranscodeOptions {
                    quality: cfg.quality,
                    lossless: cfg.lossless,
                    max_side: cfg.max_side,
                    max_fps: cfg.max_fps,
                    dedup_frames: true,
                },
            )?;
            let mut m = if cfg.lossless {
                format!("{src_label}->WebP (animated lossless)")
            } else {
                format!("{src_label}->WebP (animated q{:.0})", cfg.quality)
            };
            if let Some(fps) = cfg.max_fps {
                m.push_str(&format!(", max_fps={fps:.1}"));
            }
            (out_bytes, m, "webp", None)
        } else {
            let target_fmt = resolve_target_format(cfg.format, kind);
            let (out_bytes, report) = mcodec_core::transcode_image_with_report(
                &src,
                TranscodeOptions {
                    format: target_fmt,
                    quality: cfg.quality,
                    lossless: cfg.lossless,
                    max_side: cfg.max_side,
                    target_kb: cfg.target_kb,
                    auto_orient: cfg.auto_orient,
                    convert_icc_to_srgb: cfg.convert_icc_to_srgb,
                    avif_speed: cfg.avif_speed,
                    png_colors: cfg.png_colors,
                    png_dither: cfg.png_dither,
                    min_ssim: cfg.min_ssim,
                    jpeg_progressive: cfg.jpeg_progressive,
                    trim: cfg.trim,
                    trim_fuzz: cfg.trim_fuzz,
                },
            )?;
            let mut m = if let Some(s) = cfg.min_ssim {
                format!("{:?} min_ssim={s:.0}", target_fmt)
            } else {
                match target_fmt {
                    OutputFormat::Png if cfg.lossless => "PNG lossless".into(),
                    OutputFormat::Png => {
                        format!("PNG <= {}c dither={:.2}", cfg.png_colors, cfg.png_dither)
                    }
                    OutputFormat::Avif => format!("AVIF q{:.0} s{}", cfg.quality, cfg.avif_speed),
                    OutputFormat::Jpeg if cfg.jpeg_progressive => {
                        format!("JPEG prog q{:.0}", cfg.quality)
                    }
                    OutputFormat::Jpeg => format!("JPEG base q{:.0}", cfg.quality),
                    OutputFormat::Webp if cfg.lossless => "WebP lossless".into(),
                    OutputFormat::Webp => format!("WebP q{:.0}", cfg.quality),
                }
            };
            if report.trimmed {
                m.push_str(&format!(" trimmed->{}x{}", report.out_width, report.out_height));
            }
            if report.icc_converted {
                m.push_str(" ICC->sRGB");
            }
            (out_bytes, m, target_fmt.extension(), report.ssimulacra2)
        };

        let out_path = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| input.with_extension(default_ext));
        let skip = !cfg.force && out_bytes.len() >= bytes_in;
        if !skip && !cfg.dry_run {
            if let Some(parent) = out_path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::write(&out_path, &out_bytes)?;
        }
        Ok((out_path, bytes_in, out_bytes.len(), mode, ssim, skip))
    })();

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    match res {
        Ok((out_path, bytes_in, bytes_out, mode, ssim, skip)) => {
            let saved_pct = if bytes_in == 0 {
                0.0
            } else {
                (1.0 - bytes_out as f64 / bytes_in as f64) * 100.0
            };
            BatchItem {
                input: input.display().to_string(),
                output: Some(out_path.display().to_string()),
                status: if skip { "skipped" } else { "ok" }.into(),
                mode,
                bytes_in,
                bytes_out,
                saved_pct,
                elapsed_ms,
                ssimulacra2: ssim,
                error: None,
            }
        }
        Err(e) => BatchItem {
            input: input.display().to_string(),
            output: None,
            status: "failed".into(),
            mode: String::new(),
            bytes_in: 0,
            bytes_out: 0,
            saved_pct: 0.0,
            elapsed_ms,
            ssimulacra2: None,
            error: Some(e.to_string()),
        },
    }
}

fn process_single_crop(input: &Path, output: Option<&Path>, cfg: CropCfg) -> BatchItem {
    let t0 = Instant::now();
    let res = (|| -> Result<(PathBuf, usize, usize, String), Box<dyn std::error::Error>> {
        let src = std::fs::read(input)?;
        let bytes_in = src.len();
        let kind = sniff(&src);
        let target_fmt = resolve_target_format(cfg.format, kind);
        let (out_bytes, focal, rect) = smart_crop_image(
            &src,
            cfg.aspect_ratio,
            TranscodeOptions {
                format: target_fmt,
                quality: cfg.quality,
                lossless: cfg.lossless,
                max_side: cfg.max_side,
                target_kb: cfg.target_kb,
                auto_orient: cfg.auto_orient,
                convert_icc_to_srgb: cfg.convert_icc_to_srgb,
                avif_speed: cfg.avif_speed,
                png_colors: cfg.png_colors,
                png_dither: cfg.png_dither,
                min_ssim: cfg.min_ssim,
                jpeg_progressive: cfg.jpeg_progressive,
                trim: cfg.trim,
                trim_fuzz: cfg.trim_fuzz,
            },
        )?;
        let out_path = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| input.with_extension(target_fmt.extension()));
        if !cfg.dry_run {
            if let Some(parent) = out_path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::write(&out_path, &out_bytes)?;
        }
        let mode = format!(
            "crop {}x{} @({},{}) focus=({:.2},{:.2}){}",
            rect.width,
            rect.height,
            rect.x,
            rect.y,
            focal.focus_x,
            focal.focus_y,
            if focal.is_portrait_subject { " portrait" } else { "" }
        );
        Ok((out_path, bytes_in, out_bytes.len(), mode))
    })();
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    match res {
        Ok((out_path, bytes_in, bytes_out, mode)) => BatchItem {
            input: input.display().to_string(),
            output: Some(out_path.display().to_string()),
            status: "ok".into(),
            mode,
            bytes_in,
            bytes_out,
            saved_pct: if bytes_in == 0 {
                0.0
            } else {
                (1.0 - bytes_out as f64 / bytes_in as f64) * 100.0
            },
            elapsed_ms,
            ssimulacra2: None,
            error: None,
        },
        Err(e) => BatchItem {
            input: input.display().to_string(),
            output: None,
            status: "failed".into(),
            mode: String::new(),
            bytes_in: 0,
            bytes_out: 0,
            saved_pct: 0.0,
            elapsed_ms,
            ssimulacra2: None,
            error: Some(e.to_string()),
        },
    }
}

fn collect_media_files(dir: &Path, include_anim_motion: bool) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .filter(|p| {
            let Ok(mut f) = File::open(p) else { return false };
            let mut head = [0u8; 64];
            let Ok(n) = f.read(&mut head) else { return false };
            let slice = &head[..n];
            let kind = sniff(slice);
            if matches!(
                kind,
                MediaKind::Jpeg | MediaKind::Png | MediaKind::Webp | MediaKind::Bmp | MediaKind::Tiff
            ) {
                return true;
            }
            include_anim_motion && kind == MediaKind::Gif
        })
        .collect();
    files.sort();
    files
}

fn compute_batch_output(
    src_root: &Path,
    out_root: Option<&Path>,
    file: &Path,
    format: FormatArg,
) -> Option<PathBuf> {
    let out_root = out_root?;
    let rel = file.strip_prefix(src_root).unwrap_or(file);
    let mut target = out_root.join(rel);
    if format != FormatArg::Same {
        let ext = match format {
            FormatArg::Webp => "webp",
            FormatArg::Avif => "avif",
            FormatArg::Jpeg => "jpg",
            FormatArg::Png => "png",
            FormatArg::Same => unreachable!(),
        };
        target.set_extension(ext);
    }
    Some(target)
}

fn build_pool(jobs: usize) -> Result<rayon::ThreadPool, Box<dyn std::error::Error>> {
    let mut builder = rayon::ThreadPoolBuilder::new();
    if jobs > 0 {
        builder = builder.num_threads(jobs);
    }
    Ok(builder.build()?)
}

fn print_summary(summary: &BatchSummary, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    if json {
        println!("{}", serde_json::to_string_pretty(summary)?);
    } else {
        for item in &summary.items {
            match item.status.as_str() {
                "ok" => println!(
                    "  OK   {} -> {} ({} -> {} B, {:.1}%, {:.1}ms)",
                    item.input,
                    item.output.as_deref().unwrap_or(""),
                    item.bytes_in,
                    item.bytes_out,
                    item.saved_pct,
                    item.elapsed_ms
                ),
                "skipped" => println!(
                    "  SKIP {} ({} -> {} B, not smaller)",
                    item.input, item.bytes_in, item.bytes_out
                ),
                _ => eprintln!(
                    "  ERR  {}: {}",
                    item.input,
                    item.error.as_deref().unwrap_or("unknown error")
                ),
            }
        }
        println!(
            "\nsummary{}: processed={} skipped={} failed={} | {} -> {} B (saved {:.1}%) | {:.1}ms",
            if summary.dry_run { " [dry-run]" } else { "" },
            summary.processed,
            summary.skipped,
            summary.failed,
            summary.bytes_before,
            summary.bytes_after,
            summary.saved_pct,
            summary.elapsed_ms
        );
    }
    Ok(())
}

fn run_batch_transcode(
    input_dir: &Path,
    output_dir: Option<&Path>,
    cfg: TranscodeCfg,
    jobs: usize,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let files = collect_media_files(input_dir, true);
    let pool = build_pool(jobs)?;
    let items: Vec<BatchItem> = pool.install(|| {
        files
            .par_iter()
            .map(|f| {
                let out_path = compute_batch_output(input_dir, output_dir, f, cfg.format);
                process_single_transcode(f, out_path.as_deref(), cfg)
            })
            .collect()
    });
    let summary = summarize_items(items, t0.elapsed().as_secs_f64() * 1000.0, cfg.dry_run);
    print_summary(&summary, json)?;
    if summary.failed > 0 {
        return Err(format!("{} file(s) failed", summary.failed).into());
    }
    Ok(())
}

fn run_batch_crop(
    input_dir: &Path,
    output_dir: Option<&Path>,
    cfg: CropCfg,
    jobs: usize,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let files = collect_media_files(input_dir, false);
    let pool = build_pool(jobs)?;
    let items: Vec<BatchItem> = pool.install(|| {
        files
            .par_iter()
            .map(|f| {
                let out_path = compute_batch_output(input_dir, output_dir, f, cfg.format);
                process_single_crop(f, out_path.as_deref(), cfg)
            })
            .collect()
    });
    let summary = summarize_items(items, t0.elapsed().as_secs_f64() * 1000.0, cfg.dry_run);
    print_summary(&summary, json)?;
    if summary.failed > 0 {
        return Err(format!("{} file(s) failed", summary.failed).into());
    }
    Ok(())
}

fn summarize_items(items: Vec<BatchItem>, elapsed_ms: f64, dry_run: bool) -> BatchSummary {
    let mut processed = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    let mut bytes_before = 0u64;
    let mut bytes_after = 0u64;
    for item in &items {
        match item.status.as_str() {
            "ok" => {
                processed += 1;
                bytes_before += item.bytes_in as u64;
                bytes_after += item.bytes_out as u64;
            }
            "skipped" => {
                skipped += 1;
            }
            _ => {
                failed += 1;
            }
        }
    }
    let saved_pct = if bytes_before == 0 {
        0.0
    } else {
        (1.0 - bytes_after as f64 / bytes_before as f64) * 100.0
    };
    BatchSummary {
        processed,
        skipped,
        failed,
        bytes_before,
        bytes_after,
        saved_pct,
        elapsed_ms,
        dry_run,
        items,
    }
}

fn parse_widths(spec: &str) -> Result<Vec<u32>, Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let w: u32 = p.parse()?;
        if w == 0 {
            return Err("widths must all be > 0".into());
        }
        out.push(w);
    }
    if out.is_empty() {
        return Err("widths must contain at least one positive integer".into());
    }
    Ok(out)
}

fn parse_formats(spec: &str) -> Result<Vec<OutputFormat>, Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let fmt = match part.trim().to_ascii_lowercase().as_str() {
            "avif" => OutputFormat::Avif,
            "webp" => OutputFormat::Webp,
            "jpeg" | "jpg" => OutputFormat::Jpeg,
            "png" => OutputFormat::Png,
            "" => continue,
            other => return Err(format!("unsupported format '{other}' (use avif,webp,jpeg,png)").into()),
        };
        if !out.contains(&fmt) {
            out.push(fmt);
        }
    }
    if out.is_empty() {
        return Err("formats must contain at least one format".into());
    }
    Ok(out)
}

#[derive(Serialize)]
struct MetaAuditEntry {
    file: String,
    #[serde(flatten)]
    meta: ImageMetadata,
}

fn run_meta(input: &Path, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    if input.is_dir() {
        let files = collect_media_files(input, true);
        let entries: Vec<MetaAuditEntry> = files
            .par_iter()
            .filter_map(|p| {
                let bytes = std::fs::read(p).ok()?;
                let meta = inspect_metadata(&bytes).ok()?;
                Some(MetaAuditEntry {
                    file: p.display().to_string(),
                    meta,
                })
            })
            .collect();
        let with_gps = entries.iter().filter(|e| e.meta.exif.has_gps).count();
        let with_exif = entries.iter().filter(|e| e.meta.exif.has_exif).count();
        let with_wide_icc = entries.iter().filter(|e| e.meta.icc.is_wide_gamut).count();
        let with_risk = entries.iter().filter(|e| e.meta.has_privacy_risk).count();
        if json {
            let v = serde_json::json!({
                "scanned": entries.len(),
                "with_privacy_risk": with_risk,
                "with_gps": with_gps,
                "with_exif": with_exif,
                "with_wide_gamut_icc": with_wide_icc,
                "items": entries,
            });
            println!("{}", serde_json::to_string_pretty(&v)?);
        } else {
            println!(
                "scanned={} privacy_risk={} gps={} exif={} wide_gamut_icc={}",
                entries.len(),
                with_risk,
                with_gps,
                with_exif,
                with_wide_icc
            );
            for e in &entries {
                if e.meta.has_privacy_risk || e.meta.icc.is_wide_gamut {
                    println!(
                        "  {} ({}x{} {}) -> risks={:?}{}",
                        e.file,
                        e.meta.width,
                        e.meta.height,
                        e.meta.kind,
                        e.meta.privacy_risks,
                        if e.meta.icc.is_wide_gamut { " [wide-gamut ICC]" } else { "" }
                    );
                }
            }
        }
        return Ok(());
    }

    let bytes = std::fs::read(input)?;
    let meta = inspect_metadata(&bytes)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&meta)?);
    } else {
        println!("file:     {}", input.display());
        println!("format:   {} ({} bytes, {}x{}, alpha={})", meta.kind, meta.bytes, meta.width, meta.height, meta.has_alpha);
        if meta.is_apng {
            println!("animated: APNG");
        }
        if let Some(mf) = &meta.motion_flavor {
            println!("motion:   {mf}");
        }
        if meta.icc.present {
            println!(
                "icc:      {} bytes ({}, {}{})",
                meta.icc.bytes,
                meta.icc.color_space.as_deref().unwrap_or("unknown"),
                meta.icc.description.as_deref().unwrap_or("unnamed"),
                if meta.icc.is_wide_gamut { ", wide gamut" } else { "" }
            );
        } else {
            println!("icc:      none (assumed sRGB)");
        }
        if meta.exif.has_exif {
            println!(
                "exif:     orient={:?} make={:?} model={:?} date={:?} software={:?} gps={}",
                meta.exif.orientation,
                meta.exif.make,
                meta.exif.model,
                meta.exif.datetime,
                meta.exif.software,
                meta.exif.has_gps
            );
            if let (Some(lat), Some(lon)) = (meta.exif.gps_lat, meta.exif.gps_lon) {
                println!("gps:      {lat:.6}, {lon:.6}");
            }
        } else {
            println!("exif:     none");
        }
        if !meta.png_text_keys.is_empty() {
            println!("png_text: {:?}", meta.png_text_keys);
        }
        if meta.has_privacy_risk {
            println!("privacy:  RISK — {}", meta.privacy_risks.join("; "));
        } else {
            println!("privacy:  CLEAN");
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct DedupMember {
    file: String,
    width: u32,
    height: u32,
    bytes: u64,
    hash_hex: String,
    distance_to_keeper: u32,
    suggested_keep: bool,
}

#[derive(Serialize)]
struct DedupGroup {
    members: Vec<DedupMember>,
}

fn run_dedup(
    dir: &Path,
    algo: &str,
    threshold: u32,
    jobs: usize,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let use_dhash = match algo.to_ascii_lowercase().as_str() {
        "phash" => false,
        "dhash" => true,
        other => return Err(format!("invalid --algo '{other}' (use phash or dhash)").into()),
    };
    let files = collect_media_files(dir, false);
    let pool = build_pool(jobs)?;

    struct Scanned {
        path: PathBuf,
        width: u32,
        height: u32,
        bytes: u64,
        hash: u64,
    }

    let scanned: Vec<Scanned> = pool.install(|| {
        files
            .par_iter()
            .filter_map(|p| {
                let bytes = std::fs::read(p).ok()?;
                let meta = inspect_metadata(&bytes).ok()?;
                let h = hash_image_bytes(&bytes).ok()?;
                Some(Scanned {
                    path: p.clone(),
                    width: meta.width,
                    height: meta.height,
                    bytes: bytes.len() as u64,
                    hash: if use_dhash { h.dhash } else { h.phash },
                })
            })
            .collect()
    });

    let hash_vec: Vec<u64> = scanned.iter().map(|s| s.hash).collect();
    let raw_groups = group_similar_hashes(&hash_vec, threshold);
    let mut groups = Vec::with_capacity(raw_groups.len());

    for mut idxs in raw_groups {
        // Suggest keeping highest resolution, then largest file.
        idxs.sort_by(|&a, &b| {
            let area_a = (scanned[a].width as u64) * (scanned[a].height as u64);
            let area_b = (scanned[b].width as u64) * (scanned[b].height as u64);
            area_b
                .cmp(&area_a)
                .then_with(|| scanned[b].bytes.cmp(&scanned[a].bytes))
        });
        let keeper_hash = scanned[idxs[0]].hash;
        let members: Vec<DedupMember> = idxs
            .iter()
            .enumerate()
            .map(|(rank, &i)| {
                let s = &scanned[i];
                DedupMember {
                    file: s.path.display().to_string(),
                    width: s.width,
                    height: s.height,
                    bytes: s.bytes,
                    hash_hex: format!("{:016x}", s.hash),
                    distance_to_keeper: hamming_distance(keeper_hash, s.hash),
                    suggested_keep: rank == 0,
                }
            })
            .collect();
        groups.push(DedupGroup { members });
    }

    if json {
        let v = serde_json::json!({
            "algo": if use_dhash { "dhash" } else { "phash" },
            "threshold": threshold,
            "scanned": scanned.len(),
            "duplicate_groups": groups.len(),
            "groups": groups,
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        println!(
            "scanned={} algo={} threshold={} duplicate_groups={}",
            scanned.len(),
            if use_dhash { "dhash" } else { "phash" },
            threshold,
            groups.len()
        );
        for (gi, g) in groups.iter().enumerate() {
            println!("group #{}:", gi + 1);
            for m in &g.members {
                println!(
                    "  [{}] {} ({}x{}, {} B, dist={})",
                    if m.suggested_keep { "KEEP" } else { "DUP " },
                    m.file,
                    m.width,
                    m.height,
                    m.bytes,
                    m.distance_to_keeper
                );
            }
        }
    }
    Ok(())
}

fn run_variants(
    input: &Path,
    output: Option<&Path>,
    base_opts: VariantsOptions,
    jobs: usize,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if input.is_dir() {
        let out_root = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| input.with_file_name(format!(
                "{}-variants",
                input.file_name().and_then(|s| s.to_str()).unwrap_or("images")
            )));
        let files = collect_media_files(input, false);
        let pool = build_pool(jobs)?;
        let manifests: Vec<serde_json::Value> = pool.install(|| {
            files
                .par_iter()
                .filter_map(|f| {
                    let bytes = std::fs::read(f).ok()?;
                    let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
                    let rel = f.strip_prefix(input).unwrap_or(f);
                    let target_dir = rel
                        .parent()
                        .map(|p| out_root.join(p).join(stem))
                        .unwrap_or_else(|| out_root.join(stem));
                    let mut opts = base_opts.clone();
                    opts.base_name = stem.to_string();
                    let bundle = generate_variants(&bytes, &opts).ok()?;
                    std::fs::create_dir_all(&target_dir).ok()?;
                    for v in &bundle.files {
                        std::fs::write(target_dir.join(&v.meta.filename), &v.data).ok()?;
                    }
                    let m_json = serde_json::to_value(&bundle.manifest).ok()?;
                    std::fs::write(
                        target_dir.join("manifest.json"),
                        serde_json::to_string_pretty(&bundle.manifest).ok()?,
                    )
                    .ok()?;
                    Some(serde_json::json!({
                        "input": f.display().to_string(),
                        "output_dir": target_dir.display().to_string(),
                        "manifest": m_json,
                    }))
                })
                .collect()
        });
        std::fs::create_dir_all(&out_root)?;
        let aggregate = serde_json::json!({
            "processed": manifests.len(),
            "items": manifests,
        });
        std::fs::write(
            out_root.join("manifest.json"),
            serde_json::to_string_pretty(&aggregate)?,
        )?;
        if json {
            println!("{}", serde_json::to_string_pretty(&aggregate)?);
        } else {
            println!("variants: processed {} image(s) -> {}", manifests.len(), out_root.display());
        }
        return Ok(());
    }

    let bytes = std::fs::read(input)?;
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let out_dir = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| input.with_file_name(format!("{stem}-variants")));
    let mut opts = base_opts;
    opts.base_name = stem.to_string();
    let bundle = generate_variants(&bytes, &opts)?;
    std::fs::create_dir_all(&out_dir)?;
    for v in &bundle.files {
        std::fs::write(out_dir.join(&v.meta.filename), &v.data)?;
    }
    let manifest_str = serde_json::to_string_pretty(&bundle.manifest)?;
    std::fs::write(out_dir.join("manifest.json"), &manifest_str)?;

    if json {
        println!("{manifest_str}");
    } else {
        println!(
            "variants: {} -> {} file(s) + manifest.json in {}",
            input.display(),
            bundle.files.len(),
            out_dir.display()
        );
        for v in &bundle.manifest.variants {
            println!("  {} ({}x{}, {} B)", v.filename, v.width, v.height, v.bytes);
        }
    }
    Ok(())
}

fn read_opt(path: Option<PathBuf>) -> Result<Option<Vec<u8>>, std::io::Error> {
    match path {
        Some(p) => Ok(Some(std::fs::read(p)?)),
        None => Ok(None),
    }
}

fn collect_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>, std::io::Error> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_file() {
            out.push(p.clone());
        } else {
            for entry in walkdir::WalkDir::new(p).into_iter().filter_map(|e| e.ok()) {
                if entry.file_type().is_file() {
                    out.push(entry.path().to_path_buf());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn fmt_rgb_hex(argb: u32) -> String {
    format!("#{:06X}", argb & 0x00FF_FFFF)
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn to_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
