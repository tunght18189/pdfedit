//! Chú thích kiểu PDF-XChange trên giao diện: công cụ vẽ (ghi chú, hộp chữ, tô sáng, bút chì, hình khối),
//! chọn / kéo / đổi kích thước / xoá chú thích, thanh thuộc tính (màu, độ dày, độ mờ…), ô nhập nội dung
//! và danh sách ghi chú.

use super::i18n::tr;
use super::tab::{Drag, Tab, d2s, s2d, view_geom};
use super::{App, Tool};
use eframe::egui::{self, Color32, Key, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use pdfedit::engine::{
    AnnotInfo, AnnotKind, AnnotSpec, AnnotStyle, Editor, NOTE_SIZE, pretty_date,
};
use pdfedit::geom::{Affine, R};
use std::collections::BTreeMap;

const BLUE: Color32 = Color32::from_rgb(40, 120, 230);
const HANDLES: [(f32, f32); 8] = [
    (0.0, 0.0),
    (0.5, 0.0),
    (1.0, 0.0),
    (1.0, 0.5),
    (1.0, 1.0),
    (0.5, 1.0),
    (0.0, 1.0),
    (0.0, 0.5),
];

/// Bảng màu nhanh (giống PDF-XChange).
pub const PALETTE: [[u8; 3]; 16] = [
    [0, 0, 0],
    [128, 128, 128],
    [255, 255, 255],
    [220, 0, 0],
    [255, 120, 0],
    [255, 235, 0],
    [120, 200, 0],
    [0, 160, 60],
    [0, 190, 190],
    [0, 120, 255],
    [0, 0, 220],
    [120, 0, 160],
    [230, 0, 160],
    [255, 170, 190],
    [160, 210, 255],
    [255, 250, 200],
];

pub fn kind_label(k: AnnotKind) -> &'static str {
    match k {
        AnnotKind::Note => tr("🗨 Ghi chú (N)", "🗨 Sticky Note (N)"),
        AnnotKind::TextBox => tr("🗛 Hộp chữ (X)", "🗛 Text Box (X)"),
        AnnotKind::Highlight => tr("🖍 Tô sáng (H)", "🖍 Highlight (H)"),
        AnnotKind::Underline => tr("U̲ Gạch chân (U)", "U̲ Underline (U)"),
        AnnotKind::StrikeOut => tr("S̶ Gạch ngang (K)", "S̶ Strikeout (K)"),
        AnnotKind::Pencil => tr("✏ Bút chì (P)", "✏ Pencil (P)"),
        AnnotKind::Rect => tr("⬜ Chữ nhật (R)", "⬜ Rectangle (R)"),
        AnnotKind::Ellipse => tr("⭕ Elip (E)", "⭕ Oval (E)"),
        AnnotKind::Line => tr("╱ Đường thẳng (L)", "╱ Line (L)"),
        AnnotKind::Arrow => tr("➚ Mũi tên (A)", "➚ Arrow (A)"),
        AnnotKind::Polyline => tr("〰 Đường gấp khúc (Y)", "〰 Polyline (Y)"),
        AnnotKind::Polygon => tr("⬟ Đa giác (O)", "⬟ Polygon (O)"),
    }
}

/// Tên ngắn (danh sách ghi chú).
pub fn kind_name(k: AnnotKind) -> &'static str {
    match k {
        AnnotKind::Note => tr("Ghi chú", "Sticky note"),
        AnnotKind::TextBox => tr("Hộp chữ", "Text box"),
        AnnotKind::Highlight => tr("Tô sáng", "Highlight"),
        AnnotKind::Underline => tr("Gạch chân", "Underline"),
        AnnotKind::StrikeOut => tr("Gạch ngang", "Strikeout"),
        AnnotKind::Pencil => tr("Bút chì", "Pencil"),
        AnnotKind::Rect => tr("Hình chữ nhật", "Rectangle"),
        AnnotKind::Ellipse => tr("Elip", "Oval"),
        AnnotKind::Line => tr("Đường thẳng", "Line"),
        AnnotKind::Arrow => tr("Mũi tên", "Arrow"),
        AnnotKind::Polyline => tr("Đường gấp khúc", "Polyline"),
        AnnotKind::Polygon => tr("Đa giác", "Polygon"),
    }
}

/// Phím tắt gốc của từng công cụ chú thích; nguồn chính nay là Registry (commands.rs), giữ lại để test đối chiếu.
#[cfg_attr(not(test), allow(dead_code))]
pub fn kind_key(k: AnnotKind) -> Key {
    match k {
        AnnotKind::Note => Key::N,
        AnnotKind::TextBox => Key::X,
        AnnotKind::Highlight => Key::H,
        AnnotKind::Underline => Key::U,
        AnnotKind::StrikeOut => Key::K,
        AnnotKind::Pencil => Key::P,
        AnnotKind::Rect => Key::R,
        AnnotKind::Ellipse => Key::E,
        AnnotKind::Line => Key::L,
        AnnotKind::Arrow => Key::A,
        AnnotKind::Polyline => Key::Y,
        AnnotKind::Polygon => Key::O,
    }
}

fn c32(c: [u8; 3], a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Chú thích đang chọn.
pub struct ASel {
    pub page: usize,
    pub index: usize,
    pub info: AnnotInfo,
}

/// Ô nhập nội dung (ghi chú / hộp chữ).
pub struct AnnotEdit {
    pub tab_id: u64,
    pub page: usize,
    pub target: Target,
    pub buf: String,
    serial: u64,
    focus: bool,
    /// kiểu Typewriter (hộp chữ không viền, không nền): Esc = ghi lại thay vì huỷ
    typewriter: bool,
    /// ô gõ giãn theo chữ (đo bằng egui, chỉ để hiển thị; khung thật do engine đo bằng font PDF)
    auto_size: bool,
}

pub enum Target {
    /// hộp chữ mới, chưa tạo
    NewBox(AnnotSpec),
    /// sửa nội dung chú thích có sẵn
    /// `style`: kiểu của hộp chữ PdfEdit (cỡ / màu chữ khi sửa), `None` với chú thích khác
    Existing {
        index: usize,
        rect: R,
        textbox: bool,
        style: Option<AnnotStyle>,
    },
}

/// Đường gấp khúc / đa giác đang vẽ (bấm từng đỉnh).
pub struct Poly {
    pub tab_id: u64,
    pub page: usize,
    pub kind: AnnotKind,
    /// toạ độ hiển thị
    pub pts: Vec<Pos2>,
}

fn next_serial() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

pub fn style_for(styles: &BTreeMap<AnnotKind, AnnotStyle>, k: AnnotKind) -> AnnotStyle {
    styles.get(&k).cloned().unwrap_or_else(|| k.default_style())
}

/// Các phần của App mà công cụ chú thích cần (để mượn cùng lúc với tab / tài liệu).
pub struct ACtx<'a> {
    pub edit: &'a mut Option<AnnotEdit>,
    pub poly: &'a mut Option<Poly>,
    pub styles: &'a BTreeMap<AnnotKind, AnnotStyle>,
    pub author: &'a str,
    pub status: &'a mut String,
}

impl ACtx<'_> {
    fn spec(&self, k: AnnotKind) -> AnnotSpec {
        let mut s = AnnotSpec::new(k, style_for(self.styles, k));
        s.author = self.author.to_string();
        s
    }
}

/// Việc cần làm trước khi xử lý một cú bấm (không kéo) lên trang.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickPlan {
    /// ghi nội dung ô gõ chú thích đang mở (bấm ra ngoài ô)
    pub commit_edit: bool,
    /// bỏ chọn đối tượng / chú thích cũ (hết viền xanh nét đứt)
    pub clear_selection: bool,
    /// cú bấm chỉ dùng để đóng ô gõ: không cho `draw_click` tạo hộp / ghi chú mới ngay sau đó
    pub consume_click: bool,
}

/// Quy tắc bấm: bấm ra ngoài ô gõ thì ghi lại; công cụ Pan và công cụ chú thích bỏ chọn cũ trước khi
/// tạo hộp mới. Công cụ Chọn tự hit-test (điểm kéo → chú thích `annot_at` → đối tượng `hit_test`,
/// trên xuống), còn Sửa chữ tự ghi / mở ô riêng nên không bỏ chọn ở đây.
pub fn plan_click(tool: Tool, clicked: bool, editing_here: bool) -> ClickPlan {
    let commit_edit = clicked && editing_here;
    ClickPlan {
        commit_edit,
        clear_selection: clicked && !matches!(tool, Tool::Select | Tool::EditText),
        consume_click: commit_edit && matches!(tool, Tool::Annot(_)),
    }
}

// ---------------------------------------------------------------------------- Typewriter
// Typewriter = hộp chữ (TextBox) có cờ `AnnotStyle::typewriter`: không cần loại chú thích mới. Engine
// (`create_textbox`) bỏ viền / nền, không tự ngắt dòng và đo khung vừa khít chữ bằng font PDF ở mọi
// lần ghi (tạo mới, sửa chữ, di chuyển), nên khung co giãn cả tăng lẫn giảm.

/// lề trong của hộp chữ (pt) khi không viền; trùng `pad` của `create_textbox` ở engine
const TW_PAD: f32 = 3.0;
/// chiều rộng tạm của hộp Typewriter mới (pt); engine đo lại khi ghi
const TW_MIN_W: f32 = 40.0;

/// Hộp chữ kiểu Typewriter?
pub fn is_typewriter(style: &AnnotStyle) -> bool {
    style.typewriter
}

/// Kiểu Typewriter dựa trên kiểu hộp chữ hiện có (giữ font, cỡ chữ, đậm / nghiêng; chữ đen).
pub fn typewriter_style(base: &AnnotStyle) -> AnnotStyle {
    AnnotStyle {
        width: 0.0,
        fill: None,
        text_color: [0, 0, 0],
        typewriter: true,
        ..base.clone()
    }
}

/// Hộp ban đầu khi bấm tại `p` (toạ độ HIỂN THỊ, y hướng xuống): TÂM dòng chữ đầu tiên nằm ngay tại
/// điểm bấm (con trỏ gõ trùng tâm dấu +, không nhảy lên trên). Tính ở toạ độ hiển thị để đúng cả trên
/// trang có /Rotate; trả về [trên-trái, dưới-phải].
pub fn typewriter_box(p: [f32; 2], font_size: f32) -> [[f32; 2]; 2] {
    let size = font_size.max(2.0);
    let top = p[1] - TW_PAD - 0.6 * size;
    let h = size * 1.2 + 2.0 * TW_PAD;
    let x0 = p[0] - TW_PAD;
    [[x0, top], [x0 + TW_MIN_W, top + h]]
}

/// Chiều rộng ô gõ (px màn hình) cho chữ đo được `measured_px`: chỉ chừa chỗ cho con trỏ (khung thật do
/// engine đo khi ghi). Không vượt `avail_px` (mép trang), tối thiểu 30 px.
fn typewriter_area_px(measured_px: f32, font_px: f32, avail_px: f32) -> f32 {
    (measured_px + font_px * 0.5 + 4.0).clamp(30.0, avail_px.max(30.0))
}

/// Chiều rộng lớn nhất của các dòng (px màn hình), đo bằng egui.
fn text_width_px(ctx: &egui::Context, text: &str, font: &egui::FontId) -> f32 {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("typewriter_measure"),
    ));
    text.split('\n')
        .map(|l| {
            painter
                .layout_no_wrap(l.to_string(), font.clone(), Color32::BLACK)
                .size()
                .x
        })
        .fold(0.0, f32::max)
}

/// Bấm một cái là sửa chữ ngay: chú thích có chữ (hộp chữ, ghi chú; chú thích nhập từ app khác thì theo
/// loại PDF). Tô sáng / gạch chân / hình khối chỉ chọn (kéo, Delete xoá được); bấm đúp để sửa ghi chú.
pub fn opens_edit_on_click(info: &AnnotInfo) -> bool {
    match &info.spec {
        Some(s) => s.kind.has_text(),
        None => matches!(info.subtype.as_str(), "FreeText" | "Text"),
    }
}

fn select(tab: &mut Tab, page: usize, info: AnnotInfo) {
    tab.sel = None;
    tab.asel = Some(ASel {
        page,
        index: info.index,
        info,
    });
}

pub fn reselect(tab: &mut Tab, ed: &Editor, page: usize, index: usize) {
    tab.asel = ed
        .annots(page)
        .ok()
        .and_then(|v| v.into_iter().find(|a| a.index == index))
        .map(|info| ASel { page, index, info });
}

fn page_at(screen_rects: &[Option<Rect>], p: Pos2) -> Option<usize> {
    screen_rects
        .iter()
        .position(|r| r.map(|r| r.contains(p)).unwrap_or(false))
}

/// Khung chú thích đang chọn: (khung trang trên màn hình, khung hiển thị).
fn sel_disp(tab: &Tab, ed: &Editor, screen_rects: &[Option<Rect>], rot: u8) -> Option<(Rect, R)> {
    let s = tab.asel.as_ref()?;
    let pr = screen_rects.get(s.page).copied().flatten()?;
    let g = view_geom(ed, s.page, rot).ok()?;
    Some((pr, s.info.rect.transform(&g.to_disp)))
}

fn rect_s(pr: Rect, zoom: f32, b: &R) -> Rect {
    Rect::from_two_pos(
        d2s(pr, zoom, Pos2::new(b.x0, b.y0)),
        d2s(pr, zoom, Pos2::new(b.x1, b.y1)),
    )
}

fn can_resize(s: &ASel) -> bool {
    !matches!(s.info.spec.as_ref().map(|x| x.kind), Some(AnnotKind::Note))
        && s.info.subtype != "Text"
}

/// Điểm kéo đổi kích thước dưới con trỏ (vị trí trong khung đơn vị).
fn handle_at(
    tab: &Tab,
    ed: &Editor,
    screen_rects: &[Option<Rect>],
    zoom: f32,
    rot: u8,
    p: Pos2,
) -> Option<(f32, f32)> {
    let s = tab.asel.as_ref()?;
    if !can_resize(s) {
        return None;
    }
    let (pr, b) = sel_disp(tab, ed, screen_rects, rot)?;
    let r = rect_s(pr, zoom, &b);
    HANDLES.iter().copied().find(|&(u, v)| {
        Pos2::new(r.left() + u * r.width(), r.top() + v * r.height()).distance(p) < 7.0
    })
}

/// Con trỏ chuột khi rê trên chú thích (công cụ Chọn). None = không có chú thích.
pub fn hover_cursor(
    tab: &Tab,
    ed: &Editor,
    screen_rects: &[Option<Rect>],
    zoom: f32,
    rot: u8,
    p: Pos2,
) -> Option<egui::CursorIcon> {
    if let Some((u, v)) = handle_at(tab, ed, screen_rects, zoom, rot, p) {
        return Some(if (u - 0.5).abs() < 0.1 {
            egui::CursorIcon::ResizeVertical
        } else if (v - 0.5).abs() < 0.1 {
            egui::CursorIcon::ResizeHorizontal
        } else if (u - v).abs() < 0.1 {
            egui::CursorIcon::ResizeNwSe
        } else {
            egui::CursorIcon::ResizeNeSw
        });
    }
    if let Some((pr, b)) = sel_disp(tab, ed, screen_rects, rot)
        && rect_s(pr, zoom, &b).expand(2.0).contains(p)
    {
        return Some(egui::CursorIcon::Move);
    }
    let pg = page_at(screen_rects, p)?;
    let g = view_geom(ed, pg, rot).ok()?;
    let d = s2d(screen_rects[pg]?, zoom, p);
    let (x, y) = g.to_page.apply(d.x, d.y);
    ed.annot_at(pg, x, y, 4.0 / zoom)
        .map(|_| egui::CursorIcon::PointingHand)
}

/// Bắt đầu kéo với công cụ Chọn. Some = đã xử lý (chạm chú thích).
pub fn select_drag_start(
    tab: &mut Tab,
    ed: &Editor,
    screen_rects: &[Option<Rect>],
    zoom: f32,
    rot: u8,
    s: Pos2,
) -> Option<Drag> {
    if let Some((hu, hv)) = handle_at(tab, ed, screen_rects, zoom, rot, s) {
        let (pr, _) = sel_disp(tab, ed, screen_rects, rot)?;
        return Some(Drag::AResize {
            hu,
            hv,
            cur: s2d(pr, zoom, s),
        });
    }
    if let Some((pr, b)) = sel_disp(tab, ed, screen_rects, rot)
        && rect_s(pr, zoom, &b).expand(2.0).contains(s)
    {
        let d = s2d(pr, zoom, s);
        return Some(Drag::AMove { start: d, cur: d });
    }
    let pg = page_at(screen_rects, s)?;
    let g = view_geom(ed, pg, rot).ok()?;
    let d = s2d(screen_rects[pg]?, zoom, s);
    let (x, y) = g.to_page.apply(d.x, d.y);
    match ed.annot_at(pg, x, y, 4.0 / zoom) {
        Some(info) => {
            select(tab, pg, info);
            Some(Drag::AMove { start: d, cur: d })
        }
        None => {
            tab.asel = None;
            None
        }
    }
}

/// Bấm với công cụ Chọn. true = đã chọn chú thích. Bấm đúp: mở ô sửa nội dung.
#[allow(clippy::too_many_arguments)] // tham số rời để tránh mượn trùng Tab/Editor/ACtx; gom vào struct sẽ lan rộng
pub fn select_click(
    tab: &mut Tab,
    ed: &Editor,
    a: &mut ACtx,
    screen_rects: &[Option<Rect>],
    zoom: f32,
    rot: u8,
    s: Pos2,
    double: bool,
) -> bool {
    if handle_at(tab, ed, screen_rects, zoom, rot, s).is_some() {
        return true;
    }
    let Some(pg) = page_at(screen_rects, s) else {
        tab.asel = None;
        return false;
    };
    let Some(pr) = screen_rects.get(pg).copied().flatten() else {
        return false;
    };
    let Ok(g) = view_geom(ed, pg, rot) else {
        return false;
    };
    let d = s2d(pr, zoom, s);
    let (x, y) = g.to_page.apply(d.x, d.y);
    match ed.annot_at(pg, x, y, 4.0 / zoom) {
        Some(info) => {
            if double || opens_edit_on_click(&info) {
                open_existing(tab.id, a, pg, &info);
            }
            select(tab, pg, info);
            true
        }
        None => {
            tab.asel = None;
            false
        }
    }
}

/// Chọn chú thích bằng chuột phải. true = có chú thích.
pub fn select_at(tab: &mut Tab, ed: &Editor, pg: usize, d: Pos2, zoom: f32, rot: u8) -> bool {
    let Ok(g) = view_geom(ed, pg, rot) else {
        return false;
    };
    let (x, y) = g.to_page.apply(d.x, d.y);
    match ed.annot_at(pg, x, y, 4.0 / zoom) {
        Some(info) => {
            select(tab, pg, info);
            true
        }
        None => {
            tab.asel = None;
            false
        }
    }
}

pub fn open_existing(tab_id: u64, a: &mut ACtx, page: usize, info: &AnnotInfo) {
    let textbox = info
        .spec
        .as_ref()
        .map(|s| s.kind == AnnotKind::TextBox)
        .unwrap_or(false);
    let buf = info
        .spec
        .as_ref()
        .filter(|s| !s.text.is_empty())
        .map(|s| s.text.clone())
        .unwrap_or_else(|| info.contents.clone());
    let style = info
        .spec
        .as_ref()
        .filter(|s| s.kind == AnnotKind::TextBox)
        .map(|s| s.style.clone());
    let typewriter = style.as_ref().is_some_and(is_typewriter);
    *a.edit = Some(AnnotEdit {
        tab_id,
        page,
        target: Target::Existing {
            index: info.index,
            rect: info.rect,
            textbox,
            style,
        },
        buf,
        serial: next_serial(),
        focus: true,
        typewriter,
        auto_size: typewriter,
    });
}

/// Bắt đầu kéo với công cụ chú thích.
pub fn draw_drag_start(kind: AnnotKind, screen_rects: &[Option<Rect>], zoom: f32, s: Pos2) -> Drag {
    if kind.is_vertex() || kind == AnnotKind::Note {
        return Drag::None;
    }
    page_at(screen_rects, s)
        .and_then(|pg| {
            screen_rects.get(pg).copied().flatten().map(|r| Drag::Draw {
                page: pg,
                pts: vec![s2d(r, zoom, s)],
            })
        })
        .unwrap_or(Drag::None)
}

/// Ràng buộc khi giữ Shift: đường thẳng theo bội số 45°, hình chữ nhật / elip thành hình vuông / tròn.
fn constrain(kind: AnnotKind, a: Pos2, b: Pos2) -> Pos2 {
    let v = b - a;
    match kind {
        AnnotKind::Line | AnnotKind::Arrow | AnnotKind::Polyline | AnnotKind::Polygon => {
            let ang = (v.y.atan2(v.x) / std::f32::consts::FRAC_PI_4).round()
                * std::f32::consts::FRAC_PI_4;
            let l = v.length();
            a + Vec2::new(ang.cos(), ang.sin()) * l
        }
        AnnotKind::Rect | AnnotKind::Ellipse => {
            let m = v.x.abs().max(v.y.abs());
            a + Vec2::new(m * v.x.signum(), m * v.y.signum())
        }
        _ => b,
    }
}

pub fn dragged(
    tab: &mut Tab,
    screen_rects: &[Option<Rect>],
    zoom: f32,
    cur_s: Option<Pos2>,
    kind: Option<AnnotKind>,
    shift: bool,
) {
    let Some(p) = cur_s else { return };
    let sel_page = tab.asel.as_ref().map(|s| s.page);
    match &mut tab.drag {
        Drag::Draw { page, pts } => {
            let Some(r) = screen_rects.get(*page).copied().flatten() else {
                return;
            };
            let d = s2d(r, zoom, p);
            let d = Pos2::new(
                d.x.clamp(0.0, r.width() / zoom),
                d.y.clamp(0.0, r.height() / zoom),
            );
            if kind == Some(AnnotKind::Pencil) {
                if pts
                    .last()
                    .map(|l| l.distance(d) * zoom > 1.5)
                    .unwrap_or(true)
                {
                    pts.push(d);
                }
            } else {
                let d = if shift {
                    constrain(kind.unwrap_or(AnnotKind::Rect), pts[0], d)
                } else {
                    d
                };
                pts.truncate(1);
                pts.push(d);
            }
        }
        Drag::AMove { cur, .. } | Drag::AResize { cur, .. } => {
            if let Some(r) = sel_page.and_then(|pg| screen_rects.get(pg).copied().flatten()) {
                *cur = s2d(r, zoom, p);
            }
        }
        _ => {}
    }
}

/// Phép biến đổi (toạ độ hiển thị) của thao tác kéo chú thích đang chọn.
fn drag_affine(drag: &Drag, b: &R, shift: bool) -> Option<Affine> {
    match drag {
        Drag::AMove { start, cur } => Some(Affine::translate(cur.x - start.x, cur.y - start.y)),
        Drag::AResize { hu, hv, cur } => {
            let (mut x0, mut y0, mut x1, mut y1) = (b.x0, b.y0, b.x1, b.y1);
            if *hu < 0.25 {
                x0 = cur.x.min(x1 - 2.0);
            } else if *hu > 0.75 {
                x1 = cur.x.max(x0 + 2.0);
            }
            if *hv < 0.25 {
                y0 = cur.y.min(y1 - 2.0);
            } else if *hv > 0.75 {
                y1 = cur.y.max(y0 + 2.0);
            }
            let (mut sx, mut sy) = ((x1 - x0) / b.w().max(0.01), (y1 - y0) / b.h().max(0.01));
            if shift && *hu != 0.5 && *hv != 0.5 {
                let s = sx.max(sy);
                sx = s;
                sy = s;
            }
            // điểm cố định: cạnh đối diện điểm kéo
            let fx = if *hu < 0.25 { b.x1 } else { b.x0 };
            let fy = if *hv < 0.25 { b.y1 } else { b.y0 };
            Some(Affine::scale_about(sx, sy, fx, fy))
        }
        _ => None,
    }
}

/// Kết thúc kéo: tạo chú thích mới hoặc ghi lại di chuyển / đổi kích thước.
#[allow(clippy::too_many_arguments)] // tham số rời để tránh mượn trùng Tab/Editor/ACtx; gom vào struct sẽ lan rộng
pub fn finish_drag(
    drag: Drag,
    tab: &mut Tab,
    ed: &mut Editor,
    a: &mut ACtx,
    zoom: f32,
    rot: u8,
    kind: Option<AnnotKind>,
    shift: bool,
) {
    match drag {
        Drag::Draw { page, pts } => {
            let Some(kind) = kind else { return };
            let Ok(g) = view_geom(ed, page, rot) else {
                return;
            };
            let pp: Vec<[f32; 2]> = pts
                .iter()
                .map(|p| {
                    let (x, y) = g.to_page.apply(p.x, p.y);
                    [x, y]
                })
                .collect();
            let tiny = match (pts.first(), pts.last()) {
                (Some(f), Some(l)) if pts.len() >= 2 => f.distance(*l) * zoom < 4.0,
                _ => true,
            };
            let mut spec = a.spec(kind);
            match kind {
                AnnotKind::Pencil => {
                    if pts.len() < 2 {
                        return;
                    }
                    spec.strokes = vec![pp];
                }
                AnnotKind::TextBox => {
                    let typewriter = is_typewriter(&spec.style);
                    // Typewriter: một cú bấm đặt con trỏ; khung luôn vừa khít chữ (engine đo khi ghi)
                    let auto_size = typewriter;
                    let (p0, p1) = if let (true, Some(c)) = (tiny, pts.first()) {
                        // bố cục ở toạ độ hiển thị rồi đổi sang toạ độ trang (đúng cả khi trang bị xoay)
                        let fs = spec.style.font_size;
                        let b = if typewriter {
                            typewriter_box([c.x, c.y], fs)
                        } else {
                            [[c.x, c.y], [c.x + 200.0, c.y + fs * 2.0]]
                        };
                        let r = R::from_points(&[(b[0][0], b[0][1]), (b[1][0], b[1][1])])
                            .transform(&g.to_page);
                        ([r.x0, r.y0], [r.x1, r.y1])
                    } else {
                        (pp[0], pp[pp.len() - 1])
                    };
                    spec.pts = vec![
                        [p0[0].min(p1[0]), p0[1].min(p1[1])],
                        [p0[0].max(p1[0]), p0[1].max(p1[1])],
                    ];
                    *a.edit = Some(AnnotEdit {
                        tab_id: tab.id,
                        page,
                        target: Target::NewBox(spec),
                        buf: String::new(),
                        serial: next_serial(),
                        focus: true,
                        typewriter,
                        auto_size,
                    });
                    *a.status = if typewriter {
                        tr(
                            "Máy chữ: gõ ngay, bấm ra ngoài hoặc Esc để xong.",
                            "Typewriter: just type; click outside or press Esc to finish.",
                        )
                        .into()
                    } else {
                        tr(
                            "Gõ nội dung hộp chữ, Ctrl+Enter để xong, Esc để huỷ.",
                            "Type the text, Ctrl+Enter to finish, Esc to cancel.",
                        )
                        .into()
                    };
                    return;
                }
                AnnotKind::Highlight | AnnotKind::Underline | AnnotKind::StrikeOut => {
                    let (s0, s1) = (pp[0], pp[pp.len() - 1]);
                    let q = ed.text_quads(page, (s0[0], s0[1]), (s1[0], s1[1]));
                    spec.quads = if !q.is_empty() {
                        q
                    } else if !tiny {
                        // không có chữ (trang scan): tô theo vùng kéo
                        let r = R::from_points(&[(s0[0], s0[1]), (s1[0], s1[1])]);
                        vec![[r.x0, r.y1, r.x1, r.y1, r.x0, r.y0, r.x1, r.y0]]
                    } else {
                        return;
                    };
                }
                _ => {
                    if tiny {
                        return;
                    }
                    spec.pts = vec![pp[0], pp[pp.len() - 1]];
                }
            }
            match ed.add_annot(page, &spec) {
                Ok(i) => {
                    reselect(tab, ed, page, i);
                    *a.status = format!(
                        "{} {}",
                        tr("Đã thêm", "Added"),
                        kind_name(kind).to_lowercase()
                    );
                }
                Err(e) => *a.status = format!("{}: {e}", tr("Lỗi", "Error")),
            }
        }
        d @ (Drag::AMove { .. } | Drag::AResize { .. }) => {
            let Some(s) = tab.asel.as_ref() else { return };
            let (page, index) = (s.page, s.index);
            let Ok(g) = view_geom(ed, page, rot) else {
                return;
            };
            let b = s.info.rect.transform(&g.to_disp);
            let Some(m) = drag_affine(&d, &b, shift) else {
                return;
            };
            if (m.a - 1.0).abs() + (m.d - 1.0).abs() + m.e.abs() + m.f.abs() < 1e-3 {
                return;
            }
            let mp = g.to_disp.then(&m).then(&g.to_page);
            match ed.transform_annot(page, index, &mp) {
                Ok(i) => reselect(tab, ed, page, i),
                Err(e) => *a.status = format!("{}: {e}", tr("Lỗi", "Error")),
            }
        }
        _ => {}
    }
}

/// Bấm với công cụ chú thích (không kéo).
#[allow(clippy::too_many_arguments)] // tham số rời để tránh mượn trùng Tab/Editor/ACtx; gom vào struct sẽ lan rộng
pub fn draw_click(
    kind: AnnotKind,
    tab: &mut Tab,
    ed: &mut Editor,
    a: &mut ACtx,
    screen_rects: &[Option<Rect>],
    zoom: f32,
    rot: u8,
    s: Pos2,
    double: bool,
    shift: bool,
) {
    let Some(pg) = page_at(screen_rects, s) else {
        return;
    };
    let Some(pr) = screen_rects.get(pg).copied().flatten() else {
        return;
    };
    let d = s2d(pr, zoom, s);
    let Ok(g) = view_geom(ed, pg, rot) else {
        return;
    };
    match kind {
        AnnotKind::Note => {
            let (x, y) = g.to_page.apply(d.x, d.y);
            let mut spec = a.spec(kind);
            spec.pts = vec![[x - NOTE_SIZE / 2.0, y + NOTE_SIZE / 2.0]];
            match ed.add_annot(pg, &spec) {
                Ok(i) => {
                    reselect(tab, ed, pg, i);
                    if let Some(s) = tab.asel.as_ref() {
                        let info = s.info.clone();
                        open_existing(tab.id, a, pg, &info);
                    }
                    *a.status = tr(
                        "Gõ nội dung ghi chú, Ctrl+Enter để xong.",
                        "Type the note, Ctrl+Enter to finish.",
                    )
                    .into();
                }
                Err(e) => *a.status = format!("{}: {e}", tr("Lỗi", "Error")),
            }
        }
        AnnotKind::TextBox => {
            finish_drag(
                Drag::Draw {
                    page: pg,
                    pts: vec![d],
                },
                tab,
                ed,
                a,
                zoom,
                rot,
                Some(kind),
                shift,
            );
        }
        AnnotKind::Polyline | AnnotKind::Polygon => {
            let same = a
                .poly
                .as_ref()
                .map(|p| p.tab_id == tab.id && p.page == pg && p.kind == kind)
                .unwrap_or(false);
            if !same {
                *a.poly = Some(Poly {
                    tab_id: tab.id,
                    page: pg,
                    kind,
                    pts: vec![],
                });
                *a.status = tr(
                    "Bấm để thêm đỉnh; bấm đúp hoặc Enter để xong, Esc để huỷ.",
                    "Click to add vertices; double-click or Enter to finish, Esc to cancel.",
                )
                .into();
            }
            let Some(p) = a.poly.as_mut() else { return };
            let d = if shift {
                p.pts.last().map(|l| constrain(kind, *l, d)).unwrap_or(d)
            } else {
                d
            };
            if !double {
                p.pts.push(d);
            } else {
                finish_poly(tab, ed, a, rot);
            }
        }
        _ => {}
    }
}

/// Kết thúc đường gấp khúc / đa giác đang vẽ.
pub fn finish_poly(tab: &mut Tab, ed: &mut Editor, a: &mut ACtx, rot: u8) {
    let Some(p) = a.poly.take() else { return };
    if p.tab_id != tab.id {
        return;
    }
    let mut pts = p.pts;
    pts.dedup_by(|x, y| x.distance(*y) < 0.5);
    let need = if p.kind == AnnotKind::Polygon { 3 } else { 2 };
    if pts.len() < need {
        *a.status = tr("Cần thêm đỉnh.", "Need more vertices.").into();
        return;
    }
    let Ok(g) = view_geom(ed, p.page, rot) else {
        return;
    };
    let mut spec = a.spec(p.kind);
    spec.pts = pts
        .iter()
        .map(|q| {
            let (x, y) = g.to_page.apply(q.x, q.y);
            [x, y]
        })
        .collect();
    match ed.add_annot(p.page, &spec) {
        Ok(i) => reselect(tab, ed, p.page, i),
        Err(e) => *a.status = format!("{}: {e}", tr("Lỗi", "Error")),
    }
}

/// Vẽ hình của chú thích (xem trước) lên màn hình. `f`: toạ độ trang -> màn hình.
fn paint_spec(painter: &egui::Painter, spec: &AnnotSpec, f: &dyn Fn(f32, f32) -> Pos2, zoom: f32) {
    let st = &spec.style;
    let col = c32(st.stroke, st.opacity);
    let stroke = Stroke::new((st.width * zoom).max(1.0), col);
    let fill = st
        .fill
        .filter(|_| spec.kind.can_fill())
        .map(|c| c32(c, st.opacity))
        .unwrap_or(Color32::TRANSPARENT);
    let pts = |v: &[[f32; 2]]| -> Vec<Pos2> { v.iter().map(|p| f(p[0], p[1])).collect() };
    match spec.kind {
        AnnotKind::Rect | AnnotKind::TextBox => {
            let b = spec.bounds();
            let q: Vec<Pos2> = b.corners().iter().map(|&(x, y)| f(x, y)).collect();
            painter.add(Shape::convex_polygon(
                q,
                fill,
                if spec.kind == AnnotKind::TextBox && st.width < 0.05 {
                    Stroke::NONE
                } else {
                    stroke
                },
            ));
        }
        AnnotKind::Ellipse => {
            let b = spec.bounds();
            let (cx, cy, rx, ry) = (
                (b.x0 + b.x1) / 2.0,
                (b.y0 + b.y1) / 2.0,
                b.w() / 2.0,
                b.h() / 2.0,
            );
            let q: Vec<Pos2> = (0..64)
                .map(|i| {
                    let t = i as f32 / 64.0 * std::f32::consts::TAU;
                    f(cx + rx * t.cos(), cy + ry * t.sin())
                })
                .collect();
            painter.add(Shape::convex_polygon(q, fill, stroke));
        }
        AnnotKind::Line | AnnotKind::Arrow if spec.pts.len() >= 2 => {
            let (p0, p1) = (
                f(spec.pts[0][0], spec.pts[0][1]),
                f(spec.pts[1][0], spec.pts[1][1]),
            );
            painter.line_segment([p0, p1], stroke);
            if spec.kind == AnnotKind::Arrow {
                let v = (p1 - p0).normalized();
                if v.is_finite() {
                    let hl = (st.width * 4.0).max(8.0) * zoom;
                    let n = Vec2::new(-v.y, v.x) * hl * 0.45;
                    let base = p1 - v * hl;
                    painter.add(Shape::convex_polygon(
                        vec![p1, base + n, base - n],
                        col,
                        Stroke::NONE,
                    ));
                }
            }
        }
        AnnotKind::Polyline => {
            painter.add(Shape::line(pts(&spec.pts), stroke));
        }
        AnnotKind::Polygon => {
            let p = pts(&spec.pts);
            if fill != Color32::TRANSPARENT && p.len() >= 3 {
                // đa giác có thể lõm: vẽ quạt tam giác từ đỉnh đầu (đủ cho xem trước)
                for w in p[1..].windows(2) {
                    painter.add(Shape::convex_polygon(
                        vec![p[0], w[0], w[1]],
                        fill,
                        Stroke::NONE,
                    ));
                }
            }
            painter.add(Shape::closed_line(p, stroke));
        }
        AnnotKind::Pencil => {
            for s in &spec.strokes {
                painter.add(Shape::line(pts(s), stroke));
            }
        }
        AnnotKind::Highlight | AnnotKind::Underline | AnnotKind::StrikeOut => {
            for q in &spec.quads {
                let (tl, tr_, bl, br) =
                    (f(q[0], q[1]), f(q[2], q[3]), f(q[4], q[5]), f(q[6], q[7]));
                match spec.kind {
                    AnnotKind::Highlight => {
                        painter.add(Shape::convex_polygon(
                            vec![tl, tr_, br, bl],
                            c32(st.stroke, 0.45 * st.opacity.max(0.3)),
                            Stroke::NONE,
                        ));
                    }
                    AnnotKind::Underline => {
                        let s = Stroke::new(((tl.distance(bl)) * 0.07).max(1.0), col);
                        painter.line_segment([bl + (tl - bl) * 0.05, br + (tr_ - br) * 0.05], s);
                    }
                    _ => {
                        let s = Stroke::new(((tl.distance(bl)) * 0.07).max(1.0), col);
                        painter.line_segment([bl + (tl - bl) * 0.45, br + (tr_ - br) * 0.45], s);
                    }
                }
            }
        }
        AnnotKind::Note => {
            let b = spec.bounds();
            let q: Vec<Pos2> = b.corners().iter().map(|&(x, y)| f(x, y)).collect();
            painter.add(Shape::convex_polygon(
                q,
                c32(st.stroke, 0.8),
                Stroke::new(1.0, Color32::BLACK),
            ));
        }
        _ => {}
    }
}

/// Vẽ lớp phủ của chú thích: hình đang vẽ, khung chọn, đường gấp khúc dở dang, chú giải khi rê lên ghi chú.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    ctx: &egui::Context,
    painter: &egui::Painter,
    tab: &Tab,
    ed: &Editor,
    a: &ACtx,
    screen_rects: &[Option<Rect>],
    zoom: f32,
    rot: u8,
    kind: Option<AnnotKind>,
    hover: Option<Pos2>,
    shift: bool,
) {
    // hình đang vẽ
    if let (Drag::Draw { page, pts }, Some(kind)) = (&tab.drag, kind)
        && let (Some(pr), Ok(g)) = (
            screen_rects.get(*page).copied().flatten(),
            view_geom(ed, *page, rot),
        )
    {
        let f = |x: f32, y: f32| d2s(pr, zoom, super::tab::apply(&g.to_disp, Pos2::new(x, y)));
        let pp: Vec<[f32; 2]> = pts
            .iter()
            .map(|p| {
                let (x, y) = g.to_page.apply(p.x, p.y);
                [x, y]
            })
            .collect();
        let mut spec = a.spec(kind);
        match kind {
            AnnotKind::Pencil => spec.strokes = vec![pp],
            k if k.is_markup() && pp.len() >= 2 => {
                let (s0, s1) = (pp[0], pp[pp.len() - 1]);
                let q = ed.text_quads(*page, (s0[0], s0[1]), (s1[0], s1[1]));
                spec.quads = if q.is_empty() {
                    let r = R::from_points(&[(s0[0], s0[1]), (s1[0], s1[1])]);
                    vec![[r.x0, r.y1, r.x1, r.y1, r.x0, r.y0, r.x1, r.y0]]
                } else {
                    q
                };
            }
            _ if pp.len() >= 2 => spec.pts = vec![pp[0], pp[pp.len() - 1]],
            _ => {}
        }
        if spec.kind == AnnotKind::TextBox {
            spec.style.fill = spec.style.fill.or(Some([255, 255, 255]));
        }
        paint_spec(painter, &spec, &f, zoom);
    }
    // đường gấp khúc / đa giác dở dang
    if let (Some(p), Some(kind)) = (a.poly.as_ref().filter(|p| p.tab_id == tab.id), kind)
        && let Some(pr) = screen_rects.get(p.page).copied().flatten()
    {
        let st = style_for(a.styles, kind);
        let stroke = Stroke::new((st.width * zoom).max(1.0), c32(st.stroke, st.opacity));
        let mut sp: Vec<Pos2> = p.pts.iter().map(|q| d2s(pr, zoom, *q)).collect();
        if let Some(h) = hover {
            let h = if shift {
                sp.last().map(|l| constrain(kind, *l, h)).unwrap_or(h)
            } else {
                h
            };
            sp.push(h);
        }
        if p.kind == AnnotKind::Polygon && sp.len() >= 3 {
            painter.add(Shape::closed_line(sp.clone(), stroke));
        } else {
            painter.add(Shape::line(sp.clone(), stroke));
        }
        for q in &sp[..sp.len().saturating_sub(1)] {
            painter.circle_filled(*q, 3.0, BLUE);
        }
    }
    // khung chọn + xem trước khi kéo
    if let Some(s) = tab.asel.as_ref()
        && let (Some(pr), Ok(g)) = (
            screen_rects.get(s.page).copied().flatten(),
            view_geom(ed, s.page, rot),
        )
    {
        let b = s.info.rect.transform(&g.to_disp);
        let m = drag_affine(&tab.drag, &b, shift).unwrap_or(Affine::IDENTITY);
        let moving = !matches!(tab.drag, Drag::None);
        if moving {
            // che chỗ cũ, vẽ hình ở vị trí mới
            painter.rect_filled(rect_s(pr, zoom, &b), 0.0, Color32::from_white_alpha(120));
            if let Some(spec) = &s.info.spec {
                let mut sp = spec.clone();
                sp.transform(&g.to_disp.then(&m).then(&g.to_page));
                let f =
                    |x: f32, y: f32| d2s(pr, zoom, super::tab::apply(&g.to_disp, Pos2::new(x, y)));
                paint_spec(painter, &sp, &f, zoom);
            }
        }
        let nb = b.transform(&m);
        let r = rect_s(pr, zoom, &nb).expand(2.0);
        let q = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.left_top(),
        ];
        painter.extend(Shape::dashed_line(&q, Stroke::new(1.2, BLUE), 5.0, 3.0));
        if can_resize(s) {
            for (u, v) in HANDLES {
                let p = Pos2::new(r.left() + u * r.width(), r.top() + v * r.height());
                let hr = Rect::from_center_size(p, Vec2::splat(8.0));
                painter.rect_filled(hr, 0.0, Color32::WHITE);
                painter.rect_stroke(hr, 0.0, Stroke::new(1.0, BLUE), StrokeKind::Inside);
            }
        }
    }
    // chú giải khi rê chuột lên chú thích có nội dung
    if let (Some(h), true) = (
        hover,
        matches!(tab.drag, Drag::None) && a.edit.is_none() && !egui::Popup::is_any_open(ctx),
    ) && let Some(pg) = page_at(screen_rects, h)
        && let (Ok(g), Some(pr)) = (view_geom(ed, pg, rot), screen_rects[pg])
    {
        let d = s2d(pr, zoom, h);
        let (x, y) = g.to_page.apply(d.x, d.y);
        if let Some(info) = ed.annot_at(pg, x, y, 2.0 / zoom) {
            let text = info
                .spec
                .as_ref()
                .map(|s| s.text.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or(info.contents.clone());
            let is_box = info
                .spec
                .as_ref()
                .map(|s| s.kind == AnnotKind::TextBox)
                .unwrap_or(false);
            if !text.is_empty() && !is_box {
                let id = egui::Id::unique(("annot_tip", tab.id));
                egui::Tooltip::always_open(
                    ctx.clone(),
                    egui::LayerId::new(egui::Order::Tooltip, id),
                    id,
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| {
                    ui.set_max_width(320.0);
                    if !info.author.is_empty() || !info.date.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "{}  {}",
                                info.author,
                                pretty_date(&info.date)
                            ))
                            .small()
                            .weak(),
                        );
                    }
                    ui.label(text);
                });
            }
        }
    }
}

pub enum Outcome {
    None,
    Commit,
    Cancel,
}

/// Ô nhập nội dung nổi trên trang.
pub fn edit_ui(
    ctx: &egui::Context,
    ed: &Editor,
    e: &mut AnnotEdit,
    pr: Rect,
    zoom: f32,
    rot: u8,
) -> Outcome {
    let Ok(g) = view_geom(ed, e.page, rot) else {
        return Outcome::Cancel;
    };
    let (rect, is_box, style) = match &e.target {
        Target::NewBox(s) => (s.bounds(), true, Some(s.style.clone())),
        Target::Existing {
            rect,
            textbox,
            style,
            ..
        } => (*rect, *textbox, style.clone()),
    };
    let b = rect.transform(&g.to_disp);
    let r = rect_s(pr, zoom, &b);
    let mut out = Outcome::None;
    let tw = e.typewriter && is_box;
    // sửa hộp Typewriter có sẵn: ô gõ nền trắng đặc phủ kín khung cũ (không lộ chữ cũ chồng lên chữ đang gõ)
    let cover = tw && matches!(e.target, Target::Existing { .. });
    // Typewriter: không viền, lề trùng lề chữ trong PDF (3 pt) để chữ không nhảy khi ghi
    let (stroke, margin) = if tw {
        (Stroke::NONE, (TW_PAD * zoom).round().clamp(0.0, 12.0) as i8)
    } else {
        (Stroke::new(1.5, BLUE), 4)
    };
    let (pos, width, bg, font) = if is_box {
        let fs = style.as_ref().map(|s| s.font_size).unwrap_or(12.0);
        let font = egui::FontId::proportional((fs * zoom).clamp(9.0, 60.0));
        let width = if e.auto_size {
            // ô giãn theo chữ đã gõ (chỉ hiển thị; engine đo khung thật khi ghi)
            let avail = pr.right() - r.left() - 6.0;
            let w = typewriter_area_px(text_width_px(ctx, &e.buf, &font), font.size, avail);
            if cover {
                w.max(r.width() - 2.0 * margin as f32)
            } else {
                w
            }
        } else {
            r.width().max(120.0)
        };
        let bg = if tw && !cover {
            Color32::from_white_alpha(90)
        } else {
            Color32::WHITE
        };
        (r.left_top(), width, bg, font)
    } else {
        (
            r.right_top() + Vec2::new(6.0, 0.0),
            260.0,
            Color32::from_rgb(255, 250, 205),
            egui::FontId::proportional(14.0),
        )
    };
    egui::Area::new(egui::Id::unique(("annot_edit", e.serial)))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(bg)
                .stroke(stroke)
                .inner_margin(egui::Margin::same(margin))
                .show(ui, |ui| {
                    ui.set_width(width);
                    if cover {
                        ui.set_min_height((r.height() - 2.0 * margin as f32).max(0.0));
                    }
                    if !is_box {
                        ui.label(
                            egui::RichText::new(tr("Ghi chú", "Note"))
                                .small()
                                .color(Color32::from_gray(90)),
                        );
                    }
                    let rows = if e.auto_size {
                        e.buf.split('\n').count().clamp(1, 40)
                    } else if is_box {
                        ((r.height() / 18.0) as usize).clamp(1, 12)
                    } else {
                        4
                    };
                    let te = egui::TextEdit::multiline(&mut e.buf)
                        .font(font)
                        .text_color(
                            style
                                .as_ref()
                                .map(|s| c32(s.text_color, 1.0))
                                .unwrap_or(Color32::BLACK),
                        )
                        .frame(egui::Frame::NONE)
                        .desired_width(width)
                        .desired_rows(rows)
                        .background_color(bg);
                    let resp = ui.add(te);
                    if e.focus {
                        resp.request_focus();
                        e.focus = false;
                    }
                    if ctx.input(|i| i.key_pressed(Key::Escape)) {
                        // Typewriter: Esc ghi lại (xoá hết chữ rồi Esc thì không tạo gì)
                        out = if tw { Outcome::Commit } else { Outcome::Cancel };
                    } else if ctx.input(|i| i.key_pressed(Key::Enter) && i.modifiers.command) {
                        out = Outcome::Commit;
                    }
                    if !tw {
                        ui.horizontal(|ui| {
                            if ui
                                .small_button(tr("✔ Xong", "✔ Done"))
                                .on_hover_text("Ctrl+Enter")
                                .clicked()
                            {
                                out = Outcome::Commit;
                            }
                            if ui
                                .small_button(tr("✖ Huỷ", "✖ Cancel"))
                                .on_hover_text("Esc")
                                .clicked()
                            {
                                out = Outcome::Cancel;
                            }
                        });
                    }
                });
        });
    out
}

/// Ghi nội dung vào tài liệu.
pub fn commit_edit(e: AnnotEdit, tab: &mut Tab, ed: &mut Editor, status: &mut String) {
    let r = match e.target {
        Target::NewBox(mut spec) => {
            if e.buf.trim().is_empty() {
                return;
            }
            spec.text = e.buf.trim_end().to_string();
            ed.add_annot(e.page, &spec)
        }
        // Typewriter có sẵn bị xoá hết chữ: xoá luôn chú thích (Ctrl+Z hoàn tác được), không để hộp rỗng
        Target::Existing { index, .. } if e.typewriter && e.buf.trim().is_empty() => {
            match ed.delete_annot(e.page, index) {
                Ok(()) => {
                    tab.asel = None;
                    *status = tr("Đã xoá chú thích trống.", "Empty comment deleted.").into();
                }
                Err(err) => *status = format!("{}: {err}", tr("Lỗi", "Error")),
            }
            return;
        }
        Target::Existing { index, .. } => ed.set_annot_text(e.page, index, e.buf.trim_end()),
    };
    match r {
        Ok(i) => {
            reselect(tab, ed, e.page, i);
            *status = tr("Đã lưu nội dung chú thích.", "Comment text saved.").into();
        }
        Err(err) => *status = format!("{}: {err}", tr("Lỗi", "Error")),
    }
}

// ============================================================================ thanh thuộc tính, danh sách

/// Nút chọn màu: bảng màu nhanh + bảng chọn màu đầy đủ.
fn color_button(ui: &mut egui::Ui, id: &str, c: &mut [u8; 3], tip: &str) -> bool {
    let mut changed = false;
    let btn = egui::Button::new("")
        .fill(c32(*c, 1.0))
        .min_size(Vec2::new(22.0, 18.0))
        .stroke(Stroke::new(1.0, Color32::GRAY));
    let resp = ui.add(btn).on_hover_text(tip);
    egui::Popup::menu(&resp)
        .id(egui::Id::unique(("color_pop", id)))
        .show(|ui| {
            egui::Grid::new(("pal", id))
                .spacing(Vec2::splat(3.0))
                .show(ui, |ui| {
                    for (i, p) in PALETTE.iter().enumerate() {
                        let b = egui::Button::new("")
                            .fill(c32(*p, 1.0))
                            .min_size(Vec2::splat(20.0))
                            .stroke(Stroke::new(
                                if p == c { 2.0 } else { 1.0 },
                                if p == c { BLUE } else { Color32::GRAY },
                            ));
                        if ui.add(b).clicked() {
                            *c = *p;
                            changed = true;
                            ui.close();
                        }
                        if i % 8 == 7 {
                            ui.end_row();
                        }
                    }
                });
            ui.separator();
            let mut cc = Color32::from_rgb(c[0], c[1], c[2]);
            if egui::color_picker::color_picker_color32(
                ui,
                &mut cc,
                egui::color_picker::Alpha::Opaque,
            ) {
                *c = [cc.r(), cc.g(), cc.b()];
                changed = true;
            }
        });
    changed
}

/// Các điều khiển kiểu chú thích. Trả về true nếu có thay đổi.
fn style_controls(ui: &mut egui::Ui, kind: AnnotKind, st: &mut AnnotStyle) -> bool {
    let mut ch = false;
    let color_tip = match kind {
        AnnotKind::Highlight | AnnotKind::Underline | AnnotKind::StrikeOut | AnnotKind::Note => {
            tr("Màu", "Colour")
        }
        AnnotKind::TextBox => tr("Màu viền", "Border colour"),
        _ => tr("Màu nét", "Stroke colour"),
    };
    ui.label(color_tip);
    ch |= color_button(ui, "stroke", &mut st.stroke, color_tip);
    if kind.can_fill() {
        let mut on = st.fill.is_some();
        if ui.checkbox(&mut on, tr("Tô nền", "Fill")).changed() {
            st.fill = if on {
                Some(if kind == AnnotKind::TextBox {
                    [255, 255, 255]
                } else {
                    [255, 255, 160]
                })
            } else {
                None
            };
            ch = true;
        }
        if let Some(f) = st.fill.as_mut() {
            ch |= color_button(ui, "fill", f, tr("Màu nền", "Fill colour"));
        }
    }
    if !matches!(
        kind,
        AnnotKind::Highlight | AnnotKind::Underline | AnnotKind::StrikeOut | AnnotKind::Note
    ) {
        ui.separator();
        ui.label(tr("Nét", "Width"));
        let r = ui.add(
            egui::DragValue::new(&mut st.width)
                .range(if kind == AnnotKind::TextBox {
                    0.0..=20.0
                } else {
                    0.25..=30.0
                })
                .speed(0.1)
                .max_decimals(2)
                .suffix(" pt"),
        );
        ch |= r.changed();
        if !matches!(kind, AnnotKind::Pencil) {
            ch |= ui
                .toggle_value(&mut st.dash, "- - -")
                .on_hover_text(tr("Nét đứt", "Dashed"))
                .changed();
        }
    }
    ui.separator();
    ui.label(tr("Độ đậm", "Opacity"));
    let mut pct = (st.opacity * 100.0).round();
    if ui
        .add(
            egui::Slider::new(&mut pct, 10.0..=100.0)
                .suffix("%")
                .max_decimals(0),
        )
        .changed()
    {
        st.opacity = pct / 100.0;
        ch = true;
    }
    if kind == AnnotKind::TextBox {
        ui.separator();
        egui::ComboBox::from_id_salt("annot_font")
            .selected_text(st.font.clone())
            .width(130.0)
            .show_ui(ui, |ui| {
                for f in [
                    "Arial",
                    "Times New Roman",
                    "Courier New",
                    "Tahoma",
                    "Verdana",
                    "Calibri",
                    "Segoe UI",
                ] {
                    if ui.selectable_label(st.font == f, f).clicked() {
                        st.font = f.into();
                        ch = true;
                    }
                }
            });
        ch |= ui
            .add(
                egui::DragValue::new(&mut st.font_size)
                    .range(4.0..=96.0)
                    .speed(0.2)
                    .max_decimals(1)
                    .suffix(" pt"),
            )
            .changed();
        ch |= ui
            .toggle_value(&mut st.bold, egui::RichText::new("B").strong())
            .changed();
        ch |= ui
            .toggle_value(&mut st.italic, egui::RichText::new("I").italics())
            .changed();
        ui.label(tr("Chữ", "Text"));
        ch |= color_button(ui, "text", &mut st.text_color, tr("Màu chữ", "Text colour"));
    }
    ch
}

impl App {
    /// Đang dùng công cụ Hộp chữ với kiểu Typewriter (không viền, không nền)?
    pub(super) fn is_typewriter_tool(&self) -> bool {
        self.tool == Tool::Annot(AnnotKind::TextBox)
            && is_typewriter(&style_for(&self.settings.annot_styles, AnnotKind::TextBox))
    }

    /// Bật / tắt Typewriter: đặt kiểu hộp chữ không viền rồi chọn công cụ Hộp chữ (tắt = về công cụ Chọn).
    pub(super) fn toggle_typewriter(&mut self) {
        if self.is_typewriter_tool() {
            self.set_tool(Tool::Select);
            return;
        }
        let base = style_for(&self.settings.annot_styles, AnnotKind::TextBox);
        self.settings
            .annot_styles
            .insert(AnnotKind::TextBox, typewriter_style(&base));
        self.set_tool(Tool::Annot(AnnotKind::TextBox));
    }

    /// Nút công cụ chú thích (icon vector), dùng chung Ribbon và thanh Comment:
    /// trạng thái sáng và hành vi bấm lấy từ Registry (`comment_tool_on`, `click_comment_tool`).
    fn annot_tool_buttons(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let has_doc = self.has_doc();
        let ids = AnnotKind::ALL
            .iter()
            .map(|k| super::commands::annot_cmd(*k))
            .chain(["comment.typewriter"]);
        for id in ids {
            let Some(icon) = super::icons::for_command(id) else {
                continue;
            };
            let on = super::commands::comment_tool_on(self, id).unwrap_or(false);
            let mut tip = super::commands::find(id)
                .map(|c| match c.keys.first() {
                    Some(k) => format!("{} ({})", c.label(), k.text()),
                    None => c.label().to_string(),
                })
                .unwrap_or_default();
            if id == "comment.typewriter" {
                tip.push_str(tr(
                    "\nBấm vào trang rồi gõ ngay: chữ không viền, ô tự giãn theo chữ. Bấm ra ngoài hoặc Esc để xong.",
                    "\nClick the page and type: borderless text, the box grows with it. Click outside or press Esc to finish.",
                ));
            }
            if super::icons::icon_button(ui, icon, on, has_doc, 18.0)
                .on_hover_text(tip)
                .clicked()
            {
                self.click_comment_tool(ctx, id);
            }
        }
    }

    /// Thuộc tính của chú thích đang chọn, hoặc kiểu mặc định của công cụ đang dùng.
    fn annot_style_section(&mut self, ui: &mut egui::Ui) {
        // chú thích đang chọn (của PdfEdit) hoặc kiểu mặc định của công cụ đang dùng
        let sel = cur_ref!(self).and_then(|(t, _)| {
            t.asel
                .as_ref()
                .map(|s| (s.page, s.index, s.info.spec.clone(), s.info.subtype.clone()))
        });
        match (sel, self.tool) {
            (Some((page, index, Some(spec), _)), tool) => {
                let mut st = spec.style.clone();
                ui.label(egui::RichText::new(kind_name(spec.kind)).italics());
                if style_controls(ui, spec.kind, &mut st) {
                    let mut ns = spec.clone();
                    ns.style = st.clone();
                    self.pending_style = Some((page, index, ns));
                    // vẽ tiếp bằng cùng công cụ: dùng kiểu mới làm mặc định
                    if tool == Tool::Annot(spec.kind) {
                        self.settings.annot_styles.insert(spec.kind, st);
                    }
                }
            }
            (Some((_, _, None, subtype)), _) => {
                ui.label(egui::RichText::new(format!("{subtype}: {}", tr("chú thích từ phần mềm khác – kéo để di chuyển, Del để xoá, bấm đúp để sửa nội dung", "comment from another app – drag to move, Del to delete, double-click to edit its text"))).weak());
            }
            (None, Tool::Annot(k)) => {
                let mut st = style_for(&self.settings.annot_styles, k);
                if style_controls(ui, k, &mut st) {
                    self.settings.annot_styles.insert(k, st);
                }
                if k.is_vertex() {
                    ui.separator();
                    ui.label(
                        egui::RichText::new(tr(
                            "bấm từng đỉnh, bấm đúp / Enter để xong",
                            "click vertices, double-click / Enter to finish",
                        ))
                        .weak(),
                    );
                }
            }
            _ => {
                ui.label(
                    egui::RichText::new(tr(
                        "Chọn công cụ, hoặc bấm vào chú thích để đổi màu / nét.",
                        "Pick a tool, or click a comment to change its colour / width.",
                    ))
                    .weak(),
                );
            }
        }
    }

    /// Thanh công cụ chú thích ngang (Menu cổ điển): các công cụ và thuộc tính.
    pub(super) fn annot_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(tr("Chú thích:", "Comment:")).strong());
            self.annot_tool_buttons(ui, ctx);
            ui.separator();
            self.annot_style_section(ui);
        });
    }

    /// Thanh chú thích dọc bên phải (chế độ Ribbon, kiểu Bluebeam Revu).
    /// Gọn 1 cột icon; thuộc tính (màu, nét, phông…) mở trong cửa sổ nổi bằng nút 🎨.
    pub(super) fn annot_side(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let open_id = egui::Id::unique("annot_props_open");
        let mut open = ctx.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
        egui::ScrollArea::vertical()
            .id_salt("annot_side")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(2.0);
                ui.vertical(|ui| self.annot_tool_buttons(ui, ctx));
                ui.separator();
                let btn = egui::Button::selectable(open, egui::RichText::new("🎨").size(18.0))
                    .min_size(Vec2::splat(26.0));
                if ui
                    .add(btn)
                    .on_hover_text(tr(
                        "Thuộc tính chú thích (màu, nét, độ đậm, phông chữ)",
                        "Comment properties (colour, width, opacity, font)",
                    ))
                    .clicked()
                {
                    open = !open;
                }
            });
        if open {
            let panel_left = ui.max_rect().left();
            egui::Window::new(tr("Thuộc tính chú thích", "Comment properties"))
                .open(&mut open)
                .collapsible(true)
                .resizable(false)
                .default_width(300.0)
                .pivot(egui::Align2::RIGHT_TOP)
                .default_pos(egui::pos2(panel_left - 8.0, ui.max_rect().top() + 8.0))
                .show(ctx, |ui| {
                    ui.set_max_width(300.0);
                    ui.horizontal_wrapped(|ui| self.annot_style_section(ui));
                });
        }
        ctx.data_mut(|d| d.insert_temp(open_id, open));
    }

    /// Menu Chú thích.
    pub(super) fn comment_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(260.0);
        let has_doc = self.has_doc();
        for k in AnnotKind::ALL {
            let label = kind_label(k);
            let (text, key) = match label.rfind(" (") {
                Some(i) => (&label[..i], label[i + 2..].trim_end_matches(')')),
                None => (label, ""),
            };
            let tw_tool = self.is_typewriter_tool();
            let on = self.tool == Tool::Annot(k) && !(k == AnnotKind::TextBox && tw_tool);
            if ui
                .add_enabled(
                    has_doc,
                    egui::Button::selectable(on, text).shortcut_text(key),
                )
                .clicked()
            {
                if k == AnnotKind::TextBox && tw_tool {
                    self.settings.annot_styles.insert(k, k.default_style());
                }
                self.set_tool(Tool::Annot(k));
                ui.close();
            }
        }
        if ui
            .add_enabled(
                has_doc,
                egui::Button::selectable(
                    self.is_typewriter_tool(),
                    tr("⌨ Máy chữ", "⌨ Typewriter"),
                ),
            )
            .clicked()
        {
            self.toggle_typewriter();
            ui.close();
        }
        ui.separator();
        let has_asel = cur_ref!(self)
            .map(|(t, _)| t.asel.is_some())
            .unwrap_or(false);
        if ui
            .add_enabled(
                has_asel,
                egui::Button::new(tr("✎ Sửa nội dung chú thích…", "✎ Edit comment text…")),
            )
            .clicked()
        {
            self.edit_selected_annot_text();
            ui.close();
        }
        if ui
            .add_enabled(
                has_asel,
                egui::Button::new(tr("✖ Xoá chú thích", "✖ Delete comment")).shortcut_text("Del"),
            )
            .clicked()
        {
            self.delete_selected_annot();
            ui.close();
        }
        if ui
            .add_enabled(
                has_doc,
                egui::Button::new(tr(
                    "Gộp chú thích của trang hiện tại vào trang",
                    "Flatten comments on the current page",
                )),
            )
            .clicked()
        {
            if let Some(pg) = cur_ref!(self).map(|(t, _)| t.page) {
                self.flatten_page_annots(pg);
            }
            ui.close();
        }
        ui.separator();
        if ui
            .add(egui::Button::selectable(
                self.settings.side_comments && self.settings.show_thumbs,
                tr("Danh sách ghi chú", "Comments list"),
            ))
            .clicked()
        {
            let on = !(self.settings.side_comments && self.settings.show_thumbs);
            self.settings.side_comments = on;
            if on {
                self.settings.show_thumbs = true;
            }
            ui.close();
        }
        if ui
            .add(egui::Button::selectable(
                self.settings.show_annot_bar,
                tr("Thanh chú thích", "Comment toolbar"),
            ))
            .clicked()
        {
            self.settings.show_annot_bar = !self.settings.show_annot_bar;
            ui.close();
        }
        ui.horizontal(|ui| {
            ui.label(tr("Tác giả:", "Author:"));
            ui.add(egui::TextEdit::singleline(&mut self.settings.author).desired_width(140.0));
        });
    }

    /// Ghi thay đổi kiểu của chú thích đang chọn khi đã nhả chuột (tránh tạo nhiều bước Undo khi kéo thanh trượt).
    pub(super) fn apply_pending_style(&mut self, ctx: &egui::Context) {
        if self.pending_style.is_none() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let Some((page, index, spec)) = self.pending_style.take() else {
            return;
        };
        if let Some((tab, doc)) = cur!(self) {
            match doc.ed.update_annot(page, index, &spec) {
                Ok(i) => reselect(tab, &doc.ed, page, i),
                Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
            }
        }
    }

    pub(super) fn delete_selected_annot(&mut self) -> bool {
        let Some((tab, doc)) = cur!(self) else {
            return false;
        };
        let Some(s) = tab.asel.take() else {
            return false;
        };
        let r = doc.ed.delete_annot(s.page, s.index);
        self.report(r);
        true
    }

    pub(super) fn edit_selected_annot_text(&mut self) {
        let Some((tab, _)) = cur_ref!(self) else {
            return;
        };
        let Some(s) = tab.asel.as_ref() else { return };
        let (id, page, info) = (tab.id, s.page, s.info.clone());
        let mut a = ACtx {
            edit: &mut self.annot_edit,
            poly: &mut self.poly,
            styles: &self.settings.annot_styles,
            author: &self.settings.author,
            status: &mut self.status,
        };
        open_existing(id, &mut a, page, &info);
    }

    pub(super) fn flatten_page_annots(&mut self, page: usize) {
        if let Some((tab, doc)) = cur!(self) {
            let r = doc.ed.flatten_annots(page);
            tab.asel = None;
            if self.report(r).is_some() {
                self.status = tr(
                    "Đã gộp chú thích vào trang.",
                    "Comments flattened into the page.",
                )
                .into();
            }
        }
    }

    /// Danh sách ghi chú của tài liệu (bảng bên trái).
    pub(super) fn comments_panel(&mut self, ui: &mut egui::Ui) {
        let Some((tab, doc)) = cur!(self) else {
            ui.label(tr("Chưa mở tài liệu.", "No document open."));
            return;
        };
        let ed = &doc.ed;
        let n = ed.page_count();
        let mut goto: Option<(usize, AnnotInfo)> = None;
        let mut total = 0;
        egui::ScrollArea::vertical().id_salt(("comments", tab.id)).auto_shrink([false, false]).show(ui, |ui| {
            for pg in 0..n {
                let list: Vec<AnnotInfo> = ed.annots_cached(pg).into_iter().filter(|a| a.editable()).collect();
                if list.is_empty() {
                    continue;
                }
                total += list.len();
                ui.label(egui::RichText::new(format!("{} {}", tr("Trang", "Page"), pg + 1)).strong());
                for a in list {
                    let selected = tab.asel.as_ref().map(|s| s.page == pg && s.index == a.index).unwrap_or(false);
                    let (name, color) = match &a.spec {
                        Some(s) => (kind_name(s.kind).to_string(), c32(s.style.stroke, 1.0)),
                        None => (a.subtype.clone(), Color32::GRAY),
                    };
                    let text = a.spec.as_ref().map(|s| s.text.clone()).filter(|t| !t.is_empty()).unwrap_or(a.contents.clone());
                    let resp = egui::Frame::new()
                        .fill(if selected { Color32::from_rgba_unmultiplied(40, 120, 230, 60) } else { Color32::TRANSPARENT })
                        .inner_margin(egui::Margin::symmetric(4, 2))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                                ui.painter().rect_filled(r, 2.0, color);
                                ui.label(egui::RichText::new(name).strong());
                                ui.label(egui::RichText::new(format!("{} {}", a.author, pretty_date(&a.date))).small().weak());
                            });
                            if !text.is_empty() {
                                let t: String = text.chars().take(160).collect();
                                ui.label(t);
                            }
                        })
                        .response
                        .interact(egui::Sense::click());
                    if resp.clicked() {
                        goto = Some((pg, a.clone()));
                    }
                }
                ui.separator();
            }
            if total == 0 {
                ui.label(egui::RichText::new(tr("Tài liệu chưa có chú thích. Dùng thanh Chú thích để thêm ghi chú, tô sáng, hình vẽ…", "No comments yet. Use the Comment bar to add notes, highlights, shapes…")).weak());
            }
        });
        if let Some((pg, info)) = goto {
            tab.goto(pg, n);
            select(tab, pg, info);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_outside_commits_open_edit() {
        let p = plan_click(Tool::Annot(AnnotKind::TextBox), true, true);
        assert!(p.commit_edit);
        // không bấm thì không làm gì
        assert_eq!(
            plan_click(Tool::Annot(AnnotKind::TextBox), false, true),
            ClickPlan {
                commit_edit: false,
                clear_selection: false,
                consume_click: false
            }
        );
        // không có ô đang gõ thì không có gì để ghi
        assert!(!plan_click(Tool::Pan, true, false).commit_edit);
    }

    #[test]
    fn click_closing_edit_is_consumed_only_by_annot_tools() {
        // công cụ chú thích: cú bấm đóng ô gõ không được tạo hộp mới
        assert!(plan_click(Tool::Annot(AnnotKind::TextBox), true, true).consume_click);
        // không có ô đang mở thì bấm vẫn tạo bình thường
        assert!(!plan_click(Tool::Annot(AnnotKind::TextBox), true, false).consume_click);
        // công cụ Chọn / Pan: vẫn chọn chú thích khác bằng cú bấm đó
        assert!(!plan_click(Tool::Select, true, true).consume_click);
        assert!(!plan_click(Tool::Pan, true, true).consume_click);
    }

    #[test]
    fn click_edits_text_annots_immediately() {
        let info = |subtype: &str, kind: Option<AnnotKind>| AnnotInfo {
            index: 0,
            subtype: subtype.into(),
            rect: R {
                x0: 0.0,
                y0: 0.0,
                x1: 10.0,
                y1: 10.0,
            },
            contents: String::new(),
            author: String::new(),
            date: String::new(),
            spec: kind.map(|k| AnnotSpec {
                kind: k,
                ..Default::default()
            }),
        };
        assert!(opens_edit_on_click(&info(
            "FreeText",
            Some(AnnotKind::TextBox)
        )));
        assert!(opens_edit_on_click(&info("Text", Some(AnnotKind::Note))));
        // chú thích từ app khác (không có spec): theo loại PDF
        assert!(opens_edit_on_click(&info("FreeText", None)));
        assert!(opens_edit_on_click(&info("Text", None)));
        // tô sáng / hình khối: chỉ chọn
        assert!(!opens_edit_on_click(&info(
            "Highlight",
            Some(AnnotKind::Highlight)
        )));
        assert!(!opens_edit_on_click(&info("Square", Some(AnnotKind::Rect))));
        assert!(!opens_edit_on_click(&info("Highlight", None)));
    }

    #[test]
    fn typewriter_is_flagged_borderless_textbox() {
        let boxed = AnnotKind::TextBox.default_style();
        assert!(!is_typewriter(&boxed));
        let tw = typewriter_style(&boxed);
        assert!(is_typewriter(&tw));
        assert_eq!(
            (tw.width, tw.fill, tw.text_color, tw.typewriter),
            (0.0, None, [0, 0, 0], true)
        );
        // giữ font và cỡ chữ của người dùng
        assert_eq!(
            (tw.font.as_str(), tw.font_size),
            (boxed.font.as_str(), boxed.font_size)
        );
        // hộp chữ không viền, không nền nhưng không có cờ: vẫn là hộp chữ thường (giữ cách ngắt dòng cũ)
        assert!(!is_typewriter(&AnnotStyle {
            width: 0.0,
            fill: None,
            ..boxed
        }));
    }

    #[test]
    fn typewriter_flag_defaults_off_for_old_files() {
        // kiểu lưu từ bản cũ (không có khoá "typewriter") đọc ra là hộp chữ thường
        let st: AnnotStyle =
            serde_json::from_str(r#"{"width":0.0,"fill":null}"#).unwrap_or_default();
        assert!(!st.typewriter);
        let back: AnnotStyle = serde_json::to_string(&typewriter_style(&st))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        assert!(back.typewriter);
    }

    #[test]
    fn typewriter_box_centers_first_line_at_click() {
        // toạ độ hiển thị (y xuống): tâm dòng đầu = y0 + pad + 0.6 * size = điểm bấm
        let b = typewriter_box([100.0, 200.0], 12.0);
        let (x0, y0, x1, y1) = (b[0][0], b[0][1], b[1][0], b[1][1]);
        assert!(x1 > x0 && y1 > y0);
        assert!((x0 - 97.0).abs() < 1e-4);
        assert!((y0 + TW_PAD + 0.6 * 12.0 - 200.0).abs() < 1e-4);
    }

    #[test]
    fn typewriter_width_grows_with_text_and_stays_on_page() {
        let small = typewriter_area_px(10.0, 12.0, 500.0);
        let big = typewriter_area_px(200.0, 12.0, 500.0);
        assert!(big > small);
        // chỉ dư chỗ cho con trỏ, không thừa theo tỉ lệ (dòng dài không bị thừa nhiều)
        assert!(big > 200.0 && big - 200.0 <= 12.0 * 0.5 + 4.0 + 1e-4);
        // không vượt mép trang, nhưng tối thiểu 30 px
        assert_eq!(typewriter_area_px(900.0, 12.0, 300.0), 300.0);
        assert_eq!(typewriter_area_px(0.0, 1.0, 5.0), 30.0);
    }

    #[test]
    fn pan_and_annot_tools_clear_selection_on_click() {
        assert!(plan_click(Tool::Pan, true, false).clear_selection);
        assert!(plan_click(Tool::Annot(AnnotKind::Highlight), true, false).clear_selection);
        assert!(plan_click(Tool::Annot(AnnotKind::TextBox), true, true).clear_selection);
    }

    #[test]
    fn select_and_edit_text_do_their_own_hit_test() {
        assert!(!plan_click(Tool::Select, true, false).clear_selection);
        assert!(!plan_click(Tool::EditText, true, false).clear_selection);
        // Chọn vẫn ghi ô gõ khi bấm ra ngoài
        assert!(plan_click(Tool::Select, true, true).commit_edit);
    }
}
