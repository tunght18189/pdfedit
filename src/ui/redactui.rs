//! Bôi đen (redaction): vẽ vùng chờ, thanh áp dụng và hộp xác nhận.
//!
//! Vùng mới đánh dấu chưa xoá gì cả. Thanh nổi ở đáy khung xem luôn hiện khi còn vùng chờ, để không
//! ai gửi nhầm file mới chỉ đánh dấu.

use super::i18n::tr;
use super::tab::{d2s, view_geom};
use super::{App, Tool};
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};
use pdfedit::engine::{Editor, RedactMark};
use pdfedit::geom::Region;

const RED: Color32 = Color32::from_rgb(220, 30, 30);

/// Vẽ các vùng chờ trên trang `page` (viền đỏ, nền mờ: vẫn đọc được chữ bên dưới).
pub fn paint_marks(p: &Painter, ed: &Editor, page: usize, screen: Rect, zoom: f32, rot: u8) {
    let mut marks = ed
        .redact_marks()
        .iter()
        .filter(|m| m.page == page)
        .peekable();
    if marks.peek().is_none() {
        return;
    }
    let Ok(g) = view_geom(ed, page, rot) else {
        return;
    };
    let at = |x: f32, y: f32| {
        let (x, y) = g.to_disp.apply(x, y);
        d2s(screen, zoom, Pos2::new(x, y))
    };
    let stroke = Stroke::new(1.5, RED);
    for m in marks {
        match &m.region {
            Region::Rect(r) => {
                let r = Rect::from_two_pos(at(r.x0, r.y0), at(r.x1, r.y1));
                p.rect_filled(r, 0.0, Color32::from_black_alpha(90));
                p.rect_stroke(r, 0.0, stroke, StrokeKind::Middle);
            }
            Region::Poly(v) => {
                let v = v.iter().map(|&(x, y)| at(x, y)).collect();
                p.add(Shape::closed_line(v, Stroke::new(2.5, RED)));
            }
        }
    }
}

impl App {
    pub(super) fn add_redact_marks(&mut self, marks: Vec<RedactMark>) {
        let Some((_, d)) = cur!(self) else { return };
        let n = d.ed.add_redact_marks(marks);
        if n > 0 {
            self.status = format!(
                "{} {n} {}",
                tr("Đã đánh dấu", "Marked"),
                tr(
                    "vùng. Chưa xoá gì: bấm Áp dụng để bôi đen thật.",
                    "area(s). Nothing is removed yet: press Apply to redact.",
                )
            );
        }
    }

    pub(super) fn clear_redact_marks(&mut self) {
        if let Some((_, d)) = cur!(self) {
            d.ed.clear_redact_marks();
            self.status = tr("Đã bỏ mọi vùng đánh dấu.", "All marks cleared.").into();
        }
    }

    /// Đánh dấu mọi kết quả tìm kiếm của tab hiện tại.
    pub(super) fn redact_find_hits(&mut self) {
        let marks = cur_ref!(self)
            .map(|(t, _)| {
                t.find
                    .hits
                    .iter()
                    .flat_map(|h| {
                        h.rects.iter().map(|r| RedactMark {
                            page: h.page,
                            region: Region::Rect(*r),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.add_redact_marks(marks);
    }

    /// Thanh nổi khi còn vùng chờ bôi đen.
    pub(super) fn redact_bar(&mut self, ctx: &egui::Context) {
        let n = cur_ref!(self).map_or(0, |(_, d)| d.ed.redact_marks().len());
        if n == 0 {
            self.redact_confirm = false;
            return;
        }
        let view = self
            .panes
            .get(self.focus)
            .and_then(|p| p.view_rect)
            .unwrap_or_else(|| ctx.content_rect());
        egui::Area::new(egui::Id::unique("redact_bar"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(view.center().x, view.bottom() - 22.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            RED,
                            format!(
                                "■ {n} {}",
                                tr(
                                    "vùng chờ bôi đen (chưa xoá gì)",
                                    "area(s) marked, not removed yet"
                                )
                            ),
                        );
                        if ui.button(tr("Áp dụng…", "Apply…")).clicked() {
                            self.redact_confirm = true;
                        }
                        if ui.button(tr("Bỏ hết", "Clear all")).clicked() {
                            self.clear_redact_marks();
                        }
                    });
                });
            });
    }

    pub(super) fn redact_dialog(&mut self, ctx: &egui::Context) {
        if !self.redact_confirm {
            return;
        }
        let Some(n) = cur_ref!(self).map(|(_, d)| d.ed.redact_marks().len()) else {
            self.redact_confirm = false;
            return;
        };
        // ô sửa chữ còn mở: đổi công cụ để nó được ghi trước, không ghi đè lại sau khi bôi đen
        if self.text_edit.is_some() {
            self.set_tool(Tool::Redact);
            ctx.request_repaint();
        }
        let mut choice = None;
        egui::Window::new(tr("Áp dụng bôi đen", "Apply redactions"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(480.0);
                ui.label(format!(
                    "{} {n} {}",
                    tr("Gỡ hẳn nội dung trong", "Permanently remove the content of"),
                    tr(
                        "vùng: chữ, ảnh, hình vẽ, chú thích, liên kết và ô biểu mẫu chạm vào vùng.",
                        "area(s): text, images, drawings, and any comment, link or form field touching them.",
                    )
                ));
                ui.add_space(4.0);
                ui.label(tr(
                    "• Dòng chữ bị vùng cắt ngang sẽ thành ảnh; phần còn lại vẫn tìm và chép được.\n• Thẻ trợ năng (tagged PDF) của cả tài liệu bị gỡ vì có chép lại chữ.\n• KHÔNG tự xoá ở: tiêu đề mục lục, thuộc tính tài liệu, file đính kèm.",
                    "• Text lines cut by an area become images; the rest stays searchable.\n• Accessibility tags of the whole document are removed because they repeat the text.\n• NOT cleaned: bookmark titles, document properties, attachments.",
                ));
                ui.add_space(4.0);
                ui.label(tr(
                    "Có thể hoàn tác cho tới khi đóng file. File trên đĩa chỉ đổi khi bạn lưu; nên dùng Lưu thành để giữ bản gốc.",
                    "You can undo until the file is closed. The file on disk changes only when you save; use Save as to keep the original.",
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(tr("Bôi đen", "Redact")).clicked() {
                        choice = Some(true);
                    }
                    if ui.button(tr("Huỷ", "Cancel")).clicked() {
                        choice = Some(false);
                    }
                });
            });
        let Some(go) = choice else { return };
        self.redact_confirm = false;
        if !go || self.text_edit.is_some() {
            return;
        }
        let Some((t, d)) = cur!(self) else { return };
        let r = d.ed.apply_redactions();
        t.after_doc_change(&d.ed);
        if let Some(r) = self.report(r) {
            self.status = format!(
                "{} {} {} {} {}.",
                tr("Đã bôi đen", "Redacted"),
                r.areas,
                tr("vùng trên", "area(s) on"),
                r.pages,
                tr("trang", "page(s)"),
            );
            if r.rasterized > 0 {
                self.status += &format!(
                    " {} {}.",
                    r.rasterized,
                    tr(
                        "trang phải chuyển hẳn thành ảnh để chắc chắn không sót chữ",
                        "page(s) were turned into images to make sure no text is left",
                    )
                );
            }
        }
    }
}
