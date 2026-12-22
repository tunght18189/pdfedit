//! In các đoạn chữ của trang: cargo run --example runs -- file.pdf [trang]
use pdfedit::engine::*;
fn main() -> anyhow::Result<()> {
    let p = init_pdfium()?;
    let src = std::env::args().nth(1).unwrap();
    let pg: usize = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let ed = Editor::open(p, std::path::Path::new(&src))?;
    for r in ed.text_runs(pg)? {
        println!(
            "#{:<3} {:<60} {:<24} size={:.1} x={:.1}..{:.1} base={:.1}",
            r.index,
            format!("{:?}", r.text),
            r.font_name,
            r.size,
            r.bounds.x0,
            r.bounds.x1,
            r.matrix.f
        );
    }
    Ok(())
}
