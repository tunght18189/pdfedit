use super::plan::*;
use super::*;

const A4: (f32, f32) = (595.28, 841.89);

fn layout(scaling: Scaling) -> Layout {
    Layout {
        orient: Orient::Auto,
        scaling,
        custom_percent: 50.0,
        center: true,
        offset_mm: [0.0, 0.0],
        duplex: false,
        reverse: false,
    }
}

fn one(w: f32, h: f32, l: &Layout) -> (Sheet, Placed) {
    let s = plan(&[(0, w, h)], &Paper::default(), l).remove(0);
    let p = s.items[0];
    (s, p)
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.05, "{a} != {b}");
}

#[test]
fn scaling_modes() {
    let m = 4.0 * MM;
    // A4 trên A4
    near(one(A4.0, A4.1, &layout(Scaling::Actual)).1.scale, 1.0);
    assert_eq!(one(A4.0, A4.1, &layout(Scaling::ReducePaper)).1.scale, 1.0);
    assert_eq!(one(A4.0, A4.1, &layout(Scaling::FitPaper)).1.scale, 1.0);
    let p = one(A4.0, A4.1, &layout(Scaling::FitMargins)).1;
    near(p.scale, (210.0 - 8.0) / 210.0);
    near(p.x, m);
    // A3 thu về A4
    let (s, p) = one(A4.1, A4.0 * 2.0, &layout(Scaling::ReducePaper));
    near(p.scale, 0.707);
    assert!(!s.overflows(&Paper::default()));
    // A5: chỉ "vừa giấy" mới phóng to
    let a5 = (A4.1 / 2.0, A4.0);
    assert_eq!(one(a5.0, a5.1, &layout(Scaling::ReducePaper)).1.scale, 1.0);
    assert_eq!(
        one(a5.0, a5.1, &layout(Scaling::ReduceMargins)).1.scale,
        1.0
    );
    assert!(one(a5.0, a5.1, &layout(Scaling::FitPaper)).1.scale > 1.4);
    near(one(a5.0, a5.1, &layout(Scaling::Custom)).1.scale, 0.5);
    // A3 ở 100% bị cắt: phải báo
    assert!(
        one(A4.1, A4.0 * 2.0, &layout(Scaling::Actual))
            .0
            .overflows(&Paper::default())
    );
}

#[test]
fn centering_and_offset() {
    let mut l = layout(Scaling::Actual);
    let p = one(100.0, 200.0, &l).1;
    near(p.x + 50.0, 210.0 * MM / 2.0);
    near(p.y + 100.0, 297.0 * MM / 2.0);
    l.center = false;
    l.offset_mm = [10.0, 20.0];
    let p = one(100.0, 200.0, &l).1;
    near(p.x, 10.0 * MM);
    near(p.y, 20.0 * MM);
}

#[test]
fn orientation() {
    let mut l = layout(Scaling::ReducePaper);
    let pages = [(0, A4.0, A4.1), (1, A4.1, A4.0)];
    let s = plan(&pages, &Paper::default(), &l);
    assert_eq!([s[0].landscape, s[1].landscape], [false, true]);
    assert!(!s[1].items[0].rotated && s[1].items[0].scale == 1.0);
    // hai mặt: giữ một hướng giấy, xoay nội dung
    l.duplex = true;
    let s = plan(&pages, &Paper::default(), &l);
    assert!(!s[1].landscape && s[1].items[0].rotated);
    assert_eq!(s[1].items[0].scale, 1.0);
    // ép dọc: không xoay, thu nhỏ trang ngang
    l.orient = Orient::Portrait;
    let s = plan(&pages, &Paper::default(), &l);
    assert!(!s[1].items[0].rotated && s[1].items[0].scale < 0.75);
}

fn order(s: &[Sheet]) -> Vec<Option<usize>> {
    s.iter().map(|s| s.items.first().map(|p| p.page)).collect()
}

#[test]
fn reverse_keeps_duplex_pairs() {
    let pages: Vec<_> = (0..3).map(|i| (i, A4.0, A4.1)).collect();
    let mut l = layout(Scaling::Actual);
    l.reverse = true;
    let s = plan(&pages, &Paper::default(), &l);
    assert_eq!(order(&s), [Some(2), Some(1), Some(0)]);
    l.duplex = true;
    let s = plan(&pages, &Paper::default(), &l);
    assert_eq!(order(&s), [Some(2), None, Some(0), Some(1)]);
}

#[test]
fn copies_order() {
    let pages: Vec<_> = (0..3).map(|i| (i, A4.0, A4.1)).collect();
    let s = plan(&pages, &Paper::default(), &layout(Scaling::Actual));
    let o = |c, d| order(&repeat(s.clone(), 2, c, d));
    let (a, b, c) = (Some(0), Some(1), Some(2));
    assert_eq!(o(true, false), [a, b, c, a, b, c]);
    assert_eq!(o(false, false), [a, a, b, b, c, c]);
    assert_eq!(o(true, true), [a, b, c, None, a, b, c, None]);
    assert_eq!(o(false, true), [a, b, a, b, c, None, c, None]);
    assert_eq!(paper_count(3, true), 2);
}

#[test]
fn odd_even_use_page_numbers() {
    let p = [1, 2, 3, 4];
    assert_eq!(subset(&p, Subset::Odd), [2, 4]); // trang 3, 5
    assert_eq!(subset(&p, Subset::Even), [1, 3]); // trang 2, 4
}

#[test]
fn permissions_and_old_settings() {
    assert_eq!(permission_from_bits(0xffff_ffff), Permission::Full);
    assert_eq!(permission_from_bits(!(1 << 11)), Permission::LowQuality);
    assert_eq!(permission_from_bits(!(1 << 2)), Permission::Denied);
    let s: PrintSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(s, PrintSettings::default());
}

#[test]
fn bands_cover_printable_part_only() {
    let p = one(A4.0, A4.1, &layout(Scaling::Actual)).1;
    let a = Paper::default().portrait;
    let (full, [x0, y0, x1, y1]) = render::visible_px(&p, &a, 300.0).unwrap();
    assert!((full.0 - 2480).abs() <= 1 && (full.1 - 3508).abs() <= 1);
    // lề 4 mm = 47 px ở 300 dpi
    assert!((46..=48).contains(&x0) && (46..=48).contains(&y0));
    assert!((full.0 - x1 - 47).abs() <= 2 && (full.1 - y1 - 47).abs() <= 2);
    // A0 ở 600 dpi: mỗi dải vẫn dưới 50 MB
    assert!(band_bytes(19866) < 50 << 20);
}

fn band_bytes(w: i32) -> i64 {
    render::band_rows(w) as i64 * w as i64 * 3
}

/// In thật ra "Microsoft Print to PDF" rồi đo lại: khổ giấy, số trang, và khoảng cách 100 mm.
/// `cargo test print_to_virtual -- --ignored`
#[cfg(windows)]
#[test]
#[ignore = "cần máy in ảo Microsoft Print to PDF"]
fn print_to_virtual_printer_keeps_true_size() {
    use pdfium_render::prelude::*;
    let pdfium = crate::engine::init_pdfium().unwrap();
    let mut doc = pdfium.create_new_pdf().unwrap();
    let black = PdfColor::new(0, 0, 0, 255);
    // mỗi trang: khung đen 100×100 mm, góc dưới-trái cách mép 50 mm
    for (w, h) in [(210.0, 297.0), (297.0, 210.0)] {
        let size = PdfPagePaperSize::Custom(PdfPoints::new(w * MM), PdfPoints::new(h * MM));
        let mut page = doc.pages_mut().create_page_at_end(size).unwrap();
        let r = PdfRect::new_from_values(50.0 * MM, 50.0 * MM, 150.0 * MM, 150.0 * MM);
        page.objects_mut()
            .create_path_object_rect(r, None, None, Some(black))
            .unwrap();
    }
    let device = Device {
        printer: "Microsoft Print to PDF".into(),
        paper: Some(9), // A4
        ..Default::default()
    };
    let info = gdi::info(&device).unwrap();
    near(info.metrics.portrait.w / MM, 210.0);
    near(info.metrics.landscape.w / MM, 297.0);
    let pages = [(0, 210.0 * MM, 297.0 * MM), (1, 297.0 * MM, 210.0 * MM)];
    let out = std::env::temp_dir().join(format!("pdfedit-print-{}.pdf", std::process::id()));
    let job = Job {
        title: "PdfEdit test".into(),
        device,
        sheets: plan(&pages, &info.metrics, &layout(Scaling::Actual)),
        copies: 2,
        collate: true,
        content: Content::All,
        dpi: 300,
        output: Some(out.clone()),
    };
    assert!(gdi::print(&doc, &job, |_, _| true).unwrap());
    // spooler ghi file sau khi EndDoc trả về
    let mut res = None;
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        res = std::fs::read(&out)
            .ok()
            .and_then(|b| pdfium.load_pdf_from_byte_vec(b, None).ok());
        if res.is_some() {
            break;
        }
    }
    let res = res.expect("không có file kết quả");
    assert_eq!(res.pages().len(), 4, "2 trang × 2 bản");
    for (i, (w, h)) in [(210.0, 297.0), (297.0, 210.0)].into_iter().enumerate() {
        let p = res.pages().get(i as i32).unwrap();
        assert!((p.width().value / MM - w).abs() < 0.5, "{:?}", p.width());
        let k = 10.0; // 10 px/mm
        let cfg = PdfRenderConfig::new().set_fixed_size((w * k) as i32, (h * k) as i32);
        let img = p.render_with_config(&cfg).unwrap().as_image().unwrap();
        let img = img.to_luma8();
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, c) in img.enumerate_pixels() {
            if c.0[0] < 128 {
                (x0, y0) = (x0.min(x), y0.min(y));
                (x1, y1) = (x1.max(x + 1), y1.max(y + 1));
            }
        }
        let mm = |v: u32| v as f32 / k;
        println!(
            "trang {i}: x {}..{} y {}..{} mm",
            mm(x0),
            mm(x1),
            mm(y0),
            mm(y1)
        );
        for (got, want) in [
            (mm(x0), 50.0),
            (mm(x1), 150.0),
            (mm(y0), h - 150.0),
            (mm(y1), h - 50.0),
        ] {
            assert!((got - want).abs() < 0.5, "{got} mm, cần {want} mm");
        }
    }
    let _ = std::fs::remove_file(&out);
}

/// PDF có mật khẩu: bản gửi đi in mở được không cần mật khẩu. "Chỉ tài liệu" bỏ chú thích ở bản in
/// mà không đụng tài liệu đang mở.
#[test]
fn encrypted_copy_and_document_only() {
    use crate::engine::{AnnotKind, AnnotSpec, Editor, init_pdfium};
    let Ok(pdfium) = init_pdfium() else {
        eprintln!("bỏ qua: không nạp được PDFium");
        return;
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/encrypted-rc4.pdf");
    let mut ed = Editor::open_with_password(pdfium, &path, Some("abc123")).unwrap();
    let g = ed.geom(0).unwrap();
    let mut a = AnnotSpec::new(AnnotKind::Rect, AnnotKind::Rect.default_style());
    a.pts = vec![[10.0, 10.0], [g.disp_w - 10.0, g.disp_h - 10.0]];
    a.style.fill = Some([255, 0, 0]);
    a.style.opacity = 1.0;
    ed.add_annot(0, &a).unwrap();

    let red = |img: image::RgbaImage| {
        img.pixels()
            .filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60)
            .count()
    };
    let shot = |c, gray| red(render::preview(&ed, 0, 200, 200, c, gray).unwrap());
    assert!(shot(Content::All, false) > 10_000);
    assert_eq!(shot(Content::All, true), 0, "thang xám");
    assert_eq!(shot(Content::DocOnly, false), 0);
    assert_eq!(ed.annots(0).unwrap().len(), 1, "tài liệu gốc giữ nguyên");

    let bytes = document_bytes(&ed).unwrap();
    let copy = pdfium.load_pdf_from_byte_vec(bytes, None).unwrap();
    assert_eq!(copy.pages().len(), 1);
    let v = render::View {
        full: (200, 200),
        x: 0,
        y: 100,
        w: 200,
        h: 20,
        rotated: false,
        gray: false,
    };
    // chú thích chưa lưu cũng có trên bản in
    let band = render::RawPage::open(&copy, 0).unwrap().render(&v).unwrap();
    assert_eq!(&band.data[band.stride * 10 + 300..][..3], [0, 0, 255]);
}
