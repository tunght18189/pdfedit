//! Thử sửa cả đoạn văn: cargo run --example para -- <para.pdf> <thư mục ra>
use pdfedit::engine::*;
fn main() -> anyhow::Result<()> {
    let p = init_pdfium()?;
    let src = std::env::args().nth(1).unwrap();
    let out = std::path::PathBuf::from(std::env::args().nth(2).unwrap());
    let mut ed = Editor::open(p, std::path::Path::new(&src))?;
    ed.render(0, 1240)?.save(out.join("pa_before.png"))?;
    for p in ed.paragraphs_cached(0) {
        println!(
            "para {} dòng, {:?} justify={} indent={:.1} leading={:.1}: {:.60}",
            p.lines.len(),
            p.align,
            p.justify,
            p.indent,
            p.leading,
            p.text
        );
    }
    let opt = TextOptions::default();
    // 1: đoạn căn trái, viết dài hơn -> dòng mới đẩy xuống nhưng không đè đoạn dưới (co chữ)
    let p1 = ed.paragraph_at(0, 100.0, 706.0).unwrap();
    let t1 = format!(
        "{} Ngoài ra, các nhóm cần cập nhật kế hoạch tuần trên hệ thống trước chín giờ sáng thứ Hai và báo cho trưởng phòng nếu có thay đổi.",
        p1.text
    );
    println!("[1] {:?}", ed.replace_paragraph(&p1, &t1, opt)?);
    // 2: đoạn căn đều, ngắn lại
    let p2 = ed.paragraph_at(0, 100.0, 651.0).unwrap();
    println!("[2] {:?}", ed.replace_paragraph(&p2, "Đoạn văn căn đều hai bên: các phòng ban nộp báo cáo trước ngày mười lăm hằng tháng, kèm bảng số liệu chi tiết. Báo cáo nộp chậm sẽ được xem xét ở kỳ sau.\nDòng mới sau xuống dòng cứng.", opt)?);
    // 3: đoạn trong ô bảng, dài hơn -> vẫn nằm trong ô
    let p3 = ed.paragraph_at(0, 250.0, 580.0).unwrap();
    println!("[3] lines={} {:?}", p3.lines.len(), ed.replace_paragraph(&p3, "Ghi chú trong ô bảng có nhiều dòng chữ, cần giữ nguyên khung của ô khi sửa nội dung, kể cả khi người dùng viết thêm một câu khá dài.", opt)?);
    ed.render(0, 1240)?.save(out.join("pa_after.png"))?;
    ed.undo()?;
    ed.save(Some(&out.join("pa_out.pdf")))?;
    Ok(())
}
