//! Trang scan (WO-8d): chữ từ OCR và đường kẻ bảng dò trực tiếp trên ảnh.
//!
//! Đường kẻ: các đoạn điểm tối liên tục đủ dài theo hàng (ngang) hoặc cột (dọc), gom các hàng/cột
//! liền nhau của cùng một nét dày. Chữ không tạo ra đoạn tối dài như vậy nên không bị nhầm; viền
//! đen do máy scan ở mép ảnh và mảng tối lớn bị bỏ.

use super::extract::{RawWord, Seg};
use super::ir::BBox;
use super::layout::Word;
use crate::ocr::OcrResult;
use image::RgbaImage;

/// Ngưỡng độ sáng coi là điểm tối.
const DARK: u32 = 140;
/// nét dày hơn (điểm ảnh) thì là mảng tối, không phải đường kẻ
const MAX_THICK: usize = 8;

fn dark(img: &RgbaImage, x: u32, y: u32) -> bool {
    let p = img.get_pixel(x, y).0;
    let a = p[3] as u32;
    // nền trong suốt coi như trắng
    let lum = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
    let lum = (lum * a + 255 * (255 - a)) / 255;
    lum < DARK
}

/// Đoạn tối theo một trục: (vị trí trên trục kia, đầu, cuối) — dài ít nhất `min_len`.
fn runs(img: &RgbaImage, horizontal: bool, min_len: u32) -> Vec<(u32, u32, u32)> {
    let (w, h) = img.dimensions();
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let mut out = vec![];
    for o in 0..outer {
        let mut start: Option<u32> = None;
        // cho phép đứt quãng 1-2 điểm (nét scan mờ)
        let mut gap = 0;
        let mut last_dark = 0;
        for i in 0..=inner {
            let d = i < inner
                && if horizontal {
                    dark(img, i, o)
                } else {
                    dark(img, o, i)
                };
            if d {
                if start.is_none() {
                    start = Some(i);
                }
                gap = 0;
                last_dark = i;
            } else if let Some(s) = start {
                gap += 1;
                if gap > 2 || i == inner {
                    if last_dark + 1 - s >= min_len {
                        out.push((o, s, last_dark + 1));
                    }
                    start = None;
                    gap = 0;
                }
            }
        }
    }
    out
}

/// Gom các đoạn ở hàng/cột liền nhau (cùng một nét dày) thành một nét:
/// (vị trí giữa, đầu, cuối, độ dày).
fn merge_runs(mut r: Vec<(u32, u32, u32)>) -> Vec<(f32, u32, u32, usize)> {
    struct G {
        last: u32,
        a: u32,
        b: u32,
        thick: usize,
        sum: u64,
    }
    r.sort_by_key(|x| (x.0, x.1));
    let mut open: Vec<G> = vec![];
    let mut done: Vec<G> = vec![];
    for (o, a, b) in r {
        // nét không còn hàng liền kề: đã xong
        let mut i = 0;
        while i < open.len() {
            if open[i].last + 1 < o {
                done.push(open.swap_remove(i));
            } else {
                i += 1;
            }
        }
        let len = b - a;
        match open.iter_mut().find(|g| {
            (g.last + 1 == o || g.last == o) && overlap(a, b, g.a, g.b) * 2 > len.min(g.b - g.a)
        }) {
            Some(g) => {
                if g.last != o {
                    g.thick += 1;
                    g.sum += o as u64;
                    g.last = o;
                }
                g.a = g.a.min(a);
                g.b = g.b.max(b);
            }
            None => open.push(G {
                last: o,
                a,
                b,
                thick: 1,
                sum: o as u64,
            }),
        }
    }
    done.extend(open);
    done.into_iter()
        .map(|g| (g.sum as f32 / g.thick as f32, g.a, g.b, g.thick))
        .collect()
}

fn overlap(a0: u32, a1: u32, b0: u32, b1: u32) -> u32 {
    a1.min(b1).saturating_sub(a0.max(b0))
}

/// Đường kẻ ngang/dọc trên ảnh trang; `k` = point / điểm ảnh.
pub fn rules_from_image(img: &RgbaImage, k: f32) -> Vec<Seg> {
    let (w, h) = img.dimensions();
    if w < 50 || h < 50 {
        return vec![];
    }
    let mut out = vec![];
    for horizontal in [true, false] {
        let span = if horizontal { w } else { h };
        let across = if horizontal { h } else { w };
        let min_len = (span / 30).max(40);
        for (pos, a, b, thick) in merge_runs(runs(img, horizontal, min_len)) {
            // viền đen mép ảnh, mảng tối lớn
            if thick > MAX_THICK
                || pos < 3.0
                || pos > across as f32 - 4.0
                || (b - a) as f32 > span as f32 * 0.98
            {
                continue;
            }
            let (a, b) = (a as f32 * k, b as f32 * k);
            let p = (pos + 0.5) * k;
            out.push(if horizontal {
                Seg {
                    x0: a,
                    y0: p,
                    x1: b,
                    y1: p,
                }
            } else {
                Seg {
                    x0: p,
                    y0: a,
                    x1: p,
                    y1: b,
                }
            });
        }
    }
    out
}

/// Ô trống của bảng kẻ trên trang scan: bộ OCR cả trang hay bỏ sót chữ ngắn sát đường kẻ, nên cắt
/// riêng từng ô (bỏ viền, phóng to, thêm lề trắng) và nhận dạng lại. Tối đa `MAX_CELLS` ô / trang (giữ thời gian chạy).
pub fn ocr_empty_cells(
    img: &RgbaImage,
    k: f32,
    segs: &[Seg],
    words: &mut Vec<RawWord>,
    recognize: &dyn Fn(&RgbaImage) -> Option<OcrResult>,
) {
    const MAX_CELLS: usize = 30;
    let mut lw: Vec<Word> = words
        .iter()
        .map(|w| Word {
            text: w.text.clone(),
            bbox: w.bbox,
            baseline: w.bbox.y1 - w.bbox.h() * 0.2,
            size: w.size,
            ..Default::default()
        })
        .collect();
    let tables = super::tables::ruled(segs, &[], &mut lw, &[]);
    let mut done = 0;
    for t in &tables {
        let mut ys = vec![t.bbox.y0];
        for h in &t.row_heights {
            ys.push(ys[ys.len() - 1] + h);
        }
        let mut xs = vec![t.bbox.x0];
        for w in &t.col_widths {
            xs.push(xs[xs.len() - 1] + w);
        }
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if cell.covered || !cell.lines.is_empty() || done >= MAX_CELLS {
                    continue;
                }
                let (r1, c1) = (
                    (r + cell.row_span.max(1) as usize).min(ys.len() - 1),
                    (c + cell.col_span.max(1) as usize).min(xs.len() - 1),
                );
                let pad = 2.5 / k.max(0.01);
                let (x0, y0) = (
                    (xs[c] / k + pad).max(0.0) as u32,
                    (ys[r] / k + pad).max(0.0) as u32,
                );
                let (x1, y1) = (
                    ((xs[c1] / k - pad) as u32).min(img.width()),
                    ((ys[r1] / k - pad) as u32).min(img.height()),
                );
                if x1 <= x0 + 8 || y1 <= y0 + 8 {
                    continue;
                }
                let crop = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
                // ô không có điểm tối nào: trống thật, khỏi OCR
                if !crop
                    .pixels()
                    .any(|p| (p.0[0] as u32 + p.0[1] as u32 + p.0[2] as u32) < 3 * DARK)
                {
                    continue;
                }
                done += 1;
                let scale = if crop.height() < 80 { 2 } else { 1 };
                let big = image::imageops::resize(
                    &crop,
                    crop.width() * scale,
                    crop.height() * scale,
                    image::imageops::FilterType::CatmullRom,
                );
                let m = 24;
                let mut canvas = RgbaImage::from_pixel(
                    big.width() + 2 * m,
                    big.height() + 2 * m,
                    image::Rgba([255, 255, 255, 255]),
                );
                image::imageops::overlay(&mut canvas, &big, m as i64, m as i64);
                let Some(res) = recognize(&canvas) else {
                    continue;
                };
                let f = k / scale as f32;
                for l in &res.lines {
                    for w in &l.words {
                        let t = w.text.trim();
                        if t.is_empty() {
                            continue;
                        }
                        let [a, b, c2, d] = w.bbox;
                        let map = |v: f32, o: u32| (v - m as f32).max(0.0) * f + o as f32 * k;
                        words.push(RawWord {
                            text: t.to_string(),
                            bbox: BBox::new(map(a, x0), map(b, y0), map(c2, x0), map(d, y0)),
                            size: (l.size * f).clamp(4.0, 72.0),
                            font: 0,
                            color: [0, 0, 0],
                        });
                    }
                }
            }
        }
    }
}

/// Từ OCR (điểm ảnh) → từ thô (point). Bỏ từ rỗng và từ độ tin cậy rất thấp (nhiễu).
pub fn words_from_ocr(res: &OcrResult, k: f32) -> Vec<RawWord> {
    let mut out = vec![];
    for l in &res.lines {
        let size = (l.size * k).clamp(4.0, 72.0);
        for w in &l.words {
            let t = w.text.trim();
            if t.is_empty()
                || (w.conf >= 0.0
                    && w.conf < 20.0
                    && t.chars().count() <= 2
                    && !t.chars().all(char::is_alphanumeric))
            {
                continue;
            }
            let [x0, y0, x1, y1] = w.bbox;
            out.push(RawWord {
                text: t.to_string(),
                bbox: BBox::new(x0 * k, y0 * k, x1 * k, y1 * k),
                size,
                font: 0,
                color: [0, 0, 0],
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::{OcrLine, OcrWord};

    fn page_with_grid() -> RgbaImage {
        let mut img = RgbaImage::from_pixel(600, 400, image::Rgba([255, 255, 255, 255]));
        let black = image::Rgba([0, 0, 0, 255]);
        // lưới 3x2 ô, nét dày 2px
        for y in [100u32, 160, 220] {
            for x in 100..500 {
                img.put_pixel(x, y, black);
                img.put_pixel(x, y + 1, black);
            }
        }
        for x in [100u32, 300, 499] {
            for y in 100..222 {
                img.put_pixel(x, y, black);
            }
        }
        // chữ giả: các chấm ngắn không thành đường kẻ
        for x in (120..280).step_by(6) {
            for y in 120..130 {
                img.put_pixel(x, y, black);
            }
        }
        // viền đen mép trái do máy scan
        for y in 0..400 {
            for x in 0..3 {
                img.put_pixel(x, y, black);
            }
        }
        img
    }

    #[test]
    fn grid_lines_are_found_and_text_ignored() {
        let segs = rules_from_image(&page_with_grid(), 0.5);
        let h: Vec<&Seg> = segs.iter().filter(|s| s.horizontal()).collect();
        let v: Vec<&Seg> = segs.iter().filter(|s| !s.horizontal()).collect();
        assert_eq!(h.len(), 3, "{h:?}");
        assert_eq!(v.len(), 3, "{v:?}");
        assert!((h[0].y0 - 50.5).abs() < 0.6, "{:?}", h[0]);
        assert!((h[0].x0 - 50.0).abs() < 1.0 && (h[0].x1 - 250.0).abs() < 1.0);
    }

    #[test]
    fn ocr_words_scale_to_points() {
        let res = OcrResult {
            width: 1000,
            height: 1000,
            lines: vec![OcrLine {
                bbox: [100.0, 100.0, 400.0, 140.0],
                baseline: 135.0,
                size: 40.0,
                words: vec![
                    OcrWord {
                        text: "Xin".into(),
                        bbox: [100.0, 100.0, 180.0, 140.0],
                        conf: 95.0,
                    },
                    OcrWord {
                        text: " ".into(),
                        bbox: [0.0; 4],
                        conf: 0.0,
                    },
                    OcrWord {
                        text: "chào".into(),
                        bbox: [200.0, 100.0, 400.0, 140.0],
                        conf: 90.0,
                    },
                ],
            }],
        };
        let w = words_from_ocr(&res, 0.24);
        assert_eq!(w.len(), 2);
        assert_eq!(w[1].text, "chào");
        assert!((w[1].bbox.x0 - 48.0).abs() < 0.01 && (w[0].size - 9.6).abs() < 0.01);
    }
}
