//! 测试工具: 通用图片转格式 (按输出扩展名推断格式)。
//!
//! 用法: cargo run -p mcodec-core --example imgconv -- <输入> <输出> [quality]

use std::io::Write as _;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("用法: imgconv <输入> <输出.(jpg|png|webp|gif)> [quality]");
        std::process::exit(2);
    }
    let src = std::fs::read(&args[1])?;
    let img = image::load_from_memory(&src)?;
    let out = std::path::Path::new(&args[2]);
    let fmt = match out.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()) {
        Some(e) if e == "jpg" || e == "jpeg" => image::ImageFormat::Jpeg,
        Some(e) if e == "png" => image::ImageFormat::Png,
        Some(e) if e == "webp" => image::ImageFormat::WebP,
        Some(e) if e == "gif" => image::ImageFormat::Gif,
        _ => {
            eprintln!("输出扩展名仅支持 jpg/png/webp/gif");
            std::process::exit(2);
        }
    };
    let q: u8 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(95);
    let mut file = std::io::BufWriter::new(std::fs::File::create(out)?);
    match fmt {
        image::ImageFormat::Jpeg => {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, q.clamp(1, 100))
                .encode_image(&img)?;
        }
        image::ImageFormat::WebP => {
            let mem = webp::Encoder::from_image(&img)?.encode(q as f32);
            file.write_all(mem.to_vec().as_slice())?;
        }
        _ => img.write_to(&mut file, fmt)?,
    }
    file.flush()?;
    eprintln!("已写入 {} ({fmt:?})", out.display());
    Ok(())
}
