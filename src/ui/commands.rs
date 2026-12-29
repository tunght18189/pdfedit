//! Command Registry (WO-5 giai đoạn A): bảng lệnh duy nhất của giao diện.
//!
//! Mỗi lệnh có `id` ổn định, nhãn song ngữ, icon tạm, phím tắt, điều kiện bật và hàm chạy.
//! Menu cổ điển, thanh công cụ và bộ xử lý phím tắt đều gọi qua đây; Ribbon (giai đoạn B)
//! sẽ dùng chính bảng này. Hàm chạy chỉ NỐI vào các hàm sẵn có của `App`, không viết lại logic.

use super::i18n::tr;
use super::pageops::PageAction as P;
use super::settings::{Fit, Layout, Side, SplitDir, SyncMode};
use super::{App, OPEN_EXT, Tool, Z100};
use eframe::egui::{self, Key};
use pdfedit::ai::tasks::DocTask;
use pdfedit::convert::Format as ConvertFormat;
use pdfedit::engine::{AnnotKind, ZOrder};

/// Phạm vi áp dụng của một phím tắt (để cùng một phím có thể làm việc khác nhau theo ngữ cảnh).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// Luôn áp dụng.
    Global,
    /// Chỉ khi con trỏ đang ở bảng thumbnails (ưu tiên hơn `Global`).
    Thumbs,
    /// Chỉ khi đang chọn một đối tượng (ảnh/chữ chèn).
    ObjSel,
    /// Chỉ khi KHÔNG chọn đối tượng nào.
    NoObjSel,
    /// Xử lý ở nơi khác (ô nhập, hộp thoại...): chỉ liệt kê để hiển thị và chống trùng.
    Special,
}

/// Một phím tắt: `ctrl` là Ctrl (Cmd trên macOS), khớp chặt; `shift` khớp chặt trừ khi `any_shift`.
#[derive(Clone, Copy, Debug)]
pub struct Sc {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub any_shift: bool,
    pub scope: Scope,
}

const fn sc(key: Key, ctrl: bool, shift: bool) -> Sc {
    Sc {
        key,
        ctrl,
        shift,
        any_shift: false,
        scope: Scope::Global,
    }
}
/// Phím đơn.
const fn k(key: Key) -> Sc {
    sc(key, false, false)
}
/// Phím đơn, bất kể có giữ Shift hay không.
const fn k_any(key: Key) -> Sc {
    Sc {
        any_shift: true,
        ..sc(key, false, false)
    }
}
const fn sh(key: Key) -> Sc {
    sc(key, false, true)
}
const fn ctrl(key: Key) -> Sc {
    sc(key, true, false)
}
const fn ctrl_sh(key: Key) -> Sc {
    sc(key, true, true)
}
impl Sc {
    const fn at(mut self, scope: Scope) -> Self {
        self.scope = scope;
        self
    }

    fn matches(&self, ctrl: bool, shift: bool) -> bool {
        self.ctrl == ctrl && (self.any_shift || self.shift == shift)
    }

    /// Chữ hiển thị, ví dụ "Ctrl+Shift+S".
    pub fn text(&self) -> String {
        let name = match self.key {
            Key::Plus => "+".to_string(),
            Key::Equals => "=".to_string(),
            Key::Minus => "−".to_string(),
            Key::Delete => "Del".to_string(),
            Key::PageUp => "PgUp".to_string(),
            Key::PageDown => "PgDn".to_string(),
            Key::Escape => "Esc".to_string(),
            Key::ArrowLeft => "←".to_string(),
            Key::ArrowRight => "→".to_string(),
            Key::ArrowUp => "↑".to_string(),
            Key::ArrowDown => "↓".to_string(),
            other => other.name().to_string(),
        };
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        s + &name
    }

    #[cfg(test)]
    /// Hai phím tắt có thể cùng bắt một thao tác bàn phím không (dùng cho test chống trùng).
    fn conflicts(&self, o: &Sc) -> bool {
        if self.key != o.key || self.ctrl != o.ctrl {
            return false;
        }
        if !(self.any_shift || o.any_shift || self.shift == o.shift) {
            return false;
        }
        use Scope::*;
        match (self.scope, o.scope) {
            (Special, _) | (_, Special) => self.scope == o.scope,
            (Thumbs, Thumbs) => true,
            (Thumbs, _) | (_, Thumbs) => false, // Thumbs được ưu tiên có chủ ý
            (ObjSel, NoObjSel) | (NoObjSel, ObjSel) => false,
            _ => true,
        }
    }
}

pub struct Command {
    pub id: &'static str,
    pub vi: &'static str,
    pub en: &'static str,
    /// Icon tạm (ký tự/emoji như menu hiện tại); rỗng nếu chưa có.
    pub icon: &'static str,
    /// Phím tắt; phần tử đầu là phím hiển thị cạnh tên lệnh.
    pub keys: &'static [Sc],
    pub enabled: fn(&App) -> bool,
    pub run: fn(&mut App, &egui::Context),
}

impl Command {
    pub fn label(&self) -> &'static str {
        tr(self.vi, self.en)
    }

    /// "icon nhãn" dùng cho mục menu.
    pub fn menu_text(&self) -> String {
        if self.icon.is_empty() {
            self.label().to_string()
        } else {
            format!("{} {}", self.icon, self.label())
        }
    }

    pub fn shortcut_text(&self) -> String {
        self.keys.first().map(Sc::text).unwrap_or_default()
    }

    /// "icon nhãn (PHÍM)" cho nút công cụ; chỉ thêm phím khi là phím đơn hoặc Shift+phím.
    pub fn full_label(&self) -> String {
        match self.keys.first() {
            Some(s) if !s.ctrl => format!("{} ({})", self.menu_text(), s.text()),
            _ => self.menu_text(),
        }
    }
}

// ------------------------------------------------------------------ điều kiện bật

fn always(_: &App) -> bool {
    true
}
fn has_doc(a: &App) -> bool {
    a.has_doc()
}
/// Tài liệu đang xem có mã hoá (mở bằng mật khẩu hoặc bị hạn chế quyền).
fn doc_encrypted(a: &App) -> bool {
    cur_ref!(a).map(|(_, d)| d.ed.encrypted).unwrap_or(false)
}
fn has_obj_sel(a: &App) -> bool {
    cur_ref!(a).map(|(t, _)| t.sel.is_some()).unwrap_or(false)
}
fn has_text_sel(a: &App) -> bool {
    cur_ref!(a)
        .map(|(t, d)| t.tsel.is_some_and(|s| s.valid(&d.ed)))
        .unwrap_or(false)
}
fn can_copy(a: &App) -> bool {
    has_obj_sel(a) || has_text_sel(a)
}
fn has_any_sel(a: &App) -> bool {
    cur_ref!(a)
        .map(|(t, _)| t.sel.is_some() || t.asel.is_some())
        .unwrap_or(false)
}
fn can_flatten_obj(a: &App) -> bool {
    cur_ref!(a)
        .and_then(|(t, d)| t.sel.as_ref().map(|s| d.ed.can_flatten(s.page, s.index)))
        .unwrap_or(false)
}
fn has_annot_sel(a: &App) -> bool {
    cur_ref!(a).map(|(t, _)| t.asel.is_some()).unwrap_or(false)
}
fn can_undo(a: &App) -> bool {
    cur_ref!(a).map(|(_, d)| d.ed.can_undo()).unwrap_or(false)
}
fn can_redo(a: &App) -> bool {
    cur_ref!(a).map(|(_, d)| d.ed.can_redo()).unwrap_or(false)
}
fn is_split(a: &App) -> bool {
    a.settings.split.is_some()
}
fn doc_and_split(a: &App) -> bool {
    a.has_doc() && a.settings.split.is_some()
}
fn has_redact_marks(a: &App) -> bool {
    cur_ref!(a).is_some_and(|(_, d)| !d.ed.redact_marks().is_empty())
}
fn doc_and_page_clip(a: &App) -> bool {
    a.has_doc() && a.page_clip.is_some()
}
fn windows_only(_: &App) -> bool {
    cfg!(windows)
}
fn assoc_registered(_: &App) -> bool {
    cfg!(windows) && super::assoc::is_registered()
}

// ------------------------------------------------------------------ hàm chạy (chỉ nối)

fn classic_menu(a: &App) -> bool {
    !a.settings.ribbon
}

/// Công cụ Hộp chữ có viền. Nếu đang ở Máy chữ (Hộp chữ kiểu không viền) thì trả kiểu về mặc định,
/// giống nút Hộp chữ của thanh Comment (`annotui.rs`).
fn select_textbox(a: &mut App) {
    if a.is_typewriter_tool() {
        a.settings
            .annot_styles
            .insert(AnnotKind::TextBox, AnnotKind::TextBox.default_style());
    }
    a.set_tool(Tool::Annot(AnnotKind::TextBox));
}

fn close_current_tab(a: &mut App) {
    let p = a.focus;
    let t = a.panes[p].active;
    a.request_close_tab(p, t);
}

fn step_tab(a: &mut App, back: bool) {
    let p = &mut a.panes[a.focus];
    let n = p.tabs.len().max(1);
    p.active = if back {
        (p.active + n - 1) % n
    } else {
        (p.active + 1) % n
    };
}

fn open_goto(a: &mut App) {
    if let Some((t, _)) = cur_ref!(a) {
        a.goto_page = t.page + 1;
        a.goto_open = true;
    }
}

fn cancel_all(a: &mut App, ctx: &egui::Context) {
    use super::tab::Drag;
    if a.fullscreen {
        a.toggle_fullscreen(ctx);
    }
    a.placing = None;
    a.poly = None;
    a.print.picking = false;
    if let Some((t, _)) = cur!(a) {
        t.drag = Drag::None;
        t.sel = None;
        t.asel = None;
        t.tsel = None;
    }
}

fn toggle_sync(a: &mut App, mode: SyncMode) {
    let s = a.settings.sync;
    a.settings.sync = if s == mode { SyncMode::Off } else { mode };
    a.sync_last = None;
}

fn register_default_app(a: &mut App) {
    if super::assoc::register() {
        super::assoc::open_default_apps();
        a.status = tr(
            "Đã đăng ký PdfEdit cho file PDF. Trong Default apps, chọn PdfEdit cho .pdf để file PDF hiện biểu tượng PdfEdit.",
            "PdfEdit registered for PDF files. In Default apps, pick PdfEdit for .pdf so PDF files show the PdfEdit icon.",
        )
        .into();
    } else {
        a.status = tr(
            "Không đăng ký được liên kết file PDF.",
            "Could not register the PDF file association.",
        )
        .into();
    }
}

fn insert_image(a: &mut App) {
    if let Some(p) = rfd::FileDialog::new()
        .add_filter(tr("Ảnh", "Images"), &OPEN_EXT[1..])
        .pick_file()
    {
        match image::open(&p) {
            Ok(img) => {
                a.placing = Some((img.to_rgba8(), None));
                a.status = tr(
                    "Bấm vào trang để đặt ảnh (Esc để huỷ).",
                    "Click on the page to place the image (Esc to cancel).",
                )
                .into();
            }
            Err(e) => a.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }
}

macro_rules! c {
    ($id:literal, $vi:literal, $en:literal, $icon:literal, [$($key:expr),*], $enabled:expr, $run:expr) => {
        Command { id: $id, vi: $vi, en: $en, icon: $icon, keys: &[$($key),*], enabled: $enabled, run: $run }
    };
}

/// Bảng lệnh. Thứ tự chỉ để đọc; mọi tra cứu theo `id`.
#[rustfmt::skip]
pub static COMMANDS: &[Command] = &[
    // ---- Tệp
    c!("file.new", "Tạo mới", "New", "", [ctrl(Key::N)], always, |a, _| a.new_document()),
    c!("file.open", "Mở...", "Open...", "", [ctrl(Key::O)], always, |a, _| a.open_dialog()),
    c!("file.save", "Lưu", "Save", "", [ctrl(Key::S)], has_doc, |a, _| a.save_current(false)),
    c!("file.save_as", "Lưu thành...", "Save as...", "", [ctrl_sh(Key::S)], has_doc, |a, _| a.save_current(true)),
    c!("file.save_all", "Lưu tất cả", "Save all", "", [], has_doc, |a, _| a.save_all()),
    c!("file.print", "In...", "Print...", "", [ctrl(Key::P)], has_doc, |a, ctx| a.open_print(ctx)),
    c!("file.close_tab", "Đóng tab", "Close tab", "", [ctrl(Key::W), ctrl(Key::F4)], has_doc, |a, _| close_current_tab(a)),
    c!("file.exit", "Thoát", "Exit", "", [], always, |_, ctx| ctx.send_viewport_cmd(egui::ViewportCommand::Close)),
    c!("tab.next", "Tab kế tiếp", "Next tab", "", [ctrl(Key::Tab)], has_doc, |a, _| step_tab(a, false)),
    c!("tab.prev", "Tab trước", "Previous tab", "", [ctrl_sh(Key::Tab)], has_doc, |a, _| step_tab(a, true)),
    // ---- Sửa
    c!("edit.undo", "Hoàn tác", "Undo", "←", [ctrl(Key::Z)], can_undo, |a, _| a.undo()),
    c!("edit.redo", "Làm lại", "Redo", "→", [ctrl(Key::Y), ctrl_sh(Key::Z)], can_redo, |a, _| a.redo()),
    c!("edit.cut", "Cắt", "Cut", "", [ctrl(Key::X)], has_obj_sel, |a, _| {
        if a.copy_selected() {
            a.delete_selected();
        }
    }),
    c!("edit.copy", "Sao chép", "Copy", "", [ctrl(Key::C)], can_copy, |a, _| {
        if has_text_sel(a) {
            a.copy_text_selection();
        } else {
            a.copy_selected();
        }
    }),
    // Ctrl+A trên thumbnails vẫn là "Chọn mọi trang" (thumbs.rs)
    c!("edit.select_page_text", "Chọn hết chữ của trang", "Select all text on page", "", [ctrl(Key::A)], has_doc, |a, ctx| {
        let over_thumbs = ctx
            .input(|i| i.pointer.hover_pos())
            .zip(a.thumb_panel_rect)
            .is_some_and(|(p, r)| r.contains(p));
        if !over_thumbs {
            a.select_page_text();
        }
    }),
    c!("edit.read_aloud", "Đọc thành tiếng / dừng đọc", "Read aloud / stop", "", [], has_doc, |a, _| a.read_aloud()),
    c!("edit.paste", "Dán", "Paste", "", [ctrl(Key::V)], has_doc, |a, ctx| a.paste(ctx, false)),
    c!("edit.paste_in_place", "Dán đúng chỗ", "Paste in Place", "", [ctrl_sh(Key::V)], has_doc, |a, ctx| a.paste(ctx, true)),
    c!("edit.delete", "Xoá", "Delete", "", [k_any(Key::Delete)], has_any_sel, |a, _| a.delete_selected()),
    c!("edit.cancel", "Huỷ thao tác / bỏ chọn", "Cancel / deselect", "", [k(Key::Escape)], always, |a, ctx| cancel_all(a, ctx)),
    c!("obj.rotate_cw", "Xoay đối tượng sang phải 90°", "Rotate object right 90°", "+90°", [ctrl_sh(Key::R).at(Scope::ObjSel)], has_obj_sel, |a, ctx| a.rotate_selected(ctx, -90.0)),
    c!("obj.rotate_ccw", "Xoay đối tượng sang trái 90°", "Rotate object left 90°", "−90°", [], has_obj_sel, |a, ctx| a.rotate_selected(ctx, 90.0)),
    // ---- Công cụ chọn / sửa nội dung
    c!("tool.pan", "Pan", "Pan", "◄►", [sh(Key::V)], has_doc, |a, _| a.set_tool(Tool::Pan)),
    c!("tool.select", "Chọn", "Select", "►", [k(Key::V)], has_doc, |a, _| a.set_tool(Tool::Select)),
    c!("tool.select_text", "Chọn chữ", "Select Text", "T", [sh(Key::T)], has_doc, |a, _| a.set_tool(Tool::SelectText)),
    c!("tool.edit_text", "Sửa chữ", "Edit Text", "T", [k(Key::T)], has_doc, |a, _| a.set_tool(Tool::EditText)),
    c!("tool.snapshot", "Snapshot Content", "Snapshot Content", "▫", [k(Key::G)], has_doc, |a, _| a.set_tool(Tool::Snapshot)),
    c!("tool.cut_content", "Cut Content", "Cut Content", "×", [sh(Key::X)], has_doc, |a, _| a.set_tool(Tool::Cut)),
    c!("tool.erase", "Erase Content", "Erase Content", "−", [sh(Key::E)], has_doc, |a, _| a.set_tool(Tool::Erase)),
    // Bôi đen (redaction): đánh dấu vùng rồi mới áp dụng, gỡ hẳn nội dung khỏi file
    c!("redact.mark", "Đánh dấu vùng bôi đen", "Mark for Redaction", "■", [sh(Key::R)], has_doc, |a, _| a.set_tool(Tool::Redact)),
    c!("redact.apply", "Áp dụng bôi đen...", "Apply Redactions...", "■", [], has_redact_marks, |a, _| a.redact_confirm = true),
    c!("redact.clear", "Bỏ mọi vùng đánh dấu bôi đen", "Clear Redaction Marks", "□", [], has_redact_marks, |a, _| a.clear_redact_marks()),
    c!("tool.lasso", "Lasso", "Lasso", "○", [sh(Key::O)], has_doc, |a, _| a.lasso = !a.lasso),
    // ---- Tìm kiếm (Ctrl+F, F3, Shift+F3 do findbar.rs xử lý vì dùng được cả khi đang gõ)
    c!("find.open", "Tìm…", "Find…", "", [ctrl(Key::F).at(Scope::Special)], has_doc, |a, _| a.find_open()),
    c!("find.next", "Tìm tiếp", "Find next", "", [k(Key::F3).at(Scope::Special)], has_doc, |a, _| a.find_move(true)),
    c!("find.prev", "Tìm trước", "Find previous", "", [sh(Key::F3).at(Scope::Special)], has_doc, |a, _| a.find_move(false)),
    // ---- Chú thích
    c!("comment.note", "Ghi chú", "Sticky Note", "¶", [k(Key::N)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Note))),
    c!("comment.textbox", "Hộp chữ", "Text Box", "[T]", [k(Key::X)], has_doc, |a, _| select_textbox(a)),
    c!("comment.highlight", "Tô sáng", "Highlight", "▬", [k(Key::H)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Highlight))),
    c!("comment.underline", "Gạch chân", "Underline", "U", [k(Key::U)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Underline))),
    c!("comment.strikeout", "Gạch ngang", "Strikeout", "S", [k(Key::K)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::StrikeOut))),
    c!("comment.pencil", "Bút chì", "Pencil", "~", [k(Key::P)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Pencil))),
    c!("comment.rect", "Chữ nhật", "Rectangle", "■", [k(Key::R)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Rect))),
    c!("comment.ellipse", "Elip", "Oval", "●", [k(Key::E)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Ellipse))),
    c!("comment.line", "Đường thẳng", "Line", "/", [k(Key::L)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Line))),
    c!("comment.arrow", "Mũi tên", "Arrow", "→", [k(Key::A)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Arrow))),
    c!("comment.polyline", "Đường gấp khúc", "Polyline", "↗", [k(Key::Y)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Polyline))),
    c!("comment.polygon", "Đa giác", "Polygon", "♦", [k(Key::O)], has_doc, |a, _| a.set_tool(Tool::Annot(AnnotKind::Polygon))),
    c!("comment.typewriter", "Máy chữ", "Typewriter", "Aa", [], has_doc, |a, _| a.toggle_typewriter()),
    c!("comment.edit_text", "Sửa nội dung chú thích…", "Edit comment text…", "…", [], has_annot_sel, |a, _| a.edit_selected_annot_text()),
    c!("comment.delete", "Xoá chú thích", "Delete comment", "×", [], has_annot_sel, |a, _| { a.delete_selected_annot(); }),
    c!("comment.flatten_page", "Gộp chú thích của trang hiện tại vào trang", "Flatten comments on the current page", "", [], has_doc, |a, _| {
        if let Some(pg) = cur_ref!(a).map(|(t, _)| t.page) {
            a.flatten_page_annots(pg);
        }
    }),
    c!("comment.list_panel", "Danh sách ghi chú", "Comments list", "", [], always, |a, _| {
        a.settings.toggle_side(Side::Comments)
    }),
    c!("view.outline", "Mục lục", "Bookmarks", "", [], always, |a, _| a.settings.toggle_side(Side::Outline)),
    c!("bookmark.add", "Thêm dấu trang", "Add bookmark", "", [ctrl(Key::B)], has_doc, |a, _| a.add_bookmark()),
    c!("comment.toolbar", "Thanh chú thích", "Comment toolbar", "", [], always, |a, _| a.settings.show_annot_bar = !a.settings.show_annot_bar),
    // ---- Xem: thu phóng, bố cục
    c!("view.fit_page", "Vừa trang", "Fit Page", "□", [ctrl(Key::Num9)], has_doc, |a, _| a.set_fit(Fit::Page)),
    c!("view.fit_width", "Vừa chiều rộng", "Fit Width", "↔", [ctrl(Key::Num0)], has_doc, |a, _| a.set_fit(Fit::Width)),
    c!("view.actual_size", "Kích thước thật (100%)", "Actual Size", "1:1", [ctrl(Key::Num8)], has_doc, |a, _| a.set_zoom(Z100)),
    c!("view.zoom_in", "Phóng to", "Zoom in", "+", [ctrl(Key::Plus), ctrl(Key::Equals)], has_doc, |a, _| a.zoom_step(true)),
    c!("view.zoom_out", "Thu nhỏ", "Zoom out", "−", [ctrl(Key::Minus)], has_doc, |a, _| a.zoom_step(false)),
    c!("layout.single", "Một trang", "Single Page", "▪", [ctrl(Key::Num4)], has_doc, |a, _| a.set_layout(Layout::Single)),
    c!("layout.continuous", "Cuộn liên tục", "Continuous Pages", "≡", [ctrl(Key::Num5)], has_doc, |a, _| a.set_layout(Layout::Continuous)),
    c!("layout.facing", "Hai trang", "Side-by-Side", "▪▪", [ctrl(Key::Num6)], has_doc, |a, _| a.set_layout(Layout::Facing)),
    c!("layout.facing_continuous", "Hai trang cuộn liên tục", "Continuous Side-by-Side", "≡≡", [ctrl(Key::Num7)], has_doc, |a, _| a.set_layout(Layout::FacingContinuous)),
    c!("layout.cover_page", "Trang bìa riêng khi xem hai trang", "Show Cover Page in Side-by-Side", "", [], always, |a, _| {
        a.settings.cover_page = !a.settings.cover_page;
        a.set_layout(a.settings.layout);
    }),
    c!("view.rotate_cw", "Xoay khi xem theo chiều kim đồng hồ", "Rotate View Clockwise", "+90°", [ctrl_sh(Key::Plus), ctrl_sh(Key::Equals)], has_doc, |a, _| a.rotate_view(true)),
    c!("view.rotate_ccw", "Xoay khi xem ngược chiều kim đồng hồ", "Rotate View Counterclockwise", "−90°", [ctrl_sh(Key::Minus)], has_doc, |a, _| a.rotate_view(false)),
    // ---- Xem: hiển thị
    c!("view.rulers", "Thước kẻ", "Rulers", "▬", [ctrl(Key::R)], always, |a, _| a.settings.rulers = !a.settings.rulers),
    c!("view.crosshair", "Đường chữ thập toàn màn hình", "Full-Screen Crosshair", "+", [], always, |a, _| a.settings.crosshair = !a.settings.crosshair),
    c!("view.grid", "Hiện lưới", "Show Grid", "#", [sh(Key::F9)], always, |a, _| a.settings.grid = !a.settings.grid),
    c!("view.thumbs", "Bảng trang (thumbnails)", "Page thumbnails", "", [k(Key::F4)], always, |a, _| a.settings.show_thumbs = !a.settings.show_thumbs),
    c!("view.toolbar", "Thanh công cụ (chỉ ở Menu cổ điển)", "Toolbar (classic menu only)", "", [], classic_menu, |a, _| a.settings.show_toolbar = !a.settings.show_toolbar),
    c!("view.night", "Chế độ đọc ban đêm", "Night reading mode", "●", [], always, |a, _| a.settings.night = !a.settings.night),
    c!("view.sharp_text", "Làm nét chữ (ClearType)", "Sharp text (ClearType)", "", [], always, |a, _| a.settings.sharp_text = !a.settings.sharp_text),
    c!("view.fullscreen", "Toàn màn hình", "Full screen", "[ ]", [k(Key::F11)], always, |a, ctx| a.toggle_fullscreen(ctx)),
    // ---- Xem: di chuyển
    c!("nav.first", "Trang đầu", "First page", "«", [k_any(Key::Home)], has_doc, |a, _| a.goto_abs(0)),
    c!("nav.prev", "Trang trước", "Previous page", "‹", [k_any(Key::PageUp), k_any(Key::ArrowLeft)], has_doc, |a, _| a.goto_rel(-1)),
    c!("nav.next", "Trang sau", "Next page", "›", [k_any(Key::PageDown), k_any(Key::ArrowRight)], has_doc, |a, _| a.goto_rel(1)),
    c!("nav.up", "Cuộn lên, hết trang thì về trang trước", "Scroll up, then previous page", "↑", [k_any(Key::ArrowUp)], has_doc, |a, ctx| a.key_scroll(ctx, -1)),
    c!("nav.down", "Cuộn xuống, hết trang thì sang trang sau", "Scroll down, then next page", "↓", [k_any(Key::ArrowDown)], has_doc, |a, ctx| a.key_scroll(ctx, 1)),
    c!("nav.last", "Trang cuối", "Last page", "»", [k_any(Key::End)], has_doc, |a, _| a.goto_abs(usize::MAX)),
    c!("nav.goto", "Đến trang...", "Go to page...", "", [ctrl(Key::G)], has_doc, |a, _| open_goto(a)),
    // ---- Chia màn hình / cửa sổ
    c!("split.vertical", "Chia dọc (trái – phải)", "Split Vertical", "||", [ctrl(Key::Num2)], always, |a, _| a.split(SplitDir::Vertical)),
    c!("split.horizontal", "Chia ngang (trên – dưới)", "Split Horizontal", "=", [ctrl(Key::H)], always, |a, _| a.split(SplitDir::Horizontal)),
    c!("split.toggle", "Bật / tắt chia màn hình", "Toggle Split", "", [ctrl(Key::I)], always, |a, _| a.toggle_split()),
    c!("split.switch", "Chuyển khung", "Switch", "", [ctrl(Key::Num1)], is_split, |a, _| a.switch_pane()),
    c!("split.balance", "Chia đều", "Balance", "", [sh(Key::F12)], is_split, |a, _| a.balance()),
    c!("split.unsplit", "Bỏ chia", "Unsplit", "□", [ctrl_sh(Key::Num2)], is_split, |a, _| a.unsplit()),
    c!("split.sync_document", "Đồng bộ tài liệu (trang, zoom, cuộn)", "Synchronize Document", "", [], is_split, |a, _| toggle_sync(a, SyncMode::Document)),
    c!("split.sync_page", "Đồng bộ trang", "Synchronize Page", "", [], is_split, |a, _| toggle_sync(a, SyncMode::Page)),
    c!("window.move_tab", "Chuyển tab sang khung kia", "Move tab to other pane", "", [], doc_and_split, |a, _| a.move_tab_to_other()),
    c!("window.open_in_other", "Mở tab này ở khung kia", "Open this tab in other pane", "", [], has_doc, |a, _| a.open_in_other()),
    // ---- Trang (phím tắt kiểu Bluebeam Revu)
    c!("page.cut", "Cắt trang", "Cut Pages", "×", [ctrl(Key::X).at(Scope::Thumbs)], has_doc, |a, _| a.page_action(P::Cut)),
    c!("page.copy", "Chép trang", "Copy Pages", "©", [ctrl(Key::C).at(Scope::Thumbs)], has_doc, |a, _| a.page_action(P::Copy)),
    c!("page.paste_before", "Dán trang trước trang chọn", "Paste Pages Before", "↑", [], doc_and_page_clip, |a, _| a.page_action(P::PasteBefore)),
    c!("page.paste_after", "Dán trang sau trang chọn", "Paste Pages After", "↓", [ctrl(Key::V).at(Scope::Thumbs)], doc_and_page_clip, |a, _| a.page_action(P::PasteAfter)),
    c!("page.insert_blank", "Chèn trang trắng...", "Insert Blank Page...", "+", [ctrl_sh(Key::N)], has_doc, |a, _| a.page_action(P::InsertBlank)),
    c!("page.insert_pages", "Chèn trang từ file...", "Insert Pages...", "+↓", [ctrl_sh(Key::I)], has_doc, |a, _| a.page_action(P::InsertPages)),
    c!("page.extract", "Tách trang...", "Extract Pages...", "↗", [ctrl_sh(Key::X)], has_doc, |a, _| a.page_action(P::Extract)),
    c!("page.replace", "Thay trang...", "Replace Pages...", "=", [ctrl_sh(Key::Y)], has_doc, |a, _| a.page_action(P::Replace)),
    c!("page.delete", "Xoá trang", "Delete Pages", "×", [ctrl_sh(Key::D), k_any(Key::Delete).at(Scope::Thumbs)], has_doc, |a, _| a.page_action(P::Delete)),
    c!("page.duplicate", "Nhân đôi trang", "Duplicate Pages", "×2", [], has_doc, |a, _| a.page_action(P::Duplicate)),
    c!("page.rotate_cw", "Xoay trang 90° theo chiều kim đồng hồ", "Rotate Pages 90° clockwise", "+90°", [ctrl_sh(Key::R).at(Scope::NoObjSel)], has_doc, |a, _| a.page_action(P::RotateCw)),
    c!("page.rotate_ccw", "Xoay trang 90° ngược chiều kim đồng hồ", "Rotate Pages 90° counterclockwise", "−90°", [], has_doc, |a, _| a.page_action(P::RotateCcw)),
    c!("page.rotate_180", "Xoay trang 180°", "Rotate Pages 180°", "180°", [], has_doc, |a, _| a.page_action(P::Rotate180)),
    c!("page.export_images", "Xuất trang thành ảnh...", "Export Pages as Images...", "▫→", [], has_doc, |a, _| a.page_action(P::Export)),
    c!("page.flatten", "Gộp đối tượng vào trang (Flatten)", "Flatten Pages", "↓", [ctrl_sh(Key::M)], has_doc, |a, _| a.page_action(P::Flatten)),
    // Ctrl+A trên thumbnails do thumbs.rs xử lý (chỉ khi con trỏ ở bảng)
    c!("page.select_all", "Chọn mọi trang", "Select All Pages", "▪▪", [ctrl(Key::A).at(Scope::Special)], has_doc, |a, _| a.page_action(P::SelectAll)),
    // ---- Công cụ
    c!("tools.ocr", "Nhận dạng chữ (OCR)...", "Text recognition (OCR)...", "Aa", [], has_doc, |a, _| a.open_ocr(false)),
    c!("tools.signature", "Chữ ký / con dấu xoá nền...", "Signature / stamp background removal...", "~", [], always, |a, _| a.sig.open = true),
    c!("tools.default_app", "Đặt PdfEdit làm trình mở PDF mặc định...", "Make PdfEdit the default PDF app...", "", [], windows_only, |a, _| register_default_app(a)),
    c!("tools.remove_assoc", "Bỏ liên kết file PDF", "Remove PDF file association", "", [], assoc_registered, |a, _| {
        super::assoc::unregister();
        a.status = tr("Đã bỏ liên kết file PDF với PdfEdit.", "PDF file association removed.").into();
    }),
    c!("tools.insert_image", "Chèn ảnh vào trang...", "Insert image on page...", "▪", [], has_doc, |a, _| insert_image(a)),
    // ---- Bảo vệ: ký số PDF (chứng thư .pfx/.p12), khác "Chữ ký / con dấu" bằng ảnh ở trên
    c!("protect.sign", "Ký số PDF...", "Digitally sign PDF...", "", [], has_doc, |a, _| a.sign.show(super::signui::SignTab::Sign)),
    c!("protect.verify", "Kiểm tra chữ ký số...", "Verify digital signatures...", "", [], has_doc, |a, _| a.sign.show(super::signui::SignTab::Verify)),
    c!("protect.set_password", "Đặt mật khẩu (lưu bản mới)...", "Set password (save a copy)...", "", [], has_doc, |a, _| a.open_set_password()),
    c!("protect.unlock", "Gỡ mật khẩu (lưu bản mới)...", "Remove password (save a copy)...", "", [], doc_encrypted, |a, _| a.unlock_copy()),
    // ---- Đối tượng đang chọn (menu chuột phải); xoay 90° ở nhóm Sửa phía trên
    c!("obj.rotate_180", "Xoay đối tượng 180°", "Rotate object 180°", "180°", [], has_obj_sel, |a, ctx| a.rotate_selected(ctx, 180.0)),
    c!("obj.flip_h", "Lật ngang", "Flip horizontal", "↔", [], has_obj_sel, |a, ctx| a.flip_selected(ctx, true)),
    c!("obj.flip_v", "Lật dọc", "Flip vertical", "↑↓", [], has_obj_sel, |a, ctx| a.flip_selected(ctx, false)),
    c!("obj.order_front", "Đưa lên trên cùng", "Bring to front", "▲▲", [], has_obj_sel, |a, ctx| a.reorder_selected(ctx, ZOrder::Front)),
    c!("obj.order_forward", "Đưa lên một lớp", "Bring forward", "▲", [], has_obj_sel, |a, ctx| a.reorder_selected(ctx, ZOrder::Forward)),
    c!("obj.order_backward", "Đưa xuống một lớp", "Send backward", "▼", [], has_obj_sel, |a, ctx| a.reorder_selected(ctx, ZOrder::Backward)),
    c!("obj.order_back", "Đưa xuống dưới cùng", "Send to back", "▼▼", [], has_obj_sel, |a, ctx| a.reorder_selected(ctx, ZOrder::Back)),
    c!("obj.flatten", "Flatten – gộp vào trang", "Flatten into page", "↓", [], can_flatten_obj, |a, _| a.flatten_selected()),
    c!("obj.flatten_page_objects", "Gộp mọi đối tượng trên trang này", "Flatten all objects on this page", "↓↓", [], has_doc, |a, _| {
        if let Some(pg) = cur_ref!(a).map(|(t, _)| t.page) {
            a.flatten_page(pg);
        }
    }),
    c!("obj.properties", "Thuộc tính...", "Properties...", "…", [], has_obj_sel, |a, _| a.open_props()),
    // ---- AI
    c!("ai.assistant", "Trợ lý AI (hỏi, tóm tắt, dịch)...", "AI assistant (ask, summarise, translate)...", "AI", [], always, |a, _| a.ai_open_assistant()),
    c!("ai.summary", "Tóm tắt cả tài liệu", "Summarise document", "∑", [], has_doc, |a, _| a.ai_run_doc_task(DocTask::Summary, true)),
    c!("ai.keypoints", "Liệt kê ý chính, số liệu", "Key points & figures", "•", [], has_doc, |a, _| a.ai_run_doc_task(DocTask::KeyPoints, true)),
    c!("ai.translate_vi", "Dịch trang này sang tiếng Việt", "Translate this page to Vietnamese", "VI", [], has_doc, |a, _| a.ai_run_doc_task(DocTask::TranslateVi, false)),
    c!("ai.translate_en", "Dịch trang này sang tiếng Anh", "Translate this page to English", "EN", [], has_doc, |a, _| a.ai_run_doc_task(DocTask::TranslateEn, false)),
    c!("ai.ocr_fix", "OCR + AI sửa dấu tiếng Việt...", "OCR + AI accent correction...", "Aa", [], has_doc, |a, _| {
        a.ocr.ai_fix = true;
        a.open_ocr(false);
    }),
    c!("ai.settings", "Cài đặt AI...", "AI settings...", "…", [], always, |a, _| a.ai.settings_open = true),
    // ---- Chuyển đổi (WO-8): mở hộp thoại, chọn sẵn định dạng
    c!("convert.open", "Chuyển đổi PDF...", "Convert PDF...", "", [], has_doc, |a, _| a.open_convert(None)),
    c!("convert.docx", "Chuyển sang Word (.docx)...", "Convert to Word (.docx)...", "", [], has_doc, |a, _| a.open_convert(Some(ConvertFormat::Docx))),
    c!("convert.xlsx", "Chuyển sang Excel (.xlsx)...", "Convert to Excel (.xlsx)...", "", [], has_doc, |a, _| a.open_convert(Some(ConvertFormat::Xlsx))),
    c!("convert.txt", "Chuyển sang văn bản (.txt)...", "Convert to plain text (.txt)...", "", [], has_doc, |a, _| a.open_convert(Some(ConvertFormat::Txt))),
    c!("convert.md", "Chuyển sang Markdown (.md)...", "Convert to Markdown (.md)...", "", [], has_doc, |a, _| a.open_convert(Some(ConvertFormat::Markdown))),
    c!("convert.png", "Xuất trang thành ảnh PNG...", "Export pages as PNG...", "", [], has_doc, |a, _| a.open_convert(Some(ConvertFormat::Png))),
    c!("convert.jpg", "Xuất trang thành ảnh JPG...", "Export pages as JPG...", "", [], has_doc, |a, _| a.open_convert(Some(ConvertFormat::Jpeg))),
];

/// Trạng thái sáng của nút công cụ chú thích, dùng chung cho Ribbon và thanh Comment.
/// `None` nếu `id` không phải công cụ chú thích.
///
/// Máy chữ là Hộp chữ với kiểu không viền: khi đó chỉ nút Máy chữ sáng, nút Hộp chữ tắt.
pub(super) fn comment_tool_on(a: &App, id: &str) -> Option<bool> {
    let tw = a.is_typewriter_tool();
    if id == "comment.typewriter" {
        return Some(tw);
    }
    let k = AnnotKind::ALL.into_iter().find(|k| annot_cmd(*k) == id)?;
    Some(a.tool == Tool::Annot(k) && !(k == AnnotKind::TextBox && tw))
}

pub fn find(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// Lệnh chọn công cụ chú thích ứng với một loại chú thích.
pub fn annot_cmd(k: AnnotKind) -> &'static str {
    match k {
        AnnotKind::Note => "comment.note",
        AnnotKind::TextBox => "comment.textbox",
        AnnotKind::Highlight => "comment.highlight",
        AnnotKind::Underline => "comment.underline",
        AnnotKind::StrikeOut => "comment.strikeout",
        AnnotKind::Pencil => "comment.pencil",
        AnnotKind::Rect => "comment.rect",
        AnnotKind::Ellipse => "comment.ellipse",
        AnnotKind::Line => "comment.line",
        AnnotKind::Arrow => "comment.arrow",
        AnnotKind::Polyline => "comment.polyline",
        AnnotKind::Polygon => "comment.polygon",
    }
}

impl App {
    /// Bấm nút công cụ chú thích (Ribbon hoặc thanh Comment): bấm lại nút đang sáng thì về công cụ
    /// Chọn; Máy chữ tự bật/tắt trong `toggle_typewriter`.
    pub(super) fn click_comment_tool(&mut self, ctx: &egui::Context, id: &str) {
        if id != "comment.typewriter" && comment_tool_on(self, id) == Some(true) {
            self.set_tool(Tool::Select);
        } else {
            self.run_cmd(ctx, id);
        }
    }

    /// Chạy lệnh theo `id`. Trả về false nếu `id` không tồn tại hoặc lệnh đang bị tắt.
    pub(super) fn run_cmd(&mut self, ctx: &egui::Context, id: &str) -> bool {
        match find(id) {
            Some(c) if (c.enabled)(self) => {
                (c.run)(self, ctx);
                true
            }
            _ => false,
        }
    }

    /// Mục menu: chữ + phím tắt căn phải, xám khi `enabled` sai; bấm thì chạy lệnh.
    pub(super) fn cmd_item(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, id: &str) -> bool {
        self.cmd_button(ui, ctx, id, None)
    }

    /// Nút/mục menu với chữ tuỳ chọn (mặc định: icon + nhãn của lệnh).
    pub(super) fn cmd_button(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        id: &str,
        text: Option<&str>,
    ) -> bool {
        let Some(c) = find(id) else { return false };
        let text = text.map(str::to_string).unwrap_or_else(|| c.menu_text());
        let enabled = (c.enabled)(self);
        let btn = egui::Button::new(text).shortcut_text(c.shortcut_text());
        let clicked = ui.add_enabled(enabled, btn).clicked();
        if clicked {
            (c.run)(self, ctx);
        }
        clicked
    }

    /// Mục menu dạng đánh dấu (checked/selected).
    pub(super) fn cmd_check(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        id: &str,
        on: bool,
    ) -> bool {
        let Some(c) = find(id) else { return false };
        let enabled = (c.enabled)(self);
        let btn = egui::Button::selectable(on, c.menu_text()).shortcut_text(c.shortcut_text());
        let clicked = ui.add_enabled(enabled, btn).clicked();
        if clicked {
            (c.run)(self, ctx);
        }
        clicked
    }

    /// Nút chọn công cụ (chữ kèm phím tắt trong ngoặc, như thanh công cụ cũ).
    pub(super) fn cmd_selectable(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        id: &str,
        on: bool,
    ) -> bool {
        let Some(c) = find(id) else { return false };
        let clicked = ui.selectable_label(on, c.full_label()).clicked();
        if clicked {
            (c.run)(self, ctx);
        }
        clicked
    }

    /// Nút icon nhỏ với tooltip "nhãn (phím tắt)".
    pub(super) fn cmd_icon_button(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        id: &str,
    ) -> bool {
        let Some(c) = find(id) else { return false };
        let enabled = (c.enabled)(self);
        let hover = match c.keys.first() {
            Some(s) => format!("{} ({})", c.label(), s.text()),
            None => c.label().to_string(),
        };
        let clicked = ui
            .add_enabled(enabled, egui::Button::new(c.icon))
            .on_hover_text(hover)
            .clicked();
        if clicked {
            (c.run)(self, ctx);
        }
        clicked
    }

    /// Phím ↑ / ↓: cuộn trang đang xem; con trỏ ở bảng thumbnails thì chuyển hẳn từng trang.
    fn key_scroll(&mut self, ctx: &egui::Context, dir: i32) {
        let over_thumbs = ctx
            .input(|i| i.pointer.hover_pos())
            .zip(self.thumb_panel_rect)
            .is_some_and(|(p, r)| r.contains(p));
        if over_thumbs {
            self.goto_rel(dir as i64);
        } else if let Some((t, _)) = cur!(self) {
            t.pending_step += dir;
        }
    }

    /// Xử lý phím tắt theo Registry. Thứ tự ưu tiên: ngữ cảnh thumbnails, rồi theo đối tượng
    /// đang chọn, rồi phím chung. Trả về true nếu đã chạy một lệnh.
    pub(super) fn dispatch_shortcuts(&mut self, ctx: &egui::Context) -> bool {
        let (cmd, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        let over_thumbs = ctx
            .input(|i| i.pointer.hover_pos())
            .zip(self.thumb_panel_rect)
            .map(|(p, r)| r.contains(p))
            .unwrap_or(false);
        let obj_sel = has_obj_sel(self);
        let applies = |pass: u8, s: Scope| match pass {
            0 => s == Scope::Thumbs && over_thumbs,
            1 => (s == Scope::ObjSel && obj_sel) || (s == Scope::NoObjSel && !obj_sel),
            _ => s == Scope::Global,
        };
        for pass in 0..3u8 {
            for c in COMMANDS {
                for s in c.keys {
                    if applies(pass, s.scope)
                        && s.matches(cmd, shift)
                        && ctx.input(|i| i.key_pressed(s.key))
                        && (c.enabled)(self)
                    {
                        (c.run)(self, ctx);
                        return true;
                    }
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Mọi icon phải có glyph trong font thật của app (Segoe UI + font mặc định egui), tránh hiện ô vuông.
    #[test]
    fn icons_have_glyphs() {
        if !std::path::Path::new("C:\\Windows\\Fonts\\segoeui.ttf").exists() {
            return; // chỉ kiểm được trên máy có Segoe UI
        }
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx);
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
            out.textures_delta.clear();
        }
        let font = egui::FontId::proportional(14.0);
        let mut missing = vec![];
        for c in COMMANDS {
            for text in [c.vi, c.en] {
                if !ctx.fonts_mut(|f| f.has_glyphs(&font, text)) {
                    missing.push(format!("{} nhãn {:?}", c.id, text));
                }
            }
        }
        let mut missing = vec![];
        let cand = "←→↑↓↔↕↺↻⇄⇔⇕▲▼◀▶►◄■□▪▫▬▭▮○●◎◇◆★☆♦♥✓✗✕×±+−≡☰⌂⊞⊟⊠⌫⌦✂⎘⏮⏭⧉⟳⟲↶↷⌕⚙⛶⤢⬉↖↗↘↙⇱✎✐✏╱╲∿~⌖⊕⊖⊗⊘¶§†‡¤※❏❐❑❒✉☐☑☒⚑⚐♪⌘⌥⎙…⋯⋮◧◨◩◪◫⬒⬓⬔⬕▤▥▦▧▨▩◐◑◒◓☾☼☀ΩΔπ∑√∞⌈⌉⇤⇥⇧⇩↵⏎⌧❮❯‹›«»⟨⟩◂▸▴▾⊿◥◤▏▕┃━┏┓╋╳⨯✱✲⁂❖◈⬡⬢";
        let ok: String = cand
            .chars()
            .filter(|c| ctx.fonts_mut(|f| f.has_glyph(&font, *c)))
            .collect();
        eprintln!("probe OK: {ok}");
        for c in COMMANDS {
            for ch in c.icon.chars() {
                if !ctx.fonts_mut(|f| f.has_glyph(&font, ch)) {
                    missing.push(format!("{} {:?} U+{:04X}", c.id, ch, ch as u32));
                }
            }
        }
        assert!(missing.is_empty(), "icon thiếu glyph: {missing:#?}");
    }

    #[test]
    fn ids_are_unique_and_labelled() {
        let mut seen = HashSet::new();
        for c in COMMANDS {
            assert!(seen.insert(c.id), "trùng id lệnh: {}", c.id);
            assert!(!c.vi.is_empty() && !c.en.is_empty(), "thiếu nhãn: {}", c.id);
            assert!(c.id.contains('.'), "id nên có dạng nhóm.tên: {}", c.id);
        }
    }

    #[test]
    fn shortcuts_do_not_conflict() {
        let all: Vec<(&str, &Sc)> = COMMANDS
            .iter()
            .flat_map(|c| c.keys.iter().map(move |s| (c.id, s)))
            .collect();
        for (i, (ia, a)) in all.iter().enumerate() {
            for (ib, b) in &all[i + 1..] {
                assert!(
                    !a.conflicts(b),
                    "trùng phím tắt: {ia} ({}) và {ib} ({})",
                    a.text(),
                    b.text()
                );
            }
        }
    }

    #[test]
    fn menu_calls_refer_to_existing_commands() {
        for (name, src) in [("menus.rs", include_str!("menus.rs"))] {
            for line in src.lines() {
                for pat in [
                    "cmd_item(",
                    "cmd_button(",
                    "cmd_check(",
                    "cmd_selectable(",
                    "cmd_icon_button(",
                    "run_cmd(",
                ] {
                    if let Some(pos) = line.find(pat) {
                        let rest = &line[pos + pat.len()..];
                        if let Some(start) = rest.find('"') {
                            let id = &rest[start + 1..];
                            let id = &id[..id.find('"').unwrap_or(0)];
                            assert!(
                                find(id).is_some(),
                                "{name}: lệnh không có trong Registry: {id}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_annotation_kind_has_a_command_with_its_key() {
        for k in AnnotKind::ALL {
            let c = find(annot_cmd(k)).expect("thiếu lệnh chú thích");
            assert_eq!(
                c.keys.first().map(|s| s.key),
                Some(super::super::annotui::kind_key(k))
            );
        }
    }
}
