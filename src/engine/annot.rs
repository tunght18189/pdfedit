//! Chú thích (annotation) kiểu PDF-XChange: ghi chú, hộp chữ, tô sáng / gạch chân / gạch ngang chữ,
//! bút chì, hình chữ nhật, elip, đường thẳng, mũi tên, đường gấp khúc, đa giác.
//!
//! Mỗi chú thích là một annotation PDF thật (mở được trong mọi trình đọc). PdfEdit ghi kèm khoá riêng
//! `PdfEditSpec` (JSON) mô tả hình và kiểu, để sau này sửa lại chính xác (đổi màu, kéo, đổi kích thước).
//! Hình vẽ có hình hiển thị (appearance stream) do PdfEdit tự tạo; tô sáng, ghi chú do PDFium tạo;
//! hộp chữ là annotation Stamp chứa chữ với font nhúng (hiển thị đúng tiếng Việt ở mọi trình đọc).

use super::Editor;
use crate::fontmatch::{self, FontQuery};
use crate::geom::{Affine, R};
use anyhow::{Result, anyhow};
use pdfium_render::prelude::*;
use pdfium_render::raw::*;
use serde::{Deserialize, Serialize};

const SPEC_KEY: &str = "PdfEditSpec";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AnnotKind {
    Note,
    TextBox,
    Highlight,
    Underline,
    StrikeOut,
    Pencil,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Polyline,
    Polygon,
}

impl AnnotKind {
    pub const ALL: [AnnotKind; 12] = [
        AnnotKind::Note,
        AnnotKind::TextBox,
        AnnotKind::Highlight,
        AnnotKind::Underline,
        AnnotKind::StrikeOut,
        AnnotKind::Pencil,
        AnnotKind::Rect,
        AnnotKind::Ellipse,
        AnnotKind::Line,
        AnnotKind::Arrow,
        AnnotKind::Polyline,
        AnnotKind::Polygon,
    ];
    /// tô sáng / gạch chân / gạch ngang: chọn theo dòng chữ
    pub fn is_markup(&self) -> bool {
        matches!(
            self,
            AnnotKind::Highlight | AnnotKind::Underline | AnnotKind::StrikeOut
        )
    }
    /// hình có vùng tô bên trong
    pub fn can_fill(&self) -> bool {
        matches!(
            self,
            AnnotKind::Rect | AnnotKind::Ellipse | AnnotKind::Polygon | AnnotKind::TextBox
        )
    }
    pub fn has_text(&self) -> bool {
        matches!(self, AnnotKind::Note | AnnotKind::TextBox)
    }
    /// vẽ bằng cách bấm từng đỉnh
    pub fn is_vertex(&self) -> bool {
        matches!(self, AnnotKind::Polyline | AnnotKind::Polygon)
    }
    pub fn default_style(&self) -> AnnotStyle {
        let mut s = AnnotStyle::default();
        match self {
            AnnotKind::Note => s.stroke = [255, 210, 0],
            AnnotKind::Highlight => s.stroke = [255, 235, 0],
            AnnotKind::Underline => s.stroke = [0, 160, 60],
            AnnotKind::StrikeOut => s.stroke = [220, 0, 0],
            AnnotKind::Pencil => s.stroke = [0, 0, 220],
            AnnotKind::TextBox => {
                s.stroke = [220, 0, 0];
                s.width = 1.0;
                s.text_color = [220, 0, 0];
            }
            _ => s.stroke = [220, 0, 0],
        }
        s
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AnnotStyle {
    pub stroke: [u8; 3],
    pub fill: Option<[u8; 3]>,
    /// 0..1
    pub opacity: f32,
    /// độ dày nét (pt)
    pub width: f32,
    pub dash: bool,
    /// hộp chữ: họ font (Arial, Times New Roman, Courier New…)
    pub font: String,
    pub font_size: f32,
    pub text_color: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    /// hộp chữ kiểu Typewriter: không viền, không nền, không tự ngắt dòng (chỉ xuống dòng khi Enter),
    /// khung vừa khít chữ (co giãn cả tăng lẫn giảm mỗi lần ghi)
    pub typewriter: bool,
}

impl Default for AnnotStyle {
    fn default() -> Self {
        Self {
            stroke: [220, 0, 0],
            fill: None,
            opacity: 1.0,
            width: 2.0,
            dash: false,
            font: "Arial".into(),
            font_size: 12.0,
            text_color: [0, 0, 0],
            bold: false,
            italic: false,
            typewriter: false,
        }
    }
}

/// Mô tả đầy đủ một chú thích của PdfEdit (toạ độ trang, đơn vị pt).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AnnotSpec {
    pub kind: AnnotKind,
    /// Note: [góc trên-trái]; Rect / Ellipse / TextBox: 2 góc; Line / Arrow: 2 đầu; Polyline / Polygon: các đỉnh
    pub pts: Vec<[f32; 2]>,
    /// bút chì: các nét
    pub strokes: Vec<Vec<[f32; 2]>>,
    /// tô sáng…: mỗi dòng một tứ giác (x1 y1 x2 y2 x3 y3 x4 y4: trên-trái, trên-phải, dưới-trái, dưới-phải)
    pub quads: Vec<[f32; 8]>,
    pub style: AnnotStyle,
    pub text: String,
    pub author: String,
    /// thời điểm tạo (chuỗi ngày PDF)
    pub date: String,
}

impl Default for AnnotSpec {
    fn default() -> Self {
        Self {
            kind: AnnotKind::Rect,
            pts: vec![],
            strokes: vec![],
            quads: vec![],
            style: AnnotStyle::default(),
            text: String::new(),
            author: String::new(),
            date: String::new(),
        }
    }
}

impl AnnotSpec {
    pub fn new(kind: AnnotKind, style: AnnotStyle) -> Self {
        Self {
            kind,
            style,
            ..Default::default()
        }
    }

    /// Mọi điểm hình học (để tính khung, biến đổi).
    fn all_points(&self) -> Vec<(f32, f32)> {
        let mut v: Vec<(f32, f32)> = self.pts.iter().map(|p| (p[0], p[1])).collect();
        for s in &self.strokes {
            v.extend(s.iter().map(|p| (p[0], p[1])));
        }
        for q in &self.quads {
            for k in 0..4 {
                v.push((q[2 * k], q[2 * k + 1]));
            }
        }
        v
    }

    /// Khung hình học (chưa tính độ dày nét).
    pub fn bounds(&self) -> R {
        if self.kind == AnnotKind::Note {
            let p = self.pts.first().copied().unwrap_or([0.0, 0.0]);
            return R {
                x0: p[0],
                y0: p[1] - NOTE_SIZE,
                x1: p[0] + NOTE_SIZE,
                y1: p[1],
            };
        }
        R::from_points(&self.all_points())
    }

    /// Biến đổi mọi điểm (di chuyển, đổi kích thước).
    pub fn transform(&mut self, m: &Affine) {
        let f = |p: &mut [f32; 2]| {
            let (x, y) = m.apply(p[0], p[1]);
            *p = [x, y];
        };
        if self.kind == AnnotKind::Note {
            // ghi chú giữ kích thước biểu tượng, chỉ dời vị trí
            if let Some(p) = self.pts.first_mut() {
                f(p);
            }
            return;
        }
        self.pts.iter_mut().for_each(f);
        self.strokes.iter_mut().flatten().for_each(f);
        for q in &mut self.quads {
            for k in 0..4 {
                let (x, y) = m.apply(q[2 * k], q[2 * k + 1]);
                q[2 * k] = x;
                q[2 * k + 1] = y;
            }
        }
        if self.kind == AnnotKind::TextBox {
            // hộp chữ: co giãn khung, không co giãn chữ
        }
    }
}

/// cạnh biểu tượng ghi chú (pt)
pub const NOTE_SIZE: f32 = 20.0;

/// Thông tin một annotation trên trang.
#[derive(Clone, Debug)]
pub struct AnnotInfo {
    pub index: usize,
    /// loại PDF (Square, Ink, Highlight…)
    pub subtype: String,
    pub rect: R,
    pub contents: String,
    pub author: String,
    pub date: String,
    /// Some nếu do PdfEdit tạo
    pub spec: Option<AnnotSpec>,
}

impl AnnotInfo {
    /// có thể chọn, kéo, xoá trong PdfEdit (bỏ qua liên kết, ô form, popup)
    pub fn editable(&self) -> bool {
        !matches!(
            self.subtype.as_str(),
            "Link" | "Widget" | "Popup" | "XFAWidget"
        )
    }
}

fn wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

fn subtype_name(t: i32) -> &'static str {
    match t as u32 {
        FPDF_ANNOT_TEXT => "Text",
        FPDF_ANNOT_LINK => "Link",
        FPDF_ANNOT_FREETEXT => "FreeText",
        FPDF_ANNOT_LINE => "Line",
        FPDF_ANNOT_SQUARE => "Square",
        FPDF_ANNOT_CIRCLE => "Circle",
        FPDF_ANNOT_POLYGON => "Polygon",
        FPDF_ANNOT_POLYLINE => "PolyLine",
        FPDF_ANNOT_HIGHLIGHT => "Highlight",
        FPDF_ANNOT_UNDERLINE => "Underline",
        FPDF_ANNOT_SQUIGGLY => "Squiggly",
        FPDF_ANNOT_STRIKEOUT => "StrikeOut",
        FPDF_ANNOT_STAMP => "Stamp",
        FPDF_ANNOT_CARET => "Caret",
        FPDF_ANNOT_INK => "Ink",
        FPDF_ANNOT_POPUP => "Popup",
        FPDF_ANNOT_FILEATTACHMENT => "FileAttachment",
        FPDF_ANNOT_WIDGET => "Widget",
        FPDF_ANNOT_REDACT => "Redact",
        FPDF_ANNOT_XFAWIDGET => "XFAWidget",
        _ => "Unknown",
    }
}

/// Ngày giờ hiện tại (giờ máy) dạng chuỗi ngày PDF: D:YYYYMMDDHHmmSS+07'00'.
pub fn pdf_now() -> String {
    let now = chrono::Local::now();
    let off = now.offset().local_minus_utc();
    let sign = if off < 0 { '-' } else { '+' };
    let off = off.abs();
    format!(
        "{}{}{:02}'{:02}'",
        now.format("D:%Y%m%d%H%M%S"),
        sign,
        off / 3600,
        off % 3600 / 60
    )
}

/// "D:20261217..." -> "17/12/2026 02:58"
pub fn pretty_date(s: &str) -> String {
    let s = s.trim_start_matches("D:");
    if s.len() >= 12 && s[..12].chars().all(|c| c.is_ascii_digit()) {
        format!(
            "{}/{}/{} {}:{}",
            &s[6..8],
            &s[4..6],
            &s[0..4],
            &s[8..10],
            &s[10..12]
        )
    } else {
        s.to_string()
    }
}

fn rgb(c: [u8; 3]) -> String {
    format!(
        "{:.3} {:.3} {:.3}",
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0
    )
}

fn f(v: f32) -> String {
    let s = format!("{:.2}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Hình hiển thị (lệnh vẽ PDF, toạ độ trang) và khung annotation.
fn shape_ap(spec: &AnnotSpec) -> (String, R) {
    let st = &spec.style;
    let w = st.width.max(0.1);
    let mut s = String::new();
    if st.opacity < 0.999 {
        s.push_str("/GS gs\n");
    }
    s.push_str(&format!("{} RG {} w 1 j 1 J\n", rgb(st.stroke), f(w)));
    if st.dash {
        s.push_str(&format!("[{} {}] 0 d\n", f(w * 3.0), f(w * 2.0)));
    }
    let fill = st.fill.filter(|_| spec.kind.can_fill());
    if let Some(c) = fill {
        s.push_str(&format!("{} rg\n", rgb(c)));
    }
    let paint = if fill.is_some() { "B" } else { "S" };
    let b = spec.bounds();
    let mut extra = w / 2.0 + 1.0;
    let pt = |p: &[f32; 2]| format!("{} {}", f(p[0]), f(p[1]));
    match spec.kind {
        AnnotKind::Rect => {
            s.push_str(&format!(
                "{} {} {} {} re {paint}\n",
                f(b.x0),
                f(b.y0),
                f(b.w()),
                f(b.h())
            ));
        }
        AnnotKind::Ellipse => {
            let (cx, cy, rx, ry) = (
                (b.x0 + b.x1) / 2.0,
                (b.y0 + b.y1) / 2.0,
                b.w() / 2.0,
                b.h() / 2.0,
            );
            let k = 0.5523;
            s.push_str(&format!("{} {} m\n", f(cx + rx), f(cy)));
            s.push_str(&format!(
                "{} {} {} {} {} {} c\n",
                f(cx + rx),
                f(cy + ry * k),
                f(cx + rx * k),
                f(cy + ry),
                f(cx),
                f(cy + ry)
            ));
            s.push_str(&format!(
                "{} {} {} {} {} {} c\n",
                f(cx - rx * k),
                f(cy + ry),
                f(cx - rx),
                f(cy + ry * k),
                f(cx - rx),
                f(cy)
            ));
            s.push_str(&format!(
                "{} {} {} {} {} {} c\n",
                f(cx - rx),
                f(cy - ry * k),
                f(cx - rx * k),
                f(cy - ry),
                f(cx),
                f(cy - ry)
            ));
            s.push_str(&format!(
                "{} {} {} {} {} {} c\n",
                f(cx + rx * k),
                f(cy - ry),
                f(cx + rx),
                f(cy - ry * k),
                f(cx + rx),
                f(cy)
            ));
            s.push_str(&format!("h {paint}\n"));
        }
        AnnotKind::Line | AnnotKind::Arrow => {
            if spec.pts.len() >= 2 {
                let (a, mut z) = (spec.pts[0], spec.pts[1]);
                let mut head = String::new();
                if spec.kind == AnnotKind::Arrow {
                    let (dx, dy) = (z[0] - a[0], z[1] - a[1]);
                    let len = (dx * dx + dy * dy).sqrt().max(0.01);
                    let (ux, uy) = (dx / len, dy / len);
                    let hl = (w * 4.0).max(8.0).min(len * 0.8);
                    let hw = hl * 0.45;
                    let base = [z[0] - ux * hl, z[1] - uy * hl];
                    let l = [base[0] - uy * hw, base[1] + ux * hw];
                    let r = [base[0] + uy * hw, base[1] - ux * hw];
                    head = format!(
                        "[] 0 d {} rg {} m {} l {} l h f\n",
                        rgb(st.stroke),
                        pt(&z),
                        pt(&l),
                        pt(&r)
                    );
                    z = [z[0] - ux * hl * 0.8, z[1] - uy * hl * 0.8];
                    extra = extra.max(hw + 1.0);
                }
                s.push_str(&format!("{} m {} l S\n", pt(&a), pt(&z)));
                s.push_str(&head);
            }
        }
        AnnotKind::Polyline | AnnotKind::Polygon => {
            if let Some((p0, rest)) = spec.pts.split_first() {
                s.push_str(&format!("{} m\n", pt(p0)));
                for p in rest {
                    s.push_str(&format!("{} l\n", pt(p)));
                }
                if spec.kind == AnnotKind::Polygon {
                    s.push_str(&format!("h {paint}\n"));
                } else {
                    s.push_str("S\n");
                }
            }
        }
        AnnotKind::Pencil => {
            for stroke in &spec.strokes {
                if let Some((p0, rest)) = stroke.split_first() {
                    s.push_str(&format!("{} m\n", pt(p0)));
                    if rest.is_empty() {
                        s.push_str(&format!("{} l\n", pt(p0)));
                    }
                    // làm mượt bằng đường cong qua trung điểm
                    let mut prev = *p0;
                    for (i, p) in rest.iter().enumerate() {
                        if i + 1 < rest.len() {
                            let mid =
                                [(p[0] + rest[i + 1][0]) / 2.0, (p[1] + rest[i + 1][1]) / 2.0];
                            s.push_str(&format!(
                                "{} {} {} {} {} {} c\n",
                                f(p[0]),
                                f(p[1]),
                                f(p[0]),
                                f(p[1]),
                                f(mid[0]),
                                f(mid[1])
                            ));
                            prev = mid;
                        } else {
                            s.push_str(&format!("{} l\n", pt(p)));
                            prev = *p;
                        }
                    }
                    let _ = prev;
                    s.push_str("S\n");
                }
            }
        }
        _ => {}
    }
    let r = R {
        x0: b.x0 - extra,
        y0: b.y0 - extra,
        x1: b.x1 + extra,
        y1: b.y1 + extra,
    };
    (s, r)
}

impl Editor {
    /// Chạy `f` với trang PDFium thô (con trỏ FPDF_PAGE), đóng trang sau đó.
    fn with_raw_page<T>(
        &self,
        page: usize,
        f: impl FnOnce(&dyn PdfiumLibraryBindings, FPDF_PAGE) -> T,
    ) -> Result<T> {
        let b = self.doc.raw_bindings();
        unsafe {
            let pg = b.FPDF_LoadPage(self.doc.raw_handle(), page as i32);
            if pg.is_null() {
                return Err(anyhow!("Không mở được trang {}", page + 1));
            }
            let r = f(b, pg);
            b.FPDF_ClosePage(pg);
            Ok(r)
        }
    }

    /// Danh sách annotation của trang.
    pub fn annots(&self, page: usize) -> Result<Vec<AnnotInfo>> {
        self.with_raw_page(page, |b, pg| unsafe {
            let n = b.FPDFPage_GetAnnotCount(pg).max(0);
            let mut v = Vec::with_capacity(n as usize);
            for i in 0..n {
                let a = b.FPDFPage_GetAnnot(pg, i);
                if a.is_null() {
                    continue;
                }
                let subtype = subtype_name(b.FPDFAnnot_GetSubtype(a)).to_string();
                let mut rf = FS_RECTF {
                    left: 0.0,
                    bottom: 0.0,
                    right: 0.0,
                    top: 0.0,
                };
                b.FPDFAnnot_GetRect(a, &mut rf);
                let rect = R {
                    x0: rf.left.min(rf.right),
                    y0: rf.bottom.min(rf.top),
                    x1: rf.left.max(rf.right),
                    y1: rf.bottom.max(rf.top),
                };
                let spec = get_string(b, a, SPEC_KEY)
                    .and_then(|s| serde_json::from_str::<AnnotSpec>(&s).ok());
                let contents = get_string(b, a, "Contents").unwrap_or_default();
                let author = get_string(b, a, "T").unwrap_or_default();
                let date = get_string(b, a, "M")
                    .or_else(|| get_string(b, a, "CreationDate"))
                    .unwrap_or_default();
                b.FPDFPage_CloseAnnot(a);
                v.push(AnnotInfo {
                    index: i as usize,
                    subtype,
                    rect,
                    contents,
                    author,
                    date,
                    spec,
                });
            }
            v
        })
    }

    /// Như `annots` nhưng nhớ đệm theo phiên bản trang (dùng khi rê chuột / vẽ mỗi khung hình).
    pub fn annots_cached(&self, page: usize) -> Vec<AnnotInfo> {
        let ver = self.page_versions.get(page).copied().unwrap_or(0);
        if let Some((v, a)) = self.annots_cache.borrow().get(&page)
            && *v == ver
        {
            return a.clone();
        }
        let a = self.annots(page).unwrap_or_default();
        self.annots_cache
            .borrow_mut()
            .insert(page, (ver, a.clone()));
        a
    }

    /// Annotation trên cùng tại điểm (toạ độ trang), sai số `tol` pt.
    pub fn annot_at(&self, page: usize, x: f32, y: f32, tol: f32) -> Option<AnnotInfo> {
        let list = self.annots_cached(page);
        list.into_iter()
            .rev()
            .filter(|a| a.editable())
            .find(|a| hit_annot(a, x, y, tol))
    }

    /// Thêm chú thích. Trả về chỉ số annotation mới.
    pub fn add_annot(&mut self, page: usize, spec: &AnnotSpec) -> Result<usize> {
        self.begin_page_edit(page)?;
        let r = self.create_annot(page, spec);
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    /// Thay chú thích `index` bằng mô tả mới (đổi màu, kích thước, chữ…). Annotation mới nằm trên cùng.
    pub fn update_annot(&mut self, page: usize, index: usize, spec: &AnnotSpec) -> Result<usize> {
        self.begin_page_edit(page)?;
        let r = (|| {
            self.remove_annot_raw(page, index)?;
            self.create_annot(page, spec)
        })();
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    /// Di chuyển / đổi kích thước theo biến đổi `m` (toạ độ trang). Chú thích của PdfEdit được vẽ lại;
    /// annotation khác chỉ đổi khung (hình hiển thị co giãn theo).
    pub fn transform_annot(&mut self, page: usize, index: usize, m: &Affine) -> Result<usize> {
        let info = self
            .annots(page)?
            .into_iter()
            .find(|a| a.index == index)
            .ok_or_else(|| anyhow!("Không tìm thấy chú thích"))?;
        if let Some(mut spec) = info.spec {
            spec.transform(m);
            return self.update_annot(page, index, &spec);
        }
        self.begin_page_edit(page)?;
        let nr = info.rect.transform(m);
        let r = self.with_raw_page(page, |b, pg| unsafe {
            let a = b.FPDFPage_GetAnnot(pg, index as i32);
            if a.is_null() {
                return false;
            }
            let ok = b.FPDFAnnot_SetRect(
                a,
                &FS_RECTF {
                    left: nr.x0,
                    bottom: nr.y0,
                    right: nr.x1,
                    top: nr.y1,
                },
            ) != 0;
            b.FPDFPage_CloseAnnot(a);
            ok
        });
        self.bump(page);
        match r {
            Ok(true) => Ok(index),
            _ => Err(anyhow!("Không di chuyển được chú thích")),
        }
    }

    pub fn delete_annot(&mut self, page: usize, index: usize) -> Result<()> {
        self.begin_page_edit(page)?;
        let r = self.remove_annot_raw(page, index);
        self.bump(page);
        r
    }

    /// Đổi nội dung chữ (ghi chú, hộp chữ, hoặc phần "Contents" của annotation bất kỳ).
    pub fn set_annot_text(&mut self, page: usize, index: usize, text: &str) -> Result<usize> {
        let info = self
            .annots(page)?
            .into_iter()
            .find(|a| a.index == index)
            .ok_or_else(|| anyhow!("Không tìm thấy chú thích"))?;
        if let Some(mut spec) = info.spec {
            spec.text = text.to_string();
            if spec.kind == AnnotKind::TextBox {
                return self.update_annot(page, index, &spec);
            }
            self.begin_page_edit(page)?;
            let js = serde_json::to_string(&spec)?;
            self.with_raw_page(page, |b, pg| unsafe {
                let a = b.FPDFPage_GetAnnot(pg, index as i32);
                if !a.is_null() {
                    b.FPDFAnnot_SetStringValue(a, "Contents", wide(text).as_ptr());
                    b.FPDFAnnot_SetStringValue(a, SPEC_KEY, wide(&js).as_ptr());
                    b.FPDFAnnot_SetStringValue(a, "M", wide(&pdf_now()).as_ptr());
                    b.FPDFPage_CloseAnnot(a);
                }
            })?;
            self.bump(page);
            return Ok(index);
        }
        self.begin_page_edit(page)?;
        self.with_raw_page(page, |b, pg| unsafe {
            let a = b.FPDFPage_GetAnnot(pg, index as i32);
            if !a.is_null() {
                b.FPDFAnnot_SetStringValue(a, "Contents", wide(text).as_ptr());
                b.FPDFPage_CloseAnnot(a);
            }
        })?;
        self.bump(page);
        Ok(index)
    }

    /// Gộp mọi chú thích của trang vào nội dung trang (không sửa được nữa).
    pub fn flatten_annots(&mut self, page: usize) -> Result<()> {
        self.begin_page_edit(page)?;
        self.with_raw_page(page, |b, pg| unsafe {
            b.FPDFPage_Flatten(pg, 0);
        })?;
        self.bump(page);
        Ok(())
    }

    fn remove_annot_raw(&mut self, page: usize, index: usize) -> Result<()> {
        let ok = self.with_raw_page(page, |b, pg| unsafe {
            b.FPDFPage_RemoveAnnot(pg, index as i32) != 0
        })?;
        if ok {
            Ok(())
        } else {
            Err(anyhow!("Không xoá được chú thích"))
        }
    }

    /// Các tứ giác tô sáng cho đoạn chữ từ điểm `a` tới điểm `b` (toạ độ trang). Rỗng nếu không có chữ.
    pub fn text_quads(&self, page: usize, a: (f32, f32), b: (f32, f32)) -> Vec<[f32; 8]> {
        let Ok(p) = self.doc.pages().get(page as i32) else {
            return vec![];
        };
        let Ok(text) = p.text() else { return vec![] };
        let chars: Vec<(usize, R, bool)> = text
            .chars()
            .iter()
            .filter_map(|c| {
                let r = c.loose_bounds().ok()?;
                let r = R {
                    x0: r.left().value,
                    y0: r.bottom().value,
                    x1: r.right().value,
                    y1: r.top().value,
                };
                let ws = c
                    .unicode_char()
                    .map(|ch| ch.is_whitespace())
                    .unwrap_or(true);
                (r.w() > 0.0 && r.h() > 0.0).then_some((c.index(), r, ws))
            })
            .collect();
        if chars.is_empty() {
            return vec![];
        }
        // ký tự gần mỗi điểm nhất (phải nằm sát chữ)
        let near = |x: f32, y: f32| -> Option<usize> {
            chars
                .iter()
                .enumerate()
                .map(|(k, (_, r, _))| {
                    let dx = (r.x0 - x).max(x - r.x1).max(0.0);
                    let dy = (r.y0 - y).max(y - r.y1).max(0.0);
                    (k, dx * dx + dy * dy * 4.0)
                })
                .filter(|(_, d)| *d < 36.0)
                .min_by(|p, q| p.1.total_cmp(&q.1))
                .map(|(k, _)| k)
        };
        let (Some(i), Some(j)) = (near(a.0, a.1), near(b.0, b.1)) else {
            // không bắt đầu / kết thúc trên chữ: lấy mọi ký tự nằm trong khung kéo
            let rr = R::from_points(&[a, b]);
            let sel: Vec<&(usize, R, bool)> = chars
                .iter()
                .filter(|(_, r, _)| rr.contains((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0))
                .collect();
            return lines_to_quads(&sel);
        };
        let (i, j) = if i <= j { (i, j) } else { (j, i) };
        let sel: Vec<&(usize, R, bool)> = chars[i..=j].iter().collect();
        lines_to_quads(&sel)
    }

    fn create_annot(&mut self, page: usize, spec: &AnnotSpec) -> Result<usize> {
        let mut spec = spec.clone();
        if spec.date.is_empty() {
            spec.date = pdf_now();
        }
        if spec.kind == AnnotKind::TextBox {
            return self.create_textbox(page, &spec);
        }
        let js = serde_json::to_string(&spec)?;
        let st = spec.style.clone();
        let alpha = (st.opacity.clamp(0.05, 1.0) * 255.0).round() as u32;

        self.with_raw_page(page, |b, pg| unsafe {
            let subtype = match spec.kind {
                AnnotKind::Note => FPDF_ANNOT_TEXT,
                AnnotKind::Highlight => FPDF_ANNOT_HIGHLIGHT,
                AnnotKind::Underline => FPDF_ANNOT_UNDERLINE,
                AnnotKind::StrikeOut => FPDF_ANNOT_STRIKEOUT,
                AnnotKind::Rect => FPDF_ANNOT_SQUARE,
                AnnotKind::Ellipse => FPDF_ANNOT_CIRCLE,
                // đường thẳng, mũi tên, gấp khúc, đa giác, bút chì: Ink (mọi trình đọc đều hiển thị / sửa được)
                _ => FPDF_ANNOT_INK,
            };
            let a = b.FPDFPage_CreateAnnot(pg, subtype as i32);
            if a.is_null() {
                return Err(anyhow!("PDFium không tạo được chú thích"));
            }
            let c = st.stroke;
            b.FPDFAnnot_SetColor(
                a,
                FPDFANNOT_COLORTYPE_FPDFANNOT_COLORTYPE_Color,
                c[0] as u32,
                c[1] as u32,
                c[2] as u32,
                alpha,
            );
            if let Some(fc) = st.fill.filter(|_| spec.kind.can_fill()) {
                b.FPDFAnnot_SetColor(
                    a,
                    FPDFANNOT_COLORTYPE_FPDFANNOT_COLORTYPE_InteriorColor,
                    fc[0] as u32,
                    fc[1] as u32,
                    fc[2] as u32,
                    alpha,
                );
            }
            b.FPDFAnnot_SetFlags(a, FPDF_ANNOT_FLAG_PRINT as i32);
            let rect = match spec.kind {
                AnnotKind::Note => {
                    let r = spec.bounds();
                    if !spec.text.is_empty() {
                        b.FPDFAnnot_SetStringValue(a, "Contents", wide(&spec.text).as_ptr());
                    }
                    r
                }
                AnnotKind::Highlight | AnnotKind::Underline | AnnotKind::StrikeOut => {
                    for q in &spec.quads {
                        let qp = FS_QUADPOINTSF {
                            x1: q[0],
                            y1: q[1],
                            x2: q[2],
                            y2: q[3],
                            x3: q[4],
                            y3: q[5],
                            x4: q[6],
                            y4: q[7],
                        };
                        b.FPDFAnnot_AppendAttachmentPoints(a, &qp);
                    }
                    if !spec.text.is_empty() {
                        b.FPDFAnnot_SetStringValue(a, "Contents", wide(&spec.text).as_ptr());
                    }
                    spec.bounds()
                }
                _ => {
                    b.FPDFAnnot_SetBorder(a, 0.0, 0.0, st.width);
                    if subtype == FPDF_ANNOT_INK {
                        let strokes: Vec<Vec<[f32; 2]>> = if spec.kind == AnnotKind::Pencil {
                            spec.strokes.clone()
                        } else if spec.kind == AnnotKind::Polygon {
                            let mut v = spec.pts.clone();
                            if let Some(p) = v.first().copied() {
                                v.push(p)
                            }
                            vec![v]
                        } else {
                            vec![spec.pts.clone()]
                        };
                        for s in strokes.iter().filter(|s| !s.is_empty()) {
                            let pts: Vec<FS_POINTF> =
                                s.iter().map(|p| FS_POINTF { x: p[0], y: p[1] }).collect();
                            b.FPDFAnnot_AddInkStroke(a, pts.as_ptr(), pts.len());
                        }
                    }
                    let (ap, r) = shape_ap(&spec);
                    b.FPDFAnnot_SetRect(
                        a,
                        &FS_RECTF {
                            left: r.x0,
                            bottom: r.y0,
                            right: r.x1,
                            top: r.y1,
                        },
                    );
                    b.FPDFAnnot_SetAP(
                        a,
                        FPDF_ANNOT_APPEARANCEMODE_NORMAL as i32,
                        wide(&ap).as_ptr(),
                    );
                    r
                }
            };
            if !matches!(
                spec.kind,
                AnnotKind::Rect
                    | AnnotKind::Ellipse
                    | AnnotKind::Line
                    | AnnotKind::Arrow
                    | AnnotKind::Polyline
                    | AnnotKind::Polygon
                    | AnnotKind::Pencil
            ) {
                b.FPDFAnnot_SetRect(
                    a,
                    &FS_RECTF {
                        left: rect.x0,
                        bottom: rect.y0,
                        right: rect.x1,
                        top: rect.y1,
                    },
                );
            }
            set_meta(b, a, &spec, &js);
            let idx = b.FPDFPage_GetAnnotIndex(pg, a);
            b.FPDFPage_CloseAnnot(a);
            Ok(idx.max(0) as usize)
        })?
    }

    /// Hộp chữ: annotation Stamp chứa khung + chữ (font máy nhúng vào file).
    fn create_textbox(&mut self, page: usize, spec: &AnnotSpec) -> Result<usize> {
        let st = spec.style.clone();
        // Bố cục theo chiều ĐANG HIỂN THỊ (trang có /Rotate): hộp `d` ở toạ độ hiển thị, y hướng xuống.
        // Chữ được xoay ngược lại trong toạ độ trang để sau khi PDFium xoay trang vẫn nằm ngang.
        let g = self.geom(page)?;
        let d = spec.bounds().transform(&g.to_disp);
        let q = FontQuery {
            pdf_name: st.font.clone(),
            bold: st.bold,
            italic: st.italic,
            serif: st.font.to_lowercase().contains("times")
                || st.font.to_lowercase().contains("serif"),
            fixed: st.font.to_lowercase().contains("courier")
                || st.font.to_lowercase().contains("mono"),
        };
        let (path, _) = fontmatch::find(&q)
            .ok_or_else(|| anyhow!("Không tìm thấy font \"{}\" trên máy", st.font))?;
        let token = self.load_font(&path, &spec.text)?;
        let alpha = (st.opacity.clamp(0.05, 1.0) * 255.0).round() as u8;
        let size = st.font_size.max(2.0);
        // Typewriter: không viền / không nền, không tự ngắt dòng, khung vừa khít chữ
        let tw = st.typewriter;
        let border = if tw { 0.0 } else { st.width };
        let pad = 3.0 + border / 2.0;
        // ngắt dòng theo chiều rộng hộp
        let maxw = if tw {
            f32::INFINITY
        } else {
            (d.w() - 2.0 * pad).max(size)
        };
        let measure = |doc: &PdfDocument, s: &str| -> f32 {
            PdfPageTextObject::new(doc, s, token, PdfPoints::new(size))
                .and_then(|o| o.width())
                .map(|w| w.value)
                .unwrap_or(s.chars().count() as f32 * size * 0.5)
        };
        let mut lines: Vec<String> = vec![];
        for para in spec.text.split('\n') {
            let mut cur = String::new();
            for word in para.split(' ') {
                let cand = if cur.is_empty() {
                    word.to_string()
                } else {
                    format!("{cur} {word}")
                };
                if !cur.is_empty() && measure(&self.doc, &cand) > maxw {
                    lines.push(std::mem::take(&mut cur));
                    cur = word.to_string();
                } else {
                    cur = cand;
                }
            }
            lines.push(cur);
        }
        let lh = size * 1.2;
        // hộp tự cao xuống cho đủ chữ (giữ cạnh trên, theo chiều hiển thị)
        let need_h = lines.len() as f32 * lh + 2.0 * pad;
        let dbox = if tw {
            // giữ góc trên-trái; rộng / cao đúng theo chữ (co cả khi sửa ngắn lại)
            let w = lines
                .iter()
                .map(|l| measure(&self.doc, l))
                .fold(0.0, f32::max)
                .max(size);
            R {
                x0: d.x0,
                y0: d.y0,
                x1: d.x0 + w + 2.0 * pad,
                y1: d.y0 + need_h,
            }
        } else if d.h() < need_h {
            R {
                y1: d.y0 + need_h,
                ..d
            }
        } else {
            d
        };
        // khung ở toạ độ trang
        let bx = dbox.transform(&g.to_page);
        let mut spec2 = spec.clone();
        spec2.pts = vec![[bx.x0, bx.y0], [bx.x1, bx.y1]];
        let js = serde_json::to_string(&spec2)?;
        {
            let mut p = self.doc.pages().get(page as i32)?;
            let mut ann = p.annotations_mut().create_stamp_annotation()?;
            let e = border / 2.0;
            ann.set_bounds(PdfRect::new_from_values(
                bx.y0 - e,
                bx.x0 - e,
                bx.y1 + e,
                bx.x1 + e,
            ))?;
            let col = |c: [u8; 3]| PdfColor::new(c[0], c[1], c[2], alpha);
            let stroke = (border > 0.05).then(|| col(st.stroke));
            let fill = st.fill.filter(|_| !tw).map(col);
            if stroke.is_some() || fill.is_some() {
                let rect = PdfPagePathObject::new_rect(
                    &self.doc,
                    PdfRect::new_from_values(bx.y0, bx.x0, bx.y1, bx.x1),
                    stroke,
                    stroke.map(|_| PdfPoints::new(st.width)),
                    fill,
                )?;
                ann.objects_mut().add_path_object(rect)?;
            }
            for (k, line) in lines.iter().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let mut t = PdfPageTextObject::new(&self.doc, line, token, PdfPoints::new(size))?;
                t.set_fill_color(col(st.text_color))?;
                // điểm đầu dòng (đường chân chữ) ở toạ độ hiển thị -> toạ độ trang
                let (px, py) = g
                    .to_page
                    .apply(dbox.x0 + pad, dbox.y0 + pad + size * 0.9 + k as f32 * lh);
                // hướng chữ ngang / hướng lên của màn hình, biểu diễn trong toạ độ trang
                let m = g.to_page;
                t.transform(m.a, m.b, -m.c, -m.d, px, py)?;
                ann.objects_mut().add_text_object(t)?;
            }
        }
        // khoá riêng, nội dung, tác giả: đặt bằng API thô trên annotation vừa tạo (cuối danh sách)
        let mut spec_meta = spec2.clone();
        spec_meta.text = spec.text.clone();
        self.with_raw_page(page, |b, pg| unsafe {
            let n = b.FPDFPage_GetAnnotCount(pg);
            let a = b.FPDFPage_GetAnnot(pg, n - 1);
            if !a.is_null() {
                b.FPDFAnnot_SetFlags(a, FPDF_ANNOT_FLAG_PRINT as i32);
                set_meta(b, a, &spec_meta, &js);
                b.FPDFPage_CloseAnnot(a);
            }
            (n - 1).max(0) as usize
        })
    }
}

unsafe fn set_meta(b: &dyn PdfiumLibraryBindings, a: FPDF_ANNOTATION, spec: &AnnotSpec, js: &str) {
    unsafe {
        b.FPDFAnnot_SetStringValue(a, SPEC_KEY, wide(js).as_ptr());
        if !spec.author.is_empty() {
            b.FPDFAnnot_SetStringValue(a, "T", wide(&spec.author).as_ptr());
        }
        if !spec.text.is_empty() {
            b.FPDFAnnot_SetStringValue(a, "Contents", wide(&spec.text).as_ptr());
        }
        b.FPDFAnnot_SetStringValue(a, "M", wide(&pdf_now()).as_ptr());
        b.FPDFAnnot_SetStringValue(a, "CreationDate", wide(&spec.date).as_ptr());
    }
}

unsafe fn get_string(
    b: &dyn PdfiumLibraryBindings,
    a: FPDF_ANNOTATION,
    key: &str,
) -> Option<String> {
    unsafe {
        if b.FPDFAnnot_HasKey(a, key) == 0 {
            return None;
        }
        let n = b.FPDFAnnot_GetStringValue(a, key, std::ptr::null_mut(), 0) as usize;
        if n <= 2 {
            return Some(String::new());
        }
        let mut buf = vec![0u16; n / 2];
        b.FPDFAnnot_GetStringValue(a, key, buf.as_mut_ptr(), n as _);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        Some(String::from_utf16_lossy(&buf))
    }
}

/// Gom ký tự thành từng dòng, mỗi dòng một tứ giác.
fn lines_to_quads(chars: &[&(usize, R, bool)]) -> Vec<[f32; 8]> {
    let mut out = vec![];
    let mut cur: Option<R> = None;
    for (_, r, ws) in chars {
        if *ws && cur.is_none() {
            continue;
        }
        match cur {
            Some(c) => {
                let cy = (c.y0 + c.y1) / 2.0;
                let ry = (r.y0 + r.y1) / 2.0;
                let same_line = (cy - ry).abs() < c.h().max(r.h()) * 0.5 && r.x0 >= c.x0 - c.h();
                if same_line {
                    if !*ws {
                        cur = Some(R {
                            x0: c.x0.min(r.x0),
                            y0: c.y0.min(r.y0),
                            x1: c.x1.max(r.x1),
                            y1: c.y1.max(r.y1),
                        });
                    }
                } else {
                    out.push(c);
                    cur = if *ws { None } else { Some(*r) };
                }
            }
            None => cur = Some(*r),
        }
    }
    if let Some(c) = cur {
        out.push(c);
    }
    out.iter()
        .map(|r| [r.x0, r.y1, r.x1, r.y1, r.x0, r.y0, r.x1, r.y0])
        .collect()
}

/// Điểm có chạm chú thích không.
fn hit_annot(a: &AnnotInfo, x: f32, y: f32, tol: f32) -> bool {
    let rr = R {
        x0: a.rect.x0 - tol,
        y0: a.rect.y0 - tol,
        x1: a.rect.x1 + tol,
        y1: a.rect.y1 + tol,
    };
    if !rr.contains(x, y) {
        return false;
    }
    let Some(s) = &a.spec else { return true };
    let seg = |p: &[f32; 2], q: &[f32; 2]| -> f32 {
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((x - p[0]) * dx + (y - p[1]) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (px, py) = (p[0] + t * dx, p[1] + t * dy);
        ((x - px).powi(2) + (y - py).powi(2)).sqrt()
    };
    let near = tol + s.style.width / 2.0;
    match s.kind {
        AnnotKind::Line | AnnotKind::Arrow | AnnotKind::Polyline => {
            s.pts.windows(2).any(|w| seg(&w[0], &w[1]) <= near)
        }
        AnnotKind::Pencil => s.strokes.iter().any(|st| {
            st.len() == 1 && seg(&st[0], &st[0]) <= near
                || st.windows(2).any(|w| seg(&w[0], &w[1]) <= near)
        }),
        AnnotKind::Polygon if s.style.fill.is_none() => {
            let mut v = s.pts.clone();
            if let Some(p) = v.first().copied() {
                v.push(p);
            }
            v.windows(2).any(|w| seg(&w[0], &w[1]) <= near)
        }
        AnnotKind::Rect | AnnotKind::Ellipse if s.style.fill.is_none() => {
            // khung rỗng: chỉ bắt khi chạm viền
            let b = s.bounds();
            let inner = R {
                x0: b.x0 + near,
                y0: b.y0 + near,
                x1: b.x1 - near,
                y1: b.y1 - near,
            };
            !(inner.w() > 0.0 && inner.h() > 0.0 && inner.contains(x, y))
        }
        _ => true,
    }
}

#[cfg(test)]
mod rotate_tests {
    use super::*;
    use crate::engine::{Editor, init_pdfium};

    /// Kích thước (rộng, cao) trên MÀN HÌNH của các dòng chữ trong chú thích cuối cùng.
    fn text_size_on_screen(ed: &Editor, page: usize) -> (f32, f32) {
        let g = ed.geom(page).expect("geom");
        let p = ed.doc.pages().get(page as i32).expect("page");
        let n = p.annotations().len();
        let ann = p.annotations().get(n - 1).expect("annot");
        let mut r: Option<R> = None;
        for o in ann.objects().iter() {
            if o.as_text_object().is_none() {
                continue;
            }
            let b = o.bounds().expect("bounds");
            let d = R {
                x0: b.left().value,
                y0: b.bottom().value,
                x1: b.right().value,
                y1: b.top().value,
            }
            .transform(&g.to_disp);
            r = Some(match r {
                Some(a) => R {
                    x0: a.x0.min(d.x0),
                    y0: a.y0.min(d.y0),
                    x1: a.x1.max(d.x1),
                    y1: a.y1.max(d.y1),
                },
                None => d,
            });
        }
        let r = r.expect("có chữ");
        (r.w(), r.h())
    }

    /// Chữ phải nằm ngang trên màn hình với mọi góc /Rotate và cả Typewriter lẫn Hộp chữ.
    #[test]
    fn textbox_is_horizontal_on_rotated_pages() {
        let Ok(pdfium) = init_pdfium() else { return }; // máy không có PDFium: bỏ qua
        for clockwise_turns in 0..4 {
            for typewriter in [false, true] {
                let mut ed = Editor::new_empty(pdfium).expect("doc");
                ed.insert_blank(0).expect("page");
                for _ in 0..clockwise_turns {
                    ed.rotate_pages(&[0], true).expect("rotate");
                }
                let mut style = AnnotKind::TextBox.default_style();
                style.typewriter = typewriter;
                let mut spec = AnnotSpec::new(AnnotKind::TextBox, style);
                spec.text = "Hello rotated world".into();
                // hộp vuông trong toạ độ trang: rộng đủ để không ngắt dòng ở mọi góc xoay
                spec.pts = vec![[100.0, 100.0], [400.0, 400.0]];
                ed.add_annot(0, &spec).expect("add");
                let (w, h) = text_size_on_screen(&ed, 0);
                assert!(
                    w > 2.0 * h,
                    "xoay {} x90°, typewriter={typewriter}: chữ không nằm ngang (rộng {w}, cao {h})",
                    clockwise_turns
                );
            }
        }
    }
}
