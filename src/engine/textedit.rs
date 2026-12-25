//! Sửa và thêm chữ trực tiếp trong PDF, giữ nguyên font, cỡ chữ, màu và khung có sẵn.
//!
//! - Chữ được gom thành "nhóm": các đoạn liền nhau trên cùng một dòng, cùng font, cỡ, màu.
//! - Sửa chữ dùng lại đúng font nhúng trong PDF. Nếu font đó thiếu ký tự (font subset), PdfEdit
//!   nhúng bản đầy đủ của cùng họ font từ máy (cùng đậm / nghiêng).
//! - Khung: dò các đường kẻ ô bảng và chữ bên cạnh để biết chữ được rộng tới đâu, giữ căn
//!   trái / giữa / phải. Chữ dài hơn chỗ trống thì co ngang (tối thiểu 75%), rồi mới thu nhỏ.

use super::nested::{NESTED, walk_objects};
use super::*;
use crate::fontmatch::{self, FontQuery};
use unicode_normalization::UnicodeNormalization;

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
    /// chữ ẩn (lớp chữ OCR trên ảnh scan)
    pub invisible: bool,
    /// Some(k) nếu đây là cụm thứ k của một text object có nhiều cụm cách xa nhau (vd. cả dòng
    /// bảng ghi bằng một lệnh, căn cột bằng dấu cách). Khi sửa, object đó được tách ra.
    pub part: Option<usize>,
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
            bounds: R {
                x0: 0.0,
                y0: 0.0,
                x1: 0.0,
                y1: 0.0,
            },
            color: [0, 0, 0, 255],
            bold: false,
            italic: false,
            serif: false,
            fixed: false,
            invisible: false,
            part: None,
        }
    }

    fn horizontal(&self) -> bool {
        self.matrix.b.abs() < 1e-3
            && self.matrix.c.abs() < 1e-3
            && self.matrix.a > 0.0
            && self.matrix.d > 0.0
    }
    fn baseline(&self) -> f32 {
        self.matrix.f
    }
    fn same_style(&self, o: &TextRun) -> bool {
        self.font_name == o.font_name
            && (self.size - o.size).abs() <= self.size * 0.05
            && self.color == o.color
            && self.invisible == o.invisible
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
    /// `TextRun::part` tương ứng từng phần tử của `indices`
    pub parts: Vec<Option<usize>>,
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
    /// số dòng sau khi dàn lại (sửa cả đoạn)
    pub lines: usize,
    /// đoạn vẫn dài hơn chỗ trống dù đã co chữ
    pub overflow: bool,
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
    /// dùng font máy họ này thay cho font gốc (None = giữ font gốc nếu đủ ký tự)
    pub font: Option<&'static str>,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self {
            fit: true,
            size: None,
            align: None,
            font: None,
        }
    }
}

/// Truy vấn font máy cho chữ kiểu `style`, hoặc theo họ `family` nếu có.
fn font_query(style: &TextRun, family: Option<&str>) -> FontQuery {
    match family {
        Some(f) => {
            let l = f.to_lowercase();
            FontQuery {
                pdf_name: f.to_string(),
                bold: style.bold,
                italic: style.italic,
                serif: l.contains("times")
                    || l.contains("serif")
                    || l.contains("cambria")
                    || l.contains("georgia"),
                fixed: l.contains("courier") || l.contains("mono") || l.contains("consolas"),
            }
        }
        None => FontQuery {
            pdf_name: style.font_name.clone(),
            bold: style.bold,
            italic: style.italic,
            serif: style.serif,
            fixed: style.fixed,
        },
    }
}

fn pts(v: f32) -> PdfPoints {
    PdfPoints::new(v)
}

/// Ký tự có dùng được với font này không (có hình chữ).
fn font_has_chars(font: &PdfFont, text: &str) -> bool {
    text.chars().filter(|c| !c.is_whitespace()).all(|c| {
        let Ok(code) = u16::try_from(c as u32) else {
            return false;
        };
        match font.glyphs().get(code) {
            Ok(g) => g
                .segments_at_font_size(pts(10.0))
                .map(|p| p.len() > 0)
                .unwrap_or(false),
            Err(_) => false,
        }
    })
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

impl Editor {
    /// Mọi đoạn chữ trên trang, kể cả chữ nằm trong form lồng nhau (chỉ số từ `NESTED` trở lên).
    pub fn text_runs(&self, page: usize) -> Result<Vec<TextRun>> {
        let p = self.doc.pages().get(page as i32)?;
        // đọc chữ của cả trang một lần (nhanh hơn đọc từng đối tượng)
        let pt = p.text().ok();
        let mut v = vec![];
        walk_objects(&p, &mut |leaf| {
            let o = leaf.obj;
            let (Some(t), Some(i)) = (o.as_text_object(), leaf.index) else {
                return;
            };
            let Some(bounds) = leaf.bounds() else { return };
            let font = t.font();
            let name = font.name();
            let (nb, ni) = fontmatch::style_from_name(&name);
            let heavy = matches!(
                font.weight(),
                Ok(PdfFontWeight::Weight600
                    | PdfFontWeight::Weight700Bold
                    | PdfFontWeight::Weight800
                    | PdfFontWeight::Weight900)
            ) || matches!(font.weight(), Ok(PdfFontWeight::Custom(w)) if w >= 600);
            let bold = nb || heavy || font.is_bold_reenforced();
            let italic = ni || font.is_italic();
            let serif = font.is_serif();
            let fixed = font.is_fixed_pitch();
            let color = o
                .fill_color()
                .map(|c| [c.red(), c.green(), c.blue(), c.alpha()])
                .unwrap_or([0, 0, 0, 255]);
            let matrix = t
                .matrix()
                .map(|m| to_affine(&m).then(&leaf.outer))
                .unwrap_or(Affine::IDENTITY);
            let mut text = pt
                .as_ref()
                .map(|pt| pt.for_object(t))
                .unwrap_or_else(|| t.text());
            if i >= NESTED {
                // PDFium chèn xuống dòng giả quanh dấu thanh vẽ riêng
                text.retain(|c| !c.is_control() || c == '\u{2}');
            }
            let run = TextRun {
                index: i,
                text,
                font_name: name,
                // cỡ chữ theo chiều cao (bỏ qua co giãn ngang)
                size: t.unscaled_font_size().value
                    * (matrix.c * matrix.c + matrix.d * matrix.d).sqrt(),
                unscaled: t.unscaled_font_size().value,
                matrix,
                bounds,
                color,
                bold,
                italic,
                serif,
                fixed,
                invisible: t.render_mode() == PdfPageTextRenderMode::Invisible,
                part: None,
            };
            match pt.as_ref() {
                Some(pt) if run.horizontal() && run.text.trim().contains(char::is_whitespace) => {
                    push_segments(&mut v, run, pt, t)
                }
                _ => v.push(run),
            }
        });
        Ok(v)
    }

    /// Như `text_runs` nhưng nhớ đệm theo phiên bản trang (dùng khi rê chuột).
    pub fn text_runs_cached(&self, page: usize) -> Vec<TextRun> {
        let ver = self.page_versions.get(page).copied().unwrap_or(0);
        if let Some((v, r)) = self.runs_cache.borrow().get(&page)
            && *v == ver
        {
            return r.clone();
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
        let runs: Vec<&TextRun> = runs
            .iter()
            .filter(|r| !squash(&r.text).is_empty() && r.horizontal())
            .collect();
        // cùng hàng: điểm bấm nằm trong chiều cao dòng
        let same_row = runs
            .iter()
            .filter(|r| y >= r.bounds.y0 - r.size * 0.4 && y <= r.bounds.y1 + r.size * 0.4)
            .min_by(|a, b| dist_x(a, x).total_cmp(&dist_x(b, x)));
        if let Some(r) = same_row {
            return Some(((*r).clone(), r.baseline()));
        }
        let above = runs.iter().filter(|r| r.bounds.y0 >= y).min_by(|a, b| {
            ((a.bounds.y0 - y) + dist_x(a, x) * 0.2)
                .total_cmp(&((b.bounds.y0 - y) + dist_x(b, x) * 0.2))
        });
        let r = above.or_else(|| {
            runs.iter()
                .min_by(|a, b| dist2(a, x, y).total_cmp(&dist2(b, x, y)))
        })?;
        // đường chân chữ: điểm bấm nằm giữa chiều cao chữ
        Some(((*r).clone(), y - r.size * 0.35))
    }

    /// Vị trí đặt chữ mới (x, đường chân chữ) khi bấm tại (x, y). Bấm trong một ô bảng thì chữ
    /// được căn giữa theo chiều dọc ô và thẳng hàng với chữ cùng cột; ngoài bảng thì đặt tại chỗ bấm
    /// (cùng đường chân chữ nếu bấm trên một dòng chữ có sẵn).
    pub fn suggest_text_origin(
        &self,
        page: usize,
        x: f32,
        y: f32,
        style: &TextRun,
        baseline: f32,
    ) -> (f32, f32, Option<TextAlign>) {
        let Some(cell) = self.cell_at(page, x, y) else {
            return (x, baseline, None);
        };
        let runs = self.text_runs(page).unwrap_or_default();
        let inside = |r: &TextRun| r.bounds.x0 >= cell.x0 - 0.5 && r.bounds.x1 <= cell.x1 + 0.5;
        // chữ cùng dòng có sẵn trong ô -> giữ đường chân chữ của nó; nếu không thì căn giữa ô
        let base = runs
            .iter()
            .find(|r| {
                inside(r)
                    && r.bounds.y0 >= cell.y0 - 0.5
                    && r.bounds.y1 <= cell.y1 + 0.5
                    && !squash(&r.text).is_empty()
            })
            .map(|r| r.baseline())
            .unwrap_or((cell.y0 + cell.y1) / 2.0 - style.size * 0.35);
        // căn lề theo chữ trong các ô khác của cùng cột
        let col: Vec<&TextRun> = runs
            .iter()
            .filter(|r| inside(r) && r.horizontal() && !squash(&r.text).is_empty())
            .collect();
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
        let fix = |p: f32| {
            if p == f32::MAX || p > 12.0 {
                2.0
            } else {
                p.max(0.5)
            }
        };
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
        let (mut l, mut r, mut b, mut t) = (f32::MIN, f32::MAX, f32::MIN, f32::MAX);
        self.walk_page(page, &mut |leaf| {
            let Some(path) = leaf.obj.as_path_object() else {
                return;
            };
            let m = path
                .matrix()
                .map(|m| to_affine(&m).then(&leaf.outer))
                .unwrap_or(Affine::IDENTITY);
            let segs = path.segments();
            let mut start: Option<(f32, f32)> = None;
            let mut prev: Option<(f32, f32)> = None;
            let mut edge = |a: (f32, f32), c: (f32, f32)| {
                if (a.0 - c.0).abs() < 0.6 && y >= a.1.min(c.1) && y <= a.1.max(c.1) {
                    let ex = (a.0 + c.0) / 2.0;
                    if ex <= x {
                        l = l.max(ex)
                    } else {
                        r = r.min(ex)
                    }
                } else if (a.1 - c.1).abs() < 0.6 && x >= a.0.min(c.0) && x <= a.0.max(c.0) {
                    let ey = (a.1 + c.1) / 2.0;
                    if ey <= y {
                        b = b.max(ey)
                    } else {
                        t = t.min(ey)
                    }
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
                    if s.is_close()
                        && let Some(st) = start
                    {
                        edge(pt, st);
                    }
                }
                prev = Some(pt);
            }
        })
        .ok()?;
        (l > f32::MIN && r < f32::MAX && b > f32::MIN && t < f32::MAX && r - l > 4.0 && t - b > 4.0)
            .then_some(R {
                x0: l,
                x1: r,
                y0: b,
                y1: t,
            })
    }

    /// Căn lề của nhóm chữ trong ô / khung chứa nó.
    pub fn group_align(&self, g: &TextGroup) -> TextAlign {
        self.text_frame(g.page, &g.bounds, &g.indices)
            .map(|f| f.align)
            .unwrap_or(TextAlign::Left)
    }

    /// Thay nội dung một nhóm chữ. Chuỗi rỗng = xoá nhóm chữ.
    pub fn replace_text(
        &mut self,
        group: &TextGroup,
        new_text: &str,
        opt: TextOptions,
    ) -> Result<TextEditInfo> {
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

    fn replace_text_no_undo(
        &mut self,
        group: &TextGroup,
        new_text: &str,
        opt: TextOptions,
    ) -> Result<TextEditInfo> {
        let page = group.page;
        let mut group = group.clone();
        group.indices = self.lift(page, &group.indices)?;
        group.style.index = group.indices[0];
        let group = &self.split_objects(&group)?;
        let gb = group.bounds;
        // khung trước khi gỡ chữ cũ (chữ cũ không tính là vật cản)
        let frame = self.text_frame(page, &gb, &group.indices)?;
        // chữ OCR: xoá chữ trên ảnh scan, lấy màu mực
        let ink = if group.style.invisible {
            Some(self.ocr_prepare(page, &gb, group.style.size)?)
        } else {
            None
        };
        let anchor = group.indices[0];
        let mut p = self.doc.pages().get(page as i32)?;
        // gỡ các đoạn còn lại của nhóm (từ chỉ số lớn xuống), chỉ giữ đoạn đầu làm khuôn
        let mut others: Vec<usize> = group.indices[1..].to_vec();
        others.sort_unstable_by(|a, b| b.cmp(a));
        let mut anchor_idx = anchor;
        // chữ mỗi ký tự một object: gỡ hết rồi mới ghi lại trang một lần
        p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        for i in others {
            p.objects_mut().remove_object_at_index(i)?;
            if i < anchor {
                anchor_idx -= 1;
            }
        }
        if new_text.trim().is_empty() {
            p.objects_mut().remove_object_at_index(anchor_idx)?;
            p.regenerate_content()?;
            return Ok(TextEditInfo {
                hscale: 1.0,
                shrink: 1.0,
                ..Default::default()
            });
        }
        if group.indices.len() > 1 {
            p.regenerate_content()?;
        }
        drop(p);
        let (idx, substituted) =
            self.set_run_text(page, anchor_idx, &group.style, new_text, opt.size, opt.font)?;
        if let Some(ink) = ink {
            self.ocr_make_visible(page, idx, ink)?;
        }
        let mut info = self.fit_and_align(page, idx, &group.style, &gb, &frame, opt)?;
        let mut substituted = substituted;
        let mut idx = idx;
        if substituted.is_none() && !self.text_obj_sane(page, idx, &gb) {
            // chữ mới không hiện / lệch chỗ với font nhúng: làm lại bằng font máy cùng họ
            let (i2, sub2) = self.set_run_text(
                page,
                idx,
                &group.style,
                new_text,
                opt.size,
                Some(&group.style.font_name),
            )?;
            if let Some(ink) = ink {
                self.ocr_make_visible(page, i2, ink)?;
            }
            info = self.fit_and_align(page, i2, &group.style, &gb, &frame, opt)?;
            substituted = sub2;
            idx = i2;
        }
        {
            let mut p = self.doc.pages().get(page as i32)?;
            p.regenerate_content()?;
        }
        // kiểm tra chữ có thật sự hiện trên trang (font máy rút gọn bị trình hiển thị từ chối thì
        // chữ không hiện): nếu không, làm lại với font máy đầy đủ
        if substituted.is_some() && ink.is_none() && !self.ink_visible(page, idx) {
            self.no_subset = true;
            self.font_cache.clear();
            let (i2, sub2) = self.set_run_text(
                page,
                idx,
                &group.style,
                new_text,
                opt.size,
                Some(&group.style.font_name),
            )?;
            info = self.fit_and_align(page, i2, &group.style, &gb, &frame, opt)?;
            substituted = sub2;
            idx = i2;
            let mut p = self.doc.pages().get(page as i32)?;
            p.regenerate_content()?;
            if !self.ink_visible(page, idx) {
                return Err(anyhow!(
                    "Chữ mới không hiển thị được với font {}",
                    substituted.clone().unwrap_or_default()
                ));
            }
        }
        info.substituted = substituted;
        info.index = idx;
        Ok(info)
    }

    /// Tách các text object nhiều cụm có mặt trong `group` thành mỗi cụm một object (giữ nguyên
    /// vị trí), để sửa một cụm không làm xô các cụm khác. Trả về nhóm với chỉ số mới.
    fn split_objects(&mut self, group: &TextGroup) -> Result<TextGroup> {
        let mut out = group.clone();
        if group.parts.iter().all(Option::is_none) {
            return Ok(out);
        }
        let page = group.page;
        let runs = self.text_runs(page)?;
        let mut targets: Vec<usize> = group
            .indices
            .iter()
            .zip(&group.parts)
            .filter_map(|(i, p)| p.map(|_| *i))
            .collect();
        targets.sort_unstable();
        targets.dedup();
        // tách từ chỉ số lớn xuống để các chỉ số nhỏ hơn không đổi
        for &idx in targets.iter().rev() {
            let segs: Vec<&TextRun> = runs.iter().filter(|r| r.index == idx).collect();
            self.split_one(page, idx, &segs)?;
        }
        // chỉ số mới = chỉ số cũ + số object chèn thêm phía trước + thứ tự cụm
        for (i, part) in out.indices.iter_mut().zip(out.parts.iter_mut()) {
            let added: usize = targets
                .iter()
                .filter(|&&t| t < *i)
                .map(|&t| runs.iter().filter(|r| r.index == t).count() - 1)
                .sum();
            *i += added + part.take().unwrap_or(0);
        }
        out.style.index = out.indices[0];
        out.style.part = None;
        // khung nét chữ thật (khung cụm trước khi tách là khung ký tự, rộng hơn một chút)
        let corners: Vec<(f32, f32)> = self
            .text_runs(page)?
            .iter()
            .filter(|r| out.indices.contains(&r.index))
            .flat_map(|r| [(r.bounds.x0, r.bounds.y0), (r.bounds.x1, r.bounds.y1)])
            .collect();
        if !corners.is_empty() {
            out.bounds = R::from_points(&corners);
        }
        Ok(out)
    }

    fn split_one(&mut self, page: usize, idx: usize, segs: &[&TextRun]) -> Result<()> {
        for (k, seg) in segs.iter().enumerate() {
            // object gốc đang đứng sau các cụm đã chèn
            self.insert_segment(page, idx + k, idx + k, seg, None)?;
        }
        {
            let mut p = self.doc.pages().get(page as i32)?;
            p.objects_mut().remove_object_at_index(idx + segs.len())?;
            p.regenerate_content()?;
        }
        // font nhúng ghi lại sai chữ thì dùng font máy; rồi chỉnh bề ngang cho khớp chỗ cũ
        for (k, seg) in segs.iter().enumerate() {
            let at = idx + k;
            let same = self
                .text_runs(page)?
                .iter()
                .filter(|r| r.index == at)
                .map(|r| squash(&r.text))
                .collect::<String>()
                == squash(&seg.text);
            if !same {
                let q = font_query(seg, None);
                let (path, _) = fontmatch::find(&q).ok_or_else(|| {
                    anyhow!(
                        "Không tìm thấy font phù hợp trên máy cho \"{}\"",
                        seg.font_name
                    )
                })?;
                let token = self.load_font(&path, &seg.text)?;
                self.insert_segment(page, at, at, seg, Some(token))?;
                let mut p = self.doc.pages().get(page as i32)?;
                p.objects_mut().remove_object_at_index(at + 1)?;
                p.regenerate_content()?;
            }
            let mut p = self.doc.pages().get(page as i32)?;
            let mut o = p.objects().get(at)?;
            let w = quad_to_r(&o.bounds()?).w();
            let k = if w > 0.1 { seg.bounds.w() / w } else { 1.0 };
            // lệch nhỏ là do khung nét chữ hẹp hơn khung ký tự, không chỉnh
            if !(0.85..=1.15).contains(&k) && seg.text.chars().count() > 3 {
                let x = seg.matrix.e;
                o.transform(k, 0.0, 0.0, 1.0, x - x * k, 0.0)?;
                drop(o);
                p.regenerate_content()?;
            }
        }
        Ok(())
    }

    /// Chèn tại `at` một text object chứa cụm `seg`, cùng kiểu với object `src`.
    fn insert_segment(
        &mut self,
        page: usize,
        src: usize,
        at: usize,
        seg: &TextRun,
        token: Option<PdfFontToken>,
    ) -> Result<()> {
        let mut p = self.doc.pages().get(page as i32)?;
        let obj = {
            let o = p.objects().get(src)?;
            let t = o
                .as_text_object()
                .ok_or_else(|| anyhow!("Đối tượng không còn là chữ"))?;
            let mut n = match token {
                Some(tk) => PdfPageTextObject::new(&self.doc, &seg.text, tk, pts(seg.unscaled))?,
                None => PdfPageTextObject::new(&self.doc, &seg.text, t.font(), pts(seg.unscaled))?,
            };
            n.set_fill_color(o.fill_color()?)?;
            let _ = n.set_render_mode(t.render_mode());
            let m = seg.matrix;
            n.transform(m.a, m.b, m.c, m.d, m.e, m.f)?;
            n
        };
        p.objects_mut()
            .insert_object_at_index(at, PdfPageObject::Text(obj))?;
        Ok(())
    }

    /// Sửa đối tượng đang chọn bằng `f(editor, chỉ số)`. Nếu đó là một cụm (`part`) của dòng chữ
    /// nhiều cụm thì tách dòng trước; việc tách và `f` gộp thành một bước hoàn tác, `f` lỗi thì
    /// trả lại như cũ. Trả về (chỉ số đối tượng đã đưa cho `f`, kết quả).
    pub fn edit_cluster<T>(
        &mut self,
        page: usize,
        index: usize,
        part: Option<usize>,
        f: impl FnOnce(&mut Editor, usize) -> Result<T>,
    ) -> Result<(usize, T)> {
        let Some(k) = part else {
            return f(self, index).map(|v| (index, v));
        };
        let runs = self.text_runs(page)?;
        let segs: Vec<&TextRun> = runs.iter().filter(|r| r.index == index).collect();
        if k >= segs.len() {
            return Err(anyhow!("Không thấy cụm chữ"));
        }
        self.begin_page_edit(page)?;
        let mark = self.pushes;
        let r = self.split_one(page, index, &segs).and_then(|()| {
            self.bump(page);
            f(self, index + k)
        });
        // bỏ các bản sao lưu `f` tạo thêm: bản trước khi tách là đủ
        for _ in mark..self.pushes {
            self.undo.pop();
        }
        self.pushes = mark;
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r.map(|v| (index + k, v))
    }

    /// Như `render_object`, nhưng với một cụm chữ thì chỉ lấy phần ảnh của cụm đó.
    pub fn render_cluster(
        &self,
        page: usize,
        index: usize,
        part: Option<usize>,
        max_px: Option<u32>,
    ) -> Result<(RgbaImage, R)> {
        let (img, full) = self.render_object(page, index, max_px)?;
        let Some(run) = self
            .text_runs_cached(page)
            .into_iter()
            .find(|r| part.is_some() && r.index == index && r.part == part)
        else {
            return Ok((img, full));
        };
        let g = self.geom(page)?;
        let (d, c) = (full.transform(&g.to_disp), run.bounds.transform(&g.to_disp));
        let px = |v: f32, lo: f32, len: f32, n: u32| {
            (((v - lo) / len.max(0.01)) * n as f32)
                .round()
                .clamp(0.0, n as f32) as u32
        };
        let (x0, x1) = (
            px(c.x0, d.x0, d.w(), img.width()),
            px(c.x1, d.x0, d.w(), img.width()),
        );
        let (y0, y1) = (
            px(c.y0, d.y0, d.h(), img.height()),
            px(c.y1, d.y0, d.h(), img.height()),
        );
        if x1 <= x0 || y1 <= y0 {
            return Ok((img, full));
        }
        let out = image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image();
        Ok((out, run.bounds))
    }

    /// Đối tượng chữ `idx` có vẽ ra điểm ảnh màu chữ không (kiểm tra bằng cách vẽ vùng của nó).
    fn ink_visible(&self, page: usize, idx: usize) -> bool {
        let Ok(p) = self.doc.pages().get(page as i32) else {
            return true;
        };
        let Ok(o) = p.objects().get(idx) else {
            return true;
        };
        let (Ok(q), Ok(c)) = (o.bounds(), o.fill_color()) else {
            return true;
        };
        let b = quad_to_r(&q);
        if b.w() < 1.0 || b.h() < 1.0 {
            return false;
        }
        drop(o);
        drop(p);
        let Ok(clip) = self.snapshot_render(page, &Region::Rect(b)) else {
            return true;
        };
        let (cr, cg, cb) = (c.red() as i32, c.green() as i32, c.blue() as i32);
        let n = clip.image.pixels().len().max(1);
        let hits = clip
            .image
            .pixels()
            .filter(|p| {
                p[3] > 0
                    && (p[0] as i32 - cr).abs()
                        + (p[1] as i32 - cg).abs()
                        + (p[2] as i32 - cb).abs()
                        < 90
            })
            .count();
        hits >= 3.max(n / 400)
    }

    /// Thêm chữ mới tại (x, đường chân chữ), cùng kiểu với `style`.
    pub fn add_text(
        &mut self,
        page: usize,
        x: f32,
        baseline: f32,
        style: &TextRun,
        text: &str,
        opt: TextOptions,
    ) -> Result<TextEditInfo> {
        if text.trim().is_empty() {
            return Err(anyhow!("Chữ rỗng"));
        }
        self.begin_page_edit(page)?;
        let run = |ed: &mut Editor| -> Result<TextEditInfo> {
            // Chữ mới dùng font máy cùng họ / đậm / nghiêng với chữ mẫu, chép màu, kiểu tô,
            // cỡ chữ, tỉ lệ và độ nghiêng; đặt gốc chữ tại (x, đường chân chữ).
            let q = font_query(style, opt.font);
            let (path, family) = fontmatch::find(&q).ok_or_else(|| {
                anyhow!(
                    "Không tìm thấy font phù hợp trên máy cho \"{}\"",
                    style.font_name
                )
            })?;
            let token = ed.load_font(&path, text)?;
            let (render, fill) = if style.invisible {
                // kiểu lấy từ lớp chữ OCR: chữ mới hiện, màu mực của dòng mẫu trên ảnh
                let (ink, _) = ed.ink_and_paper(page, &style.bounds);
                (
                    PdfPageTextRenderMode::FilledUnstroked,
                    PdfColor::new(ink[0], ink[1], ink[2], 255),
                )
            } else {
                let p = ed.doc.pages().get(page as i32)?;
                match p.objects().get(style.index) {
                    Ok(o) if o.as_text_object().is_some() => (
                        o.as_text_object()
                            .map(|t| t.render_mode())
                            .unwrap_or(PdfPageTextRenderMode::FilledUnstroked),
                        o.fill_color()?,
                    ),
                    _ => (
                        PdfPageTextRenderMode::FilledUnstroked,
                        PdfColor::new(
                            style.color[0],
                            style.color[1],
                            style.color[2],
                            style.color[3],
                        ),
                    ),
                }
            };
            // chữ mới không co giãn ngang theo lớp OCR
            let style = &{
                let mut s = style.clone();
                if s.invisible {
                    let yu = (s.matrix.c * s.matrix.c + s.matrix.d * s.matrix.d).sqrt();
                    let xu = (s.matrix.a * s.matrix.a + s.matrix.b * s.matrix.b)
                        .sqrt()
                        .max(1e-4);
                    s.matrix.a *= yu / xu;
                    s.matrix.b *= yu / xu;
                }
                s
            };
            let mut nt = PdfPageTextObject::new(&ed.doc, text, token, pts(style.unscaled))?;
            nt.set_fill_color(fill)?;
            let _ = nt.set_render_mode(render);
            let m = style.matrix;
            nt.transform(m.a, m.b, m.c, m.d, x, baseline)?;
            let mut p = ed.doc.pages().get(page as i32)?;
            p.objects_mut().add_text_object(nt)?;
            let idx = p.objects().len() - 1;
            drop(p);
            if let Some(sz) = opt.size
                && (sz - style.size).abs() > 0.01
                && style.size > 0.0
            {
                let k = sz / style.size;
                let p = ed.doc.pages().get(page as i32)?;
                let mut o = p.objects().get(idx)?;
                let t = Affine::scale_about(k, k, x, baseline);
                o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
            }
            let substituted = Some(family);
            // khung tại vị trí mới: từ điểm bấm tới đường kẻ / chữ bên phải
            let align = opt.align.unwrap_or(TextAlign::Left);
            let probe = match align {
                TextAlign::Left => R {
                    x0: x,
                    x1: x + 0.5,
                    y0: baseline,
                    y1: baseline + style.size * 0.7,
                },
                TextAlign::Right => R {
                    x0: x - 0.5,
                    x1: x,
                    y0: baseline,
                    y1: baseline + style.size * 0.7,
                },
                TextAlign::Center => R {
                    x0: x - 0.25,
                    x1: x + 0.25,
                    y0: baseline,
                    y1: baseline + style.size * 0.7,
                },
            };
            let frame = ed.text_frame(page, &probe, &[idx])?;
            let mut info =
                ed.fit_and_align(page, idx, style, &probe, &TextFrame { align, ..frame }, opt)?;
            info.substituted = substituted;
            info.index = idx;
            let mut p = ed.doc.pages().get(page as i32)?;
            p.regenerate_content()?;
            Ok(info)
        };
        let mut r = run(self);
        if let Ok(info) = &r
            && !style.invisible
            && !self.no_subset
            && !self.ink_visible(page, info.index)
        {
            // font máy rút gọn không hiển thị được: làm lại với font đầy đủ
            let idx = info.index;
            if let Ok(mut p) = self.doc.pages().get(page as i32) {
                let _ = p.objects_mut().remove_object_at_index(idx);
                let _ = p.regenerate_content();
            }
            self.no_subset = true;
            self.font_cache.clear();
            r = run(self);
        }
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    /// Đặt chữ cho text object `idx`. Dùng font nhúng sẵn nếu đủ ký tự, nếu không thì thay bằng
    /// text object mới dùng font hệ thống cùng họ. Trả về (chỉ số object, tên font thay thế).
    fn set_run_text(
        &mut self,
        page: usize,
        idx: usize,
        style: &TextRun,
        text: &str,
        size: Option<f32>,
        family: Option<&str>,
    ) -> Result<(usize, Option<String>)> {
        // Font nhúng thường chỉ chứa các ký tự đã dùng; PDFium có thể "nhận" ký tự không có trong font
        // (đổi sang mã .notdef) nên chỉ dùng lại font nhúng khi mọi ký tự mới đã xuất hiện trên trang
        // với cùng font đó.
        let seen: std::collections::HashSet<char> = self
            .text_runs_cached(page)
            .iter()
            .filter(|r| r.font_name == style.font_name)
            .flat_map(|r| r.text.chars().collect::<Vec<_>>())
            .collect();
        let all_seen = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .all(|c| seen.contains(&c));
        let mut p = self.doc.pages().get(page as i32)?;
        let ok = family.is_none() && all_seen && {
            let mut o = p.objects().get(idx)?;
            let t = o
                .as_text_object_mut()
                .ok_or_else(|| anyhow!("Không phải đối tượng chữ"))?;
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
        if ok {
            // đổi chữ trực tiếp trên đối tượng không đánh dấu trang cần ghi lại: ghi ngay
            p.regenerate_content()?;
        }
        let mut substituted = None;
        let idx = if ok {
            idx
        } else {
            // font nhúng thiếu ký tự (hoặc người dùng chọn font khác): dùng font máy cùng họ
            let q = font_query(style, family);
            let (path, family) = fontmatch::find(&q).ok_or_else(|| {
                anyhow!(
                    "Không tìm thấy font phù hợp trên máy cho \"{}\"",
                    style.font_name
                )
            })?;
            drop(p);
            let token = self.load_font(&path, text)?;
            let mut p = self.doc.pages().get(page as i32)?;
            let (m, render, fill) = {
                let o = p.objects().get(idx)?;
                let t = o
                    .as_text_object()
                    .ok_or_else(|| anyhow!("Đối tượng không còn là chữ"))?;
                (t.matrix()?, t.render_mode(), o.fill_color()?)
            };
            let mut nt = PdfPageTextObject::new(&self.doc, text, token, pts(style.unscaled))?;
            nt.set_fill_color(fill)?;
            let _ = nt.set_render_mode(render);
            nt.transform(m.a(), m.b(), m.c(), m.d(), m.e(), m.f())?;
            p.objects_mut().remove_object_at_index(idx)?;
            p.objects_mut()
                .insert_object_at_index(idx, PdfPageObject::Text(nt))?;
            substituted = Some(family);
            idx
        };
        if let Some(sz) = size
            && (sz - style.size).abs() > 0.01
            && style.size > 0.0
        {
            let k = sz / style.size;
            let mut p = self.doc.pages().get(page as i32)?;
            let mut o = p.objects().get(idx)?;
            let m = o
                .as_text_object()
                .ok_or_else(|| anyhow!("Đối tượng không còn là chữ"))?
                .matrix()
                .map(|m| to_affine(&m))?;
            // thu phóng quanh gốc chữ (đường chân chữ, đầu dòng)
            let t = Affine::scale_about(k, k, m.e, m.f);
            o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
            drop(o);
            p.regenerate_content()?;
        }
        Ok((idx, substituted))
    }

    /// Nhúng font máy `path` (bản rút gọn chỉ chứa các ký tự của `text`). Dùng lại bản đã nhúng
    /// nếu nó đã có đủ ký tự.
    pub(super) fn load_font(&mut self, path: &Path, text: &str) -> Result<PdfFontToken> {
        let mut need: std::collections::BTreeSet<char> =
            text.chars().filter(|c| !c.is_control()).collect();
        need.insert(' ');
        if let Some(list) = self.font_cache.get(path)
            && let Some((_, t)) = list.iter().find(|(have, _)| need.is_subset(have))
        {
            return Ok(*t);
        }
        let data = std::fs::read(path)
            .with_context(|| format!("Không đọc được font {}", path.display()))?;
        if self.no_subset {
            // nhúng nguyên font (khi bản rút gọn không hiển thị được)
            let all: std::collections::BTreeSet<char> = ttf_parser::Face::parse(&data, 0)
                .map(|f| {
                    let mut v = std::collections::BTreeSet::new();
                    if let Some(t) = f.tables().cmap {
                        for st in t.subtables {
                            if st.is_unicode() {
                                st.codepoints(|c| {
                                    if let Some(ch) = char::from_u32(c) {
                                        v.insert(ch);
                                    }
                                });
                            }
                        }
                    }
                    v
                })
                .unwrap_or_default();
            let token = self
                .doc
                .fonts_mut()
                .load_true_type_from_bytes(&data, true)?;
            self.font_cache
                .entry(path.to_path_buf())
                .or_default()
                .push((all, token));
            return Ok(token);
        }
        let bytes = crate::fontsubset::subset(&data, &need).unwrap_or(data);
        let token = self
            .doc
            .fonts_mut()
            .load_true_type_from_bytes(&bytes, true)?;
        self.font_cache
            .entry(path.to_path_buf())
            .or_default()
            .push((need, token));
        Ok(token)
    }

    /// Chữ vừa sửa có hiện đúng chỗ không: khung hợp lệ, gần chỗ cũ, các ký tự đều có hình.
    fn text_obj_sane(&self, page: usize, idx: usize, old: &R) -> bool {
        let Ok(p) = self.doc.pages().get(page as i32) else {
            return false;
        };
        let Ok(o) = p.objects().get(idx) else {
            return false;
        };
        let Ok(q) = o.bounds() else { return false };
        let b = quad_to_r(&q);
        let Ok(g) = self.geom(page) else { return false };
        let page_w = g.disp_w.max(g.disp_h);
        let near = b.x0 < old.x1 + page_w * 0.5
            && b.x1 > old.x0 - page_w * 0.5
            && b.y0 < old.y1 + old.h() * 2.0
            && b.y1 > old.y0 - old.h() * 2.0;
        let ok_size = b.w() > 0.5 && b.h() > 0.5 && b.w() < page_w * 3.0;
        // mọi ký tự (trừ dấu cách) phải có hình trong font qua đúng mã ký tự đã ghi
        let glyphs_ok = o
            .as_text_object()
            .map(|t| {
                let text = t.text();
                !squash(&text).is_empty() && font_has_chars(&t.font(), &text)
            })
            .unwrap_or(false);
        near && ok_size && glyphs_ok
    }

    /// Khung chứa chữ: đường kẻ ô bảng hai bên, chữ khác cùng dòng, lề trang.
    fn text_frame(&self, page: usize, gb: &R, skip: &[usize]) -> Result<TextFrame> {
        let g = self.geom(page)?;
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
        self.walk_page(page, &mut |leaf| {
            let o = leaf.obj;
            if leaf.index.is_some_and(|i| skip.contains(&i)) {
                return;
            }
            if let Some(b) = leaf.bounds() {
                // bỏ qua nền phủ cả trang
                if b.w() < g.disp_w.max(g.disp_h) * 0.95 {
                    content_l = content_l.min(b.x0);
                    content_r = content_r.max(b.x1);
                }
            }
            match o.object_type() {
                PdfPageObjectType::Path => {
                    let Some(path) = o.as_path_object() else {
                        return;
                    };
                    let m = path
                        .matrix()
                        .map(|m| to_affine(&m).then(&leaf.outer))
                        .unwrap_or(Affine::IDENTITY);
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
                                if let Some(a) = prev
                                    && (a.0 - pt.0).abs() < 0.6
                                {
                                    add_vertical(
                                        (a.0 + pt.0) / 2.0,
                                        a.1,
                                        pt.1,
                                        &mut cell_l,
                                        &mut cell_r,
                                    );
                                }
                                if s.is_close()
                                    && let Some(st) = start
                                    && (st.0 - pt.0).abs() < 0.6
                                {
                                    add_vertical(
                                        (st.0 + pt.0) / 2.0,
                                        st.1,
                                        pt.1,
                                        &mut cell_l,
                                        &mut cell_r,
                                    );
                                }
                            }
                        }
                        prev = Some(pt);
                    }
                }
                PdfPageObjectType::Text => {
                    // chữ khác cùng dòng: không được đè lên
                    let Some(b) = leaf.bounds() else { return };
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
        })?;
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
            let b = R {
                x0: 0.0,
                y0: 0.0,
                x1: g.disp_w,
                y1: g.disp_h,
            }
            .transform(&g.to_page);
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
    fn fit_and_align(
        &mut self,
        page: usize,
        idx: usize,
        style: &TextRun,
        old: &R,
        f: &TextFrame,
        opt: TextOptions,
    ) -> Result<TextEditInfo> {
        let mut info = TextEditInfo {
            hscale: 1.0,
            shrink: 1.0,
            align: Some(f.align),
            ..Default::default()
        };
        if !style.horizontal() {
            return Ok(info);
        }
        let mut p = self.doc.pages().get(page as i32)?;
        let mut o = p.objects().get(idx)?;
        let nb = quad_to_r(&o.bounds()?);
        // lề giữ lại so với đường kẻ (như chữ cũ)
        let pad_l = f
            .cell_l
            .map(|l| (old.x0 - l).clamp(1.0, 6.0))
            .unwrap_or(0.0);
        let pad_r = f
            .cell_r
            .map(|r| (r - old.x1).clamp(1.0, 6.0))
            .unwrap_or(0.0);
        let avail = match f.align {
            TextAlign::Left => f.right - pad_r - old.x0,
            TextAlign::Right => old.x1 - (f.left + pad_l),
            TextAlign::Center => (f.right - f.left) - 2.0 * pad_l.min(pad_r).max(1.0),
        };
        let w = nb.w();
        if opt.fit && avail > 2.0 && w > avail {
            let s = avail / w;
            let (sx, sy) = if s >= 0.75 { (s, 1.0) } else { (s, s / 0.75) };
            let m = o
                .as_text_object()
                .ok_or_else(|| anyhow!("Đối tượng không còn là chữ"))?
                .matrix()
                .map(|m| to_affine(&m))?;
            let t = m
                .invert()
                .then(&Affine::new(sx, 0.0, 0.0, sy, 0.0, 0.0))
                .then(&m);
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
        drop(o);
        p.regenerate_content()?;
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
            !squash(&r.text).is_empty()
                && x >= r.bounds.x0 - pad
                && x <= r.bounds.x1 + pad
                && y >= r.bounds.y0 - pad
                && y <= r.bounds.y1 + pad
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
        return TextGroup {
            page,
            indices: vec![hit.index],
            parts: vec![hit.part],
            text: hit.text.clone(),
            bounds: hit.bounds,
            style: hit.clone(),
        };
    }
    let tol = hit.size * 0.3;
    // mọi đoạn trên cùng dòng, theo thứ tự trái -> phải
    let mut line: Vec<&TextRun> = runs
        .iter()
        .filter(|r| r.horizontal() && (r.baseline() - hit.baseline()).abs() <= tol)
        .collect();
    line.sort_by(|a, b| a.bounds.x0.total_cmp(&b.bounds.x0));
    let pos = line
        .iter()
        .position(|r| r.index == hit.index && r.part == hit.part)
        .unwrap_or(0);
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
            // chữ trong form thường mỗi ký tự một object: PDFium đã tự thêm dấu cách ở chỗ hở thật
            let spaced = r.index >= NESTED && parts[k - 1].index >= NESTED;
            if !spaced && gap > hit.size * 0.18 && !text.ends_with(' ') && !r.text.starts_with(' ')
            {
                text.push(' ');
            }
        }
        text.push_str(&r.text);
    }
    // dấu thanh vẽ rời (o + ˇ) gộp lại thành một ký tự
    if text
        .chars()
        .any(unicode_normalization::char::is_combining_mark)
    {
        text = text.nfc().collect();
    }
    let bounds = R::from_points(
        &parts
            .iter()
            .flat_map(|r| [(r.bounds.x0, r.bounds.y0), (r.bounds.x1, r.bounds.y1)])
            .collect::<Vec<_>>(),
    );
    TextGroup {
        page,
        indices: parts.iter().map(|r| r.index).collect(),
        parts: parts.iter().map(|r| r.part).collect(),
        text: text.trim_end().to_string(),
        bounds,
        style: parts[0].clone(),
    }
}

/// Cắt một đoạn chữ thành các cụm tại những chỗ hở rộng hơn 0,9 cỡ chữ (dấu cách căn cột, bước
/// nhảy trong lệnh TJ). Cùng ngưỡng với `group_from` nên các cụm không bị gom lại.
fn push_segments(out: &mut Vec<TextRun>, run: TextRun, pt: &PdfPageText, t: &PdfPageTextObject) {
    struct Seg {
        text: String,
        x0: f32,
        x1: f32,
        origin: f32,
    }
    let mut segs: Vec<Seg> = vec![];
    let mut spaces = String::new();
    if let Ok(chars) = pt.chars_for_object(t) {
        for c in chars.iter() {
            let Some(ch) = c.unicode_char() else { continue };
            if ch.is_whitespace() || ch.is_control() && ch != '\u{2}' {
                if ch == ' ' && !(c.is_generated().unwrap_or(false) && spaces.ends_with(' ')) {
                    spaces.push(' ');
                }
                continue;
            }
            let ch = if ch == '\u{2}' { '-' } else { ch };
            let (Ok(b), Ok((ox, _))) = (c.loose_bounds(), c.origin()) else {
                continue;
            };
            let (x0, x1) = (b.left().value, b.right().value);
            match segs.last_mut() {
                Some(s) if x0 - s.x1 <= run.size * 0.9 => {
                    s.text.push_str(&spaces);
                    s.text.push(ch);
                    s.x1 = s.x1.max(x1);
                }
                _ => segs.push(Seg {
                    text: ch.to_string(),
                    x0,
                    x1,
                    origin: ox.value,
                }),
            }
            spaces.clear();
        }
    }
    if segs.len() < 2 {
        out.push(run);
        return;
    }
    for (k, s) in segs.into_iter().enumerate() {
        let mut r = run.clone();
        r.text = s.text;
        r.bounds.x0 = s.x0;
        r.bounds.x1 = s.x1;
        r.matrix.e = s.origin;
        r.part = Some(k);
        out.push(r);
    }
}

// ============================================================================ sửa cả đoạn văn

/// Một đoạn văn: nhiều dòng liền nhau cùng kiểu chữ, cùng lề, khoảng cách dòng đều.
#[derive(Clone, Debug)]
pub struct TextPara {
    pub page: usize,
    /// các dòng, từ trên xuống
    pub lines: Vec<TextGroup>,
    /// nội dung (các dòng nối bằng dấu cách)
    pub text: String,
    pub bounds: R,
    pub style: TextRun,
    /// khoảng cách giữa hai đường chân chữ
    pub leading: f32,
    pub align: TextAlign,
    /// căn đều hai bên
    pub justify: bool,
    /// thụt đầu dòng của dòng đầu (pt)
    pub indent: f32,
}

/// Đường kẻ ngang trên trang: (y, x0, x1).
type HRule = (f32, f32, f32);

fn line_base(g: &TextGroup) -> f32 {
    g.style.matrix.f
}

/// Dòng mở đầu một mục danh sách: "1.", "12)", "•"…
fn list_item(s: &str) -> bool {
    let s = s.trim_start();
    let rest = s.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = s.len() - rest.len();
    s.starts_with(['•', '▪', '●', '○', '‣'])
        || (1..=3).contains(&digits) && rest.starts_with(['.', ')'])
            // "1.234": số, không phải mục danh sách
            && !rest[1..].starts_with(|c: char| c.is_ascii_digit())
}

fn x_overlap(a: &R, b: &R) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1
}

impl Editor {
    /// Mọi dòng chữ (nằm ngang) của trang, từ trên xuống.
    fn all_lines(&self, page: usize) -> Vec<TextGroup> {
        let runs = self.text_runs_cached(page);
        let mut order: Vec<&TextRun> = runs
            .iter()
            .filter(|r| r.horizontal() && !squash(&r.text).is_empty())
            .collect();
        order.sort_by(|a, b| {
            b.baseline()
                .total_cmp(&a.baseline())
                .then(a.bounds.x0.total_cmp(&b.bounds.x0))
        });
        let mut used = std::collections::HashSet::new();
        let mut out = vec![];
        for r in order {
            if used.contains(&(r.index, r.part)) {
                continue;
            }
            let g = group_from(page, &runs, r);
            used.extend(g.indices.iter().copied().zip(g.parts.iter().copied()));
            out.push(g);
        }
        out
    }

    /// Các đường kẻ ngang (viền bảng, gạch chân…).
    fn h_rules(&self, page: usize) -> Vec<HRule> {
        let mut v = vec![];
        let _ = self.walk_page(page, &mut |leaf| {
            let Some(path) = leaf.obj.as_path_object() else {
                return;
            };
            let m = path
                .matrix()
                .map(|m| to_affine(&m).then(&leaf.outer))
                .unwrap_or(Affine::IDENTITY);
            let segs = path.segments();
            let mut start: Option<(f32, f32)> = None;
            let mut prev: Option<(f32, f32)> = None;
            let mut add = |a: (f32, f32), c: (f32, f32)| {
                if (a.1 - c.1).abs() < 0.6 && (a.0 - c.0).abs() > 3.0 {
                    v.push(((a.1 + c.1) / 2.0, a.0.min(c.0), a.0.max(c.0)));
                }
            };
            for k in 0..segs.len() {
                let Ok(s) = segs.get(k) else { continue };
                let pt = m.apply(s.x().value, s.y().value);
                if s.segment_type() == PdfPathSegmentType::MoveTo {
                    start = Some(pt);
                } else {
                    if let Some(a) = prev {
                        add(a, pt);
                    }
                    if s.is_close()
                        && let Some(st) = start
                    {
                        add(pt, st);
                    }
                }
                prev = Some(pt);
            }
            // hình chữ nhật mỏng (đường kẻ vẽ bằng ô tô màu)
            if let Some(b) = leaf.bounds()
                && b.h() < 2.0
                && b.w() > 3.0
            {
                v.push(((b.y0 + b.y1) / 2.0, b.x0, b.x1));
            }
        });
        v
    }

    /// Mọi đoạn văn của trang (dòng lẻ cũng là một đoạn một dòng), nhớ đệm theo phiên bản trang.
    pub fn paragraphs_cached(&self, page: usize) -> Vec<TextPara> {
        let ver = self.page_versions.get(page).copied().unwrap_or(0);
        if let Some((v, p)) = self.paras_cache.borrow().get(&page)
            && *v == ver
        {
            return p.clone();
        }
        let p = self.find_paragraphs(page);
        self.paras_cache.borrow_mut().insert(page, (ver, p.clone()));
        p
    }

    fn find_paragraphs(&self, page: usize) -> Vec<TextPara> {
        let lines = self.all_lines(page);
        let rules = self.h_rules(page);
        // dòng ngay bên dưới (cùng cột) của dòng i
        let below = |i: usize| -> Option<usize> {
            let a = &lines[i];
            lines
                .iter()
                .enumerate()
                .filter(|(j, b)| {
                    *j != i && line_base(b) < line_base(a) - 0.5 && x_overlap(&a.bounds, &b.bounds)
                })
                .max_by(|x, y| line_base(x.1).total_cmp(&line_base(y.1)))
                .map(|(j, _)| j)
        };
        let ruled = |a: &TextGroup, b: &TextGroup| -> bool {
            let (hi, lo) = (line_base(a), line_base(b));
            rules.iter().any(|&(y, x0, x1)| {
                y < hi - 0.5
                    && y > lo
                    && x0 < a.bounds.x1.min(b.bounds.x1)
                    && x1 > a.bounds.x0.max(b.bounds.x0)
            })
        };
        // dòng nhiều cột (tách từ một object, hoặc ≥3 cụm cùng hàng) là bảng, không phải đoạn văn
        let tabular: Vec<bool> = lines
            .iter()
            .map(|a| {
                a.parts.iter().any(Option::is_some)
                    || lines
                        .iter()
                        .filter(|b| (line_base(a) - line_base(b)).abs() <= a.style.size * 0.3)
                        .count()
                        >= 3
            })
            .collect();
        let compatible = |a: &TextGroup, b: &TextGroup, first: bool| -> Option<f32> {
            let s = a.style.size;
            if !a.style.same_style(&b.style) {
                return None;
            }
            let gap = line_base(a) - line_base(b);
            if gap < s * 0.95 || gap > s * 2.3 {
                return None;
            }
            let (ab, bb) = (&a.bounds, &b.bounds);
            let left = (ab.x0 - bb.x0).abs() < s * 0.6
                || (first && ab.x0 > bb.x0 && ab.x0 - bb.x0 < s * 4.0);
            let right = (ab.x1 - bb.x1).abs() < s * 0.6;
            let center = ((ab.x0 + ab.x1) / 2.0 - (bb.x0 + bb.x1) / 2.0).abs() < s * 0.6;
            if !(left || right || center) || ruled(a, b) {
                return None;
            }
            Some(gap)
        };
        let mut used = vec![false; lines.len()];
        let mut out = vec![];
        for start in 0..lines.len() {
            if used[start] {
                continue;
            }
            let mut idx = vec![start];
            used[start] = true;
            let mut leading: Option<f32> = None;
            let mut cur = start;
            while let Some(nx) = below(cur) {
                if used[nx] || tabular[cur] || tabular[nx] {
                    break;
                }
                // mỗi mục của danh sách đánh số là một đoạn riêng
                if list_item(&lines[start].text) && list_item(&lines[nx].text) {
                    break;
                }
                let first = idx.len() == 1;
                let Some(gap) = compatible(&lines[cur], &lines[nx], first) else {
                    break;
                };
                if let Some(l) = leading
                    && (gap - l).abs() > lines[cur].style.size * 0.2
                {
                    break;
                }
                // dòng dưới phải thuộc đúng cột này: dòng trên của nó cũng là `cur`
                leading.get_or_insert(gap);
                idx.push(nx);
                used[nx] = true;
                cur = nx;
            }
            out.push(self.make_para(
                page,
                idx.iter().map(|&i| lines[i].clone()).collect(),
                leading,
            ));
        }
        out
    }

    fn make_para(&self, page: usize, lines: Vec<TextGroup>, leading: Option<f32>) -> TextPara {
        let style = lines[0].style.clone();
        let s = style.size;
        let bounds = R::from_points(
            &lines
                .iter()
                .flat_map(|g| [(g.bounds.x0, g.bounds.y0), (g.bounds.x1, g.bounds.y1)])
                .collect::<Vec<_>>(),
        );
        let text = lines
            .iter()
            .map(|g| g.text.trim())
            .collect::<Vec<_>>()
            .join(" ");
        let n = lines.len();
        let rest_left = if n > 1 {
            lines[1..]
                .iter()
                .map(|g| g.bounds.x0)
                .fold(f32::MAX, f32::min)
        } else {
            lines[0].bounds.x0
        };
        let lefts_eq = lines[1..]
            .iter()
            .all(|g| (g.bounds.x0 - rest_left).abs() < 1.0);
        let indent = if n > 1 && lefts_eq && lines[0].bounds.x0 - rest_left > 1.0 {
            lines[0].bounds.x0 - rest_left
        } else {
            0.0
        };
        let left_all =
            lefts_eq && (n == 1 || (lines[0].bounds.x0 - rest_left).abs() < 1.0 || indent > 0.0);
        let rights: Vec<f32> = lines.iter().map(|g| g.bounds.x1).collect();
        let max_r = rights.iter().copied().fold(f32::MIN, f32::max);
        let centers: Vec<f32> = lines
            .iter()
            .map(|g| (g.bounds.x0 + g.bounds.x1) / 2.0)
            .collect();
        let centers_eq = centers.iter().all(|c| (c - centers[0]).abs() < 1.5);
        let rights_eq = rights.iter().all(|r| (r - max_r).abs() < 1.5);
        let nonlast_full = n >= 2 && rights[..n - 1].iter().all(|r| (r - max_r).abs() < 1.5);
        let (align, justify) = if n >= 2 && centers_eq && !left_all {
            (TextAlign::Center, false)
        } else if n >= 2 && rights_eq && !left_all {
            (TextAlign::Right, false)
        } else if n == 1 {
            (
                self.text_frame(page, &lines[0].bounds, &lines[0].indices)
                    .map(|f| f.align)
                    .unwrap_or(TextAlign::Left),
                false,
            )
        } else {
            (TextAlign::Left, nonlast_full && n >= 3)
        };
        TextPara {
            page,
            leading: leading.unwrap_or(s * 1.2),
            lines,
            text,
            bounds,
            style,
            align,
            justify,
            indent,
        }
    }

    /// Đoạn văn tại điểm (x, y) toạ độ trang.
    pub fn paragraph_at(&self, page: usize, x: f32, y: f32) -> Option<TextPara> {
        let g = self.text_group_at(page, x, y)?;
        self.paragraphs_cached(page).into_iter().find(|p| {
            p.lines
                .iter()
                .any(|l| l.indices.iter().any(|i| g.indices.contains(i)))
        })
    }

    /// Đoạn văn dưới con trỏ (dùng bộ nhớ đệm).
    pub fn paragraph_hover(&self, page: usize, x: f32, y: f32) -> Option<TextPara> {
        let g = self.text_group_hover(page, x, y)?;
        self.paragraphs_cached(page).into_iter().find(|p| {
            p.lines
                .iter()
                .any(|l| l.indices.iter().any(|i| g.indices.contains(i)))
        })
    }

    /// Thay nội dung cả đoạn văn và dàn lại dòng: giữ font, cỡ, màu, khoảng cách dòng, lề và kiểu căn;
    /// xuống dòng mới trong `text` được giữ. Đoạn dài hơn chỗ trống bên dưới (đường kẻ, chữ khác) thì
    /// co ngang rồi thu nhỏ chữ cho vừa (nếu `opt.fit`).
    pub fn replace_paragraph(
        &mut self,
        para: &TextPara,
        text: &str,
        opt: TextOptions,
    ) -> Result<TextEditInfo> {
        let page = para.page;
        self.begin_page_edit(page)?;
        let r = self.replace_paragraph_no_undo(para, text, opt);
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    fn replace_paragraph_no_undo(
        &mut self,
        para: &TextPara,
        text: &str,
        opt: TextOptions,
    ) -> Result<TextEditInfo> {
        let page = para.page;
        let all_idx: Vec<usize> = para
            .lines
            .iter()
            .flat_map(|l| l.indices.iter().copied())
            .collect();
        let old = all_idx.iter().position(|&i| i == para.style.index);
        let all_idx = self.lift(page, &all_idx)?;
        let mut para = para.clone();
        if let Some(k) = old {
            para.style.index = all_idx[k];
        }
        let para = &para;
        let st = &para.style;
        let (Some(first_line), Some(last_line)) = (para.lines.first(), para.lines.last()) else {
            return Err(anyhow!("Đoạn văn không có dòng nào"));
        };
        let first_base = line_base(first_line);
        let left = para
            .lines
            .iter()
            .skip(if para.indent > 0.0 { 1 } else { 0 })
            .map(|g| g.bounds.x0)
            .fold(f32::MAX, f32::min)
            .min(para.lines[0].bounds.x0);
        let right = para.bounds.x1;
        let width = (right - left).max(st.size * 2.0);
        let center = (para.bounds.x0 + para.bounds.x1) / 2.0;
        let size0 = opt.size.unwrap_or(st.size);
        let k0 = if st.size > 0.0 { size0 / st.size } else { 1.0 };

        // chỗ trống bên dưới: đường kẻ ngang hoặc chữ khác gần nhất cùng cột, lề dưới trang
        let rules = self.h_rules(page);
        let mut limit = self
            .geom(page)
            .map(|g| {
                R {
                    x0: 0.0,
                    y0: 0.0,
                    x1: g.disp_w,
                    y1: g.disp_h,
                }
                .transform(&g.to_page)
                .y0 + 20.0
            })
            .unwrap_or(20.0);
        let last_base = line_base(last_line);
        for &(y, x0, x1) in &rules {
            if y < last_base && x0 < right && x1 > left {
                limit = limit.max(y + 1.0);
            }
        }
        for r in self.text_runs_cached(page) {
            if all_idx.contains(&r.index) || squash(&r.text).is_empty() {
                continue;
            }
            if r.bounds.y1 < last_base + 0.5 && r.bounds.x0 < right && r.bounds.x1 > left {
                limit = limit.max(r.bounds.y1 + st.size * 0.15);
            }
        }

        // font: font nhúng sẵn nếu đủ ký tự, nếu không thì font máy cùng họ (bản rút gọn)
        let (mut fill, mut render, embedded_ok) = {
            let p = self.doc.pages().get(page as i32)?;
            let o = p.objects().get(st.index)?;
            let t = o
                .as_text_object()
                .ok_or_else(|| anyhow!("Không phải đối tượng chữ"))?;
            (
                o.fill_color()?,
                t.render_mode(),
                opt.font.is_none() && font_has_chars(&t.font(), text),
            )
        };
        // đoạn OCR: xoá chữ trên ảnh scan, chữ mới hiện với màu mực
        if st.invisible {
            fill = self.ocr_prepare(page, &para.bounds, st.size)?;
            render = PdfPageTextRenderMode::FilledUnstroked;
        }
        let mut substituted = None;
        let token = if embedded_ok {
            None
        } else {
            let q = font_query(st, opt.font);
            let (path, family) = fontmatch::find(&q).ok_or_else(|| {
                anyhow!(
                    "Không tìm thấy font phù hợp trên máy cho \"{}\"",
                    st.font_name
                )
            })?;
            substituted = Some(family);
            Some(self.load_font(&path, text)?)
        };
        // lớp OCR có co giãn ngang theo ảnh: chữ mới dùng tỉ lệ thường
        let mut m = st.matrix;
        if st.invisible {
            let yu = (m.c * m.c + m.d * m.d).sqrt();
            let xu = (m.a * m.a + m.b * m.b).sqrt().max(1e-4);
            m.a *= yu / xu;
            m.b *= yu / xu;
        }
        let ma = (m.a * m.a + m.b * m.b).sqrt().max(1e-3);
        // đo chiều rộng (pt trên trang, chưa co) của một chuỗi
        let measure = |ed: &Editor, s: &str| -> f32 {
            if s.is_empty() {
                return 0.0;
            }
            let w = match token {
                Some(t) => PdfPageTextObject::new(&ed.doc, s, t, pts(st.unscaled))
                    .and_then(|o| o.width())
                    .map(|w| w.value)
                    .ok(),
                None => (|| -> Option<f32> {
                    let p = ed.doc.pages().get(page as i32).ok()?;
                    let o = p.objects().get(st.index).ok()?;
                    let font = o.as_text_object()?.font();
                    PdfPageTextObject::new(&ed.doc, s, &font, pts(st.unscaled))
                        .ok()?
                        .width()
                        .ok()
                        .map(|w| w.value)
                })(),
            };
            w.unwrap_or(s.chars().count() as f32 * st.unscaled * 0.5) * ma
        };
        // chữ cách đứng riêng có khung rỗng: đo bằng hiệu "n n" - "nn"
        let space_w =
            |ed: &Editor| -> f32 { (measure(ed, "n n") - measure(ed, "nn")).max(st.size * 0.2) };
        // ngắt dòng: (các dòng, dòng có kết thúc bằng xuống dòng cứng)
        let wrap = |ed: &Editor, scale: f32| -> Vec<(String, bool)> {
            let mut out: Vec<(String, bool)> = vec![];
            let space = space_w(ed) * scale;
            for para_txt in text.split('\n') {
                let words: Vec<&str> = para_txt.split_whitespace().collect();
                if words.is_empty() {
                    out.push((String::new(), true));
                    continue;
                }
                let mut cur = String::new();
                let mut cur_w = 0.0;
                for w in words {
                    let ww = measure(ed, w) * scale;
                    let avail = if out.is_empty() {
                        width - para.indent
                    } else {
                        width
                    };
                    if !cur.is_empty() && cur_w + space + ww > avail + 0.01 {
                        out.push((std::mem::take(&mut cur), false));
                        cur_w = 0.0;
                    }
                    if !cur.is_empty() {
                        cur.push(' ');
                        cur_w += space;
                    }
                    cur.push_str(w);
                    cur_w += ww;
                }
                out.push((cur, true));
            }
            out
        };
        // giữ lại phần lớn khoảng trống cũ phía dưới đoạn (để không dính vào đoạn / đường kẻ bên dưới)
        let clear = ((last_base - st.size * 0.22 - limit) * 0.6).max(0.0);
        let max_lines = |k: f32| -> usize {
            let lead = para.leading * k;
            let desc = st.size * k * 0.22;
            (((first_base - desc - limit - clear) / lead).floor() as i64 + 1)
                .max(para.lines.len() as i64) as usize
        };
        // co ngang trước (tối đa 85%), sau đó thu nhỏ cỡ chữ (tối đa 70%)
        let mut hs = 1.0f32;
        let mut k = k0;
        let mut lines = wrap(self, k * hs);
        if opt.fit {
            while lines.len() > max_lines(k) && hs > 0.86 {
                hs -= 0.03;
                lines = wrap(self, k * hs);
            }
            while lines.len() > max_lines(k) && k > k0 * 0.71 {
                k -= k0 * 0.05;
                lines = wrap(self, k * hs);
            }
        }
        let overflow = lines.len() > max_lines(k);

        // tạo text object mới cho từng dòng (hoặc từng từ khi căn đều hai bên)
        let mut objs: Vec<PdfPageTextObject> = vec![];
        let new_obj = |ed: &Editor, s: &str, x: f32, y: f32| -> Result<PdfPageTextObject> {
            let mut o = match token {
                Some(t) => PdfPageTextObject::new(&ed.doc, s, t, pts(st.unscaled))?,
                None => {
                    let p = ed.doc.pages().get(page as i32)?;
                    let so = p.objects().get(st.index)?;
                    let font = so
                        .as_text_object()
                        .ok_or_else(|| anyhow!("Đối tượng không còn là chữ"))?
                        .font();
                    PdfPageTextObject::new(&ed.doc, s, &font, pts(st.unscaled))?
                }
            };
            o.set_fill_color(fill)?;
            let _ = o.set_render_mode(render);
            o.transform(m.a * k * hs, m.b * k, m.c * k, m.d * k, x, y)?;
            Ok(o)
        };
        let space = space_w(self) * k * hs;
        for (i, (line, hard)) in lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let y = first_base - i as f32 * para.leading * k;
            let x_left = if i == 0 { left + para.indent } else { left };
            let w = measure(self, line) * k * hs;
            let avail = if i == 0 { width - para.indent } else { width };
            if para.justify && !hard && para.align == TextAlign::Left {
                let words: Vec<&str> = line.split(' ').collect();
                if words.len() > 1 {
                    let ws: Vec<f32> = words.iter().map(|w| measure(self, w) * k * hs).collect();
                    let extra = (avail - ws.iter().sum::<f32>()) / (words.len() - 1) as f32;
                    let mut x = x_left;
                    for (wd, ww) in words.iter().zip(&ws) {
                        objs.push(new_obj(self, wd, x, y)?);
                        x += ww + extra.max(space * 0.5);
                    }
                    continue;
                }
            }
            let x = match para.align {
                TextAlign::Left => x_left,
                TextAlign::Right => right - w,
                TextAlign::Center => center - w / 2.0,
            };
            objs.push(new_obj(self, line, x, y)?);
        }
        // gỡ chữ cũ (từ chỉ số lớn xuống), thêm chữ mới
        let mut p = self.doc.pages().get(page as i32)?;
        p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let mut rm = all_idx.clone();
        rm.sort_unstable_by(|a, b| b.cmp(a));
        for i in rm {
            p.objects_mut().remove_object_at_index(i)?;
        }
        let mut index = 0;
        for o in objs {
            p.objects_mut().add_text_object(o)?;
            index = p.objects().len() - 1;
        }
        p.regenerate_content()?;
        Ok(TextEditInfo {
            substituted,
            hscale: hs,
            shrink: k / k0,
            align: Some(para.align),
            index,
            lines: lines.len(),
            overflow,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::testpdf;

    const ROW: &str = "Ammonium Chloride          ROOM TEMP.";

    fn find(ed: &Editor, text: &str) -> TextRun {
        ed.text_runs(0)
            .expect("đọc chữ")
            .into_iter()
            .find(|r| r.text.trim() == text)
            .unwrap_or_else(|| panic!("không thấy {text:?}"))
    }

    fn group_of(ed: &Editor, r: &TextRun) -> TextGroup {
        let (x, y) = (r.bounds.x0 + 2.0, (r.bounds.y0 + r.bounds.y1) / 2.0);
        ed.text_group_at(0, x, y).expect("nhóm chữ")
    }

    #[test]
    fn sua_mot_cum_giu_nguyen_cum_khac() {
        let Some(mut ed) = testpdf::editor(1) else {
            return;
        };
        testpdf::text(&mut ed, 0, 50.0, 100.0, 11.0, ROW);
        let left = find(&ed, "Ammonium Chloride");
        let right = find(&ed, "ROOM TEMP.");
        let g = group_of(&ed, &left);
        assert_eq!(g.text, "Ammonium Chloride");
        ed.replace_text(&g, "Chloride", TextOptions::default())
            .expect("sửa");
        assert!((find(&ed, "Chloride").matrix.e - left.matrix.e).abs() < 1.5);
        let after = find(&ed, "ROOM TEMP.");
        assert!((after.matrix.e - right.matrix.e).abs() < 0.1);
        assert!((after.matrix.f - right.matrix.f).abs() < 0.1);
    }

    #[test]
    fn xoa_mot_cum_giu_cum_con_lai() {
        let Some(mut ed) = testpdf::editor(1) else {
            return;
        };
        testpdf::text(&mut ed, 0, 50.0, 100.0, 11.0, ROW);
        let right = find(&ed, "ROOM TEMP.");
        let g = group_of(&ed, &right);
        ed.replace_text(&g, "", TextOptions::default())
            .expect("xoá");
        let left: Vec<String> = ed
            .text_runs(0)
            .expect("đọc chữ")
            .into_iter()
            .map(|r| r.text.trim().to_string())
            .collect();
        assert_eq!(left, ["Ammonium Chloride"]);
    }

    #[test]
    fn dong_bang_khong_thanh_doan_van() {
        let Some(mut ed) = testpdf::editor(1) else {
            return;
        };
        testpdf::text(&mut ed, 0, 50.0, 100.0, 11.0, ROW);
        testpdf::text(
            &mut ed,
            0,
            50.0,
            120.0,
            11.0,
            "2827.10      0000      12125-02-9",
        );
        assert!(ed.paragraphs_cached(0).iter().all(|p| p.lines.len() == 1));
    }

    #[test]
    fn chon_va_di_chuyen_mot_cum() {
        let Some(mut ed) = testpdf::editor(1) else {
            return;
        };
        testpdf::text(&mut ed, 0, 50.0, 100.0, 11.0, ROW);
        let left = find(&ed, "Ammonium Chloride");
        let right = find(&ed, "ROOM TEMP.");
        let y = (right.bounds.y0 + right.bounds.y1) / 2.0;
        let gap = (left.bounds.x1 + right.bounds.x0) / 2.0;
        assert!(
            ed.hit_test(0, gap, y, false).is_none(),
            "chỗ hở không chọn gì"
        );
        let hit = ed
            .hit_test(0, right.bounds.x0 + 2.0, y, false)
            .expect("chọn cụm phải");
        assert!(hit.part.is_some() && hit.bounds.x0 > left.bounds.x1);

        ed.edit_cluster(0, hit.index, hit.part, |ed, i| {
            ed.transform_object(0, i, Affine::new(1.0, 0.0, 0.0, 1.0, 0.0, -30.0))
        })
        .expect("di chuyển");
        assert!((find(&ed, "ROOM TEMP.").matrix.f - (right.matrix.f - 30.0)).abs() < 0.1);
        assert!((find(&ed, "Ammonium Chloride").matrix.f - left.matrix.f).abs() < 0.1);

        // một lần hoàn tác trả lại nguyên dòng
        ed.undo().expect("hoàn tác");
        assert_eq!(ed.objects(0).expect("đối tượng").len(), 1);
    }
}
