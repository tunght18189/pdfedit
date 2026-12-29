//! Menu chuột phải (giống Bluebeam Revu): trên đối tượng đang chọn, hoặc trên trang.

use super::i18n::tr;
use super::tab::view_geom;
use super::util::{downscale, save_dialog, set_system_clipboard};
use super::{App, Tool, view};
use eframe::egui::{self, Vec2};
use pdfedit::engine::ZOrder;
use pdfedit::geom::Affine;

/// Hộp thoại thuộc tính: vị trí, kích thước, góc xoay (đơn vị mm, gốc góc trên-trái trang).
pub struct PropsDialog {
    pub page: usize,
    pub index: usize,
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
    pub angle: f32,
}

const MM: f32 = 25.4 / 72.0;

impl App {
    /// Gọi khi bấm phải trên vùng xem: chọn đối tượng dưới con trỏ (nếu có).
    pub(super) fn on_secondary_click(&mut self, ctx: &egui::Context, alt: bool) {
        let Some((tab, doc)) = cur!(self) else { return };
        self.ctx_point = tab.hover;
        let Some((pg, d)) = tab.hover else { return };
        let Ok(g) = view_geom(&doc.ed, pg, tab.view_rot) else {
            return;
        };
        let (px, py) = g.to_page.apply(d.x, d.y);
        if self.tool == Tool::SelectText {
            Self::text_secondary_click(tab, &doc.ed, pg, px, py);
            return;
        }
        // bấm phải bên trong đối tượng đang chọn: giữ nguyên
        if let Some(s) = &tab.sel
            && s.page == pg
        {
            let (u, v) = s.frame.invert().apply(px, py);
            if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                return;
            }
        }
        if super::annotui::select_at(tab, &doc.ed, pg, d, tab.zoom, tab.view_rot) {
            tab.sel = None;
            if !matches!(self.tool, Tool::Select | Tool::Pan) {
                self.tool = Tool::Select;
            }
            return;
        }
        match doc.ed.hit_test(pg, px, py, alt) {
            Some(info) => {
                tab.sel = Some(view::make_selection(ctx, &doc.ed, tab.id, pg, &info));
                if !matches!(self.tool, Tool::Select | Tool::Pan) {
                    self.tool = Tool::Select;
                }
            }
            None => tab.sel = None,
        }
    }

    pub(super) fn context_menu_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(250.0);
        if self.tool == Tool::SelectText && self.text_context_menu(ui, ctx) {
            return;
        }
        self.link_items(ui, ctx);
        let Some((tab, doc)) = cur_ref!(self) else {
            return;
        };
        let sel = tab.sel.as_ref().map(|s| (s.page, s.index));
        let has_clip = self.clip.is_some();
        let page = self.ctx_point.map(|(p, _)| p).unwrap_or(tab.page);
        let (cu, cr) = (doc.ed.can_undo(), doc.ed.can_redo());

        let item = |ui: &mut egui::Ui, text: &str, key: &str| -> bool {
            let b = egui::Button::new(text).shortcut_text(key);
            ui.add(b).clicked()
        };

        // chú thích đang chọn
        if let Some(apg) = tab.asel.as_ref().map(|s| s.page) {
            if item(
                ui,
                tr("✎ Sửa nội dung…", "✎ Edit text…"),
                tr("bấm đúp", "double-click"),
            ) {
                self.edit_selected_annot_text();
                ui.close();
            }
            if item(ui, tr("✖ Xoá chú thích", "✖ Delete comment"), "Del") {
                self.delete_selected_annot();
                ui.close();
            }
            ui.separator();
            if item(
                ui,
                tr(
                    "Gộp mọi chú thích của trang vào trang",
                    "Flatten all comments on this page",
                ),
                "",
            ) {
                self.flatten_page_annots(apg);
                ui.close();
            }
            return;
        }

        if let Some((pg, idx)) = sel {
            let can_flatten = doc.ed.can_flatten(pg, idx);
            if item(ui, tr("✂ Cắt", "✂ Cut"), "Ctrl+X") {
                if self.copy_selected() {
                    self.delete_selected();
                }
                ui.close();
            }
            if item(ui, tr("⎘ Sao chép", "⎘ Copy"), "Ctrl+C") {
                self.copy_selected();
                ui.close();
            }
            if ui
                .add_enabled(
                    has_clip,
                    egui::Button::new(tr("📋 Dán", "📋 Paste")).shortcut_text("Ctrl+V"),
                )
                .clicked()
            {
                self.paste_at_ctx(ctx);
                ui.close();
            }
            if item(ui, tr("✖ Xoá", "✖ Delete"), "Del") {
                self.delete_selected();
                ui.close();
            }
            ui.separator();
            ui.menu_button(tr("Thứ tự", "Order"), |ui| {
                for (o, vi, en) in [
                    (ZOrder::Front, "⏫ Đưa lên trên cùng", "⏫ Bring to front"),
                    (ZOrder::Forward, "🔼 Đưa lên một lớp", "🔼 Bring forward"),
                    (ZOrder::Backward, "🔽 Đưa xuống một lớp", "🔽 Send backward"),
                    (ZOrder::Back, "⏬ Đưa xuống dưới cùng", "⏬ Send to back"),
                ] {
                    if ui.button(tr(vi, en)).clicked() {
                        self.reorder_selected(ctx, o);
                        ui.close();
                    }
                }
            });
            ui.menu_button(tr("Xoay / Lật", "Rotate / Flip"), |ui| {
                if item(
                    ui,
                    tr("⟳ Xoay phải 90°", "⟳ Rotate 90° clockwise"),
                    "Ctrl+R",
                ) {
                    self.rotate_selected(ctx, -90.0);
                    ui.close();
                }
                if ui
                    .button(tr("⟲ Xoay trái 90°", "⟲ Rotate 90° counter-clockwise"))
                    .clicked()
                {
                    self.rotate_selected(ctx, 90.0);
                    ui.close();
                }
                if ui.button(tr("Xoay 180°", "Rotate 180°")).clicked() {
                    self.rotate_selected(ctx, 180.0);
                    ui.close();
                }
                ui.separator();
                if ui.button(tr("⇔ Lật ngang", "⇔ Flip horizontal")).clicked() {
                    self.flip_selected(ctx, true);
                    ui.close();
                }
                if ui.button(tr("⇕ Lật dọc", "⇕ Flip vertical")).clicked() {
                    self.flip_selected(ctx, false);
                    ui.close();
                }
            });
            ui.separator();
            let fl = ui
                .add_enabled(can_flatten, egui::Button::new(tr("⬇ Flatten – gộp vào trang", "⬇ Flatten into page")))
                .on_hover_text(tr(
                    "Vẽ đối tượng hẳn vào ảnh scan bên dưới. Sau đó không còn chọn, di chuyển hay xoá riêng được (Ctrl+Z để hoàn tác).",
                    "Burn the object into the scanned image below it. It can no longer be selected, moved or deleted on its own (Ctrl+Z to undo).",
                ))
                .on_disabled_hover_text(tr("Không có ảnh scan bên dưới để gộp vào.", "There is no scanned image below to flatten into."));
            if fl.clicked() {
                self.flatten_selected();
                ui.close();
            }
            ui.menu_button(tr("Flatten khác", "Flatten more"), |ui| {
                if ui
                    .button(tr(
                        "Gộp mọi đối tượng trên trang này",
                        "Flatten all objects on this page",
                    ))
                    .clicked()
                {
                    self.flatten_page(pg);
                    ui.close();
                }
                if ui
                    .button(tr(
                        "Gộp mọi đối tượng trên mọi trang",
                        "Flatten all objects on all pages",
                    ))
                    .clicked()
                {
                    self.flatten_all();
                    ui.close();
                }
            });
            ui.separator();
            if ui
                .button(tr(
                    "✍ Lưu vào thư viện chữ ký / con dấu",
                    "✍ Save to signature / stamp library",
                ))
                .clicked()
            {
                self.save_selected_to_library();
                ui.close();
            }
            if ui
                .button(tr("🖼 Xuất ảnh PNG...", "🖼 Export as PNG..."))
                .clicked()
            {
                self.export_selected_png();
                ui.close();
            }
            ui.separator();
            if ui
                .button(tr("⚙ Thuộc tính...", "⚙ Properties..."))
                .clicked()
            {
                self.open_props();
                ui.close();
            }
        } else {
            if ui
                .add_enabled(
                    has_clip || super::util::get_system_clipboard().is_some(),
                    egui::Button::new(tr("📋 Dán", "📋 Paste")).shortcut_text("Ctrl+V"),
                )
                .clicked()
            {
                self.paste_at_ctx(ctx);
                ui.close();
            }
            if ui
                .add_enabled(
                    has_clip,
                    egui::Button::new(tr("Dán đúng chỗ", "Paste in Place"))
                        .shortcut_text("Ctrl+Shift+V"),
                )
                .clicked()
            {
                self.paste(ctx, true);
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(
                    cu,
                    egui::Button::new(tr("↶ Hoàn tác", "↶ Undo")).shortcut_text("Ctrl+Z"),
                )
                .clicked()
            {
                self.undo();
                ui.close();
            }
            if ui
                .add_enabled(
                    cr,
                    egui::Button::new(tr("↷ Làm lại", "↷ Redo")).shortcut_text("Ctrl+Y"),
                )
                .clicked()
            {
                self.redo();
                ui.close();
            }
            ui.separator();
            for t in [
                Tool::Select,
                Tool::Pan,
                Tool::SelectText,
                Tool::EditText,
                Tool::Snapshot,
                Tool::Cut,
                Tool::Erase,
                Tool::Redact,
            ] {
                if ui.selectable_label(self.tool == t, t.label()).clicked() {
                    self.set_tool(t);
                    ui.close();
                }
            }
            ui.separator();
            if self.cmd_item(ui, ctx, "bookmark.add") {
                ui.close();
            }
            if ui
                .button(tr(
                    "Gộp mọi đối tượng trên trang này",
                    "Flatten all objects on this page",
                ))
                .clicked()
            {
                self.flatten_page(page);
                ui.close();
            }
            ui.menu_button(tr("Thao tác trang", "Page operations"), |ui| {
                if let Some(a) = super::pageops::menu_items(ui, true, self.page_clip.is_some()) {
                    if let Some((t, _)) = cur!(self)
                        && !t.thumb_sel.contains(&page)
                    {
                        t.thumb_sel = [page].into();
                    }
                    self.page_action(a);
                    ui.close();
                }
            });
            ui.menu_button(tr("Trang", "Page"), |ui| {
                if ui
                    .button(tr("⟳ Xoay trang phải 90°", "⟳ Rotate page clockwise"))
                    .clicked()
                {
                    self.rotate_one_page(page, true);
                    ui.close();
                }
                if ui
                    .button(tr(
                        "⟲ Xoay trang trái 90°",
                        "⟲ Rotate page counter-clockwise",
                    ))
                    .clicked()
                {
                    self.rotate_one_page(page, false);
                    ui.close();
                }
                if ui
                    .button(tr(
                        "➕ Chèn trang trắng phía sau",
                        "➕ Insert blank page after",
                    ))
                    .clicked()
                {
                    if let Some((t, doc)) = cur!(self) {
                        let r = doc.ed.insert_blank(page + 1);
                        t.after_doc_change(&doc.ed);
                        t.goto(page + 1, doc.ed.page_count());
                        self.report(r);
                    }
                    ui.close();
                }
                if ui
                    .button(tr("🗑 Xoá trang này", "🗑 Delete this page"))
                    .clicked()
                {
                    if let Some((t, _)) = cur!(self) {
                        t.thumb_sel = [page].into();
                    }
                    self.delete_pages();
                    ui.close();
                }
            });
        }
    }

    fn paste_at_ctx(&mut self, ctx: &egui::Context) {
        // dán tại điểm vừa bấm phải
        if let Some(p) = self.ctx_point
            && let Some((t, _)) = cur!(self)
        {
            t.hover = Some(p);
        }
        self.paste(ctx, false);
    }

    pub(super) fn reorder_selected(&mut self, ctx: &egui::Context, o: ZOrder) {
        let Some((tab, doc)) = cur!(self) else { return };
        let Some((pg, idx, part)) = tab.sel.as_ref().map(|s| (s.page, s.index, s.part)) else {
            return;
        };
        match doc
            .ed
            .edit_cluster(pg, idx, part, |ed, i| ed.reorder_object(pg, i, o))
        {
            Ok((_, new_idx)) => view::select_index(ctx, tab, &doc.ed, pg, new_idx),
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    pub(super) fn flip_selected(&mut self, ctx: &egui::Context, horizontal: bool) {
        let Some((tab, doc)) = cur!(self) else { return };
        let Some((pg, idx, part)) = tab.sel.as_ref().map(|s| (s.page, s.index, s.part)) else {
            return;
        };
        match doc
            .ed
            .edit_cluster(pg, idx, part, |ed, i| ed.flip_object(pg, i, horizontal))
        {
            Ok((idx, ())) => view::select_index(ctx, tab, &doc.ed, pg, idx),
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    pub(super) fn flatten_selected(&mut self) {
        let Some((tab, doc)) = cur!(self) else { return };
        let Some((pg, idx, part)) = tab.sel.as_ref().map(|s| (s.page, s.index, s.part)) else {
            return;
        };
        tab.sel = None;
        let r = doc
            .ed
            .edit_cluster(pg, idx, part, |ed, i| ed.flatten_object(pg, i));
        if self.report(r).is_some() {
            self.status = tr(
                "Đã gộp đối tượng vào trang (Ctrl+Z để hoàn tác).",
                "Object flattened into the page (Ctrl+Z to undo).",
            )
            .into();
        }
    }

    pub(super) fn flatten_page(&mut self, page: usize) {
        let Some((tab, doc)) = cur!(self) else { return };
        tab.sel = None;
        let r = doc.ed.flatten_page(page);
        if let Some(n) = self.report(r) {
            self.status = format!(
                "{} {} {}",
                tr("Đã gộp", "Flattened"),
                n,
                tr("đối tượng trên trang.", "object(s) on the page.")
            );
        }
    }

    fn flatten_all(&mut self) {
        let Some((tab, doc)) = cur!(self) else { return };
        tab.sel = None;
        let r = doc.ed.flatten_all();
        if let Some(n) = self.report(r) {
            self.status = format!(
                "{} {} {}",
                tr("Đã gộp", "Flattened"),
                n,
                tr(
                    "đối tượng trên toàn tài liệu.",
                    "object(s) in the document."
                )
            );
        }
    }

    fn rotate_one_page(&mut self, page: usize, cw: bool) {
        let Some((tab, doc)) = cur!(self) else { return };
        let r = doc.ed.rotate_pages(&[page], cw);
        tab.after_doc_change(&doc.ed);
        self.report(r);
    }

    fn save_selected_to_library(&mut self) {
        let Some((tab, doc)) = cur_ref!(self) else {
            return;
        };
        let Some((pg, idx, part)) = tab.sel.as_ref().map(|s| (s.page, s.index, s.part)) else {
            return;
        };
        let r = doc.ed.render_cluster(pg, idx, part, None);
        let Some((img, _)) = self.report(r) else {
            return;
        };
        let dir = pdfedit::paths::paths().signatures_dir();
        let _ = std::fs::create_dir_all(&dir);
        let name = format!(
            "sig_{}.png",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        match img.save(dir.join(&name)) {
            Ok(_) => {
                self.sig.library_loaded = false;
                self.status = tr(
                    "Đã lưu vào thư viện chữ ký.",
                    "Saved to the signature library.",
                )
                .into();
            }
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    fn export_selected_png(&mut self) {
        let Some((tab, doc)) = cur_ref!(self) else {
            return;
        };
        let Some((pg, idx, part)) = tab.sel.as_ref().map(|s| (s.page, s.index, s.part)) else {
            return;
        };
        let r = doc.ed.render_cluster(pg, idx, part, None);
        let src = doc.source_path().map(ToOwned::to_owned);
        let Some((img, _)) = self.report(r) else {
            return;
        };
        if let Some(p) = save_dialog(src.as_deref())
            .add_filter("PNG", &["png"])
            .set_file_name("object.png")
            .save_file()
        {
            if let Err(e) = img.save(&p) {
                self.status = format!("{}: {e}", tr("Lỗi", "Error"));
            } else {
                set_system_clipboard(&downscale(&img, 4000));
            }
        }
    }

    pub(super) fn open_props(&mut self) {
        let Some((tab, doc)) = cur_ref!(self) else {
            return;
        };
        let Some(s) = &tab.sel else { return };
        let Ok(g) = doc.ed.geom(s.page) else { return };
        // khung trong toạ độ hiển thị
        let md = s.frame.then(&g.to_disp);
        let (cx, cy) = md.apply(0.5, 0.5);
        let w = (md.a.powi(2) + md.b.powi(2)).sqrt();
        let h = (md.c.powi(2) + md.d.powi(2)).sqrt();
        // góc theo chiều kim đồng hồ trên màn hình
        let angle = (md.c.atan2(-md.d).to_degrees() + 360.0) % 360.0;
        self.props = Some(PropsDialog {
            page: s.page,
            index: s.index,
            cx: cx * MM,
            cy: cy * MM,
            w: w * MM,
            h: h * MM,
            angle,
        });
    }

    pub(super) fn props_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.props else { return };
        let mut apply = false;
        let mut close = false;
        egui::Window::new(tr("Thuộc tính đối tượng", "Object properties"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-20.0, 120.0))
            .show(ctx, |ui| {
                egui::Grid::new("props")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(tr("Tâm X (mm)", "Center X (mm)"));
                        ui.add(egui::DragValue::new(&mut p.cx).speed(0.5).max_decimals(1));
                        ui.end_row();
                        ui.label(tr("Tâm Y (mm, từ mép trên)", "Center Y (mm, from top)"));
                        ui.add(egui::DragValue::new(&mut p.cy).speed(0.5).max_decimals(1));
                        ui.end_row();
                        ui.label(tr("Rộng (mm)", "Width (mm)"));
                        ui.add(
                            egui::DragValue::new(&mut p.w)
                                .speed(0.5)
                                .range(0.5..=5000.0)
                                .max_decimals(1),
                        );
                        ui.end_row();
                        ui.label(tr("Cao (mm)", "Height (mm)"));
                        ui.add(
                            egui::DragValue::new(&mut p.h)
                                .speed(0.5)
                                .range(0.5..=5000.0)
                                .max_decimals(1),
                        );
                        ui.end_row();
                        ui.label(tr("Góc xoay (°)", "Rotation (°)"));
                        ui.add(
                            egui::DragValue::new(&mut p.angle)
                                .speed(1.0)
                                .range(-360.0..=360.0)
                                .max_decimals(1),
                        );
                        ui.end_row();
                    });
                ui.horizontal(|ui| {
                    apply = ui.button(tr("Áp dụng", "Apply")).clicked();
                    close = ui.button(tr("Đóng", "Close")).clicked();
                });
            });
        if apply {
            let (page, index, cx, cy, w, h, angle) = (
                p.page,
                p.index,
                p.cx / MM,
                p.cy / MM,
                p.w / MM,
                p.h / MM,
                p.angle,
            );
            if let Some((tab, doc)) = cur!(self)
                && let (Ok(g), Some(s)) = (
                    doc.ed.geom(page),
                    tab.sel
                        .as_ref()
                        .filter(|s| s.page == page && s.index == index),
                )
            {
                let md = s.frame.then(&g.to_disp);
                // khung mới trong toạ độ hiển thị: ô đơn vị (v hướng lên) -> xoay theo chiều kim đồng hồ
                let (sn, cs) = angle.to_radians().sin_cos();
                let a = Affine::new(w * cs, w * sn, h * sn, -h * cs, 0.0, 0.0);
                let (ox, oy) = a.apply(0.5, 0.5);
                let md2 = Affine {
                    e: cx - ox,
                    f: cy - oy,
                    ..a
                };
                let td = md.invert().then(&md2);
                let tp = g.to_disp.then(&td).then(&g.to_page);
                let part = s.part;
                match doc
                    .ed
                    .edit_cluster(page, index, part, |ed, i| ed.transform_object(page, i, tp))
                {
                    Ok((index, ())) => view::select_index(ctx, tab, &doc.ed, page, index),
                    Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                }
            }
        }
        if close {
            self.props = None;
        }
    }
}
