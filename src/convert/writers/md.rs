//! Bộ ghi Markdown (CommonMark + bảng kiểu GFM). Chỉ đọc IR.

use crate::convert::ir::{Block, Document, Page, Span, TextLine};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MdOptions {
    /// đường kẻ ngang `---` giữa các trang
    pub page_breaks: bool,
    /// giữ xuống dòng trong đoạn (ngắt dòng cứng); tắt: nối dòng để trình xem tự dàn
    pub keep_line_breaks: bool,
}

impl Default for MdOptions {
    fn default() -> Self {
        MdOptions {
            page_breaks: true,
            keep_line_breaks: false,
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

/// Chữ một dòng, có đậm/nghiêng. `plain`: bỏ định dạng (tiêu đề).
fn line_md(line: &TextLine, plain: bool, in_table: bool) -> String {
    // gộp các đoạn liền nhau cùng đậm/nghiêng để không sinh "**a****b**"
    let mut runs: Vec<(bool, bool, String)> = vec![];
    for Span {
        text, bold, italic, ..
    } in &line.spans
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

fn lines_md(lines: &[TextLine], plain: bool, sep: &str) -> String {
    lines
        .iter()
        .map(|l| line_md(l, plain, false))
        .filter(|s| !s.is_empty())
        .map(esc_line_start)
        .collect::<Vec<_>>()
        .join(sep)
}

fn block_md(b: &Block, opt: &MdOptions) -> String {
    let sep = if opt.keep_line_breaks { "  \n" } else { " " };
    match b {
        Block::Paragraph(p) => lines_md(&p.lines, false, sep),
        Block::Heading(h) => {
            let text = lines_md(&h.lines, true, " ");
            if text.is_empty() {
                return text;
            }
            format!("{} {text}", "#".repeat(h.level.clamp(1, 6) as usize))
        }
        Block::List(l) => {
            let mut n = [0usize; 8];
            l.items
                .iter()
                .map(|it| {
                    let lv = (it.level as usize).min(n.len() - 1);
                    n[lv] += 1;
                    n[lv + 1..].fill(0);
                    let indent = "   ".repeat(lv);
                    let marker = if l.ordered {
                        format!("{}.", n[lv])
                    } else {
                        "-".to_string()
                    };
                    let text = it
                        .lines
                        .iter()
                        .map(|ln| line_md(ln, false, false))
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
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
            let row_md = |row: &Vec<crate::convert::ir::Cell>| {
                let cells: Vec<String> = (0..cols)
                    .map(|i| match row.get(i) {
                        Some(c) if !c.covered => c
                            .lines
                            .iter()
                            .map(|l| line_md(l, false, true))
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join("<br>"),
                        _ => String::new(),
                    })
                    .collect();
                format!("| {} |", cells.join(" | "))
            };
            let mut out = vec![row_md(&t.rows[0]), format!("|{}", " --- |".repeat(cols))];
            out.extend(t.rows[1..].iter().map(row_md));
            out.join("\n")
        }
        Block::Image(im) => {
            let alt = im.alt.replace("--", "—");
            if alt.trim().is_empty() {
                "<!-- image -->".to_string()
            } else {
                format!("<!-- image: {} -->", alt.trim())
            }
        }
    }
}

/// Markdown của một trang.
pub fn page_md(page: &Page, opt: &MdOptions) -> String {
    if page.needs_ocr && page.blocks.is_empty() {
        return format!(
            "<!-- page {}: scanned image without a text layer (run OCR first) -->",
            page.index + 1
        );
    }
    page.blocks
        .iter()
        .map(|b| block_md(b, opt))
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Cả tài liệu, kết thúc bằng một dấu xuống dòng nếu có nội dung.
pub fn write(doc: &Document, opt: &MdOptions) -> String {
    let page_sep = if opt.page_breaks {
        "\n\n---\n\n"
    } else {
        "\n\n"
    };
    let mut out = doc
        .pages
        .iter()
        .map(|p| page_md(p, opt))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(page_sep);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::ir::*;

    fn line(spans: Vec<Span>) -> TextLine {
        TextLine {
            spans,
            bbox: BBox::default(),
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
        let l = List {
            ordered: true,
            items: vec![
                ListItem {
                    lines: vec![TextLine::plain("một")],
                    ..Default::default()
                },
                ListItem {
                    level: 1,
                    lines: vec![TextLine::plain("con")],
                    ..Default::default()
                },
                ListItem {
                    lines: vec![TextLine::plain("hai")],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let page = Page {
            blocks: vec![Block::Table(t), Block::List(l)],
            ..Default::default()
        };
        assert_eq!(
            page_md(&page, &MdOptions::default()),
            "| Tên | Giá |\n| --- | --- |\n| A\\|B |  |\n| C |  |\n\n1. một\n   1. con\n2. hai"
        );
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
