//! Bộ ghi Markdown (CommonMark + bảng kiểu GFM). Chỉ đọc IR.
//!
//! Ảnh nhúng ghi ra thư mục kèm theo (`<tên>_images/`) và chèn bằng đường dẫn tương đối.

use super::ooxml::encode_embedded;
use crate::convert::ir::{Align, Block, Cell, Document, Page, Span, TextLine, reflow};

#[derive(Clone, Debug, PartialEq)]
pub struct MdOptions {
    /// đường kẻ ngang `---` giữa các trang
    pub page_breaks: bool,
    /// giữ xuống dòng trong đoạn (ngắt dòng cứng); tắt: nối dòng để trình xem tự dàn
    pub keep_line_breaks: bool,
    /// thư mục ảnh (tương đối so với file .md); None: không xuất ảnh
    pub image_dir: Option<String>,
}

impl Default for MdOptions {
    fn default() -> Self {
        MdOptions {
            page_breaks: true,
            keep_line_breaks: false,
            image_dir: None,
        }
    }
}

/// Thoát ký tự đặc biệt Markdown trong chữ thường.
fn esc_inline(s: &str, in_table: bool) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' => {
                o.push('\\');
                o.push(c);
            }
            '|' if in_table => o.push_str("\\|"),
            '\t' => o.push(' '),
            '\u{f000}'..='\u{f0ff}' => o.push('•'),
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o
}

/// Thoát ký hiệu đầu dòng có thể bị hiểu nhầm là tiêu đề / danh sách / trích dẫn.
fn esc_line_start(s: String) -> String {
    let t = s.trim_start();
    let lead = s.len() - t.len();
    if t.starts_with('#')
        || t.starts_with("- ")
        || t.starts_with("+ ")
        || t == "-"
        || t == "+"
        || t.starts_with('=')
    {
        return format!("{}\\{}", &s[..lead], t);
    }
    // "12. " hoặc "3) " ở đầu dòng
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits <= 9 {
        let rest = &t[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") || rest == "." || rest == ")" {
            return format!("{}{}\\{}", &s[..lead], &t[..digits], rest);
        }
    }
    s
}

/// Chữ của dãy đoạn chữ, có đậm/nghiêng. `plain`: bỏ định dạng (tiêu đề).
fn spans_md(spans: &[Span], plain: bool, in_table: bool) -> String {
    // gộp các đoạn liền nhau cùng đậm/nghiêng để không sinh "**a****b**"
    let mut runs: Vec<(bool, bool, String)> = vec![];
    for Span {
        text, bold, italic, ..
    } in spans
    {
        let (b, i) = if plain {
            (false, false)
        } else {
            (*bold, *italic)
        };
        match runs.last_mut() {
            Some((pb, pi, t)) if *pb == b && *pi == i => t.push_str(text),
            _ => runs.push((b, i, text.clone())),
        }
    }
    let mut out = String::new();
    for (b, i, t) in runs {
        let core = t.trim();
        let marker = match (b, i) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            _ => "",
        };
        if marker.is_empty() || core.is_empty() {
            out.push_str(&esc_inline(&t, in_table));
            continue;
        }
        let lead = &t[..t.len() - t.trim_start().len()];
        let trail = &t[t.trim_end().len()..];
        out.push_str(&esc_inline(lead, in_table));
        out.push_str(marker);
        out.push_str(&esc_inline(core, in_table));
        out.push_str(marker);
        out.push_str(&esc_inline(trail, in_table));
    }
    out.trim().to_string()
}

fn line_md(line: &TextLine, plain: bool, in_table: bool) -> String {
    spans_md(&line.spans, plain, in_table)
}

/// Chữ một khối nhiều dòng: dàn lại (bỏ gạch nối) hoặc giữ ngắt dòng cứng.
fn lines_md(lines: &[TextLine], plain: bool, keep_breaks: bool) -> String {
    if keep_breaks && lines.len() > 1 {
        return lines
            .iter()
            .map(|l| line_md(l, plain, false))
            .filter(|s| !s.is_empty())
            .map(esc_line_start)
            .collect::<Vec<_>>()
            .join("  \n");
    }
    esc_line_start(spans_md(&reflow(lines), plain, false))
}

fn cell_md(c: &Cell) -> String {
    if c.covered {
        return String::new();
    }
    spans_md(&reflow(&c.lines), false, true)
}

/// Số của ký hiệu đánh số "3." / "(3)" / "3)".
fn marker_number(m: &str) -> Option<usize> {
    let d: String = m.chars().filter(char::is_ascii_digit).collect();
    if d.is_empty() || m.chars().any(|c| c.is_alphabetic()) || m.matches('.').count() > 1 {
        return None;
    }
    d.parse().ok()
}

struct Ctx<'a> {
    opt: &'a MdOptions,
    images: Vec<(String, Vec<u8>)>,
}

impl Ctx<'_> {
    fn block(&mut self, b: &Block) -> String {
        match b {
            Block::Paragraph(p) => lines_md(&p.lines, false, self.opt.keep_line_breaks),
            Block::Heading(h) => {
                let text = lines_md(&h.lines, true, false);
                if text.is_empty() {
                    return text;
                }
                // trong tiêu đề "1. Mở đầu" không bị hiểu thành danh sách: bỏ ký tự thoát đầu dòng
                let t = text.trim_start_matches('\\');
                let d = t.chars().take_while(char::is_ascii_digit).count();
                let t = if d > 0 && (t[d..].starts_with("\\.") || t[d..].starts_with("\\)")) {
                    format!("{}{}", &t[..d], &t[d + 1..])
                } else {
                    t.to_string()
                };
                format!("{} {}", "#".repeat(h.level.clamp(1, 6) as usize), t)
            }
            Block::List(l) => {
                let mut n = [0usize; 9];
                l.items
                    .iter()
                    .map(|it| {
                        let lv = (it.level as usize).min(n.len() - 1);
                        let indent = "   ".repeat(lv);
                        let text = spans_md(&reflow(&it.lines), false, false);
                        let marker = if it.ordered {
                            match marker_number(&it.marker) {
                                Some(k) if n[lv] == 0 => {
                                    n[lv] = k;
                                    format!("{k}.")
                                }
                                _ if marker_number(&it.marker).is_some() || n[lv] > 0 => {
                                    n[lv] += 1;
                                    format!("{}.", n[lv])
                                }
                                // a) / iv. : Markdown không có kiểu số này, giữ ký hiệu gốc
                                _ => format!("- {}", esc_inline(&it.marker, false)),
                            }
                        } else {
                            "-".to_string()
                        };
                        n[lv + 1..].fill(0);
                        format!("{indent}{marker} {text}")
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Block::Table(t) => {
                let cols = t.columns();
                if cols == 0 {
                    return String::new();
                }
                let row_md = |row: &Vec<Cell>| {
                    let cells: Vec<String> = (0..cols)
                        .map(|i| row.get(i).map(cell_md).unwrap_or_default())
                        .collect();
                    format!("| {} |", cells.join(" | "))
                };
                // căn lề cột theo đa số ô thân bảng (số căn phải)
                let sep: String = (0..cols)
                    .map(|c| {
                        let al: Vec<Align> = t
                            .rows
                            .iter()
                            .skip(t.header_rows.max(1))
                            .filter_map(|r| r.get(c))
                            .filter(|x| !x.covered && !x.lines.is_empty())
                            .map(|x| x.align)
                            .collect();
                        let n = |a: Align| al.iter().filter(|x| **x == a).count();
                        if !al.is_empty() && n(Align::Right) * 2 > al.len() {
                            " ---: |"
                        } else if !al.is_empty() && n(Align::Center) * 2 > al.len() {
                            " :---: |"
                        } else {
                            " --- |"
                        }
                    })
                    .collect();
                let mut out = vec![row_md(&t.rows[0]), format!("|{sep}")];
                out.extend(t.rows[1..].iter().map(row_md));
                let mut s = out.join("\n");
                // ảnh trong ô: bảng Markdown không chứa được khối ảnh, ghi ngay sau bảng
                for im in t.rows.iter().flatten().flat_map(|c| &c.images) {
                    let m = self.block(&Block::Image(im.clone()));
                    if !m.is_empty() {
                        s.push_str("\n\n");
                        s.push_str(&m);
                    }
                }
                s
            }
            Block::Image(im) => {
                let alt = im.alt.replace(['[', ']'], "");
                match (&self.opt.image_dir, &im.data) {
                    (Some(dir), Some(img)) => match encode_embedded(img) {
                        Ok((bytes, ext)) => {
                            let name = format!(
                                "image{:03}.{}",
                                self.images.len() + 1,
                                if ext == "jpeg" { "jpg" } else { ext }
                            );
                            self.images.push((name.clone(), bytes));
                            let alt = if alt.trim().is_empty() {
                                "image".to_string()
                            } else {
                                alt
                            };
                            format!("![{alt}]({}/{name})", dir.replace(' ', "%20"))
                        }
                        Err(_) => String::new(),
                    },
                    _ => {
                        let alt = alt.replace("--", "—");
                        if alt.trim().is_empty() {
                            "<!-- image -->".to_string()
                        } else {
                            format!("<!-- image: {} -->", alt.trim())
                        }
                    }
                }
            }
        }
    }

    fn page(&mut self, page: &Page) -> String {
        if page.needs_ocr && page.blocks.is_empty() {
            return format!(
                "<!-- page {}: scanned image without a text layer (run OCR first) -->",
                page.index + 1
            );
        }
        page.blocks
            .iter()
            .map(|b| self.block(b))
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// Markdown của một trang (không xuất ảnh).
pub fn page_md(page: &Page, opt: &MdOptions) -> String {
    Ctx {
        opt,
        images: vec![],
    }
    .page(page)
}

/// Cả tài liệu và các ảnh cần ghi vào `image_dir` (tên file, byte).
pub fn write_with_images(doc: &Document, opt: &MdOptions) -> (String, Vec<(String, Vec<u8>)>) {
    let page_sep = if opt.page_breaks {
        "\n\n---\n\n"
    } else {
        "\n\n"
    };
    let mut ctx = Ctx {
        opt,
        images: vec![],
    };
    let mut out = doc
        .pages
        .iter()
        .map(|p| ctx.page(p))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(page_sep);
    if !out.is_empty() {
        out.push('\n');
    }
    (out, ctx.images)
}

/// Cả tài liệu, kết thúc bằng một dấu xuống dòng nếu có nội dung.
pub fn write(doc: &Document, opt: &MdOptions) -> String {
    write_with_images(doc, opt).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::ir::*;

    fn line(spans: Vec<Span>) -> TextLine {
        TextLine {
            spans,
            ..Default::default()
        }
    }

    #[test]
    fn heading_paragraph_and_emphasis() {
        let bold = Span {
            text: "Tổng cộng: ".into(),
            bold: true,
            ..Span::plain("")
        };
        let doc = Document {
            pages: vec![Page {
                blocks: vec![
                    Block::Heading(Heading {
                        level: 2,
                        lines: vec![line(vec![Span {
                            bold: true,
                            ..Span::plain("Hoá đơn")
                        }])],
                        ..Default::default()
                    }),
                    Block::Paragraph(Paragraph {
                        lines: vec![
                            line(vec![bold, Span::plain("1.000 đ")]),
                            TextLine::plain("đã gồm VAT"),
                        ],
                        ..Default::default()
                    }),
                ],
                ..Default::default()
            }],
        };
        assert_eq!(
            write(&doc, &MdOptions::default()),
            "## Hoá đơn\n\n**Tổng cộng:** 1.000 đ đã gồm VAT\n"
        );
    }

    #[test]
    fn escapes_markdown_syntax() {
        assert_eq!(
            line_md(&TextLine::plain("a*b_c [x] <y>"), false, false),
            "a\\*b\\_c \\[x\\] \\<y\\>"
        );
        assert_eq!(
            esc_line_start("# không phải tiêu đề".into()),
            "\\# không phải tiêu đề"
        );
        assert_eq!(esc_line_start("12. ngày".into()), "12\\. ngày");
        assert_eq!(esc_line_start("12.000 đ".into()), "12.000 đ");
        assert_eq!(esc_line_start("- gạch".into()), "\\- gạch");
    }

    #[test]
    fn table_and_lists() {
        let cell = |s: &str| Cell {
            lines: vec![TextLine::plain(s)],
            ..Default::default()
        };
        let t = Table {
            rows: vec![
                vec![cell("Tên"), cell("Giá")],
                vec![
                    cell("A|B"),
                    Cell {
                        covered: true,
                        ..cell("x")
                    },
                ],
                vec![cell("C")],
            ],
            ..Default::default()
        };
        let item = |m: &str, level: u8, ordered: bool, s: &str| ListItem {
            marker: m.into(),
            level,
            ordered,
            lines: vec![TextLine::plain(s)],
        };
        let l = List {
            ordered: true,
            items: vec![
                item("3.", 0, true, "ba"),
                item("•", 1, false, "con"),
                item("4.", 0, true, "bốn"),
                item("a)", 1, true, "chữ"),
            ],
            ..Default::default()
        };
        let page = Page {
            blocks: vec![Block::Table(t), Block::List(l)],
            ..Default::default()
        };
        assert_eq!(
            page_md(&page, &MdOptions::default()),
            "| Tên | Giá |\n| --- | --- |\n| A\\|B |  |\n| C |  |\n\n3. ba\n   - con\n4. bốn\n   - a) chữ"
        );
    }

    #[test]
    fn images_go_to_folder() {
        let im = ImageBlock {
            data: Some(image::RgbaImage::from_pixel(
                4,
                4,
                image::Rgba([0, 0, 0, 255]),
            )),
            ..Default::default()
        };
        let doc = Document {
            pages: vec![Page {
                blocks: vec![Block::Image(im)],
                ..Default::default()
            }],
        };
        let (s, imgs) = write_with_images(
            &doc,
            &MdOptions {
                image_dir: Some("bao cao_images".into()),
                ..Default::default()
            },
        );
        assert_eq!(s, "![image](bao%20cao_images/image001.png)\n");
        assert_eq!(imgs.len(), 1);
        assert_eq!(&imgs[0].1[1..4], b"PNG");
    }

    #[test]
    fn pages_are_separated_and_scans_are_marked() {
        let doc = Document {
            pages: vec![
                Page {
                    blocks: vec![Block::Paragraph(Paragraph {
                        lines: vec![TextLine::plain("Trang 1")],
                        ..Default::default()
                    })],
                    ..Default::default()
                },
                Page {
                    index: 1,
                    needs_ocr: true,
                    ..Default::default()
                },
            ],
        };
        let s = write(&doc, &MdOptions::default());
        assert_eq!(
            s,
            "Trang 1\n\n---\n\n<!-- page 2: scanned image without a text layer (run OCR first) -->\n"
        );
    }
}
