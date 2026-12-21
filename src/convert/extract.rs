//! Trích thô một trang qua PDFium (chữ + toạ độ, khung ảnh, ảnh render) và dựng khối IR cơ bản.
//!
//! - `extract_page` chạy trên **luồng chính** (tài liệu PDFium không `Send`), đọc từ `Editor`
//!   đang mở nên PDF mã hoá (WO-7) đã mở được thì trích được, kể cả thay đổi chưa lưu.
//!   Không sửa tài liệu.
//! - `RawPage` là dữ liệu thuần (`Send`): gửi sang luồng nền, `build_page` dựng `ir::Page`.
//! - Lớp chữ OCR ẩn có sẵn được dùng như chữ thường. Trang scan chưa có lớp chữ được đánh dấu
//!   `needs_ocr` (hook cho lát 8d: điền `RawPage::runs` từ Tesseract trước khi gọi `build_page`).
//! - Ghép dòng/đoạn ở đây chỉ là bản tối thiểu một cột cho 8a; `layout.rs` (8b) sẽ thay thế
//!   (cột, tiêu đề, danh sách, bảng).

use super::ir::{BBox, Block, ImageBlock, Page, Paragraph, Span, TextLine};
use crate::engine::{Editor, ObjKind};
use anyhow::Result;
use image::RgbaImage;

/// Cạnh dài tối đa của ảnh render (px), tránh hết bộ nhớ khi chọn DPI cao cho trang khổ lớn.
pub const MAX_RENDER_PX: f32 = 12000.0;

/// Một đoạn chữ thô (một text object của PDF hoặc một dòng OCR).
#[derive(Clone, Debug, Default)]
pub struct RawRun {
    pub text: String,
    pub bbox: BBox,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub font: String,
    /// chữ ẩn (lớp chữ OCR)
    pub invisible: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RawImage {
    pub bbox: BBox,
}

/// Dữ liệu thô của một trang, độc lập với PDFium.
#[derive(Clone, Debug, Default)]
pub struct RawPage {
    pub index: usize,
    pub width: f32,
    pub height: f32,
    pub rotation: u16,
    pub runs: Vec<RawRun>,
    pub images: Vec<RawImage>,
    pub raster: Option<RgbaImage>,
    /// trang là ảnh scan (không có chữ thật hiện ra, có ảnh phủ phần lớn trang)
    pub scan: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtractOptions {
    /// trích chữ và khung ảnh
    pub text: bool,
    /// render trang ở DPI này (xuất ảnh)
    pub render_dpi: Option<f32>,
}

/// Bỏ ký tự điều khiển PDFium chèn vào (xuống dòng, gạch nối mềm `\u{2}`).
fn clean_text(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\r' | '\n' => Some(' '),
            '\u{2}' | '\u{0}' | '\u{feff}' => None,
            c => Some(c),
        })
        .collect()
}

/// Góc xoay hiển thị (0/90/180/270) từ ma trận trang → hiển thị.
fn rotation_of(m: &crate::geom::Affine) -> u16 {
    let deg = m.b.atan2(m.a).to_degrees();
    (((deg / 90.0).round() as i32).rem_euclid(4) * 90) as u16
}

fn to_bbox(r: &crate::geom::R) -> BBox {
    BBox::new(r.x0, r.y0, r.x1, r.y1)
}

/// Trích thô trang `page`. Chạy trên luồng giữ tài liệu PDFium.
pub fn extract_page(ed: &Editor, page: usize, opt: &ExtractOptions) -> Result<RawPage> {
    let g = ed.geom(page)?;
    let mut raw = RawPage {
        index: page,
        width: g.disp_w,
        height: g.disp_h,
        rotation: rotation_of(&g.to_disp),
        ..Default::default()
    };
    if opt.text {
        for r in ed.text_runs(page)? {
            let text = clean_text(&r.text);
            if text.trim().is_empty() {
                continue;
            }
            raw.runs.push(RawRun {
                text,
                bbox: to_bbox(&r.bounds.transform(&g.to_disp)),
                size: r.size,
                bold: r.bold,
                italic: r.italic,
                font: r.font_name,
                invisible: r.invisible,
            });
        }
        for o in ed.objects(page)? {
            if o.kind == ObjKind::Image {
                raw.images.push(RawImage {
                    bbox: to_bbox(&o.bounds.transform(&g.to_disp)),
                });
            }
        }
        raw.scan = ed.page_is_scan(page);
    }
    if let Some(dpi) = opt.render_dpi {
        let k = (dpi.max(1.0) / 72.0).min(MAX_RENDER_PX / g.disp_w.max(g.disp_h).max(1.0));
        let w = (g.disp_w * k).round().max(16.0) as u32;
        raw.raster = Some(ed.render(page, w)?);
    }
    Ok(raw)
}

/// Dựng `ir::Page` từ dữ liệu thô. `with_text`: dựng khối chữ/ảnh (false khi chỉ xuất ảnh).
pub fn build_page(raw: RawPage, with_text: bool) -> Page {
    let mut page = Page {
        index: raw.index,
        width: raw.width,
        height: raw.height,
        rotation: raw.rotation,
        raster: raw.raster,
        ..Default::default()
    };
    if !with_text {
        return page;
    }
    let has_ocr_layer = raw.runs.iter().any(|r| r.invisible);
    page.needs_ocr = raw.scan && raw.runs.is_empty();
    let page_area = (raw.width * raw.height).max(1.0);
    let mut blocks: Vec<Block> = group_paragraphs(group_lines(raw.runs))
        .into_iter()
        .map(Block::Paragraph)
        .collect();
    for im in raw.images {
        // ảnh nền của trang scan (đã có chữ OCR hoặc là cả trang) không phải hình minh hoạ
        if (raw.scan || has_ocr_layer) && im.bbox.area() > page_area * 0.4 {
            continue;
        }
        if im.bbox.w() < 2.0 || im.bbox.h() < 2.0 {
            continue;
        }
        blocks.push(Block::Image(ImageBlock {
            bbox: im.bbox,
            ..Default::default()
        }));
    }
    // thứ tự đọc một cột: trên xuống, trái sang
    blocks.sort_by(|a, b| {
        let (a, b) = (a.bbox(), b.bbox());
        a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0))
    });
    page.blocks = blocks;
    page
}

fn run_size(r: &RawRun) -> f32 {
    if r.size > 0.5 {
        r.size
    } else {
        r.bbox.h().max(1.0)
    }
}

/// Gom các đoạn chữ thành dòng (chồng nhau theo chiều dọc), mỗi dòng sắp trái sang phải.
pub fn group_lines(runs: Vec<RawRun>) -> Vec<TextLine> {
    let mut runs: Vec<RawRun> = runs
        .into_iter()
        .filter(|r| !r.text.trim().is_empty() && r.bbox.h() > 0.0)
        .collect();
    runs.sort_by(|a, b| {
        a.bbox
            .cy()
            .total_cmp(&b.bbox.cy())
            .then(a.bbox.x0.total_cmp(&b.bbox.x0))
    });
    let mut groups: Vec<(BBox, Vec<RawRun>)> = vec![];
    for r in runs {
        let hit = groups
            .iter()
            .rposition(|(b, _)| b.v_overlap(&r.bbox) >= 0.5 * b.h().min(r.bbox.h()));
        match hit {
            Some(i) => {
                let (b, v) = &mut groups[i];
                // chữ vẽ chồng hai lần (giả đậm) chỉ lấy một lần
                let tol = run_size(&r) * 0.2;
                let dup = v.iter().any(|o| {
                    o.text == r.text
                        && (o.bbox.x0 - r.bbox.x0).abs() <= tol
                        && (o.bbox.y0 - r.bbox.y0).abs() <= tol
                });
                if !dup {
                    *b = b.union(&r.bbox);
                    v.push(r);
                }
            }
            None => groups.push((r.bbox, vec![r])),
        }
    }
    groups.sort_by(|a, b| a.0.y0.total_cmp(&b.0.y0).then(a.0.x0.total_cmp(&b.0.x0)));
    groups
        .into_iter()
        .map(|(bbox, v)| make_line(bbox, v))
        .collect()
}

fn make_line(bbox: BBox, mut runs: Vec<RawRun>) -> TextLine {
    runs.sort_by(|a, b| a.bbox.x0.total_cmp(&b.bbox.x0));
    let mut spans: Vec<Span> = vec![];
    let mut prev_x1: Option<f32> = None;
    for r in runs {
        let size = run_size(&r);
        let mut text = r.text;
        if let Some(x1) = prev_x1 {
            let gap = r.bbox.x0 - x1;
            let ends_ws = spans
                .last()
                .is_some_and(|s| s.text.ends_with(char::is_whitespace));
            let starts_ws = text.starts_with(char::is_whitespace);
            if gap > size * 2.0 {
                // khoảng trống rộng (cột / ô cách xa): giữ dấu tab để bảng không viền còn đọc được
                text = format!("\t{}", text.trim_start());
                if ends_ws && let Some(s) = spans.last_mut() {
                    s.text.truncate(s.text.trim_end().len());
                }
            } else if gap > size * 0.15 && !ends_ws && !starts_ws {
                text.insert(0, ' ');
            }
        }
        prev_x1 = Some(prev_x1.map_or(r.bbox.x1, |x| x.max(r.bbox.x1)));
        let span = Span {
            text,
            size,
            bold: r.bold,
            italic: r.italic,
            font: r.font,
        };
        match spans.last_mut() {
            Some(s) if s.same_style(&span) => s.text.push_str(&span.text),
            _ => spans.push(span),
        }
    }
    TextLine { spans, bbox }
}

/// Gom các dòng liền nhau (khoảng cách nhỏ, cùng cỡ chữ, chồng nhau theo chiều ngang) thành đoạn.
pub fn group_paragraphs(lines: Vec<TextLine>) -> Vec<Paragraph> {
    let mut paras: Vec<Paragraph> = vec![];
    for line in lines {
        let joins = paras
            .last()
            .and_then(|p| p.lines.last())
            .is_some_and(|prev| continues(prev, &line));
        match paras.last_mut() {
            Some(p) if joins => {
                p.bbox = p.bbox.union(&line.bbox);
                p.lines.push(line);
            }
            _ => paras.push(Paragraph {
                bbox: line.bbox,
                lines: vec![line],
            }),
        }
    }
    paras
}

fn continues(prev: &TextLine, cur: &TextLine) -> bool {
    let gap = cur.bbox.y0 - prev.bbox.y1;
    let (a, b) = (prev.size().max(0.5), cur.size().max(0.5));
    let ratio = a.max(b) / a.min(b);
    // theo cỡ chữ (không theo khung chữ: khung có thể thấp hơn cỡ chữ nhiều)
    let size = a.max(b);
    gap <= size * 0.9 && gap >= -size * 0.5 && ratio <= 1.25 && prev.bbox.h_overlap(&cur.bbox) > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, x0: f32, y0: f32, x1: f32, size: f32) -> RawRun {
        RawRun {
            text: text.into(),
            bbox: BBox::new(x0, y0, x1, y0 + size),
            size,
            ..Default::default()
        }
    }

    #[test]
    fn clean_text_drops_control_chars() {
        assert_eq!(clean_text("Tiếng\r\nViệt\u{2}"), "Tiếng  Việt");
    }

    #[test]
    fn rotation_from_matrix() {
        use crate::geom::Affine;
        assert_eq!(
            rotation_of(&Affine::new(1.0, 0.0, 0.0, -1.0, 0.0, 800.0)),
            0
        );
        assert_eq!(rotation_of(&Affine::new(0.0, 1.0, 1.0, 0.0, 0.0, 0.0)), 90);
        assert_eq!(
            rotation_of(&Affine::new(-1.0, 0.0, 0.0, 1.0, 600.0, 0.0)),
            180
        );
        assert_eq!(
            rotation_of(&Affine::new(0.0, -1.0, -1.0, 0.0, 800.0, 600.0)),
            270
        );
    }

    #[test]
    fn runs_join_into_lines_left_to_right_with_spaces() {
        // thứ tự đầu vào lộn xộn; "Xin" và "chào" cách một khoảng trắng
        let runs = vec![
            run("chào", 40.0, 100.0, 70.0, 10.0),
            run("dòng hai", 10.0, 115.0, 60.0, 10.0),
            run("Xin", 10.0, 100.5, 30.0, 10.0),
        ];
        let lines = group_lines(runs);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text(), "Xin chào");
        assert_eq!(lines[1].text(), "dòng hai");
    }

    #[test]
    fn touching_runs_are_not_split_and_wide_gaps_become_tabs() {
        let runs = vec![
            run("Ti", 10.0, 100.0, 20.0, 10.0),
            run("ếng", 20.5, 100.0, 35.0, 10.0),
            run("100", 200.0, 100.0, 220.0, 10.0),
        ];
        let lines = group_lines(runs);
        assert_eq!(lines[0].text(), "Tiếng\t100");
    }

    #[test]
    fn duplicated_fake_bold_text_is_kept_once() {
        let runs = vec![
            run("Đậm", 10.0, 100.0, 30.0, 10.0),
            run("Đậm", 10.3, 100.0, 30.3, 10.0),
        ];
        assert_eq!(group_lines(runs)[0].text(), "Đậm");
    }

    #[test]
    fn lines_group_into_paragraphs_by_gap() {
        let runs = vec![
            run("Đoạn một dòng 1", 10.0, 100.0, 200.0, 10.0),
            run("Đoạn một dòng 2", 10.0, 112.0, 200.0, 10.0),
            run("Đoạn hai", 10.0, 150.0, 200.0, 10.0),
        ];
        let paras = group_paragraphs(group_lines(runs));
        assert_eq!(paras.len(), 2);
        assert_eq!(paras[0].lines.len(), 2);
        assert_eq!(paras[1].lines[0].text(), "Đoạn hai");
    }

    #[test]
    fn scan_page_without_text_needs_ocr_and_drops_background() {
        let raw = RawPage {
            width: 600.0,
            height: 800.0,
            scan: true,
            images: vec![RawImage {
                bbox: BBox::new(0.0, 0.0, 600.0, 800.0),
            }],
            ..Default::default()
        };
        let page = build_page(raw, true);
        assert!(page.needs_ocr);
        assert!(page.blocks.is_empty());
    }

    #[test]
    fn ocr_layer_counts_as_text() {
        let mut r = run("Chữ OCR", 10.0, 100.0, 80.0, 10.0);
        r.invisible = true;
        let raw = RawPage {
            width: 600.0,
            height: 800.0,
            scan: true,
            runs: vec![r],
            images: vec![RawImage {
                bbox: BBox::new(0.0, 0.0, 600.0, 800.0),
            }],
            ..Default::default()
        };
        let page = build_page(raw, true);
        assert!(!page.needs_ocr);
        assert_eq!(page.blocks.len(), 1);
    }

    #[test]
    fn blocks_follow_reading_order_and_keep_small_images() {
        let raw = RawPage {
            width: 600.0,
            height: 800.0,
            runs: vec![
                run("Dưới", 10.0, 300.0, 50.0, 10.0),
                run("Trên", 10.0, 50.0, 50.0, 10.0),
            ],
            images: vec![RawImage {
                bbox: BBox::new(10.0, 100.0, 200.0, 250.0),
            }],
            ..Default::default()
        };
        let page = build_page(raw, true);
        let kinds: Vec<&str> = page
            .blocks
            .iter()
            .map(|b| match b {
                Block::Paragraph(_) => "p",
                Block::Image(_) => "img",
                _ => "?",
            })
            .collect();
        assert_eq!(kinds, ["p", "img", "p"]);
    }

    #[test]
    fn image_only_build_has_no_blocks() {
        let raw = RawPage {
            runs: vec![run("x", 0.0, 0.0, 5.0, 10.0)],
            ..Default::default()
        };
        let page = build_page(raw, false);
        assert!(page.blocks.is_empty() && !page.needs_ocr);
    }
}
