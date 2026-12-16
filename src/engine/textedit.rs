//! Sửa và thêm chữ trực tiếp trong PDF, giữ nguyên font, cỡ chữ, màu và khung có sẵn.
//!
//! - Chữ được gom thành "nhóm": các đoạn liền nhau trên cùng một dòng, cùng font, cỡ, màu.
//! - Sửa chữ dùng lại đúng font nhúng trong PDF. Nếu font đó thiếu ký tự (font subset), PdfEdit
//!   nhúng bản đầy đủ của cùng họ font từ máy (cùng đậm / nghiêng).
//! - Khung: dò các đường kẻ ô bảng và chữ bên cạnh để biết chữ được rộng tới đâu, giữ căn
//!   trái / giữa / phải. Chữ dài hơn chỗ trống thì co ngang (tối thiểu 75%), rồi mới thu nhỏ.

use super::*;
use crate::fontmatch::{self, FontQuery};

/// Một đoạn chữ (một text object của PDF).
#[derive(Clone, Debug)]
pub struct TextRun {
    pub index: usize,
    pub text: String,
    pub font_name: String,
    /// cỡ chữ thực trên trang (đã tính ma trận)
    pub size: f32,
    /// cỡ chữ ghi trong lệnh Tf
    pub unscaled: f32,
    pub matrix: Affine,
    pub bounds: R,
    pub color: [u8; 4],
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub fixed: bool,
}

impl TextRun {
    /// Kiểu chữ mặc định khi trang chưa có chữ nào: Arial 11 pt, màu đen.
    pub fn default_style() -> TextRun {
        TextRun {
            index: usize::MAX,
            text: String::new(),
            font_name: "Arial".into(),
            size: 11.0,
            unscaled: 11.0,
            matrix: Affine::IDENTITY,
            bounds: R { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 },
            color: [0, 0, 0, 255],
            bold: false,
            italic: false,
            serif: false,
            fixed: false,
        }
    }

    fn horizontal(&self) -> bool {
        self.matrix.b.abs() < 1e-3 && self.matrix.c.abs() < 1e-3 && self.matrix.a > 0.0 && self.matrix.d > 0.0
    }
    fn baseline(&self) -> f32 {
        self.matrix.f
    }
    fn same_style(&self, o: &TextRun) -> bool {
        self.font_name == o.font_name && (self.size - o.size).abs() <= self.size * 0.05 && self.color == o.color
    }
    pub fn describe(&self) -> String {
        let (fam, _) = fontmatch::split_pdf_name(&self.font_name);
        let mut s = format!("{} {:.1} pt", fam, self.size);
        if self.bold {
            s.push_str(" Bold");
        }
        if self.italic {
            s.push_str(" Italic");
        }
        s
    }
}

/// Nhóm đoạn chữ sẽ được sửa cùng nhau.
#[derive(Clone, Debug)]
pub struct TextGroup {
    pub page: usize,
    /// chỉ số các text object, theo thứ tự từ trái sang phải
    pub indices: Vec<usize>,
    pub text: String,
    pub bounds: R,
    /// kiểu chữ (lấy từ đoạn đầu tiên)
    pub style: TextRun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// Kết quả sau khi sửa / thêm chữ.
#[derive(Clone, Debug, Default)]
pub struct TextEditInfo {
    /// Some(tên họ font) nếu phải dùng font của máy thay cho font nhúng thiếu ký tự
    pub substituted: Option<String>,
    /// tỉ lệ co ngang để vừa khung (1.0 = không co)
    pub hscale: f32,
    /// tỉ lệ thu nhỏ cỡ chữ để vừa khung (1.0 = không đổi)
    pub shrink: f32,
    pub align: Option<TextAlign>,
    /// chỉ số text object mới
    pub index: usize,
}

/// Các lựa chọn khi sửa / thêm chữ.
#[derive(Clone, Copy, Debug)]
pub struct TextOptions {
    /// co chữ cho vừa khung thay vì tràn ra ngoài
    pub fit: bool,
    /// cỡ chữ mới (None = giữ nguyên)
    pub size: Option<f32>,
    /// căn lề chữ mới (None = căn trái tại điểm đặt). Với căn phải, x là mép phải; căn giữa, x là tâm.
    pub align: Option<TextAlign>,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self { fit: true, size: None, align: None }
    }
}

fn pts(v: f32) -> PdfPoints {
    PdfPoints::new(v)
}

/// Ký tự có dùng được với font này không (có hình chữ).
fn font_has_chars(font: &PdfFont, text: &str) -> bool {
    text.chars().filter(|c| !c.is_whitespace()).all(|c| {
        let Ok(code) = u16::try_from(c as u32) else { return false };
        match font.glyphs().get(code) {
            Ok(g) => g.segments_at_font_size(pts(10.0)).map(|p| p.len() > 0).unwrap_or(false),
            Err(_) => false,
        }
    })
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

impl Editor {
    /// Mọi đoạn chữ trên trang.
    pub fn text_runs(&self, page: usize) -> Result<Vec<TextRun>> {
        let p = self.doc.pages().get(page as i32)?;
        // đọc chữ của cả trang một lần (nhanh hơn đọc từng đối tượng)
        let pt = p.text().ok();
        let mut v = vec![];
        for (i, o) in p.objects().iter().enumerate() {
            let Some(t) = o.as_text_object() else { continue };
            let Ok(q) = o.bounds() else { continue };
            let font = t.font();
            let name = font.name();
            let (nb, ni) = fontmatch::style_from_name(&name);
            let heavy = matches!(
                font.weight(),
                Ok(PdfFontWeight::Weight600 | PdfFontWeight::Weight700Bold | PdfFontWeight::Weight800 | PdfFontWeight::Weight900)
            ) || matches!(font.weight(), Ok(PdfFontWeight::Custom(w)) if w >= 600);
            let bold = nb || heavy || font.is_bold_reenforced();
            let italic = ni || font.is_italic();
            let serif = font.is_serif();
            let fixed = font.is_fixed_pitch();
            let color = o.fill_color().map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).unwrap_or([0, 0, 0, 255]);
            let matrix = t.matrix().map(|m| to_affine(&m)).unwrap_or(Affine::IDENTITY);
            v.push(TextRun {
                index: i,
                text: pt.as_ref().map(|pt| pt.for_object(t)).unwrap_or_else(|| t.text()),
                font_name: name,
                size: t.scaled_font_size().value,
                unscaled: t.unscaled_font_size().value,
                matrix,
                bounds: quad_to_r(&q),
                color,
                bold,
                italic,
                serif,
                fixed,
            });
        }
        Ok(v)
    }

    /// Như `text_runs` nhưng nhớ đệm theo phiên bản trang (dùng khi rê chuột).
    pub fn text_runs_cached(&self, page: usize) -> Vec<TextRun> {
        let ver = self.page_versions.get(page).copied().unwrap_or(0);
        if let Some((v, r)) = self.runs_cache.borrow().get(&page) {
            if *v == ver {
                return r.clone();
            }
        }
        let r = self.text_runs(page).unwrap_or_default();
        self.runs_cache.borrow_mut().insert(page, (ver, r.clone()));
        r
    }

    /// Nhóm chữ dưới con trỏ (dùng bộ nhớ đệm, để tô sáng khi rê chuột).
    pub fn text_group_hover(&self, page: usize, x: f32, y: f32) -> Option<TextGroup> {
        let runs = self.text_runs_cached(page);
        pick_group(page, &runs, x, y)
    }

    /// Nhóm chữ tại điểm (x, y) toạ độ trang.
    pub fn text_group_at(&self, page: usize, x: f32, y: f32) -> Option<TextGroup> {
        let runs = self.text_runs(page).ok()?;
        pick_group(page, &runs, x, y)
    }

    /// Kiểu chữ để thêm chữ mới tại (x, y): lấy từ dòng chữ cùng hàng gần nhất, không có thì
    /// lấy dòng phía trên gần nhất, cuối cùng là đoạn chữ gần nhất trên trang.
    pub fn style_near(&self, page: usize, x: f32, y: f32) -> Option<(TextRun, f32)> {
        let runs = self.text_runs(page).ok()?;
        let runs: Vec<&TextRun> = runs.iter().filter(|r| !squash(&r.text).is_empty() && r.horizontal()).collect();
        // cùng hàng: điểm bấm nằm trong chiều cao dòng
        let same_row = runs
            .iter()
            .filter(|r| y >= r.bounds.y0 - r.size * 0.4 && y <= r.bounds.y1 + r.size * 0.4)
            .min_by(|a, b| dist_x(a, x).total_cmp(&dist_x(b, x)));
        if let Some(r) = same_row {
            return Some(((*r).clone(), r.baseline()));
        }
        let above = runs
            .iter()
            .filter(|r| r.bounds.y0 >= y)
            .min_by(|a, b| ((a.bounds.y0 - y) + dist_x(a, x) * 0.2).total_cmp(&((b.bounds.y0 - y) + dist_x(b, x) * 0.2)));
        let r = above.or_else(|| runs.iter().min_by(|a, b| dist2(a, x, y).total_cmp(&dist2(b, x, y))))?;
        // đường chân chữ: điểm bấm nằm giữa chiều cao chữ
        Some(((*r).clone(), y - r.size * 0.35))
    }

    /// Vị trí đặt chữ mới (x, đường chân chữ) khi bấm tại (x, y). Bấm trong một ô bảng thì chữ
    /// được căn giữa theo chiều dọc ô và thẳng hàng với chữ cùng cột; ngoài bảng thì đặt tại chỗ bấm
    /// (cùng đường chân chữ nếu bấm trên một dòng chữ có sẵn).
    pub fn suggest_text_origin(&self, page: usize, x: f32, y: f32, style: &TextRun, baseline: f32) -> (f32, f32, Option<TextAlign>) {
        let Some(cell) = self.cell_at(page, x, y) else { return (x, baseline, None) };
        let runs = self.text_runs(page).unwrap_or_default();
        let inside = |r: &TextRun| r.bounds.x0 >= cell.x0 - 0.5 && r.bounds.x1 <= cell.x1 + 0.5;
        // chữ cùng dòng có sẵn trong ô -> giữ đường chân chữ của nó; nếu không thì căn giữa ô
        let base = runs
            .iter()
            .find(|r| inside(r) && r.bounds.y0 >= cell.y0 - 0.5 && r.bounds.y1 <= cell.y1 + 0.5 && !squash(&r.text).is_empty())
            .map(|r| r.baseline())
            .unwrap_or((cell.y0 + cell.y1) / 2.0 - style.size * 0.35);
        // căn lề theo chữ trong các ô khác của cùng cột
        let col: Vec<&TextRun> = runs.iter().filter(|r| inside(r) && r.horizontal() && !squash(&r.text).is_empty()).collect();
        let (mut nl, mut nc, mut nr) = (0, 0, 0);
        let (mut pad_l, mut pad_r) = (f32::MAX, f32::MAX);
        for r in &col {
            let (gl, gr) = (r.bounds.x0 - cell.x0, cell.x1 - r.bounds.x1);
            if (gl - gr).abs() < 2.0 && gl > 3.0 {
                nc += 1;
            } else if gr < gl {
                nr += 1;
                pad_r = pad_r.min(gr);
            } else {
                nl += 1;
                pad_l = pad_l.min(gl);
            }
        }
        let fix = |p: f32| if p == f32::MAX || p > 12.0 { 2.0 } else { p.max(0.5) };
        if nr > nl && nr >= nc {
            (cell.x1 - fix(pad_r), base, Some(TextAlign::Right))
        } else if nc > nl {
            ((cell.x0 + cell.x1) / 2.0, base, Some(TextAlign::Center))
        } else {
            (cell.x0 + fix(pad_l), base, Some(TextAlign::Left))
        }
    }

    /// Ô bảng chứa điểm (x, y): đường kẻ gần nhất ở bốn phía.
    fn cell_at(&self, page: usize, x: f32, y: f32) -> Option<R> {
        let p = self.doc.pages().get(page as i32).ok()?;
        let (mut l, mut r, mut b, mut t) = (f32::MIN, f32::MAX, f32::MIN, f32::MAX);
        for o in p.objects().iter() {
            let Some(path) = o.as_path_object() else { continue };
            let m = path.matrix().map(|m| to_affine(&m)).unwrap_or(Affine::IDENTITY);
            let segs = path.segments();
            let mut start: Option<(f32, f32)> = None;
            let mut prev: Option<(f32, f32)> = None;
            let mut edge = |a: (f32, f32), c: (f32, f32)| {
                if (a.0 - c.0).abs() < 0.6 && y >= a.1.min(c.1) && y <= a.1.max(c.1) {
                    let ex = (a.0 + c.0) / 2.0;
                    if ex <= x { l = l.max(ex) } else { r = r.min(ex) }
                } else if (a.1 - c.1).abs() < 0.6 && x >= a.0.min(c.0) && x <= a.0.max(c.0) {
                    let ey = (a.1 + c.1) / 2.0;
                    if ey <= y { b = b.max(ey) } else { t = t.min(ey) }
                }
            };
            for k in 0..segs.len() {
                let Ok(s) = segs.get(k) else { continue };
                let pt = m.apply(s.x().value, s.y().value);
                if s.segment_type() == PdfPathSegmentType::MoveTo {
                    start = Some(pt);
                } else {
                    if let Some(a) = prev {
                        edge(a, pt);
                    }
                    if s.is_close() {
                        if let Some(st) = start {
                            edge(pt, st);
                        }
                    }
                }
                prev = Some(pt);
            }
        }
        (l > f32::MIN && r < f32::MAX && b > f32::MIN && t < f32::MAX && r - l > 4.0 && t - b > 4.0).then_some(R { x0: l, x1: r, y0: b, y1: t })
    }

    /// Căn lề của nhóm chữ trong ô / khung chứa nó.
    pub fn group_align(&self, g: &TextGroup) -> TextAlign {
        self.text_frame(g.page, &g.bounds, &g.indices).map(|f| f.align).unwrap_or(TextAlign::Left)
    }

    /// Thay nội dung một nhóm chữ. Chuỗi rỗng = xoá nhóm chữ.
    pub fn replace_text(&mut self, group: &TextGroup, new_text: &str, opt: TextOptions) -> Result<TextEditInfo> {
        let page = group.page;
        self.begin_page_edit(page)?;
        let r = self.replace_text_no_undo(group, new_text, opt);
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    fn replace_text_no_undo(&mut self, group: &TextGroup, new_text: &str, opt: TextOptions) -> Result<TextEditInfo> {
        let page = group.page;
        let gb = group.bounds;
        // khung trước khi gỡ chữ cũ (chữ cũ không tính là vật cản)
        let frame = self.text_frame(page, &gb, &group.indices)?;
        let anchor = group.indices[0];
        let mut p = self.doc.pages().get(page as i32)?;
        // gỡ các đoạn còn lại của nhóm (từ chỉ số lớn xuống), chỉ giữ đoạn đầu làm khuôn
        let mut others: Vec<usize> = group.indices[1..].to_vec();
        others.sort_unstable_by(|a, b| b.cmp(a));
        let mut anchor_idx = anchor;
        for i in others {
            p.objects_mut().remove_object_at_index(i)?;
            if i < anchor {
                anchor_idx -= 1;
            }
        }
        if new_text.trim().is_empty() {
            p.objects_mut().remove_object_at_index(anchor_idx)?;
            p.regenerate_content()?;
            return Ok(TextEditInfo { hscale: 1.0, shrink: 1.0, ..Default::default() });
        }
        drop(p);
        let (idx, substituted) = self.set_run_text(page, anchor_idx, &group.style, new_text, opt.size)?;
        let mut info = self.fit_and_align(page, idx, &group.style, &gb, &frame, opt)?;
        info.substituted = substituted;
        info.index = idx;
        let mut p = self.doc.pages().get(page as i32)?;
        p.regenerate_content()?;
        Ok(info)
    }

    /// Thêm chữ mới tại (x, đường chân chữ), cùng kiểu với `style`.
    pub fn add_text(&mut self, page: usize, x: f32, baseline: f32, style: &TextRun, text: &str, opt: TextOptions) -> Result<TextEditInfo> {
        if text.trim().is_empty() {
            return Err(anyhow!("Chữ rỗng"));
        }
        self.begin_page_edit(page)?;
        let r = (|| -> Result<TextEditInfo> {
            // Chữ mới dùng font máy cùng họ / đậm / nghiêng với chữ mẫu, chép màu, kiểu tô,
            // cỡ chữ, tỉ lệ và độ nghiêng; đặt gốc chữ tại (x, đường chân chữ).
            let q = FontQuery { pdf_name: style.font_name.clone(), bold: style.bold, italic: style.italic, serif: style.serif, fixed: style.fixed };
            let (path, family) = fontmatch::find(&q).ok_or_else(|| anyhow!("Không tìm thấy font phù hợp trên máy cho \"{}\"", style.font_name))?;
            let token = self.load_font(&path)?;
            let (render, fill) = {
                let p = self.doc.pages().get(page as i32)?;
                match p.objects().get(style.index) {
                    Ok(o) if o.as_text_object().is_some() => (o.as_text_object().unwrap().render_mode(), o.fill_color()?),
                    _ => (PdfPageTextRenderMode::FilledUnstroked, PdfColor::new(style.color[0], style.color[1], style.color[2], style.color[3])),
                }
            };
            let mut nt = PdfPageTextObject::new(&self.doc, text, token, pts(style.unscaled))?;
            nt.set_fill_color(fill)?;
            let _ = nt.set_render_mode(render);
            let m = style.matrix;
            nt.transform(m.a, m.b, m.c, m.d, x, baseline)?;
            let mut p = self.doc.pages().get(page as i32)?;
            p.objects_mut().add_text_object(nt)?;
            let idx = p.objects().len() - 1;
            drop(p);
            if let Some(sz) = opt.size {
                if (sz - style.size).abs() > 0.01 && style.size > 0.0 {
                    let k = sz / style.size;
                    let p = self.doc.pages().get(page as i32)?;
                    let mut o = p.objects().get(idx)?;
                    let t = Affine::scale_about(k, k, x, baseline);
                    o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
                }
            }
            let substituted = Some(family);
            // khung tại vị trí mới: từ điểm bấm tới đường kẻ / chữ bên phải
            let align = opt.align.unwrap_or(TextAlign::Left);
            let probe = match align {
                TextAlign::Left => R { x0: x, x1: x + 0.5, y0: baseline, y1: baseline + style.size * 0.7 },
                TextAlign::Right => R { x0: x - 0.5, x1: x, y0: baseline, y1: baseline + style.size * 0.7 },
                TextAlign::Center => R { x0: x - 0.25, x1: x + 0.25, y0: baseline, y1: baseline + style.size * 0.7 },
            };
            let frame = self.text_frame(page, &probe, &[idx])?;
            let mut info = self.fit_and_align(page, idx, style, &probe, &TextFrame { align, ..frame }, opt)?;
            info.substituted = substituted;
            info.index = idx;
            let mut p = self.doc.pages().get(page as i32)?;
            p.regenerate_content()?;
            Ok(info)
        })();
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    /// Đặt chữ cho text object `idx`. Dùng font nhúng sẵn nếu đủ ký tự, nếu không thì thay bằng
    /// text object mới dùng font hệ thống cùng họ. Trả về (chỉ số object, tên font thay thế).
    fn set_run_text(&mut self, page: usize, idx: usize, style: &TextRun, text: &str, size: Option<f32>) -> Result<(usize, Option<String>)> {
        let p = self.doc.pages().get(page as i32)?;
        let ok = {
            let mut o = p.objects().get(idx)?;
            let t = o.as_text_object_mut().ok_or_else(|| anyhow!("Không phải đối tượng chữ"))?;
            let old = t.text();
            t.set_text(text)?;
            let has = {
                let font = t.font();
                font_has_chars(&font, text)
            };
            let ok = has && squash(&t.text()) == squash(text);
            if !ok {
                t.set_text(if old.is_empty() { " ".to_string() } else { old })?;
            }
            ok
        };
        let mut substituted = None;
        let idx = if ok {
            idx
        } else {
            // font nhúng thiếu ký tự: dùng font máy cùng họ
            let q = FontQuery { pdf_name: style.font_name.clone(), bold: style.bold, italic: style.italic, serif: style.serif, fixed: style.fixed };
            let (path, family) = fontmatch::find(&q).ok_or_else(|| anyhow!("Không tìm thấy font phù hợp trên máy cho \"{}\"", style.font_name))?;
            drop(p);
            let token = self.load_font(&path)?;
            let mut p = self.doc.pages().get(page as i32)?;
            let (m, render, fill) = {
                let o = p.objects().get(idx)?;
                let t = o.as_text_object().unwrap();
                (t.matrix()?, t.render_mode(), o.fill_color()?)
            };
            let mut nt = PdfPageTextObject::new(&self.doc, text, token, pts(style.unscaled))?;
            nt.set_fill_color(fill)?;
            let _ = nt.set_render_mode(render);
            nt.transform(m.a(), m.b(), m.c(), m.d(), m.e(), m.f())?;
            p.objects_mut().remove_object_at_index(idx)?;
            p.objects_mut().insert_object_at_index(idx, PdfPageObject::Text(nt))?;
            substituted = Some(family);
            idx
        };
        if let Some(sz) = size {
            if (sz - style.size).abs() > 0.01 && style.size > 0.0 {
                let k = sz / style.size;
                let p = self.doc.pages().get(page as i32)?;
                let mut o = p.objects().get(idx)?;
                let m = o.as_text_object().unwrap().matrix().map(|m| to_affine(&m))?;
                // thu phóng quanh gốc chữ (đường chân chữ, đầu dòng)
                let t = Affine::scale_about(k, k, m.e, m.f);
                o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
            }
        }
        Ok((idx, substituted))
    }

    pub(super) fn load_font(&mut self, path: &Path) -> Result<PdfFontToken> {
        if let Some(t) = self.font_cache.get(path) {
            return Ok(*t);
        }
        let data = std::fs::read(path).with_context(|| format!("Không đọc được font {}", path.display()))?;
        let token = self.doc.fonts_mut().load_true_type_from_bytes(&data, true)?;
        self.font_cache.insert(path.to_path_buf(), token);
        Ok(token)
    }

    /// Khung chứa chữ: đường kẻ ô bảng hai bên, chữ khác cùng dòng, lề trang.
    fn text_frame(&self, page: usize, gb: &R, skip: &[usize]) -> Result<TextFrame> {
        let g = self.geom(page)?;
        let p = self.doc.pages().get(page as i32)?;
        let (mut cell_l, mut cell_r) = (f32::MIN, f32::MAX);
        let (mut lim_l, mut lim_r) = (f32::MIN, f32::MAX);
        // vùng nội dung của trang: mép trái / phải xa nhất của các đối tượng khác
        let (mut content_l, mut content_r) = (f32::MAX, f32::MIN);
        let ymin = gb.y0 + gb.h() * 0.2;
        let ymax = gb.y1 - gb.h() * 0.2;
        let add_vertical = |x: f32, y0: f32, y1: f32, cl: &mut f32, cr: &mut f32| {
            if y0.min(y1) <= ymin && y0.max(y1) >= ymax {
                if x <= gb.x0 + 0.5 {
                    *cl = cl.max(x);
                } else if x >= gb.x1 - 0.5 {
                    *cr = cr.min(x);
                }
            }
        };
        for (i, o) in p.objects().iter().enumerate() {
            if skip.contains(&i) {
                continue;
            }
            if let Ok(q) = o.bounds() {
                let b = quad_to_r(&q);
                // bỏ qua nền phủ cả trang
                if b.w() < g.disp_w.max(g.disp_h) * 0.95 {
                    content_l = content_l.min(b.x0);
                    content_r = content_r.max(b.x1);
                }
            }
            match o.object_type() {
                PdfPageObjectType::Path => {
                    let Some(path) = o.as_path_object() else { continue };
                    let m = path.matrix().map(|m| to_affine(&m)).unwrap_or(Affine::IDENTITY);
                    // lấy các đoạn thẳng đứng trong đường vẽ (đường kẻ ô, cạnh hình chữ nhật)
                    let segs = path.segments();
                    let n = segs.len();
                    let mut start: Option<(f32, f32)> = None;
                    let mut prev: Option<(f32, f32)> = None;
                    for k in 0..n {
                        let Ok(s) = segs.get(k) else { continue };
                        let pt = m.apply(s.x().value, s.y().value);
                        match s.segment_type() {
                            PdfPathSegmentType::MoveTo => {
                                start = Some(pt);
                            }
                            _ => {
                                if let Some(a) = prev {
                                    if (a.0 - pt.0).abs() < 0.6 {
                                        add_vertical((a.0 + pt.0) / 2.0, a.1, pt.1, &mut cell_l, &mut cell_r);
                                    }
                                }
                                if s.is_close() {
                                    if let Some(st) = start {
                                        if (st.0 - pt.0).abs() < 0.6 {
                                            add_vertical((st.0 + pt.0) / 2.0, st.1, pt.1, &mut cell_l, &mut cell_r);
                                        }
                                    }
                                }
                            }
                        }
                        prev = Some(pt);
                    }
                }
                PdfPageObjectType::Text => {
                    // chữ khác cùng dòng: không được đè lên
                    let Ok(q) = o.bounds() else { continue };
                    let b = quad_to_r(&q);
                    let ov = (b.y1.min(gb.y1) - b.y0.max(gb.y0)) / gb.h().max(0.1);
                    if ov > 0.4 && b.w() > 0.5 {
                        if b.x1 <= gb.x0 + 0.5 {
                            lim_l = lim_l.max(b.x1 + 1.5);
                        } else if b.x0 >= gb.x1 - 0.5 {
                            lim_r = lim_r.min(b.x0 - 1.5);
                        }
                    }
                }
                _ => {}
            }
        }
        // căn lề theo ô bảng
        let align = if cell_l > f32::MIN && cell_r < f32::MAX {
            let lm = gb.x0 - cell_l;
            let rm = cell_r - gb.x1;
            if lm > 2.0 && rm > 2.0 && (lm - rm).abs() <= (lm + rm) * 0.2 + 1.5 {
                TextAlign::Center
            } else if rm < lm * 0.5 && rm < 8.0 {
                TextAlign::Right
            } else {
                TextAlign::Left
            }
        } else {
            TextAlign::Left
        };
        // không có đường kẻ bên phải: dừng ở lề phải trang
        let (mut page_l, mut page_r) = {
            let b = R { x0: 0.0, y0: 0.0, x1: g.disp_w, y1: g.disp_h }.transform(&g.to_page);
            (b.x0 + 10.0, b.x1 - 10.0)
        };
        // chữ tự do không vượt ra ngoài vùng nội dung (ví dụ mép phải của bảng phía trên)
        if content_r > gb.x1 + 1.0 {
            page_r = page_r.min(content_r);
        }
        if content_l < gb.x0 - 1.0 {
            page_l = page_l.max(content_l);
        }
        Ok(TextFrame {
            cell_l: (cell_l > f32::MIN).then_some(cell_l),
            cell_r: (cell_r < f32::MAX).then_some(cell_r),
            left: cell_l.max(lim_l).max(page_l),
            right: cell_r.min(lim_r).min(page_r),
            align,
        })
    }

    /// Co chữ cho vừa khung và giữ căn lề cũ.
    fn fit_and_align(&mut self, page: usize, idx: usize, style: &TextRun, old: &R, f: &TextFrame, opt: TextOptions) -> Result<TextEditInfo> {
        let mut info = TextEditInfo { hscale: 1.0, shrink: 1.0, align: Some(f.align), ..Default::default() };
        if !style.horizontal() {
            return Ok(info);
        }
        let p = self.doc.pages().get(page as i32)?;
        let mut o = p.objects().get(idx)?;
        let nb = quad_to_r(&o.bounds()?);
        // lề giữ lại so với đường kẻ (như chữ cũ)
        let pad_l = f.cell_l.map(|l| (old.x0 - l).clamp(1.0, 6.0)).unwrap_or(0.0);
        let pad_r = f.cell_r.map(|r| (r - old.x1).clamp(1.0, 6.0)).unwrap_or(0.0);
        let avail = match f.align {
            TextAlign::Left => f.right - pad_r - old.x0,
            TextAlign::Right => old.x1 - (f.left + pad_l),
            TextAlign::Center => (f.right - f.left) - 2.0 * pad_l.min(pad_r).max(1.0),
        };
        let w = nb.w();
        if opt.fit && avail > 2.0 && w > avail {
            let s = avail / w;
            let (sx, sy) = if s >= 0.75 { (s, 1.0) } else { (s, s / 0.75) };
            let m = o.as_text_object().unwrap().matrix().map(|m| to_affine(&m))?;
            let t = m.invert().then(&Affine::new(sx, 0.0, 0.0, sy, 0.0, 0.0)).then(&m);
            o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
            info.hscale = sx / sy;
            info.shrink = sy;
        }
        let nb = quad_to_r(&o.bounds()?);
        let dx = match f.align {
            TextAlign::Left => old.x0 - nb.x0,
            TextAlign::Right => old.x1 - nb.x1,
            TextAlign::Center => {
                let c = match (f.cell_l, f.cell_r) {
                    (Some(l), Some(r)) => (l + r) / 2.0,
                    _ => (old.x0 + old.x1) / 2.0,
                };
                c - (nb.x0 + nb.x1) / 2.0
            }
        };
        if dx.abs() > 0.01 {
            o.transform(1.0, 0.0, 0.0, 1.0, dx, 0.0)?;
        }
        Ok(info)
    }
}

#[derive(Clone, Copy, Debug)]
struct TextFrame {
    cell_l: Option<f32>,
    cell_r: Option<f32>,
    /// giới hạn trái / phải (đường kẻ, chữ bên cạnh, lề trang)
    left: f32,
    right: f32,
    align: TextAlign,
}

fn pick_group(page: usize, runs: &[TextRun], x: f32, y: f32) -> Option<TextGroup> {
    let hit = runs
        .iter()
        .filter(|r| {
            let pad = (r.size * 0.15).max(1.0);
            !squash(&r.text).is_empty() && x >= r.bounds.x0 - pad && x <= r.bounds.x1 + pad && y >= r.bounds.y0 - pad && y <= r.bounds.y1 + pad
        })
        .min_by(|a, b| (a.bounds.w() * a.bounds.h()).total_cmp(&(b.bounds.w() * b.bounds.h())))?;
    Some(group_from(page, runs, hit))
}

fn dist_x(r: &TextRun, x: f32) -> f32 {
    if x < r.bounds.x0 {
        r.bounds.x0 - x
    } else if x > r.bounds.x1 {
        x - r.bounds.x1
    } else {
        0.0
    }
}

fn dist2(r: &TextRun, x: f32, y: f32) -> f32 {
    let cx = (r.bounds.x0 + r.bounds.x1) / 2.0;
    let cy = (r.bounds.y0 + r.bounds.y1) / 2.0;
    (cx - x).powi(2) + (cy - y).powi(2)
}

/// Gom đoạn `hit` với các đoạn liền kề cùng dòng, cùng kiểu chữ.
fn group_from(page: usize, runs: &[TextRun], hit: &TextRun) -> TextGroup {
    if !hit.horizontal() {
        return TextGroup { page, indices: vec![hit.index], text: hit.text.clone(), bounds: hit.bounds, style: hit.clone() };
    }
    let tol = hit.size * 0.3;
    // mọi đoạn trên cùng dòng, theo thứ tự trái -> phải
    let mut line: Vec<&TextRun> = runs.iter().filter(|r| r.horizontal() && (r.baseline() - hit.baseline()).abs() <= tol).collect();
    line.sort_by(|a, b| a.bounds.x0.total_cmp(&b.bounds.x0));
    let pos = line.iter().position(|r| r.index == hit.index).unwrap_or(0);
    let gap_max = hit.size * 0.9;
    let mut lo = pos;
    while lo > 0 {
        let (a, b) = (line[lo - 1], line[lo]);
        if a.same_style(hit) && b.bounds.x0 - a.bounds.x1 <= gap_max {
            lo -= 1;
        } else {
            break;
        }
    }
    let mut hi = pos;
    while hi + 1 < line.len() {
        let (a, b) = (line[hi], line[hi + 1]);
        if b.same_style(hit) && b.bounds.x0 - a.bounds.x1 <= gap_max {
            hi += 1;
        } else {
            break;
        }
    }
    let parts = &line[lo..=hi];
    let mut text = String::new();
    for (k, r) in parts.iter().enumerate() {
        if k > 0 {
            let gap = r.bounds.x0 - parts[k - 1].bounds.x1;
            if gap > hit.size * 0.18 && !text.ends_with(' ') && !r.text.starts_with(' ') {
                text.push(' ');
            }
        }
        text.push_str(&r.text);
    }
    let bounds = R::from_points(&parts.iter().flat_map(|r| [(r.bounds.x0, r.bounds.y0), (r.bounds.x1, r.bounds.y1)]).collect::<Vec<_>>());
    TextGroup { page, indices: parts.iter().map(|r| r.index).collect(), text: text.trim_end().to_string(), bounds, style: parts[0].clone() }
}
