//! Thử chú thích: cargo run --example annot -- <file.pdf> <thư mục ra>
use pdfedit::engine::*;
use pdfedit::geom::Affine;
fn main() -> anyhow::Result<()> {
    let p = init_pdfium()?;
    let src = std::env::args().nth(1).unwrap();
    let out = std::path::PathBuf::from(std::env::args().nth(2).unwrap());
    let mut ed = Editor::open(p, std::path::Path::new(&src))?;
    let mk = |k: AnnotKind| {
        let mut s = AnnotSpec::new(k, k.default_style());
        s.author = "Tester".into();
        s
    };
    // tô sáng chữ "Ethanol" + "64-17-5" (kéo qua dòng)
    let mut h = mk(AnnotKind::Highlight);
    let runs = ed.text_runs(0)?;
    let eth = runs
        .iter()
        .find(|r| r.text.contains("Ethanol"))
        .unwrap()
        .bounds;
    h.quads = ed.text_quads(
        0,
        (eth.x0 + 1.0, (eth.y0 + eth.y1) / 2.0),
        (eth.x1 - 1.0, (eth.y0 + eth.y1) / 2.0),
    );
    println!("quads {:?}", h.quads);
    ed.add_annot(0, &h)?;
    let mut u = mk(AnnotKind::Underline);
    let ph = runs
        .iter()
        .find(|r| r.text.contains("Ecolab"))
        .unwrap()
        .bounds;
    u.quads = ed.text_quads(
        0,
        (ph.x0 + 1.0, (ph.y0 + ph.y1) / 2.0),
        (ph.x1 - 1.0, (ph.y0 + ph.y1) / 2.0),
    );
    ed.add_annot(0, &u)?;
    let mut r = mk(AnnotKind::Rect);
    r.pts = vec![[60.0, 400.0], [200.0, 480.0]];
    r.style.fill = Some([255, 255, 0]);
    r.style.opacity = 0.5;
    ed.add_annot(0, &r)?;
    let mut e = mk(AnnotKind::Ellipse);
    e.pts = vec![[220.0, 400.0], [330.0, 480.0]];
    e.style.stroke = [0, 0, 255];
    e.style.width = 3.0;
    e.style.dash = true;
    ed.add_annot(0, &e)?;
    let mut a = mk(AnnotKind::Arrow);
    a.pts = vec![[350.0, 400.0], [450.0, 470.0]];
    a.style.width = 2.5;
    ed.add_annot(0, &a)?;
    let mut l = mk(AnnotKind::Line);
    l.pts = vec![[350.0, 380.0], [500.0, 380.0]];
    ed.add_annot(0, &l)?;
    let mut pg = mk(AnnotKind::Polygon);
    pg.pts = vec![
        [60.0, 300.0],
        [140.0, 360.0],
        [200.0, 300.0],
        [130.0, 270.0],
    ];
    pg.style.fill = Some([180, 255, 180]);
    ed.add_annot(0, &pg)?;
    let mut pl = mk(AnnotKind::Polyline);
    pl.pts = vec![
        [220.0, 300.0],
        [260.0, 350.0],
        [300.0, 290.0],
        [340.0, 350.0],
    ];
    pl.style.stroke = [120, 0, 160];
    ed.add_annot(0, &pl)?;
    let mut pc = mk(AnnotKind::Pencil);
    pc.strokes = vec![
        (0..30)
            .map(|i| {
                [
                    380.0 + i as f32 * 4.0,
                    300.0 + (i as f32 * 0.5).sin() * 20.0,
                ]
            })
            .collect(),
    ];
    ed.add_annot(0, &pc)?;
    let mut n = mk(AnnotKind::Note);
    n.pts = vec![[520.0, 470.0]];
    n.text = "Ghi chú: kiểm tra lại hàm lượng".into();
    ed.add_annot(0, &n)?;
    let mut t = mk(AnnotKind::TextBox);
    t.pts = vec![[60.0, 180.0], [300.0, 250.0]];
    t.text = "Hộp chữ tiếng Việt: Đã kiểm tra, cần bổ sung chữ ký của người phụ trách.".into();
    t.style.fill = Some([255, 250, 220]);
    ed.add_annot(0, &t)?;
    let list = ed.annots(0)?;
    for a in &list {
        println!(
            "#{} {} {:?} rect=({:.0},{:.0},{:.0},{:.0}) {:?} by {} {}",
            a.index,
            a.subtype,
            a.spec.as_ref().map(|s| s.kind),
            a.rect.x0,
            a.rect.y0,
            a.rect.x1,
            a.rect.y1,
            a.contents,
            a.author,
            pretty_date(&a.date)
        );
    }
    ed.render(0, 1240)?.save(out.join("an1.png"))?;
    // di chuyển hình chữ nhật, đổi màu elip, xoá đường thẳng
    let ri = list
        .iter()
        .find(|a| a.spec.as_ref().map(|s| s.kind) == Some(AnnotKind::Rect))
        .unwrap()
        .index;
    ed.transform_annot(0, ri, &Affine::translate(0.0, -60.0))?;
    let list = ed.annots(0)?;
    let ei = list
        .iter()
        .find(|a| a.spec.as_ref().map(|s| s.kind) == Some(AnnotKind::Ellipse))
        .unwrap();
    let mut es = ei.spec.clone().unwrap();
    es.style.stroke = [0, 160, 0];
    es.style.fill = Some([200, 230, 255]);
    ed.update_annot(0, ei.index, &es)?;
    let list = ed.annots(0)?;
    let li = list
        .iter()
        .find(|a| a.spec.as_ref().map(|s| s.kind) == Some(AnnotKind::Line))
        .unwrap()
        .index;
    ed.delete_annot(0, li)?;
    println!(
        "hit note: {:?}",
        ed.annot_at(0, 525.0, 460.0, 2.0).map(|a| a.subtype)
    );
    println!("after edits: {}", ed.annots(0)?.len());
    ed.render(0, 1240)?.save(out.join("an2.png"))?;
    ed.undo()?;
    ed.undo()?;
    ed.undo()?;
    println!("after 3 undo: {}", ed.annots(0)?.len());
    ed.redo()?;
    ed.redo()?;
    ed.redo()?;
    let o = out.join("an_out.pdf");
    ed.save(Some(&o))?;
    Ok(())
}
