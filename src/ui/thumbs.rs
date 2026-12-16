//! Bảng Thumbnails: chọn, sắp xếp trang, và chèn file kéo từ Explorer vào đúng chỗ con trỏ.

use super::i18n::tr;
use super::util::to_color_image_night;
use super::App;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

/// Chỉ số chèn ứng với điểm `p`, dựa trên khung các thumbnail.
pub fn insert_index(rects: &[Rect], p: Pos2) -> usize {
    for (i, r) in rects.iter().enumerate() {
        if p.y < r.center().y {
            return i;
        }
    }
    rects.len()
}

impl App {
    pub(super) fn thumbnails(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let panel_rect = ui.max_rect();
        self.thumb_panel_rect = Some(panel_rect);
        ui.horizontal(|ui| {
            ui.strong(tr("Trang", "Pages"));
            ui.add_enabled_ui(self.has_doc(), |ui| {
                ui.menu_button(tr("Tuỳ chọn ▾", "Options ▾"), |ui| self.page_ops_buttons(ui));
                if ui.small_button("⟲").on_hover_text(tr("Xoay trái", "Rotate left")).clicked() {
                    self.rotate_pages(false);
                }
                if ui.small_button("⟳").on_hover_text(tr("Xoay phải", "Rotate right")).clicked() {
                    self.rotate_pages(true);
                }
                if ui.small_button("🗑").on_hover_text(tr("Xoá trang", "Delete pages")).clicked() {
                    self.delete_pages();
                }
            });
        });
        ui.separator();
        let night = self.settings.night;
        let files_hover = self.files_hovering;
        let os_ptr = self.os_pointer;
        let Some((tab, doc)) = cur!(self) else {
            ui.label(tr("Kéo thả file PDF / ảnh vào đây.", "Drop PDF / image files here."));
            return;
        };
        let ed = &mut doc.ed;
        let doc_thumbs = &mut doc.thumbs;
        let n = ed.page_count();
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let thumb_w = (ui.available_width() - 30.0).clamp(60.0, 400.0);
        let mut renders_left = 3;
        let mut rects: Vec<Rect> = Vec::with_capacity(n);
        let mut clicked: Option<usize> = None;
        let mut drag_start: Option<usize> = None;
        let ppp = ctx.pixels_per_point();

        egui::ScrollArea::vertical().id_salt(("thumbs", tab.id)).auto_shrink([false, false]).show(ui, |ui| {
            for i in 0..n {
                let ar = ed.geom(i).map(|g| g.disp_h / g.disp_w).unwrap_or(1.414).clamp(0.2, 5.0);
                let size = Vec2::new(thumb_w, thumb_w * ar);
                ui.vertical_centered(|ui| {
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                    rects.push(rect);
                    if ui.is_rect_visible(rect) {
                        let ver = ed.page_versions.get(i).copied().unwrap_or(0);
                        let need = doc_thumbs.get(&i).map(|(v, nt, _)| *v != ver || *nt != night).unwrap_or(true);
                        if need && renders_left > 0 {
                            renders_left -= 1;
                            if let Ok(img) = ed.render(i, (thumb_w * ppp) as u32) {
                                let t = ctx.load_texture(format!("t{}_{}", tab.id, i), to_color_image_night(&img, night), egui::TextureOptions::LINEAR);
                                doc_thumbs.insert(i, (ver, night, t));
                            }
                        } else if need {
                            ctx.request_repaint();
                        }
                        let p = ui.painter();
                        p.rect_filled(rect, 0.0, if night { Color32::from_gray(30) } else { Color32::WHITE });
                        if let Some((_, _, t)) = doc_thumbs.get(&i) {
                            p.image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                        }
                        let stroke = if tab.thumb_sel.contains(&i) {
                            Stroke::new(3.0, Color32::from_rgb(40, 120, 230))
                        } else if i == tab.page {
                            Stroke::new(2.0, Color32::from_rgb(120, 170, 240))
                        } else {
                            Stroke::new(1.0, Color32::GRAY)
                        };
                        p.rect_stroke(rect, 0.0, stroke, StrokeKind::Outside);
                    }
                    if resp.clicked() {
                        clicked = Some(i);
                    }
                    if resp.drag_started() {
                        drag_start = Some(i);
                    }
                    ui.label(format!("{}", i + 1));
                });
                ui.add_space(4.0);
            }
        });
        tab.thumb_rects = rects.clone();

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
        if files_hover {
            if let Some(p) = os_ptr.filter(|p| panel_rect.contains(*p)) {
                indicator = Some(insert_index(&rects, p));
            }
        }
        if let Some(at) = indicator {
            let y = if at < rects.len() {
                rects[at].top() - 3.0
            } else {
                rects.last().map(|r| r.bottom() + 14.0).unwrap_or(panel_rect.top() + 40.0)
            };
            let p = ui.painter_at(panel_rect);
            let stroke = Stroke::new(3.0, Color32::from_rgb(230, 80, 30));
            p.line_segment([Pos2::new(panel_rect.left() + 4.0, y), Pos2::new(panel_rect.right() - 4.0, y)], stroke);
            p.circle_filled(Pos2::new(panel_rect.left() + 6.0, y), 4.0, stroke.color);
            if files_hover {
                p.text(
                    Pos2::new(panel_rect.center().x, y - 4.0),
                    egui::Align2::CENTER_BOTTOM,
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
    }
}
