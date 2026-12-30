//! 生成多帧测试 GIF: 模拟表情包 (渐变背景 + 移动圆点)。
//! 用法: cargo run -p mcodec-core --example gen_gif [-- size w h frames delay_ms out]
use image::{codecs::gif::GifEncoder, Delay, Frame, Rgba, RgbaImage};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (w, h, n, delay_ms, out) = if args.len() >= 6 {
        (
            args[1].parse().unwrap(),
            args[2].parse().unwrap(),
            args[3].parse().unwrap(),
            args[4].parse().unwrap(),
            args[5].clone(),
        )
    } else {
        (400, 300, 24, 80, "/tmp/anim-test.gif".to_string())
    };

    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut enc = GifEncoder::new(&mut buf);
        for i in 0..n {
            let mut img = RgbaImage::new(w, h);
            for (x, y, px) in img.enumerate_pixels_mut() {
                // 渐变背景 (GIF 256 色量化后的典型内容)
                let band = ((x + i * 8) % 256) as u8;
                *px = Rgba([band, ((y + i * 4) % 256) as u8, 160, 255]);
            }
            // 移动圆点 (实心块, 模拟主体运动)
            let cx = 40 + (i * 13) % (w - 100).max(1);
            for dy in 0..60u32 {
                for dx in 0..60u32 {
                    let (px_x, px_y) = (cx + dx, 120 + dy);
                    if px_x < w && px_y < h {
                        img.put_pixel(px_x, px_y, Rgba([255, 80 + (i * 6) as u8, 40, 255]));
                    }
                }
            }
            enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(delay_ms, 1)))
                .unwrap();
        }
    }
    std::fs::write(&out, buf.into_inner()).unwrap();
    println!("GIF 已生成: {out}");
}
