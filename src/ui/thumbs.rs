//! Bảng Thumbnails (giống Bluebeam Revu): lưới nhiều cột theo bề rộng bảng, đổi cỡ thumbnail,
//! chọn nhiều trang, kéo để sắp xếp, chèn file kéo từ Explorer vào đúng chỗ con trỏ, menu chuột phải
//! với các thao tác trang.

use super::App;
use super::i18n::tr;
use super::pageops::PageAction;
use super::util::to_color_image_night;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

const BLUE: Color32 = Color32::from_rgb(40, 120, 230);
/// chiều cao dòng số trang dưới thumbnail
const LABEL_H: f32 = 18.0;

/// Chỉ số chèn ứng với điểm `p`, dựa trên khung các thumbnail (lưới nhiều cột).
pub fn insert_index(rects: &[Rect], p: Pos2) -> usize {
    if rects.is_empty() {
        return 0;
    }
    // gom theo hàng (cùng mép trên)
    let mut i = 0;
    while i < rects.len() {
        let top = rects[i].top();
        let mut j = i;
        let mut bottom = rects[i].bottom();
        while j + 1 < rects.len() && (rects[j + 1].top() - top).abs() < 1.0 {
            j += 1;
            bottom = bottom.max(rects[j].bottom());
        }
        if p.y < bottom + LABEL_H {
            if p.y < top - LABEL_H && i == 0 {
                return 0;
            }
            for (k, r) in rects.iter().enumerate().take(j + 1).skip(i) {
                if p.x < r.center().x {
                    return k;
                }
            }
            return j + 1;
        }
        i = j + 1;
    }
    rects.len()
}

/// Vạch chèn tại vị trí `at` (dọc, giữa hai thumbnail).
fn indicator_line(rects: &[Rect], at: usize, panel: Rect) -> [Pos2; 2] {
    if rects.is_empty() {
        return [
            Pos2::new(panel.left() + 10.0, panel.top() + 40.0),
            Pos2::new(panel.left() + 10.0, panel.top() + 140.0),
        ];
    }
    let r = if at < rects.len() {
        rects[at]
    } else {
        *rects.last().unwrap()
    };
    let x = if at < rects.len() {
        r.left() - 6.0
    } else {
        r.right() + 6.0
    };
    [Pos2::new(x, r.top() - 4.0), Pos2::new(x, r.bottom() + 4.0)]
}

impl App {
    pub(super) fn thumbnails(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let panel_rect = ui.max_rect();
        self.thumb_panel_rect = Some(panel_rect);
        ui.horizontal(|ui| {
            ui.strong(tr("Trang", "Pages"));
            ui.add_enabled_ui(self.has_doc(), |ui| {
                ui.menu_button(tr("Tuỳ chọn ▾", "Options ▾"), |ui| {
                    if let Some(a) = self.page_menu_items(ui) {
                        self.page_action(a);
                    }
                });
                if ui
                    .small_button("⟲")
                    .on_hover_text(tr("Xoay trái", "Rotate left"))
                    .clicked()
                {
                    self.page_action(PageAction::RotateCcw);
                }
                if ui
                    .small_button("⟳")
                    .on_hover_text(tr("Xoay phải", "Rotate right"))
                    .clicked()
                {
                    self.page_action(PageAction::RotateCw);
                }
                if ui
                    .small_button("🗑")
                    .on_hover_text(tr(
                        "Xoá trang (Ctrl+Shift+D)",
                        "Delete pages (Ctrl+Shift+D)",
                    ))
                    .clicked()
                {
                    self.page_action(PageAction::Delete);
                }
                ui.separator();
                // cỡ thumbnail (Ctrl + lăn chuột trên bảng cũng được)
                if ui
                    .small_button("−")
                    .on_hover_text(tr("Thumbnail nhỏ hơn", "Smaller thumbnails"))
                    .clicked()
                {
                    self.settings.thumb_size = (self.settings.thumb_size / 1.2).max(50.0);
                }
                if ui
                    .small_button("+")
                    .on_hover_text(tr("Thumbnail lớn hơn", "Larger thumbnails"))
                    .clicked()
                {
                    self.settings.thumb_size = (self.settings.thumb_size * 1.2).min(600.0);
                }
            });
        });
        ui.separator();
        // Ctrl + lăn chuột: đổi cỡ thumbnail
        let over = ctx
            .input(|i| i.pointer.hover_pos())
            .map(|p| panel_rect.contains(p))
            .unwrap_or(false);
        if over {
            let z = ctx.input(|i| {
                if i.modifiers.command {
                    i.zoom_delta()
                } else {
                    1.0
                }
            });
            if (z - 1.0).abs() > 1e-3 {
                self.settings.thumb_size = (self.settings.thumb_size * z).clamp(50.0, 600.0);
            }
        }
        let night = self.settings.night;
        let files_hover = self.files_hovering;
        let os_ptr = self.os_pointer;
        let has_clip = self.page_clip.is_some();
        let Some((tab, doc)) = cur!(self) else {
            ui.label(tr(
                "Kéo thả file PDF / ảnh vào đây.",
                "Drop PDF / image files here.",
            ));
            return;
        };
        let ed = &mut doc.ed;
        let doc_thumbs = &mut doc.thumbs;
        let n = ed.page_count();
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        // lưới: số cột theo bề rộng bảng; thumbnail không to quá bề rộng bảng
        let gap = 14.0;
        let avail = (ui.available_width() - 16.0).max(60.0);
        let cell_w = self.settings.thumb_size.min(avail).max(50.0);
        let cols = (((avail + gap) / (cell_w + gap)).floor() as usize).max(1);
        let used = cols as f32 * cell_w + (cols - 1) as f32 * gap;
        let left_pad = ((avail - used) / 2.0).max(0.0) + 8.0;
        let mut renders_left = 3;
        let mut rects: Vec<Rect> = Vec::with_capacity(n);
        let mut clicked: Option<usize> = None;
        let mut right_clicked: Option<usize> = None;
        let mut drag_start: Option<usize> = None;
        let mut action: Option<PageAction> = None;
        let ppp = ctx.pixels_per_point();
        let sel_count = tab.thumb_sel.len().max(1);

        let scroll = egui::ScrollArea::vertical()
            .id_salt(("thumbs", tab.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let origin = ui.cursor().min;
                let mut y = origin.y + 4.0;
                for row_start in (0..n).step_by(cols) {
                    let row: Vec<usize> = (row_start..(row_start + cols).min(n)).collect();
                    let sizes: Vec<Vec2> = row
                        .iter()
                        .map(|&i| {
                            let ar = ed
                                .geom(i)
                                .map(|g| g.disp_h / g.disp_w)
                                .unwrap_or(1.414)
                                .clamp(0.2, 5.0);
                            // khung vuông cell_w x cell_w: trang dọc theo chiều cao, trang ngang theo chiều rộng
                            if ar >= 1.0 {
                                Vec2::new(cell_w / ar, cell_w)
                            } else {
                                Vec2::new(cell_w, cell_w * ar)
                            }
                        })
                        .collect();
                    let row_h = sizes.iter().map(|s| s.y).fold(0.0, f32::max);
                    for (k, &i) in row.iter().enumerate() {
                        let cell_x = origin.x + left_pad + k as f32 * (cell_w + gap);
                        let sz = sizes[k];
                        let rect = Rect::from_min_size(
                            Pos2::new(cell_x + (cell_w - sz.x) / 2.0, y + (row_h - sz.y)),
                            sz,
                        );
                        rects.push(rect);
                        let hit = Rect::from_min_max(
                            Pos2::new(cell_x, y),
                            Pos2::new(cell_x + cell_w, y + row_h + LABEL_H),
                        );
                        let resp = ui.interact(
                            hit,
                            egui::Id::unique(("thumb", tab.id, i)),
                            Sense::click_and_drag(),
                        );
                        let selected = tab.thumb_sel.contains(&i);
                        if ui.is_rect_visible(hit) {
                            let ver = ed.page_versions.get(i).copied().unwrap_or(0);
                            let want_px = sz.x * ppp;
                            let need = doc_thumbs
                                .get(&i)
                                .map(|(v, nt, t)| {
                                    *v != ver
                                        || *nt != night
                                        || (t.resolution()[0] as f32) < want_px * 0.8
                                        || (t.resolution()[0] as f32) > want_px * 2.0
                                })
                                .unwrap_or(true);
                            if need && renders_left > 0 {
                                renders_left -= 1;
                                if let Ok(img) = ed.render(i, want_px.max(16.0) as u32) {
                                    let t = ctx.load_texture(
                                        format!("t{}_{}", tab.id, i),
                                        to_color_image_night(&img, night),
                                        egui::TextureOptions::LINEAR,
                                    );
                                    doc_thumbs.insert(i, (ver, night, t));
                                }
                            } else if need {
                                ctx.request_repaint();
                            }
                            let p = ui.painter();
                            if selected {
                                p.rect_filled(
                                    hit.expand(3.0),
                                    3.0,
                                    Color32::from_rgba_unmultiplied(40, 120, 230, 40),
                                );
                            } else if resp.hovered() {
                                p.rect_filled(
                                    hit.expand(3.0),
                                    3.0,
                                    Color32::from_rgba_unmultiplied(128, 128, 128, 30),
                                );
                            }
                            p.rect_filled(
                                rect,
                                0.0,
                                if night {
                                    Color32::from_gray(30)
                                } else {
                                    Color32::WHITE
                                },
                            );
                            if let Some((_, _, t)) = doc_thumbs.get(&i) {
                                p.image(
                                    t.id(),
                                    rect,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            let stroke = if selected {
                                Stroke::new(4.0, BLUE)
                            } else if i == tab.page {
                                Stroke::new(2.0, Color32::from_rgb(120, 170, 240))
                            } else {
                                Stroke::new(1.0, Color32::GRAY)
                            };
                            p.rect_stroke(rect, 0.0, stroke, StrokeKind::Outside);
                            p.text(
                                Pos2::new(cell_x + cell_w / 2.0, rect.bottom() + 4.0),
                                egui::Align2::CENTER_TOP,
                                format!("{}", i + 1),
                                egui::FontId::proportional(12.0),
                                if selected {
                                    BLUE
                                } else {
                                    ui.visuals().text_color()
                                },
                            );
                        }
                        if resp.clicked() {
                            clicked = Some(i);
                        }
                        if resp.double_clicked() {
                            clicked = Some(i);
                        }
                        if resp.secondary_clicked() {
                            right_clicked = Some(i);
                        }
                        if resp.drag_started() {
                            drag_start = Some(i);
                        }
                        resp.context_menu(|ui| {
                            ui.set_min_width(270.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} {}",
                                    sel_count,
                                    tr("trang đã chọn", "page(s) selected")
                                ))
                                .weak()
                                .small(),
                            );
                            if let Some(a) = super::pageops::menu_items(ui, true, has_clip) {
                                action = Some(a);
                                ui.close();
                            }
                        });
                    }
                    y += row_h + LABEL_H + gap;
                }
                ui.allocate_rect(
                    Rect::from_min_max(origin, Pos2::new(origin.x + avail, y)),
                    Sense::hover(),
                );
            });
        let _ = scroll;
        tab.thumb_rects = rects.clone();

        if let Some(i) = right_clicked {
            // chuột phải vào trang chưa chọn: chọn riêng trang đó
            if !tab.thumb_sel.contains(&i) {
                tab.thumb_sel = [i].into();
                tab.thumb_anchor = i;
                tab.page = i;
                tab.pending_scroll_to = Some(i);
            }
        }
        if let Some(i) = clicked {
            let (ctrl, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
            if ctrl {
                if !tab.thumb_sel.remove(&i) {
                    tab.thumb_sel.insert(i);
                }
                tab.thumb_anchor = i;
            } else if shift {
                let (a, b) = (tab.thumb_anchor.min(i), tab.thumb_anchor.max(i));
                tab.thumb_sel = (a..=b).collect();
            } else {
                tab.thumb_sel = [i].into();
                tab.thumb_anchor = i;
            }
            tab.page = i;
            tab.pending_scroll_to = Some(i);
            if tab.sel.as_ref().map(|s| s.page != i).unwrap_or(false) {
                tab.sel = None;
            }
        }
        // Ctrl+A trên bảng: chọn mọi trang
        if over
            && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A))
            && !ctx.egui_wants_keyboard_input()
        {
            tab.thumb_sel = (0..n).collect();
        }

        // kéo thumbnail để sắp xếp lại
        if let Some(i) = drag_start {
            if !tab.thumb_sel.contains(&i) {
                tab.thumb_sel = [i].into();
            }
            tab.thumb_drag = Some(tab.thumb_sel.iter().copied().collect());
        }
        let mut indicator: Option<usize> = None;
        let mut move_req: Option<(Vec<usize>, usize)> = None;
        if tab.thumb_drag.is_some() {
            if let Some(p) = pointer {
                indicator = Some(insert_index(&rects, p));
                // tự cuộn khi kéo sát mép
                if p.y > panel_rect.bottom() - 25.0 {
                    ui.scroll_with_delta(Vec2::new(0.0, -10.0));
                    ctx.request_repaint();
                } else if p.y < panel_rect.top() + 40.0 {
                    ui.scroll_with_delta(Vec2::new(0.0, 10.0));
                    ctx.request_repaint();
                }
            }
            if ctx.input(|i| i.pointer.any_released()) {
                let pages = tab.thumb_drag.take().unwrap();
                if let Some(to) = indicator {
                    move_req = Some((pages, to));
                }
                indicator = None;
            }
        }
        // file từ Explorer đang kéo vào: vạch chèn theo vị trí con trỏ
        if files_hover && let Some(p) = os_ptr.filter(|p| panel_rect.contains(*p)) {
            indicator = Some(insert_index(&rects, p));
        }
        if let Some(at) = indicator {
            let line = indicator_line(&rects, at, panel_rect);
            let p = ui.painter_at(panel_rect);
            let stroke = Stroke::new(3.0, Color32::from_rgb(230, 80, 30));
            p.line_segment(line, stroke);
            p.circle_filled(line[0], 4.0, stroke.color);
            if files_hover {
                p.text(
                    line[1] + Vec2::new(0.0, 4.0),
                    egui::Align2::CENTER_TOP,
                    format!("{} {}", tr("Chèn tại vị trí", "Insert at position"), at + 1),
                    egui::FontId::proportional(12.0),
                    stroke.color,
                );
            }
        }
        if let Some((pages, to)) = move_req {
            let r = ed.move_pages(&pages, to);
            match r {
                Ok(newidx) => {
                    tab.thumb_sel = newidx.iter().copied().collect();
                    if let Some(&f) = newidx.first() {
                        tab.page = f;
                    }
                    tab.after_doc_change(ed);
                }
                Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
            }
        }
        if let Some(a) = action {
            self.page_action(a);
        }
    }
}
