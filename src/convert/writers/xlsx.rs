//! Bộ ghi Excel (XLSX): SpreadsheetML tự ghi trong zip (không thêm thư viện).
//!
//! - Mặc định mỗi trang PDF một sheet ("Trang 1", …) theo thứ tự đọc: chữ ở cột A, bảng thành lưới
//!   ô (gộp ô, viền, tô nền, đậm, căn lề, độ rộng cột theo PDF).
//! - Tuỳ chọn gộp một sheet: bảng nối tiếp sang trang sau (cùng số cột, lặp hàng tiêu đề) được nối
//!   liền, bỏ hàng tiêu đề lặp.
//! - Số / phần trăm / tiền / ngày được nhận ra thì ghi thành giá trị số kèm định dạng (giữ số chữ
//!   số thập phân, dấu phân cách nghìn). Kiểu dấu (VN `1.234,5` hay EN `1,234.5`) đoán theo cả tài
//!   liệu. Mã có số 0 đầu (mã hàng, số điện thoại) và chuỗi số dài giữ nguyên là chữ.

use super::ooxml::{esc, hex, zip};
use crate::convert::ir::{Align, Block, Cell, Document, Page, Table, TextLine, join_lines, reflow};
use anyhow::Result;
use std::collections::HashMap;
use std::fmt::Write as _;

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const NS: &str = r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

#[derive(Clone, Debug, PartialEq)]
pub struct XlsxOptions {
    /// gộp mọi trang vào một sheet (nối bảng kéo dài nhiều trang)
    pub one_sheet: bool,
    /// tiền tố tên sheet theo trang ("Trang" → "Trang 1")
    pub sheet_prefix: String,
    /// tên sheet khi gộp một sheet
    pub all_name: String,
    pub title: String,
}

impl Default for XlsxOptions {
    fn default() -> Self {
        XlsxOptions {
            one_sheet: false,
            sheet_prefix: "Trang".into(),
            all_name: "Dữ liệu".into(),
            title: String::new(),
        }
    }
}

// ------------------------------------------------------------------ nhận dạng số / ngày

/// Kiểu dấu của tài liệu: `true` = dấu phẩy thập phân (VN/EU: 1.234,5).
pub fn detect_decimal_comma(doc: &Document) -> bool {
    let (mut vn, mut en) = (0i32, 0i32);
    let mut viet = false;
    let mut feed = |s: &str| {
        for tok in s.split_whitespace() {
            let t = tok.trim_matches(|c: char| !c.is_ascii_digit());
            let (a, b) = sep_evidence(t);
            vn += a as i32;
            en += b as i32;
        }
        viet |= s.chars().any(|c| "ăâđêôơưĂÂĐÊÔƠƯ".contains(c));
    };
    for p in &doc.pages {
        for b in &p.blocks {
            if let Block::Table(t) = b {
                for c in t.rows.iter().flatten() {
                    feed(&c.text(" "));
                }
            } else {
                feed(&b.plain_text());
            }
        }
    }
    if vn != en { vn > en } else { viet }
}

/// (giống kiểu VN, giống kiểu EN) cho một chuỗi số.
fn sep_evidence(t: &str) -> (bool, bool) {
    let groups_ok = |int: &str, sep: char| {
        let g: Vec<&str> = int.split(sep).collect();
        g.len() >= 2
            && (1..=3).contains(&g[0].len())
            && g[1..].iter().all(|x| x.len() == 3)
            && g.iter().all(|x| x.chars().all(|c| c.is_ascii_digit()))
    };
    let vn = match t.rsplit_once(',') {
        Some((int, frac)) if frac.chars().all(|c| c.is_ascii_digit()) && !frac.is_empty() => {
            (int.contains('.') && groups_ok(int, '.'))
                || (!int.contains('.')
                    && frac.len() <= 2
                    && int.chars().all(|c| c.is_ascii_digit())
                    && !int.is_empty())
        }
        _ => groups_ok(t, '.') && t.matches('.').count() >= 2,
    };
    let en = match t.rsplit_once('.') {
        Some((int, frac)) if frac.chars().all(|c| c.is_ascii_digit()) && !frac.is_empty() => {
            (int.contains(',') && groups_ok(int, ','))
                || (!int.contains(',')
                    && frac.len() <= 2
                    && int.chars().all(|c| c.is_ascii_digit())
                    && !int.is_empty())
        }
        _ => groups_ok(t, ',') && t.matches(',').count() >= 2,
    };
    (vn && !en, en && !vn)
}

const CURRENCY_PREFIX: [&str; 6] = ["US$", "$", "€", "£", "¥", "₩"];
const CURRENCY_SUFFIX: [&str; 9] = ["VNĐ", "VND", "đồng", "đ", "₫", "USD", "EUR", "$", "€"];

/// Giá trị ô: chữ, hoặc số kèm mã định dạng Excel.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Text(String),
    Num(f64, String),
}

/// Số từ phần lõi (chỉ chữ số và dấu phân cách) → (giá trị, số chữ số thập phân, có dấu nghìn).
fn parse_core(core: &str, dec_comma: bool) -> Option<(f64, usize, bool)> {
    if core.is_empty()
        || !core.starts_with(|c: char| c.is_ascii_digit())
        || !core
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        return None;
    }
    let digits = core.chars().filter(char::is_ascii_digit).count();
    if digits > 15 {
        return None;
    }
    // mã có số 0 đầu: giữ là chữ
    let b = core.as_bytes();
    if b.len() > 1 && b[0] == b'0' && b[1].is_ascii_digit() {
        return None;
    }
    let try_style = |dec: char, thou: char| -> Option<(f64, usize, bool)> {
        let (int, frac) = match core.rsplit_once(dec) {
            Some((i, f)) => (i, Some(f)),
            None => (core, None),
        };
        if frac.is_some_and(|f| f.is_empty() || f.contains(thou) || f.contains(dec)) {
            return None;
        }
        let thousands = int.contains(thou);
        if thousands {
            let g: Vec<&str> = int.split(thou).collect();
            if !(1..=3).contains(&g[0].len()) || g[1..].iter().any(|x| x.len() != 3) {
                return None;
            }
        }
        if int.contains(dec) {
            return None;
        }
        let int: String = int.chars().filter(char::is_ascii_digit).collect();
        let s = match frac {
            Some(f) => format!("{int}.{f}"),
            None => int,
        };
        Some((s.parse().ok()?, frac.map_or(0, str::len), thousands))
    };
    let (dec, thou) = if dec_comma { (',', '.') } else { ('.', ',') };
    let primary = try_style(dec, thou);
    // "1.250" trong tài liệu VN = 1250; "1.5" (nhóm không đủ 3 số) thì là thập phân kiểu kia
    match primary {
        Some(v) if !(v.1 == 0 && !v.2 && core.contains(thou)) => Some(v),
        _ => try_style(thou, dec),
    }
}

fn fmt_code(decimals: usize, thousands: bool) -> String {
    let mut f = if thousands {
        "#,##0".to_string()
    } else {
        "0".to_string()
    };
    if decimals > 0 {
        f.push('.');
        f.push_str(&"0".repeat(decimals.min(10)));
    }
    f
}

/// Chuỗi → số (kể cả %, tiền tệ, số âm trong ngoặc). `None` nếu không phải số.
pub fn parse_number(s: &str, dec_comma: bool) -> Option<(f64, String)> {
    let mut t: &str = s.trim();
    let mut neg = false;
    if t.len() > 2 && t.starts_with('(') && t.ends_with(')') {
        neg = true;
        t = t[1..t.len() - 1].trim();
    }
    let mut sign = |t: &mut &str| {
        for m in ["-", "−", "+"] {
            if let Some(r) = t.strip_prefix(m) {
                neg |= m != "+";
                *t = r.trim_start();
            }
        }
    };
    sign(&mut t);
    let mut prefix = None;
    let mut suffix = None;
    for c in CURRENCY_PREFIX {
        if let Some(r) = t.strip_prefix(c) {
            prefix = Some(c);
            t = r.trim_start();
            break;
        }
    }
    sign(&mut t);
    let pct = t.ends_with('%');
    if pct {
        t = t[..t.len() - 1].trim_end();
    }
    if prefix.is_none() && !pct {
        for c in CURRENCY_SUFFIX {
            if t.len() > c.len() && t.to_lowercase().ends_with(&c.to_lowercase()) {
                suffix = Some(c);
                t = t[..t.len() - c.len()].trim_end();
                break;
            }
        }
    }
    // dấu cách ngăn nghìn: "1 250 000"
    let joined: String;
    let spaced = t.contains(' ');
    if spaced {
        let g: Vec<&str> = t.split(' ').collect();
        if g.len() < 2
            || !(1..=3).contains(&g[0].len())
            || g[1..g.len() - 1].iter().any(|x| x.len() != 3)
            || g.iter().any(|x| x.is_empty())
        {
            return None;
        }
        joined = g.concat();
        t = &joined;
    }
    let (mut v, d, thou) = parse_core(t, dec_comma)?;
    let thou = thou || spaced;
    if neg {
        v = -v;
    }
    let base = fmt_code(d, thou);
    let code = if pct {
        v /= 100.0;
        format!("{}%", fmt_code(d, false))
    } else if let Some(p) = prefix {
        format!("\"{p}\"{base}")
    } else if let Some(sfx) = suffix {
        format!("{base} \"{sfx}\"")
    } else {
        base
    };
    Some((v, code))
}

/// Ngày dd/mm/yyyy (VN) hoặc mm/dd/yyyy (EN, khi không mâu thuẫn), yyyy-mm-dd → (số ngày Excel, mã).
pub fn parse_date(s: &str, dec_comma: bool) -> Option<(f64, String)> {
    let t = s.trim();
    let sep = t.chars().find(|c| matches!(c, '/' | '-' | '.'))?;
    let parts: Vec<&str> = t.split(sep).collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let n: Vec<u32> = parts
        .iter()
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let (y, m, d, code) = if parts[0].len() == 4 && parts[1].len() <= 2 && parts[2].len() <= 2 {
        (n[0], n[1], n[2], format!("yyyy{sep}mm{sep}dd"))
    } else if parts[2].len() == 4 && parts[0].len() <= 2 && parts[1].len() <= 2 {
        if dec_comma || n[0] > 12 {
            (n[2], n[1], n[0], format!("dd{sep}mm{sep}yyyy"))
        } else {
            (n[2], n[0], n[1], format!("mm{sep}dd{sep}yyyy"))
        }
    } else {
        return None;
    };
    if !(1900..=2200).contains(&y) {
        return None;
    }
    let date = chrono::NaiveDate::from_ymd_opt(y as i32, m, d)?;
    let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?;
    // dấu '/' trong mã định dạng Excel là dấu ngày theo máy; giữ đúng ký tự gốc
    let code = if sep == '/' {
        code.replace('/', "\\/")
    } else {
        code
    };
    Some(((date - base).num_days() as f64, code))
}

/// Giá trị cho chữ của một ô.
pub fn value_of(s: &str, dec_comma: bool) -> Val {
    let t = s.trim();
    if t.is_empty() || t.contains('\n') {
        return Val::Text(s.to_string());
    }
    if let Some((v, f)) = parse_date(t, dec_comma).or_else(|| parse_number(t, dec_comma)) {
        return Val::Num(v, f);
    }
    Val::Text(t.to_string())
}

// ------------------------------------------------------------------ kiểu ô

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
struct StyleKey {
    fmt: String,
    bold: bool,
    big: bool,
    fill: Option<[u8; 3]>,
    border: bool,
    /// 0 chung, 1 trái, 2 giữa, 3 phải
    align: u8,
    wrap: bool,
}

#[derive(Default)]
struct Styles {
    keys: Vec<StyleKey>,
    index: HashMap<StyleKey, usize>,
}

impl Styles {
    fn id(&mut self, k: &StyleKey) -> usize {
        if *k == StyleKey::default() {
            return 0;
        }
        if let Some(&i) = self.index.get(k) {
            return i;
        }
        self.keys.push(k.clone());
        let i = self.keys.len();
        self.index.insert(k.clone(), i);
        i
    }

    fn xml(&self) -> String {
        let builtin = |f: &str| -> Option<u32> {
            Some(match f {
                "" | "General" => 0,
                "0" => 1,
                "0.00" => 2,
                "#,##0" => 3,
                "#,##0.00" => 4,
                "0%" => 9,
                "0.00%" => 10,
                "@" => 49,
                _ => return None,
            })
        };
        let mut numfmts: Vec<String> = vec![];
        let mut fonts: Vec<(bool, bool)> = vec![(false, false)];
        let mut fills: Vec<[u8; 3]> = vec![];
        let mut xfs =
            String::from(r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>"#);
        for k in &self.keys {
            let num = builtin(&k.fmt).unwrap_or_else(|| {
                let i = numfmts.iter().position(|f| f == &k.fmt).unwrap_or_else(|| {
                    numfmts.push(k.fmt.clone());
                    numfmts.len() - 1
                });
                164 + i as u32
            });
            let font = fonts
                .iter()
                .position(|f| *f == (k.bold, k.big))
                .unwrap_or_else(|| {
                    fonts.push((k.bold, k.big));
                    fonts.len() - 1
                });
            let fill = match k.fill {
                Some(c) => {
                    2 + fills.iter().position(|f| *f == c).unwrap_or_else(|| {
                        fills.push(c);
                        fills.len() - 1
                    })
                }
                None => 0,
            };
            let h = ["general", "left", "center", "right"][k.align.min(3) as usize];
            let _ = write!(
                xfs,
                r#"<xf numFmtId="{num}" fontId="{font}" fillId="{fill}" borderId="{}" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="{h}" vertical="center"{}/></xf>"#,
                u8::from(k.border),
                if k.wrap { r#" wrapText="1""# } else { "" }
            );
        }
        let mut s = format!("{XML_HEAD}<styleSheet {NS}>");
        if !numfmts.is_empty() {
            let _ = write!(s, r#"<numFmts count="{}">"#, numfmts.len());
            for (i, f) in numfmts.iter().enumerate() {
                let _ = write!(
                    s,
                    r#"<numFmt numFmtId="{}" formatCode="{}"/>"#,
                    164 + i,
                    esc(f)
                );
            }
            s.push_str("</numFmts>");
        }
        let _ = write!(s, r#"<fonts count="{}">"#, fonts.len());
        for (b, big) in &fonts {
            let _ = write!(
                s,
                r#"<font>{}<sz val="{}"/><name val="Calibri"/><family val="2"/></font>"#,
                if *b { "<b/>" } else { "" },
                if *big { 14 } else { 11 }
            );
        }
        let _ = write!(
            s,
            r#"</fonts><fills count="{}"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>"#,
            fills.len() + 2
        );
        for c in &fills {
            let _ = write!(
                s,
                r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{}"/><bgColor indexed="64"/></patternFill></fill>"#,
                hex(*c)
            );
        }
        s.push_str(r#"</fills><borders count="2"><border><left/><right/><top/><bottom/><diagonal/></border><border><left style="thin"><color auto="1"/></left><right style="thin"><color auto="1"/></right><top style="thin"><color auto="1"/></top><bottom style="thin"><color auto="1"/></bottom><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>"#);
        let _ = write!(
            s,
            r#"<cellXfs count="{}">{xfs}</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#,
            self.keys.len() + 1
        );
        s
    }
}

// ------------------------------------------------------------------ sheet

struct XCell {
    col: u32,
    val: Val,
    style: StyleKey,
}

#[derive(Default)]
struct Sheet {
    name: String,
    rows: Vec<(u32, Vec<XCell>, Option<f32>)>,
    merges: Vec<(u32, u32, u32, u32)>,
    /// độ rộng cột (đơn vị ký tự Excel)
    widths: HashMap<u32, f32>,
    next: u32,
    need_blank: bool,
    /// bảng vừa ghi là khối cuối: (số cột, chữ hàng tiêu đề) để nối bảng sang trang sau
    last_table: Option<(usize, String)>,
}

impl Sheet {
    fn row(&mut self, cells: Vec<XCell>, height: Option<f32>) {
        if !cells.is_empty() || height.is_some() {
            self.rows.push((self.next, cells, height));
        }
        self.next += 1;
    }
    fn begin_block(&mut self) {
        if self.need_blank {
            self.next += 1;
            self.need_blank = false;
        }
        self.last_table = None;
    }
    fn widen(&mut self, col: u32, w: f32) {
        let e = self.widths.entry(col).or_insert(8.43);
        *e = e.max(w.clamp(4.0, 80.0));
    }
}

fn col_name(mut c: u32) -> String {
    let mut s = vec![];
    loop {
        s.push(b'A' + (c % 26) as u8);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn text_of(lines: &[TextLine]) -> String {
    if lines.len() <= 1 {
        return join_lines(lines, " ").replace('\t', " ").trim().to_string();
    }
    reflow(lines)
        .iter()
        .map(|s| s.text.as_str())
        .collect::<String>()
        .trim()
        .to_string()
}

fn header_key(t: &Table) -> String {
    t.rows
        .iter()
        .take(t.header_rows.max(1))
        .flatten()
        .map(|c| c.text(" "))
        .collect::<Vec<_>>()
        .join("|")
}

struct Ctx {
    dec_comma: bool,
}

impl Ctx {
    fn text_cell(&self, sheet: &mut Sheet, text: String, style: StyleKey) {
        sheet.begin_block();
        if !text.trim().is_empty() {
            sheet.row(
                vec![XCell {
                    col: 0,
                    val: Val::Text(text),
                    style,
                }],
                None,
            );
        }
    }

    fn block(&self, sheet: &mut Sheet, b: &Block) {
        match b {
            Block::Heading(h) => self.text_cell(
                sheet,
                text_of(&h.lines),
                StyleKey {
                    bold: true,
                    big: h.level <= 1,
                    ..Default::default()
                },
            ),
            Block::Paragraph(p) => {
                // "Nhãn:\tgiá trị" → các cột riêng
                if p.lines.iter().any(|l| l.text().contains('\t')) {
                    sheet.begin_block();
                    for l in &p.lines {
                        let cells: Vec<XCell> = l
                            .text()
                            .split('\t')
                            .map(str::trim)
                            .enumerate()
                            .filter(|(_, t)| !t.is_empty())
                            .map(|(i, t)| {
                                let val = if i == 0 {
                                    Val::Text(t.to_string())
                                } else {
                                    value_of(t, self.dec_comma)
                                };
                                XCell {
                                    col: i as u32,
                                    style: StyleKey {
                                        fmt: num_fmt(&val),
                                        bold: l.spans.iter().all(|s| s.bold),
                                        ..Default::default()
                                    },
                                    val,
                                }
                            })
                            .collect();
                        sheet.row(cells, None);
                    }
                } else {
                    let bold = p.lines.iter().all(|l| l.spans.iter().all(|s| s.bold));
                    self.text_cell(
                        sheet,
                        text_of(&p.lines),
                        StyleKey {
                            bold,
                            ..Default::default()
                        },
                    );
                }
            }
            Block::List(l) => {
                sheet.begin_block();
                for it in &l.items {
                    let indent = "    ".repeat(it.level as usize);
                    sheet.row(
                        vec![XCell {
                            col: 0,
                            val: Val::Text(format!("{indent}{} {}", it.marker, text_of(&it.lines))),
                            style: StyleKey::default(),
                        }],
                        None,
                    );
                }
            }
            Block::Table(t) => self.table(sheet, t),
            Block::Image(_) => {}
        }
    }

    fn table(&self, sheet: &mut Sheet, t: &Table) {
        let cols = t.columns();
        if cols == 0 {
            return;
        }
        let key = header_key(t);
        // bảng nối từ trang trước: cùng số cột và lặp lại hàng tiêu đề → bỏ hàng tiêu đề lặp
        let cont = sheet
            .last_table
            .as_ref()
            .is_some_and(|(n, k)| *n == cols && (*k == key || t.header_rows == 0));
        let skip = if cont && sheet.last_table.as_ref().is_some_and(|(_, k)| *k == key) {
            t.header_rows.max(1)
        } else {
            0
        };
        if cont {
            sheet.need_blank = false;
        } else {
            // bảng tách khỏi chữ phía trên bằng một dòng trống
            sheet.need_blank |= sheet.next > 0;
            sheet.begin_block();
        }
        let r0 = sheet.next;
        let empty = Cell::default();
        for (r, row) in t.rows.iter().enumerate().skip(skip) {
            let mut cells = vec![];
            let mut max_lines = 1;
            for c in 0..cols {
                let cell = row.get(c).unwrap_or(&empty);
                let border = t.bordered;
                if cell.covered {
                    if border {
                        cells.push(XCell {
                            col: c as u32,
                            val: Val::Text(String::new()),
                            style: StyleKey {
                                border,
                                ..Default::default()
                            },
                        });
                    }
                    continue;
                }
                let text = if cell.lines.len() > 1 {
                    cell.lines
                        .iter()
                        .map(|l| l.text().replace('\t', " ").trim().to_string())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    text_of(&cell.lines)
                };
                let lines = text.lines().count().max(1);
                max_lines = max_lines.max(lines);
                let header = r < t.header_rows;
                let val = if header {
                    Val::Text(text.clone())
                } else {
                    value_of(&text, self.dec_comma)
                };
                let align = match cell.align {
                    Align::Center => 2,
                    Align::Right => 3,
                    _ if header => 2,
                    _ => 0,
                };
                let style = StyleKey {
                    fmt: num_fmt(&val),
                    bold: cell.bold() || header,
                    fill: cell.fill,
                    border,
                    align,
                    wrap: lines > 1,
                    ..Default::default()
                };
                let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32;
                if cell.col_span <= 1 {
                    sheet.widen(c as u32, (longest * 1.1 + 2.0).min(50.0));
                }
                if !text.is_empty() || border || cell.fill.is_some() {
                    cells.push(XCell {
                        col: c as u32,
                        val,
                        style,
                    });
                }
                let (rs, cs) = (cell.row_span.max(1) as u32, cell.col_span.max(1) as u32);
                if rs > 1 || cs > 1 {
                    let rr = sheet.next;
                    let last_row = (rr + rs - 1).min(r0 + (t.rows.len() - skip) as u32 - 1);
                    sheet.merges.push((
                        rr,
                        c as u32,
                        last_row,
                        (c as u32 + cs - 1).min(cols as u32 - 1),
                    ));
                }
            }
            let height = (max_lines > 1).then_some(max_lines as f32 * 15.0);
            sheet.row(cells, height);
        }
        // độ rộng cột theo PDF (point → ký tự Excel ≈ 5.25 pt)
        for (c, w) in t.col_widths.iter().enumerate() {
            sheet.widen(c as u32, w / 5.25);
        }
        sheet.need_blank = true;
        sheet.last_table = Some((cols, key));
    }
}

fn num_fmt(v: &Val) -> String {
    match v {
        Val::Num(_, f) if f != "0" => f.clone(),
        _ => String::new(),
    }
}

fn sheet_name(raw: &str, used: &mut Vec<String>) -> String {
    let mut n: String = raw.chars().filter(|c| !"[]:*?/\\".contains(*c)).collect();
    n = n.trim_matches('\'').trim().to_string();
    if n.is_empty() {
        n = "Sheet".into();
    }
    let base: String = n.chars().take(28).collect();
    let mut name: String = n.chars().take(31).collect();
    let mut k = 2;
    while used.iter().any(|u| u.to_lowercase() == name.to_lowercase()) {
        name = format!("{base} {k}");
        k += 1;
    }
    used.push(name.clone());
    name
}

fn sheet_xml(
    sh: &Sheet,
    styles: &mut Styles,
    strings: &mut Vec<String>,
    string_ix: &mut HashMap<String, usize>,
    selected: bool,
) -> String {
    let mut data = String::new();
    let mut max_col = 0;
    let mut max_row = 0;
    for (r, cells, h) in &sh.rows {
        let _ = write!(data, r#"<row r="{}""#, r + 1);
        if let Some(h) = h {
            let _ = write!(data, r#" ht="{h}" customHeight="1""#);
        }
        data.push('>');
        max_row = max_row.max(*r);
        let mut cells: Vec<&XCell> = cells.iter().collect();
        cells.sort_by_key(|c| c.col);
        for c in cells {
            max_col = max_col.max(c.col);
            let s = styles.id(&c.style);
            let at = format!("{}{}", col_name(c.col), r + 1);
            let st = if s > 0 {
                format!(r#" s="{s}""#)
            } else {
                String::new()
            };
            match &c.val {
                Val::Text(t) if t.is_empty() => {
                    let _ = write!(data, r#"<c r="{at}"{st}/>"#);
                }
                Val::Text(t) => {
                    let i = *string_ix.entry(t.clone()).or_insert_with(|| {
                        strings.push(t.clone());
                        strings.len() - 1
                    });
                    let _ = write!(data, r#"<c r="{at}"{st} t="s"><v>{i}</v></c>"#);
                }
                Val::Num(v, _) => {
                    let _ = write!(data, r#"<c r="{at}"{st}><v>{v}</v></c>"#);
                }
            }
        }
        data.push_str("</row>");
    }
    let mut s = format!("{XML_HEAD}<worksheet {NS}>");
    let dim = if sh.rows.is_empty() {
        "A1".to_string()
    } else {
        format!("A1:{}{}", col_name(max_col), max_row + 1)
    };
    let _ = write!(
        s,
        r#"<dimension ref="{dim}"/><sheetViews><sheetView workbookViewId="0"{}/></sheetViews><sheetFormatPr defaultRowHeight="15"/>"#,
        if selected { r#" tabSelected="1""# } else { "" }
    );
    if !sh.widths.is_empty() {
        let mut cols: Vec<(&u32, &f32)> = sh.widths.iter().collect();
        cols.sort_by_key(|c| *c.0);
        s.push_str("<cols>");
        for (c, w) in cols {
            let _ = write!(
                s,
                r#"<col min="{0}" max="{0}" width="{1:.2}" customWidth="1"/>"#,
                c + 1,
                w
            );
        }
        s.push_str("</cols>");
    }
    let _ = write!(s, "<sheetData>{data}</sheetData>");
    if !sh.merges.is_empty() {
        let _ = write!(s, r#"<mergeCells count="{}">"#, sh.merges.len());
        for (r0, c0, r1, c1) in &sh.merges {
            let _ = write!(
                s,
                r#"<mergeCell ref="{}{}:{}{}"/>"#,
                col_name(*c0),
                r0 + 1,
                col_name(*c1),
                r1 + 1
            );
        }
        s.push_str("</mergeCells>");
    }
    s.push_str(r#"<pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>"#);
    s
}

/// Ghi tài liệu thành file XLSX (bytes).
pub fn write(doc: &Document, opt: &XlsxOptions) -> Result<Vec<u8>> {
    let ctx = Ctx {
        dec_comma: detect_decimal_comma(doc),
    };
    let mut sheets: Vec<Sheet> = vec![];
    let mut used = vec![];
    let page_sheet = |p: &Page, used: &mut Vec<String>| Sheet {
        name: sheet_name(&format!("{} {}", opt.sheet_prefix, p.index + 1), used),
        ..Default::default()
    };
    if opt.one_sheet {
        let mut sh = Sheet {
            name: sheet_name(&opt.all_name, &mut used),
            ..Default::default()
        };
        for p in &doc.pages {
            for b in &p.blocks {
                ctx.block(&mut sh, b);
            }
        }
        sheets.push(sh);
    } else {
        for p in &doc.pages {
            if p.blocks.is_empty() {
                continue;
            }
            let mut sh = page_sheet(p, &mut used);
            for b in &p.blocks {
                ctx.block(&mut sh, b);
            }
            sheets.push(sh);
        }
        if sheets.is_empty() {
            sheets.push(Sheet {
                name: sheet_name(&opt.all_name, &mut used),
                ..Default::default()
            });
        }
    }
    let mut styles = Styles::default();
    let mut strings = vec![];
    let mut string_ix = HashMap::new();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    let mut wb_sheets = String::new();
    let mut rels = String::new();
    let mut overrides = String::new();
    for (i, sh) in sheets.iter().enumerate() {
        let xml = sheet_xml(sh, &mut styles, &mut strings, &mut string_ix, i == 0);
        parts.push((
            format!("xl/worksheets/sheet{}.xml", i + 1),
            xml.into_bytes(),
        ));
        let _ = write!(
            wb_sheets,
            r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#,
            esc(&sh.name),
            i + 1,
            i + 1
        );
        let _ = write!(
            rels,
            r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{}.xml"/>"#,
            i + 1,
            i + 1
        );
        let _ = write!(
            overrides,
            r#"<Override PartName="/xl/worksheets/sheet{}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#,
            i + 1
        );
    }
    let n = sheets.len();
    let _ = write!(
        rels,
        r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>"#,
        n + 1,
        n + 2
    );
    let mut sst = format!(
        r#"{XML_HEAD}<sst {NS} count="{0}" uniqueCount="{0}">"#,
        strings.len()
    );
    for t in &strings {
        let _ = write!(
            sst,
            r#"<si><t xml:space="preserve">{}</t></si>"#,
            esc(t).replace('\n', "&#10;")
        );
    }
    sst.push_str("</sst>");
    let workbook = format!(
        r#"{XML_HEAD}<workbook {NS}><bookViews><workbookView/></bookViews><sheets>{wb_sheets}</sheets></workbook>"#
    );
    let content_types = format!(
        r#"{XML_HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{overrides}<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#
    );
    let root_rels = format!(
        r#"{XML_HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>"#
    );
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let core = format!(
        r#"{XML_HEAD}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title><dc:creator>PdfEdit</dc:creator><dcterms:created xsi:type="dcterms:W3CDTF">{now}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{now}</dcterms:modified></cp:coreProperties>"#,
        esc(&opt.title)
    );
    let app = format!(
        r#"{XML_HEAD}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>PdfEdit</Application></Properties>"#
    );
    let mut all: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), content_types.into_bytes()),
        ("_rels/.rels".into(), root_rels.into_bytes()),
        ("docProps/core.xml".into(), core.into_bytes()),
        ("docProps/app.xml".into(), app.into_bytes()),
        ("xl/workbook.xml".into(), workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), format!(r#"{XML_HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#).into_bytes()),
        ("xl/styles.xml".into(), styles.xml().into_bytes()),
        ("xl/sharedStrings.xml".into(), sst.into_bytes()),
    ];
    all.extend(parts);
    zip(&all)
}

#[cfg(test)]
mod tests {
    use super::super::xmlcheck::well_formed;
    use super::*;
    use crate::convert::ir::{Heading, Paragraph, Span};
    use std::io::Read as _;

    fn num(s: &str, vn: bool) -> Option<(f64, String)> {
        parse_number(s, vn)
    }

    #[test]
    fn numbers_follow_document_locale() {
        assert_eq!(num("1.250.000", true), Some((1_250_000.0, "#,##0".into())));
        assert_eq!(num("1.234,56", true), Some((1234.56, "#,##0.00".into())));
        assert_eq!(
            num("18,4%", true).map(|v| ((v.0 * 1000.0).round() / 1000.0, v.1)),
            Some((0.184, "0.0%".into()))
        );
        assert_eq!(
            num("-3,7%", true).map(|v| ((v.0 * 1000.0).round() / 1000.0, v.1)),
            Some((-0.037, "0.0%".into()))
        );
        assert_eq!(num("1,234.56", false), Some((1234.56, "#,##0.00".into())));
        assert_eq!(num("1,250", false), Some((1250.0, "#,##0".into())));
        assert_eq!(
            num("1.5", true),
            Some((1.5, "0.0".into())),
            "nhóm không đủ 3 số: thập phân"
        );
        assert_eq!(num("(1.200)", true), Some((-1200.0, "#,##0".into())));
        assert_eq!(
            num("500.000 đ", true),
            Some((500000.0, "#,##0 \"đ\"".into()))
        );
        assert_eq!(
            num("$1,200.50", false),
            Some((1200.5, "\"$\"#,##0.00".into()))
        );
        assert_eq!(num("1 250 000", true), Some((1_250_000.0, "#,##0".into())));
    }

    #[test]
    fn ids_and_text_stay_text() {
        assert_eq!(num("0123", true), None, "số 0 đầu");
        assert_eq!(num("0912345678", true), None);
        assert_eq!(num("1234567890123456789", true), None, "quá 15 chữ số");
        assert_eq!(num("12a", true), None);
        assert_eq!(num("1.2.3", false), None);
        assert_eq!(value_of("0,5", true), Val::Num(0.5, "0.0".into()));
        assert_eq!(value_of("Phần mềm", true), Val::Text("Phần mềm".into()));
    }

    #[test]
    fn dates() {
        assert_eq!(
            parse_date("15/11/2026", true),
            Some((46341.0, "dd\\/mm\\/yyyy".into()))
        );
        assert_eq!(
            parse_date("11/15/2026", false),
            Some((46341.0, "mm\\/dd\\/yyyy".into()))
        );
        assert_eq!(
            parse_date("2026-11-15", true),
            Some((46341.0, "yyyy-mm-dd".into()))
        );
        assert_eq!(parse_date("31/02/2026", true), None);
        assert_eq!(parse_date("1/2/3", true), None);
    }

    #[test]
    fn locale_detection() {
        let mk = |s: &str| Document {
            pages: vec![Page {
                blocks: vec![Block::Paragraph(Paragraph {
                    lines: vec![TextLine::plain(s)],
                    ..Default::default()
                })],
                ..Default::default()
            }],
        };
        assert!(detect_decimal_comma(&mk("Tổng 1.250.000 và 2.380.500")));
        assert!(!detect_decimal_comma(&mk("Total 1,250,000 and 3.50")));
        assert!(detect_decimal_comma(&mk("Hoá đơn")));
    }

    #[test]
    fn names_and_columns() {
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(25), "Z");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(701), "ZZ");
        let mut used = vec![];
        assert_eq!(sheet_name("Trang 1", &mut used), "Trang 1");
        assert_eq!(sheet_name("trang 1", &mut used), "trang 1 2");
        assert_eq!(sheet_name("a/b:c*?[d]", &mut used), "abcd");
        assert_eq!(sheet_name(&"x".repeat(40), &mut used).chars().count(), 31);
    }

    fn cell(s: &str) -> Cell {
        Cell {
            lines: vec![TextLine::plain(s)],
            ..Default::default()
        }
    }

    fn table(rows: &[&[&str]]) -> Table {
        Table {
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| cell(s)).collect())
                .collect(),
            bordered: true,
            header_rows: 1,
            col_widths: vec![80.0, 60.0],
            ..Default::default()
        }
    }

    fn read(bytes: &[u8], name: &str) -> String {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        let mut s = String::new();
        z.by_name(name)
            .expect("phần")
            .read_to_string(&mut s)
            .expect("đọc");
        s
    }

    #[test]
    fn workbook_is_valid_with_types_merges_and_styles() {
        let mut t = table(&[
            &["Mảng", "Giá trị"],
            &["Phần mềm", "1.250.000"],
            &["Ngày", "15/11/2026"],
            &["Mã", "0123"],
        ]);
        t.rows[0][0].fill = Some([217, 217, 217]);
        t.rows.push(vec![
            Cell {
                col_span: 2,
                ..cell("Gộp")
            },
            Cell {
                covered: true,
                ..Default::default()
            },
        ]);
        let heading = Block::Heading(Heading {
            level: 1,
            lines: vec![TextLine {
                spans: vec![Span {
                    bold: true,
                    ..Span::plain("Báo cáo & <tổng>")
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
        let doc = Document {
            pages: vec![
                Page {
                    blocks: vec![heading, Block::Table(t)],
                    ..Default::default()
                },
                Page {
                    index: 1,
                    ..Default::default()
                },
            ],
        };
        let bytes = write(&doc, &XlsxOptions::default()).expect("xlsx");
        for part in [
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
            "xl/styles.xml",
            "xl/sharedStrings.xml",
            "xl/worksheets/sheet1.xml",
            "docProps/core.xml",
        ] {
            assert!(well_formed(&read(&bytes, part)), "{part}");
        }
        let wb = read(&bytes, "xl/workbook.xml");
        assert!(
            wb.contains(r#"name="Trang 1""#) && !wb.contains("Trang 2"),
            "trang trống không thành sheet: {wb}"
        );
        let sh = read(&bytes, "xl/worksheets/sheet1.xml");
        assert!(sh.contains("<v>1250000</v>"), "{sh}");
        assert!(sh.contains("<v>46341</v>"));
        assert!(sh.contains(r#"<mergeCell ref="A7:B7"/>"#), "{sh}");
        assert!(
            sh.contains(r#"<row r="3""#),
            "dòng trống giữa tiêu đề và bảng"
        );
        let sst = read(&bytes, "xl/sharedStrings.xml");
        assert!(sst.contains("Báo cáo &amp; &lt;tổng&gt;") && sst.contains(">0123<"));
        let st = read(&bytes, "xl/styles.xml");
        assert!(
            st.contains("FFD9D9D9")
                && st.contains(r#"formatCode="dd\/mm\/yyyy""#)
                && st.contains("<b/>")
        );
    }

    #[test]
    fn one_sheet_joins_continued_tables() {
        let t1 = table(&[&["Tên", "SL"], &["A", "1"]]);
        let t2 = table(&[&["Tên", "SL"], &["B", "2"]]);
        let doc = Document {
            pages: vec![
                Page {
                    blocks: vec![Block::Table(t1)],
                    ..Default::default()
                },
                Page {
                    index: 1,
                    blocks: vec![Block::Table(t2)],
                    ..Default::default()
                },
            ],
        };
        let bytes = write(
            &doc,
            &XlsxOptions {
                one_sheet: true,
                ..Default::default()
            },
        )
        .expect("xlsx");
        let sh = read(&bytes, "xl/worksheets/sheet1.xml");
        assert_eq!(
            sh.matches("<row ").count(),
            3,
            "tiêu đề lặp bị bỏ, không dòng trống: {sh}"
        );
        assert!(sh.contains(r#"<c r="B3""#));
    }
}
