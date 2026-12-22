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
    pub fn cx(&self) -> f32 {
        (self.x0 + self.x1) / 2.0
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
    pub fn contains_pt(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
    /// Nới rộng mỗi phía `d`.
    pub fn grow(&self, d: f32) -> BBox {
        BBox {
            x0: self.x0 - d,
            y0: self.y0 - d,
            x1: self.x1 + d,
            y1: self.y1 + d,
        }
    }
}

/// Khung bao của nhiều khung (None nếu rỗng).
pub fn union_all<'a>(it: impl IntoIterator<Item = &'a BBox>) -> Option<BBox> {
    it.into_iter().fold(None, |acc: Option<BBox>, b| {
        Some(acc.map_or(*b, |a| a.union(b)))
    })
}

/// Một đoạn chữ cùng kiểu trong một dòng.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    /// cỡ chữ (point)
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// màu chữ RGB
    pub color: [u8; 3],
    /// tên font PDF (để ánh xạ font qua `fontmatch.rs`)
    pub font: String,
    /// font có chân / đơn cách (gợi ý khi không tìm được font cùng họ)
    pub serif: bool,
    pub fixed: bool,
}

impl Default for Span {
    fn default() -> Self {
        Span {
            text: String::new(),
            size: 11.0,
            bold: false,
            italic: false,
            underline: false,
            color: [0, 0, 0],
            font: String::new(),
            serif: false,
            fixed: false,
        }
    }
}

impl Span {
    /// Đoạn chữ thường, cỡ 11 pt (tiện cho test và IR dựng tay).
    pub fn plain(text: impl Into<String>) -> Self {
        Span {
            text: text.into(),
            ..Default::default()
        }
    }
    pub fn same_style(&self, o: &Span) -> bool {
        self.bold == o.bold
            && self.italic == o.italic
            && self.underline == o.underline
            && self.color == o.color
            && self.font == o.font
            && (self.size - o.size).abs() <= self.size.max(o.size) * 0.05
    }
}

/// Một dòng chữ trên trang.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextLine {
    pub spans: Vec<Span>,
    pub bbox: BBox,
    /// x (hiển thị) của phần chữ sau mỗi dấu tab trong dòng (để đặt điểm dừng tab)
    pub tabs: Vec<f32>,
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
            ..Default::default()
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

/// Gộp các dòng thành một dãy đoạn chữ liên tục (dàn lại dòng): thêm dấu cách giữa các dòng, bỏ
/// gạch nối cuối dòng khi chữ sau viết thường ("infor-" + "mation" → "information"), gộp đoạn
/// cùng kiểu. Dấu tab trong dòng (cột cách xa) đổi thành dấu cách.
pub fn reflow(lines: &[TextLine]) -> Vec<Span> {
    let mut out: Vec<Span> = vec![];
    let push = |out: &mut Vec<Span>, s: Span| {
        if s.text.is_empty() {
            return;
        }
        match out.last_mut() {
            Some(p) if p.same_style(&s) => p.text.push_str(&s.text),
            _ => out.push(s),
        }
    };
    for (li, line) in lines.iter().enumerate() {
        let n = line.spans.len();
        for (si, sp) in line.spans.iter().enumerate() {
            let mut s = sp.clone();
            s.text = s.text.replace(['\t', '\u{a0}'], " ").replace('\u{ad}', "");
            if si == 0 {
                s.text = s.text.trim_start().to_string();
                if li > 0 {
                    // nối với dòng trước
                    let prev_hyphen = out.last().is_some_and(|p| {
                        let t = p.text.trim_end();
                        t.ends_with('-') && t.chars().rev().nth(1).is_some_and(char::is_alphabetic)
                    });
                    let next_lower = s.text.chars().next().is_some_and(char::is_lowercase);
                    if prev_hyphen && next_lower {
                        if let Some(p) = out.last_mut() {
                            let t = p.text.trim_end().trim_end_matches('-').to_string();
                            p.text = t;
                        }
                    } else if let Some(p) = out.last_mut() {
                        // "Covid-" + "19": giữ gạch nối, không thêm dấu cách
                        if !p.text.ends_with(' ') && !p.text.trim_end().ends_with('-') {
                            let t = p.text.trim_end().to_string();
                            p.text = t;
                            if s.same_style(p) {
                                p.text.push(' ');
                            } else {
                                s.text.insert(0, ' ');
                            }
                        }
                    }
                }
            }
            if si + 1 == n {
                s.text = s.text.trim_end().to_string();
            }
            push(&mut out, s);
        }
    }
    // gộp khoảng trắng liên tiếp
    for s in &mut out {
        while s.text.contains("  ") {
            s.text = s.text.replace("  ", " ");
        }
    }
    out
}

/// Căn lề đoạn văn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Paragraph {
    pub lines: Vec<TextLine>,
    pub bbox: BBox,
    pub align: Align,
    /// thụt lề trái so với mép vùng chữ (point)
    pub indent: f32,
    /// thụt dòng đầu (point, âm = treo)
    pub first_indent: f32,
    /// khoảng cách với khối phía trên (point)
    pub space_before: f32,
    /// khoảng cách đường chân giữa các dòng / cỡ chữ (0 = không rõ)
    pub line_pitch: f32,
}

impl Paragraph {
    pub fn text(&self) -> String {
        join_lines(&self.lines, " ")
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Heading {
    /// 1..=6
    pub level: u8,
    pub lines: Vec<TextLine>,
    pub bbox: BBox,
    pub align: Align,
    pub space_before: f32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ListItem {
    /// ký hiệu gốc trên trang ("•", "1.", "a)"...), có thể rỗng
    pub marker: String,
    /// mức lồng, 0 = ngoài cùng
    pub level: u8,
    /// đánh số (1., a), i.…) hay gạch đầu dòng
    pub ordered: bool,
    pub lines: Vec<TextLine>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct List {
    pub ordered: bool,
    pub items: Vec<ListItem>,
    pub bbox: BBox,
    /// thụt lề trái của ký hiệu so với mép vùng chữ (point)
    pub indent: f32,
    pub space_before: f32,
}

/// Một ô bảng. Lưới `Table::rows` luôn đủ ô; ô bị ô khác gộp vào có `covered = true`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub lines: Vec<TextLine>,
    pub row_span: u16,
    pub col_span: u16,
    pub covered: bool,
    pub align: Align,
    /// màu nền ô (nếu có)
    pub fill: Option<[u8; 3]>,
    /// căn dọc chữ trong ô
    pub valign: VAlign,
    /// ảnh nằm trong ô (hình đồ cảnh báo, logo…), xếp theo vị trí trên trang
    pub images: Vec<ImageBlock>,
}

/// Căn dọc chữ trong ô bảng.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            lines: vec![],
            row_span: 1,
            col_span: 1,
            covered: false,
            align: Align::Left,
            fill: None,
            valign: VAlign::Center,
            images: vec![],
        }
    }
}

impl Cell {
    pub fn text(&self, sep: &str) -> String {
        join_lines(&self.lines, sep)
    }
    /// Mọi chữ trong ô đều đậm.
    pub fn bold(&self) -> bool {
        let mut any = false;
        for s in self.lines.iter().flat_map(|l| &l.spans) {
            if !s.text.trim().is_empty() {
                if !s.bold {
                    return false;
                }
                any = true;
            }
        }
        any
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Table {
    pub rows: Vec<Vec<Cell>>,
    /// bảng có đường kẻ (phát hiện theo nét vẽ vector) hay căn theo cột
    pub bordered: bool,
    pub bbox: BBox,
    /// độ rộng từng cột (point); rỗng = chia đều
    pub col_widths: Vec<f32>,
    /// số hàng tiêu đề ở đầu bảng
    pub header_rows: usize,
    /// chiều cao từng hàng trên trang (point); rỗng = theo chữ
    pub row_heights: Vec<f32>,
    pub space_before: f32,
}

impl Table {
    pub fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImageBlock {
    pub bbox: BBox,
    /// mô tả ngắn (có thể rỗng)
    pub alt: String,
    /// điểm ảnh (None: chỉ biết vị trí)
    pub data: Option<RgbaImage>,
    pub space_before: f32,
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
    /// Chữ thuần của khối (để so khớp, không dùng để ghi file).
    pub fn plain_text(&self) -> String {
        match self {
            Block::Paragraph(p) => p.text(),
            Block::Heading(h) => join_lines(&h.lines, " "),
            Block::List(l) => l
                .items
                .iter()
                .map(|i| join_lines(&i.lines, " "))
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Table(t) => t
                .rows
                .iter()
                .map(|r| r.iter().map(|c| c.text(" ")).collect::<Vec<_>>().join("\t"))
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Image(_) => String::new(),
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
    /// trang ảnh scan chưa có lớp chữ (và không OCR được)
    pub needs_ocr: bool,
    /// chữ của trang lấy từ OCR (8d)
    pub ocr: bool,
}

impl Page {
    /// Khung bao vùng nội dung (để ước lượng lề khi xuất DOCX).
    pub fn content_bbox(&self) -> Option<BBox> {
        union_all(
            self.blocks
                .iter()
                .map(|b| b.bbox())
                .collect::<Vec<_>>()
                .iter(),
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub pages: Vec<Page>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(s: &str) -> TextLine {
        TextLine::plain(s)
    }

    #[test]
    fn reflow_joins_lines_and_dehyphenates() {
        let sp = reflow(&[l("Đây là một infor-"), l("mation dòng hai "), l(" và  ba")]);
        assert_eq!(sp.len(), 1);
        assert_eq!(sp[0].text, "Đây là một information dòng hai và ba");
    }

    #[test]
    fn reflow_keeps_real_hyphen_before_capital_and_styles() {
        let bold = Span {
            bold: true,
            ..Span::plain("Tổng:")
        };
        let lines = vec![
            TextLine {
                spans: vec![bold, Span::plain(" 10")],
                ..Default::default()
            },
            l("Covid-"),
            l("19 Hà Nội"),
        ];
        let sp = reflow(&lines);
        assert_eq!(sp[0].text, "Tổng:");
        assert!(sp[0].bold);
        assert_eq!(sp[1].text, " 10 Covid-19 Hà Nội");
    }

    #[test]
    fn union_and_cell_bold() {
        assert_eq!(
            union_all(
                [
                    BBox::new(0.0, 0.0, 1.0, 1.0),
                    BBox::new(2.0, -1.0, 3.0, 0.5)
                ]
                .iter()
            ),
            Some(BBox::new(0.0, -1.0, 3.0, 1.0))
        );
        let c = Cell {
            lines: vec![TextLine {
                spans: vec![
                    Span {
                        bold: true,
                        ..Span::plain("A")
                    },
                    Span::plain(" "),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(c.bold());
        assert!(!Cell::default().bold());
    }
}
