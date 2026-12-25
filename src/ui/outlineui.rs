//! Khung Mục lục (bookmark) ở bảng bên trái: xem cây, bấm để tới trang, thêm / đổi tên / sắp xếp / xoá.

use super::i18n::tr;
use super::settings::Side;
use super::textsel::{one_line, open_link};
use super::util::ensure_cjk;
use super::{App, Tool};
use eframe::egui::{self, Align, Key, Layout, RichText};
use pdfedit::engine::outline::{
    Bookmark, BookmarkMove, BookmarkPath, BookmarkTarget, DestView, bookmark_mut, insert_bookmark,
    move_bookmark, remove_bookmark,
};

/// Trạng thái khung mục lục, của tài liệu `doc`.
#[derive(Default)]
pub struct OutlineUi {
    doc: u64,
    sel: Option<BookmarkPath>,
    /// đang gõ tên mới
    rename: Option<(BookmarkPath, String)>,
    focus: bool,
    /// cuộn khung tới mục đang chọn
    reveal: bool,
}

/// Một dòng đang hiện trong cây.
struct Row {
    path: BookmarkPath,
    title: String,
    page: Option<usize>,
    parent: bool,
    open: bool,
    /// bấm vào có tác dụng
    live: bool,
}

fn rows(items: &[Bookmark], path: &mut BookmarkPath, out: &mut Vec<Row>) {
    for (i, b) in items.iter().enumerate() {
        path.push(i);
        out.push(Row {
            path: path.clone(),
            title: b.title.clone(),
            page: b.page(),
            parent: !b.children.is_empty(),
            open: b.open,
            live: matches!(
                b.target,
                BookmarkTarget::Page { .. } | BookmarkTarget::Uri(_)
            ),
        });
        if b.open {
            rows(&b.children, path, out);
        }
        path.pop();
    }
}

/// Dòng ứng với trang đang xem: mục có trang lớn nhất mà không vượt quá `page`.
fn current_row(rows: &[Row], page: usize) -> Option<usize> {
    rows.iter()
        .enumerate()
        .filter_map(|(i, r)| Some((r.page.filter(|p| *p <= page)?, i)))
        .max()
        .map(|(_, i)| i)
}

#[derive(Clone)]
enum Act {
    Go(BookmarkPath),
    Open(BookmarkPath, bool),
    OpenAll(bool),
    Rename(BookmarkPath),
    Commit(BookmarkPath, String),
    Cancel,
    Add,
    Delete(BookmarkPath),
    Move(BookmarkPath, BookmarkMove),
    /// đặt đích thành trang đang xem
    Retarget(BookmarkPath),
}

impl App {
    /// Tài liệu có mật khẩu thì không ghi lại được mục lục: báo và trả về false.
    fn outline_editable(&mut self) -> bool {
        let locked = cur_ref!(self).is_some_and(|(_, d)| d.ed.encrypted);
        if locked {
            self.status = tr(
                "Tài liệu có mật khẩu: hãy gỡ mật khẩu rồi mới sửa mục lục.",
                "This document is password protected: remove the password before editing bookmarks.",
            )
            .into();
        }
        !locked
    }

    /// Thêm dấu trang tại chữ đang chọn, hoặc tại trang đang xem; mở khung mục lục để gõ tên.
    pub(super) fn add_bookmark(&mut self) {
        if !self.outline_editable() {
            return;
        }
        let picked = if self.tool == Tool::SelectText {
            self.selected_text().map(|s| one_line(&s, 120))
        } else {
            None
        };
        let Some((t, d)) = cur_ref!(self) else { return };
        let doc = d.id;
        let at = t
            .tsel
            .as_ref()
            .filter(|_| picked.is_some())
            .and_then(|s| s.start_rect(&d.ed));
        let (page, view) = match at {
            // chừa một chút phía trên dòng chữ
            Some((p, r)) => (p, DestView::at(0.0, r.y1 + 6.0)),
            None => (t.page, DestView::default()),
        };
        let named = picked.is_some();
        let title = picked.unwrap_or_else(|| format!("{} {}", tr("Trang", "Page"), page + 1));
        let mut items = d.ed.outline().to_vec();
        let after = self
            .outline_ui
            .sel
            .clone()
            .filter(|_| self.outline_ui.doc == doc);
        let path = insert_bookmark(
            &mut items,
            after.as_deref(),
            Bookmark::new(&title, page, view),
        );
        if let Some((_, d)) = cur!(self) {
            d.ed.set_outline(items);
        }
        self.settings.show_side(Side::Outline);
        self.outline_ui = OutlineUi {
            doc,
            sel: Some(path.clone()),
            rename: (!named).then_some((path, title)),
            focus: !named,
            reveal: true,
        };
        self.status = tr("Đã thêm dấu trang.", "Bookmark added.").into();
    }

    pub(super) fn outline_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some((tab, doc)) = cur_ref!(self) else {
            ui.label(tr("Chưa mở tài liệu.", "No document open."));
            return;
        };
        if self.outline_ui.doc != doc.id {
            self.outline_ui = OutlineUi {
                doc: doc.id,
                ..Default::default()
            };
        }
        let mut list = vec![];
        rows(doc.ed.outline(), &mut vec![], &mut list);
        let locked = doc.ed.encrypted;
        let cur = current_row(&list, tab.page);
        let tab_id = tab.id;
        let st = &mut self.outline_ui;
        // hoàn tác / xoá có thể làm mục đang chọn biến mất
        let exists = |p: &BookmarkPath| list.iter().any(|r| r.path == *p);
        st.sel = st.sel.take().filter(exists);
        st.rename = st.rename.take().filter(|(p, _)| exists(p));

        let mut act: Option<Act> = None;
        let sel = st.sel.clone();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!locked, |ui| {
                if ui
                    .small_button("+")
                    .on_hover_text(tr(
                        "Thêm dấu trang tại trang đang xem (Ctrl+B)",
                        "Bookmark the current page (Ctrl+B)",
                    ))
                    .clicked()
                {
                    act = Some(Act::Add);
                }
                for (icon, how, vi, en) in [
                    ("⬆", BookmarkMove::Up, "Đưa lên", "Move up"),
                    ("⬇", BookmarkMove::Down, "Đưa xuống", "Move down"),
                    (
                        "➡",
                        BookmarkMove::In,
                        "Thành mục con của mục trên",
                        "Make a child of the item above",
                    ),
                    (
                        "⬅",
                        BookmarkMove::Out,
                        "Ra ngoài một cấp",
                        "Move out one level",
                    ),
                ] {
                    let r = ui
                        .add_enabled(sel.is_some(), egui::Button::new(icon).small())
                        .on_hover_text(tr(vi, en));
                    if let (true, Some(p)) = (r.clicked(), &sel) {
                        act = Some(Act::Move(p.clone(), how));
                    }
                }
                let r = ui
                    .add_enabled(sel.is_some(), egui::Button::new("🗑").small())
                    .on_hover_text(tr("Xoá mục (kèm mục con)", "Delete item (with children)"));
                if let (true, Some(p)) = (r.clicked(), &sel) {
                    act = Some(Act::Delete(p.clone()));
                }
            });
            if ui
                .small_button("⊞")
                .on_hover_text(tr("Mở hết", "Expand all"))
                .clicked()
            {
                act = Some(Act::OpenAll(true));
            }
            if ui
                .small_button("⊟")
                .on_hover_text(tr("Thu hết", "Collapse all"))
                .clicked()
            {
                act = Some(Act::OpenAll(false));
            }
        });
        ui.separator();
        if locked {
            ui.weak(tr(
                "Tài liệu có mật khẩu: chỉ xem được mục lục.",
                "Password protected: bookmarks are read-only.",
            ));
        }
        if list.is_empty() {
            ui.weak(tr(
                "Tài liệu chưa có mục lục. Bấm + để đánh dấu trang đang xem, hoặc bôi đen một tiêu đề rồi nhấn Ctrl+B.",
                "No bookmarks yet. Press + to bookmark the current page, or select a heading and press Ctrl+B.",
            ));
        }

        let row_h = ui.spacing().interact_size.y;
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("outline", tab_id))
            .auto_shrink([false, false]);
        if std::mem::take(&mut st.reveal)
            && let Some(i) = list.iter().position(|r| Some(&r.path) == sel.as_ref())
        {
            let y = i as f32 * (row_h + ui.spacing().item_spacing.y);
            area = area.vertical_scroll_offset((y - ui.available_height() * 0.4).max(0.0));
        }
        area.show_rows(ui, row_h, list.len(), |ui, range| {
            for i in range {
                let r = &list[i];
                ensure_cjk(ctx, &r.title);
                ui.push_id(i, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), row_h),
                        Layout::left_to_right(Align::Center),
                        |ui| row_ui(ui, r, st, cur == Some(i), locked, &mut act),
                    );
                });
            }
        });
        if let Some(a) = act {
            self.outline_act(ctx, a);
        }
    }

    fn outline_act(&mut self, ctx: &egui::Context, act: Act) {
        let edits = !matches!(
            act,
            Act::Go(_) | Act::Open(..) | Act::OpenAll(_) | Act::Cancel
        );
        if edits && !self.outline_editable() {
            return;
        }
        if let Act::Add = act {
            self.add_bookmark();
            return;
        }
        let Some((t, d)) = cur!(self) else { return };
        let st = &mut self.outline_ui;
        let mut items = d.ed.outline().to_vec();
        match act {
            Act::Add => {}
            Act::Go(p) => {
                let target = bookmark_mut(&mut items, &p).map(|b| b.target.clone());
                st.sel = Some(p);
                match target {
                    Some(BookmarkTarget::Page { page, view }) => {
                        t.goto(page, d.ed.page_count());
                        t.pending_top = view.top().map(|y| (page, view.p[0].unwrap_or(0.0), y));
                    }
                    Some(BookmarkTarget::Uri(u)) => open_link(ctx, &u),
                    _ => {
                        self.status = tr(
                            "Mục này không trỏ tới trang nào. Bấm phải → \"Trỏ tới trang đang xem\" để gắn lại.",
                            "This bookmark has no page. Right-click → \"Point to current page\" to fix it.",
                        )
                        .into();
                    }
                }
            }
            Act::Open(p, open) => d.ed.set_bookmark_open(&p, open),
            Act::OpenAll(open) => d.ed.open_all_bookmarks(open),
            Act::Rename(p) => {
                if let Some(b) = bookmark_mut(&mut items, &p) {
                    st.sel = Some(p.clone());
                    st.rename = Some((p, b.title.clone()));
                    st.focus = true;
                }
            }
            Act::Cancel => st.rename = None,
            Act::Commit(p, name) => {
                st.rename = None;
                let name = one_line(&name, 500);
                if let Some(b) = bookmark_mut(&mut items, &p)
                    && !name.is_empty()
                    && b.title != name
                {
                    b.title = name;
                    d.ed.set_outline(items);
                }
            }
            Act::Delete(p) => {
                if remove_bookmark(&mut items, &p).is_some() {
                    d.ed.set_outline(items);
                    st.sel = None;
                    st.rename = None;
                }
            }
            Act::Move(p, how) => {
                if let Some(to) = move_bookmark(&mut items, &p, how) {
                    d.ed.set_outline(items);
                    st.sel = Some(to);
                    st.rename = None;
                }
            }
            Act::Retarget(p) => {
                if let Some(b) = bookmark_mut(&mut items, &p) {
                    b.target = BookmarkTarget::Page {
                        page: t.page,
                        view: DestView::default(),
                    };
                    d.ed.set_outline(items);
                }
            }
        }
    }
}

fn row_ui(
    ui: &mut egui::Ui,
    r: &Row,
    st: &mut OutlineUi,
    current: bool,
    locked: bool,
    act: &mut Option<Act>,
) {
    // cây quá sâu thì thôi thụt lề, để còn chỗ cho chữ
    ui.add_space((r.path.len() - 1).min(12) as f32 * 14.0);
    let icon = match (r.parent, r.open) {
        (false, _) => " ",
        (true, true) => "⏷",
        (true, false) => "⏵",
    };
    let b = egui::Button::new(icon)
        .frame(false)
        .min_size(egui::vec2(14.0, 0.0));
    if ui.add_enabled(r.parent, b).clicked() {
        *act = Some(Act::Open(r.path.clone(), !r.open));
    }
    if let Some((p, name)) = &mut st.rename
        && *p == r.path
    {
        let e = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
        if std::mem::take(&mut st.focus) {
            e.request_focus();
        } else if e.lost_focus() || !e.has_focus() {
            *act = Some(if ui.input(|i| i.key_pressed(Key::Escape)) {
                Act::Cancel
            } else {
                Act::Commit(p.clone(), name.clone())
            });
        }
        return;
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if let Some(p) = r.page {
            ui.label(RichText::new((p + 1).to_string()).weak().small());
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let mut text = RichText::new(&r.title);
            if current {
                text = text.strong();
            }
            if !r.live {
                text = text.weak();
            }
            let on = st.sel.as_ref() == Some(&r.path);
            let resp = ui.add(egui::Button::selectable(on, text).truncate());
            if resp.double_clicked() && !locked {
                *act = Some(Act::Rename(r.path.clone()));
            } else if resp.clicked() {
                *act = Some(Act::Go(r.path.clone()));
            }
            resp.context_menu(|ui| {
                let mut item = |ui: &mut egui::Ui, on: bool, text: &str, a: Act| {
                    if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                        *act = Some(a);
                        ui.close();
                    }
                };
                let p = || r.path.clone();
                item(ui, r.live, tr("Đi tới", "Go to"), Act::Go(p()));
                ui.separator();
                item(ui, !locked, tr("Đổi tên", "Rename"), Act::Rename(p()));
                item(
                    ui,
                    !locked,
                    tr("Trỏ tới trang đang xem", "Point to current page"),
                    Act::Retarget(p()),
                );
                ui.separator();
                for (how, vi, en) in [
                    (BookmarkMove::Up, "Đưa lên", "Move up"),
                    (BookmarkMove::Down, "Đưa xuống", "Move down"),
                    (
                        BookmarkMove::In,
                        "Thành mục con của mục trên",
                        "Make a child of the item above",
                    ),
                    (BookmarkMove::Out, "Ra ngoài một cấp", "Move out one level"),
                ] {
                    item(ui, !locked, tr(vi, en), Act::Move(p(), how));
                }
                ui.separator();
                item(
                    ui,
                    !locked,
                    tr("Xoá (kèm mục con)", "Delete (with children)"),
                    Act::Delete(p()),
                );
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dong_hien_va_muc_hien_tai() {
        let b = |t: &str, p| Bookmark::new(t, p, DestView::default());
        let mut a = b("a", 0);
        a.children = vec![b("a1", 2), b("a2", 5)];
        let mut v = vec![a, b("c", 7)];
        let list = |v: &[Bookmark]| {
            let mut out = vec![];
            rows(v, &mut vec![], &mut out);
            out
        };
        let l = list(&v);
        assert_eq!(l.len(), 4);
        assert_eq!(l[2].path, [0, 1]);
        assert_eq!(current_row(&l, 6), Some(2));
        assert_eq!(current_row(&l, 0), Some(0));
        v[0].open = false;
        let l = list(&v);
        assert_eq!(l.len(), 2);
        assert_eq!(current_row(&l, 6), Some(0));
        assert_eq!(current_row(&[], 6), None);
    }
}
