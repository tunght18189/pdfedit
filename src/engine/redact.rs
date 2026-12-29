//! Bôi đen (redaction): gỡ HẲN nội dung trong vùng khỏi file, không chỉ che lên.
//!
//! Hai bước như Acrobat: đánh dấu vùng ([`RedactMark`], chỉ nằm trong bộ nhớ) rồi áp dụng.
//! Khi áp dụng, trên từng trang:
//! - đối tượng nằm gọn trong vùng: gỡ khỏi trang;
//! - ảnh thường: tô đen điểm ảnh;
//! - đối tượng bị vùng cắt ngang: đổi thành ảnh đã khoét vùng đó; chữ còn lại ngoài vùng được đặt
//!   lại bằng lớp chữ ẩn để vẫn tìm / chép được;
//! - gỡ xong đọc lại chữ của trang, nếu còn sót thì thay cả trang bằng ảnh.
//!
//! PDFium không đụng tới dữ liệu ẩn (chú thích, ô biểu mẫu, `/ActualText`, cây cấu trúc, ảnh cũ còn
//! nằm trong tài nguyên) nên [`clean`] dọn tiếp bằng `lopdf`.

use super::nested::{
    Kind, NESTED, Scanner, Token, name_of, page_data, page_resources, resolve, stream_data,
    sub_dict, walk_objects,
};
use super::*;
use crate::ocr::{OcrLine, OcrResult, OcrWord};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Độ phân giải khi phải đổi nội dung thành ảnh.
const DPI: f32 = 300.0;
/// Đường vẽ tối đa ngần này đoạn (đường kẻ, ô chữ nhật) không mang thông tin: bị cắt ngang thì để yên.
const PLAIN_PATH: u32 = 5;
const MAX_FORMS: usize = 12;

/// Vùng chờ bôi đen, toạ độ trang.
#[derive(Clone, Debug)]
pub struct RedactMark {
    pub page: usize,
    pub region: Region,
}

/// Kết quả áp dụng.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RedactReport {
    pub areas: usize,
    pub pages: usize,
    /// số trang phải chuyển hẳn thành ảnh
    pub rasterized: usize,
}

enum Action {
    Remove,
    /// tô đen điểm ảnh
    Pixels,
    /// đổi đối tượng thành ảnh đã khoét
    Raster,
}

/// Hộp ký tự bị vùng che đủ nhiều để coi là đã xoá.
fn covered(b: &R, regions: &[Region]) -> bool {
    regions.iter().any(|g| {
        let r = g.bbox();
        let w = b.x1.min(r.x1) - b.x0.max(r.x0);
        let h = b.y1.min(r.y1) - b.y0.max(r.y0);
        w > b.w() * 0.05 && h > b.h() * 0.2
    })
}

fn touches(b: &R, regions: &[Region]) -> bool {
    regions.iter().any(|g| b.overlaps(&g.bbox()))
}

fn encloses(b: &R, regions: &[Region]) -> bool {
    regions.iter().any(|g| match g {
        Region::Rect(r) => b.inside(r),
        // đa giác lõm có thể chừa phần giữa: chỉ tính khi bốn góc và tâm đều nằm trong
        Region::Poly(_) => {
            let c = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
            b.corners()
                .iter()
                .chain([&c])
                .all(|&(x, y)| g.contains(x, y))
        }
    })
}

/// Tô `px` lên mọi điểm của ảnh (nằm ở khung `rect` của trang) thuộc vùng.
fn paint_regions(img: &mut RgbaImage, rect: &R, g: &PageGeom, regions: &[Region], px: Rgba<u8>) {
    let d = rect.transform(&g.to_disp);
    let (kx, ky) = (d.w() / img.width() as f32, d.h() / img.height() as f32);
    for r in regions {
        let b = r.bbox().transform(&g.to_disp);
        let x0 = ((b.x0 - d.x0) / kx).floor().max(0.0) as u32;
        let y0 = ((b.y0 - d.y0) / ky).floor().max(0.0) as u32;
        let x1 = (((b.x1 - d.x0) / kx).ceil().max(0.0) as u32).min(img.width());
        let y1 = (((b.y1 - d.y0) / ky).ceil().max(0.0) as u32).min(img.height());
        let whole = matches!(r, Region::Rect(_));
        for y in y0..y1 {
            for x in x0..x1 {
                let (px_x, px_y) = g
                    .to_page
                    .apply(d.x0 + (x as f32 + 0.5) * kx, d.y0 + (y as f32 + 0.5) * ky);
                // hình chữ nhật: xoá cả điểm ảnh nằm ngay mép
                if whole || r.contains(px_x, px_y) {
                    img.put_pixel(x, y, px);
                }
            }
        }
    }
}

impl Editor {
    pub fn redact_marks(&self) -> &[RedactMark] {
        &self.redact_marks
    }

    /// Đánh dấu thêm vùng chờ bôi đen (một bước hoàn tác). Trả về số vùng đã thêm.
    pub fn add_redact_marks(&mut self, marks: Vec<RedactMark>) -> usize {
        let n = self.page_count();
        let new: Vec<RedactMark> = marks
            .into_iter()
            .filter(|m| m.page < n && m.region.is_valid())
            .collect();
        if !new.is_empty() {
            self.push_undo(Undo::Marks(self.redact_marks.clone()));
            self.redact_marks.extend(new.iter().cloned());
        }
        new.len()
    }

    /// Bỏ vùng đánh dấu tại một điểm của trang (vùng thêm sau được bỏ trước).
    pub fn remove_redact_mark_at(&mut self, page: usize, x: f32, y: f32) -> bool {
        let hit = self
            .redact_marks
            .iter()
            .rposition(|m| m.page == page && m.region.contains(x, y));
        if let Some(i) = hit {
            self.push_undo(Undo::Marks(self.redact_marks.clone()));
            self.redact_marks.remove(i);
        }
        hit.is_some()
    }

    pub fn clear_redact_marks(&mut self) {
        if !self.redact_marks.is_empty() {
            let old = std::mem::take(&mut self.redact_marks);
            self.push_undo(Undo::Marks(old));
        }
    }

    pub(super) fn remap_marks(&mut self, f: &impl Fn(usize) -> Option<usize>) {
        self.redact_marks.retain_mut(|m| match f(m.page) {
            Some(p) => {
                m.page = p;
                true
            }
            None => false,
        });
    }

    /// Áp dụng mọi vùng đã đánh dấu (một bước hoàn tác). Làm trên bản sao: lỗi giữa chừng thì tài
    /// liệu và các vùng đánh dấu giữ nguyên.
    pub fn apply_redactions(&mut self) -> Result<RedactReport> {
        if self.encrypted {
            return Err(anyhow!(
                "Tài liệu có mật khẩu: hãy dùng Bảo vệ → Gỡ mật khẩu (lưu bản mới), mở bản đó rồi bôi đen"
            ));
        }
        let mut by_page: BTreeMap<usize, Vec<Region>> = BTreeMap::new();
        for m in &self.redact_marks {
            by_page.entry(m.page).or_default().push(m.region.clone());
        }
        let mut report = RedactReport {
            areas: self.redact_marks.len(),
            pages: by_page.len(),
            rasterized: 0,
        };
        if by_page.is_empty() {
            return Ok(report);
        }
        let pages = self.page_count();
        let copy = self
            .pdfium
            .load_pdf_from_byte_vec(self.doc.save_to_bytes()?, None)?;
        let mut w = Editor::from_doc(self.pdfium, copy, None);
        w.no_subset = self.no_subset;
        if w.page_count() != pages {
            return Err(anyhow!("Ghi lại tài liệu không đủ trang"));
        }
        for (&page, regions) in &by_page {
            let before = self.page_search_text(page);
            let done = w.redact_page(page, regions).unwrap_or(false);
            w.bump(page);
            if !done || w.text_left(page, regions) {
                w.redact_as_image(self, page, regions)?;
                w.bump(page);
                if w.text_left(page, regions) {
                    return Err(anyhow!("Không gỡ hết được chữ ở trang {}", page + 1));
                }
                report.rasterized += 1;
            }
            // lớp chữ ẩn chỉ để tiện tìm kiếm: thiếu font thì bỏ qua
            let _ = w.restore_text(page, regions, &before);
            w.bump(page);
        }
        let bytes = clean(&w.doc.save_to_bytes()?, &by_page)?;
        let doc = self.pdfium.load_pdf_from_byte_vec(bytes, None)?;
        if doc.pages().len() as usize != pages {
            return Err(anyhow!("Ghi lại tài liệu không đủ trang"));
        }
        let old = std::mem::replace(&mut self.doc, doc);
        let marks = std::mem::take(&mut self.redact_marks);
        self.push_undo(Undo::Whole {
            backup: old,
            outline: self.outline.clone(),
            marks,
        });
        self.font_cache.clear();
        self.bump_all();
        Ok(report)
    }

    /// Còn chữ đọc được nằm trong vùng không.
    fn text_left(&self, page: usize, regions: &[Region]) -> bool {
        let t = self.page_search_text(page);
        t.chars.iter().zip(&t.boxes).any(|(c, b)| {
            c.is_alphanumeric()
                && b.is_some_and(|b| {
                    let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
                    regions.iter().any(|r| r.contains(x, y))
                })
        })
    }

    /// Gỡ nội dung trong vùng, giữ phần còn lại ở dạng gốc. `false` = có thứ không gỡ riêng được.
    fn redact_page(&mut self, page: usize, regions: &[Region]) -> Result<bool> {
        // chữ trong form lồng nhau: đưa ra cấp trang để gỡ từng đoạn thay vì đổi cả form thành ảnh
        let mut inner = vec![];
        self.walk_page(page, &mut |l| {
            if let Some(i) = l.index.filter(|&i| i >= NESTED)
                && l.bounds().is_none_or(|b| touches(&b, regions))
            {
                inner.push(i);
            }
        })?;
        if !inner.is_empty() {
            let _ = self.lift(page, &inner);
            self.bump(page);
        }

        let mut todo: Vec<(usize, Action)> = vec![];
        {
            let p = self.doc.pages().get(page as i32)?;
            // form (theo thứ tự trên trang) có nội dung thật nằm trong vùng
            let mut hit_forms: HashSet<usize> = HashSet::new();
            walk_objects(&p, &mut |l| {
                let Some(&form) = l.path.first() else { return };
                let plain = l
                    .obj
                    .as_path_object()
                    .is_some_and(|p| p.segments().len() <= PLAIN_PATH);
                if !plain && l.bounds().is_none_or(|b| touches(&b, regions)) {
                    hit_forms.insert(form);
                }
            });
            let mut forms = 0;
            for i in 0..p.objects().len() {
                let o = p.objects().get(i)?;
                let is_form = o.as_x_object_form_object().is_some();
                if is_form {
                    forms += 1;
                }
                let Ok(q) = o.bounds() else {
                    return Ok(false);
                };
                let b = quad_to_r(&q);
                if is_form {
                    if hit_forms.contains(&(forms - 1)) {
                        todo.push((i, Action::Raster));
                    }
                    continue;
                }
                if !touches(&b, regions) {
                    continue;
                }
                if encloses(&b, regions) {
                    todo.push((i, Action::Remove));
                } else if o.as_image_object().is_some() {
                    // ảnh có mặt nạ: chữ có thể nằm trong chính mặt nạ, phải vẽ ra rồi mới khoét
                    let masked = self.image_is_masked(page, i)?;
                    todo.push((
                        i,
                        if masked {
                            Action::Raster
                        } else {
                            Action::Pixels
                        },
                    ));
                } else if o
                    .as_path_object()
                    .is_none_or(|p| p.segments().len() > PLAIN_PATH)
                {
                    todo.push((i, Action::Raster));
                }
            }
        }

        // từ trên xuống để chỉ số các đối tượng chưa xử lý không đổi
        for (i, act) in todo.into_iter().rev() {
            match act {
                Action::Remove => self.remove_at(page, i)?,
                Action::Pixels => {
                    let (raw, m, jpeg) = {
                        let p = self.doc.pages().get(page as i32)?;
                        let o = p.objects().get(i)?;
                        let img = o
                            .as_image_object()
                            .ok_or_else(|| anyhow!("Đối tượng không còn là ảnh"))?;
                        (
                            img.get_raw_image()?,
                            to_affine(&img.matrix()?),
                            img.filters().iter().any(|f| f.name().contains("DCT")),
                        )
                    };
                    let mut cur: Option<DynamicImage> = None;
                    for r in regions {
                        if let Some(n) = erase_in_image(cur.as_ref().unwrap_or(&raw), &m, r, [0; 3])
                        {
                            cur = Some(n);
                        }
                    }
                    if let Some(img) = cur {
                        if jpeg {
                            self.replace_image(page, i, &img, true)?;
                        } else {
                            self.swap_image(page, i, &m, &img)?;
                        }
                    }
                }
                Action::Raster => self.punch_object(page, i, regions)?,
            }
        }
        self.draw_black(page, regions)?;
        Ok(true)
    }

    /// Ảnh có phần không hiện ra (mặt nạ, đường cắt, xoay nghiêng): xem bằng cách vẽ riêng nó.
    /// Đừng dùng `get_processed_image`: nó đổi ma trận ảnh của trang đang mở rồi không trả lại.
    fn image_is_masked(&self, page: usize, index: usize) -> Result<bool> {
        let (img, _) = self.render_object_at(page, index, 100.0)?;
        let (w, h) = img.dimensions();
        // bỏ qua viền răng cưa
        let inner = |v: u32, n: u32| n < 8 || (v >= 2 && v + 2 < n);
        let clear = img
            .enumerate_pixels()
            .filter(|(x, y, p)| p[3] < 250 && inner(*x, w) && inner(*y, h))
            .count();
        Ok(clear * 200 > (w * h) as usize)
    }

    /// Thay ảnh bằng đối tượng mới, cùng chỗ cùng lớp.
    fn swap_image(
        &mut self,
        page: usize,
        index: usize,
        m: &Affine,
        img: &DynamicImage,
    ) -> Result<()> {
        let mut obj = PdfPageImageObject::new(&self.doc, img)?;
        obj.transform(m.a, m.b, m.c, m.d, m.e, m.f)?;
        let mut p = self.doc.pages().get(page as i32)?;
        p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        p.objects_mut().remove_object_at_index(index)?;
        p.objects_mut()
            .insert_object_at_index(index, PdfPageObject::Image(obj))?;
        p.regenerate_content()?;
        Ok(())
    }

    fn remove_at(&mut self, page: usize, index: usize) -> Result<()> {
        let mut p = self.doc.pages().get(page as i32)?;
        p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        p.objects_mut().remove_object_at_index(index)?;
        p.regenerate_content()?;
        Ok(())
    }

    /// Đổi một đối tượng thành ảnh của chính nó, khoét bỏ phần nằm trong vùng.
    fn punch_object(&mut self, page: usize, index: usize, regions: &[Region]) -> Result<()> {
        let g = self.geom(page)?;
        let bounds = {
            let p = self.doc.pages().get(page as i32)?;
            quad_to_r(&p.objects().get(index)?.bounds()?)
        };
        let dpi = self
            .effective_dpi_of(page, Some(index), &bounds)
            .clamp(DPI, 600.0);
        let (mut img, rect) = self.render_object_at(page, index, dpi)?;
        paint_regions(&mut img, &rect, &g, regions, Rgba([0; 4]));
        self.remove_at(page, index)?;
        if img.pixels().all(|p| p[3] == 0) {
            return Ok(()); // chữ ẩn, hoặc không còn gì
        }
        let at = self.add_image_no_undo(page, &img, rect)?;
        if at != index {
            let mut p = self.doc.pages().get(page as i32)?;
            p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            let o = p.objects_mut().remove_object_at_index(at)?;
            p.objects_mut().insert_object_at_index(index, o)?;
            p.regenerate_content()?;
        }
        Ok(())
    }

    fn draw_black(&mut self, page: usize, regions: &[Region]) -> Result<()> {
        let mut p = self.doc.pages().get(page as i32)?;
        for r in regions {
            let v = match r {
                Region::Rect(r) => r.corners().to_vec(),
                Region::Poly(v) => v.clone(),
            };
            let (x, y) = v[0];
            let black = PdfColor::new(0, 0, 0, 255);
            let mut path =
                PdfPagePathObject::new(&self.doc, pts(x), pts(y), None, None, Some(black))?;
            for &(x, y) in &v[1..] {
                path.line_to(pts(x), pts(y))?;
            }
            path.close_path()?;
            p.objects_mut().add_path_object(path)?;
        }
        p.regenerate_content()?;
        Ok(())
    }

    /// Phương án chắc chắn: thay toàn bộ nội dung trang bằng ảnh đã bôi đen, vẽ từ `src` (bản gốc).
    fn redact_as_image(&mut self, src: &Editor, page: usize, regions: &[Region]) -> Result<()> {
        let g = src.geom(page)?;
        let full = R {
            x0: 0.0,
            y0: 0.0,
            x1: g.disp_w,
            y1: g.disp_h,
        }
        .transform(&g.to_page);
        let mut img = src.ocr_image(page, DPI)?;
        paint_regions(&mut img, &full, &g, regions, Rgba([0, 0, 0, 255]));
        {
            let mut p = self.doc.pages().get(page as i32)?;
            p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            for i in (0..p.objects().len()).rev() {
                p.objects_mut().remove_object_at_index(i)?;
            }
            p.regenerate_content()?;
        }
        self.add_image_no_undo(page, &img, full)?;
        Ok(())
    }

    /// Chữ ngoài vùng đã mất theo đối tượng bị đổi thành ảnh: đặt lại bằng lớp chữ ẩn.
    fn restore_text(&mut self, page: usize, regions: &[Region], before: &PageText) -> Result<()> {
        let after = self.page_search_text(page);
        let mut have: HashMap<char, Vec<R>> = HashMap::new();
        for (c, b) in after.chars.iter().zip(&after.boxes) {
            if let Some(b) = b {
                have.entry(*c).or_default().push(*b);
            }
        }
        let still = |c: char, b: &R| {
            have.get(&c).is_some_and(|v| {
                v.iter()
                    .any(|o| (o.x0 - b.x0).abs() < 1.5 && (o.y0 - b.y0).abs() < 1.5)
            })
        };
        let g = self.geom(page)?;
        // toạ độ của `OcrResult` là điểm ảnh nguyên: phóng lên cho đủ mịn
        let (width, height) = (
            (g.disp_w * 10.0).round().max(1.0),
            (g.disp_h * 10.0).round().max(1.0),
        );
        let (kx, ky) = (width / g.disp_w, height / g.disp_h);
        let mut lines: Vec<OcrLine> = vec![];
        // từ đang gom; `join`: từ kế tiếp nối vào dòng đang có
        let mut word: Option<OcrWord> = None;
        let mut join = false;
        let flush = |word: &mut Option<OcrWord>, join: &mut bool, lines: &mut Vec<OcrLine>| {
            let Some(w) = word.take() else { return };
            let h = w.bbox[3] - w.bbox[1];
            let next = |l: &OcrLine| {
                (l.bbox[3] - w.bbox[3]).abs() < h * 0.3 && w.bbox[0] >= l.bbox[2] - h * 0.3
            };
            match lines.last_mut().filter(|l| *join && next(l)) {
                Some(l) => {
                    l.bbox[2] = w.bbox[2];
                    l.words.push(w);
                }
                None => lines.push(OcrLine {
                    bbox: w.bbox,
                    baseline: w.bbox[3] - h * 0.2,
                    size: h / 1.15,
                    words: vec![w],
                }),
            }
            *join = true;
        };
        for (&c, b) in before.chars.iter().zip(&before.boxes) {
            let keep = match b {
                _ if c.is_whitespace() || c.is_control() => None,
                Some(b) if !covered(b, regions) && !still(c, b) => Some(b.transform(&g.to_disp)),
                _ => {
                    // chữ bị xoá (hoặc vẫn còn trên trang): không nối dòng qua chỗ này
                    flush(&mut word, &mut join, &mut lines);
                    join = false;
                    continue;
                }
            };
            let Some(d) = keep else {
                flush(&mut word, &mut join, &mut lines);
                continue;
            };
            let d = [d.x0 * kx, d.y0 * ky, d.x1 * kx, d.y1 * ky];
            let h = d[3] - d[1];
            if let Some(w) = &mut word
                && (w.bbox[3] - d[3]).abs() < h * 0.3
                && (d[0] - w.bbox[2]).abs() < h * 0.5
            {
                w.text.push(c);
                w.bbox[1] = w.bbox[1].min(d[1]);
                w.bbox[2] = w.bbox[2].max(d[2]);
                continue;
            }
            flush(&mut word, &mut join, &mut lines);
            word = Some(OcrWord {
                text: c.to_string(),
                bbox: d,
                conf: 100.0,
            });
        }
        flush(&mut word, &mut join, &mut lines);
        let res = OcrResult {
            width: width as u32,
            height: height as u32,
            lines,
        };
        self.apply_ocr_no_undo(page, &res, false)?;
        Ok(())
    }
}

// ============================================================================ dọn dữ liệu ẩn

/// Khoá mang bản chữ thay thế của nội dung.
const TEXT_KEYS: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];

fn rect_of(doc: &Document, d: &Dictionary) -> Option<R> {
    let a = resolve(doc, d.get(b"Rect").ok()?).as_array().ok()?;
    let v: Vec<f32> = a
        .iter()
        .filter_map(|o| resolve(doc, o).as_float().ok())
        .collect();
    match v[..] {
        [a, b, c, d] => Some(R::from_points(&[(a, b), (c, d)])),
        _ => None,
    }
}

/// Gỡ chú thích, liên kết và ô biểu mẫu chạm vùng. `gone`: các đối tượng phải xoá hẳn.
fn drop_annots(
    doc: &mut Document,
    page: ObjectId,
    regions: &[Region],
    gone: &mut HashSet<ObjectId>,
) -> Result<()> {
    let list = match doc.get_dictionary(page)?.get(b"Annots") {
        Ok(o) => resolve(doc, o).as_array().cloned().unwrap_or_default(),
        Err(_) => return Ok(()),
    };
    let mut drop = vec![false; list.len()];
    for (k, o) in list.iter().enumerate() {
        let Ok(d) = resolve(doc, o).as_dict() else {
            continue;
        };
        if rect_of(doc, d).is_some_and(|r| touches(&r, regions)) {
            drop[k] = true;
            gone.extend(o.as_reference().ok());
            gone.extend(d.get(b"Popup").and_then(Object::as_reference).ok());
        }
    }
    // trả lời / khung nổi của chú thích đã gỡ
    loop {
        let mut more = false;
        for (k, o) in list.iter().enumerate() {
            let Ok(d) = resolve(doc, o).as_dict() else {
                continue;
            };
            let id = o.as_reference().ok();
            let tied = [&b"IRT"[..], b"Parent"].iter().any(|key| {
                // /Parent của ô biểu mẫu là trường cha, không phải chú thích
                (*key == b"IRT" || !d.has(b"FT"))
                    && d.get(key)
                        .and_then(Object::as_reference)
                        .is_ok_and(|p| gone.contains(&p))
            });
            if !drop[k] && (tied || id.is_some_and(|i| gone.contains(&i))) {
                drop[k] = true;
                more = true;
                gone.extend(id);
            }
        }
        if !more {
            break;
        }
    }
    let left: Vec<Object> = list
        .into_iter()
        .zip(drop)
        .filter_map(|(o, d)| (!d).then_some(o))
        .collect();
    doc.get_dictionary_mut(page)?.set("Annots", left);
    Ok(())
}

/// Bỏ các trường biểu mẫu đã mất hết ô nhập (giá trị `/V` nằm ở trường, không ở ô). Trả về các mục
/// còn lại của danh sách.
fn prune_fields(
    doc: &mut Document,
    list: Vec<Object>,
    gone: &mut HashSet<ObjectId>,
    depth: usize,
) -> Vec<Object> {
    let mut out = vec![];
    for o in list {
        let Ok(id) = o.as_reference() else {
            out.push(o);
            continue;
        };
        if gone.contains(&id) {
            continue;
        }
        let kids = doc
            .get_dictionary(id)
            .ok()
            .and_then(|d| resolve(doc, d.get(b"Kids").ok()?).as_array().ok().cloned());
        if let Some(kids) = kids.filter(|k| !k.is_empty() && depth < 32) {
            let left = prune_fields(doc, kids, gone, depth + 1);
            if left.is_empty() {
                gone.insert(id);
                continue;
            }
            if let Ok(d) = doc.get_dictionary_mut(id) {
                d.set("Kids", left);
            }
        }
        out.push(o);
    }
    out
}

/// Bỏ từ điển thuộc tính viết thẳng trong `BDC` / `DP` (có thể chứa `/ActualText`).
fn strip_marked_text(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut copied = 0;
    let mut last: Option<Token> = None;
    let mut sc = Scanner { d: data, pos: 0 };
    while let Some(t) = sc.next() {
        if t.kind == Kind::Word {
            match &data[t.from..t.to] {
                b"BI" => sc.skip_inline_image(),
                b"BDC" | b"DP" => {
                    if let Some(d) = last.filter(|d| d.kind == Kind::Dict) {
                        out.extend_from_slice(&data[copied..d.from]);
                        out.extend_from_slice(b"<<>>");
                        copied = d.to;
                    }
                }
                _ => {}
            }
        }
        last = Some(t);
    }
    out.extend_from_slice(&data[copied..]);
    out
}

/// Tên tài nguyên mà dòng lệnh thật sự gọi.
#[derive(Default)]
struct Used {
    xobjects: HashSet<Vec<u8>>,
    props: HashSet<Vec<u8>>,
}

/// Gom tên được gọi, tính cả form con mượn tài nguyên của cha.
fn used_names(doc: &Document, data: &[u8], res: &Dictionary, depth: usize, out: &mut Used) {
    let xo = sub_dict(doc, res, b"XObject");
    let mut last: Option<Token> = None;
    let mut sc = Scanner { d: data, pos: 0 };
    while let Some(t) = sc.next() {
        match &data[t.from..t.to] {
            b"BI" if t.kind == Kind::Word => sc.skip_inline_image(),
            b"Do" => {
                if let Some(n) = last.filter(|n| n.kind == Kind::Name) {
                    let name = name_of(&data[n.from..n.to]);
                    if out.xobjects.insert(name.clone())
                        && depth < MAX_FORMS
                        && let Some(s) = xo
                            .get(&name)
                            .ok()
                            .and_then(|o| resolve(doc, o).as_stream().ok())
                        && is_form(doc, s)
                        && !s.dict.has(b"Resources")
                        && let Ok(d) = stream_data(s)
                    {
                        used_names(doc, &d, res, depth + 1, out);
                    }
                }
            }
            b"BDC" | b"DP" => {
                if let Some(n) = last.filter(|n| n.kind == Kind::Name) {
                    out.props.insert(name_of(&data[n.from..n.to]));
                }
            }
            _ => {}
        }
        last = Some(t);
    }
}

fn is_form(doc: &Document, s: &Stream) -> bool {
    s.dict
        .get(b"Subtype")
        .and_then(|o| resolve(doc, o).as_name())
        .is_ok_and(|n| n == b"Form")
}

/// Tài nguyên chỉ còn những XObject / thuộc tính được dùng, để ảnh, form, chữ thay thế của phần đã gỡ
/// không nằm lại trong file.
fn trim_resources(doc: &Document, data: &[u8], res: &mut Dictionary, strip_text: bool) {
    let mut used = Used::default();
    used_names(doc, data, res, 0, &mut used);
    for (key, names) in [
        (&b"XObject"[..], &used.xobjects),
        (b"Properties", &used.props),
    ] {
        let old = sub_dict(doc, res, key);
        if old.is_empty() {
            continue;
        }
        let mut new = Dictionary::new();
        for (k, v) in old.iter().filter(|(k, _)| names.contains(k.as_slice())) {
            new.set(k.clone(), v.clone());
        }
        res.set(key, new);
    }
    if strip_text {
        let mut props = sub_dict(doc, res, b"Properties");
        for (_, v) in props.iter_mut() {
            if let Ok(d) = resolve(doc, v).as_dict()
                && TEXT_KEYS.iter().any(|k| d.has(k))
            {
                let mut d = d.clone();
                for k in TEXT_KEYS {
                    d.remove(k);
                }
                *v = Object::Dictionary(d);
            }
        }
        if !props.is_empty() {
            res.set("Properties", props);
        }
    }
}

/// Các form mà trang vẽ tới, kể cả lồng nhau.
fn reach_forms(doc: &Document, res: &Dictionary, depth: usize, out: &mut HashSet<ObjectId>) {
    for (_, o) in sub_dict(doc, res, b"XObject").iter() {
        if let (Ok(id), Ok(s)) = (o.as_reference(), resolve(doc, o).as_stream())
            && is_form(doc, s)
            && out.insert(id)
            && depth < MAX_FORMS
        {
            reach_forms(doc, &sub_dict(doc, &s.dict, b"Resources"), depth + 1, out);
        }
    }
}

fn new_stream(dict: Dictionary, data: Vec<u8>) -> Stream {
    let mut s = Stream::new(dict, data);
    let _ = s.compress();
    s
}

/// PDFium luôn ghi ảnh mới thành RGB kèm mặt nạ: bỏ mặt nạ đục hoàn toàn, ảnh toàn xám thì lưu xám
/// (file scan không phình to). `None` = để nguyên.
fn slim_image(doc: &Document, s: &Stream) -> Option<Stream> {
    let name = |k: &[u8]| resolve(doc, s.dict.get(k).ok()?).as_name().ok();
    if name(b"Subtype") != Some(b"Image")
        || name(b"ColorSpace") != Some(b"DeviceRGB")
        || name(b"Filter") != Some(b"FlateDecode")
        || s.dict.has(b"DecodeParms")
        || s.dict
            .get(b"BitsPerComponent")
            .and_then(Object::as_i64)
            .ok()
            != Some(8)
    {
        return None;
    }
    let mask = resolve(doc, s.dict.get(b"SMask").ok()?).as_stream().ok()?;
    if stream_data(mask).ok()?.iter().any(|&v| v != 255) {
        return None;
    }
    let mut dict = s.dict.clone();
    dict.remove(b"SMask");
    let data = stream_data(s).ok()?;
    let (px, rest) = data.as_chunks::<3>();
    if !rest.is_empty() || px.iter().any(|p| p[0] != p[1] || p[1] != p[2]) {
        let mut s = s.clone();
        s.dict = dict;
        return Some(s);
    }
    dict.remove(b"Filter");
    dict.set("ColorSpace", Object::Name(b"DeviceGray".to_vec()));
    Some(new_stream(dict, px.iter().map(|p| p[0]).collect()))
}

/// Dọn mọi thứ ngoài nội dung trang có thể còn giữ phần đã bôi đen.
fn clean(bytes: &[u8], by_page: &BTreeMap<usize, Vec<Region>>) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(bytes)?;
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut gone = HashSet::new();
    for (&i, regions) in by_page {
        let id = *pages.get(i).ok_or_else(|| anyhow!("Không thấy trang"))?;
        drop_annots(&mut doc, id, regions, &mut gone)?;
        let d = doc.get_dictionary_mut(id)?;
        for k in [&b"Thumb"[..], b"PieceInfo", b"Metadata"] {
            d.remove(k);
        }
    }

    // biểu mẫu
    let form = doc.catalog()?.get(b"AcroForm").ok().cloned();
    if !gone.is_empty()
        && let Some(form) = form
    {
        let mut d = resolve(&doc, &form).as_dict().cloned().unwrap_or_default();
        let list = d
            .get(b"Fields")
            .ok()
            .and_then(|o| resolve(&doc, o).as_array().ok().cloned())
            .unwrap_or_default();
        let left = prune_fields(&mut doc, list, &mut gone, 0);
        d.set("Fields", left);
        d.remove(b"XFA"); // bản XML chép lại mọi giá trị
        d.remove(b"CO");
        match form {
            Object::Reference(id) => {
                doc.objects.insert(id, Object::Dictionary(d));
            }
            _ => doc.catalog_mut()?.set("AcroForm", d),
        }
    }
    for id in &gone {
        doc.objects.remove(id);
    }

    // cây cấu trúc (trợ năng) chép lại chữ và mô tả ảnh
    let cat = doc.catalog_mut()?;
    for k in [&b"StructTreeRoot"[..], b"MarkInfo", b"PieceInfo"] {
        cat.remove(k);
    }

    // nội dung và tài nguyên từng trang
    let mut marked_forms = HashSet::new();
    for (i, &id) in pages.iter().enumerate() {
        let mut res = page_resources(&doc, id)?;
        let redacted = by_page.contains_key(&i);
        let mut data = match page_data(&doc, id) {
            Ok(d) => d,
            // không đọc được thì cũng không dọn được: trang có bôi đen phải dừng lại
            Err(e) if redacted => return Err(e),
            Err(_) => {
                doc.get_dictionary_mut(id)?.set("Resources", res);
                continue;
            }
        };
        if redacted {
            data = strip_marked_text(&data);
        }
        trim_resources(&doc, &data, &mut res, redacted);
        if redacted {
            for (_, o) in sub_dict(&doc, &res, b"XObject").iter() {
                if let (Ok(id), Ok(s)) = (o.as_reference(), resolve(&doc, o).as_stream())
                    && let Some(s) = slim_image(&doc, s)
                {
                    doc.objects.insert(id, Object::Stream(s));
                }
            }
            reach_forms(&doc, &res, 0, &mut marked_forms);
            let s = doc.add_object(new_stream(Dictionary::new(), data));
            doc.get_dictionary_mut(id)?.set("Contents", s);
        }
        doc.get_dictionary_mut(id)?.set("Resources", res);
    }
    let forms: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| o.as_stream().is_ok_and(|s| is_form(&doc, s)))
        .map(|(id, _)| *id)
        .collect();
    for id in forms {
        let Some(mut s) = doc
            .objects
            .get(&id)
            .and_then(|o| o.as_stream().ok())
            .cloned()
        else {
            continue;
        };
        let marked = marked_forms.contains(&id);
        let mut data = match stream_data(&s) {
            Ok(d) => d,
            Err(e) if marked => return Err(e),
            Err(_) => continue,
        };
        if s.dict.has(b"Resources") {
            let mut res = sub_dict(&doc, &s.dict, b"Resources");
            trim_resources(&doc, &data, &mut res, marked);
            s.dict.set("Resources", res);
        }
        if marked {
            data = strip_marked_text(&data);
            for k in [&b"Filter"[..], b"DecodeParms", b"PieceInfo", b"Metadata"] {
                s.dict.remove(k);
            }
            s = new_stream(s.dict, data);
        }
        doc.objects.insert(id, Object::Stream(s));
    }
    // tài nguyên thừa kế đã chép về từng trang
    for o in doc.objects.values_mut() {
        if let Object::Dictionary(d) = o
            && d.get(b"Type")
                .and_then(Object::as_name)
                .is_ok_and(|n| n == b"Pages")
        {
            d.remove(b"Resources");
        }
    }

    doc.prune_objects();
    let mut out = Vec::with_capacity(bytes.len());
    doc.save_to(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    const PIXELS: [u8; 100] = {
        let mut v = [0; 100];
        let mut i = 0;
        while i < 100 {
            v[i] = (i * 37 % 251) as u8;
            i += 1;
        }
        v
    };

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Region {
        Region::Rect(R { x0, y0, x1, y1 })
    }

    fn mark(page: usize, region: Region) -> RedactMark {
        RedactMark { page, region }
    }

    /// Hai trang 500×500. Mọi thứ phải biến mất đều mang chữ SECRET.
    fn sample() -> Option<Editor> {
        let pdfium = init_pdfium().ok()?;
        let mut d = Document::with_version("1.5");
        let pages = d.new_object_id();
        let font = d.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        });
        let fonts = dictionary! { "F1" => font };
        let form = d.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 500.into(), 500.into()],
                "Resources" => dictionary! { "Font" => fonts.clone() },
            },
            b"BT /F1 20 Tf 50 200 Td (FormKeep) Tj ET\n\
              /Span <</ActualText (SECRET4)>> BDC BT /F1 20 Tf 300 200 Td (SECRET4) Tj ET EMC"
                .to_vec(),
        ));
        // ảnh xám 10×10, mỗi điểm một giá trị
        let image = d.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => 10, "Height" => 10,
                "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8,
            },
            PIXELS.to_vec(),
        ));
        // hai trang dùng chung tài nguyên, đặt ở nút cha
        let res = d.add_object(dictionary! {
            "Font" => fonts,
            "XObject" => dictionary! { "Fm" => form, "Im" => image },
            "Properties" => dictionary! {
                "P0" => dictionary! { "ActualText" => Object::string_literal("SECRET3b") },
            },
        });
        let c1 = d.add_object(Stream::new(
            dictionary! {},
            b"0.9 g 0 0 500 500 re f 0 g\n\
              BT /F1 20 Tf 50 400 Td (Name: SECRET1 tail) Tj ET\n\
              BT /F1 20 Tf 50 300 Td (Public) Tj ET\n\
              /Span <</ActualText (SECRET3)>> BDC BT /F1 20 Tf 300 300 Td (SECRET3) Tj ET EMC\n\
              /Span /P0 BDC BT /F1 20 Tf 300 330 Td (x) Tj ET EMC\n\
              /Fm Do\nq 100 0 0 100 50 50 cm /Im Do Q"
                .to_vec(),
        ));
        let c2 = d.add_object(Stream::new(
            dictionary! {},
            b"BT /F1 20 Tf 50 400 Td (Second page) Tj ET".to_vec(),
        ));
        let field = d.new_object_id();
        let link = d.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Link",
            "Rect" => vec![300.into(), 295.into(), 400.into(), 320.into()],
            "A" => dictionary! { "S" => "URI", "URI" => Object::string_literal("http://SECRET6") },
        });
        let widget = d.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "Parent" => field,
            "Rect" => vec![300.into(), 395.into(), 400.into(), 420.into()],
        });
        let note = d.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Text", "Contents" => Object::string_literal("KeepNote"),
            "Rect" => vec![450.into(), 10.into(), 470.into(), 30.into()],
        });
        d.objects.insert(
            field,
            Object::Dictionary(dictionary! {
                "FT" => "Tx", "T" => Object::string_literal("f"),
                "V" => Object::string_literal("SECRET5"), "Kids" => vec![widget.into()],
            }),
        );
        let p1 = d.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => c1,
            "Annots" => vec![link.into(), widget.into(), note.into()],
        });
        let p2 = d.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => c2,
        });
        d.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => vec![p1.into(), p2.into()], "Count" => 2,
                "MediaBox" => vec![0.into(), 0.into(), 500.into(), 500.into()],
                "Resources" => res,
            }),
        );
        let tree = d.add_object(dictionary! {
            "Type" => "StructTreeRoot",
            "K" => dictionary! { "S" => "P", "ActualText" => Object::string_literal("SECRET7") },
        });
        let root = d.add_object(dictionary! {
            "Type" => "Catalog", "Pages" => pages, "StructTreeRoot" => tree,
            "AcroForm" => dictionary! { "Fields" => vec![field.into()] },
        });
        d.trailer.set("Root", root);
        let mut bytes = vec![];
        d.save_to(&mut bytes).expect("ghi PDF mẫu");
        let doc = pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .expect("mở PDF mẫu");
        Some(Editor::from_doc(pdfium, doc, None))
    }

    /// Mọi chuỗi và luồng (đã giải nén) trong file.
    fn everything(ed: &Editor) -> Vec<Vec<u8>> {
        fn walk(o: &Object, out: &mut Vec<Vec<u8>>) {
            match o {
                Object::String(s, _) => out.push(s.clone()),
                Object::Array(a) => a.iter().for_each(|o| walk(o, out)),
                Object::Dictionary(d) => d.iter().for_each(|(_, o)| walk(o, out)),
                Object::Stream(s) => {
                    s.dict.iter().for_each(|(_, o)| walk(o, out));
                    out.push(stream_data(s).unwrap_or_else(|_| s.content.clone()));
                }
                _ => {}
            }
        }
        let bytes = ed.to_bytes().expect("ghi").0;
        let doc = Document::load_mem(&bytes).expect("đọc lại");
        let mut out = vec![bytes];
        doc.objects.values().for_each(|o| walk(o, &mut out));
        out
    }

    fn holds(all: &[Vec<u8>], s: &str) -> bool {
        let hex: String = s.bytes().map(|b| format!("{b:02X}")).collect();
        [s.to_string(), hex.clone(), hex.to_lowercase()]
            .iter()
            .any(|n| {
                all.iter()
                    .any(|v| v.windows(n.len()).any(|w| w == n.as_bytes()))
            })
    }

    #[test]
    fn go_that_khoi_file() {
        let Some(mut ed) = sample() else { return };
        assert!(holds(&everything(&ed), "SECRET"));
        let before = ed.render_px(0, 500, 500, false).expect("vẽ");
        let areas = [
            rect(112.0, 393.0, 205.0, 420.0), // cắt ngang dòng "Name: SECRET1 tail"
            rect(295.0, 290.0, 420.0, 350.0), // SECRET3, liên kết
            rect(295.0, 195.0, 420.0, 220.0), // chữ trong form
            rect(295.0, 390.0, 420.0, 425.0), // ô biểu mẫu
            rect(40.0, 40.0, 100.0, 160.0),   // nửa trái của ảnh
        ];
        let n = ed.add_redact_marks(areas.iter().map(|r| mark(0, r.clone())).collect());
        assert_eq!(n, 5);
        assert!(!ed.dirty, "mới đánh dấu thì chưa sửa gì");
        let rep = ed.apply_redactions().expect("áp dụng");
        assert_eq!(rep.rasterized, 0, "không phải đổi cả trang thành ảnh");
        assert!(ed.redact_marks().is_empty() && ed.dirty);

        let all = everything(&ed);
        for s in &all {
            if holds(std::slice::from_ref(s), "SECRET") {
                panic!("còn sót: {}", String::from_utf8_lossy(s));
            }
        }
        // ảnh gốc không còn nằm lại, phần ngoài vùng giữ đúng điểm ảnh cũ
        let has = |n: &[u8]| all.iter().any(|s| s.windows(n.len()).any(|w| w == n));
        assert!(!has(&PIXELS[..5]), "còn điểm ảnh gốc");
        assert!(has(&[&[0; 5], &PIXELS[5..10]].concat()));
        assert!(holds(&all, "KeepNote"));

        let text = ed.page_text(0);
        for keep in ["Name:", "tail", "Public", "FormKeep"] {
            assert!(text.contains(keep), "mất {keep:?}: {text:?}");
        }
        assert!(ed.page_text(1).contains("Second page"));

        // dòng "Name: … tail" thành ảnh nên răng cưa khác đi, không so từng điểm
        let line = rect(45.0, 390.0, 245.0, 425.0);
        let after = ed.render_px(0, 500, 500, false).expect("vẽ");
        let (mut black, mut diff) = (0, 0);
        for (x, y, p) in after.enumerate_pixels() {
            let (px, py) = (x as f32 + 0.5, 500.0 - y as f32 - 0.5);
            if areas.iter().any(|r| r.contains(px, py)) {
                black += (p[0] > 8) as u32;
            } else if !line.contains(px, py)
                && !areas.iter().any(|r| {
                    let b = r.bbox();
                    px > b.x0 - 2.0 && px < b.x1 + 2.0 && py > b.y0 - 2.0 && py < b.y1 + 2.0
                })
            {
                diff += ((p[0] as i32 - before.get_pixel(x, y)[0] as i32).abs() > 90) as u32;
            }
        }
        assert_eq!(black, 0, "vùng bôi đen phải đen kín");
        assert!(diff < 30, "phần ngoài vùng bị đổi: {diff} điểm");

        ed.undo().expect("hoàn tác");
        assert_eq!(ed.redact_marks().len(), 5);
        assert!(ed.page_text(0).contains("SECRET1"));
        ed.redo().expect("làm lại");
        assert!(ed.redact_marks().is_empty() && !ed.page_text(0).contains("SECRET"));
    }

    #[test]
    fn doi_ca_trang_thanh_anh() {
        let Some(src) = sample() else { return };
        let Some(mut ed) = sample() else { return };
        let area = [rect(112.0, 393.0, 205.0, 420.0)];
        let before = src.page_search_text(0);
        ed.redact_as_image(&src, 0, &area).expect("đổi thành ảnh");
        ed.bump(0);
        assert!(!ed.text_left(0, &area));
        assert_eq!(ed.objects(0).expect("đối tượng").len(), 1);
        ed.restore_text(0, &area, &before).expect("lớp chữ");
        ed.bump(0);
        let t = ed.page_text(0);
        assert!(t.contains("Public") && !t.contains("SECRET1"), "{t:?}");
    }

    #[test]
    fn vung_danh_dau_theo_trang() {
        let Some(mut ed) = sample() else { return };
        ed.add_redact_marks(vec![
            mark(0, rect(10.0, 10.0, 50.0, 50.0)),
            mark(1, rect(10.0, 10.0, 50.0, 50.0)),
            mark(9, rect(10.0, 10.0, 50.0, 50.0)),
        ]);
        let at = |ed: &Editor| -> Vec<usize> { ed.redact_marks().iter().map(|m| m.page).collect() };
        assert_eq!(at(&ed), [0, 1]);
        ed.insert_blank(1).expect("chèn");
        assert_eq!(at(&ed), [0, 2]);
        ed.delete_pages(&[0]).expect("xoá");
        assert_eq!(at(&ed), [1]);
        ed.undo().expect("hoàn tác");
        assert_eq!(at(&ed), [0, 2]);
        assert!(ed.remove_redact_mark_at(2, 20.0, 20.0));
        assert_eq!(at(&ed), [0]);
        ed.clear_redact_marks();
        ed.undo().expect("hoàn tác");
        assert_eq!(at(&ed), [0]);
    }
}
