//! Split View giống Bluebeam Revu: hai khung, mỗi khung có thanh tab riêng.

use super::i18n::tr;
use super::settings::{SplitDir, SyncMode};
use super::{App, Pane};
use eframe::egui::{self, Color32, CursorIcon, Rect, Sense, Stroke, StrokeKind, UiBuilder, Vec2};

const TAB_BAR_H: f32 = 30.0;
const SPLITTER: f32 = 6.0;

impl App {
    // ------------------------------------------------------------------ lệnh chia màn hình

    /// Chia màn hình. Khung mới mở cùng tài liệu đang xem (như Revu), có thể mở file khác vào đó.
    pub(super) fn split(&mut self, dir: SplitDir) {
        self.last_split = dir;
        if self.settings.split.is_some() {
            self.settings.split = Some(dir);
            return;
        }
        self.settings.split = Some(dir);
        if self.panes.len() < 2 {
            self.panes.push(Pane::default());
        }
        if self.panes[1].tabs.is_empty() {
            self.clone_view_into(1);
        }
        self.focus = 1;
        self.status = tr(
            "Đã chia màn hình. Bấm vào một khung để làm việc ở khung đó; mở file (Ctrl+O) sẽ mở vào khung đang chọn.",
            "Split view on. Click a pane to work in it; opening a file (Ctrl+O) opens it in the active pane.",
        )
        .into();
    }

    /// Bỏ chia: gộp các tab của khung thứ hai vào khung đầu (bỏ tab trùng tài liệu).
    pub(super) fn unsplit(&mut self) {
        if self.panes.len() > 1 {
            let second = self.panes.remove(1);
            let focused_doc = if self.focus == 1 { second.tabs.get(second.active).map(|t| t.doc) } else { None };
            for t in second.tabs {
                if !self.panes[0].tabs.iter().any(|x| x.doc == t.doc) {
                    self.panes[0].tabs.push(t);
                }
            }
            if let Some(d) = focused_doc {
                if let Some(i) = self.panes[0].tabs.iter().position(|t| t.doc == d) {
                    self.panes[0].active = i;
                }
            }
        }
        self.settings.split = None;
        self.focus = 0;
        // tài liệu không còn tab nào xem thì đóng (tab trùng vừa bỏ)
        let alive: Vec<u64> = self.panes.iter().flat_map(|p| p.tabs.iter().map(|t| t.doc)).collect();
        self.docs.retain(|d| alive.contains(&d.id) || d.ed.dirty);
    }

    pub(super) fn toggle_split(&mut self) {
        if self.settings.split.is_some() {
            self.unsplit();
        } else {
            self.split(self.last_split);
        }
    }

    pub(super) fn switch_pane(&mut self) {
        if self.panes.len() > 1 {
            self.focus = 1 - self.focus.min(1);
        }
    }

    pub(super) fn balance(&mut self) {
        self.settings.split_ratio = 0.5;
    }

    /// Chuyển tab đang mở sang khung kia.
    pub(super) fn move_tab_to_other(&mut self) {
        if self.panes.len() < 2 {
            return;
        }
        let from = self.focus;
        let to = 1 - from;
        let p = &mut self.panes[from];
        if p.tabs.is_empty() {
            return;
        }
        let t = p.tabs.remove(p.active);
        if p.active >= p.tabs.len() {
            p.active = p.tabs.len().saturating_sub(1);
        }
        let q = &mut self.panes[to];
        q.tabs.push(t);
        q.active = q.tabs.len() - 1;
        self.focus = to;
    }

    /// Mở thêm một khung xem của tab đang mở ở khung kia (chia màn hình nếu chưa chia).
    pub(super) fn open_in_other(&mut self) {
        if self.panes.len() < 2 {
            let dir = self.last_split;
            self.split(dir);
            return;
        }
        let to = 1 - self.focus;
        self.clone_view_into(to);
        self.focus = to;
    }

    /// Đồng bộ khung còn lại theo khung đang làm việc.
    pub(super) fn apply_sync(&mut self) {
        let mode = self.settings.sync;
        if mode == SyncMode::Off || self.panes.len() < 2 || self.settings.split.is_none() {
            self.sync_last = None;
            return;
        }
        let src = self.focus.min(1);
        let dst = 1 - src;
        let Some(s) = self.panes[src].tabs.get(self.panes[src].active) else { return };
        let state = (s.id, s.page, s.zoom, s.scroll);
        let (fit, rot) = (s.fit, s.view_rot);
        if self.sync_last == Some(state) {
            return;
        }
        let first = self.sync_last.map(|l| l.0 != state.0).unwrap_or(true);
        let page_changed = self.sync_last.map(|l| l.1 != state.1).unwrap_or(true);
        self.sync_last = Some(state);
        let pd = &mut self.panes[dst];
        let Some(d) = pd.tabs.get_mut(pd.active) else { return };
        let n = self.docs.iter().find(|x| x.id == d.doc).map(|x| x.ed.page_count()).unwrap_or(0);
        match mode {
            SyncMode::Page => {
                if page_changed || first {
                    d.goto(state.1, n);
                }
            }
            SyncMode::Document => {
                d.zoom = state.2;
                d.fit = fit;
                if d.view_rot != rot {
                    d.view_rot = rot;
                    d.tex.clear();
                }
                d.page = state.1.min(n.saturating_sub(1));
                d.scroll = state.3;
                d.scroll_set = true;
                d.last_zoom_change = std::time::Instant::now();
            }
            SyncMode::Off => {}
        }
    }

    // ------------------------------------------------------------------ vẽ

    pub(super) fn panes_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let full = ui.max_rect();
        let split = if self.panes.len() > 1 { self.settings.split } else { None };
        let ratio = self.settings.split_ratio.clamp(0.1, 0.9);
        let (rects, splitter): (Vec<Rect>, Option<Rect>) = match split {
            None => (vec![full], None),
            Some(SplitDir::Vertical) => {
                let x = full.left() + full.width() * ratio;
                (
                    vec![
                        Rect::from_min_max(full.min, egui::pos2(x - SPLITTER / 2.0, full.bottom())),
                        Rect::from_min_max(egui::pos2(x + SPLITTER / 2.0, full.top()), full.max),
                    ],
                    Some(Rect::from_min_max(egui::pos2(x - SPLITTER / 2.0, full.top()), egui::pos2(x + SPLITTER / 2.0, full.bottom()))),
                )
            }
            Some(SplitDir::Horizontal) => {
                let y = full.top() + full.height() * ratio;
                (
                    vec![
                        Rect::from_min_max(full.min, egui::pos2(full.right(), y - SPLITTER / 2.0)),
                        Rect::from_min_max(egui::pos2(full.left(), y + SPLITTER / 2.0), full.max),
                    ],
                    Some(Rect::from_min_max(egui::pos2(full.left(), y - SPLITTER / 2.0), egui::pos2(full.right(), y + SPLITTER / 2.0))),
                )
            }
        };
        // khung đang làm việc = khung vừa được bấm chuột
        if let Some(p) = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None }) {
            if let Some(i) = rects.iter().position(|r| r.contains(p)) {
                self.focus = i;
            }
        }
        if self.focus >= self.panes.len() {
            self.focus = 0;
        }
        for (i, r) in rects.iter().enumerate() {
            ui.scope_builder(UiBuilder::new().max_rect(*r), |ui| {
                ui.set_clip_rect(*r);
                self.pane_ui(ui, ctx, i, *r, split.is_some());
            });
        }
        if let Some(s) = splitter {
            let resp = ui.interact(s, ui.scope_id().with("splitter"), Sense::click_and_drag());
            let color = if resp.hovered() || resp.dragged() { Color32::from_rgb(40, 120, 230) } else { Color32::from_gray(60) };
            ui.painter().rect_filled(s, 0.0, color);
            if resp.hovered() || resp.dragged() {
                ctx.set_cursor_icon(if split == Some(SplitDir::Vertical) { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
            }
            if resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    self.settings.split_ratio = match split {
                        Some(SplitDir::Vertical) => ((p.x - full.left()) / full.width()).clamp(0.1, 0.9),
                        _ => ((p.y - full.top()) / full.height()).clamp(0.1, 0.9),
                    };
                }
            }
            // bấm đúp thanh chia: chia đều
            if resp.double_clicked() {
                self.balance();
            }
        }
    }

    fn pane_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pane: usize, r: Rect, split: bool) {
        let bar = Rect::from_min_size(r.min, Vec2::new(r.width(), TAB_BAR_H));
        let view = Rect::from_min_max(egui::pos2(r.left(), bar.bottom()), r.max);
        ui.painter().rect_filled(bar, 0.0, ui.visuals().panel_fill);
        ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(Vec2::new(4.0, 2.0))), |ui| self.tab_bar(ui, pane));
        ui.scope_builder(UiBuilder::new().max_rect(view), |ui| {
            ui.set_clip_rect(view);
            self.page_view(ui, ctx, pane);
        });
        self.panes[pane].view_rect = Some(view);
        if split && pane == self.focus {
            ui.painter().rect_stroke(r.shrink(1.0), 0.0, Stroke::new(2.0, Color32::from_rgb(40, 120, 230)), StrokeKind::Inside);
        }
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui, pane: usize) {
        let mut close: Option<usize> = None;
        let mut activate: Option<usize> = None;
        let mut move_other: Option<usize> = None;
        let mut open_other: Option<usize> = None;
        let mut open_file = false;
        let multi = self.panes.len() > 1;
        egui::ScrollArea::horizontal().id_salt(("tabbar", pane)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let p = &self.panes[pane];
                for (i, t) in p.tabs.iter().enumerate() {
                    let Some(doc) = self.docs.iter().find(|d| d.id == t.doc) else { continue };
                    let active = i == p.active;
                    let fill = if active { ui.visuals().selection.bg_fill.gamma_multiply(0.6) } else { ui.visuals().faint_bg_color };
                    egui::Frame::new().fill(fill).corner_radius(4.0).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let resp = ui.add(egui::Label::new(egui::RichText::new(doc.title()).strong()).sense(Sense::click()));
                            let resp = match doc.ed.path.as_ref() {
                                Some(path) => resp.on_hover_text(path.display().to_string()),
                                None => resp,
                            };
                            if resp.clicked() {
                                activate = Some(i);
                            }
                            if resp.middle_clicked() {
                                close = Some(i);
                            }
                            resp.context_menu(|ui| {
                                if ui.button(tr("Đóng tab", "Close tab")).clicked() {
                                    close = Some(i);
                                    ui.close();
                                }
                                if multi && ui.button(tr("Chuyển sang khung kia", "Move to other pane")).clicked() {
                                    move_other = Some(i);
                                    ui.close();
                                }
                                if ui.button(tr("Mở ở khung kia", "Open in other pane")).clicked() {
                                    open_other = Some(i);
                                    ui.close();
                                }
                            });
                            if ui.small_button("×").on_hover_text(tr("Đóng (Ctrl+W)", "Close (Ctrl+W)")).clicked() {
                                close = Some(i);
                            }
                        });
                    });
                }
                if ui.button("➕").on_hover_text(tr("Mở file vào khung này (Ctrl+O)", "Open a file in this pane (Ctrl+O)")).clicked() {
                    open_file = true;
                }
            });
        });
        if let Some(i) = activate {
            self.focus = pane;
            self.panes[pane].active = i;
        }
        if let Some(i) = move_other {
            self.focus = pane;
            self.panes[pane].active = i;
            self.move_tab_to_other();
        }
        if let Some(i) = open_other {
            self.focus = pane;
            self.panes[pane].active = i;
            self.open_in_other();
        }
        if let Some(i) = close {
            self.request_close_tab(pane, i);
        }
        if open_file {
            self.focus = pane;
            self.open_dialog();
        }
    }
}
