//! Build a compact Face header from a cropped profile image. No supplied
//! metadata or contact fields are copied into outgoing mail.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

pub fn photo(data: &str) -> Result<(String, String)> {
    ensure!(data.len() <= 90_000);
    let png = brand::raster(&STANDARD.decode(data)?)?;
    let mut reader = png::Decoder::new(std::io::Cursor::new(&png)).read_info()?;
    ensure!(reader.info().width == 96);
    let mut buf = vec![0; reader.output_buffer_size().context("photo")?];
    let info = reader.next_frame(&mut buf)?;
    let stride = info.color_type.samples();
    ensure!(stride == 3 || stride == 4);
    // Average square blocks. Reduce resolution if a very detailed photo
    // would exceed the 725 byte limit for a single Face header.
    for scale in [2usize, 3, 4, 6, 8] {
        let mut indexed = vec![0; 48 * 48];
        for y in (0..48).step_by(scale) {
            for x in (0..48).step_by(scale) {
                let mut sum = [0usize; 3];
                for row in 2 * y..2 * (y + scale) {
                    for col in 2 * x..2 * (x + scale) {
                        let offset = (row * 96 + col) * stride;
                        for (i, total) in sum.iter_mut().enumerate() {
                            *total += buf[offset + i] as usize;
                        }
                    }
                }
                let [r, g, b] = sum.map(|v| v / (4 * scale * scale));
                let color = ((r >> 6) << 4 | (g >> 6) << 2 | b >> 6) as u8;
                for row in y..y + scale {
                    indexed[row * 48 + x..row * 48 + x + scale].fill(color);
                }
            }
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 48, 48);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_palette(
                (0..64u8)
                    .flat_map(|n| [n >> 4, n >> 2 & 3, n & 3].map(|v| v * 64 + 32))
                    .collect::<Vec<_>>(),
            );
            encoder.set_filter(png::Filter::NoFilter);
            encoder.write_header()?.write_image_data(&indexed)?;
        }
        if bytes.len() <= 725 {
            return Ok((STANDARD.encode(png), STANDARD.encode(bytes)));
        }
    }
    anyhow::bail!("photo")
}

#[test]
fn bounded_face_from_detailed_photo() -> Result<()> {
    let mut png = vec![];
    {
        let mut e = png::Encoder::new(&mut png, 96, 96);
        e.set_color(png::ColorType::Rgb);
        let pixels = (0..96 * 96 * 3u32)
            .map(|n| (n.wrapping_mul(391581239) >> 17) as u8)
            .collect::<Vec<_>>();
        e.write_header()?.write_image_data(&pixels)?;
    }
    let (_, face) = photo(&STANDARD.encode(png))?;
    let image = STANDARD.decode(face)?;
    assert!(image.len() <= 725);
    let mut reader = png::Decoder::new(std::io::Cursor::new(image)).read_info()?;
    let info = reader.next_frame(&mut vec![0; 48 * 48])?;
    assert_eq!((info.width, info.height), (48, 48));
    assert!(photo("not an image").is_err());
    Ok(())
}
