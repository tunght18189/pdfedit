//! Thử sửa / thêm chữ: cargo run --example textedit -- <table.pdf> <thư mục ra>
use pdfedit::engine::*;
fn main() -> anyhow::Result<()> {
    let p = init_pdfium()?;
    let src = std::env::args().nth(1).unwrap();
    let out = std::path::PathBuf::from(std::env::args().nth(2).unwrap());
    let mut ed = Editor::open(p, std::path::Path::new(&src))?;
    ed.render(0, 1240)?.save(out.join("te_before.png"))?;
    for r in ed.text_runs(0)? {
        println!(
            "#{:<2} {:<40} font={:<32} size={:.1} bold={} x={:.1}..{:.1} y={:.1}",
            r.index,
            format!("{:?}", r.text),
            r.font_name,
            r.size,
            r.bold,
            r.bounds.x0,
            r.bounds.x1,
            r.matrix.f
        );
    }
    let g = ed.geom(0)?;
    let at = |x_mm: f32, y_mm: f32| -> (f32, f32) {
        g.to_page.apply(x_mm * 72.0 / 25.4, y_mm * 72.0 / 25.4)
    };
    let opt = TextOptions::default();
    // 1) tiêu đề căn giữa trong ô, chữ dài hơn, chỉ dùng ký tự đã có -> giữ font nhúng, vẫn căn giữa
    let (x, y) = at(105.0, 15.0);
    let gr = ed.text_group_at(0, x, y).expect("title");
    println!(
        "\n[1] group {:?} '{}' bounds x {:.1}..{:.1}",
        gr.indices, gr.text, gr.bounds.x0, gr.bounds.x1
    );
    let i = ed.replace_text(&gr, "PHIẾU AN TOÀN HÓA CHẤT – ETHANOL", opt)?;
    println!("    -> {:?}", i);
    // 2) ô giữa bảng (căn giữa), chữ cần ký tự mới 'ỹ', 'ữ' -> phải thay font cùng họ
    let (x, y) = at(90.0, 41.5);
    let gr = ed.text_group_at(0, x, y).expect("cas");
    println!("[2] group {:?} '{}'", gr.indices, gr.text);
    let i = ed.replace_text(&gr, "Mỹ phẩm sữa", opt)?;
    println!("    -> {:?}", i);
    // 3) ô căn phải, chữ rất dài -> co lại vừa ô, giữ căn phải
    let (x, y) = at(196.0, 41.5);
    let gr = ed.text_group_at(0, x, y).expect("pct");
    println!("[3] group {:?} '{}'", gr.indices, gr.text);
    let i = ed.replace_text(
        &gr,
        "70 (theo thể tích, ở 20 độ C, sai số cho phép ±0,5 phần trăm)",
        opt,
    )?;
    println!("    -> {:?}", i);
    // 4) thêm chữ vào ô trống hàng 3 cột 1
    let (x, y) = at(12.0, 57.0);
    let (style, base) = ed.style_near(0, x, y).expect("style");
    println!(
        "[4] style from #{} '{}' {} base {:.1}",
        style.index,
        style.text,
        style.describe(),
        base
    );
    let (ox, ob, al) = ed.suggest_text_origin(0, x, y, &style, base);
    println!("    origin ({ox:.1},{ob:.1}) {al:?} (bấm tại {x:.1},{y:.1})");
    let i = ed.add_text(
        0,
        ox,
        ob,
        &style,
        "Chất phụ gia",
        TextOptions { align: al, ..opt },
    )?;
    println!("    -> {:?}", i);
    // 5) giá trị sau nhãn đậm: sửa thành chữ dài, không được đè ra ngoài lề phải
    let (x, y) = at(60.0, 68.5);
    let gr = ed.text_group_at(0, x, y).expect("maker");
    println!(
        "[5] group {:?} '{}' style {}",
        gr.indices,
        gr.text,
        gr.style.describe()
    );
    let i = ed.replace_text(
        &gr,
        "Ecolab Ltd., PO Box 11, Winnington Avenue, Northwich, Cheshire, Vương quốc Anh CW8 4DX",
        opt,
    )?;
    println!("    -> {:?}", i);
    ed.render(0, 1240)?.save(out.join("te_after.png"))?;
    ed.save(Some(&out.join("te_out.pdf")))?;
    // mở lại để chắc file hợp lệ, đọc lại chữ
    let re = Editor::open(p, &out.join("te_out.pdf"))?;
    println!("\nreopened texts:");
    for r in re.text_runs(0)? {
        println!("  {:?} [{}]", r.text, r.font_name);
    }
    Ok(())
}
