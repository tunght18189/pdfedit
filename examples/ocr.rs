//! Thử OCR: cargo run --example ocr -- <scan.pdf> <thư mục ra>
use pdfedit::engine::*;
fn main() -> anyhow::Result<()> {
    let p = init_pdfium()?;
    let src = std::env::args().nth(1).unwrap();
    let out = std::path::PathBuf::from(std::env::args().nth(2).unwrap());
    let mut ed = Editor::open(p, std::path::Path::new(&src))?;
    println!("scan? {}", ed.page_is_scan(0));
    let engines = pdfedit::ocr::detect();
    println!(
        "engines: {:?}",
        engines
            .iter()
            .map(|e| (e.name(), e.default_lang()))
            .collect::<Vec<_>>()
    );
    let e = engines.first().expect("no OCR engine");
    let img = ed.ocr_image(0, 300.0)?;
    let t = std::time::Instant::now();
    let res = pdfedit::ocr::recognize(e, &img, &e.default_lang())?;
    println!(
        "ocr {} lines in {:?} img {}x{} first {:?}",
        res.lines.len(),
        t.elapsed(),
        img.width(),
        img.height(),
        res.lines.first().map(|l| (l.bbox, l.baseline, l.size))
    );
    img.save(out.join("ocr_img.png"))?;
    let n = ed.apply_ocr(0, &res, true)?;
    println!(
        "applied {n} segments; scan? {} layer? {}",
        ed.page_is_scan(0),
        ed.has_ocr_layer(0)
    );
    for r in ed.text_runs(0)? {
        println!(
            "  {:<70} size={:.1} x={:.1}..{:.1} base={:.1} inv={}",
            format!("{:?}", r.text),
            r.size,
            r.bounds.x0,
            r.bounds.x1,
            r.matrix.f,
            r.invisible
        );
    }
    for p in ed.paragraphs_cached(0) {
        println!(
            "para {} dòng {:?} justify={}: {:.50}",
            p.lines.len(),
            p.align,
            p.justify,
            p.text
        );
    }
    ed.render(0, 1240)?.save(out.join("ocr_before.png"))?;
    // sửa một dòng
    let g = ed.text_group_at(0, 400.0, 543.0).unwrap();
    println!(
        "[1] {:?} -> {:?}",
        g.text,
        ed.replace_text(
            &g,
            "Trân trọng cảm ơn sự hợp tác của quý vị.",
            TextOptions::default()
        )?
    );
    // sửa cả đoạn
    let p1 = ed.paragraph_at(0, 100.0, 706.0).unwrap();
    println!("[2] {} dòng -> {:?}", p1.lines.len(), ed.replace_paragraph(&p1, "Công ty xin thông báo lịch làm việc mới trong tháng tới. Mọi nhân viên đọc kỹ quy định và thực hiện đúng thời gian.", TextOptions::default())?);
    ed.render(0, 1240)?.save(out.join("ocr_after.png"))?;
    ed.save(Some(&out.join("ocr_out.pdf")))?;
    Ok(())
}
