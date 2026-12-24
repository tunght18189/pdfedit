use super::plan::*;
use super::*;

const A4: (f32, f32) = (595.28, 841.89);

fn layout(scaling: Scaling) -> Layout {
    Layout {
        stamp: Stamp::default(),
        summary: None,
        total: 9,
        region: None,
        arrange: Arrange::default(),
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
    let s = plan(&[(0, w, h)], &Papers::default(), l).remove(0);
    let p = s.items[0];
    (s, p)
}

fn main_only(main: Paper) -> Papers {
    Papers { main, auto: vec![] }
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
    assert!(!s.overflows(&Papers::default()));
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
            .overflows(&Papers::default())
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
    let s = plan(&pages, &Papers::default(), &l);
    assert_eq!([s[0].landscape, s[1].landscape], [false, true]);
    assert!(s[1].items[0].turn == 0 && s[1].items[0].scale == 1.0);
    // hai mặt: giữ một hướng giấy, xoay nội dung
    l.duplex = true;
    let s = plan(&pages, &Papers::default(), &l);
    assert!(!s[1].landscape && s[1].items[0].turn == 1);
    assert_eq!(s[1].items[0].scale, 1.0);
    // ép dọc: không xoay, thu nhỏ trang ngang
    l.orient = Orient::Portrait;
    let s = plan(&pages, &Papers::default(), &l);
    assert!(s[1].items[0].turn == 0 && s[1].items[0].scale < 0.75);
}

fn order(s: &[Sheet]) -> Vec<Option<usize>> {
    s.iter().map(|s| s.items.first().map(|p| p.page)).collect()
}

#[test]
fn reverse_keeps_duplex_pairs() {
    let pages: Vec<_> = (0..3).map(|i| (i, A4.0, A4.1)).collect();
    let mut l = layout(Scaling::Actual);
    l.reverse = true;
    let s = plan(&pages, &Papers::default(), &l);
    assert_eq!(order(&s), [Some(2), Some(1), Some(0)]);
    l.duplex = true;
    let s = plan(&pages, &Papers::default(), &l);
    assert_eq!(order(&s), [Some(2), None, Some(0), Some(1)]);
}

#[test]
fn copies_order() {
    let pages: Vec<_> = (0..3).map(|i| (i, A4.0, A4.1)).collect();
    let s = plan(&pages, &Papers::default(), &layout(Scaling::Actual));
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
    let info = gdi::info(&device, &[]).unwrap();
    near(info.metrics.portrait.w / MM, 210.0);
    near(info.metrics.landscape.w / MM, 297.0);
    let pages = [(0, 210.0 * MM, 297.0 * MM), (1, 297.0 * MM, 210.0 * MM)];
    let out = std::env::temp_dir().join(format!("pdfedit-print-{}.pdf", std::process::id()));
    let job = Job {
        title: "PdfEdit test".into(),
        device,
        sheets: plan(&pages, &main_only(info.metrics), &layout(Scaling::Actual)),
        copies: 2,
        collate: true,
        content: Content::All,
        dim: 0,
        watermark: None,
        dpi: 300,
        vector: false,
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
    let shot = |content, gray| {
        let look = Look {
            content,
            dim: 0,
            gray,
        };
        red(render::preview(&ed, 0, 200, 200, &look).unwrap())
    };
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
        turn: 0,
        gray: false,
    };
    // chú thích chưa lưu cũng có trên bản in
    let band = render::RawPage::open(&copy, 0).unwrap().render(&v).unwrap();
    assert_eq!(&band.data[band.stride * 10 + 300..][..3], [0, 0, 255]);
}

fn mode(mode: Mode) -> Layout {
    let mut l = layout(Scaling::ReducePaper);
    l.arrange.mode = mode;
    l
}

fn a4s(n: usize) -> Vec<Src> {
    (0..n).map(|i| (i, A4.0, A4.1)).collect()
}

/// Mọi trang nằm trong vùng in được và không đè nhau.
fn assert_tidy(sheets: &[Sheet], papers: &Papers) {
    for s in sheets {
        let a = papers.get(s.paper).area(s.landscape);
        for (i, p) in s.items.iter().enumerate() {
            assert!(p.x >= a.left - 0.1 && p.y >= a.top - 0.1, "{p:?}");
            assert!(p.x + p.w <= a.w - a.right + 0.1, "{p:?}");
            assert!(p.y + p.h <= a.h - a.bottom + 0.1, "{p:?}");
            for q in &s.items[i + 1..] {
                let apart = p.x + p.w <= q.x + 0.1
                    || q.x + q.w <= p.x + 0.1
                    || p.y + p.h <= q.y + 0.1
                    || q.y + q.h <= p.y + 0.1;
                assert!(apart, "{p:?} đè {q:?}");
            }
        }
    }
}

#[test]
fn n_up_grids_and_order() {
    let papers = Papers::default();
    let mut l = mode(Mode::NUp);
    // 2 trang A4 dọc: tờ ngang, cạnh nhau, khoảng 70%
    let s = plan(&a4s(5), &papers, &l);
    assert_eq!(
        s.iter().map(|s| s.items.len()).collect::<Vec<_>>(),
        [2, 2, 1]
    );
    assert!(s[0].landscape && s[0].items[0].x < s[0].items[1].x);
    assert!((0.62..0.71).contains(&s[0].items[0].scale));
    assert_eq!(s[0].marks.len(), 8);
    // 2 trang ngang: tờ dọc, chồng nhau
    let s = plan(&[(0, A4.1, A4.0), (1, A4.1, A4.0)], &papers, &l);
    assert!(!s[0].landscape && s[0].items[0].y < s[0].items[1].y);
    // trang lẻ hướng được xoay
    let s = plan(&[(0, A4.0, A4.1), (1, A4.1, A4.0)], &papers, &l);
    assert_eq!([s[0].items[0].turn, s[0].items[1].turn], [0, 1]);
    for n in [2, 4, 6, 9, 16] {
        l.arrange.per_sheet = n;
        let s = plan(&a4s(16), &papers, &l);
        assert_eq!(s.len(), 16usize.div_ceil(n as usize));
        assert_tidy(&s, &papers);
    }
    // lưới tự nhập 3 cột × 2 hàng, bốn thứ tự: (cột, hàng) của trang thứ hai
    l.arrange.per_sheet = 0;
    l.arrange.grid = [3, 2];
    for (order, first, second) in [
        (Order::Across, (0, 0), (1, 0)),
        (Order::AcrossRight, (2, 0), (1, 0)),
        (Order::Down, (0, 0), (0, 1)),
        (Order::DownRight, (2, 0), (2, 1)),
    ] {
        l.arrange.order = order;
        let s = plan(&a4s(6), &papers, &l).remove(0);
        assert_tidy(std::slice::from_ref(&s), &papers);
        let a = papers.main.area(s.landscape);
        let at = |i: usize| {
            let p = &s.items[i];
            let (cx, cy) = (p.x + p.w / 2.0, p.y + p.h / 2.0);
            ((cx / a.w * 3.0) as i32, (cy / a.h * 2.0) as i32)
        };
        assert_eq!((at(0), at(1)), (first, second), "{order:?}");
    }
    // khe quá lớn vẫn ra kích thước hợp lệ
    l.arrange.gap_mm = 500.0;
    assert_tidy(&plan(&a4s(6), &papers, &l), &papers);
}

/// Gấp xấp giấy lại rồi lật từng trang: phải ra đúng thứ tự 1, 2, 3…
fn read_booklet(sheets: &[Sheet], w: f32, right_binding: bool) -> Vec<Option<usize>> {
    let half = |s: &Sheet, right: bool| {
        s.items
            .iter()
            .find(|p| (p.x + p.w / 2.0 > w / 2.0) == right)
            .map(|p| p.page)
    };
    // nửa "đi trước": nửa phải của mặt trước nếu gáy trái
    let lead = !right_binding;
    let mut out = vec![];
    for s in sheets.chunks(2) {
        out.push(half(&s[0], lead));
        out.push(half(&s[1], !lead));
    }
    for s in sheets.chunks(2).rev() {
        out.push(half(&s[1], lead));
        out.push(half(&s[0], !lead));
    }
    out
}

#[test]
fn booklet_reads_in_order() {
    let papers = Papers::default();
    for right in [false, true] {
        for (n, sides) in [(1, 2), (4, 2), (5, 4), (8, 4), (17, 10)] {
            let mut l = mode(Mode::Booklet);
            l.arrange.right_binding = right;
            let s = plan(&a4s(n), &papers, &l);
            assert_eq!(s.len(), sides);
            assert!(s.iter().all(|s| s.landscape));
            assert_tidy(&s, &papers);
            let want: Vec<_> = (0..sides * 2).map(|i| (i < n).then_some(i)).collect();
            assert_eq!(read_booklet(&s, 297.0 * MM, right), want);
            // đảo thứ tự: đảo tờ, giữ cặp mặt trước / sau
            l.reverse = true;
            let r = plan(&a4s(n), &papers, &l);
            assert_eq!(r[..2], s[sides - 2..]);
        }
    }
}

#[test]
fn tiles_cover_page_with_overlap() {
    let papers = Papers::default();
    let mut l = mode(Mode::Tile);
    let (w, h) = (841.0 * MM, 594.0 * MM); // A1 ngang
    let s = plan(&[(2, w, h)], &papers, &l);
    assert!(s.len() >= 8, "{}", s.len());
    // phần trang mà mỗi tờ in ra
    let parts: Vec<[f32; 4]> = s
        .iter()
        .map(|s| {
            let (p, c) = (&s.items[0], s.items[0].clip.unwrap());
            assert_eq!((p.scale, p.w, p.h), (1.0, w, h));
            assert!(!s.overflows(&papers));
            [c[0] - p.x, c[1] - p.y, c[2] - p.x, c[3] - p.y]
        })
        .collect();
    // mọi điểm của trang đều có mặt trên ít nhất một tờ
    for i in 0..=100 {
        for j in 0..=100 {
            let (x, y) = (w * i as f32 / 100.0, h * j as f32 / 100.0);
            let hit = |r: &[f32; 4]| {
                x >= r[0] - 1.0 && x <= r[2] + 1.0 && y >= r[1] - 1.0 && y <= r[3] + 1.0
            };
            assert!(parts.iter().any(hit), "sót {x} {y}");
        }
    }
    near(parts[0][2] - parts[1][0], 10.0 * MM);
    // vạch cắt bên phải tờ 1 trùng vạch bên trái tờ 2 trên trang
    let seam = |s: &Sheet, last: bool| {
        let mut v = s.marks.iter().filter_map(|m| match m {
            Mark::Line([x0, _, x1, _]) if x0 == x1 => Some(x0 - s.items[0].x),
            _ => None,
        });
        if last { v.next_back() } else { v.next() }
    };
    near(seam(&s[0], true).unwrap(), seam(&s[1], false).unwrap());
    let Some(Mark::Text(Text { text, .. })) = s[1].marks.last() else {
        panic!("thiếu nhãn")
    };
    assert!(text.starts_with("3 · A2 / "), "{text}");
    // trang A4 vừa một tờ: không chia, trừ khi tắt lựa chọn
    let s = plan(&a4s(1), &papers, &l);
    assert_eq!((s.len(), s[0].items[0].clip), (1, None));
    l.arrange.tile_large_only = false;
    assert!(plan(&a4s(1), &papers, &l).len() > 1);
    // không chồng mép, phóng 400%
    l.arrange.overlap_mm = 0.0;
    l.arrange.tile_percent = 400.0;
    assert!(plan(&a4s(1), &papers, &l).len() >= 16);
}

fn paper_mm(w: f32, h: f32) -> Paper {
    let a = |w: f32, h: f32| Area {
        w: w * MM,
        h: h * MM,
        left: 12.0,
        top: 12.0,
        right: 12.0,
        bottom: 12.0,
    };
    Paper {
        portrait: a(w, h),
        landscape: a(h, w),
    }
}

#[test]
fn auto_paper_follows_page_size() {
    let mut papers = Papers {
        main: Paper::default(),
        auto: vec![(8, paper_mm(297.0, 420.0)), (1, paper_mm(215.9, 279.4))],
    };
    let a3 = (1, 420.0 * MM, 297.0 * MM); // A3 ngang
    let odd = (2, 500.0, 500.0);
    let pages = [(0, A4.0, A4.1), a3, odd, (3, A4.0, A4.1)];
    let mut l = layout(Scaling::ReducePaper);
    let s = plan(&pages, &papers, &l);
    let ids: Vec<_> = s.iter().map(|s| s.paper).collect();
    assert_eq!(ids, [None, Some(8), None, None]);
    assert!(s[1].landscape && s[1].items[0].scale == 1.0);
    // hai mặt: tờ không được có hai khổ
    l.duplex = true;
    let s = plan(&pages, &papers, &l);
    assert!(s.chunks(2).all(|p| p.len() < 2 || p[0].paper == p[1].paper));
    assert_eq!(order(&s), [Some(0), None, Some(1), None, Some(2), Some(3)]);
    // cùng khổ, nhiều mã: lấy mã chuẩn
    papers.auto = vec![(10, paper_mm(297.0, 420.0)), (8, paper_mm(297.0, 420.0))];
    let sizes = papers
        .auto
        .iter()
        .map(|x| (x.0, x.1.portrait.w, x.1.portrait.h));
    assert_eq!(match_size(sizes, &papers.main, a3.1, a3.2), Some(8));
}

#[test]
fn manual_duplex_splits_sides() {
    let papers = Papers::default();
    let mut l = layout(Scaling::Actual);
    l.duplex = true;
    let s = plan(&a4s(3), &papers, &l);
    let (f, b) = split_manual(s.clone(), 1, true);
    assert_eq!(order(&f), [Some(0), Some(2)]);
    assert_eq!(order(&b), [Some(1), None]);
    let (f, b) = split_manual(s, 2, true);
    assert_eq!(order(&f), [Some(0), Some(2), Some(0), Some(2)]);
    assert_eq!(order(&b), [Some(1), None, Some(1), None]);
    assert_eq!(
        order(&arrange_back(&b, true, false, &papers)),
        [None, Some(1), None, Some(1)]
    );
    // ngược đầu: trang lệch góc trên-trái chuyển sang góc dưới-phải; xoay hai lần về như cũ
    l.center = false;
    let s = plan(&[(0, 100.0, 200.0)], &papers, &l);
    let t = arrange_back(&s, false, true, &papers);
    let p = t[0].items[0];
    near(p.x + p.w, 210.0 * MM);
    near(p.y + p.h, 297.0 * MM);
    assert_eq!(p.turn, 2);
    let u = arrange_back(&t, false, true, &papers);
    near(u[0].items[0].x, s[0].items[0].x);
    assert_eq!(u[0].items[0].turn, 0);
}

#[test]
fn page_shape_filter() {
    assert!(Shape::Portrait.keeps(1.0, 2.0) && !Shape::Portrait.keeps(2.0, 1.0));
    assert!(Shape::Landscape.keeps(2.0, 1.0) && !Shape::Landscape.keeps(1.0, 1.0));
}

/// In thật ra máy in ảo các bố cục của 9b rồi đo lại.
#[cfg(windows)]
#[test]
#[ignore = "cần máy in ảo Microsoft Print to PDF"]
fn print_layouts_to_virtual_printer() {
    use pdfium_render::prelude::*;
    let pdfium = crate::engine::init_pdfium().unwrap();
    let mut doc = pdfium.create_new_pdf().unwrap();
    let black = PdfColor::new(0, 0, 0, 255);
    // trang 0: A3 ngang, khung đen x 250..350, y 120..220 mm từ trên xuống (vắt qua cả bốn tờ A4)
    // trang 1: A4 dọc, khung đen 100 mm cách trái 50 mm, trên 50 mm
    for (w, h, x, y) in [(420.0, 297.0, 250.0, 120.0), (210.0, 297.0, 50.0, 50.0)] {
        let size = PdfPagePaperSize::Custom(PdfPoints::new(w * MM), PdfPoints::new(h * MM));
        let mut page = doc.pages_mut().create_page_at_end(size).unwrap();
        let (b, t) = ((h - y - 100.0) * MM, (h - y) * MM);
        let r = PdfRect::new_from_values(b, x * MM, t, (x + 100.0) * MM);
        page.objects_mut()
            .create_path_object_rect(r, None, None, Some(black))
            .unwrap();
    }
    let device = Device {
        printer: "Microsoft Print to PDF".into(),
        paper: Some(9),
        ..Default::default()
    };
    let info = gdi::info(&device, &[8]).unwrap();
    let a3 = info.sizes.iter().find(|x| x.0 == 8).expect("A3");
    near(a3.1 / MM, 297.0);
    let papers = Papers {
        main: info.metrics,
        auto: info.extra.clone(),
    };
    let src = [(0, 420.0 * MM, 297.0 * MM), (1, 210.0 * MM, 297.0 * MM)];
    // chia tờ (3 mặt), rồi khổ tự động (2 mặt), rồi trang A4 xoay 180°
    let tiles = plan(&src[..1], &papers, &mode(Mode::Tile));
    let nt = tiles.len();
    let normal = plan(&src, &papers, &layout(Scaling::Actual));
    let turned = arrange_back(&normal[1..], false, true, &papers);
    let sheets = [tiles.clone(), normal, turned].concat();
    let out = std::env::temp_dir().join(format!("pdfedit-print-b-{}.pdf", std::process::id()));
    let job = Job {
        title: "PdfEdit test".into(),
        device,
        sheets: sheets.clone(),
        copies: 1,
        collate: true,
        content: Content::All,
        dim: 0,
        watermark: None,
        dpi: 300,
        vector: false,
        output: Some(out.clone()),
    };
    assert!(gdi::print(&doc, &job, |_, _| true).unwrap());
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
    assert_eq!(res.pages().len() as usize, sheets.len());
    // khung đen (bỏ qua vạch cắt / nhãn mảnh: chỉ tính cột, hàng có nhiều pixel đen)
    let measure = |i: usize| {
        let p = res.pages().get(i as i32).unwrap();
        let (w, h) = (p.width().value / MM, p.height().value / MM);
        let k = 10.0;
        let cfg = PdfRenderConfig::new().set_fixed_size((w * k) as i32, (h * k) as i32);
        let img = p.render_with_config(&cfg).unwrap().as_image().unwrap();
        let img = img.to_luma8();
        let dark = |x: u32, y: u32| (img.get_pixel(x, y).0[0] < 128) as u32;
        let cols: Vec<u32> = (0..img.width())
            .filter(|&x| (0..img.height()).map(|y| dark(x, y)).sum::<u32>() > 150)
            .collect();
        let rows: Vec<u32> = (0..img.height())
            .filter(|&y| (0..img.width()).map(|x| dark(x, y)).sum::<u32>() > 150)
            .collect();
        let span = |v: &[u32]| match (v.first(), v.last()) {
            (Some(a), Some(b)) => [*a as f32 / k, (*b + 1) as f32 / k],
            _ => [0.0, 0.0],
        };
        ((w, h), span(&cols), span(&rows))
    };
    let ok = |a: f32, b: f32| assert!((a - b).abs() < 0.5, "{a} mm, cần {b} mm");
    for (i, s) in tiles.iter().enumerate() {
        let (_, x, y) = measure(i);
        let (p, c) = (&s.items[0], s.items[0].clip.unwrap());
        println!("tờ {i}: {x:?} {y:?} {:?}", s.marks.last());
        ok(x[0], (p.x / MM + 250.0).max(c[0] / MM));
        ok(x[1], (p.x / MM + 350.0).min(c[2] / MM));
        ok(y[0], (p.y / MM + 120.0).max(c[1] / MM));
        ok(y[1], (p.y / MM + 220.0).min(c[3] / MM));
    }
    assert_eq!(nt, 4);
    let (size, x, y) = measure(nt);
    println!("A3: {size:?} {x:?} {y:?}");
    ok(size.0, 420.0);
    ok(x[0], 250.0);
    ok(y[1], 220.0);
    let (size, x, y) = measure(nt + 1);
    ok(size.0, 210.0);
    ok(x[0], 50.0);
    ok(y[0], 50.0);
    let (_, x, y) = measure(nt + 2);
    ok(x[1], 160.0);
    ok(y[1], 297.0 - 50.0);
    if std::env::var_os("PDFEDIT_KEEP").is_some() {
        println!("giữ {}", out.display());
    } else {
        let _ = std::fs::remove_file(&out);
    }
}

fn texts(s: &Sheet) -> Vec<&Text> {
    s.marks
        .iter()
        .filter_map(|m| match m {
            Mark::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

#[test]
fn region_shows_only_part_of_page() {
    let papers = Papers::default();
    // vùng 100×50 pt, bắt đầu ở (200, 300)
    let region = [200.0, 300.0, 300.0, 350.0];
    for m in [Mode::Normal, Mode::NUp, Mode::Booklet, Mode::Tile] {
        let mut l = mode(m);
        l.scaling = Scaling::Actual;
        l.region = Some(region);
        let s = plan(&a4s(1), &papers, &l);
        let (p, k) = (s[0].items[0], s[0].items[0].scale);
        let c = p.clip.unwrap();
        near((c[2] - c[0]) / k, 100.0);
        near((c[3] - c[1]) / k, 50.0);
        near((c[0] - p.x) / k, 200.0);
        near((c[1] - p.y) / k, 300.0);
        near(p.w / k, A4.0);
        assert!(!s[0].overflows(&papers));
    }
    // nội dung xoay 90°: (px, py) -> (h - py, px)
    let mut l = layout(Scaling::Actual);
    l.duplex = true;
    l.region = Some([0.0, 0.0, 100.0, 50.0]);
    let pages = [(0, 90.0, 400.0), (1, A4.0, A4.1)];
    let s = plan(&pages, &papers, &l); // trang 0 cắt còn 90×50 (ngang), trang 1 là 100×50
    assert_eq!([s[0].items[0].turn, s[1].items[0].turn], [0, 0]);
    let pages = [(0, 40.0, 400.0), (1, A4.0, A4.1)];
    let p = plan(&pages, &papers, &l)[1].items[0]; // trang đầu dọc: trang 1 phải xoay
    assert_eq!(p.turn, 1);
    let c = p.clip.unwrap();
    near(c[2] - c[0], 50.0);
    near(c[3] - c[1], 100.0);
    near(p.x + p.w, c[2]); // góc trên-trái của trang nằm ở góc trên-phải
    near(p.y, c[1]);
    // vùng lớn hơn giấy ở 100% phải báo bị cắt; vùng nằm ngoài trang thì bỏ trang
    l.region = Some([0.0, 0.0, 880.0, 100.0]);
    assert!(plan(&[(0, 900.0, 900.0)], &papers, &l)[0].overflows(&papers));
    l.region = Some([700.0, 0.0, 800.0, 100.0]);
    assert_eq!(
        plan(&[(0, 900.0, 900.0), (1, A4.0, A4.1)], &papers, &l).len(),
        1
    );
}

#[test]
fn header_footer_text_and_space() {
    let papers = Papers::default();
    let mut l = layout(Scaling::ReducePaper);
    l.total = 12;
    l.stamp.on = true;
    l.stamp.cells[0][2] = "tờ {tờ}/{số tờ} {lạ}".into();
    let s = plan(&a4s(3), &papers, &l);
    let t = texts(&s[1]);
    assert_eq!(t[0].text, "tờ 2/3 {lạ}");
    assert_eq!((t[0].align, t[1].align), (Align::Right, Align::Center));
    assert_eq!(t[1].text, "2/12");
    // trang được thu nhỏ để không nằm dưới chữ
    let p = s[1].items[0];
    assert!(p.scale < 1.0);
    assert!(p.y >= t[0].at[1] + t[0].size && p.y + p.h <= t[1].at[1]);
    l.stamp.reserve = false;
    assert_eq!(plan(&a4s(3), &papers, &l)[1].items[0].scale, 1.0);
    l.stamp.reserve = true;
    // nhiều trang / tờ: dải số trang; các bố cục khác không đè chữ
    l.arrange.mode = Mode::NUp;
    assert_eq!(texts(&plan(&a4s(3), &papers, &l)[0])[1].text, "1–2/12");
    for m in [Mode::NUp, Mode::Booklet, Mode::Tile] {
        l.arrange.mode = m;
        l.arrange.tile_percent = 200.0;
        for s in plan(&a4s(5), &papers, &l) {
            let a = papers.main.area(s.landscape);
            for (p, t) in s
                .items
                .iter()
                .flat_map(|p| texts(&s).into_iter().map(move |t| (p, t)))
            {
                let v = visible_box(p, a);
                assert!(
                    t.at[1] + t.size <= v[1] + 0.1 || t.at[1] >= v[3] - 0.1,
                    "{m:?} {t:?} {v:?}"
                );
            }
        }
    }
    // sách nhỏ: mỗi nửa tờ một số trang, mặt trắng thì không có
    l.arrange.mode = Mode::Booklet;
    l.stamp.cells[0][2].clear();
    let s = plan(&a4s(5), &papers, &l);
    let all: Vec<Vec<&str>> = s
        .iter()
        .map(|s| texts(s).iter().map(|t| t.text.as_str()).collect())
        .collect();
    assert_eq!(
        all,
        [
            vec!["1/12"],
            vec!["2/12"],
            vec!["3/12"],
            vec!["4/12", "5/12"]
        ]
    );
    // xoay 180° thì chữ xoay theo
    let r = arrange_back(&s, false, true, &papers);
    assert_eq!(texts(&r[0])[0].turn, 2);
}

#[test]
fn watermark_fits_its_box() {
    let mut w = Watermark {
        percent: 100.0,
        ..Default::default()
    };
    for angle in [0.0, 45.0, 90.0, -30.0] {
        w.angle = angle;
        for unit in [0.6, 4.0, 20.0] {
            let s = w.font_size(500.0, 700.0, unit);
            let (sin, cos) = f32::to_radians(angle).sin_cos();
            let bw = s * (unit * cos.abs() + sin.abs());
            let bh = s * (unit * sin.abs() + cos.abs());
            assert!(bw <= 500.5 && bh <= 700.5 && (bw > 499.0 || bh > 699.0));
        }
    }
    let mut band = render::Band {
        w: 2,
        h: 1,
        stride: 8,
        data: vec![255; 8],
    };
    render::blend_mask(
        &mut band,
        &[0, 0, 0, 255, 255, 255, 0, 0],
        [255, 0, 0],
        50.0,
    );
    assert_eq!(band.data[3..6], [255; 3]);
    assert!((126..=129).contains(&band.data[0]) && band.data[2] == 255);
}

/// Chỉ chú thích / làm mờ nội dung: đo màu trên ảnh, và tài liệu gốc không đổi.
#[test]
fn markups_only_and_dim() {
    use crate::engine::{AnnotKind, AnnotSpec, Editor, init_pdfium};
    use pdfium_render::prelude::*;
    let Ok(pdfium) = init_pdfium() else {
        eprintln!("bỏ qua: không nạp được PDFium");
        return;
    };
    // nội dung: khối đen nửa trên; chú thích: khối đỏ nửa dưới
    let mut doc = pdfium.create_new_pdf().unwrap();
    let size = PdfPagePaperSize::Custom(PdfPoints::new(200.0), PdfPoints::new(200.0));
    let mut page = doc.pages_mut().create_page_at_end(size).unwrap();
    let r = PdfRect::new_from_values(110.0, 10.0, 190.0, 190.0);
    page.objects_mut()
        .create_path_object_rect(r, None, None, Some(PdfColor::new(0, 0, 0, 255)))
        .unwrap();
    drop(page);
    let path = std::env::temp_dir().join(format!("pdfedit-look-{}.pdf", std::process::id()));
    doc.save_to_file(&path).unwrap();
    let mut ed = Editor::open(pdfium, &path).unwrap();
    let _ = std::fs::remove_file(&path);
    let mut a = AnnotSpec::new(AnnotKind::Rect, AnnotKind::Rect.default_style());
    a.pts = vec![[10.0, 10.0], [190.0, 90.0]]; // toạ độ trang, gốc dưới-trái
    a.style.fill = Some([255, 0, 0]);
    a.style.opacity = 1.0;
    ed.add_annot(0, &a).unwrap();
    let shot = |content, dim| {
        let look = Look {
            content,
            dim,
            gray: false,
        };
        let i = render::preview(&ed, 0, 200, 200, &look).unwrap();
        (i.get_pixel(100, 50).0, i.get_pixel(100, 150).0)
    };
    let (black, red, white) = ([0, 0, 0, 255], [255, 0, 0, 255], [255; 4]);
    assert_eq!(shot(Content::All, 0), (black, red));
    assert_eq!(shot(Content::MarkupsOnly, 0), (white, red));
    assert_eq!(shot(Content::DocOnly, 0), (black, white));
    let (c, m) = shot(Content::All, 60);
    assert!((150..=156).contains(&c[0]), "{c:?}");
    assert_eq!(m, red);
    assert_eq!(
        shot(Content::All, 0),
        (black, red),
        "tài liệu gốc giữ nguyên"
    );
}

/// Vùng in, chữ chìm, đầu / chân trang: in ra máy in ảo, đo vị trí, lưu ảnh nếu PDFEDIT_KEEP.
#[cfg(windows)]
#[test]
#[ignore = "cần máy in ảo Microsoft Print to PDF"]
fn print_region_and_watermark_to_virtual_printer() {
    use pdfium_render::prelude::*;
    let pdfium = crate::engine::init_pdfium().unwrap();
    let mut doc = pdfium.create_new_pdf().unwrap();
    let size = PdfPagePaperSize::Custom(PdfPoints::new(210.0 * MM), PdfPoints::new(297.0 * MM));
    let mut page = doc.pages_mut().create_page_at_end(size).unwrap();
    // khung xanh 50×50 mm, cách trái 100, trên 100
    let r = PdfRect::new_from_values(147.0 * MM, 100.0 * MM, 197.0 * MM, 150.0 * MM);
    page.objects_mut()
        .create_path_object_rect(r, None, None, Some(PdfColor::new(0, 0, 255, 255)))
        .unwrap();
    drop(page);
    let device = Device {
        printer: "Microsoft Print to PDF".into(),
        paper: Some(9),
        ..Default::default()
    };
    let papers = main_only(gdi::info(&device, &[]).unwrap().metrics);
    let src = [(0, 210.0 * MM, 297.0 * MM)];
    let mut l = layout(Scaling::Actual);
    l.stamp.on = true;
    l.stamp.cells[0][0] = "Phiếu xuất kho số 0123".into();
    let whole = plan(&src, &papers, &l);
    // vùng 100×100 mm quanh khung: khung phải nằm ở 25..75 mm của vùng, vùng nằm giữa giấy
    let mut l2 = layout(Scaling::Actual);
    l2.region = Some([75.0 * MM, 75.0 * MM, 175.0 * MM, 175.0 * MM]);
    let part = plan(&src, &papers, &l2);
    let turned = arrange_back(&whole, false, true, &papers);
    let out = std::env::temp_dir().join(format!("pdfedit-print-c-{}.pdf", std::process::id()));
    let job = Job {
        title: "PdfEdit test".into(),
        device,
        sheets: [whole, part, turned].concat(),
        copies: 1,
        collate: true,
        content: Content::All,
        dim: 0,
        watermark: Some(Watermark {
            on: true,
            color: [255, 0, 0],
            opacity: 40.0,
            ..Default::default()
        }),
        dpi: 200,
        vector: false,
        output: Some(out.clone()),
    };
    assert!(gdi::print(&doc, &job, |_, _| true).unwrap());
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
    let keep = std::env::var_os("PDFEDIT_KEEP").is_some();
    // khung [x0, y0, x1, y1] (mm) của các pixel thoả điều kiện
    let bounds = |i: i32, hit: fn([u8; 4]) -> bool| {
        let k = 5.0;
        let cfg = PdfRenderConfig::new().set_fixed_size((210.0 * k) as i32, (297.0 * k) as i32);
        let p = res.pages().get(i).unwrap();
        let img = p.render_with_config(&cfg).unwrap().as_image().unwrap();
        if keep {
            let _ = img.save(out.with_extension(format!("{i}.png")));
        }
        let mut b = [f32::MAX, f32::MAX, 0.0f32, 0.0f32];
        for (x, y, c) in img.to_rgba8().enumerate_pixels() {
            if hit(c.0) {
                let (x, y) = (x as f32 / k, y as f32 / k);
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        println!("mặt {i}: {b:?}");
        b
    };
    let blue = |c: [u8; 4]| c[2] > 130 && c[0] < 130 && c[1] < 60;
    let red = |c: [u8; 4]| c[0] > 220 && c[1] < 190 && c[2] < 190;
    let black = |c: [u8; 4]| c[0] < 90 && c[1] < 90 && c[2] < 90;
    let ok = |got: [f32; 4], want: [f32; 4], tol: f32| {
        for k in 0..4 {
            assert!((got[k] - want[k]).abs() < tol, "{got:?}, cần {want:?}");
        }
    };
    // vùng in giữa giấy: từ (55, 98.5); khung ở +25 mm
    ok(bounds(1, blue), [80.0, 123.5, 130.0, 173.5], 0.6);
    // chữ chìm nằm gọn trong vùng, tâm trùng tâm vùng
    let w = bounds(1, red);
    assert!(w[0] >= 55.0 && w[1] >= 98.0 && w[2] <= 155.5 && w[3] <= 199.0);
    assert!(((w[0] + w[2]) / 2.0 - 105.0).abs() < 4.0, "{w:?}");
    assert!(((w[1] + w[3]) / 2.0 - 148.5).abs() < 4.0, "{w:?}");
    // đầu trang ở trên cùng bên trái, số trang ở dưới giữa; xoay 180° thì đối xứng
    let t = bounds(0, black);
    assert!(
        (t[0] - 8.0).abs() < 1.5 && t[1] < 12.0 && t[3] > 280.0,
        "{t:?}"
    );
    let u = bounds(2, black);
    ok(
        u,
        [210.0 - t[2], 297.0 - t[3], 210.0 - t[0], 297.0 - t[1]],
        0.8,
    );
    if !keep {
        let _ = std::fs::remove_file(&out);
    }
}

/// In vector từng loại nội dung rồi so với ảnh PDFium vẽ. Trang nào cũng phải khớp, dù app in trang
/// đó ở dạng vector hay lui về ảnh.
#[cfg(windows)]
#[test]
#[ignore = "cần máy in ảo Microsoft Print to PDF"]
fn print_vector_matches_render() {
    use crate::engine::{AnnotKind, AnnotSpec, Editor, init_pdfium};
    use pdfium_render::prelude::*;
    let pdfium = init_pdfium().unwrap();
    let mut doc = pdfium.create_new_pdf().unwrap();
    let kinds = [
        None,
        Some((AnnotKind::Highlight, 1.0)),
        Some((AnnotKind::Rect, 0.4)),
        Some((AnnotKind::Rect, 1.0)),
        Some((AnnotKind::Arrow, 1.0)),
        Some((AnnotKind::TextBox, 1.0)),
    ];
    let font = doc.fonts_mut().times_bold();
    for _ in kinds {
        let size = PdfPagePaperSize::Custom(PdfPoints::new(210.0 * MM), PdfPoints::new(297.0 * MM));
        let mut page = doc.pages_mut().create_page_at_end(size).unwrap();
        let r = PdfRect::new_from_values(147.0 * MM, 100.0 * MM, 197.0 * MM, 150.0 * MM);
        page.objects_mut()
            .create_path_object_rect(r, None, None, Some(PdfColor::new(0, 0, 255, 255)))
            .unwrap();
        page.objects_mut()
            .create_text_object(
                PdfPoints::new(100.0),
                PdfPoints::new(700.0),
                "HOA DON 0123456",
                font,
                PdfPoints::new(40.0),
            )
            .unwrap();
    }
    // trang cuối: ảnh scan phủ kín
    let scan = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/scan.jpg");
    let scan = image::open(scan).unwrap();
    let size = PdfPagePaperSize::Custom(PdfPoints::new(210.0 * MM), PdfPoints::new(297.0 * MM));
    doc.pages_mut()
        .create_page_at_end(size)
        .unwrap()
        .objects_mut()
        .create_image_object(
            PdfPoints::new(0.0),
            PdfPoints::new(0.0),
            &scan,
            Some(PdfPoints::new(210.0 * MM)),
            Some(PdfPoints::new(297.0 * MM)),
        )
        .unwrap();
    let path = std::env::temp_dir().join(format!("pdfedit-vec-{}.pdf", std::process::id()));
    doc.save_to_file(&path).unwrap();
    let mut ed = Editor::open(pdfium, &path).unwrap();
    let _ = std::fs::remove_file(&path);
    for (i, k) in kinds.iter().enumerate() {
        let Some((kind, opacity)) = *k else { continue };
        let mut a = AnnotSpec::new(kind, kind.default_style());
        a.pts = vec![[90.0, 690.0], [350.0, 740.0]];
        if kind == AnnotKind::Highlight {
            // bốn góc: trên-trái, trên-phải, dưới-trái, dưới-phải
            a.pts = vec![[90.0, 740.0], [350.0, 740.0], [90.0, 690.0], [350.0, 690.0]];
        }
        if kind == AnnotKind::Rect {
            a.style.fill = Some([255, 200, 0]);
        }
        a.style.opacity = opacity;
        a.text = "Ghi chú tiếng Việt: đã kiểm".into();
        ed.add_annot(i, &a).unwrap();
    }
    let bytes = document_bytes(&ed).unwrap();
    let copy = pdfium.load_pdf_from_byte_vec(bytes, None).unwrap();
    let device = Device {
        printer: "Microsoft Print to PDF".into(),
        paper: Some(9),
        ..Default::default()
    };
    let papers = main_only(gdi::info(&device, &[]).unwrap().metrics);
    let src: Vec<Src> = (0..=kinds.len())
        .map(|i| (i, 210.0 * MM, 297.0 * MM))
        .collect();
    let mut l = layout(Scaling::Actual);
    let mut sheets = plan(&src, &papers, &l);
    // thêm: vùng in (cắt), và mặt giấy xoay 180°
    l.orient = Orient::Portrait;
    l.region = Some([75.0 * MM, 75.0 * MM, 175.0 * MM, 125.0 * MM]);
    sheets.extend(plan(&src[..1], &papers, &l));
    sheets.extend(arrange_back(&sheets[..1], false, true, &papers));
    // nội dung xoay 90°
    sheets.push(Sheet {
        items: vec![Placed {
            page: 0,
            x: 50.0,
            y: 60.0,
            w: 148.5 * MM,
            h: 105.0 * MM,
            turn: 1,
            scale: 0.5,
            clip: None,
        }],
        ..Default::default()
    });
    let keep = std::env::var_os("PDFEDIT_KEEP").is_some();
    for gray in [false, true] {
        let out =
            std::env::temp_dir().join(format!("pdfedit-vec-{}-{gray}.pdf", std::process::id()));
        let job = Job {
            title: "PdfEdit test".into(),
            device: Device {
                gray,
                ..device.clone()
            },
            sheets: sheets.clone(),
            copies: 1,
            collate: true,
            content: Content::All,
            dim: 0,
            watermark: None,
            dpi: 300,
            vector: true,
            output: Some(out.clone()),
        };
        assert!(gdi::print(&copy, &job, |_, _| true).unwrap());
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
        assert_eq!(res.pages().len() as usize, sheets.len());
        let (w, h) = (840, 1188);
        let mut bad = vec![];
        for (i, s) in sheets.iter().enumerate() {
            let p = res.pages().get(i as i32).unwrap();
            let images = p
                .objects()
                .iter()
                .filter(|o| o.object_type() == PdfPageObjectType::Image)
                .count();
            let cfg = PdfRenderConfig::new().set_fixed_size(w, h);
            let got = p
                .render_with_config(&cfg)
                .unwrap()
                .as_image()
                .unwrap()
                .to_rgb8();
            // ảnh mong đợi: vẽ thẳng trang nguồn vào đúng chỗ
            let mut want = image::RgbImage::from_pixel(w as u32, h as u32, image::Rgb([255; 3]));
            let it = &s.items[0];
            let k = w as f32 / (210.0 * MM);
            let full = ((it.w * k).round() as i32, (it.h * k).round() as i32);
            let look = Look {
                gray,
                ..Default::default()
            };
            let view = render::View {
                full,
                x: 0,
                y: 0,
                w: full.0,
                h: full.1,
                turn: it.turn,
                gray,
            };
            let band = render::Art::open(&copy, it.page, &look)
                .unwrap()
                .render(&view)
                .unwrap();
            let b = visible_box(it, papers.main.area(false));
            for y in 0..full.1 {
                for x in 0..full.0 {
                    let (px, py) = (x as f32 + it.x * k, y as f32 + it.y * k);
                    let inside = px >= b[0] * k && py >= b[1] * k && px < b[2] * k && py < b[3] * k;
                    if inside && px < w as f32 && py < h as f32 {
                        let c = &band.data[y as usize * band.stride + x as usize * 3..];
                        want.put_pixel(px as u32, py as u32, image::Rgb([c[2], c[1], c[0]]));
                    }
                }
            }
            // bỏ qua viền răng cưa: chỉ tính điểm lệch màu mạnh mà quanh đó 3×3 cũng không có màu đúng
            let mut diff = 0;
            for y in 1..h as u32 - 1 {
                for x in 1..w as u32 - 1 {
                    let g = got.get_pixel(x, y).0;
                    let near = (0..9u32).any(|n| {
                        let c = want.get_pixel(x + n % 3 - 1, y + n / 3 - 1).0;
                        (0..3).all(|j| c[j].abs_diff(g[j]) < 60)
                    });
                    diff += !near as u32;
                }
            }
            println!(
                "xám={gray} mặt {i} {:?}: {images} ảnh, lệch {diff} px",
                kinds.get(i)
            );
            if keep {
                let _ = got.save(out.with_extension(format!("{i}.png")));
                let _ = want.save(out.with_extension(format!("{i}w.png")));
            }
            // chỉ trang tô sáng, trang trong suốt (lui về ảnh) và trang scan có ảnh
            assert_eq!(images > 0, matches!(i, 1 | 2 | 6), "mặt {i}");
            if diff > 150 {
                bad.push(i);
            }
        }
        if !keep {
            let _ = std::fs::remove_file(&out);
        }
        assert!(bad.is_empty(), "xám={gray}: mặt {bad:?} khác bản gốc");
    }
}

#[test]
fn comment_summary_pages() {
    let papers = Papers::default();
    let mut l = layout(Scaling::Actual);
    let long = "Kiểm tra lại số lượng và đơn giá của mặt hàng này. ".repeat(12);
    let notes: Vec<Note> = (0..40)
        .map(|i| Note {
            head: format!("Trang {} · Ghi chú · Người soát", i + 1),
            text: format!("[{i}]\n{long}{}", "x".repeat(300)),
        })
        .collect();
    l.summary = Some(Summary {
        title: "Tổng hợp chú thích: hoá đơn.pdf".into(),
        notes: notes.into(),
    });
    let s = plan(&a4s(1), &papers, &l);
    assert!(s.len() > 5);
    assert!(
        s[1..]
            .iter()
            .all(|s| s.items.is_empty() && !s.marks.is_empty())
    );
    let a = papers.main.portrait;
    let mut seen = vec![];
    for s in &s[1..] {
        let mut last = 0.0;
        for t in texts(s) {
            assert!(
                t.at[1] >= last && t.at[1] + t.size <= a.h - a.bottom,
                "{t:?}"
            );
            assert!(t.at[0] >= a.left && t.text.chars().count() < 130);
            last = t.at[1] + t.size;
            seen.push(t.text.clone());
        }
        // tiêu đề của một chú thích không đứng một mình ở cuối trang
        assert!(!texts(s).last().unwrap().text.contains(" · Ghi chú · "));
    }
    for i in 0..40 {
        assert!(seen.contains(&format!("[{i}]")), "mất chú thích {i}");
    }
    // hai mặt: bảng bắt đầu ở tờ mới; không có chú thích thì không thêm trang
    l.duplex = true;
    let s = plan(&a4s(1), &papers, &l);
    assert!(s[1].marks.is_empty() && !s[2].marks.is_empty());
    l.summary = Some(Summary::default());
    assert_eq!(plan(&a4s(1), &papers, &l).len(), 1);
}

#[test]
fn page_sizes_match_geometry() {
    use crate::engine::{Editor, init_pdfium};
    let Ok(pdfium) = init_pdfium() else {
        eprintln!("bỏ qua: không nạp được PDFium");
        return;
    };
    let mut ed = Editor::new_empty(pdfium).unwrap();
    ed.insert_blank(0).unwrap();
    ed.rotate_pages(&[0], true).unwrap();
    let g = ed.geom(0).unwrap();
    assert_eq!(page_sizes(&ed), [(g.disp_w, g.disp_h)]);
}

/// Cấu hình v0.11.0 lưu lại (mặc định cũ là tắt) phải chuyển sang in vector; tắt ở bản mới thì được nhớ.
#[test]
fn vector_default_reaches_old_settings() {
    let old: PrintSettings = serde_json::from_str(r#"{"dpi":600,"vector":false}"#).unwrap();
    assert!(old.vector);
    assert_eq!(old.dpi, 600);
    let off = PrintSettings {
        vector: false,
        ..old
    };
    let back: PrintSettings = serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
    assert_eq!(back, off);
}
