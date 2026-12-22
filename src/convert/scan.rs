//! Trang scan (WO-8d): chữ từ OCR và đường kẻ bảng dò trực tiếp trên ảnh.
//!
//! Đường kẻ: các đoạn điểm tối liên tục đủ dài theo hàng (ngang) hoặc cột (dọc), gom các hàng/cột
//! liền nhau của cùng một nét dày. Chữ không tạo ra đoạn tối dài như vậy nên không bị nhầm; viền
//! đen do máy scan ở mép ảnh và mảng tối lớn bị bỏ.

use super::extract::{RawWord, Seg};
use super::ir::BBox;
use super::layout::Word;
use crate::ocr::{OcrLine, OcrResult, OcrWord};
use image::RgbaImage;

/// Ngưỡng độ sáng coi là điểm tối (có mực trong ô).
const DARK: u32 = 140;
/// Ngưỡng độ sáng của điểm thuộc đường kẻ: nét kẻ scan mảnh hay nhạt hơn chữ (đo trên phiếu
/// xuất kho scan 300 dpi: nét đậm trung vị ~105, nét nhạt ~135 với 1/3 số điểm > 140, giấy ~240).
/// Nền ô tô xám đậm hơn ngưỡng này thành mảng dày, bị loại theo `MAX_THICK`.
const LINE_DARK: u32 = 175;
/// nét dày hơn (điểm ảnh) thì là mảng tối, không phải đường kẻ
const MAX_THICK: usize = 8;

fn dark(img: &RgbaImage, x: u32, y: u32) -> bool {
    let p = img.get_pixel(x, y).0;
    let a = p[3] as u32;
    // nền trong suốt coi như trắng
    let lum = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
    let lum = (lum * a + 255 * (255 - a)) / 255;
    lum < LINE_DARK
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
/// Toạ độ trả về theo điểm ảnh của `img` (để gộp vào kết quả OCR cả trang và cùng đi qua bước AI).
pub fn ocr_empty_cells(
    img: &RgbaImage,
    k: f32,
    segs: &[Seg],
    words: &[RawWord],
    recognize: &dyn Fn(&RgbaImage) -> Option<OcrResult>,
) -> CellOcr {
    const MAX_CELLS: usize = 30;
    let mut out = CellOcr::default();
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
                let Some(ink) = ink_box(&crop) else {
                    continue;
                };
                done += 1;
                let ink = [
                    ink[0] + x0 as f32,
                    ink[1] + y0 as f32,
                    ink[2] + x0 as f32,
                    ink[3] + y0 as f32,
                ];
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
                let res = recognize(&canvas).filter(|r| {
                    r.lines
                        .iter()
                        .flat_map(|l| &l.words)
                        .any(|w| !w.text.trim().is_empty())
                });
                let Some(res) = res else {
                    out.unread.push(ink);
                    continue;
                };
                // ảnh ô (phóng to, có lề) → điểm ảnh trang
                let s = scale as f32;
                let map = |v: f32, o: u32| (v - m as f32).max(0.0) / s + o as f32;
                let to_page =
                    |b: [f32; 4]| [map(b[0], x0), map(b[1], y0), map(b[2], x0), map(b[3], y0)];
                for l in &res.lines {
                    let words: Vec<OcrWord> = l
                        .words
                        .iter()
                        .filter(|w| !w.text.trim().is_empty())
                        .map(|w| OcrWord {
                            text: w.text.trim().to_string(),
                            bbox: to_page(w.bbox),
                            conf: w.conf,
                        })
                        .collect();
                    if words.is_empty() {
                        continue;
                    }
                    out.lines.push(OcrLine {
                        bbox: to_page(l.bbox),
                        baseline: map(l.baseline, y0),
                        size: l.size / s,
                        words,
                    });
                }
            }
        }
    }
    out
}

/// Kết quả đọc lại các ô bảng trống của trang scan (toạ độ điểm ảnh ảnh trang).
#[derive(Debug, Default)]
pub struct CellOcr {
    /// dòng chữ đọc được trong ô
    pub lines: Vec<OcrLine>,
    /// khung vùng mực của các ô có mực mà bộ OCR vẫn không đọc ra chữ (chữ số đơn, chữ nhạt…)
    pub unread: Vec<[f32; 4]>,
}

/// Khung vùng mực trong ảnh ô (bỏ ô chỉ có vài chấm bẩn).
fn ink_box(crop: &RgbaImage) -> Option<[f32; 4]> {
    let (mut x0, mut y0, mut x1, mut y1, mut n) = (u32::MAX, u32::MAX, 0, 0, 0usize);
    for (x, y, p) in crop.enumerate_pixels() {
        if (p.0[0] as u32 + p.0[1] as u32 + p.0[2] as u32) < 3 * DARK {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
            n += 1;
        }
    }
    (n >= 8 && x1 >= x0 + 2 && y1 >= y0 + 3).then_some([x0 as f32, y0 as f32, x1 as f32, y1 as f32])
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
    fn inked_cells_ocr_cannot_read_are_reported() {
        let img = page_with_grid();
        let k = 0.5;
        let segs = rules_from_image(&img, k);
        // chữ đã có ở cột phải; ô trái trên có mực (chấm giả) nhưng bộ OCR không đọc ra gì,
        // ô trái dưới trống thật
        let w = |t: &str, x: f32, y: f32| RawWord {
            text: t.into(),
            bbox: BBox::new(x, y, x + 20.0, y + 8.0),
            size: 8.0,
            font: 0,
            color: [0, 0, 0],
        };
        let words = vec![w("A1", 170.0, 60.0), w("B2", 170.0, 90.0)];
        let calls = std::cell::Cell::new(0);
        let none = |_: &RgbaImage| {
            calls.set(calls.get() + 1);
            Some(OcrResult {
                width: 10,
                height: 10,
                lines: vec![],
            })
        };
        let r = ocr_empty_cells(&img, k, &segs, &words, &none);
        assert!(r.lines.is_empty());
        assert_eq!(calls.get(), 1, "chỉ OCR ô có mực");
        assert_eq!(r.unread.len(), 1, "{:?}", r.unread);
        let b = r.unread[0];
        assert!(
            (b[0] - 120.0).abs() < 2.0 && (b[1] - 120.0).abs() < 2.0,
            "{b:?}"
        );
        assert!((b[3] - 130.0).abs() < 2.0, "{b:?}");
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
