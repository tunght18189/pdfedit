//! So sánh vùng dán với vùng gốc sau Snapshot -> Paste (đo độ sắc nét).
use pdfedit::engine::*;
use pdfedit::geom::*;
fn main() -> anyhow::Result<()> {
    let p = init_pdfium()?;
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let mut ed = Editor::open_image(p, &dir.join("scan.jpg"))?;
    let g = ed.geom(0)?;
    let s = g.disp_w / 1654.0; // point / pixel ảnh scan
    // vùng chữ "CERTIFICATE" (pixel 140..700 x 140..215), lệch nửa pixel cho khó
    let sel = R {
        x0: 140.3 * s,
        x1: 700.6 * s,
        y0: g.disp_h - 215.4 * s,
        y1: g.disp_h - 140.2 * s,
    };
    let clip = ed.snapshot(0, &Region::Rect(sel))?;
    println!("clip {}x{}", clip.image.width(), clip.image.height());
    // dán lệch xuống 300.37 px, sang phải 10.7 px (như dán bằng chuột)
    let (dx, dy) = (10.7 * s, -300.37 * s);
    let target = R {
        x0: clip.rect.x0 + dx,
        x1: clip.rect.x1 + dx,
        y0: clip.rect.y0 + dy,
        y1: clip.rect.y1 + dy,
    };
    let idx = ed.paste(0, &clip, target)?;
    let f = ed.object_frame(0, idx)?;
    // render đúng độ phân giải ảnh scan
    let img = ed.render(0, 1654)?;
    let (ox, oy) = (f.e / s, (g.disp_h - (f.f + f.d)) / s); // góc trên-trái ảnh dán, theo pixel
    println!("paste top-left in scan px = ({ox:.3}, {oy:.3})");
    let (sx, sy) = ((clip.rect.x0) / s, (g.disp_h - clip.rect.y1) / s);
    let (w, h) = (clip.image.width(), clip.image.height());
    let mut diff = 0u64;
    let mut maxd = 0i32;
    for y in 0..h {
        for x in 0..w {
            let a = img.get_pixel(sx.round() as u32 + x, sy.round() as u32 + y);
            let b = img.get_pixel(ox.round() as u32 + x, oy.round() as u32 + y);
            let d = (a[0] as i32 - b[0] as i32).abs();
            diff += d as u64;
            maxd = maxd.max(d);
        }
    }
    println!(
        "mean diff = {:.3}, max diff = {}",
        diff as f64 / (w * h) as f64,
        maxd
    );
    image::imageops::crop_imm(&img, sx.round() as u32, sy.round() as u32, w, h)
        .to_image()
        .save(dir.join("ss_orig.png"))?;
    image::imageops::crop_imm(&img, ox.round() as u32, oy.round() as u32, w, h)
        .to_image()
        .save(dir.join("ss_paste.png"))?;
    Ok(())
}
