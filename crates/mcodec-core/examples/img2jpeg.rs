//! 测试工具: 把任意输入图片转存为 JPEG (默认 q95)。
//!
//! 用法: cargo run -p mcodec-core --example img2jpeg -- <输入> <输出.jpg> [quality]

use std::io::Write as _;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("用法: img2jpeg <输入> <输出.jpg> [quality=95]");
        std::process::exit(2);
    }
    let src = std::fs::read(&args[1])?;
    let img = image::load_from_memory(&src)?;
    let q: u8 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(95);
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[2])?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q.clamp(1, 100))
        .encode_image(&img)?;
    out.flush()?;
    eprintln!("已写入 {} (q{})", args[2], q);
    Ok(())
}
