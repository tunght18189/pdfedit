//! Công cụ Sửa chữ (Edit Text): bấm vào một dòng chữ để sửa ngay tại chỗ, bấm vào chỗ trống để
//! thêm chữ mới cùng kiểu với chữ xung quanh. Chữ mới giữ font, cỡ, màu, căn lề của dòng / ô và
//! được co cho vừa khung (bảng, ô, form) thay vì tràn qua đường kẻ.

use super::i18n::tr;
use super::tab::{Tab, d2s, view_geom};
use eframe::egui::{self, Color32, Key, Pos2, Rect, Stroke, StrokeKind, Vec2};
use pdfedit::engine::{Editor, TextAlign, TextEditInfo, TextGroup, TextOptions, TextPara, TextRun};
use pdfedit::geom::R;

const BLUE: Color32 = Color32::from_rgb(40, 120, 230);

/// Trạng thái ô sửa chữ đang mở.
pub struct TextEditState {
    pub tab_id: u64,
    pub page: usize,
    /// None = thêm chữ mới
    pub group: Option<TextGroup>,
    /// sửa cả đoạn văn (nhiều dòng, tự xuống dòng)
    pub para: Option<TextPara>,
    /// gốc chữ mới (x, đường chân chữ), toạ độ trang
    pub origin: (f32, f32),
    pub style: TextRun,
    /// căn lề chữ mới (theo cột của bảng)
    align: Option<TextAlign>,
    pub buf: String,
    pub size: f32,
    pub fit: bool,
    /// font máy chọn thay font gốc
    pub font: Option<&'static str>,
    /// bấm vào trang scan chưa có lớp chữ
    pub scan_hint: bool,
    focus_once: bool,
    /// có nguồn AI để hiện nút ✨ AI
    pub ai_on: bool,
    /// AI đang viết lại chữ của ô
    pub ai_busy: bool,
    /// số thứ tự lần mở ô sửa (để egui không dùng lại kích thước ô cũ)
    serial: u64,
}

fn next_serial() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

pub enum Outcome {
    None,
    Commit,
    Cancel,
    /// mở hộp thoại OCR cho trang này
    Ocr,
    /// nhờ AI sửa / viết lại / dịch chữ trong ô
    Ai(pdfedit::ai::tasks::TextTask),
}

impl TextEditState {
    pub fn serial(&self) -> u64 {
        self.serial
    }
    /// Mở ô sửa tại điểm (x, y) toạ độ trang: chữ có sẵn thì sửa, chỗ trống thì thêm chữ mới.
    /// `whole_para`: bấm vào đoạn nhiều dòng thì sửa cả đoạn (giữ Alt để chỉ sửa một dòng).
    pub fn start(
        ed: &Editor,
        tab_id: u64,
        page: usize,
        x: f32,
        y: f32,
        fit: bool,
        whole_para: bool,
    ) -> TextEditState {
        if let Some(p) = ed
            .paragraph_at(page, x, y)
            .filter(|p| whole_para && p.lines.len() > 1)
        {
            let style = p.style.clone();
            return TextEditState {
                tab_id,
                page,
                origin: (p.bounds.x0, style.matrix.f),
                size: style.size,
                buf: p.text.clone(),
                style,
                align: Some(p.align),
                group: None,
                para: Some(p),
                fit,
                font: None,
                scan_hint: false,
                focus_once: true,
                ai_on: false,
                ai_busy: false,
                serial: next_serial(),
            };
        }
        if let Some(g) = ed.text_group_at(page, x, y) {
            let style = g.style.clone();
            return TextEditState {
                tab_id,
                page,
                origin: (g.bounds.x0, g.style.matrix.f),
                size: style.size,
                buf: g.text.trim_end().to_string(),
                style,
                align: Some(ed.group_align(&g)),
                group: Some(g),
                para: None,
                fit,
                font: None,
                scan_hint: false,
                focus_once: true,
                ai_on: false,
                ai_busy: false,
                serial: next_serial(),
            };
        }
        let (style, base) = ed.style_near(page, x, y).unwrap_or_else(|| {
            let s = TextRun::default_style();
            let b = y - s.size * 0.35;
            (s, b)
        });
        let (ox, ob, align) = ed.suggest_text_origin(page, x, y, &style, base);
        TextEditState {
            tab_id,
            page,
            group: None,
            para: None,
            origin: (ox, ob),
            size: style.size,
            style,
            align,
            buf: String::new(),
            fit,
            font: None,
            scan_hint: ed.page_is_scan(page) && !ed.has_ocr_layer(page),
            focus_once: true,
            ai_on: false,
            ai_busy: false,
            serial: next_serial(),
        }
    }

    /// Khung (toạ độ trang) của ô sửa.
    fn page_rect(&self) -> R {
        if let Some(p) = &self.para {
            return p.bounds;
        }
        match &self.group {
            Some(g) => g.bounds,
            None => {
                let (x, b) = self.origin;
                let s = self.size;
                let w = s * 6.0;
                let x0 = match self.align {
                    Some(TextAlign::Right) => x - w,
                    Some(TextAlign::Center) => x - w / 2.0,
                    _ => x,
                };
                R {
                    x0,
                    y0: b - s * 0.25,
                    x1: x0 + w,
                    y1: b + s * 0.95,
                }
            }
        }
    }

    fn changed(&self) -> bool {
        if self.font.is_some() && !self.buf.trim().is_empty() {
            return true;
        }
        if let Some(p) = &self.para {
            return self.buf.trim_end() != p.text.trim_end()
                || (self.size - p.style.size).abs() > 0.01;
        }
        match &self.group {
            Some(g) => self.buf != g.text.trim_end() || (self.size - g.style.size).abs() > 0.01,
            None => !self.buf.trim().is_empty(),
        }
    }

    /// Ghi thay đổi vào tài liệu. Trả về thông báo trạng thái.
    pub fn commit(self, ed: &mut Editor, tab: &mut Tab) -> Option<String> {
        if !self.changed() {
            return None;
        }
        let opt = TextOptions {
            fit: self.fit,
            size: ((self.size - self.style.size).abs() > 0.01).then_some(self.size),
            align: self.align,
            font: self.font,
        };
        let r = match (&self.para, &self.group) {
            (Some(p), _) => ed.replace_paragraph(p, self.buf.trim_end(), opt),
            (None, Some(g)) => ed.replace_text(g, &self.buf, opt),
            (None, None) => ed.add_text(
                self.page,
                self.origin.0,
                self.origin.1,
                &self.style,
                &self.buf,
                opt,
            ),
        };
        tab.sel = None;
        tab.after_doc_change(ed);
        Some(match r {
            Ok(info) => describe(
                &info,
                (self.group.is_some() || self.para.is_some()) && self.buf.trim().is_empty(),
            ),
            Err(e) => format!("{}: {e}", tr("Lỗi sửa chữ", "Text edit error")),
        })
    }

    /// Vẽ ô sửa chữ nổi trên trang. `page_screen` = khung màn hình của trang.
    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        ed: &Editor,
        rot: u8,
        page_screen: Rect,
        zoom: f32,
    ) -> Outcome {
        let Ok(g) = view_geom(ed, self.page, rot) else {
            return Outcome::Cancel;
        };
        let b = self.page_rect().transform(&g.to_disp);
        let r = Rect::from_two_pos(
            d2s(page_screen, zoom, Pos2::new(b.x0, b.y0)),
            d2s(page_screen, zoom, Pos2::new(b.x1, b.y1)),
        );
        let font_px = (self.size * zoom).clamp(6.0, 200.0);
        let c = self.style.color;
        let color = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], 255);
        let font = if self.style.fixed {
            egui::FontId::monospace(font_px)
        } else {
            egui::FontId::proportional(font_px)
        };
        let mut out = Outcome::None;
        // ô sửa bám theo mép căn lề của chữ (trái / giữa / phải), không bị đẩy vào trong màn hình
        let (pivot, anchor, align) = match self.align {
            Some(TextAlign::Right) => (
                egui::Align2::RIGHT_TOP,
                r.right_top() + Vec2::new(3.0, -3.0),
                egui::Align2::RIGHT_CENTER,
            ),
            Some(TextAlign::Center) => (
                egui::Align2::CENTER_TOP,
                r.center_top() - Vec2::new(0.0, 3.0),
                egui::Align2::CENTER_CENTER,
            ),
            _ => (
                egui::Align2::LEFT_TOP,
                r.left_top() - Vec2::new(3.0, 3.0),
                egui::Align2::LEFT_CENTER,
            ),
        };
        super::util::ensure_cjk(ctx, &self.buf);
        let edit = egui::Area::new(egui::Id::unique(("textedit", self.tab_id, self.serial)))
            .fixed_pos(anchor)
            .pivot(pivot)
            .constrain(false)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .stroke(Stroke::new(1.5, BLUE))
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        let multi = self.para.is_some();
                        if multi {
                            ui.set_width(r.width().max(font_px * 4.0) + 2.0);
                        }
                        let te = if multi {
                            let rows = self.para.as_ref().map(|p| p.lines.len()).unwrap_or(2);
                            egui::TextEdit::multiline(&mut self.buf)
                                .desired_rows(rows)
                                .align(egui::Align2([align.x(), egui::Align::TOP]))
                        } else {
                            egui::TextEdit::singleline(&mut self.buf).align(align)
                        };
                        let te = te
                            .font(font)
                            .text_color(color)
                            .frame(egui::Frame::NONE)
                            .margin(Vec2::ZERO)
                            .desired_width(r.width().max(font_px * 4.0) + 2.0);
                        let resp = ui.add(te);
                        if self.focus_once {
                            resp.request_focus();
                            if let Some(mut st) = egui::TextEdit::load_state(ctx, resp.id) {
                                let n = self.buf.chars().count();
                                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(0),
                                    egui::text::CCursor::new(n),
                                )));
                                st.store(ctx, resp.id);
                            }
                            self.focus_once = false;
                        }
                        if ctx.input(|i| i.key_pressed(Key::Escape)) {
                            out = Outcome::Cancel;
                        } else if (multi
                            && ctx.input(|i| i.key_pressed(Key::Enter) && i.modifiers.command))
                            || (!multi
                                && resp.lost_focus()
                                && ctx.input(|i| i.key_pressed(Key::Enter)))
                        {
                            out = Outcome::Commit;
                        }
                    });
            });
        // thanh thông tin: font, cỡ chữ, giữ khung, OK / Huỷ (ngay dưới ô sửa)
        let er = edit.response.rect;
        egui::Area::new(egui::Id::unique(("textedit_bar", self.tab_id, self.serial)))
            .fixed_pos(Pos2::new(er.left(), er.bottom() + 2.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if self.style.invisible {
                            ui.label(egui::RichText::new(tr("Chữ OCR trên ảnh scan", "OCR text on scan")).small().color(Color32::from_rgb(230, 160, 40)))
                                .on_hover_text(tr("Khi áp dụng, chữ cũ trên ảnh được xoá (tô màu giấy) và chữ mới hiện ra với màu mực của ảnh.", "On apply, the old text is erased from the image (paper colour) and the new text is shown in the ink colour of the scan."));
                        } else {
                            ui.label(egui::RichText::new(self.style.describe()).small());
                        }
                        ui.separator();
                        let cur = self.font.unwrap_or(if self.style.invisible { pdfedit::engine::OCR_FONT } else { "" });
                        egui::ComboBox::from_id_salt(("te_font", self.serial))
                            .selected_text(if cur.is_empty() { tr("Font gốc", "Original font") } else { cur })
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                if ui.selectable_label(self.font.is_none(), tr("Font gốc", "Original font")).clicked() {
                                    self.font = None;
                                }
                                for f in ["Times New Roman", "Arial", "Tahoma", "Verdana", "Calibri", "Segoe UI", "Cambria", "Courier New"] {
                                    if ui.selectable_label(self.font == Some(f), f).clicked() {
                                        self.font = Some(f);
                                    }
                                }
                            });
                        ui.label(tr("Cỡ", "Size"));
                        ui.add(egui::DragValue::new(&mut self.size).range(2.0..=400.0).speed(0.1).max_decimals(1).suffix(" pt"));
                        ui.checkbox(&mut self.fit, tr("Giữ khung", "Keep in frame"))
                            .on_hover_text(tr("Co chữ cho vừa ô / khung, không tràn qua đường kẻ", "Condense text to fit its cell / frame instead of overflowing"));
                        if self.scan_hint {
                            ui.separator();
                            if ui
                                .button(egui::RichText::new(tr("🔍 OCR trang này", "🔍 OCR this page")).color(Color32::from_rgb(230, 160, 40)))
                                .on_hover_text(tr("Trang này là ảnh scan, chưa có lớp chữ. Nhận dạng chữ để sửa được chữ trên ảnh.", "This page is a scan without a text layer. Run OCR to edit the text on the image."))
                                .clicked()
                            {
                                out = Outcome::Ocr;
                            }
                        }
                        if let Some(p) = &self.para {
                            ui.separator();
                            ui.label(egui::RichText::new(format!("{} {} {}", tr("Đoạn", "Paragraph"), p.lines.len(), tr("dòng", "lines"))).small())
                                .on_hover_text(tr("Chữ tự xuống dòng theo lề cũ. Enter: xuống dòng, Ctrl+Enter: áp dụng. Giữ Alt khi bấm để chỉ sửa một dòng.", "Text re-wraps within the old margins. Enter: new line, Ctrl+Enter: apply. Hold Alt while clicking to edit one line only."));
                        }
                        if self.ai_on {
                            ui.separator();
                            if let Some(t) = super::aiui::text_menu(ui, self.ai_busy) {
                                out = Outcome::Ai(t);
                            }
                        }
                        let apply_tip = if self.para.is_some() { tr("Áp dụng (Ctrl+Enter)", "Apply (Ctrl+Enter)") } else { tr("Áp dụng (Enter)", "Apply (Enter)") };
                        if ui.button("✔").on_hover_text(apply_tip).clicked() {
                            out = Outcome::Commit;
                        }
                        if ui.button("✖").on_hover_text(tr("Huỷ (Esc)", "Cancel (Esc)")).clicked() {
                            out = Outcome::Cancel;
                        }
                    });
                });
            });
        out
    }
}

fn describe(info: &TextEditInfo, deleted: bool) -> String {
    if deleted {
        return tr("Đã xoá dòng chữ.", "Text deleted.").into();
    }
    let mut s = tr("Đã sửa chữ", "Text updated").to_string();
    if let Some(f) = &info.substituted {
        s.push_str(&format!(" — {} {f}", tr("font", "font")));
    }
    if info.hscale < 0.999 {
        s.push_str(&format!(
            " — {} {:.0}%",
            tr("co ngang", "condensed"),
            info.hscale * 100.0
        ));
    }
    if info.shrink < 0.999 {
        s.push_str(&format!(
            " — {} {:.0}%",
            tr("thu nhỏ", "shrunk"),
            info.shrink * 100.0
        ));
    }
    if info.lines > 1 {
        s.push_str(&format!(" — {} {}", info.lines, tr("dòng", "lines")));
    }
    if info.overflow {
        s.push_str(tr(
            " — đoạn vẫn dài hơn chỗ trống",
            " — paragraph still longer than the free space",
        ));
    }
    if let Some(a) = info.align {
        let t = match a {
            TextAlign::Left => tr("căn trái", "left aligned"),
            TextAlign::Center => tr("căn giữa", "centred"),
            TextAlign::Right => tr("căn phải", "right aligned"),
        };
        s.push_str(&format!(" — {t}"));
    }
    s
}

thread_local! {
    static ALT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Phím Alt đang giữ (đặt mỗi khung hình từ vùng xem trang).
pub fn set_alt(v: bool) {
    ALT.with(|a| a.set(v));
}
fn ctx_alt() -> bool {
    ALT.with(|a| a.get())
}

/// Tô sáng dòng chữ dưới con trỏ khi dùng công cụ Sửa chữ.
pub fn hover_highlight(
    painter: &egui::Painter,
    ed: &Editor,
    rot: u8,
    page: usize,
    disp: Pos2,
    page_screen: Rect,
    zoom: f32,
) -> bool {
    let Ok(g) = view_geom(ed, page, rot) else {
        return false;
    };
    let (px, py) = g.to_page.apply(disp.x, disp.y);
    let whole = !ctx_alt();
    let bounds = match ed
        .paragraph_hover(page, px, py)
        .filter(|p| whole && p.lines.len() > 1)
    {
        Some(p) => p.bounds,
        None => match ed.text_group_hover(page, px, py) {
            Some(gr) => gr.bounds,
            None => return false,
        },
    };
    let b = bounds.transform(&g.to_disp);
    let r = Rect::from_two_pos(
        d2s(page_screen, zoom, Pos2::new(b.x0, b.y0)),
        d2s(page_screen, zoom, Pos2::new(b.x1, b.y1)),
    )
    .expand(2.0);
    painter.rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(40, 120, 230, 30));
    painter.rect_stroke(r, 2.0, Stroke::new(1.0, BLUE), StrokeKind::Outside);
    true
}
