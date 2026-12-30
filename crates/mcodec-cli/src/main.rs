//! `mcodec` — Cross-platform media & data compression CLI (`media-codec-rs`).

use std::path::PathBuf;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use mcodec_core::{
    compress_auto, compress_bound, decompress, is_animated_png, sniff, train_dictionary, Codec,
    MediaKind, OutputFormat, TranscodeOptions,
};

#[derive(Parser)]
#[command(
    name = "mcodec",
    version,
    about = "Cross-platform media & data compression CLI (Zstd/LZ4/Deflate + WebP/AVIF/JPEG/PNG + GIF/APNG + Motion Photo)",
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
    Store,
}

impl CodecArg {
    fn codec(&self) -> Option<Codec> {
        match self {
            CodecArg::Auto => None,
            CodecArg::Zstd => Some(Codec::Zstd),
            CodecArg::Lz4 => Some(Codec::Lz4),
            CodecArg::Deflate => Some(Codec::Deflate),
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
    /// Preserve input image format (PNG→PNG, JPEG→JPEG, WebP→WebP).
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
    /// Compress a file into an MCF1 frame [alias: c]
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
    },
    /// Decompress an MCF1 frame [alias: d]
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
    /// Benchmark codecs × levels on a sample file
    Bench {
        input: PathBuf,
        #[arg(short, long)]
        dict: Option<PathBuf>,
    },
    /// Transcode/optimize static images (WebP/AVIF/JPEG/PNG), GIF/APNG, or Motion Photos [alias: t]
    #[command(alias = "t")]
    Transcode {
        /// Input file (detected by magic bytes, extension-independent)
        input: PathBuf,
        /// Output file (defaults to input path with target format extension)
        output: Option<PathBuf>,
        /// Target format for static images
        #[arg(short, long, value_enum, default_value = "webp")]
        format: FormatArg,
        /// Lossy quality 0..=100 (for lossy PNG, tunes NeuQuant sampling factor)
        #[arg(long, default_value_t = 80.0)]
        quality: f32,
        /// Lossless mode (WebP / PNG only; conflicts with --target-kb)
        #[arg(long)]
        lossless: bool,
        /// Proportional longest-edge downscale cap (never upscales)
        #[arg(long)]
        max_side: Option<u32>,
        /// Target file-size ceiling in KiB (lossy mode; conflicts with --lossless)
        #[arg(long, conflicts_with = "lossless")]
        target_kb: Option<u32>,
        /// AVIF encoder speed 1..=10 (1=slowest/smallest, 10=fastest)
        #[arg(long, default_value_t = 6)]
        avif_speed: u8,
        /// Maximum palette colors 2..=256 for lossy quantized PNG
        #[arg(long, default_value_t = 256)]
        png_colors: u16,
        /// Disable EXIF orientation baking (metadata is still stripped on re-encode)
        #[arg(long)]
        no_auto_orient: bool,
        /// Write output even if encoded size >= input size (useful for format conversion or EXIF strip)
        #[arg(long)]
        force: bool,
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

fn run(cmd: Command) -> Result<(), Box<dyn std::error::Error>> {
    match cmd {
        Command::Compress { input, output, codec, level, dict } => {
            let src = std::fs::read(&input)?;
            let dict = read_opt(dict)?;
            let t0 = Instant::now();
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
        Command::Decompress { input, output, dict } => {
            let src = std::fs::read(&input)?;
            let dict = read_opt(dict)?;
            let t0 = Instant::now();
            let out = decompress(&src, dict.as_deref())?;
            let elapsed = t0.elapsed();
            std::fs::write(&output, &out)?;
            eprintln!(
                "{}: {} -> {} bytes ({:.1?}) -> {}",
                input.display(),
                src.len(),
                out.len(),
                elapsed,
                output.display()
            );
        }
        Command::Sniff { input } => {
            let src = std::fs::read(&input)?;
            let kind = sniff(&src);
            let is_apng = kind == MediaKind::Png && is_animated_png(&src);
            let (label, advice): (String, &str) = match kind {
                MediaKind::Unknown => {
                    ("Unknown".into(), "Compressible; recommend Zstd level 3..9")
                }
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
                .map(|f| std::fs::read(f).map(|d| d.into_iter().take(1024 * 1024).collect::<Vec<u8>>()))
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
            avif_speed,
            png_colors,
            no_auto_orient,
            force,
        } => {
            let src = std::fs::read(&input)?;
            let kind = sniff(&src);
            let t0 = Instant::now();
            // Route priority: Motion Photo > Animated (GIF/APNG) > Static image.
            let (out_bytes, mode, default_ext) = if let Some(info) = mcodec_core::detect_motion(&src)
            {
                if info.flavor == mcodec_core::MotionFlavor::LivpZip {
                    return Err(".livp (iOS Live Photo) transcoding is not supported yet".into());
                }
                if lossless {
                    return Err("Motion Photo still recompression is lossy JPEG; --lossless unsupported".into());
                }
                let (out_bytes, report) = mcodec_core::recompress_motion_photo(
                    &src,
                    mcodec_core::MotionOptions { quality, max_side, target_kb },
                )?;
                let mut m = format!(
                    "motion {:?}: still {} -> {} B, video passthrough {} B",
                    report.flavor, report.still_before, report.still_after, report.tail_len
                );
                if let Some(kb) = target_kb {
                    m.push_str(&format!(", target<={kb}KB"));
                }
                if let Some(ms) = max_side {
                    m.push_str(&format!(", max_side<={ms}"));
                }
                (out_bytes, m, "jpg")
            } else if mcodec_core::can_transcode_anim(&src) {
                if target_kb.is_some() {
                    return Err("animated transcoding does not support --target-kb; use --quality / --max-side".into());
                }
                let src_label = if kind == MediaKind::Gif { "GIF" } else { "APNG" };
                let out_bytes = mcodec_core::transcode_anim_to_webp(
                    &src,
                    mcodec_core::AnimTranscodeOptions { quality, lossless, max_side },
                )?;
                let mut m = if lossless {
                    format!("{src_label}->WebP (animated lossless)")
                } else {
                    format!("{src_label}->WebP (animated q{quality:.0})")
                };
                if let Some(ms) = max_side {
                    m.push_str(&format!(", max_side<={ms}"));
                }
                (out_bytes, m, "webp")
            } else {
                let target_fmt = resolve_target_format(format, kind);
                let out_bytes = mcodec_core::transcode_image(
                    &src,
                    TranscodeOptions {
                        format: target_fmt,
                        quality,
                        lossless,
                        max_side,
                        target_kb,
                        auto_orient: !no_auto_orient,
                        avif_speed,
                        png_colors,
                    },
                )?;
                let mut m = match target_fmt {
                    OutputFormat::Png if lossless => "PNG lossless (EXIF stripped)".to_string(),
                    OutputFormat::Png => format!("PNG indexed <= {png_colors} colors"),
                    OutputFormat::Avif => format!("AVIF q{quality:.0} speed={avif_speed}"),
                    OutputFormat::Jpeg => format!("JPEG q{quality:.0} (EXIF stripped)"),
                    OutputFormat::Webp if lossless => "WebP lossless".to_string(),
                    OutputFormat::Webp => format!("WebP q{quality:.0}"),
                };
                if let Some(ms) = max_side {
                    m.push_str(&format!(", max_side<={ms}"));
                }
                if let Some(kb) = target_kb {
                    m.push_str(&format!(", target<={kb}KB"));
                }
                (out_bytes, m, target_fmt.extension())
            };
            let elapsed = t0.elapsed();
            let out = output.unwrap_or_else(|| input.with_extension(default_ext));
            if !force && out_bytes.len() >= src.len() {
                eprintln!(
                    "warning: {} ({} bytes) -> {} bytes (not smaller); skipping write (pass --force to override)",
                    input.display(),
                    src.len(),
                    out_bytes.len()
                );
                return Ok(());
            }
            std::fs::write(&out, &out_bytes)?;
            println!(
                "{}: {} -> {} bytes (saved {:.1}%, {}, {:.1?}) -> {}",
                input.display(),
                src.len(),
                out_bytes.len(),
                (1.0 - out_bytes.len() as f64 / src.len().max(1) as f64) * 100.0,
                mode,
                elapsed,
                out.display()
            );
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
                MediaKind::Jpeg | MediaKind::Png | MediaKind::Webp | MediaKind::Gif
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
