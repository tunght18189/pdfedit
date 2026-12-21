//! Phần chung của DOCX / XLSX (Office Open XML): thoát XML, gói zip, mã hoá ảnh nhúng.

use anyhow::Result;
use image::RgbaImage;
use std::io::Write;

/// Thoát ký tự XML và bỏ ký tự không hợp lệ trong XML 1.0. Ký tự vùng riêng của font Symbol
/// (U+F0xx, hay gặp ở ký hiệu danh sách) đổi thành "•".
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            '\t' | '\n' | '\r' => o.push(c),
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            '\u{f000}'..='\u{f0ff}' => o.push('•'),
            c => o.push(c),
        }
    }
    o
}

/// Gói các phần thành file zip (nén deflate).
pub fn zip(parts: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in parts {
        z.start_file(name.as_str(), opt)?;
        z.write_all(data)?;
    }
    Ok(z.finish()?.into_inner())
}

/// Mã hoá ảnh nhúng: ảnh chụp (nhiều màu, không trong suốt) thành JPEG cho nhẹ, còn lại PNG.
/// Trả về (byte, đuôi file).
pub fn encode_embedded(img: &RgbaImage) -> Result<(Vec<u8>, &'static str)> {
    use image::codecs::jpeg::JpegEncoder;
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let transparent = img.pixels().any(|p| p.0[3] < 250);
    let mut colors = std::collections::HashSet::new();
    let step = ((img.width() * img.height()) as usize / 4000).max(1);
    for (i, p) in img.pixels().enumerate() {
        if i % step == 0 {
            colors.insert([p.0[0] >> 3, p.0[1] >> 3, p.0[2] >> 3]);
        }
    }
    let photo = !transparent && colors.len() > 600 && img.width() * img.height() > 40_000;
    let mut buf = Vec::new();
    if photo {
        let rgb: Vec<u8> = img
            .pixels()
            .flat_map(|p| [p.0[0], p.0[1], p.0[2]])
            .collect();
        JpegEncoder::new_with_quality(&mut buf, 88).write_image(
            &rgb,
            img.width(),
            img.height(),
            ExtendedColorType::Rgb8,
        )?;
        Ok((buf, "jpeg"))
    } else {
        PngEncoder::new(&mut buf).write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )?;
        Ok((buf, "png"))
    }
}

/// Hex màu "RRGGBB".
pub fn hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_strips_invalid_chars() {
        assert_eq!(
            esc("a<b>&\"c'\u{1}\u{f0b7}"),
            "a&lt;b&gt;&amp;&quot;c&apos;•"
        );
    }

    #[test]
    fn zip_roundtrip() {
        let z = zip(&[("a/b.xml".into(), b"<x/>".to_vec())]).expect("zip");
        let mut r = ::zip::ZipArchive::new(std::io::Cursor::new(z)).expect("đọc");
        let mut s = String::new();
        std::io::Read::read_to_string(&mut r.by_name("a/b.xml").expect("có"), &mut s).expect("đọc");
        assert_eq!(s, "<x/>");
    }

    #[test]
    fn photos_become_jpeg_and_flat_images_png() {
        let flat = RgbaImage::from_pixel(300, 300, image::Rgba([10, 20, 30, 255]));
        assert_eq!(encode_embedded(&flat).expect("png").1, "png");
        let photo = RgbaImage::from_fn(300, 300, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8, 255])
        });
        assert_eq!(encode_embedded(&photo).expect("jpg").1, "jpeg");
    }
}
