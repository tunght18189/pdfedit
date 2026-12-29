//! Thanh Find (Ctrl+F): tìm chữ trong tài liệu đang xem, tô sáng kết quả, danh sách kết quả ở panel bên.
//!
//! Trạng thái tìm gắn theo từng tab (`Tab::find`). Lõi tìm kiếm ở `pdfedit::engine::search`; ở đây chỉ
//! gọi `SearchJob::step` theo lát ~8 ms mỗi khung hình trên luồng giao diện (PDFium không dùng đa luồng).
//! Job bị bỏ khi đổi từ khoá / tuỳ chọn, tài liệu bị sửa, chuyển tab, đóng thanh Find hoặc đóng tab.

use super::App;
use super::i18n::tr;
use super::settings::Layout;
use super::tab::{Tab, compute_layout, d2s, view_geom};
use eframe::egui::{self, Color32, Key, Painter, Pos2, Rect, Stroke, StrokeKind};
use pdfedit::engine::{Editor, SearchHit, SearchJob, SearchOpts};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Thời gian tối đa cho một lát tìm mỗi khung hình.
const SLICE: Duration = Duration::from_millis(8);

/// Trạng thái tìm của một tab.
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub opts: SearchOpts,
    pub hits: Vec<SearchHit>,
    /// kết quả hiện tại (chỉ số trong `hits`)
    pub cur: Option<usize>,
    job: Option<SearchJob>,
    cancel: Arc<AtomicBool>,
    /// (từ khoá, tuỳ chọn, phiên bản tài liệu) của lần tìm đang chạy / đã xong
    stamp: Option<(String, SearchOpts, u64)>,
    /// trang đang xem lúc bắt đầu tìm: kết quả đầu tiên được chọn từ trang này trở đi
    anchor_page: usize,
    /// đã tìm hết tài liệu
    pub done: bool,
    /// trang scan chưa có lớp chữ (không tìm được trong đó)
    pub no_text: Vec<usize>,
    /// đòi đặt con trỏ vào ô nhập
    focus: bool,
    /// cần cuộn tới kết quả hiện tại
    jump: bool,
    /// lần nhảy này sang trang khác: luôn cuộn lại
    jump_new_page: bool,
}

impl Default for FindState {
    fn default() -> Self {
        FindState {
            open: false,
            query: String::new(),
            opts: SearchOpts::default(),
            hits: vec![],
            cur: None,
            job: None,
            cancel: Arc::new(AtomicBool::new(false)),
            stamp: None,
            anchor_page: 0,
            done: false,
            no_text: vec![],
            focus: false,
            jump: false,
            jump_new_page: false,
        }
    }
}

impl FindState {
    /// Huỷ job đang chạy và xoá kết quả (giữ từ khoá và tuỳ chọn).
    pub fn reset_results(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.job = None;
        self.hits.clear();
        self.cur = None;
        self.no_text.clear();
        self.done = false;
        self.stamp = None;
        self.jump = false;
    }

    pub fn running(&self) -> bool {
        self.job.is_some()
    }
}

/// Chọn kết quả `k`: đặt trang hiện tại và yêu cầu cuộn tới.
fn select_hit(tab: &mut Tab, k: usize) {
    let Some(page) = tab.find.hits.get(k).map(|h| h.page) else {
        return;
    };
    tab.find.jump_new_page = tab.page != page;
    tab.find.cur = Some(k);
    tab.find.jump = true;
    tab.page = page;
    tab.thumb_sel = [page].into();
    tab.thumb_anchor = page;
}

fn move_cur(tab: &mut Tab, forward: bool) {
    let n = tab.find.hits.len();
    if n == 0 {
        return;
    }
    let k = match tab.find.cur {
        Some(c) if forward => (c + 1) % n,
        Some(c) => (c + n - 1) % n,
        None if forward => 0,
        None => n - 1,
    };
    select_hit(tab, k);
}

/// Cuộn khung xem tới kết quả hiện tại (gọi từ `page_view` trước khi dựng vùng cuộn).
pub fn apply_jump(
    tab: &mut Tab,
    ed: &Editor,
    sizes: &[(f32, f32)],
    layout: Layout,
    cover: bool,
    view: Rect,
) {
    if !tab.find.jump {
        return;
    }
    tab.find.jump = false;
    let Some(h) = tab.find.cur.and_then(|c| tab.find.hits.get(c)) else {
        return;
    };
    let (page, first) = (h.page, h.rects.first().copied());
    let Some(first) = first else { return };
    let (rects, _) = compute_layout(sizes, tab.zoom, layout, page, cover);
    let (Some(Some(pr)), Ok(g)) = (rects.get(page), view_geom(ed, page, tab.view_rot)) else {
        return;
    };
    let d = first.transform(&g.to_disp);
    let z = tab.zoom;
    let (x0, x1) = (pr.left() + d.x0 * z, pr.left() + d.x1 * z);
    let (y0, y1) = (pr.top() + d.y0 * z, pr.top() + d.y1 * z);
    let mut sc = tab.scroll;
    let pad = 30.0;
    if tab.find.jump_new_page || y0 < sc.y + pad || y1 > sc.y + view.height() - pad {
        sc.y = y0 - view.height() * 0.35;
    }
    if tab.find.jump_new_page || x0 < sc.x + pad || x1 > sc.x + view.width() - pad {
        sc.x = (x0 + x1) / 2.0 - view.width() / 2.0;
    }
    tab.scroll = sc.max(egui::Vec2::ZERO);
    tab.scroll_set = true;
}

/// Tô sáng các kết quả trên trang `page` (khung trang trên màn hình `r`, zoom `zoom`).
/// Toạ độ trang -> toạ độ hiển thị bằng `to_disp` nên đúng cả trang xoay / xoay khi xem.
pub fn paint_hits(
    painter: &Painter,
    f: &FindState,
    ed: &Editor,
    page: usize,
    r: Rect,
    zoom: f32,
    rot: u8,
) {
    if !f.open || f.hits.is_empty() {
        return;
    }
    // `hits` được thêm theo thứ tự trang
    let lo = f.hits.partition_point(|h| h.page < page);
    let hi = f.hits.partition_point(|h| h.page <= page);
    if lo == hi {
        return;
    }
    let Ok(g) = view_geom(ed, page, rot) else {
        return;
    };
    let normal = Color32::from_rgba_unmultiplied(255, 220, 0, 90);
    let current = Color32::from_rgba_unmultiplied(255, 120, 0, 150);
    for k in lo..hi {
        let is_cur = f.cur == Some(k);
        for rc in &f.hits[k].rects {
            let d = rc.transform(&g.to_disp);
            let sr = Rect::from_min_max(
                d2s(r, zoom, Pos2::new(d.x0, d.y0)),
                d2s(r, zoom, Pos2::new(d.x1, d.y1)),
            )
            .expand(1.0);
            if is_cur {
                painter.rect_filled(sr, 2.0, current);
                painter.rect_stroke(
                    sr,
                    2.0,
                    Stroke::new(1.5, Color32::from_rgb(220, 90, 0)),
                    StrokeKind::Outside,
                );
            } else {
                painter.rect_filled(sr, 1.0, normal);
            }
        }
    }
}

impl App {
    /// Phím tắt của Find. Trả về true nếu đã xử lý (các phím tắt khác bỏ qua khung hình này).
    /// Chạy cả khi ô nhập đang có con trỏ, để F3 / Shift+F3 / Ctrl+F dùng được lúc đang gõ.
    pub(super) fn find_shortcuts(&mut self, ctx: &egui::Context) -> bool {
        if !self.has_doc() {
            return false;
        }
        let (cmd, shift, ctrl_f, f3) = ctx.input(|i| {
            (
                i.modifiers.command,
                i.modifiers.shift,
                i.key_pressed(Key::F),
                i.key_pressed(Key::F3),
            )
        });
        if cmd && !shift && ctrl_f {
            self.find_open();
            return true;
        }
        if f3 && !cmd {
            let open = cur_ref!(self).map(|(t, _)| t.find.open).unwrap_or(false);
            if open {
                self.find_move(!shift);
            } else {
                self.find_open();
            }
            return true;
        }
        false
    }

    /// Mở thanh Find ở tab hiện tại và đặt con trỏ vào ô nhập.
    pub(super) fn find_open(&mut self) {
        if let Some((t, _)) = cur!(self) {
            t.find.open = true;
            t.find.focus = true;
        }
    }

    pub(super) fn find_close(&mut self) {
        if let Some((t, _)) = cur!(self) {
            t.find.open = false;
            t.find.reset_results();
        }
    }

    pub(super) fn find_move(&mut self, forward: bool) {
        if let Some((t, _)) = cur!(self) {
            move_cur(t, forward);
        }
    }

    /// Mỗi khung hình: phát hiện đổi tab, đổi từ khoá / tuỳ chọn / tài liệu, rồi chạy một lát tìm.
    pub(super) fn find_tick(&mut self, ctx: &egui::Context) {
        // chuyển tab (hoặc khung): bỏ job của tab cũ
        let cur_id = cur_ref!(self).map(|(t, _)| t.id);
        if cur_id != self.find_last_tab {
            if let Some(old) = self.find_last_tab {
                for p in &mut self.panes {
                    for t in &mut p.tabs {
                        if t.id == old {
                            t.find.reset_results();
                        }
                    }
                }
            }
            self.find_last_tab = cur_id;
        }
        let Some((tab, doc)) = cur!(self) else { return };
        if !tab.find.open {
            if tab.find.job.is_some() || !tab.find.hits.is_empty() {
                tab.find.reset_results();
            }
            return;
        }
        let ver = doc.ed.version();
        let fresh = matches!(&tab.find.stamp, Some((q, o, v)) if *q == tab.find.query && *o == tab.find.opts && *v == ver);
        if !fresh {
            let (anchor, query, opts) = (tab.page, tab.find.query.clone(), tab.find.opts);
            tab.find.reset_results();
            tab.find.anchor_page = anchor;
            tab.find.stamp = Some((query.clone(), opts, ver));
            if query.trim().is_empty() {
                tab.find.done = true;
            } else {
                tab.find.job = Some(SearchJob::new(&query, opts, tab.find.cancel.clone()));
            }
        }
        let Some(mut job) = tab.find.job.take() else {
            return;
        };
        let new = job.step(&doc.ed, SLICE);
        tab.find.hits.extend(new);
        if tab.find.cur.is_none() {
            let anchor = tab.find.anchor_page;
            if let Some(k) = tab.find.hits.iter().position(|h| h.page >= anchor) {
                select_hit(tab, k);
            }
        }
        if job.done() {
            tab.find.done = true;
            if tab.find.cur.is_none() && !tab.find.hits.is_empty() {
                select_hit(tab, 0);
            }
            let ed = &doc.ed;
            tab.find.no_text = (0..ed.page_count())
                .filter(|&p| {
                    ed.page_search_text(p)
                        .chars
                        .iter()
                        .all(|c| c.is_whitespace())
                        && ed.page_is_scan(p)
                })
                .collect();
        } else {
            tab.find.job = Some(job);
            ctx.request_repaint();
        }
    }

    /// Hộp Find nổi ở góc trên bên phải vùng xem tài liệu (không chiếm thêm thanh nào).
    pub(super) fn find_bar(&mut self, ctx: &egui::Context) {
        if !cur_ref!(self).map(|(t, _)| t.find.open).unwrap_or(false) {
            return;
        }
        let view = self
            .panes
            .get(self.focus)
            .and_then(|p| p.view_rect)
            .unwrap_or_else(|| ctx.content_rect());
        // chừa chỗ cho thanh cuộn dọc
        let pos = Pos2::new(view.right() - 22.0, view.top() + 8.0);
        let (mut next, mut prev, mut close, mut ocr) = (false, false, false, false);
        let mut redact = false;
        egui::Area::new(egui::Id::unique("find_box"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(350.0);
                    let Some((tab, _)) = cur!(self) else { return };
                    let f = &mut tab.find;
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut f.query)
                                .desired_width(190.0)
                                .hint_text(tr("🔍 Tìm trong tài liệu…", "🔍 Find in document…")),
                        );
                        if std::mem::take(&mut f.focus) {
                            resp.request_focus();
                        }
                        let (enter, esc, shift) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.modifiers.shift));
                        if resp.lost_focus() && enter {
                            if shift { prev = true } else { next = true }
                            resp.request_focus();
                        }
                        if esc && (resp.has_focus() || resp.lost_focus()) {
                            close = true;
                        }
                        let has = !f.hits.is_empty();
                        if ui.add_enabled(has, egui::Button::new("▲")).on_hover_text(format!("{} (Shift+F3)", tr("Kết quả trước", "Previous result"))).clicked() {
                            prev = true;
                        }
                        if ui.add_enabled(has, egui::Button::new("▼")).on_hover_text(format!("{} (F3)", tr("Kết quả sau", "Next result"))).clicked() {
                            next = true;
                        }
                        if ui.button("✕").on_hover_text("Esc").clicked() {
                            close = true;
                        }
                    });
                    let n = f.hits.len();
                    let status = if f.query.trim().is_empty() {
                        String::new()
                    } else if f.running() {
                        format!("{n} {}", tr("kết quả…", "results…"))
                    } else if n == 0 {
                        tr("Không tìm thấy", "No results").to_string()
                    } else {
                        format!("{} / {n} {}", f.cur.map(|c| c + 1).unwrap_or(0), tr("kết quả", "results"))
                    };
                    if !status.is_empty() {
                        ui.label(status);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut f.opts.match_case, tr("Phân biệt hoa thường", "Match case"));
                        ui.checkbox(&mut f.opts.whole_word, tr("Cả từ", "Whole word"));
                        ui.checkbox(&mut f.opts.ignore_marks, tr("Bỏ dấu", "Ignore accents"));
                    });
                    if f.done
                        && !f.hits.is_empty()
                        && ui
                            .button(tr("■ Đánh dấu bôi đen mọi kết quả", "■ Mark all results for redaction"))
                            .clicked()
                    {
                        redact = true;
                    }
                    if f.done && !f.no_text.is_empty() {
                        ui.separator();
                        ui.colored_label(
                            Color32::from_rgb(200, 120, 0),
                            format!(
                                "⚠ {} {}",
                                f.no_text.len(),
                                tr("trang chưa có lớp chữ (scan chưa OCR), không tìm được trong các trang đó.", "page(s) have no text layer (scanned, no OCR), so they cannot be searched.")
                            ),
                        );
                        if ui.button(tr("Mở hộp OCR…", "Open OCR…")).clicked() {
                            ocr = true;
                        }
                    }
                });
            });
        if close {
            self.find_close();
        } else if next {
            self.find_move(true);
        } else if prev {
            self.find_move(false);
        }
        if redact {
            self.redact_find_hits();
        }
        if ocr {
            self.open_ocr(false);
        }
    }

    /// Danh sách kết quả ở panel bên: số trang + đoạn chữ quanh kết quả; bấm để nhảy tới.
    pub(super) fn find_results_panel(&mut self, ui: &mut egui::Ui) {
        let show = cur_ref!(self)
            .map(|(t, _)| t.find.open && !t.find.hits.is_empty())
            .unwrap_or(false);
        if !show {
            return;
        }
        let mut clicked: Option<usize> = None;
        egui::Panel::left("find_results")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| {
                let Some((tab, _)) = cur_ref!(self) else {
                    return;
                };
                let f = &tab.find;
                ui.strong(format!(
                    "🔍 {} ({})",
                    tr("Kết quả tìm", "Find results"),
                    f.hits.len()
                ));
                ui.separator();
                let row_h = ui.spacing().interact_size.y;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, f.hits.len(), |ui, range| {
                        for k in range {
                            let h = &f.hits[k];
                            let text =
                                format!("{} {} · {}", tr("Tr.", "p."), h.page + 1, h.snippet);
                            if ui
                                .add(egui::Button::selectable(f.cur == Some(k), text).truncate())
                                .clicked()
                            {
                                clicked = Some(k);
                            }
                        }
                    });
            });
        if let Some(k) = clicked
            && let Some((t, _)) = cur!(self)
        {
            select_hit(t, k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(page: usize) -> SearchHit {
        SearchHit {
            page,
            rects: vec![],
            snippet: String::new(),
        }
    }

    #[test]
    fn di_chuyen_vong_tron() {
        let mut t = Tab::new(1, 1);
        t.find.hits = vec![hit(0), hit(2), hit(5)];
        move_cur(&mut t, true);
        assert_eq!((t.find.cur, t.page), (Some(0), 0));
        move_cur(&mut t, false); // lùi từ kết quả đầu: quay về cuối
        assert_eq!((t.find.cur, t.page), (Some(2), 5));
        move_cur(&mut t, true); // tiến từ cuối: quay về đầu
        assert_eq!((t.find.cur, t.page), (Some(0), 0));
        assert!(t.find.jump);
    }

    #[test]
    fn khong_co_ket_qua_thi_khong_doi() {
        let mut t = Tab::new(1, 1);
        move_cur(&mut t, true);
        assert_eq!(t.find.cur, None);
        assert!(!t.find.jump);
    }

    #[test]
    fn reset_huy_job_va_xoa_ket_qua() {
        let mut f = FindState::default();
        let flag = f.cancel.clone();
        f.job = Some(SearchJob::new("a", SearchOpts::default(), f.cancel.clone()));
        f.hits.push(hit(1));
        f.cur = Some(0);
        f.query = "a".into();
        f.reset_results();
        assert!(
            flag.load(Ordering::Relaxed),
            "cờ huỷ của job cũ phải được bật"
        );
        assert!(!f.running() && f.hits.is_empty() && f.cur.is_none() && f.stamp.is_none());
        assert_eq!(f.query, "a", "giữ từ khoá");
    }
}
