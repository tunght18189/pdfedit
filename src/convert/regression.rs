//! Kiểm tra hồi quy chuyển đổi đầu-cuối: PDF mẫu tự dựng (dữ liệu giả) → lưu → mở lại →
//! `Converter` → tóm tắt Markdown / DOCX / XLSX và so với file chuẩn trong `regression/`.
//!
//! Cố ý đổi kết quả chuyển đổi thì cập nhật file chuẩn rồi **đọc diff** trước khi commit:
//! `PDFEDIT_BLESS=1 cargo test --lib regression`.

use super::testpdf as t;
use super::{Converter, Format, Options, Output, extract_page};
use crate::engine::{Editor, init_pdfium};
use pdfium_render::prelude::PdfColor;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Chuyển `ed` (đã lưu và mở lại như file thật) sang `opt.format`, trả về file kết quả.
fn convert(ed: &Editor, dir: &Path, opt: Options) -> Vec<u8> {
    let out = dir.join(format!("kq.{}", opt.format.ext()));
    let mut c = Converter::new(opt, Output::File(out.clone()), None).expect("tạo");
    for i in 0..ed.page_count() {
        c.push(extract_page(ed, i, &opt.extract_options()).expect("trích"))
            .expect("trang");
    }
    c.finish().expect("ghi");
    std::fs::read(out).expect("đọc kết quả")
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut z = ::zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut s = String::new();
    std::io::Read::read_to_string(&mut z.by_name(name).ok()?, &mut s).expect("đọc");
    Some(s)
}

/// Giải mã các thực thể XML mà bộ ghi dùng; xuống dòng trong ô hiện thành `⏎`.
fn plain(s: &str) -> String {
    s.replace("&#10;", "⏎")
        .replace('\n', "⏎")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// (thẻ kèm thuộc tính, chữ đứng ngay sau thẻ)
fn tags(xml: &str) -> impl Iterator<Item = (&str, &str)> {
    xml.split('<').filter_map(|p| p.split_once('>'))
}

fn name_of(tag: &str) -> &str {
    tag.split([' ', '\n'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
    rest.split_once('"').map(|(v, _)| v)
}

/// DOCX → đoạn văn (kèm style), bảng (số cột, ô gộp, hàng có chiều cao cố định), ngắt trang.
fn docx_summary(bytes: &[u8]) -> String {
    let xml = part(bytes, "word/document.xml").expect("document.xml");
    let mut out = String::new();
    let (mut para, mut style, mut cell) = (String::new(), String::new(), String::new());
    let (mut row, mut cols, mut in_cell, mut fixed_row) = (vec![], 0, false, false);
    let mut marks = String::new();
    for (tag, text) in tags(&xml) {
        match name_of(tag) {
            "w:tbl" => cols = 0,
            "w:gridCol" => cols += 1,
            "/w:tblGrid" => {
                let _ = writeln!(out, "BẢNG {cols} cột");
            }
            "/w:tbl" => out.push_str("HẾT BẢNG\n"),
            "w:trHeight" => fixed_row = true,
            "/w:tr" => {
                let h = if fixed_row { " (cao)" } else { "" };
                let _ = writeln!(out, "| {} |{h}", row.join(" | "));
                row.clear();
                fixed_row = false;
            }
            "w:tc" => in_cell = true,
            "w:gridSpan" => {
                let _ = write!(marks, "{{gộp {}}}", attr(tag, "w:val").unwrap_or("?"));
            }
            "w:vMerge" => marks.push_str(if attr(tag, "w:val").is_some() {
                "{gộp dọc}"
            } else {
                "^"
            }),
            "/w:tc" => {
                row.push(format!("{marks}{}", cell.trim_end_matches(" / ")));
                cell.clear();
                marks.clear();
                in_cell = false;
            }
            "w:pStyle" => style = attr(tag, "w:val").unwrap_or("").to_string(),
            "w:t" => para.push_str(&plain(text)),
            "w:tab" if attr(tag, "w:pos").is_none() => para.push('⇥'),
            "w:br" if attr(tag, "w:type") == Some("page") => out.push_str("NGẮT TRANG\n"),
            "/w:p" => {
                if in_cell {
                    if !para.is_empty() {
                        cell.push_str(&para);
                        cell.push_str(" / ");
                    }
                } else if !para.is_empty() {
                    let _ = writeln!(out, "P[{style}] {para}");
                }
                para.clear();
                style.clear();
            }
            _ => {}
        }
    }
    out
}

/// XLSX → tên sheet, giá trị từng ô theo hàng (số ghi `#`), vùng gộp.
fn xlsx_summary(bytes: &[u8]) -> String {
    let mut strings: Vec<String> = vec![];
    for (tag, text) in tags(&part(bytes, "xl/sharedStrings.xml").unwrap_or_default()) {
        match name_of(tag) {
            "si" => strings.push(String::new()),
            "t" => {
                if let Some(s) = strings.last_mut() {
                    s.push_str(text);
                }
            }
            _ => {}
        }
    }
    let book = part(bytes, "xl/workbook.xml").expect("workbook.xml");
    let names = tags(&book)
        .filter(|(tag, _)| name_of(tag) == "sheet")
        .filter_map(|(tag, _)| attr(tag, "name"));
    let mut out = String::new();
    for (i, name) in names.enumerate() {
        let _ = writeln!(out, "SHEET {name}");
        let sheet = part(bytes, &format!("xl/worksheets/sheet{}.xml", i + 1)).expect("sheet");
        let (mut at, mut shared, mut row) = ("", false, vec![]);
        for (tag, text) in tags(&sheet) {
            match name_of(tag) {
                "c" => {
                    at = attr(tag, "r").unwrap_or("?");
                    shared = attr(tag, "t") == Some("s");
                }
                "v" if shared => {
                    let k: usize = text.parse().expect("chỉ số chữ");
                    row.push(format!("{at}={}", plain(&strings[k])));
                }
                "v" => row.push(format!("{at}=#{text}")),
                "/row" if !row.is_empty() => {
                    let _ = writeln!(out, "{}", row.join(" | "));
                    row.clear();
                }
                "mergeCell" => {
                    let _ = writeln!(out, "gộp {}", attr(tag, "ref").unwrap_or("?"));
                }
                _ => {}
            }
        }
    }
    out
}

/// Dựng PDF `pages` trang bằng `draw`, chuyển đổi và so với `regression/<name>.txt`.
fn check(name: &str, pages: usize, one_sheet: bool, draw: impl FnOnce(&mut Editor)) {
    // PDFium đi kèm repo: không tải được là lỗi, không được lặng lẽ bỏ qua như test khác
    let mut ed = t::editor(pages).expect("không tải được PDFium");
    draw(&mut ed);
    let dir =
        std::env::temp_dir().join(format!("pdfedit-regression-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("thư mục tạm");
    let pdf = dir.join("mau.pdf");
    ed.save(Some(&pdf)).expect("lưu PDF mẫu");
    let ed = Editor::open(init_pdfium().expect("pdfium"), &pdf).expect("mở lại");

    let opt = |format| Options {
        format,
        one_sheet,
        ocr: false,
        ..Default::default()
    };
    let md = String::from_utf8(convert(&ed, &dir, opt(Format::Markdown))).expect("utf-8");
    let got = format!(
        "=== MARKDOWN ===\n{}\n=== DOCX ===\n{}\n=== XLSX ===\n{}",
        md.trim_end(),
        docx_summary(&convert(&ed, &dir, opt(Format::Docx))),
        xlsx_summary(&convert(&ed, &dir, opt(Format::Xlsx))),
    );
    drop(ed);
    let _ = std::fs::remove_dir_all(&dir);

    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/convert/regression")
        .join(format!("{name}.txt"));
    if std::env::var_os("PDFEDIT_BLESS").is_some() {
        std::fs::write(&file, &got).expect("ghi file chuẩn");
        return;
    }
    let want = std::fs::read_to_string(&file)
        .expect("thiếu file chuẩn (chạy với PDFEDIT_BLESS=1)")
        .replace("\r\n", "\n");
    assert!(
        got == want,
        "kết quả chuyển đổi \"{name}\" đã đổi.\n--- chuẩn ---\n{want}\n--- hiện tại ---\n{got}"
    );
}

/// Một hàng bảng: mỗi chữ đặt trong cột tương ứng.
fn cells(ed: &mut Editor, page: usize, xs: &[f32], y: f32, values: &[&str]) {
    for (x, v) in xs.iter().zip(values) {
        if !v.is_empty() {
            t::text(ed, page, x + 4.0, y, 10.0, v);
        }
    }
}

#[test]
fn invoice_with_ruled_table() {
    check("hoa-don", 1, false, |ed| {
        t::bold(ed, 0, 210.0, 60.0, 18.0, "SALES INVOICE");
        t::text(ed, 0, 60.0, 100.0, 11.0, "Customer: Example Trading Co");
        t::text(ed, 0, 60.0, 116.0, 11.0, "Address: 12 Sample Street");
        let xs = [60.0, 100.0, 320.0, 390.0, 535.0];
        t::grid(ed, 0, &xs, &[150.0, 172.0, 194.0, 216.0, 238.0]);
        cells(ed, 0, &xs, 156.0, &["No", "Item", "Qty", "Amount"]);
        cells(ed, 0, &xs, 178.0, &["1", "Blue pen", "10", "25,000"]);
        cells(ed, 0, &xs, 200.0, &["2", "Notebook A5", "3", "1,250,000"]);
        cells(ed, 0, &xs, 222.0, &["", "Total", "", "1,275,000"]);
        t::text(ed, 0, 90.0, 280.0, 11.0, "Buyer");
        t::text(ed, 0, 420.0, 280.0, 11.0, "Seller");
    });
}

#[test]
fn table_across_pages_with_header_footer() {
    check("bang-nhieu-trang", 3, true, |ed| {
        let xs = [60.0, 110.0, 380.0, 535.0];
        for p in 0..3 {
            t::text(ed, p, 60.0, 30.0, 9.0, "Example Company - Stock report");
            t::text(ed, p, 280.0, 810.0, 9.0, &format!("Page {} of 3", p + 1));
            let ys: Vec<f32> = (0..5).map(|i| 90.0 + i as f32 * 22.0).collect();
            t::grid(ed, p, &xs, &ys);
            cells(ed, p, &xs, 96.0, &["No", "Product", "Stock"]);
            for i in 0..3 {
                let n = p * 3 + i + 1;
                cells(
                    ed,
                    p,
                    &xs,
                    118.0 + i as f32 * 22.0,
                    &[
                        &n.to_string(),
                        &format!("Item code {n:03}"),
                        &format!("{}", n * 7),
                    ],
                );
            }
        }
    });
}

#[test]
fn framed_form_stays_a_table() {
    check("bieu-mau-khung", 1, false, |ed| {
        let (x0, x1) = (50.0, 545.0);
        let ys = [80.0, 104.0, 150.0, 174.0, 220.0];
        for (i, label) in [(0, "1. IDENTIFICATION"), (2, "2. HAZARDS")] {
            let gray = PdfColor::new(200, 200, 200, 255);
            t::fill_color(ed, 0, [x0, ys[i], x1, ys[i + 1]], gray);
            t::bold(ed, 0, x0 + 6.0, ys[i] + 7.0, 11.0, label);
        }
        t::grid(ed, 0, &[x0, x1], &ys);
        t::text(ed, 0, 56.0, 112.0, 10.0, "Product name: Sample solvent");
        t::text(ed, 0, 56.0, 128.0, 10.0, "Supplier: Example Chemicals");
        t::text(ed, 0, 56.0, 182.0, 10.0, "Flammable liquid and vapour.");
        t::text(ed, 0, 56.0, 198.0, 10.0, "Causes eye irritation.");
    });
}

#[test]
fn borderless_columns_and_merged_header() {
    check("khong-ke-va-gop-o", 1, false, |ed| {
        // bảng không kẻ: cột thẳng hàng
        for (i, row) in [
            ["Code", "Description", "Price"],
            ["A01", "Steel bolt", "1,200"],
            ["A02", "Steel nut", "800"],
            ["A03", "Washer", "150"],
        ]
        .iter()
        .enumerate()
        {
            for (x, v) in [60.0, 180.0, 420.0].iter().zip(row) {
                t::text(ed, 0, *x, 80.0 + i as f32 * 18.0, 11.0, v);
            }
        }
        // bảng kẻ có ô tiêu đề gộp 2 cột
        let xs = [60.0, 220.0, 380.0, 535.0];
        for y in [220.0, 244.0, 268.0, 292.0] {
            let x0 = if y == 244.0 { xs[1] } else { xs[0] };
            t::line(ed, 0, x0, y, xs[3], y);
        }
        for x in [xs[0], xs[1], xs[3]] {
            t::line(ed, 0, x, 220.0, x, 292.0);
        }
        t::line(ed, 0, xs[2], 244.0, xs[2], 292.0);
        cells(ed, 0, &xs, 238.0, &["Lot"]);
        cells(ed, 0, &[xs[1]], 227.0, &["Test result"]);
        cells(ed, 0, &xs[1..], 251.0, &["Purity", "Moisture"]);
        cells(ed, 0, &xs, 275.0, &["L-01", "99.5", "0.2"]);
    });
}

#[test]
fn prose_is_not_turned_into_tables() {
    check("van-ban", 2, false, |ed| {
        t::bold(ed, 0, 72.0, 70.0, 16.0, "Terms of delivery");
        for (i, s) in [
            "The goods are delivered to the warehouse of the buyer with-",
            "in seven working days after the order has been confirmed by",
            "both parties. Any delay must be announced in writing before",
            "the agreed date.",
        ]
        .iter()
        .enumerate()
        {
            t::text(ed, 0, 72.0, 104.0 + i as f32 * 15.0, 11.0, s);
        }
        for (i, s) in ["1. Check the packages.", "2. Sign the delivery note."]
            .iter()
            .enumerate()
        {
            t::text(ed, 0, 90.0, 190.0 + i as f32 * 15.0, 11.0, s);
        }
        t::text(
            ed,
            1,
            72.0,
            70.0,
            11.0,
            "Second page, rotated by ninety degrees.",
        );
        ed.rotate_pages(&[1], true).expect("xoay");
    });
}
