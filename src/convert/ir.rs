//! IR (biểu diễn trung gian) của tài liệu khi chuyển đổi: Document → Page → Block.
//!
//! Toạ độ là point PDF trong **không gian hiển thị** của trang: gốc trên-trái, y hướng xuống,
//! đã tính `/Rotate`. Các bộ ghi (`writers/`) chỉ đọc IR, không gọi PDFium.

use image::RgbaImage;

/// Khung chữ nhật trục thẳng (min/max), toạ độ hiển thị.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct BBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl BBox {
    /// Tạo khung, tự sắp lại min/max.
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        BBox {
            x0: x0.min(x1),
            y0: y0.min(y1),
            x1: x0.max(x1),
            y1: y0.max(y1),
        }
    }
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn cy(&self) -> f32 {
        (self.y0 + self.y1) / 2.0
    }
    pub fn area(&self) -> f32 {
        self.w().max(0.0) * self.h().max(0.0)
    }
    pub fn union(&self, o: &BBox) -> BBox {
        BBox {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }
    /// Phần chồng nhau theo chiều dọc (âm nếu tách rời).
    pub fn v_overlap(&self, o: &BBox) -> f32 {
        self.y1.min(o.y1) - self.y0.max(o.y0)
    }
    /// Phần chồng nhau theo chiều ngang (âm nếu tách rời).
    pub fn h_overlap(&self, o: &BBox) -> f32 {
        self.x1.min(o.x1) - self.x0.max(o.x0)
    }
}

/// Một đoạn chữ cùng kiểu trong một dòng.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Span {
    pub text: String,
    /// cỡ chữ (point)
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    /// tên font PDF (để ánh xạ font ở 8b qua `fontmatch.rs`)
    pub font: String,
}

impl Span {
    /// Đoạn chữ thường, cỡ 11 pt (tiện cho test và IR dựng tay).
    pub fn plain(text: impl Into<String>) -> Self {
        Span {
            text: text.into(),
            size: 11.0,
            ..Default::default()
        }
    }
    pub fn same_style(&self, o: &Span) -> bool {
        self.bold == o.bold
            && self.italic == o.italic
            && self.font == o.font
            && (self.size - o.size).abs() <= self.size.max(o.size) * 0.05
    }
}

/// Một dòng chữ trên trang.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextLine {
    pub spans: Vec<Span>,
    pub bbox: BBox,
}

impl TextLine {
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
    /// Cỡ chữ lớn nhất trong dòng.
    pub fn size(&self) -> f32 {
        self.spans.iter().map(|s| s.size).fold(0.0, f32::max)
    }
    /// Dòng một đoạn chữ thường (tiện cho test).
    pub fn plain(text: impl Into<String>) -> Self {
        TextLine {
            spans: vec![Span::plain(text)],
            bbox: BBox::default(),
        }
    }
}

/// Ghép chữ các dòng bằng `sep` (bỏ khoảng trắng thừa hai đầu mỗi dòng).
pub fn join_lines(lines: &[TextLine], sep: &str) -> String {
    lines
        .iter()
        .map(|l| l.text().trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Paragraph {
    pub lines: Vec<TextLine>,
    pub bbox: BBox,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Heading {
    /// 1..=6
    pub level: u8,
    pub lines: Vec<TextLine>,
    pub bbox: BBox,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ListItem {
    /// ký hiệu gốc trên trang ("•", "1.", "a)"...), có thể rỗng
    pub marker: String,
    /// mức lồng, 0 = ngoài cùng
    pub level: u8,
    pub lines: Vec<TextLine>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct List {
    pub ordered: bool,
    pub items: Vec<ListItem>,
    pub bbox: BBox,
}

/// Một ô bảng. Lưới `Table::rows` luôn đủ ô; ô bị ô khác gộp vào có `covered = true`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub lines: Vec<TextLine>,
    pub row_span: u16,
    pub col_span: u16,
    pub covered: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            lines: vec![],
            row_span: 1,
            col_span: 1,
            covered: false,
        }
    }
}

impl Cell {
    pub fn text(&self, sep: &str) -> String {
        join_lines(&self.lines, sep)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Table {
    pub rows: Vec<Vec<Cell>>,
    /// bảng có đường kẻ (phát hiện theo nét vẽ vector) hay căn theo cột
    pub bordered: bool,
    pub bbox: BBox,
}

impl Table {
    pub fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImageBlock {
    pub bbox: BBox,
    /// mô tả ngắn (có thể rỗng)
    pub alt: String,
    /// điểm ảnh (8b sẽ điền để nhúng vào DOCX); 8a chỉ ghi vị trí
    pub data: Option<RgbaImage>,
}

#[derive(Clone, Debug)]
pub enum Block {
    Paragraph(Paragraph),
    Heading(Heading),
    List(List),
    Table(Table),
    Image(ImageBlock),
}

impl Block {
    pub fn bbox(&self) -> BBox {
        match self {
            Block::Paragraph(p) => p.bbox,
            Block::Heading(h) => h.bbox,
            Block::List(l) => l.bbox,
            Block::Table(t) => t.bbox,
            Block::Image(i) => i.bbox,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    /// chỉ số trang trong PDF (0-based)
    pub index: usize,
    /// kích thước hiển thị (point) sau khi xoay
    pub width: f32,
    pub height: f32,
    /// góc `/Rotate` (0, 90, 180, 270)
    pub rotation: u16,
    /// các khối theo thứ tự đọc
    pub blocks: Vec<Block>,
    /// ảnh render của trang (chỉ có khi xuất ảnh)
    pub raster: Option<RgbaImage>,
    /// trang ảnh scan chưa có lớp chữ: cần OCR (đường OCR tự động: lát 8d)
    pub needs_ocr: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub pages: Vec<Page>,
}
