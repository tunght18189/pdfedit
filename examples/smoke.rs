//! Kiểm thử nhanh phần lõi (không cần giao diện):
//! cargo run --example smoke -- <thư mục test>
use pdfedit::engine::*;
use pdfedit::geom::*;
use pdfedit::signature::*;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or("testdata".into()));
    let pdfium = init_pdfium()?;
    let mut ed = Editor::open_image(pdfium, &dir.join("scan.jpg"))?;
    ed.insert_file(&dir.join("scan.jpg"), 1)?;
    println!("pages = {}", ed.page_count());
    ed.save(Some(&dir.join("t0.pdf")))?;
    println!("t0 size = {}", std::fs::metadata(dir.join("t0.pdf"))?.len());

    let g = ed.geom(0)?;
    println!("geom {:?}", g);
    // vùng hình vuông đỏ: pixel (300..600, 1000..1300) trên ảnh 1654x2339 -> point
    let s = g.disp_w / 1654.0;
    let red = R {
        x0: 300.0 * s,
        x1: 600.0 * s,
        y0: g.disp_h - 1300.0 * s,
        y1: g.disp_h - 1000.0 * s,
    };
    let clip = ed.cut(0, &Region::Rect(red), [255, 255, 255])?;
    println!(
        "clip {}x{} rect {:?}",
        clip.image.width(),
        clip.image.height(),
        clip.rect
    );
    clip.image.save(dir.join("clip.png"))?;
    let dst = R {
        x0: red.x0 + 200.0,
        x1: red.x1 + 200.0,
        y0: red.y0,
        y1: red.y1,
    };
    let idx = ed.paste(0, &clip, dst)?;
    println!(
        "pasted idx {idx}, objects {:?}",
        ed.objects(0)?
            .iter()
            .map(|o| (o.index, o.kind))
            .collect::<Vec<_>>()
    );
    ed.transform_object(0, idx, Affine::translate(0.0, -100.0))?;

    // lasso erase
    ed.erase(
        0,
        &Region::Poly(vec![(60.0, 700.0), (300.0, 760.0), (200.0, 650.0)]),
        [255, 255, 255],
    )?;

    // chữ ký
    let sig = image::open(dir.join("sig.jpg"))?.to_rgba8();
    let clean = remove_background(&sig, &SigParams::default());
    clean.save(dir.join("sig_clean.png"))?;
    let sidx = ed.add_image(
        0,
        &clean,
        R {
            x0: 300.0,
            y0: 100.0,
            x1: 300.0 + clean.width() as f32 * 0.3,
            y1: 100.0 + clean.height() as f32 * 0.3,
        },
    )?;
    println!("sig idx {sidx}");
    ed.render(0, 800)?.save(dir.join("r_edit.png"))?;
    ed.save(Some(&dir.join("t1.pdf")))?;
    println!("t1 size = {}", std::fs::metadata(dir.join("t1.pdf"))?.len());

    // undo hết các bước trang 0 -> phải giống ban đầu
    ed.undo()?;
    ed.undo()?;
    ed.undo()?;
    ed.undo()?;
    ed.undo()?;
    ed.render(0, 800)?.save(dir.join("r_undo.png"))?;
    ed.redo()?;
    ed.render(0, 800)?.save(dir.join("r_redo1.png"))?;

    // thao tác trang
    ed.rotate_pages(&[1], true)?;
    let g1 = ed.geom(1)?;
    println!("rotated geom {:?}", g1);
    // xoá ở góc trên-trái màn hình của trang xoay
    let p0 = g1.to_page.apply(20.0, 20.0);
    let p1 = g1.to_page.apply(200.0, 120.0);
    ed.erase(1, &Region::Rect(R::from_points(&[p0, p1])), [0, 255, 0])?;
    let clip2 = ed.snapshot(1, &Region::Rect(R::from_points(&[p0, p1])))?;
    clip2.image.save(dir.join("clip_rot.png"))?;
    ed.render(1, 800)?.save(dir.join("r_rot.png"))?;
    ed.insert_blank(0)?;
    let moved = ed.move_pages(&[0], 3)?;
    println!("moved -> {:?}, pages {}", moved, ed.page_count());
    ed.delete_pages(&[2])?;
    println!("after delete pages {}", ed.page_count());
    ed.undo()?;
    println!("after undo pages {}", ed.page_count());
    ed.save(Some(&dir.join("t2.pdf")))?;
    let re = Editor::open(pdfium, &dir.join("t2.pdf"))?;
    println!("reopen pages {}", re.page_count());
    Ok(())
}
