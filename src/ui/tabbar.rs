//! Thanh tab nhiều dòng: bố cục (logic thuần, có test) và phần vẽ.
//! Vẽ từ dữ liệu đã sao chép, gom thao tác rồi mới áp dụng sau khi vẽ.

use super::App;
use super::i18n::tr;
use eframe::egui::{self, Align2, Color32, Pos2, Rect, Sense, UiBuilder, Vec2};

/// chiều cao một hàng tab
const TAB_H: f32 = 24.0;
const ROW_GAP: f32 = 2.0;
const PAD_Y: f32 = 3.0;
const TAB_GAP: f32 = 4.0;
/// phần ngoài chữ của một tab: lề hai bên và nút ×
const CHROME: f32 = 40.0;
/// chỗ dành cho nút ➕ và nút danh sách ở cuối
const TRAILER: f32 = 84.0;
const MAX_ROWS: usize = 3;
/// số ký tự tối đa của tên tab phụ khi thu ngắn
const SHORT_CHARS: usize = 12;
/// phải kéo quá khoảng này (px) mới tính là đổi chỗ, để bấm thường không bị giật
const DRAG_THRESHOLD: f32 = 6.0;

/// Tab đang được kéo.
#[derive(Clone, Copy)]
pub struct TabDrag {
    pub pane: usize,
    pub tab_id: u64,
    pub start: Pos2,
    /// đã kéo quá ngưỡng
    pub moving: bool,
}

/// Chuyển phần tử `from` tới khe chèn `slot` (0..=len, khe `k` nằm trước phần tử `k`).
/// Trả về vị trí mới, hoặc None nếu không đổi gì.
pub fn move_index(len: usize, from: usize, slot: usize) -> Option<usize> {
    if from >= len {
        return None;
    }
    let slot = slot.min(len);
    let dest = if slot > from { slot - 1 } else { slot };
    (dest != from).then_some(dest)
}

/// Đổi chỗ phần tử trong danh sách (không đụng nội dung phần tử). Trả về vị trí mới nếu có đổi.
pub fn reorder<T>(v: &mut Vec<T>, from: usize, slot: usize) -> Option<usize> {
    let dest = move_index(v.len(), from, slot)?;
    let x = v.remove(from);
    v.insert(dest, x);
    Some(dest)
}

/// Khe chèn gần con trỏ `p` nhất, từ khung các tab đang hiện `(chỉ số, khung)`.
/// Chọn hàng gần theo chiều dọc, rồi tab đầu tiên có tâm nằm bên phải con trỏ.
pub fn insert_slot(tabs: &[(usize, Rect)], p: Pos2) -> Option<usize> {
    let dist = |r: &Rect| {
        if p.y < r.top() {
            r.top() - p.y
        } else if p.y > r.bottom() {
            p.y - r.bottom()
        } else {
            0.0
        }
    };
    let key = tabs
        .iter()
        .min_by(|a, b| dist(&a.1).total_cmp(&dist(&b.1)))?
        .1
        .top();
    let mut row: Vec<&(usize, Rect)> = tabs
        .iter()
        .filter(|(_, r)| (r.top() - key).abs() < 0.5)
        .collect();
    row.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    for (i, r) in &row {
        if p.x < r.center().x {
            return Some(*i);
        }
    }
    row.last().map(|(i, _)| i + 1)
}

/// Cắt tên còn tối đa `max` ký tự, thêm `…`; giữ dấu `*` (chưa lưu) ở cuối.
pub fn truncate_name(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_string();
    }
    let (body, dirty) = match name.strip_suffix('*') {
        Some(b) => (b, "*"),
        None => (name, ""),
    };
    let keep = max.saturating_sub(1 + dirty.len()).max(1);
    let head: String = body.chars().take(keep).collect();
    format!("{head}…{dirty}")
}

#[derive(Debug, PartialEq)]
pub struct TabLayout {
    /// chỉ số tab hiện ở từng hàng
    pub rows: Vec<Vec<usize>>,
    /// các tab phụ đã thu ngắn tên
    pub shrunk: bool,
    /// tab không đủ chỗ (chỉ có trong danh sách)
    pub hidden: Vec<usize>,
}

/// Xếp lần lượt các tab trong `order` vào tối đa `max_rows` hàng. Trả về (các hàng, số tab đã xếp).
fn wrap(
    order: &[usize],
    width: &dyn Fn(usize) -> f32,
    avail: f32,
    max_rows: usize,
) -> (Vec<Vec<usize>>, usize) {
    let mut rows: Vec<Vec<usize>> = vec![];
    let mut cur: Vec<usize> = vec![];
    let mut x = 0.0f32;
    let mut used = 0;
    for &i in order {
        let w = width(i);
        if !cur.is_empty() && x + TAB_GAP + w > avail {
            if rows.len() + 1 >= max_rows.max(1) {
                break;
            }
            rows.push(std::mem::take(&mut cur));
            x = 0.0;
        }
        x = if cur.is_empty() { w } else { x + TAB_GAP + w };
        cur.push(i);
        used += 1;
    }
    if !cur.is_empty() {
        rows.push(cur);
    }
    (rows, used)
}

/// Bố cục: thử tên đầy đủ; không đủ `max_rows` hàng thì thu ngắn tên các tab phụ; vẫn không đủ thì
/// bớt tab (vào danh sách). Tab đang mở `active` luôn hiện, tên đầy đủ. `full`/`short`: bề rộng từng tab.
pub fn layout_tabs(
    full: &[f32],
    short: &[f32],
    active: usize,
    avail: f32,
    max_rows: usize,
    force_short: bool,
) -> TabLayout {
    let n = full.len().min(short.len());
    let order: Vec<usize> = (0..n).collect();
    if n == 0 {
        return TabLayout {
            rows: vec![],
            shrunk: false,
            hidden: vec![],
        };
    }
    if !force_short {
        let (rows, used) = wrap(&order, &|i| full[i], avail, max_rows);
        if used == n {
            return TabLayout {
                rows,
                shrunk: false,
                hidden: vec![],
            };
        }
    }
    let active = active.min(n - 1);
    let w = |i: usize| if i == active { full[i] } else { short[i] };
    let (rows, used) = wrap(&order, &w, avail, max_rows);
    if used == n {
        return TabLayout {
            rows,
            shrunk: true,
            hidden: vec![],
        };
    }
    if active < used {
        return TabLayout {
            rows,
            shrunk: true,
            hidden: order[used..].to_vec(),
        };
    }
    // tab đang mở nằm ngoài vùng hiện: bớt tab cuối cho tới khi nó vừa
    let mut k = used;
    loop {
        k = k.saturating_sub(1);
        let mut vis: Vec<usize> = order[..k].to_vec();
        vis.push(active);
        let (rows, got) = wrap(&vis, &w, avail, max_rows);
        if got == vis.len() || k == 0 {
            let hidden = order
                .iter()
                .copied()
                .filter(|i| !vis[..got].contains(i))
                .collect();
            return TabLayout {
                rows,
                shrunk: true,
                hidden,
            };
        }
    }
}

/// Dữ liệu một tab đã sao chép để vẽ.
pub struct TabItem {
    pub tab_id: u64,
    pub title: String,
    pub path: Option<String>,
}

pub struct BarPlan {
    pub layout: TabLayout,
    /// bề rộng từng tab khi vẽ
    pub widths: Vec<f32>,
    pub height: f32,
    /// tên rút gọn của từng tab
    pub short: Vec<String>,
}

impl App {
    pub(super) fn tab_items(&self, pane: usize) -> Vec<TabItem> {
        let Some(p) = self.panes.get(pane) else {
            return vec![];
        };
        p.tabs
            .iter()
            .map(|t| TabItem {
                tab_id: t.id,
                title: self.doc_title(t.doc),
                path: self.doc_path(t.doc).map(|p| p.display().to_string()),
            })
            .collect()
    }

    pub(super) fn plan_bar(
        &self,
        ui: &egui::Ui,
        pane: usize,
        items: &[TabItem],
        avail: f32,
    ) -> BarPlan {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let painter = ui.painter();
        let text_w = |s: &str| {
            painter
                .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
                .size()
                .x
        };
        let avail_tabs = (avail - TRAILER).max(80.0);
        let short: Vec<String> = items
            .iter()
            .map(|it| truncate_name(&it.title, SHORT_CHARS))
            .collect();
        let full_w: Vec<f32> = items
            .iter()
            .map(|it| (text_w(&it.title) + CHROME).min(avail_tabs))
            .collect();
        let short_w: Vec<f32> = short
            .iter()
            .map(|s| (text_w(s) + CHROME).min(avail_tabs))
            .collect();
        let active = self.panes.get(pane).map(|p| p.active).unwrap_or(0);
        let multiline = self.settings.tabs_multiline;
        let layout = layout_tabs(
            &full_w,
            &short_w,
            active,
            avail_tabs,
            if multiline { MAX_ROWS } else { 1 },
            !multiline,
        );
        let widths = (0..items.len())
            .map(|i| {
                if layout.shrunk && i != active {
                    short_w[i]
                } else {
                    full_w[i]
                }
            })
            .collect();
        let rows = layout.rows.len().max(1) as f32;
        let height = rows * TAB_H + (rows - 1.0) * ROW_GAP + 2.0 * PAD_Y;
        BarPlan {
            layout,
            widths,
            height,
            short,
        }
    }

    /// Đổi chỗ tab `tab_id` tới khe `slot`; tab đang mở vẫn là tab đó.
    fn apply_tab_move(&mut self, pane: usize, tab_id: u64, slot: usize) {
        let Some(p) = self.panes.get_mut(pane) else {
            return;
        };
        let Some(from) = p.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let active_id = p.tabs.get(p.active).map(|t| t.id);
        if reorder(&mut p.tabs, from, slot).is_some()
            && let Some(i) = active_id.and_then(|id| p.tabs.iter().position(|t| t.id == id))
        {
            p.active = i;
        }
    }

    pub(super) fn tab_bar(
        &mut self,
        ui: &mut egui::Ui,
        pane: usize,
        items: &[TabItem],
        plan: &BarPlan,
    ) {
        let mut close: Option<usize> = None;
        let mut activate: Option<usize> = None;
        let mut move_other: Option<usize> = None;
        let mut open_other: Option<usize> = None;
        let mut open_file = false;
        let multi = self.panes.len() > 1;
        // hộp thoại "Chưa lưu" nhớ tab theo vị trí: khoá thanh tab cho tới khi xong
        let locked = self.close_tab_req.is_some();
        let cur = self.panes.get(pane).map(|p| p.active).unwrap_or(0);
        let origin = ui.max_rect().min + Vec2::new(0.0, PAD_Y);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let sense = if locked {
            Sense::hover()
        } else {
            Sense::click_and_drag()
        };
        let mut end = origin;
        let mut rects: Vec<(usize, Rect)> = vec![];
        let mut drag_started: Option<u64> = None;
        for (r, row) in plan.layout.rows.iter().enumerate() {
            let y = origin.y + r as f32 * (TAB_H + ROW_GAP);
            let mut x = origin.x;
            for &i in row {
                let Some(it) = items.get(i) else { continue };
                let w = plan.widths.get(i).copied().unwrap_or(100.0);
                let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, TAB_H));
                x += w + TAB_GAP;
                end = Pos2::new(x, y);
                rects.push((i, rect));
                let active = i == cur;
                let fill = if active {
                    ui.visuals().selection.bg_fill.gamma_multiply(0.6)
                } else {
                    ui.visuals().faint_bg_color
                };
                ui.painter().rect_filled(rect, 4.0, fill);
                let x_rect = Rect::from_min_size(
                    Pos2::new(rect.right() - 22.0, y + 2.0),
                    Vec2::splat(TAB_H - 4.0),
                );
                let body = Rect::from_min_max(rect.min, Pos2::new(x_rect.left(), rect.bottom()));
                let id = ui.scope_id().with(("tab", it.tab_id));
                let shown = if plan.layout.shrunk && !active {
                    plan.short.get(i).unwrap_or(&it.title)
                } else {
                    &it.title
                };
                let color = if active {
                    ui.visuals().strong_text_color()
                } else {
                    ui.visuals().text_color()
                };
                ui.painter().with_clip_rect(body).text(
                    Pos2::new(rect.left() + 8.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    shown,
                    font.clone(),
                    color,
                );
                let tip = match &it.path {
                    Some(p) => format!("{}\n{p}", it.title),
                    None => it.title.clone(),
                };
                let resp = ui.interact(body, id, sense).on_hover_text(tip);
                if resp.clicked() {
                    activate = Some(i);
                }
                if resp.middle_clicked() {
                    close = Some(i);
                }
                if resp.drag_started() {
                    drag_started = Some(it.tab_id);
                }
                resp.context_menu(|ui| {
                    if ui.button(tr("Đóng tab", "Close tab")).clicked() {
                        close = Some(i);
                        ui.close();
                    }
                    if multi
                        && ui
                            .button(tr("Chuyển sang khung kia", "Move to other pane"))
                            .clicked()
                    {
                        move_other = Some(i);
                        ui.close();
                    }
                    if ui
                        .button(tr("Mở ở khung kia", "Open in other pane"))
                        .clicked()
                    {
                        open_other = Some(i);
                        ui.close();
                    }
                });
                let xr = ui
                    .interact(x_rect, id.with("x"), sense)
                    .on_hover_text(tr("Đóng (Ctrl+W)", "Close (Ctrl+W)"));
                let xc = if xr.hovered() {
                    Color32::from_rgb(230, 70, 70)
                } else {
                    ui.visuals().weak_text_color()
                };
                ui.painter().text(
                    x_rect.center(),
                    Align2::CENTER_CENTER,
                    "×",
                    font.clone(),
                    xc,
                );
                if xr.clicked() {
                    close = Some(i);
                }
            }
        }
        // kéo thả đổi chỗ: chỉ đổi thứ tự trong danh sách của khung này
        let ptr = ui.ctx().input(|i| i.pointer.interact_pos());
        let down = ui.ctx().input(|i| i.pointer.primary_down());
        let mut drop: Option<(u64, usize)> = None;
        if locked {
            self.tab_drag = None;
        } else if let (Some(id), Some(p)) = (drag_started, ptr) {
            self.tab_drag = Some(TabDrag {
                pane,
                tab_id: id,
                start: p,
                moving: false,
            });
        }
        if let Some(mut d) = self.tab_drag.filter(|d| d.pane == pane) {
            let in_bar = |p: Pos2| ui.max_rect().expand2(Vec2::new(8.0, 4.0)).contains(p);
            if !down {
                if d.moving
                    && let Some(p) = ptr.filter(|&p| in_bar(p))
                    && let Some(slot) = insert_slot(&rects, p)
                {
                    drop = Some((d.tab_id, slot));
                }
                self.tab_drag = None;
            } else if let Some(p) = ptr {
                if !d.moving && d.start.distance(p) >= DRAG_THRESHOLD {
                    d.moving = true;
                }
                if d.moving {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    ui.ctx().request_repaint();
                    if let Some(r) = items
                        .iter()
                        .position(|it| it.tab_id == d.tab_id)
                        .and_then(|i| rects.iter().find(|(j, _)| *j == i))
                    {
                        ui.painter()
                            .rect_filled(r.1, 4.0, Color32::from_black_alpha(90));
                    }
                    if let Some(slot) = insert_slot(&rects, p).filter(|_| in_bar(p)) {
                        let x = match (
                            rects.iter().find(|(j, _)| *j == slot),
                            rects.iter().find(|(j, _)| j + 1 == slot),
                        ) {
                            (Some((_, r)), _) => Some((r.left() - TAB_GAP / 2.0, r.top())),
                            (None, Some((_, r))) => Some((r.right() + TAB_GAP / 2.0, r.top())),
                            _ => None,
                        };
                        if let Some((x, y)) = x {
                            let bar =
                                Rect::from_min_size(Pos2::new(x - 1.0, y), Vec2::new(2.0, TAB_H));
                            ui.painter()
                                .rect_filled(bar, 1.0, Color32::from_rgb(40, 120, 230));
                        }
                    }
                }
                self.tab_drag = Some(d);
            }
        }
        // nút mở file và danh sách tab, ngay sau tab cuối
        let btn = Rect::from_min_size(end, Vec2::new(TRAILER - TAB_GAP, TAB_H));
        let hidden = plan.layout.hidden.len();
        ui.scope_builder(UiBuilder::new().max_rect(btn), |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if ui
                        .button("➕")
                        .on_hover_text(tr(
                            "Mở file vào khung này (Ctrl+O)",
                            "Open a file in this pane (Ctrl+O)",
                        ))
                        .clicked()
                    {
                        open_file = true;
                    }
                    if items.len() >= 2 {
                        let label = if hidden > 0 {
                            format!("▾ {hidden}")
                        } else {
                            "▾".to_string()
                        };
                        ui.menu_button(label, |ui| {
                            ui.set_min_width(240.0);
                            for (i, it) in items.iter().enumerate() {
                                if ui.selectable_label(i == cur, &it.title).clicked() {
                                    activate = Some(i);
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text(tr("Danh sách tab", "Tab list"));
                    }
                });
            });
        });
        if locked {
            return;
        }
        if let Some((id, slot)) = drop {
            self.apply_tab_move(pane, id, slot);
        }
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
            // cần tài liệu đã nạp mới nhân bản khung xem được
            if self.load_pending(pane) {
                self.open_in_other();
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(l: &TabLayout) -> Vec<usize> {
        l.rows.iter().flatten().copied().collect()
    }

    #[test]
    fn move_index_cases() {
        assert_eq!(move_index(5, 1, 4), Some(3));
        assert_eq!(move_index(5, 1, 1), None);
        assert_eq!(move_index(5, 1, 2), None);
        assert_eq!(move_index(5, 3, 0), Some(0));
        assert_eq!(move_index(5, 1, 5), Some(4));
        assert_eq!(move_index(5, 4, 99), None);
        assert_eq!(move_index(5, 9, 0), None);
        assert_eq!(move_index(0, 0, 0), None);
    }

    #[test]
    fn reorder_only_permutes() {
        for from in 0..5 {
            for slot in 0..=5 {
                let mut v: Vec<u32> = (0..5).collect();
                let moved = reorder(&mut v, from, slot);
                let mut sorted = v.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, (0..5).collect::<Vec<_>>());
                if let Some(d) = moved {
                    assert_eq!(v[d], from as u32);
                } else {
                    assert_eq!(v, (0..5).collect::<Vec<_>>());
                }
            }
        }
        let mut v = vec!['a', 'b', 'c', 'd'];
        reorder(&mut v, 0, 3);
        assert_eq!(v, ['b', 'c', 'a', 'd']);
    }

    fn r(x: f32, y: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(100.0, 24.0))
    }

    #[test]
    fn insert_slot_rows() {
        // hàng 1: tab 0, 1; hàng 2: tab 2, 3
        let t = [
            (0, r(0.0, 0.0)),
            (1, r(104.0, 0.0)),
            (2, r(0.0, 26.0)),
            (3, r(104.0, 26.0)),
        ];
        assert_eq!(insert_slot(&t, Pos2::new(10.0, 10.0)), Some(0));
        assert_eq!(insert_slot(&t, Pos2::new(120.0, 10.0)), Some(1));
        assert_eq!(insert_slot(&t, Pos2::new(250.0, 10.0)), Some(2));
        assert_eq!(insert_slot(&t, Pos2::new(10.0, 40.0)), Some(2));
        assert_eq!(insert_slot(&t, Pos2::new(250.0, 40.0)), Some(4));
        // dưới thanh: lấy hàng gần nhất
        assert_eq!(insert_slot(&t, Pos2::new(250.0, 200.0)), Some(4));
        assert_eq!(insert_slot(&[], Pos2::ZERO), None);
    }

    #[test]
    fn truncate_basic() {
        assert_eq!(truncate_name("ngan.pdf", 12), "ngan.pdf");
        assert_eq!(truncate_name("abcdefghijklmnop.pdf", 8), "abcdefg…");
        assert_eq!(truncate_name("abcdefghijk*", 8), "abcdef…*");
        assert_eq!(truncate_name("Tài liệu dài quá.pdf", 8), "Tài liệ…");
        assert_eq!(truncate_name("", 5), "");
    }

    #[test]
    fn few_tabs_one_row() {
        let l = layout_tabs(&[100.0; 2], &[40.0; 2], 0, 220.0, 3, false);
        assert_eq!(l.rows, vec![vec![0, 1]]);
        assert!(!l.shrunk && l.hidden.is_empty());
    }

    #[test]
    fn wraps_to_rows_without_shrinking() {
        // mỗi hàng chứa 2 tab (100 + 4 + 100 <= 220)
        let l = layout_tabs(&[100.0; 5], &[40.0; 5], 4, 220.0, 3, false);
        assert_eq!(l.rows.len(), 3);
        assert!(!l.shrunk && l.hidden.is_empty());
        assert_eq!(flat(&l), vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn shrinks_other_tabs_when_too_many() {
        let l = layout_tabs(&[100.0; 8], &[40.0; 8], 3, 220.0, 3, false);
        assert!(l.shrunk && l.hidden.is_empty());
        assert!(l.rows.len() <= 3);
        assert_eq!(flat(&l), (0..8).collect::<Vec<_>>());
    }

    #[test]
    fn overflow_keeps_active_visible() {
        for active in [0, 15, 29] {
            let l = layout_tabs(&[100.0; 30], &[40.0; 30], active, 220.0, 3, false);
            assert!(l.shrunk && !l.hidden.is_empty());
            assert!(l.rows.len() <= 3);
            let mut all = flat(&l);
            assert!(all.contains(&active));
            all.extend(&l.hidden);
            all.sort_unstable();
            assert_eq!(all, (0..30).collect::<Vec<_>>());
        }
    }

    #[test]
    fn force_short_single_row() {
        let l = layout_tabs(&[100.0; 4], &[40.0; 4], 1, 220.0, 1, true);
        assert!(l.shrunk);
        assert_eq!(l.rows.len(), 1);
        assert!(flat(&l).contains(&1));
        assert_eq!(flat(&l).len() + l.hidden.len(), 4);
    }

    #[test]
    fn empty_and_bad_active() {
        assert!(layout_tabs(&[], &[], 0, 200.0, 3, false).rows.is_empty());
        let l = layout_tabs(&[100.0; 3], &[40.0; 3], 99, 220.0, 3, false);
        assert_eq!(flat(&l).len(), 3);
    }

    #[test]
    fn tab_wider_than_bar_still_placed() {
        let l = layout_tabs(&[500.0, 500.0], &[40.0, 40.0], 0, 200.0, 3, false);
        assert_eq!(flat(&l), vec![0, 1]);
    }
}
