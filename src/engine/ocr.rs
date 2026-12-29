//! Lớp chữ OCR trên trang scan.
//!
//! Sau khi nhận dạng, mỗi dòng (hoặc cụm từ cách xa nhau trên một dòng) thành một text object
//! **ẩn** (render mode Invisible) đặt đúng chỗ chữ trên ảnh: tìm kiếm / chọn / chép chữ được trong
//! mọi trình đọc. Khi sửa một dòng chữ ẩn bằng công cụ Sửa chữ, PdfEdit xoá chữ trên ảnh (tô màu
//! giấy) và đặt chữ mới hiện ra với màu mực ước tính từ ảnh.

use super::*;
use crate::fontmatch::{self, FontQuery};
use crate::ocr::OcrResult;

/// Họ font cho lớp chữ OCR (văn bản tiếng Việt thường dùng Times New Roman).
pub const OCR_FONT: &str = "Times New Roman";

impl Editor {
    /// Ảnh trang để OCR (không vẽ chú thích), độ phân giải `dpi`, cạnh dài tối đa 7000 px.
    pub fn ocr_image(&self, page: usize, dpi: f32) -> Result<RgbaImage> {
        let g = self.geom(page)?;
        let k = (dpi / 72.0).min(7000.0 / g.disp_w.max(g.disp_h));
        let (w, h) = ((g.disp_w * k).round() as i32, (g.disp_h * k).round() as i32);
        let p = self.doc.pages().get(page as i32)?;
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(w.max(16), h.max(16))
            .render_annotations(false);
        Ok(p.render_with_config(&cfg)?.as_image()?.to_rgba8())
    }

    /// Toàn bộ chữ của trang (cả lớp chữ OCR ẩn), theo thứ tự đọc của PDFium.
    pub fn page_text(&self, page: usize) -> String {
        // chữ trong form: `all()` của PDFium bỏ sót ký tự có /ActualText (vd. "ǒ")
        if self
            .text_runs_cached(page)
            .iter()
            .any(|r| r.index >= nested::NESTED)
        {
            let t = self.page_search_text(page);
            return t
                .chars
                .iter()
                .filter(|c| !matches!(c, '\r' | '\u{2}'))
                .collect();
        }
        let Ok(p) = self.doc.pages().get(page as i32) else {
            return String::new();
        };
        let Ok(t) = p.text() else {
            return String::new();
        };
        t.all().replace(['\r', '\u{2}'], "")
    }

    /// Trang có lớp chữ OCR (chữ ẩn) chưa.
    pub fn has_ocr_layer(&self, page: usize) -> bool {
        self.text_runs_cached(page).iter().any(|r| r.invisible)
    }

    /// Trang là ảnh scan: không có chữ thật (hiện) và có ảnh phủ phần lớn trang.
    pub fn page_is_scan(&self, page: usize) -> bool {
        let has_text = self
            .text_runs_cached(page)
            .iter()
            .any(|r| !r.invisible && !squash_ws(&r.text).is_empty());
        if has_text {
            return false;
        }
        let Ok(g) = self.geom(page) else { return false };
        let area = g.disp_w * g.disp_h;
        self.objects(page)
            .map(|v| {
                v.iter()
                    .any(|o| o.kind == ObjKind::Image && o.bounds.w() * o.bounds.h() > area * 0.4)
            })
            .unwrap_or(false)
    }

    /// Ghi kết quả OCR thành lớp chữ ẩn. `replace`: xoá lớp chữ OCR cũ của trang trước.
    /// Trả về số dòng đã thêm.
    pub fn apply_ocr(&mut self, page: usize, res: &OcrResult, replace: bool) -> Result<usize> {
        self.begin_page_edit(page)?;
        let r = self.apply_ocr_no_undo(page, res, replace);
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    pub(super) fn apply_ocr_no_undo(
        &mut self,
        page: usize,
        res: &OcrResult,
        replace: bool,
    ) -> Result<usize> {
        if replace {
            let mut p = self.doc.pages().get(page as i32)?;
            let n = p.objects().len();
            for i in (0..n).rev() {
                let inv = p
                    .objects()
                    .get(i)
                    .ok()
                    .and_then(|o| {
                        o.as_text_object()
                            .map(|t| t.render_mode() == PdfPageTextRenderMode::Invisible)
                    })
                    .unwrap_or(false);
                if inv {
                    p.objects_mut().remove_object_at_index(i)?;
                }
            }
            p.regenerate_content()?;
        }
        if res.lines.is_empty() || res.width == 0 {
            return Ok(0);
        }
        let g = self.geom(page)?;
        let (sx, sy) = (g.disp_w / res.width as f32, g.disp_h / res.height as f32);
        // các đoạn chữ: tách dòng ở chỗ hai từ cách nhau xa (cột bảng, nhãn – giá trị)
        struct Seg {
            text: String,
            x0: f32,
            x1: f32,
            base: f32,
            size: f32,
        }
        let mut segs: Vec<Seg> = vec![];
        for l in &res.lines {
            let size = l.size * sy;
            let base = l.baseline * sy;
            let mut cur: Option<Seg> = None;
            for w in &l.words {
                let (x0, x1) = (w.bbox[0] * sx, w.bbox[2] * sx);
                match cur.as_mut() {
                    Some(s) if x0 - s.x1 < size * 1.5 => {
                        s.text.push(' ');
                        s.text.push_str(&w.text);
                        s.x1 = x1;
                    }
                    _ => {
                        if let Some(s) = cur.take() {
                            segs.push(s);
                        }
                        cur = Some(Seg {
                            text: w.text.clone(),
                            x0,
                            x1,
                            base,
                            size,
                        });
                    }
                }
            }
            segs.extend(cur);
        }
        // gom cỡ chữ gần nhau về một giá trị (để các dòng cùng đoạn có cùng cỡ)
        let mut sizes: Vec<f32> = segs.iter().map(|s| s.size).collect();
        sizes.sort_by(|a, b| a.total_cmp(b));
        let mut clusters: Vec<Vec<f32>> = vec![];
        for s in sizes {
            match clusters.last_mut() {
                Some(c) if s <= c[0] * 1.1 => c.push(s),
                _ => clusters.push(vec![s]),
            }
        }
        let snap = |s: f32| -> f32 {
            let Some(c) = clusters.iter().find(|c| {
                c.first()
                    .zip(c.last())
                    .is_some_and(|(lo, hi)| s >= *lo - 0.01 && s <= *hi + 0.01)
            }) else {
                return (s * 2.0).round() / 2.0;
            };
            let m = c.iter().sum::<f32>() / c.len() as f32;
            (m * 2.0).round() / 2.0
        };
        let all: String = segs.iter().map(|s| s.text.as_str()).collect();
        let q = FontQuery {
            pdf_name: OCR_FONT.into(),
            bold: false,
            italic: false,
            serif: true,
            fixed: false,
        };
        let (path, _) =
            fontmatch::find(&q).ok_or_else(|| anyhow!("Không tìm thấy font cho lớp chữ OCR"))?;
        let token = self.load_font(&path, &all)?;
        let to_page = g.to_page;
        let mut objs = vec![];
        for s in &segs {
            let size = snap(s.size).max(2.0);
            let mut t = PdfPageTextObject::new(&self.doc, &s.text, token, PdfPoints::new(size))?;
            let w = t.width().map(|w| w.value).unwrap_or(0.0);
            let hs = if w > 0.1 {
                ((s.x1 - s.x0) / w).clamp(0.4, 2.5)
            } else {
                1.0
            };
            let (ox, oy) = to_page.apply(s.x0, s.base);
            // hướng chữ: trục x theo chiều ngang màn hình, trục y hướng lên
            t.transform(
                to_page.a * hs,
                to_page.b * hs,
                -to_page.c,
                -to_page.d,
                ox,
                oy,
            )?;
            t.set_render_mode(PdfPageTextRenderMode::Invisible)?;
            t.set_fill_color(PdfColor::new(0, 0, 0, 255))?;
            objs.push(t);
        }
        let n = objs.len();
        let mut p = self.doc.pages().get(page as i32)?;
        for o in objs {
            p.objects_mut().add_text_object(o)?;
        }
        p.regenerate_content()?;
        Ok(n)
    }

    /// Màu mực và màu giấy trong vùng `r` (từ ảnh hiển thị của trang).
    pub(super) fn ink_and_paper(&self, page: usize, r: &R) -> ([u8; 3], [u8; 3]) {
        let Ok(clip) = self.snapshot_render(page, &Region::Rect(*r)) else {
            return ([0, 0, 0], [255, 255, 255]);
        };
        let mut px: Vec<(u32, [u8; 3])> = clip
            .image
            .pixels()
            .filter(|p| p[3] > 0)
            .map(|p| {
                (
                    p[0] as u32 * 30 + p[1] as u32 * 59 + p[2] as u32 * 11,
                    [p[0], p[1], p[2]],
                )
            })
            .collect();
        if px.len() < 10 {
            return ([0, 0, 0], [255, 255, 255]);
        }
        px.sort_by_key(|p| p.0);
        let avg = |s: &[(u32, [u8; 3])]| -> [u8; 3] {
            let mut a = [0u64; 3];
            for (_, c) in s {
                for k in 0..3 {
                    a[k] += c[k] as u64;
                }
            }
            let n = s.len().max(1) as u64;
            [(a[0] / n) as u8, (a[1] / n) as u8, (a[2] / n) as u8]
        };
        let n = px.len();
        // giấy: nửa sáng hơn; mực: 8% tối nhất (nếu đủ tương phản)
        let paper = avg(&px[n / 2..]);
        let ink = avg(&px[..(n * 8 / 100).max(1)]);
        let lum = |c: [u8; 3]| c[0] as u32 * 30 + c[1] as u32 * 59 + c[2] as u32 * 11;
        let ink = if lum(paper).saturating_sub(lum(ink)) > 4000 {
            ink
        } else {
            [0, 0, 0]
        };
        (ink, paper)
    }

    /// Chuẩn bị sửa chữ OCR trong vùng `r`: lấy màu mực / giấy rồi xoá chữ trên ảnh scan
    /// (chỉ sửa điểm ảnh, không gỡ đối tượng nào). Trả về màu mực.
    pub(super) fn ocr_prepare(&mut self, page: usize, r: &R, size: f32) -> Result<PdfColor> {
        // dấu tiếng Việt chồng lên cao hơn khung chữ: chừa rộng phía trên
        let rr = R {
            x0: r.x0 - size * 0.15,
            y0: r.y0 - size * 0.25,
            x1: r.x1 + size * 0.15,
            y1: r.y1 + size * 0.4,
        };
        let (ink, paper) = self.ink_and_paper(page, &rr);
        let region = Region::Rect(rr);
        let mut p = self.doc.pages().get(page as i32)?;
        let n = p.objects().len();
        for i in 0..n {
            let mut o = p.objects().get(i)?;
            let Ok(q) = o.bounds() else { continue };
            if !quad_to_r(&q).overlaps(&rr) {
                continue;
            }
            let Some(img) = o.as_image_object_mut() else {
                continue;
            };
            let m = to_affine(&img.matrix()?);
            let raw = img.get_raw_image()?;
            if let Some(new_img) = erase_in_image(&raw, &m, &region, paper) {
                img.set_image(&new_img)?;
            }
        }
        p.regenerate_content()?;
        Ok(PdfColor::new(ink[0], ink[1], ink[2], 255))
    }

    /// Cho chữ hiện ra (sau khi sửa chữ OCR): kiểu tô thường, màu mực, bỏ co giãn ngang của lớp OCR.
    pub(super) fn ocr_make_visible(
        &mut self,
        page: usize,
        idx: usize,
        ink: PdfColor,
    ) -> Result<()> {
        let mut p = self.doc.pages().get(page as i32)?;
        let mut o = p.objects().get(idx)?;
        let m = {
            let t = o
                .as_text_object_mut()
                .ok_or_else(|| anyhow!("Không phải đối tượng chữ"))?;
            t.set_render_mode(PdfPageTextRenderMode::FilledUnstroked)?;
            to_affine(&t.matrix()?)
        };
        o.set_fill_color(ink)?;
        let xu = (m.a * m.a + m.b * m.b).sqrt();
        let yu = (m.c * m.c + m.d * m.d).sqrt();
        if xu > 1e-4 && (xu - yu).abs() > 1e-3 {
            let t = m
                .invert()
                .then(&Affine::new(yu / xu, 0.0, 0.0, 1.0, 0.0, 0.0))
                .then(&m);
            o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
        }
        drop(o);
        p.regenerate_content()?;
        Ok(())
    }
}

fn squash_ws(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
