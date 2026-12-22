use pdfedit::engine::*;
use pdfedit::geom::Affine;
fn main() -> anyhow::Result<()> {
    let p = init_pdfium()?;
    let src = std::env::args().nth(1).unwrap();
    let mut ed = Editor::open(p, std::path::Path::new(&src))?;
    // xoay chữ ký 20° để thử gộp đối tượng xoay
    let f = ed.object_frame(0, 2)?;
    let (cx, cy) = f.apply(0.5, 0.5);
    ed.transform_object(0, 2, Affine::rotate_about(20.0, cx, cy))?;
    let before = ed.render(0, 900)?;
    before.save("/home/claude/testdata/fl_before.png")?;
    println!(
        "objects before: {:?}",
        ed.objects(0)?.iter().map(|o| o.kind).collect::<Vec<_>>()
    );
    let n = ed.flatten_page(0)?;
    println!(
        "flattened {n}; objects after: {:?}",
        ed.objects(0)?.iter().map(|o| o.kind).collect::<Vec<_>>()
    );
    let after = ed.render(0, 900)?;
    after.save("/home/claude/testdata/fl_after.png")?;
    // khác biệt trung bình giữa trước và sau
    let mut diff = 0u64;
    for (a, b) in before.pixels().zip(after.pixels()) {
        for c in 0..3 {
            diff += (a[c] as i32 - b[c] as i32).unsigned_abs() as u64;
        }
    }
    println!(
        "mean abs diff per channel = {:.3}",
        diff as f64 / (before.width() * before.height() * 3) as f64
    );
    ed.save(Some(std::path::Path::new("/home/claude/testdata/fl.pdf")))?;
    println!(
        "size before {} after {}",
        std::fs::metadata(&src)?.len(),
        std::fs::metadata("/home/claude/testdata/fl.pdf")?.len()
    );
    ed.undo()?;
    println!("after undo objects: {}", ed.objects(0)?.len());
    let idx = ed.reorder_object(0, 2, ZOrder::Back)?;
    println!("send to back -> index {idx}");
    Ok(())
}
