//! Bộ ghi Word (.docx): tự ghi WordprocessingML trong zip, không cần thư viện ngoài. Chỉ đọc IR.
//!
//! Giữ: tiêu đề (style Heading 1–6, hiện trong Navigation pane), đoạn văn (căn lề, thụt lề,
//! khoảng cách, giãn dòng), đậm / nghiêng / gạch chân / màu / cỡ chữ / font (ánh xạ sang font máy
//! qua `fontmatch.rs`), danh sách (bullet và đánh số thật của Word, giữ số bắt đầu), bảng (gộp ô,
//! độ rộng cột, viền, nền ô, hàng tiêu đề lặp lại), ảnh nhúng, khổ giấy / lề theo PDF, ngắt trang.

use super::ooxml::{encode_embedded, esc, hex, zip};
use crate::convert::ir::{
    Align, Block, Cell, Document, Heading, ImageBlock, List, Page, Paragraph, Span, Table,
    TextLine, reflow,
};
use anyhow::Result;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub struct DocxOptions {
    /// ngắt trang giữa các trang PDF
    pub page_breaks: bool,
    /// tiêu đề tài liệu (thuộc tính file)
    pub title: String,
}

impl Default for DocxOptions {
    fn default() -> Self {
        DocxOptions {
            page_breaks: true,
            title: String::new(),
        }
    }
}

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

fn tw(pt: f32) -> i64 {
    (pt * 20.0).round() as i64
}
fn emu(pt: f32) -> i64 {
    (pt * 12700.0).round() as i64
}

/// Thiết lập trang của một section.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PageSetup {
    w: f32,
    h: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

impl PageSetup {
    fn of(pages: &[&Page]) -> PageSetup {
        let (w, h) = pages
            .first()
            .map(|p| (p.width, p.height))
            .unwrap_or((595.0, 842.0));
        let (w, h) = (
            if w > 0.0 { w } else { 595.0 },
            if h > 0.0 { h } else { 842.0 },
        );
        let mut b: Option<crate::convert::ir::BBox> = None;
        for p in pages {
            if let Some(c) = p.content_bbox() {
                b = Some(b.map_or(c, |x| x.union(&c)));
            }
        }
        let m = |v: f32| v.clamp(28.0, 100.0);
        match b {
            Some(b) => PageSetup {
                w,
                h,
                left: m(b.x0),
                right: m(w - b.x1),
                top: m(b.y0),
                bottom: m(h - b.y1),
            },
            None => PageSetup {
                w,
                h,
                left: 72.0,
                right: 72.0,
                top: 72.0,
                bottom: 72.0,
            },
        }
    }
    fn text_width(&self) -> f32 {
        (self.w - self.left - self.right).max(72.0)
    }
    fn xml(&self) -> String {
        let orient = if self.w > self.h {
            r#" w:orient="landscape""#
        } else {
            ""
        };
        format!(
            r#"<w:sectPr><w:pgSz w:w="{}" w:h="{}"{orient}/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="425" w:footer="425" w:gutter="0"/></w:sectPr>"#,
            tw(self.w),
            tw(self.h),
            tw(self.top),
            tw(self.right),
            tw(self.bottom),
            tw(self.left)
        )
    }
}

/// Một định nghĩa đánh số (một danh sách).
struct NumDef {
    /// (numFmt, lvlText, start) cho từng mức 0..9
    levels: Vec<(String, String, u32)>,
    indent: f32,
}

struct Writer<'a> {
    family: &'a dyn Fn(&Span) -> String,
    body: String,
    nums: Vec<NumDef>,
    media: Vec<(String, Vec<u8>)>,
    doc_pr: u32,
    /// khổ trang hiện tại
    setup: PageSetup,
}

/// Phân tích ký hiệu đánh số: (numFmt, mẫu chữ với `%` cho số, số bắt đầu).
fn numbering_of(marker: &str) -> Option<(&'static str, String, u32)> {
    let t = marker.trim();
    let (open, inner) = match t.strip_prefix('(') {
        Some(r) => ("(", r),
        None => ("", t),
    };
    let (body, close) = match inner.char_indices().last() {
        Some((i, c)) if c == '.' || c == ')' => (&inner[..i], &inner[i..]),
        _ => return None,
    };
    let roman = |s: &str| -> Option<u32> {
        let mut total = 0i32;
        let mut prev = 0i32;
        for c in s.chars().rev() {
            let v = match c.to_ascii_lowercase() {
                'i' => 1,
                'v' => 5,
                'x' => 10,
                'l' => 50,
                'c' => 100,
                _ => return None,
            };
            if v < prev {
                total -= v
            } else {
                total += v
            }
            prev = v;
        }
        (total > 0).then_some(total as u32)
    };
    let (fmt, start) = if !body.is_empty() && body.chars().all(|c| c.is_ascii_digit()) {
        ("decimal", body.parse().ok()?)
    } else if body.len() == 1
        && body.chars().all(|c| c.is_ascii_lowercase())
        && !"ivx".contains(body)
    {
        ("lowerLetter", body.chars().next()? as u32 - 'a' as u32 + 1)
    } else if body.len() == 1
        && body.chars().all(|c| c.is_ascii_uppercase())
        && !"IVX".contains(body)
    {
        ("upperLetter", body.chars().next()? as u32 - 'A' as u32 + 1)
    } else if body.chars().all(|c| c.is_ascii_lowercase()) {
        ("lowerRoman", roman(body)?)
    } else if body.chars().all(|c| c.is_ascii_uppercase()) {
        ("upperRoman", roman(body)?)
    } else {
        return None;
    };
    Some((fmt, format!("{open}%{close}"), start))
}

fn bullet_char(marker: &str) -> String {
    match marker.chars().next() {
        Some(c) if ('\u{f000}'..='\u{f0ff}').contains(&c) => "•".into(),
        Some('*') | None => "•".into(),
        Some(c) => c.to_string(),
    }
}

/// Màu chữ đáng ghi (bỏ đen; chữ trắng ngoài ô có nền thì đổi về mặc định để không bị "mất").
fn color_attr(c: [u8; 3], dark_bg: bool) -> Option<String> {
    let sum: u32 = c.iter().map(|&v| v as u32).sum();
    if sum < 3 * 40 {
        return None;
    }
    if sum > 3 * 235 && !dark_bg {
        return None;
    }
    Some(hex(c))
}

impl Writer<'_> {
    fn run(&mut self, s: &Span, dark_bg: bool, out: &mut String) {
        if s.text.is_empty() {
            return;
        }
        let fam = esc(&(self.family)(s));
        out.push_str("<w:r><w:rPr>");
        let _ = write!(
            out,
            r#"<w:rFonts w:ascii="{fam}" w:hAnsi="{fam}" w:eastAsia="{fam}" w:cs="{fam}"/>"#
        );
        if s.bold {
            out.push_str("<w:b/><w:bCs/>");
        }
        if s.italic {
            out.push_str("<w:i/><w:iCs/>");
        }
        if s.underline {
            out.push_str(r#"<w:u w:val="single"/>"#);
        }
        if let Some(c) = color_attr(s.color, dark_bg) {
            let _ = write!(out, r#"<w:color w:val="{c}"/>"#);
        }
        let hp = (s.size * 2.0).round().clamp(2.0, 3276.0) as i64;
        let _ = write!(out, r#"<w:sz w:val="{hp}"/><w:szCs w:val="{hp}"/></w:rPr>"#);
        for (i, part) in s.text.split('\t').enumerate() {
            if i > 0 {
                out.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                let _ = write!(out, r#"<w:t xml:space="preserve">{}</w:t>"#, esc(part));
            }
        }
        out.push_str("</w:r>");
    }

    /// Các đoạn chữ của một khối: nhiều dòng thì dàn lại (giữ tab nếu chỉ một dòng).
    fn spans(lines: &[TextLine]) -> Vec<Span> {
        if lines.len() == 1 {
            let mut v = lines[0].spans.clone();
            if let Some(s) = v.first_mut() {
                s.text = s.text.trim_start().to_string();
            }
            if let Some(s) = v.last_mut() {
                s.text = s.text.trim_end().to_string();
            }
            v
        } else {
            reflow(lines)
        }
    }

    fn jc(a: Align) -> &'static str {
        match a {
            Align::Left => "",
            Align::Center => r#"<w:jc w:val="center"/>"#,
            Align::Right => r#"<w:jc w:val="right"/>"#,
            Align::Justify => r#"<w:jc w:val="both"/>"#,
        }
    }

    fn spacing(before: f32, pitch: f32) -> String {
        let b = if before > 2.0 {
            tw(before.min(24.0))
        } else {
            0
        };
        let line = if pitch > 0.5 {
            ((pitch / 1.17) * 240.0).round().clamp(240.0, 720.0) as i64
        } else {
            0
        };
        match (b, line) {
            (0, 0) => String::new(),
            (b, 0) => format!(r#"<w:spacing w:before="{b}"/>"#),
            (b, l) => format!(r#"<w:spacing w:before="{b}" w:line="{l}" w:lineRule="auto"/>"#),
        }
    }

    fn paragraph(&mut self, p: &Paragraph) {
        let mut out = String::from("<w:p><w:pPr>");
        // điểm dừng tab (dòng đơn "nhãn … giá trị")
        if p.lines.len() == 1 && !p.lines[0].tabs.is_empty() {
            out.push_str("<w:tabs>");
            let max = self.setup.text_width();
            for x in &p.lines[0].tabs {
                let pos = (p.indent + (x - p.bbox.x0)).clamp(1.0, max);
                let _ = write!(out, r#"<w:tab w:val="left" w:pos="{}"/>"#, tw(pos));
            }
            out.push_str("</w:tabs>");
        }
        out.push_str(&Self::spacing(p.space_before, p.line_pitch));
        if p.indent > 0.0 || p.first_indent != 0.0 {
            let fi = if p.first_indent.abs() < 1.0 {
                String::new()
            } else if p.first_indent > 0.0 {
                format!(r#" w:firstLine="{}""#, tw(p.first_indent))
            } else {
                format!(r#" w:hanging="{}""#, tw(-p.first_indent))
            };
            let _ = write!(
                out,
                r#"<w:ind w:left="{}"{fi}/>"#,
                tw(p.indent.min(self.setup.text_width() * 0.6))
            );
        }
        out.push_str(Self::jc(p.align));
        out.push_str("</w:pPr>");
        for s in Self::spans(&p.lines) {
            self.run(&s, false, &mut out);
        }
        out.push_str("</w:p>");
        self.body.push_str(&out);
    }

    fn heading(&mut self, h: &Heading) {
        let mut out = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading{}"/>{}{}</w:pPr>"#,
            h.level.clamp(1, 6),
            Self::spacing(h.space_before.max(6.0), 0.0),
            Self::jc(h.align)
        );
        for s in reflow(&h.lines) {
            self.run(&s, false, &mut out);
        }
        out.push_str("</w:p>");
        self.body.push_str(&out);
    }

    fn list(&mut self, l: &List) {
        // đánh số thật của Word khi mọi ký hiệu đánh số đều hiểu được; ngược lại giữ ký hiệu gốc
        let parsed: Vec<Option<(&'static str, String, u32)>> = l
            .items
            .iter()
            .map(|i| {
                if i.ordered {
                    numbering_of(&i.marker)
                } else {
                    Some(("bullet", bullet_char(&i.marker), 1))
                }
            })
            .collect();
        let native = parsed.iter().all(Option::is_some);
        let num_id = if native {
            let mut levels: Vec<(String, String, u32)> = (0..9)
                .map(|k| ("bullet".to_string(), ["•", "◦", "▪"][k % 3].to_string(), 1))
                .collect();
            let mut set = [false; 9];
            for (it, p) in l.items.iter().zip(&parsed) {
                let lv = (it.level as usize).min(8);
                if let Some((fmt, text, start)) = p
                    && !set[lv]
                {
                    let text = if *fmt == "bullet" {
                        text.clone()
                    } else {
                        text.replace('%', &format!("%{}", lv + 1))
                    };
                    levels[lv] = (fmt.to_string(), text, *start);
                    set[lv] = true;
                }
            }
            self.nums.push(NumDef {
                levels,
                indent: l.indent,
            });
            Some(self.nums.len())
        } else {
            None
        };
        for (k, it) in l.items.iter().enumerate() {
            let lv = it.level.min(8);
            let mut out = String::from("<w:p><w:pPr>");
            let sb = if k == 0 { l.space_before } else { 0.0 };
            match num_id {
                Some(n) => {
                    let _ = write!(
                        out,
                        r#"<w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="{lv}"/><w:numId w:val="{n}"/></w:numPr>{}"#,
                        Self::spacing(sb, 0.0)
                    );
                }
                None => {
                    let left = l.indent + 22.0 + lv as f32 * 18.0;
                    let _ = write!(
                        out,
                        r#"{}<w:ind w:left="{}" w:hanging="{}"/>"#,
                        Self::spacing(sb, 0.0),
                        tw(left),
                        tw(22.0)
                    );
                }
            }
            out.push_str("</w:pPr>");
            let spans = Self::spans(&it.lines);
            if num_id.is_none() {
                let mut m = spans.first().cloned().unwrap_or_default();
                m.text = format!("{}\t", it.marker);
                m.underline = false;
                self.run(&m, false, &mut out);
            }
            for s in spans {
                self.run(&s, false, &mut out);
            }
            out.push_str("</w:p>");
            self.body.push_str(&out);
        }
    }

    fn image(&mut self, im: &ImageBlock) {
        let Some(img) = &im.data else { return };
        let Ok((bytes, ext)) = encode_embedded(img) else {
            return;
        };
        self.doc_pr += 1;
        let id = self.doc_pr;
        let name = format!("image{id}.{ext}");
        self.media.push((name.clone(), bytes));
        let max_w = self.setup.text_width();
        let max_h = (self.setup.h - self.setup.top - self.setup.bottom).max(72.0);
        let (mut w, mut h) = (im.bbox.w().max(4.0), im.bbox.h().max(4.0));
        let k = (max_w / w).min(max_h / h).min(1.0);
        w *= k;
        h *= k;
        let centered =
            (im.bbox.cx() - self.setup.w / 2.0).abs() < self.setup.w * 0.06 && w < max_w * 0.9;
        let indent = if centered {
            0.0
        } else {
            (im.bbox.x0 - self.setup.left).clamp(0.0, (max_w - w).max(0.0))
        };
        let (cx, cy) = (emu(w), emu(h));
        let _ = write!(
            self.body,
            r#"<w:p><w:pPr>{}{}{}</w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="Picture {id}" descr="{}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdImg{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            Self::spacing(im.space_before, 0.0),
            if indent > 1.0 {
                format!(r#"<w:ind w:left="{}"/>"#, tw(indent))
            } else {
                String::new()
            },
            if centered {
                r#"<w:jc w:val="center"/>"#
            } else {
                ""
            },
            esc(&im.alt)
        );
    }

    /// Chữ trong ô: tách thành nhiều đoạn ở chỗ dòng kết thúc sớm (không phải chữ tràn dòng).
    fn cell_paragraphs(c: &Cell, width: f32) -> Vec<Vec<TextLine>> {
        let mut groups: Vec<Vec<TextLine>> = vec![];
        for (i, l) in c.lines.iter().enumerate() {
            let wrapped = i > 0 && {
                let prev = &c.lines[i - 1];
                prev.bbox.w() > width * 0.7 && !prev.text().trim_end().ends_with([':', '.', ';'])
            };
            match groups.last_mut() {
                Some(g) if wrapped => g.push(l.clone()),
                _ => groups.push(vec![l.clone()]),
            }
        }
        groups
    }

    #[allow(clippy::needless_range_loop)] // lưới ô gộp: chỉ số hàng/cột dùng cho nhiều mảng
    fn table(&mut self, t: &Table) {
        let ncol = t.columns();
        if ncol == 0 || t.rows.is_empty() {
            return;
        }
        let max_w = self.setup.text_width();
        let mut widths: Vec<f32> = if t.col_widths.len() == ncol {
            t.col_widths.clone()
        } else {
            vec![t.bbox.w().max(max_w * 0.5) / ncol as f32; ncol]
        };
        let total: f32 = widths.iter().sum();
        if total > max_w {
            let k = max_w / total;
            widths.iter_mut().for_each(|w| *w *= k);
        }
        let total: f32 = widths.iter().sum();
        let indent = (t.bbox.x0 - self.setup.left).clamp(0.0, (max_w - total).max(0.0));
        let border = if t.bordered {
            r#"w:val="single" w:sz="4" w:space="0" w:color="000000""#
        } else {
            r#"w:val="nil""#
        };
        let mut out = String::new();
        if t.space_before > 2.0 {
            let _ = write!(
                out,
                r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{}" w:lineRule="exact"/></w:pPr></w:p>"#,
                tw(t.space_before.min(18.0)).max(20)
            );
        }
        let _ = write!(
            out,
            r#"<w:tbl><w:tblPr><w:tblW w:w="{}" w:type="dxa"/><w:tblInd w:w="{}" w:type="dxa"/><w:tblBorders><w:top {border}/><w:left {border}/><w:bottom {border}/><w:right {border}/><w:insideH {border}/><w:insideV {border}/></w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="57" w:type="dxa"/><w:right w:w="57" w:type="dxa"/></w:tblCellMar><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="1" w:noVBand="1"/></w:tblPr><w:tblGrid>"#,
            tw(total),
            tw(indent)
        );
        for w in &widths {
            let _ = write!(out, r#"<w:gridCol w:w="{}"/>"#, tw(*w));
        }
        out.push_str("</w:tblGrid>");
        // ô gốc phủ (r, c)
        let mut owner: Vec<Vec<Option<(usize, usize)>>> = vec![vec![None; ncol]; t.rows.len()];
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if cell.covered {
                    continue;
                }
                for rr in r..(r + cell.row_span.max(1) as usize).min(t.rows.len()) {
                    for cc in c..(c + cell.col_span.max(1) as usize).min(ncol) {
                        owner[rr][cc] = Some((r, c));
                    }
                }
            }
        }
        let empty = Cell::default();
        for r in 0..t.rows.len() {
            out.push_str("<w:tr>");
            let height = t.row_heights.get(r).copied().filter(|h| *h > 6.0);
            if r < t.header_rows || height.is_some() {
                out.push_str("<w:trPr>");
                if let Some(h) = height {
                    // chiều cao tối thiểu như trên trang; chữ dài hơn thì hàng tự giãn
                    let _ = write!(out, r#"<w:trHeight w:val="{}" w:hRule="atLeast"/>"#, tw(h));
                }
                if r < t.header_rows {
                    out.push_str("<w:tblHeader/>");
                }
                out.push_str("</w:trPr>");
            }
            let mut c = 0;
            while c < ncol {
                let (orow, ocol) = owner[r][c].unwrap_or((r, c));
                let origin = t
                    .rows
                    .get(orow)
                    .and_then(|x| x.get(ocol))
                    .filter(|x| !x.covered)
                    .unwrap_or(&empty);
                let span = if owner[r][c].is_some() {
                    origin.col_span.max(1) as usize
                } else {
                    1
                }
                .min(ncol - c);
                let w: f32 = widths[c..c + span].iter().sum();
                let _ = write!(
                    out,
                    r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/>"#,
                    tw(w)
                );
                if span > 1 {
                    let _ = write!(out, r#"<w:gridSpan w:val="{span}"/>"#);
                }
                let first_row = orow == r;
                if origin.row_span > 1 && owner[r][c].is_some() {
                    out.push_str(if first_row {
                        r#"<w:vMerge w:val="restart"/>"#
                    } else {
                        "<w:vMerge/>"
                    });
                }
                let dark = origin
                    .fill
                    .is_some_and(|f| f.iter().map(|&v| v as u32).sum::<u32>() < 3 * 110);
                if let Some(f) = origin.fill {
                    let _ = write!(
                        out,
                        r#"<w:shd w:val="clear" w:color="auto" w:fill="{}"/>"#,
                        hex(f)
                    );
                }
                out.push_str(r#"<w:vAlign w:val="center"/></w:tcPr>"#);
                let jc = Self::jc(origin.align);
                let mut wrote = false;
                if first_row && ocol == c {
                    for g in Self::cell_paragraphs(origin, w) {
                        let _ = write!(
                            out,
                            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0"/>{jc}</w:pPr>"#
                        );
                        for s in reflow(&g) {
                            self.run(&s, dark, &mut out);
                        }
                        out.push_str("</w:p>");
                        wrote = true;
                    }
                }
                if !wrote {
                    out.push_str("<w:p/>");
                }
                out.push_str("</w:tc>");
                c += span;
            }
            out.push_str("</w:tr>");
        }
        out.push_str("</w:tbl>");
        // Word cần một đoạn sau bảng (để hai bảng liền nhau không dính vào nhau)
        out.push_str(r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="120" w:lineRule="exact"/></w:pPr></w:p>"#);
        self.body.push_str(&out);
    }

    fn page_break(&mut self) {
        self.body
            .push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
    }
}

fn numbering_xml(nums: &[NumDef]) -> String {
    let mut s = format!("{XML_HEAD}<w:numbering {W_NS}>");
    for (i, n) in nums.iter().enumerate() {
        let _ = write!(
            s,
            r#"<w:abstractNum w:abstractNumId="{i}"><w:multiLevelType w:val="hybridMultilevel"/>"#
        );
        for (lv, (fmt, text, start)) in n.levels.iter().enumerate() {
            let left = tw(n.indent + 22.0 + lv as f32 * 18.0);
            let _ = write!(
                s,
                r#"<w:lvl w:ilvl="{lv}"><w:start w:val="{start}"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{left}" w:hanging="{}"/></w:pPr></w:lvl>"#,
                esc(text),
                tw(22.0)
            );
        }
        s.push_str("</w:abstractNum>");
    }
    for i in 0..nums.len() {
        let _ = write!(
            s,
            r#"<w:num w:numId="{}"><w:abstractNumId w:val="{i}"/></w:num>"#,
            i + 1
        );
    }
    s.push_str("</w:numbering>");
    s
}

fn styles_xml(body_font: &str, body_size: f32, lang: &str) -> String {
    let f = esc(body_font);
    let hp = (body_size * 2.0).round().clamp(12.0, 72.0) as i64;
    let mut s = format!(
        r#"{XML_HEAD}<w:styles {W_NS}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{f}" w:hAnsi="{f}" w:eastAsia="{f}" w:cs="{f}"/><w:sz w:val="{hp}"/><w:szCs w:val="{hp}"/><w:lang w:val="{lang}" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="0" w:line="252" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:semiHidden/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="numbering" w:default="1" w:styleId="NoList"><w:name w:val="No List"/><w:semiHidden/></w:style><w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:uiPriority w:val="34"/><w:qFormat/><w:pPr><w:ind w:left="720"/><w:contextualSpacing/></w:pPr></w:style>"#
    );
    for lv in 1..=6 {
        let sz = [32, 28, 26, 24, 22, 22][lv - 1];
        let _ = write!(
            s,
            r#"<w:style w:type="paragraph" w:styleId="Heading{lv}"><w:name w:val="heading {lv}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="60"/><w:outlineLvl w:val="{}"/></w:pPr><w:rPr><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr></w:style>"#,
            lv - 1
        );
    }
    s.push_str("</w:styles>");
    s
}

/// Font và cỡ chữ chủ đạo của tài liệu.
fn body_style(doc: &Document) -> Option<Span> {
    let mut count: Vec<(Span, usize)> = vec![];
    for b in doc.pages.iter().flat_map(|p| &p.blocks) {
        if let Block::Paragraph(p) = b {
            for s in p.lines.iter().flat_map(|l| &l.spans) {
                let n = s.text.chars().filter(|c| !c.is_whitespace()).count();
                match count
                    .iter_mut()
                    .find(|(k, _)| k.font == s.font && (k.size - s.size).abs() < 0.3)
                {
                    Some(e) => e.1 += n,
                    None => count.push((
                        Span {
                            text: String::new(),
                            ..s.clone()
                        },
                        n,
                    )),
                }
            }
        }
    }
    count.into_iter().max_by_key(|e| e.1).map(|e| Span {
        bold: false,
        italic: false,
        ..e.0
    })
}

/// Ghi tài liệu thành byte của file .docx. `family`: tên font máy cho một đoạn chữ.
pub fn write(
    doc: &Document,
    opt: &DocxOptions,
    family: &dyn Fn(&Span) -> String,
) -> Result<Vec<u8>> {
    let body_span = body_style(doc).unwrap_or_default();
    let body_font = family(&body_span);
    let vietnamese = doc.pages.iter().flat_map(|p| &p.blocks).any(|b| {
        b.plain_text().chars().any(|c| {
            "ăâđêôơưĂÂĐÊÔƠƯạảãáàặẳẵắằậẩẫấầẹẻẽéèệểễếềịỉĩíìọỏõóòộổỗốồợởỡớờụủũúùựửữứừỵỷỹýỳ".contains(c)
        })
    });
    let lang = if vietnamese { "vi-VN" } else { "en-US" };
    // các section: nhóm trang liền nhau cùng khổ
    let mut sections: Vec<Vec<&Page>> = vec![];
    for p in &doc.pages {
        match sections.last_mut() {
            Some(s)
                if s.last().is_some_and(|q| {
                    (q.width - p.width).abs() < 2.0 && (q.height - p.height).abs() < 2.0
                }) =>
            {
                s.push(p)
            }
            _ => sections.push(vec![p]),
        }
    }
    let first_setup = PageSetup::of(sections.first().map(|s| s.as_slice()).unwrap_or(&[]));
    let mut w = Writer {
        family,
        body: String::new(),
        nums: vec![],
        media: vec![],
        doc_pr: 0,
        setup: first_setup,
    };
    let nsec = sections.len();
    let mut last_setup = first_setup;
    for (si, sec) in sections.iter().enumerate() {
        let setup = PageSetup::of(sec);
        w.setup = setup;
        last_setup = setup;
        for (pi, p) in sec.iter().enumerate() {
            if pi > 0 && opt.page_breaks {
                w.page_break();
            }
            for b in &p.blocks {
                match b {
                    Block::Paragraph(x) => w.paragraph(x),
                    Block::Heading(x) => w.heading(x),
                    Block::List(x) => w.list(x),
                    Block::Table(x) => w.table(x),
                    Block::Image(x) => w.image(x),
                }
            }
        }
        if si + 1 < nsec {
            // kết thúc section (khổ trang đổi ở trang sau)
            let _ = write!(w.body, "<w:p><w:pPr>{}</w:pPr></w:p>", setup.xml());
        }
    }
    if w.body.is_empty() {
        w.body.push_str("<w:p/>");
    }
    let document = format!(
        "{XML_HEAD}<w:document {NS}><w:body>{}{}</w:body></w:document>",
        w.body,
        last_setup.xml()
    );
    let mut rels = format!(
        r#"{XML_HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rIdNumbering" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/><Relationship Id="rIdSettings" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>"#
    );
    for (name, _) in &w.media {
        let id = name
            .trim_start_matches("image")
            .split('.')
            .next()
            .unwrap_or("0");
        let _ = write!(
            rels,
            r#"<Relationship Id="rIdImg{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/{name}"/>"#
        );
    }
    rels.push_str("</Relationships>");
    let content_types = format!(
        r#"{XML_HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpeg" ContentType="image/jpeg"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#
    );
    let root_rels = format!(
        r#"{XML_HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>"#
    );
    let settings = format!(
        r#"{XML_HEAD}<w:settings {W_NS}><w:defaultTabStop w:val="720"/><w:characterSpacingControl w:val="doNotCompress"/><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
    );
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let core = format!(
        r#"{XML_HEAD}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title><dc:creator>PdfEdit</dc:creator><dcterms:created xsi:type="dcterms:W3CDTF">{now}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{now}</dcterms:modified></cp:coreProperties>"#,
        esc(&opt.title)
    );
    let app = format!(
        r#"{XML_HEAD}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>PdfEdit</Application><Pages>{}</Pages></Properties>"#,
        doc.pages.len()
    );
    let mut parts: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), content_types.into_bytes()),
        ("_rels/.rels".into(), root_rels.into_bytes()),
        ("docProps/core.xml".into(), core.into_bytes()),
        ("docProps/app.xml".into(), app.into_bytes()),
        ("word/document.xml".into(), document.into_bytes()),
        (
            "word/styles.xml".into(),
            styles_xml(&body_font, body_span.size, lang).into_bytes(),
        ),
        (
            "word/numbering.xml".into(),
            numbering_xml(&w.nums).into_bytes(),
        ),
        ("word/settings.xml".into(), settings.into_bytes()),
        ("word/_rels/document.xml.rels".into(), rels.into_bytes()),
    ];
    for (name, data) in w.media {
        parts.push((format!("word/media/{name}"), data));
    }
    zip(&parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::ir::*;

    fn read(bytes: &[u8], name: &str) -> String {
        let mut z = ::zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        let mut s = String::new();
        std::io::Read::read_to_string(&mut z.by_name(name).expect(name), &mut s).expect("đọc");
        s
    }

    fn fam(_: &Span) -> String {
        "Arial".into()
    }

    fn sample() -> Document {
        let bold = Span {
            bold: true,
            size: 14.0,
            ..Span::plain("Hoá đơn & <VAT>")
        };
        let cell = |s: &str| Cell {
            lines: vec![TextLine::plain(s)],
            ..Default::default()
        };
        let table = Table {
            rows: vec![
                vec![
                    Cell {
                        col_span: 2,
                        ..cell("Gộp")
                    },
                    Cell {
                        covered: true,
                        ..Default::default()
                    },
                ],
                vec![
                    Cell {
                        row_span: 2,
                        ..cell("A")
                    },
                    cell("1"),
                ],
                vec![
                    Cell {
                        covered: true,
                        ..Default::default()
                    },
                    cell("2"),
                ],
            ],
            bordered: true,
            col_widths: vec![100.0, 50.0],
            header_rows: 1,
            ..Default::default()
        };
        let list = List {
            ordered: true,
            items: vec![
                ListItem {
                    marker: "3.".into(),
                    ordered: true,
                    lines: vec![TextLine::plain("Ba")],
                    ..Default::default()
                },
                ListItem {
                    marker: "•".into(),
                    level: 1,
                    lines: vec![TextLine::plain("con")],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let odd = List {
            ordered: true,
            items: vec![ListItem {
                marker: "1.2.".into(),
                ordered: true,
                lines: vec![TextLine::plain("Mục")],
                ..Default::default()
            }],
            ..Default::default()
        };
        Document {
            pages: vec![
                Page {
                    width: 595.0,
                    height: 842.0,
                    blocks: vec![
                        Block::Heading(Heading {
                            level: 1,
                            lines: vec![TextLine {
                                spans: vec![bold],
                                ..Default::default()
                            }],
                            ..Default::default()
                        }),
                        Block::Paragraph(Paragraph {
                            lines: vec![TextLine::plain("Dòng một"), TextLine::plain("dòng hai")],
                            align: Align::Justify,
                            indent: 20.0,
                            ..Default::default()
                        }),
                        Block::List(list),
                        Block::List(odd),
                        Block::Table(table),
                        Block::Image(ImageBlock {
                            bbox: BBox::new(100.0, 100.0, 200.0, 150.0),
                            data: Some(image::RgbaImage::from_pixel(
                                10,
                                5,
                                image::Rgba([255, 0, 0, 255]),
                            )),
                            ..Default::default()
                        }),
                    ],
                    ..Default::default()
                },
                Page {
                    width: 842.0,
                    height: 595.0,
                    blocks: vec![Block::Paragraph(Paragraph {
                        lines: vec![TextLine::plain("Ngang")],
                        ..Default::default()
                    })],
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn docx_has_valid_parts_and_structure() {
        let bytes = write(&sample(), &DocxOptions::default(), &fam).expect("docx");
        let d = read(&bytes, "word/document.xml");
        assert!(d.contains(r#"<w:pStyle w:val="Heading1"/>"#));
        assert!(d.contains("Hoá đơn &amp; &lt;VAT&gt;"));
        assert!(d.contains("Dòng một dòng hai"), "dàn lại dòng");
        assert!(d.contains(r#"<w:jc w:val="both"/>"#));
        assert!(d.contains(r#"<w:ind w:left="400"/>"#));
        assert!(d.contains(r#"<w:numId w:val="1"/>"#));
        assert!(
            d.contains("1.2.\t") || d.contains("1.2.</w:t><w:tab/>"),
            "ký hiệu lạ giữ nguyên: {d}"
        );
        assert!(d.contains(r#"<w:gridSpan w:val="2"/>"#));
        assert!(d.contains(r#"<w:vMerge w:val="restart"/>"#) && d.contains("<w:vMerge/>"));
        assert!(d.contains("<w:tblHeader/>"));
        assert!(d.contains(r#"r:embed="rIdImg1""#));
        assert!(
            d.contains(r#"w:orient="landscape""#),
            "section ngang cho trang 2"
        );
        let n = read(&bytes, "word/numbering.xml");
        assert!(
            n.contains(
                r#"<w:start w:val="3"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/>"#
            ),
            "{n}"
        );
        assert!(n.contains(r#"<w:numFmt w:val="bullet"/><w:lvlText w:val="•"/>"#));
        let rels = read(&bytes, "word/_rels/document.xml.rels");
        assert!(rels.contains(r#"Target="media/image1.png""#));
        assert!(read(&bytes, "word/styles.xml").contains("vi-VN"));
        assert!(read(&bytes, "[Content_Types].xml").contains("wordprocessingml.document.main+xml"));
    }

    #[test]
    fn every_xml_part_is_well_formed() {
        let bytes = write(&sample(), &DocxOptions::default(), &fam).expect("docx");
        for name in [
            "word/document.xml",
            "word/styles.xml",
            "word/numbering.xml",
            "word/settings.xml",
            "word/_rels/document.xml.rels",
            "[Content_Types].xml",
            "_rels/.rels",
            "docProps/core.xml",
            "docProps/app.xml",
        ] {
            let s = read(&bytes, name);
            assert!(
                super::super::xmlcheck::well_formed(&s),
                "{name} không hợp lệ"
            );
        }
    }

    #[test]
    fn numbering_markers() {
        assert_eq!(numbering_of("3."), Some(("decimal", "%.".into(), 3)));
        assert_eq!(numbering_of("b)"), Some(("lowerLetter", "%)".into(), 2)));
        assert_eq!(numbering_of("(4)"), Some(("decimal", "(%)".into(), 4)));
        assert_eq!(numbering_of("iv."), Some(("lowerRoman", "%.".into(), 4)));
        assert_eq!(numbering_of("IX."), Some(("upperRoman", "%.".into(), 9)));
        assert_eq!(numbering_of("1.2."), None);
    }

    #[test]
    fn empty_document_is_still_valid() {
        let bytes = write(&Document::default(), &DocxOptions::default(), &fam).expect("docx");
        assert!(read(&bytes, "word/document.xml").contains("<w:body><w:p/>"));
    }
}
