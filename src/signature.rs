//! Tách nền chữ ký / con dấu: biến nền giấy thành trong suốt, giữ nét mực.

use image::{Rgba, RgbaImage};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InkMode {
    /// Giữ màu mực gốc (dấu đỏ, chữ ký xanh...)
    Keep,
    /// Ép toàn bộ nét về một màu
    Force([u8; 3]),
}

#[derive(Clone, Copy, Debug)]
pub struct SigParams {
    /// Dưới ngưỡng này (khoảng cách màu tới nền giấy) là trong suốt hoàn toàn
    pub low: f32,
    /// Trên ngưỡng này là đục hoàn toàn
    pub high: f32,
    pub ink: InkMode,
    /// Tăng đậm màu mực khi giữ màu (bù cho viền bị pha trắng)
    pub darken: f32,
    pub auto_crop: bool,
}

impl Default for SigParams {
    fn default() -> Self {
        Self {
            low: 30.0,
            high: 110.0,
            ink: InkMode::Keep,
            darken: 0.25,
            auto_crop: true,
        }
    }
}

/// Ước lượng màu giấy: trung vị theo từng kênh của 30% điểm ảnh sáng nhất.
pub fn estimate_paper(img: &RgbaImage) -> [f32; 3] {
    let step = ((img.width() * img.height()) as usize / 200_000).max(1);
    let mut px: Vec<[u8; 3]> = img
        .pixels()
        .step_by(step)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    if px.is_empty() {
        return [255.0; 3];
    }
    px.sort_by_key(|p| std::cmp::Reverse(p[0] as u32 + p[1] as u32 + p[2] as u32));
    let top = &px[..(px.len() * 3 / 10).max(1)];
    let mut out = [0f32; 3];
    for ch in 0..3 {
        let mut v: Vec<u8> = top.iter().map(|p| p[ch]).collect();
        v.sort_unstable();
        out[ch] = v[v.len() / 2] as f32;
    }
    out
}

pub fn remove_background(src: &RgbaImage, p: &SigParams) -> RgbaImage {
    let paper = estimate_paper(src);
    let (w, h) = src.dimensions();
    let mut out = RgbaImage::new(w, h);
    let span = (p.high - p.low).max(1.0);
    for (x, y, s) in src.enumerate_pixels() {
        let dr = s[0] as f32 - paper[0];
        let dg = s[1] as f32 - paper[1];
        let db = s[2] as f32 - paper[2];
        // chỉ tính phần "tối hơn giấy" là mực
        let dist = (dr.min(0.0).powi(2) + dg.min(0.0).powi(2) + db.min(0.0).powi(2)).sqrt();
        let mut a = ((dist - p.low) / span).clamp(0.0, 1.0);
        a *= s[3] as f32 / 255.0;
        let rgb = match p.ink {
            InkMode::Force(c) => c,
            InkMode::Keep => {
                // gỡ phần pha trộn với nền giấy: ink = paper + (src - paper)/alpha_raw
                let araw = (dist / p.high.max(1.0)).clamp(0.05, 1.0);
                let f = 1.0 + p.darken;
                let un = |sv: u8, pv: f32| -> u8 {
                    let v = pv + (sv as f32 - pv) / araw * f;
                    v.clamp(0.0, 255.0) as u8
                };
                [un(s[0], paper[0]), un(s[1], paper[1]), un(s[2], paper[2])]
            }
        };
        out.put_pixel(
            x,
            y,
            Rgba([rgb[0], rgb[1], rgb[2], (a * 255.0).round() as u8]),
        );
    }
    if p.auto_crop {
        crop_to_content(&out, 8)
    } else {
        out
    }
}

/// Cắt sát vùng có alpha > 0, chừa lề `pad` pixel.
pub fn crop_to_content(img: &RgbaImage, pad: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x1 < x0 || y1 < y0 {
        return img.clone();
    }
    let x0 = x0.saturating_sub(pad);
    let y0 = y0.saturating_sub(pad);
    let x1 = (x1 + pad).min(w - 1);
    let y1 = (y1 + pad).min(h - 1);
    image::imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image()
}

/// Ảnh nền caro để xem trước phần trong suốt.
pub fn checker_composite(img: &RgbaImage) -> RgbaImage {
    let mut out = img.clone();
    for (x, y, p) in out.enumerate_pixels_mut() {
        let bg = if ((x / 10) + (y / 10)) % 2 == 0 {
            255.0
        } else {
            220.0
        };
        let a = p[3] as f32 / 255.0;
        for c in 0..3 {
            p[c] = (p[c] as f32 * a + bg * (1.0 - a)) as u8;
        }
        p[3] = 255;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn white_becomes_transparent_ink_stays() {
        let mut img = RgbaImage::from_pixel(50, 50, Rgba([250, 248, 245, 255]));
        for x in 10..40 {
            img.put_pixel(x, 25, Rgba([20, 30, 150, 255]));
        }
        let out = remove_background(
            &img,
            &SigParams {
                auto_crop: false,
                ..Default::default()
            },
        );
        assert_eq!(out.get_pixel(0, 0)[3], 0);
        assert!(out.get_pixel(20, 25)[3] > 240);
        let c = remove_background(&img, &SigParams::default());
        assert!(c.height() < 30);
    }
}
