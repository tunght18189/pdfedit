//! Dựng PDF mẫu bằng PDFium cho test chuyển đổi (chữ, đường kẻ, ô tô màu, trang xoay).
//! Toạ độ truyền vào theo kiểu hiển thị: gốc trên-trái, y hướng xuống (trang A4 595×842).
#![allow(dead_code)] // các hàm dựng dùng dần ở lát 8b–8d

use crate::engine::{Editor, init_pdfium};
use pdfium_render::prelude::*;

pub const W: f32 = 595.0;
pub const H: f32 = 842.0;

/// Tài liệu `pages` trang A4 trắng; `None` nếu máy không tải được PDFium.
pub fn editor(pages: usize) -> Option<Editor> {
    let pdfium = match init_pdfium() {
        Ok(p) => p,
        Err(_) => {
            eprintln!("bỏ qua: không tải được PDFium");
            return None;
        }
    };
    let mut ed = Editor::new_empty(pdfium).ok()?;
    for i in 0..pages {
        ed.insert_blank(i).ok()?;
    }
    Some(ed)
}

fn page_of(ed: &Editor, page: usize) -> PdfPage<'static> {
    ed.doc.pages().get(page as i32).expect("trang")
}

/// Chữ Helvetica (chỉ ASCII), góc trên-trái của dòng tại (x, y).
pub fn text(ed: &mut Editor, page: usize, x: f32, y: f32, size: f32, s: &str) {
    text_font(ed, page, x, y, size, s, false);
}

/// Như `text` nhưng chữ đậm (Helvetica-Bold).
pub fn bold(ed: &mut Editor, page: usize, x: f32, y: f32, size: f32, s: &str) {
    text_font(ed, page, x, y, size, s, true);
}

fn text_font(ed: &mut Editor, page: usize, x: f32, y: f32, size: f32, s: &str, bold: bool) {
    let font = if bold {
        ed.doc.fonts_mut().helvetica_bold()
    } else {
        ed.doc.fonts_mut().helvetica()
    };
    let mut t = PdfPageTextObject::new(&ed.doc, s, font, PdfPoints::new(size)).expect("tạo chữ");
    // đường chân chữ cách đỉnh dòng ~0.8 cỡ chữ
    t.translate(PdfPoints::new(x), PdfPoints::new(H - y - size * 0.8))
        .expect("dời chữ");
    let mut p = page_of(ed, page);
    p.objects_mut().add_text_object(t).expect("thêm chữ");
    p.regenerate_content().expect("ghi nội dung");
}

/// Đường kẻ (nét 0.8 pt) từ (x0, y0) đến (x1, y1).
pub fn line(ed: &mut Editor, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) {
    let mut path = PdfPagePathObject::new(
        &ed.doc,
        PdfPoints::new(x0),
        PdfPoints::new(H - y0),
        Some(PdfColor::BLACK),
        Some(PdfPoints::new(0.8)),
        None,
    )
    .expect("đường");
    path.line_to(PdfPoints::new(x1), PdfPoints::new(H - y1))
        .expect("line_to");
    let mut p = page_of(ed, page);
    p.objects_mut().add_path_object(path).expect("thêm đường");
    p.regenerate_content().expect("ghi nội dung");
}

/// Ô chữ nhật có viền (không tô).
pub fn rect(ed: &mut Editor, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) {
    let r = PdfRect::new_from_values(H - y1, x0, H - y0, x1);
    let path = PdfPagePathObject::new_rect(
        &ed.doc,
        r,
        Some(PdfColor::BLACK),
        Some(PdfPoints::new(0.8)),
        None,
    )
    .expect("ô");
    let mut p = page_of(ed, page);
    p.objects_mut().add_path_object(path).expect("thêm ô");
    p.regenerate_content().expect("ghi nội dung");
}

/// Hình chữ nhật tô đặc, không viền (đường kẻ vẽ bằng ô mảnh).
pub fn fill(ed: &mut Editor, page: usize, x0: f32, y0: f32, x1: f32, y1: f32) {
    fill_color(ed, page, [x0, y0, x1, y1], PdfColor::BLACK);
}

/// Như `fill` nhưng tô màu tuỳ chọn, khung `[x0, y0, x1, y1]`.
pub fn fill_color(ed: &mut Editor, page: usize, b: [f32; 4], color: PdfColor) {
    let [x0, y0, x1, y1] = b;
    let r = PdfRect::new_from_values(H - y1, x0, H - y0, x1);
    let path = PdfPagePathObject::new_rect(&ed.doc, r, None, None, Some(color)).expect("ô tô");
    let mut p = page_of(ed, page);
    p.objects_mut().add_path_object(path).expect("thêm ô tô");
    p.regenerate_content().expect("ghi nội dung");
}

/// Lưới bảng kẻ: các đường ngang tại `ys`, dọc tại `xs`, đủ khung.
pub fn grid(ed: &mut Editor, page: usize, xs: &[f32], ys: &[f32]) {
    let (x0, x1) = (xs[0], xs[xs.len() - 1]);
    let (y0, y1) = (ys[0], ys[ys.len() - 1]);
    for &y in ys {
        line(ed, page, x0, y, x1, y);
    }
    for &x in xs {
        line(ed, page, x, y0, x, y1);
    }
}
