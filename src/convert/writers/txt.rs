//! Bộ ghi văn bản thuần (UTF-8). Chỉ đọc IR.

use crate::convert::ir::{Block, Document, Page, join_lines};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TxtOptions {
    /// ngắt trang bằng ký tự form feed (`\u{c}`); tắt: một dòng trống
    pub page_breaks: bool,
    /// giữ xuống dòng như trên trang; tắt: mỗi đoạn một dòng
    pub keep_line_breaks: bool,
}

impl Default for TxtOptions {
    fn default() -> Self {
        TxtOptions {
            page_breaks: true,
            keep_line_breaks: true,
        }
    }
}

/// Chữ của một khối (rỗng với ảnh).
fn block_text(b: &Block, sep: &str) -> String {
    match b {
        Block::Paragraph(p) => join_lines(&p.lines, sep),
        Block::Heading(h) => join_lines(&h.lines, sep),
        Block::List(l) => l
            .items
            .iter()
            .map(|it| {
                let indent = "  ".repeat(it.level as usize);
                let marker = if it.marker.is_empty() {
                    "•"
                } else {
                    it.marker.as_str()
                };
                format!("{indent}{marker} {}", join_lines(&it.lines, " "))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Block::Table(t) => t
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| {
                        if c.covered {
                            String::new()
                        } else {
                            c.text(" ")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Block::Image(_) => String::new(),
    }
}

/// Chữ của một trang: các khối cách nhau một dòng trống.
pub fn page_text(page: &Page, opt: &TxtOptions) -> String {
    let sep = if opt.keep_line_breaks { "\n" } else { " " };
    page.blocks
        .iter()
        .map(|b| block_text(b, sep))
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Cả tài liệu. Kết thúc bằng một dấu xuống dòng nếu có chữ.
pub fn write(doc: &Document, opt: &TxtOptions) -> String {
    let page_sep = if opt.page_breaks { "\n\u{c}" } else { "\n\n" };
    let mut out = doc
        .pages
        .iter()
        .map(|p| page_text(p, opt))
        .collect::<Vec<_>>()
        .join(page_sep);
    if !out.trim().is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::ir::*;

    fn para(lines: &[&str]) -> Block {
        Block::Paragraph(Paragraph {
            lines: lines.iter().map(|s| TextLine::plain(*s)).collect(),
            ..Default::default()
        })
    }

    fn doc() -> Document {
        let table = Table {
            rows: vec![
                vec![
                    Cell {
                        lines: vec![TextLine::plain("Mã")],
                        ..Default::default()
                    },
                    Cell {
                        lines: vec![TextLine::plain("Số lượng")],
                        ..Default::default()
                    },
                ],
                vec![
                    Cell {
                        lines: vec![TextLine::plain("A1")],
                        ..Default::default()
                    },
                    Cell {
                        lines: vec![TextLine::plain("12")],
                        ..Default::default()
                    },
                ],
            ],
            ..Default::default()
        };
        let list = List {
            ordered: false,
            items: vec![
                ListItem {
                    marker: "-".into(),
                    level: 0,
                    ordered: false,
                    lines: vec![TextLine::plain("một")],
                },
                ListItem {
                    marker: String::new(),
                    level: 1,
                    ordered: false,
                    lines: vec![TextLine::plain("hai")],
                },
            ],
            ..Default::default()
        };
        Document {
            pages: vec![
                Page {
                    blocks: vec![
                        Block::Heading(Heading {
                            level: 1,
                            lines: vec![TextLine::plain("Hoá đơn")],
                            ..Default::default()
                        }),
                        para(&["Dòng một", "dòng hai"]),
                    ],
                    ..Default::default()
                },
                Page {
                    index: 1,
                    blocks: vec![
                        Block::List(list),
                        Block::Table(table),
                        Block::Image(ImageBlock::default()),
                    ],
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn keeps_line_breaks_and_page_breaks() {
        let s = write(&doc(), &TxtOptions::default());
        assert_eq!(
            s,
            "Hoá đơn\n\nDòng một\ndòng hai\n\u{c}- một\n  • hai\n\nMã\tSố lượng\nA1\t12\n"
        );
    }

    #[test]
    fn reflows_paragraphs_without_page_breaks() {
        let s = write(
            &doc(),
            &TxtOptions {
                page_breaks: false,
                keep_line_breaks: false,
            },
        );
        assert!(
            s.starts_with("Hoá đơn\n\nDòng một dòng hai\n\n- một"),
            "{s:?}"
        );
        assert!(!s.contains('\u{c}'));
    }

    #[test]
    fn empty_document_gives_empty_text() {
        assert_eq!(write(&Document::default(), &TxtOptions::default()), "");
    }
}
