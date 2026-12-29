//! Ribbon kiểu PDF-XChange (WO-5 giai đoạn B): vẽ các tab và nhóm theo `docs/ribbon-plan.md`.
//! Mọi nút gọi qua Command Registry (`commands.rs`), xám khi `enabled` sai, không chứa logic lệnh.
//!
//! Mỗi nhóm: lệnh chính là nút dọc lớn (icon vector lớn + nhãn ngắn), lệnh phụ xếp thành cột
//! 3 hàng nhỏ (icon nhỏ + nhãn rất ngắn). Mô tả đầy đủ và phím tắt nằm trong tooltip.

use super::commands::{comment_tool_on, find};
use super::i18n::tr;
use super::icons;
use super::settings::{Fit, Layout, Side, SplitDir, SyncMode};
use super::{App, FillMode, Tool};
use eframe::egui::{self, FontId, RichText, Sense, StrokeKind, Vec2};

/// Mục đặc biệt không phải lệnh: danh sách "Mở gần đây".
const RECENT: &str = "@recent";
/// Mục đặc biệt: tuỳ chọn "Nền khi xoá" (chuyển từ thanh công cụ cũ), chiếm trọn một cột.
const FILL: &str = "@fill";
#[cfg(test)]
const SPECIAL: &[&str] = &[RECENT, FILL];

struct Group {
    vi: &'static str,
    en: &'static str,
    /// lệnh chính: nút dọc lớn
    big: &'static [&'static str],
    /// lệnh phụ: cột 3 hàng nhỏ
    small: &'static [&'static str],
}

struct RTab {
    vi: &'static str,
    en: &'static str,
    groups: &'static [Group],
}

macro_rules! g {
    ($vi:literal, $en:literal, [$($b:literal),* $(,)?], [$($s:literal),* $(,)?]) => {
        Group { vi: $vi, en: $en, big: &[$($b),*], small: &[$($s),*] }
    };
}

/// Sơ đồ đã duyệt: Home, Comment, Edit, Pages, View, AI, Protect (Protect: ký số, WO-6),
/// Convert (WO-8, đặt cuối để chỉ số tab đã lưu trong `settings.ribbon_tab` không bị lệch).
#[rustfmt::skip]
static TABS: &[RTab] = &[
    RTab { vi: "Home", en: "Home", groups: &[
        g!("Tệp", "File", ["file.open", "file.save", "file.print"], ["file.new", "@recent", "file.save_as", "file.save_all", "file.close_tab"]),
        g!("Hoàn tác", "Undo", [], ["edit.undo", "edit.redo"]),
        g!("Công cụ", "Tools", ["tool.select", "tool.pan", "tool.select_text", "tool.edit_text"], ["tool.lasso"]),
        g!("Bảng nhớ", "Clipboard", ["edit.paste"], ["edit.cut", "edit.copy", "edit.paste_in_place", "edit.delete"]),
        g!("Tìm", "Find", ["find.open"], ["find.next", "find.prev"]),
        g!("Xem nhanh", "Quick view", ["view.fit_page", "view.fit_width"], ["view.zoom_in", "view.zoom_out", "view.actual_size", "layout.single", "layout.continuous"]),
    ]},
    RTab { vi: "Comment", en: "Comment", groups: &[
        g!("Đánh dấu chữ", "Text markup", ["comment.highlight"], ["comment.underline", "comment.strikeout"]),
        g!("Ghi chú", "Notes", ["comment.note", "comment.textbox", "comment.typewriter"], []),
        g!("Vẽ hình", "Drawing", ["comment.pencil"], ["comment.line", "comment.arrow", "comment.rect", "comment.ellipse", "comment.polyline", "comment.polygon"]),
        g!("Quản lý", "Manage", [], ["comment.edit_text", "comment.delete", "comment.flatten_page"]),
        g!("Hiển thị", "Show", [], ["comment.list_panel", "comment.toolbar"]),
    ]},
    RTab { vi: "Edit", en: "Edit", groups: &[
        g!("Nội dung PDF", "PDF content", ["tool.edit_text", "tool.select", "tool.snapshot"], ["edit.select_page_text", "edit.read_aloud", "tool.cut_content", "tool.erase", "redact.mark", "@fill"]),
        g!("Xoay và lật", "Rotate & flip", [], ["obj.rotate_cw", "obj.rotate_ccw", "obj.rotate_180", "obj.flip_h", "obj.flip_v"]),
        g!("Thứ tự lớp", "Arrange", [], ["obj.order_front", "obj.order_forward", "obj.order_backward", "obj.order_back"]),
        g!("Đối tượng", "Object", ["obj.properties"], ["edit.delete", "obj.flatten", "obj.flatten_page_objects"]),
        g!("Chèn", "Insert", ["tools.insert_image", "tools.signature"], []),
        g!("OCR", "OCR", ["tools.ocr"], ["ai.ocr_fix"]),
    ]},
    RTab { vi: "Pages", en: "Pages", groups: &[
        g!("Chèn / Tách", "Insert / Extract", ["page.insert_blank", "page.insert_pages", "page.extract"], ["page.replace", "page.export_images"]),
        g!("Sắp xếp", "Organize", [], ["page.cut", "page.copy", "page.paste_before", "page.paste_after", "page.duplicate", "page.delete", "page.select_all"]),
        g!("Xoay", "Rotate", [], ["page.rotate_cw", "page.rotate_ccw", "page.rotate_180"]),
        g!("Gộp", "Flatten", ["page.flatten"], []),
        g!("Điều hướng", "Navigate", [], ["nav.first", "nav.prev", "nav.next", "nav.last", "nav.goto", "nav.up", "nav.down"]),
    ]},
    RTab { vi: "View", en: "View", groups: &[
        g!("Thu phóng", "Zoom", ["view.fit_page", "view.fit_width"], ["view.zoom_in", "view.zoom_out", "view.actual_size"]),
        g!("Bố cục", "Layout", [], ["layout.single", "layout.continuous", "layout.facing", "layout.facing_continuous", "layout.cover_page"]),
        g!("Xoay khi xem", "Rotate view", [], ["view.rotate_cw", "view.rotate_ccw"]),
        g!("Hiển thị", "Display", [], ["view.rulers", "view.grid", "view.crosshair", "view.night", "view.sharp_text"]),
        g!("Chia màn hình", "Split", ["split.vertical", "split.horizontal"], ["split.toggle", "split.switch", "split.balance", "split.unsplit", "split.sync_document", "split.sync_page"]),
        g!("Bảng", "Panels", [], ["view.thumbs", "view.outline", "bookmark.add", "view.toolbar", "view.fullscreen"]),
        g!("Cửa sổ", "Window", [], ["window.move_tab", "window.open_in_other", "tab.next", "tab.prev"]),
    ]},
    RTab { vi: "AI", en: "AI", groups: &[
        g!("Trợ lý", "Assistant", ["ai.assistant", "ai.summary", "ai.keypoints"], ["ai.translate_vi", "ai.translate_en"]),
        g!("OCR", "OCR", ["ai.ocr_fix"], []),
        g!("Cấu hình", "Settings", ["ai.settings"], []),
    ]},
    RTab { vi: "Bảo vệ", en: "Protect", groups: &[
        g!("Chữ ký số", "Digital signature", ["protect.sign", "protect.verify"], []),
        g!("Bôi đen", "Redact", ["redact.mark", "redact.apply"], ["redact.clear"]),
        g!("Mật khẩu", "Password", ["protect.set_password", "protect.unlock"], []),
    ]},
    RTab { vi: "Chuyển đổi", en: "Convert", groups: &[
        g!("Văn bản", "Text", ["convert.docx", "convert.xlsx", "convert.txt", "convert.md"], []),
        g!("Ảnh", "Images", ["convert.png", "convert.jpg"], []),
        g!("Tuỳ chọn", "Options", ["convert.open"], []),
    ]},
];

/// Nhãn ngắn trên Ribbon (1–2 từ). Nhãn đầy đủ của Registry nằm trong tooltip.
#[rustfmt::skip]
fn short(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "file.open" => ("Mở", "Open"),
        "file.save" => ("Lưu", "Save"),
        "file.new" => ("Mới", "New"),
        "@recent" => ("Gần đây", "Recent"),
        "file.save_as" => ("Lưu thành", "Save As"),
        "file.print" => ("In", "Print"),
        "file.save_all" => ("Lưu hết", "Save All"),
        "file.close_tab" => ("Đóng tab", "Close"),
        "edit.undo" => ("Hoàn tác", "Undo"),
        "edit.redo" => ("Làm lại", "Redo"),
        "tool.select" => ("Chọn", "Select"),
        "tool.pan" => ("Kéo", "Pan"),
        "tool.select_text" => ("Chọn chữ", "Select Text"),
        "tool.edit_text" => ("Sửa chữ", "Edit Text"),
        "edit.read_aloud" => ("Đọc tiếng", "Read Aloud"),
        "edit.select_page_text" => ("Chọn hết chữ", "Select All"),
        "tool.lasso" => ("Lasso", "Lasso"),
        "edit.paste" => ("Dán", "Paste"),
        "edit.cut" => ("Cắt", "Cut"),
        "edit.copy" => ("Chép", "Copy"),
        "edit.paste_in_place" => ("Dán đúng chỗ", "In Place"),
        "edit.delete" => ("Xoá", "Delete"),
        "find.open" => ("Tìm", "Find"),
        "find.next" => ("Tìm tiếp", "Next"),
        "find.prev" => ("Tìm trước", "Previous"),
        "view.fit_page" => ("Vừa trang", "Fit Page"),
        "view.fit_width" => ("Vừa rộng", "Fit Width"),
        "view.zoom_in" => ("Phóng to", "Zoom In"),
        "view.zoom_out" => ("Thu nhỏ", "Zoom Out"),
        "view.actual_size" => ("100%", "Actual"),
        "layout.single" => ("Một trang", "Single"),
        "layout.continuous" => ("Liên tục", "Continuous"),
        "layout.facing" => ("Hai trang", "Facing"),
        "layout.facing_continuous" => ("Hai trang cuộn", "Facing Cont."),
        "layout.cover_page" => ("Trang bìa", "Cover Page"),
        "comment.highlight" => ("Tô sáng", "Highlight"),
        "comment.underline" => ("Gạch chân", "Underline"),
        "comment.strikeout" => ("Gạch ngang", "Strikeout"),
        "comment.note" => ("Ghi chú", "Note"),
        "comment.textbox" => ("Hộp chữ", "Text Box"),
        "comment.typewriter" => ("Máy chữ", "Typewriter"),
        "comment.pencil" => ("Bút chì", "Pencil"),
        "comment.line" => ("Đường", "Line"),
        "comment.arrow" => ("Mũi tên", "Arrow"),
        "comment.rect" => ("Chữ nhật", "Rectangle"),
        "comment.ellipse" => ("Elip", "Oval"),
        "comment.polyline" => ("Gấp khúc", "Polyline"),
        "comment.polygon" => ("Đa giác", "Polygon"),
        "comment.edit_text" => ("Sửa nội dung", "Edit Text"),
        "comment.delete" => ("Xoá", "Delete"),
        "comment.flatten_page" => ("Gộp trang", "Flatten"),
        "comment.list_panel" => ("Danh sách", "List"),
        "comment.toolbar" => ("Thanh vẽ", "Toolbar"),
        "tool.snapshot" => ("Chụp", "Snapshot"),
        "tool.cut_content" => ("Cắt vùng", "Cut Area"),
        "tool.erase" => ("Xoá vùng", "Erase"),
        "redact.mark" => ("Bôi đen", "Redact"),
        "redact.apply" => ("Áp dụng", "Apply"),
        "redact.clear" => ("Bỏ đánh dấu", "Clear Marks"),
        "obj.rotate_cw" => ("Xoay phải", "Rotate Right"),
        "obj.rotate_ccw" => ("Xoay trái", "Rotate Left"),
        "obj.rotate_180" => ("Xoay 180°", "Rotate 180°"),
        "obj.flip_h" => ("Lật ngang", "Flip H"),
        "obj.flip_v" => ("Lật dọc", "Flip V"),
        "obj.order_front" => ("Trên cùng", "To Front"),
        "obj.order_forward" => ("Lên một lớp", "Forward"),
        "obj.order_backward" => ("Xuống một lớp", "Backward"),
        "obj.order_back" => ("Dưới cùng", "To Back"),
        "obj.properties" => ("Thuộc tính", "Properties"),
        "obj.flatten" => ("Gộp vào trang", "Flatten"),
        "obj.flatten_page_objects" => ("Gộp cả trang", "Flatten Page"),
        "tools.insert_image" => ("Chèn ảnh", "Image"),
        "tools.signature" => ("Chữ ký", "Signature"),
        "protect.sign" => ("Ký số", "Sign"),
        "protect.verify" => ("Kiểm tra", "Verify"),
        "protect.set_password" => ("Đặt mật khẩu", "Password"),
        "protect.unlock" => ("Gỡ mật khẩu", "Unlock"),
        "tools.ocr" => ("OCR", "OCR"),
        "ai.ocr_fix" => ("OCR + Sửa dấu", "OCR + AI"),
        "page.insert_blank" => ("Trang trắng", "Blank Page"),
        "page.insert_pages" => ("Chèn file", "Insert"),
        "page.extract" => ("Tách", "Extract"),
        "page.replace" => ("Thay", "Replace"),
        "page.export_images" => ("Xuất ảnh", "Export"),
        "page.cut" => ("Cắt", "Cut"),
        "page.copy" => ("Chép", "Copy"),
        "page.paste_before" => ("Dán trước", "Paste Before"),
        "page.paste_after" => ("Dán sau", "Paste After"),
        "page.duplicate" => ("Nhân đôi", "Duplicate"),
        "page.delete" => ("Xoá", "Delete"),
        "page.select_all" => ("Chọn hết", "Select All"),
        "page.rotate_cw" => ("Xoay phải", "Rotate Right"),
        "page.rotate_ccw" => ("Xoay trái", "Rotate Left"),
        "page.rotate_180" => ("Xoay 180°", "Rotate 180°"),
        "page.flatten" => ("Gộp", "Flatten"),
        "nav.first" => ("Đầu", "First"),
        "nav.prev" => ("Trước", "Previous"),
        "nav.next" => ("Sau", "Next"),
        "nav.last" => ("Cuối", "Last"),
        "nav.up" => ("Cuộn lên", "Scroll Up"),
        "nav.down" => ("Cuộn xuống", "Scroll Down"),
        "nav.goto" => ("Đến trang", "Go To"),
        "view.rotate_cw" => ("Xoay phải", "Rotate Right"),
        "view.rotate_ccw" => ("Xoay trái", "Rotate Left"),
        "view.rulers" => ("Thước", "Rulers"),
        "view.grid" => ("Lưới", "Grid"),
        "view.crosshair" => ("Chữ thập", "Crosshair"),
        "view.night" => ("Ban đêm", "Night"),
        "view.sharp_text" => ("Nét chữ", "ClearType"),
        "split.vertical" => ("Chia dọc", "Vertical"),
        "split.horizontal" => ("Chia ngang", "Horizontal"),
        "split.toggle" => ("Bật/tắt", "Toggle"),
        "split.switch" => ("Chuyển khung", "Switch"),
        "split.balance" => ("Chia đều", "Balance"),
        "split.unsplit" => ("Bỏ chia", "Unsplit"),
        "split.sync_document" => ("Đồng bộ file", "Sync Doc"),
        "split.sync_page" => ("Đồng bộ trang", "Sync Page"),
        "view.thumbs" => ("Bảng trang", "Thumbnails"),
        "view.outline" => ("Mục lục", "Bookmarks"),
        "bookmark.add" => ("Dấu trang", "Bookmark"),
        "view.toolbar" => ("Thanh công cụ", "Toolbar"),
        "view.fullscreen" => ("Toàn màn hình", "Full Screen"),
        "window.move_tab" => ("Chuyển tab", "Move Tab"),
        "window.open_in_other" => ("Mở khung kia", "Open Other"),
        "tab.next" => ("Tab sau", "Next Tab"),
        "tab.prev" => ("Tab trước", "Prev Tab"),
        "ai.assistant" => ("Trợ lý AI", "Assistant"),
        "ai.summary" => ("Tóm tắt", "Summarise"),
        "ai.keypoints" => ("Ý chính", "Key Points"),
        "ai.translate_vi" => ("Dịch Việt", "To VI"),
        "ai.translate_en" => ("Dịch Anh", "To EN"),
        "ai.settings" => ("Cài đặt AI", "AI Settings"),
        "convert.docx" => ("Word", "Word"),
        "convert.xlsx" => ("Excel", "Excel"),
        "convert.txt" => ("Văn bản", "Text"),
        "convert.md" => ("Markdown", "Markdown"),
        "convert.png" => ("Ảnh PNG", "PNG"),
        "convert.jpg" => ("Ảnh JPG", "JPG"),
        "convert.open" => ("Chuyển đổi", "Convert"),
        _ => return None,
    })
}

/// Lệnh không có nút trên Ribbon: `file.exit` (trong menu Tuỳ chọn) và `edit.cancel` không cần
/// nút; hai lệnh liên kết file nằm trong menu Tuỳ chọn ở góc phải.
#[cfg(test)]
const OFF_RIBBON: &[&str] = &[
    "file.exit",
    "edit.cancel",
    "tools.default_app",
    "tools.remove_assoc",
];

/// Trạng thái "đang bật" của lệnh dạng công tắc (nút hiện sáng).
fn checked(a: &App, id: &str) -> bool {
    if let Some(on) = comment_tool_on(a, id) {
        return on;
    }
    let fit = cur_ref!(a).map(|(t, _)| t.fit).unwrap_or(Fit::None);
    let l = a.settings.layout;
    let sp = a.settings.split;
    let s = &a.settings;
    match id {
        "tool.pan" => a.tool == Tool::Pan,
        "tool.select" => a.tool == Tool::Select,
        "tool.select_text" => a.tool == Tool::SelectText,
        "tool.edit_text" => a.tool == Tool::EditText,
        "tool.snapshot" => a.tool == Tool::Snapshot,
        "tool.cut_content" => a.tool == Tool::Cut,
        "tool.erase" => a.tool == Tool::Erase,
        "redact.mark" => a.tool == Tool::Redact,
        "tool.lasso" => a.lasso,
        "view.fit_page" => fit == Fit::Page,
        "view.fit_width" => fit == Fit::Width,
        "layout.single" => l == Layout::Single,
        "layout.continuous" => l == Layout::Continuous,
        "layout.facing" => l == Layout::Facing,
        "layout.facing_continuous" => l == Layout::FacingContinuous,
        "layout.cover_page" => s.cover_page,
        "view.rulers" => s.rulers,
        "view.crosshair" => s.crosshair,
        "view.grid" => s.grid,
        "view.thumbs" => s.show_thumbs,
        "view.toolbar" => s.show_toolbar,
        "view.night" => s.night,
        "view.sharp_text" => s.sharp_text,
        "view.fullscreen" => a.fullscreen,
        "split.vertical" => sp == Some(SplitDir::Vertical),
        "split.horizontal" => sp == Some(SplitDir::Horizontal),
        "split.sync_document" => s.sync == SyncMode::Document,
        "split.sync_page" => s.sync == SyncMode::Page,
        "comment.list_panel" => s.side_shown(Side::Comments),
        "view.outline" => s.side_shown(Side::Outline),
        "comment.toolbar" => s.show_annot_bar,
        _ => false,
    }
}

const ROWS: usize = 3;
const BIG_ICON: f32 = 26.0;
const SMALL_ICON: f32 = 15.0;
const SMALL_H: f32 = 22.0;
const LABEL_PX: f32 = 12.0;
const BIG_WRAP: f32 = 66.0;

fn open_key() -> egui::Id {
    egui::Id::unique("ribbon_body_open")
}

fn label_of(id: &str) -> &'static str {
    match short(id) {
        Some((vi, en)) => tr(vi, en),
        None => find(id).map(|c| c.label()).unwrap_or(""),
    }
}

/// Tooltip: nhãn đầy đủ + phím tắt.
fn tooltip(id: &str) -> String {
    let Some(c) = find(id) else {
        return label_of(id).to_string();
    };
    match c.keys.first() {
        Some(s) => format!("{} ({})", c.label(), s.text()),
        None => c.label().to_string(),
    }
}

/// Các cột lệnh phụ: mỗi cột tối đa 3 hàng; mục `@fill` chiếm riêng một cột.
fn small_columns(items: &'static [&'static str]) -> Vec<Vec<&'static str>> {
    let mut cols: Vec<Vec<&'static str>> = vec![];
    for &id in items {
        let full = cols
            .last()
            .is_none_or(|c| c.len() >= ROWS || c.first() == Some(&FILL));
        if id == FILL || full {
            cols.push(vec![id]);
        } else if let Some(c) = cols.last_mut() {
            c.push(id);
        }
    }
    cols
}

/// Độ rộng ước lượng của một nhóm (để quyết định co lệnh phụ về chỉ icon).
fn group_width(g: &Group) -> f32 {
    let big: f32 = g
        .big
        .iter()
        .map(|id| (label_of(id).chars().count() as f32 * 6.5).clamp(40.0, BIG_WRAP) + 10.0)
        .sum();
    let small: f32 = small_columns(g.small)
        .iter()
        .map(|col| {
            if col.first() == Some(&FILL) {
                return 120.0;
            }
            col.iter()
                .map(|id| label_of(id).chars().count() as f32 * 6.8 + SMALL_ICON + 16.0)
                .fold(0.0, f32::max)
        })
        .sum();
    big + small + 18.0
}

/// Nút Ribbon tự vẽ: nền theo trạng thái, icon vector, nhãn. `big`: icon trên, nhãn dưới.
fn ribbon_button(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    on: bool,
    enabled: bool,
    big: bool,
    show_label: bool,
) -> egui::Response {
    let icon = icons::for_command(id);
    let font = FontId::proportional(LABEL_PX);
    let text_col = if enabled {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let pad = 4.0;
    let galley = if show_label {
        let wrap = if big { BIG_WRAP } else { f32::INFINITY };
        Some(ui.painter().layout(label.to_string(), font, text_col, wrap))
    } else {
        None
    };
    let size = if big {
        let tw = galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
        let th = galley.as_ref().map(|g| g.size().y).unwrap_or(0.0);
        Vec2::new(
            tw.max(BIG_ICON + 8.0) + 2.0 * pad,
            BIG_ICON + th + 3.0 * pad,
        )
    } else {
        let tw = galley.as_ref().map(|g| g.size().x + 5.0).unwrap_or(0.0);
        Vec2::new(SMALL_ICON + tw + 2.0 * pad, SMALL_H)
    };
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let vis = if enabled {
            ui.style().interact_selectable(&resp, on)
        } else {
            ui.visuals().widgets.noninteractive
        };
        if on || (enabled && resp.hovered()) {
            ui.painter().rect(
                rect,
                vis.corner_radius,
                vis.weak_bg_fill,
                vis.bg_stroke,
                StrokeKind::Inside,
            );
        }
        let icol = if enabled {
            vis.fg_stroke.color
        } else {
            ui.visuals().weak_text_color()
        };
        let bg = if on {
            vis.weak_bg_fill
        } else {
            ui.visuals().panel_fill
        };
        if big {
            let ir = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, rect.top() + pad + BIG_ICON / 2.0),
                Vec2::splat(BIG_ICON),
            );
            if let Some(ic) = icon {
                icons::paint(ui.painter(), ir, ic, icol, bg);
            }
            if let Some(g) = galley {
                let pos = egui::pos2(rect.center().x - g.size().x / 2.0, ir.bottom() + pad);
                ui.painter().galley(pos, g, text_col);
            }
        } else {
            let ir = egui::Rect::from_min_size(
                egui::pos2(rect.left() + pad, rect.center().y - SMALL_ICON / 2.0),
                Vec2::splat(SMALL_ICON),
            );
            if let Some(ic) = icon {
                icons::paint(ui.painter(), ir, ic, icol, bg);
            }
            if let Some(g) = galley {
                let pos = egui::pos2(ir.right() + 5.0, rect.center().y - g.size().y / 2.0);
                ui.painter().galley(pos, g, text_col);
            }
        }
    }
    resp
}

impl App {
    /// Vẽ Ribbon: hàng tên tab (kèm menu Tuỳ chọn, Cửa sổ, Trợ giúp, ngôn ngữ, ghim) và thân Ribbon.
    ///
    /// Ghim (`ribbon_pinned`): thân luôn hiện. Thu gọn: bấm tên tab để xổ tạm; bấm lại tên tab,
    /// bấm ra ngoài vùng Ribbon hoặc chạy xong một lệnh thì ẩn lại.
    pub(super) fn ribbon_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.settings.ribbon_tab >= TABS.len() {
            self.settings.ribbon_tab = 0;
        }
        let mut pinned = self.settings.ribbon_pinned;
        let mut open = pinned
            || ctx
                .data(|d| d.get_temp::<bool>(open_key()))
                .unwrap_or(false);

        ui.horizontal(|ui| {
            for (i, t) in TABS.iter().enumerate() {
                let on = i == self.settings.ribbon_tab && open;
                let r = ui.selectable_label(on, RichText::new(tr(t.vi, t.en)).strong());
                if r.double_clicked() {
                    // đổi ghim / thu gọn ngay lập tức
                    pinned = !pinned;
                    open = pinned;
                    self.settings.ribbon_tab = i;
                } else if r.clicked() {
                    open = pinned || !open || i != self.settings.ribbon_tab;
                    self.settings.ribbon_tab = i;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (label, tip) = if pinned {
                    (
                        tr("▲ Thu gọn", "▲ Collapse"),
                        tr(
                            "Thu gọn Ribbon: chỉ xổ ra khi bấm tên tab.",
                            "Collapse the Ribbon: it opens only when a tab is clicked.",
                        ),
                    )
                } else {
                    (
                        tr("● Ghim", "● Pin"),
                        tr("Ghim Ribbon luôn mở.", "Pin the Ribbon open."),
                    )
                };
                if ui.button(label).on_hover_text(tip).clicked() {
                    pinned = !pinned;
                    open = pinned;
                }
                self.lang_menu(ui);
                ui.menu_button(tr("Trợ giúp", "Help"), |ui| self.help_menu(ui));
                ui.menu_button(tr("Cửa sổ", "Window"), |ui| self.window_menu(ui, ctx));
                ui.menu_button(tr("Tuỳ chọn", "Options"), |ui| {
                    self.ribbon_options_menu(ui, ctx)
                });
            });
        });

        if open {
            ui.separator();
            let tab = &TABS[self.settings.ribbon_tab];
            let need: f32 = tab.groups.iter().map(group_width).sum();
            let compact = need > ui.available_width();
            let mut used = false;
            egui::ScrollArea::horizontal()
                .id_salt("ribbon_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        for (gi, g) in tab.groups.iter().enumerate() {
                            if gi > 0 {
                                ui.separator();
                            }
                            used |= self.ribbon_group(ui, ctx, g, compact);
                        }
                    });
                });
            if used && !pinned {
                open = false;
            }
        }

        // thu gọn: bấm ra ngoài vùng Ribbon thì ẩn
        if open && !pinned {
            let area = ui.min_rect();
            let outside = ctx.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| !area.contains(p))
            });
            if outside {
                open = false;
            }
        }

        self.settings.ribbon_pinned = pinned;
        ctx.data_mut(|d| d.insert_temp(open_key(), open));
    }

    /// Một nhóm: hàng nút lớn + các cột nút nhỏ, tên nhóm ở dưới. Trả về true nếu đã chạy lệnh.
    fn ribbon_group(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        g: &Group,
        compact: bool,
    ) -> bool {
        let mut used = false;
        ui.vertical(|ui| {
            let row = ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(2.0, 1.0);
                for id in g.big {
                    used |= self.ribbon_item(ui, ctx, id, true, true);
                }
                for col in small_columns(g.small) {
                    ui.vertical(|ui| {
                        for id in col {
                            used |= self.ribbon_item(ui, ctx, id, false, !compact);
                        }
                    });
                }
            });
            // tên nhóm căn giữa theo đúng bề rộng các nút (không dùng `vertical_centered`,
            // vì nó chiếm hết bề rộng còn lại và đẩy các nhóm sau ra ngoài màn hình)
            let col = ui.visuals().weak_text_color();
            let galley = ui.painter().layout_no_wrap(
                tr(g.vi, g.en).to_string(),
                FontId::proportional(10.5),
                col,
            );
            let w = row.response.rect.width().max(galley.size().x);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, galley.size().y), Sense::hover());
            let pos = egui::pos2(rect.center().x - galley.size().x / 2.0, rect.top());
            ui.painter().galley(pos, galley, col);
        });
        used
    }

    fn ribbon_item(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        id: &str,
        big: bool,
        show_label: bool,
    ) -> bool {
        if id == FILL {
            self.fill_options(ui);
            return false;
        }
        if id == RECENT {
            let r = ribbon_button(ui, id, label_of(id), false, true, big, show_label)
                .on_hover_text(tr("Mở gần đây", "Open recent"));
            egui::Popup::menu(&r)
                .id(egui::Id::unique("ribbon_recent"))
                .show(|ui| self.recent_menu(ui));
            return false;
        }
        let Some(c) = find(id) else { return false };
        let enabled = (c.enabled)(self);
        let on = checked(self, id);
        let tip = tooltip(id);
        let r = ribbon_button(ui, id, label_of(id), on, enabled, big, show_label)
            .on_hover_text(&tip)
            .on_disabled_hover_text(tip);
        if r.clicked() {
            if comment_tool_on(self, id).is_some() {
                // cùng hành vi với thanh Comment: bấm lại công cụ đang sáng thì về công cụ Chọn
                self.click_comment_tool(ctx, id);
            } else {
                (c.run)(self, ctx);
            }
            return true;
        }
        false
    }

    /// Nền khi xoá: Trắng / Màu giấy / Tuỳ chọn (như thanh công cụ cũ), xếp dọc trong một cột.
    fn fill_options(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(tr("Nền khi xoá", "Erase fill")).small());
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.fill_mode, FillMode::White, tr("Trắng", "White"));
            ui.selectable_value(
                &mut self.fill_mode,
                FillMode::Paper,
                tr("Màu giấy", "Paper"),
            );
        });
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.fill_mode,
                FillMode::Custom,
                tr("Tuỳ chọn", "Custom"),
            );
            if self.fill_mode == FillMode::Custom {
                ui.color_edit_button_srgba(&mut self.fill_custom);
            }
        });
    }

    /// Menu Tuỳ chọn ở góc phải Ribbon: tuỳ chọn không có nút riêng và các lệnh liên kết file.
    fn ribbon_options_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.cmd_item(ui, ctx, "tools.default_app");
        self.cmd_item(ui, ctx, "tools.remove_assoc");
        ui.separator();
        ui.checkbox(
            &mut self.settings.restore_session,
            tr("Mở lại các file khi khởi động", "Reopen files on startup"),
        );
        ui.checkbox(
            &mut self.settings.tabs_multiline,
            tr(
                "Thanh tab nhiều dòng (tắt: thu ngắn tên tab phụ)",
                "Multi-row tab bar (off: shorten other tab names)",
            ),
        );
        ui.horizontal(|ui| {
            ui.label(tr("Tác giả:", "Author:"));
            ui.add(egui::TextEdit::singleline(&mut self.settings.author).desired_width(140.0));
        });
        ui.separator();
        ui.checkbox(
            &mut self.settings.ribbon,
            tr(
                "Giao diện Ribbon (tắt: menu cổ điển)",
                "Ribbon interface (off: classic menu)",
            ),
        );
        ui.separator();
        self.cmd_item(ui, ctx, "file.exit");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::commands::COMMANDS;

    fn all_ids() -> impl Iterator<Item = &'static str> {
        TABS.iter().flat_map(|t| {
            t.groups
                .iter()
                .flat_map(|g| g.big.iter().chain(g.small.iter()).copied())
        })
    }

    #[test]
    fn ribbon_ids_exist_and_have_short_label_and_icon() {
        for id in all_ids() {
            assert!(
                SPECIAL.contains(&id) || find(id).is_some(),
                "Ribbon dùng lệnh không có trong Registry: {id}"
            );
            if id != FILL {
                assert!(short(id).is_some(), "thiếu nhãn ngắn: {id}");
                assert!(icons::for_command(id).is_some(), "thiếu icon vector: {id}");
            }
        }
    }

    #[test]
    fn short_labels_are_short() {
        for id in all_ids() {
            if let Some((vi, en)) = short(id) {
                assert!(
                    vi.split_whitespace().filter(|w| *w != "+").count() <= 3
                        && en.split_whitespace().filter(|w| *w != "+").count() <= 2,
                    "nhãn quá dài: {id}"
                );
            }
        }
    }

    #[test]
    fn no_command_is_lost() {
        let ids: Vec<_> = all_ids().collect();
        for c in COMMANDS {
            assert!(
                ids.contains(&c.id) || OFF_RIBBON.contains(&c.id),
                "lệnh {} không có nút trên Ribbon",
                c.id
            );
        }
    }

    #[test]
    fn tabs_follow_approved_plan() {
        let names: Vec<_> = TABS.iter().map(|t| t.en).collect();
        assert_eq!(
            names,
            [
                "Home", "Comment", "Edit", "Pages", "View", "AI", "Protect", "Convert"
            ]
        );
    }

    #[test]
    fn small_columns_have_at_most_three_rows() {
        for t in TABS {
            for g in t.groups {
                for col in small_columns(g.small) {
                    assert!(!col.is_empty() && col.len() <= ROWS);
                }
            }
        }
    }
}
