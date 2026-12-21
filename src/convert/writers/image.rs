//! Bộ ghi ảnh: mã hoá ảnh render của trang (`Page::raster`) thành PNG / JPEG. Chỉ đọc IR.
//!
//! DPI quyết định số điểm ảnh (khi trích, xem `extract::ExtractOptions::render_dpi`); JPEG còn
//! ghi DPI vào phần đầu file (JFIF) để phần mềm in/chèn ảnh hiểu đúng kích thước thật.

use crate::convert::ir::Page;
use anyhow::{Result, anyhow};
use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, RgbImage, RgbaImage};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    /// chất lượng 1..=100
    Jpeg {
        quality: u8,
    },
}

impl ImageKind {
    pub fn ext(&self) -> &'static str {
        match self {
            ImageKind::Png => "png",
            ImageKind::Jpeg { .. } => "jpg",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageOptions {
    pub kind: ImageKind,
    pub dpi: u32,
}

/// Tên file ảnh của một trang: `<base>_<số trang 3 chữ số>.<đuôi>` (giống "Xuất trang thành ảnh").
pub fn file_name(base: &str, page_index: usize, kind: ImageKind) -> String {
    format!("{base}_{:03}.{}", page_index + 1, kind.ext())
}

/// Bỏ kênh trong suốt, phủ lên nền trắng (JPEG không có alpha; PNG nhẹ hơn).
fn flatten_on_white(img: &RgbaImage) -> RgbImage {
    RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y).0;
        let a = p[3] as u32;
        let mix = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

/// Mã hoá ảnh trang thành byte của file PNG / JPEG.
pub fn encode_page(page: &Page, opt: &ImageOptions) -> Result<Vec<u8>> {
    let img = page
        .raster
        .as_ref()
        .ok_or_else(|| anyhow!("Trang {} chưa được render", page.index + 1))?;
    let rgb = flatten_on_white(img);
    let mut buf = Vec::new();
    match opt.kind {
        ImageKind::Png => {
            PngEncoder::new(&mut buf).write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ExtendedColorType::Rgb8,
            )?;
        }
        ImageKind::Jpeg { quality } => {
            let mut enc = JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100));
            enc.set_pixel_density(PixelDensity::dpi(opt.dpi.clamp(1, u16::MAX as u32) as u16));
            enc.write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ExtendedColorType::Rgb8,
            )?;
        }
    }
    Ok(buf)
}

/// Ghi ảnh trang vào `dir/<base>_NNN.<đuôi>`. Trả về đường dẫn file đã ghi.
pub fn write_page(page: &Page, dir: &Path, base: &str, opt: &ImageOptions) -> Result<PathBuf> {
    let bytes = encode_page(page, opt)?;
    let path = dir.join(file_name(base, page.index, opt.kind));
    std::fs::write(&path, bytes).map_err(|e| anyhow!("Không ghi được {}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_with(img: RgbaImage) -> Page {
        Page {
            index: 4,
            raster: Some(img),
            ..Default::default()
        }
    }

    #[test]
    fn names_follow_export_pattern() {
        assert_eq!(file_name("hoa-don", 4, ImageKind::Png), "hoa-don_005.png");
        assert_eq!(
            file_name("x", 119, ImageKind::Jpeg { quality: 90 }),
            "x_120.jpg"
        );
    }

    #[test]
    fn png_roundtrip_keeps_size_and_flattens_alpha() {
        let mut img = RgbaImage::from_pixel(20, 10, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        let bytes = encode_page(
            &page_with(img),
            &ImageOptions {
                kind: ImageKind::Png,
                dpi: 150,
            },
        )
        .expect("png");
        let back = image::load_from_memory(&bytes).expect("đọc lại").to_rgb8();
        assert_eq!(back.dimensions(), (20, 10));
        assert_eq!(back.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(back.get_pixel(1, 0).0, [0, 0, 0]);
    }

    #[test]
    fn jpeg_is_valid_and_carries_dpi() {
        let img = RgbaImage::from_pixel(16, 16, image::Rgba([200, 100, 50, 255]));
        let bytes = encode_page(
            &page_with(img),
            &ImageOptions {
                kind: ImageKind::Jpeg { quality: 85 },
                dpi: 300,
            },
        )
        .expect("jpeg");
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
        let back = image::load_from_memory(&bytes).expect("đọc lại");
        assert_eq!((back.width(), back.height()), (16, 16));
        // JFIF APP0: "JFIF\0", phiên bản 2 byte, đơn vị 1 = dpi, mật độ X = 300
        let pos = bytes
            .windows(5)
            .position(|w| w == b"JFIF\0")
            .expect("có JFIF");
        assert_eq!(bytes[pos + 7], 1);
        assert_eq!(u16::from_be_bytes([bytes[pos + 8], bytes[pos + 9]]), 300);
    }

    #[test]
    fn page_without_raster_is_an_error() {
        let p = Page::default();
        assert!(
            encode_page(
                &p,
                &ImageOptions {
                    kind: ImageKind::Png,
                    dpi: 72
                }
            )
            .is_err()
        );
    }
}
