//! Menu, phím tắt (theo Bluebeam Revu), thanh công cụ, thanh trạng thái, hộp thoại.

use super::i18n::tr;
use super::settings::{Fit, Layout, SplitDir, SyncMode};
use super::{App, FillMode, Tool, OPEN_EXT, Z100, ZOOM_PRESETS};
use eframe::egui::{self, Key, Vec2};
use super::tab::Drag;

/// Nút menu có chữ phím tắt căn phải.
fn item(ui: &mut egui::Ui, enabled: bool, text: &str, key: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(text).shortcut_text(key)).clicked()
}

fn check(ui: &mut egui::Ui, on: bool, text: &str, key: &str) -> bool {
    ui.add(egui::Button::selectable(on, text).shortcut_text(key)).clicked()
}

impl App {
    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Find (Ctrl+F, F3, Shift+F3) dùng được cả khi ô nhập đang có con trỏ
        if self.find_shortcuts(ctx) {
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (cmd, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::F11) {
            self.toggle_fullscreen(ctx);
        }
        if pressed(Key::F4) && !cmd {
            self.settings.show_thumbs = !self.settings.show_thumbs;
        }
        if shift && pressed(Key::F12) {
            self.balance();
        }
        if shift && !cmd && pressed(Key::F9) {
            self.settings.grid = !self.settings.grid;
        }
        // thao tác trang (phím tắt như Revu)
        if cmd && shift && self.has_doc() {
            use super::pageops::PageAction as P;
            let obj_sel = cur_ref!(self).map(|(t, _)| t.sel.is_some()).unwrap_or(false);
            let act = if pressed(Key::N) {
                Some(P::InsertBlank)
            } else if pressed(Key::I) {
                Some(P::InsertPages)
            } else if pressed(Key::X) {
                Some(P::Extract)
            } else if pressed(Key::Y) {
                Some(P::Replace)
            } else if pressed(Key::D) {
                Some(P::Delete)
            } else if pressed(Key::M) {
                Some(P::Flatten)
            } else if pressed(Key::R) && !obj_sel {
                Some(P::RotateCw)
            } else {
                None
            };
            if let Some(a) = act {
                self.page_action(a);
                return;
            }
        }
        // chép / cắt / dán trang khi con trỏ ở bảng thumbnails
        let over_thumbs_cmd = cmd && ctx.input(|i| i.pointer.hover_pos()).zip(self.thumb_panel_rect).map(|(p, r)| r.contains(p)).unwrap_or(false) && self.has_doc();
        if over_thumbs_cmd && !shift {
            use super::pageops::PageAction as P;
            let act = if pressed(Key::C) {
                Some(P::Copy)
            } else if pressed(Key::X) {
                Some(P::Cut)
            } else if pressed(Key::V) && self.page_clip.is_some() {
                Some(P::PasteAfter)
            } else {
                None
            };
            if let Some(a) = act {
                self.page_action(a);
                return;
            }
        }
        if cmd {
            if pressed(Key::O) {
                self.open_dialog();
            }
            if pressed(Key::N) {
                self.new_document();
            }
            // Split View (phím tắt như Revu)
            if pressed(Key::Num2) {
                if shift { self.unsplit() } else { self.split(SplitDir::Vertical) }
                return;
            }
            if pressed(Key::H) {
                self.split(SplitDir::Horizontal);
                return;
            }
            if pressed(Key::I) {
                self.toggle_split();
                return;
            }
            if pressed(Key::Num1) {
                self.switch_pane();
                return;
            }
            if !self.has_doc() {
                return;
            }
            if pressed(Key::S) {
                self.save_current(shift);
            }
            if pressed(Key::W) || pressed(Key::F4) {
                let p = self.focus;
                let a = self.panes[p].active;
                self.request_close_tab(p, a);
                return;
            }
            if pressed(Key::Tab) {
                let p = &mut self.panes[self.focus];
                let n = p.tabs.len().max(1);
                p.active = if shift { (p.active + n - 1) % n } else { (p.active + 1) % n };
                return;
            }
            if pressed(Key::Z) {
                if shift { self.redo() } else { self.undo() }
            }
            if pressed(Key::Y) {
                self.redo();
            }
            if pressed(Key::C) {
                self.copy_selected();
            }
            if pressed(Key::X) && self.copy_selected() {
                self.delete_selected();
            }
            if pressed(Key::V) {
                self.paste(ctx, shift);
            }
            if pressed(Key::R) {
                if shift { self.rotate_selected(ctx, -90.0) } else { self.settings.rulers = !self.settings.rulers }
            }
            // xoay khi xem: Ctrl+Shift+Plus / Ctrl+Shift+Minus
            if shift && (pressed(Key::Plus) || pressed(Key::Equals)) {
                self.rotate_view(true);
            } else if pressed(Key::Plus) || pressed(Key::Equals) {
                self.zoom_step(true);
            }
            if shift && pressed(Key::Minus) {
                self.rotate_view(false);
            } else if pressed(Key::Minus) {
                self.zoom_step(false);
            }
            // thu phóng và bố cục (phím tắt như Revu)
            if pressed(Key::Num9) {
                self.set_fit(Fit::Page);
            }
            if pressed(Key::Num0) {
                self.set_fit(Fit::Width);
            }
            if pressed(Key::Num8) {
                self.set_zoom(Z100);
            }
            if pressed(Key::Num4) {
                self.set_layout(Layout::Single);
            }
            if pressed(Key::Num5) {
                self.set_layout(Layout::Continuous);
            }
            if pressed(Key::Num6) {
                self.set_layout(Layout::Facing);
            }
            if pressed(Key::Num7) {
                self.set_layout(Layout::FacingContinuous);
            }
            if pressed(Key::G) {
                self.open_goto();
            }
            return;
        }
        if pressed(Key::Escape) {
            if self.fullscreen {
                self.toggle_fullscreen(ctx);
            }
            self.placing = None;
            self.poly = None;
            if let Some((t, _)) = cur!(self) {
                t.drag = Drag::None;
                t.sel = None;
                t.asel = None;
            }
        }
        if !self.has_doc() {
            return;
        }
        if pressed(Key::V) {
            self.tool = if shift { Tool::Pan } else { Tool::Select };
        }
        if pressed(Key::G) {
            self.set_tool(Tool::Snapshot);
        }
        if pressed(Key::T) && !shift {
            self.set_tool(Tool::EditText);
        }
        if !shift {
            for k in pdfedit::engine::AnnotKind::ALL {
                if pressed(super::annotui::kind_key(k)) {
                    self.set_tool(Tool::Annot(k));
                }
            }
        }
        if shift && pressed(Key::X) {
            self.set_tool(Tool::Cut);
        }
        if shift && pressed(Key::E) {
            self.set_tool(Tool::Erase);
        }
        if shift && pressed(Key::O) {
            self.lasso = !self.lasso;
        }
        if pressed(Key::Delete) {
            let over_thumbs = ctx.input(|i| i.pointer.hover_pos()).zip(self.thumb_panel_rect).map(|(p, r)| r.contains(p)).unwrap_or(false);
            let has_sel = cur_ref!(self).map(|(t, _)| t.sel.is_some() || t.asel.is_some()).unwrap_or(false);
            if has_sel && !over_thumbs {
                self.delete_selected();
            } else if over_thumbs {
                self.delete_pages();
            }
        }
        if pressed(Key::PageDown) || pressed(Key::ArrowRight) && !self.settings.layout.is_continuous() {
            self.goto_rel(1);
        }
        if pressed(Key::PageUp) || pressed(Key::ArrowLeft) && !self.settings.layout.is_continuous() {
            self.goto_rel(-1);
        }
        if pressed(Key::Home) {
            self.goto_abs(0);
        }
        if pressed(Key::End) {
            self.goto_abs(usize::MAX);
        }
    }

    fn open_goto(&mut self) {
        if let Some((t, _)) = cur_ref!(self) {
            self.goto_page = t.page + 1;
            self.goto_open = true;
        }
    }

    // ------------------------------------------------------------------ menu chính

    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let has_doc = self.has_doc();
        ui.menu_button(tr("Tệp", "File"), |ui| {
            if item(ui, true, tr("Tạo mới", "New"), "Ctrl+N") {
                self.new_document();
            }
            if item(ui, true, tr("Mở...", "Open..."), "Ctrl+O") {
                self.open_dialog();
            }
            ui.menu_button(tr("Mở gần đây", "Open recent"), |ui| {
                let recent = self.settings.recent.clone();
                if recent.is_empty() {
                    ui.label(tr("(trống)", "(empty)"));
                }
                for p in recent {
                    let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                        if p.is_file() {
                            self.open_tab(&p, true);
                        } else {
                            self.settings.recent.retain(|x| x != &p);
                            self.status = tr("File không còn tồn tại.", "File no longer exists.").into();
                        }
                    }
                }
                if !self.settings.recent.is_empty() {
                    ui.separator();
                    if ui.button(tr("Xoá danh sách", "Clear list")).clicked() {
                        self.settings.recent.clear();
                    }
                }
            });
            ui.separator();
            if item(ui, has_doc, tr("Lưu", "Save"), "Ctrl+S") {
                self.save_current(false);
            }
            if item(ui, has_doc, tr("Lưu thành...", "Save as..."), "Ctrl+Shift+S") {
                self.save_current(true);
            }
            if item(ui, has_doc, tr("Lưu tất cả", "Save all"), "") {
                self.save_all();
            }
            ui.separator();
            if item(ui, has_doc, tr("Đóng tab", "Close tab"), "Ctrl+W") {
                let p = self.focus;
                let a = self.panes[p].active;
                self.request_close_tab(p, a);
            }
            if item(ui, true, tr("Thoát", "Exit"), "") {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });

        ui.menu_button(tr("Sửa", "Edit"), |ui| {
            let (cu, cr, has_sel) = cur_ref!(self).map(|(t, d)| (d.ed.can_undo(), d.ed.can_redo(), t.sel.is_some())).unwrap_or((false, false, false));
            if item(ui, cu, tr("↶ Hoàn tác", "↶ Undo"), "Ctrl+Z") {
                self.undo();
            }
            if item(ui, cr, tr("↷ Làm lại", "↷ Redo"), "Ctrl+Y") {
                self.redo();
            }
            ui.separator();
            if item(ui, has_sel, tr("Cắt", "Cut"), "Ctrl+X") && self.copy_selected() {
                self.delete_selected();
            }
            if item(ui, has_sel, tr("Sao chép", "Copy"), "Ctrl+C") {
                self.copy_selected();
            }
            if item(ui, has_doc, tr("Dán", "Paste"), "Ctrl+V") {
                self.paste(ctx, false);
            }
            if item(ui, has_doc, tr("Dán đúng chỗ", "Paste in Place"), "Ctrl+Shift+V") {
                self.paste(ctx, true);
            }
            if item(ui, has_sel, tr("Xoá", "Delete"), "Del") {
                self.delete_selected();
            }
            ui.separator();
            for t in [Tool::Pan, Tool::Select, Tool::EditText] {
                if ui.selectable_label(self.tool == t, t.label()).clicked() {
                    self.set_tool(t);
                }
            }
            if ui.selectable_label(self.lasso, tr("◌ Lasso (Shift+O)", "◌ Lasso (Shift+O)")).clicked() {
                self.lasso = !self.lasso;
            }
            ui.menu_button(tr("Nội dung PDF", "PDF Content"), |ui| {
                for t in [Tool::Snapshot, Tool::Cut, Tool::Erase] {
                    if ui.selectable_label(self.tool == t, t.label()).clicked() {
                        self.set_tool(t);
                    }
                }
            });
            ui.separator();
            if item(ui, has_doc, tr("🔍 Tìm…", "🔍 Find…"), "Ctrl+F") {
                self.find_open();
            }
            if item(ui, has_doc, tr("Tìm tiếp", "Find next"), "F3") {
                self.find_move(true);
            }
            if item(ui, has_doc, tr("Tìm trước", "Find previous"), "Shift+F3") {
                self.find_move(false);
            }
            ui.separator();
            if item(ui, has_sel, tr("Xoay đối tượng 90° ⟳", "Rotate object 90° ⟳"), "Ctrl+Shift+R") {
                self.rotate_selected(ctx, -90.0);
            }
            if item(ui, has_sel, tr("Xoay đối tượng 90° ⟲", "Rotate object 90° ⟲"), "") {
                self.rotate_selected(ctx, 90.0);
            }
        });

        ui.menu_button(tr("Chú thích", "Comment"), |ui| self.comment_menu(ui));
        ui.menu_button(tr("Xem", "View"), |ui| self.view_menu(ui, ctx));
        ui.menu_button(tr("Trang", "Pages"), |ui| self.page_ops_buttons(ui));
        ui.menu_button(tr("Công cụ", "Tools"), |ui| {
            if ui.add_enabled(has_doc, egui::Button::new(tr("🔍 Nhận dạng chữ (OCR)...", "🔍 Text recognition (OCR)..."))).clicked() {
                self.open_ocr(false);
                ui.close();
            }
            if ui.button(tr("✍ Chữ ký / con dấu xoá nền...", "✍ Signature / stamp background removal...")).clicked() {
                self.sig.open = true;
            }
            ui.separator();
            if ui
                .add_enabled(cfg!(windows), egui::Button::new(tr("📌 Đặt PdfEdit làm trình mở PDF mặc định...", "📌 Make PdfEdit the default PDF app...")))
                .on_hover_text(tr(
                    "Đăng ký PdfEdit (cả bản portable) cho file .pdf với biểu tượng riêng, rồi mở Default apps của Windows để chọn PdfEdit.",
                    "Register PdfEdit (portable too) for .pdf files with its own icon, then open Windows Default apps to choose PdfEdit.",
                ))
                .clicked()
            {
                if super::assoc::register() {
                    super::assoc::open_default_apps();
                    self.status = tr(
                        "Đã đăng ký PdfEdit cho file PDF. Trong Default apps, chọn PdfEdit cho .pdf để file PDF hiện biểu tượng PdfEdit.",
                        "PdfEdit registered for PDF files. In Default apps, pick PdfEdit for .pdf so PDF files show the PdfEdit icon.",
                    )
                    .into();
                } else {
                    self.status = tr("Không đăng ký được liên kết file PDF.", "Could not register the PDF file association.").into();
                }
                ui.close();
            }
            if ui.add_enabled(cfg!(windows) && super::assoc::is_registered(), egui::Button::new(tr("Bỏ liên kết file PDF", "Remove PDF file association"))).clicked() {
                super::assoc::unregister();
                self.status = tr("Đã bỏ liên kết file PDF với PdfEdit.", "PDF file association removed.").into();
                ui.close();
            }
            if ui.add_enabled(has_doc, egui::Button::new(tr("🖼 Chèn ảnh vào trang...", "🖼 Insert image on page..."))).clicked()
                && let Some(p) = rfd::FileDialog::new().add_filter(tr("Ảnh", "Images"), &OPEN_EXT[1..]).pick_file() {
                    match image::open(&p) {
                        Ok(img) => {
                            self.placing = Some((img.to_rgba8(), None));
                            self.status = tr("Bấm vào trang để đặt ảnh (Esc để huỷ).", "Click on the page to place the image (Esc to cancel).").into();
                        }
                        Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                    }
                }
        });
        ui.menu_button("✨ AI", |ui| self.ai_menu(ui));
        ui.menu_button(tr("Cửa sổ", "Window"), |ui| self.window_menu(ui));
        ui.menu_button(tr("Trợ giúp", "Help"), |ui| self.help_menu(ui));

        // chọn ngôn ngữ luôn hiện ở góc phải
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if self.settings.english { "🌐 English" } else { "🌐 Tiếng Việt" };
            ui.menu_button(label, |ui| {
                if ui.selectable_label(!self.settings.english, "Tiếng Việt").clicked() {
                    self.set_language(false);
                }
                if ui.selectable_label(self.settings.english, "English").clicked() {
                    self.set_language(true);
                }
            });
        });
    }

    /// Menu View theo bố cục của Bluebeam Revu.
    fn view_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(290.0);
        let has = self.has_doc();
        let fit = cur_ref!(self).map(|(t, _)| t.fit).unwrap_or(Fit::None);
        if check(ui, fit == Fit::Page, tr("⛶ Vừa trang", "⛶ Fit Page"), "Ctrl+9") {
            self.set_fit(Fit::Page);
        }
        if check(ui, fit == Fit::Width, tr("↔ Vừa chiều rộng", "↔ Fit Width"), "Ctrl+0") {
            self.set_fit(Fit::Width);
        }
        if item(ui, has, tr("Kích thước thật (100%)", "Actual Size"), "Ctrl+8") {
            self.set_zoom(Z100);
        }
        ui.menu_button(tr("Thu phóng", "Zoom"), |ui| {
            if item(ui, has, tr("🔍+ Phóng to", "🔍+ Zoom in"), "Ctrl +") {
                self.zoom_step(true);
            }
            if item(ui, has, tr("🔍− Thu nhỏ", "🔍− Zoom out"), "Ctrl −") {
                self.zoom_step(false);
            }
            ui.separator();
            for z in ZOOM_PRESETS {
                if ui.button(format!("{z:.0}%")).clicked() {
                    self.set_zoom(z / 100.0 * Z100);
                }
            }
        });
        ui.separator();
        let l = self.settings.layout;
        for (lay, vi, en, key) in [
            (Layout::Single, "▭ Một trang", "▭ Single Page", "Ctrl+4"),
            (Layout::Continuous, "☰ Cuộn liên tục", "☰ Continuous Pages", "Ctrl+5"),
            (Layout::Facing, "▭▭ Hai trang", "▭▭ Side-by-Side", "Ctrl+6"),
            (Layout::FacingContinuous, "☷ Hai trang cuộn liên tục", "☷ Continuous Side-by-Side", "Ctrl+7"),
        ] {
            if check(ui, l == lay, tr(vi, en), key) {
                self.set_layout(lay);
            }
        }
        if check(ui, self.settings.cover_page, tr("Trang bìa riêng khi xem hai trang", "Show Cover Page in Side-by-Side"), "") {
            self.settings.cover_page = !self.settings.cover_page;
            self.set_layout(self.settings.layout);
        }
        ui.separator();
        ui.menu_button(tr("Xoay khi xem", "Rotate View"), |ui| {
            if item(ui, has, tr("⟳ Theo chiều kim đồng hồ", "⟳ Clockwise"), "Ctrl+Shift++") {
                self.rotate_view(true);
            }
            if item(ui, has, tr("⟲ Ngược chiều kim đồng hồ", "⟲ Counterclockwise"), "Ctrl+Shift+−") {
                self.rotate_view(false);
            }
            ui.label(tr("(chỉ xoay khi xem, không thay đổi file)", "(view only, the file is not changed)"));
        });
        ui.separator();
        self.split_menu_items(ui);
        ui.separator();
        if check(ui, self.settings.rulers, tr("📏 Thước kẻ", "📏 Rulers"), "Ctrl+R") {
            self.settings.rulers = !self.settings.rulers;
        }
        if check(ui, self.settings.crosshair, tr("✚ Đường chữ thập toàn màn hình", "✚ Full-Screen Crosshair"), "") {
            self.settings.crosshair = !self.settings.crosshair;
        }
        if check(ui, self.settings.grid, tr("▦ Hiện lưới", "▦ Show Grid"), "Shift+F9") {
            self.settings.grid = !self.settings.grid;
        }
        ui.separator();
        ui.menu_button(tr("Di chuyển", "Navigate"), |ui| {
            if item(ui, has, tr("⏮ Trang đầu", "⏮ First page"), "Home") {
                self.goto_abs(0);
            }
            if item(ui, has, tr("◀ Trang trước", "◀ Previous page"), "PgUp") {
                self.goto_rel(-1);
            }
            if item(ui, has, tr("▶ Trang sau", "▶ Next page"), "PgDn") {
                self.goto_rel(1);
            }
            if item(ui, has, tr("⏭ Trang cuối", "⏭ Last page"), "End") {
                self.goto_abs(usize::MAX);
            }
            if item(ui, has, tr("Đến trang...", "Go to page..."), "Ctrl+G") {
                self.open_goto();
            }
        });
        if check(ui, self.settings.show_thumbs, tr("Bảng trang (thumbnails)", "Page thumbnails"), "F4") {
            self.settings.show_thumbs = !self.settings.show_thumbs;
        }
        if check(ui, self.settings.show_toolbar, tr("Thanh công cụ", "Toolbar"), "") {
            self.settings.show_toolbar = !self.settings.show_toolbar;
        }
        if check(ui, self.settings.night, tr("🌙 Chế độ đọc ban đêm", "🌙 Night reading mode"), "") {
            self.settings.night = !self.settings.night;
        }
        if check(ui, self.settings.sharp_text, tr("Làm nét chữ (ClearType)", "Sharp text (ClearType)"), "") {
            self.settings.sharp_text = !self.settings.sharp_text;
        }
        if check(ui, self.fullscreen, tr("⛶ Toàn màn hình", "⛶ Full screen"), "F11") {
            self.toggle_fullscreen(ctx);
        }
        ui.separator();
        ui.checkbox(&mut self.settings.restore_session, tr("Mở lại các file khi khởi động", "Reopen files on startup"));
        ui.checkbox(&mut self.settings.tabs_multiline, tr("Thanh tab nhiều dòng (tắt: thu ngắn tên tab phụ)", "Multi-row tab bar (off: shorten other tab names)"));
    }

    /// Các mục Split View (dùng chung cho menu View và menu Window).
    fn split_menu_items(&mut self, ui: &mut egui::Ui) {
        let split = self.settings.split;
        if check(ui, split == Some(SplitDir::Vertical), tr("◫ Chia dọc (trái – phải)", "◫ Split Vertical"), "Ctrl+2") {
            self.split(SplitDir::Vertical);
        }
        if check(ui, split == Some(SplitDir::Horizontal), tr("⊟ Chia ngang (trên – dưới)", "⊟ Split Horizontal"), "Ctrl+H") {
            self.split(SplitDir::Horizontal);
        }
        if item(ui, true, tr("Bật / tắt chia màn hình", "Toggle Split"), "Ctrl+I") {
            self.toggle_split();
        }
        if item(ui, split.is_some(), tr("Chuyển khung", "Switch"), "Ctrl+1") {
            self.switch_pane();
        }
        if item(ui, split.is_some(), tr("Chia đều", "Balance"), "Shift+F12") {
            self.balance();
        }
        if item(ui, split.is_some(), tr("Bỏ chia", "Unsplit"), "Ctrl+Shift+2") {
            self.unsplit();
        }
        ui.add_enabled_ui(split.is_some(), |ui| {
            let s = self.settings.sync;
            if check(ui, s == SyncMode::Document, tr("Đồng bộ tài liệu (trang, zoom, cuộn)", "Synchronize Document"), "") {
                self.settings.sync = if s == SyncMode::Document { SyncMode::Off } else { SyncMode::Document };
                self.sync_last = None;
            }
            if check(ui, s == SyncMode::Page, tr("Đồng bộ trang", "Synchronize Page"), "") {
                self.settings.sync = if s == SyncMode::Page { SyncMode::Off } else { SyncMode::Page };
                self.sync_last = None;
            }
        });
    }

    fn window_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(290.0);
        self.split_menu_items(ui);
        ui.separator();
        let has = self.has_doc();
        if item(ui, has && self.settings.split.is_some(), tr("Chuyển tab sang khung kia", "Move tab to other pane"), "") {
            self.move_tab_to_other();
        }
        if item(ui, has, tr("Mở tab này ở khung kia", "Open this tab in other pane"), "") {
            self.open_in_other();
        }
        ui.separator();
        // danh sách tài liệu đang mở
        let mut go: Option<(usize, usize)> = None;
        for (pi, p) in self.panes.iter().enumerate() {
            for (ti, t) in p.tabs.iter().enumerate() {
                let name = self.doc_title(t.doc);
                let label = if self.panes.len() > 1 { format!("[{}] {}", pi + 1, name) } else { name };
                if ui.selectable_label(pi == self.focus && ti == p.active, label).clicked() {
                    go = Some((pi, ti));
                }
            }
        }
        if let Some((pi, ti)) = go {
            self.focus = pi;
            self.panes[pi].active = ti;
        }
    }

    pub(super) fn help_menu(&mut self, ui: &mut egui::Ui) {
        use pdfedit::{install, paths};
        let ap = paths::paths();
        let mode = if ap.portable {
            tr("Chế độ: PORTABLE (không ghi gì vào máy)", "Mode: PORTABLE (nothing written to this PC)")
        } else if install::is_running_installed() {
            tr("Chế độ: đã cài đặt", "Mode: installed")
        } else {
            tr("Chế độ: chạy trực tiếp", "Mode: running directly")
        };
        ui.label(mode);
        ui.label(format!("{}: {}", tr("Dữ liệu", "Data"), ap.data_dir.display()));
        if ui.button(tr("📂 Mở thư mục dữ liệu", "📂 Open data folder")).clicked() {
            let _ = std::fs::create_dir_all(&ap.data_dir);
            install::open_folder(&ap.data_dir);
        }
        ui.separator();
        if !ap.portable {
            if ui
                .button(tr("🧳 Bật chế độ portable", "🧳 Enable portable mode"))
                .on_hover_text(tr("Tạo thư mục PdfEdit-data cạnh file exe. Lần chạy sau mọi dữ liệu sẽ nằm ở đó.", "Creates a PdfEdit-data folder next to the exe. From the next start all data is kept there."))
                .clicked()
            {
                self.status = match paths::enable_portable() {
                    Ok(d) => format!("{} ({}). {}", tr("Đã bật portable", "Portable mode enabled"), d.display(), tr("Khởi động lại để áp dụng.", "Restart to apply.")),
                    Err(e) => format!("{}: {e}", tr("Không bật được portable", "Could not enable portable mode")),
                };
            }
        } else if ui.button(tr("Tắt chế độ portable", "Disable portable mode")).clicked() {
            self.status = match paths::disable_portable() {
                Ok(d) => format!("{} {}. {}", tr("Đã tắt portable, chữ ký chép về", "Portable mode disabled, signatures copied to"), d.display(), tr("Khởi động lại để áp dụng.", "Restart to apply.")),
                Err(e) => format!("{}: {e}", tr("Lỗi", "Error")),
            };
        }
        if cfg!(windows) && !install::is_running_installed() {
            ui.checkbox(&mut self.install_desktop, tr("Tạo lối tắt ngoài Desktop", "Create desktop shortcut"));
            let label = if install::is_installed() {
                tr("⬇ Cập nhật bản đã cài", "⬇ Update installed copy")
            } else {
                tr("⬇ Cài vào máy (Start Menu, Mở bằng PdfEdit)", "⬇ Install (Start Menu, Open with PdfEdit)")
            };
            if ui.button(label).clicked() {
                self.status = match install::install(self.install_desktop) {
                    Ok(p) => format!("{} {}", tr("Đã cài vào", "Installed to"), p.display()),
                    Err(e) => format!("{}: {e}", tr("Cài đặt lỗi", "Install failed")),
                };
            }
        }
        if cfg!(windows) && install::is_installed() && ui.button(tr("Gỡ cài đặt...", "Uninstall...")).clicked()
            && let Some(exe) = install::installed_exe() {
                let _ = std::process::Command::new(exe).arg("--uninstall").spawn();
            }
        ui.separator();
        ui.checkbox(&mut self.settings.single_instance, tr("Mở file vào tab của cửa sổ đang chạy", "Open files in tabs of the running window"));
        ui.separator();
        ui.label(format!("PdfEdit {}", env!("CARGO_PKG_VERSION")));
        ui.label("PDFium (BSD-3/Apache-2.0) – pdfium-binaries");
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Hoàn tác / Làm lại của tài liệu đang xem (dùng ngăn xếp Undo sẵn có của Editor)
        let (can_undo, can_redo) = cur_ref!(self).map(|(_, d)| (d.ed.can_undo(), d.ed.can_redo())).unwrap_or((false, false));
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(can_undo, egui::Button::new("↶")).on_hover_text(tr("Hoàn tác (Ctrl+Z)", "Undo (Ctrl+Z)")).clicked() {
                self.undo();
            }
            if ui.add_enabled(can_redo, egui::Button::new("↷")).on_hover_text(tr("Làm lại (Ctrl+Y)", "Redo (Ctrl+Y)")).clicked() {
                self.redo();
            }
            ui.separator();
            for t in [Tool::Pan, Tool::Select, Tool::EditText, Tool::Snapshot, Tool::Cut, Tool::Erase] {
                if ui.selectable_label(self.tool == t, t.label()).clicked() {
                    self.set_tool(t);
                }
            }
            ui.separator();
            ui.toggle_value(&mut self.lasso, "◌ Lasso");
            ui.separator();
            ui.label(tr("Nền khi xoá:", "Erase fill:"));
            ui.selectable_value(&mut self.fill_mode, FillMode::White, tr("Trắng", "White"));
            ui.selectable_value(&mut self.fill_mode, FillMode::Paper, tr("Màu giấy", "Paper colour"));
            ui.selectable_value(&mut self.fill_mode, FillMode::Custom, tr("Tuỳ chọn", "Custom"));
            if self.fill_mode == FillMode::Custom {
                ui.color_edit_button_srgba(&mut self.fill_custom);
            }
            ui.separator();
            if ui.button(tr("✍ Chữ ký", "✍ Signature")).clicked() {
                self.sig.open = true;
            }
            let (has_sel, has_obj) = cur_ref!(self).map(|(t, _)| (t.sel.is_some() || t.asel.is_some(), t.sel.is_some())).unwrap_or((false, false));
            if has_sel {
                ui.separator();
                if has_obj && ui.button("⟳ 90°").on_hover_text(tr("Xoay đối tượng đang chọn", "Rotate selected object")).clicked() {
                    self.rotate_selected(ctx, -90.0);
                }
                if ui.button("🗑").on_hover_text(tr("Xoá đối tượng", "Delete object")).clicked() {
                    self.delete_selected();
                }
            }
        });
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        let layout = self.settings.layout;
        let mut new_zoom: Option<f32> = None;
        let mut step_zoom: Option<bool> = None;
        let mut new_fit: Option<Fit> = None;
        let mut new_layout: Option<Layout> = None;
        let mut new_split: Option<Option<SplitDir>> = None;
        let split = self.settings.split;
        ui.horizontal(|ui| {
            if let Some((tab, doc)) = cur!(self) {
                let n = doc.ed.page_count();
                let step = if layout.is_facing() { 2 } else { 1 };
                if ui.small_button("⏮").on_hover_text(tr("Trang đầu (Home)", "First page (Home)")).clicked() {
                    tab.goto(0, n);
                }
                if ui.small_button("◀").on_hover_text(tr("Trang trước (PgUp)", "Previous page (PgUp)")).clicked() {
                    tab.goto(tab.page.saturating_sub(step), n);
                }
                let mut p = tab.page + 1;
                if ui.add(egui::DragValue::new(&mut p).range(1..=n.max(1)).speed(0.1)).changed() {
                    tab.goto(p - 1, n);
                }
                ui.label(format!("/ {n}"));
                if ui.small_button("▶").on_hover_text(tr("Trang sau (PgDn)", "Next page (PgDn)")).clicked() {
                    tab.goto(tab.page + step, n);
                }
                if ui.small_button("⏭").on_hover_text(tr("Trang cuối (End)", "Last page (End)")).clicked() {
                    tab.goto(n.saturating_sub(1), n);
                }
                ui.separator();
                let pct = tab.zoom / Z100 * 100.0;
                egui::ComboBox::from_id_salt("zoom").width(80.0).selected_text(format!("{pct:.0}%")).show_ui(ui, |ui| {
                    if ui.selectable_label(tab.fit == Fit::Width, tr("Vừa chiều rộng", "Fit width")).clicked() {
                        new_fit = Some(Fit::Width);
                    }
                    if ui.selectable_label(tab.fit == Fit::Page, tr("Vừa trang", "Fit page")).clicked() {
                        new_fit = Some(Fit::Page);
                    }
                    ui.separator();
                    for z in ZOOM_PRESETS {
                        if ui.selectable_label((pct - z).abs() < 0.5, format!("{z:.0}%")).clicked() {
                            new_zoom = Some(z / 100.0 * Z100);
                        }
                    }
                });
                if ui.small_button("−").on_hover_text(tr("Thu nhỏ (Ctrl+−)", "Zoom out (Ctrl+−)")).clicked() {
                    step_zoom = Some(false);
                }
                if ui.small_button("+").on_hover_text(tr("Phóng to (Ctrl+=)", "Zoom in (Ctrl+=)")).clicked() {
                    step_zoom = Some(true);
                }
                // chỉnh nhanh: kích thước thật, vừa chiều rộng, vừa trang
                let actual = tab.fit == Fit::None && (pct - 100.0).abs() < 0.5;
                if ui
                    .selectable_label(actual, "1:1")
                    .on_hover_text(tr("Kích thước thật – 100% (Ctrl+8)", "Actual size – 100% (Ctrl+8)"))
                    .clicked()
                {
                    new_zoom = Some(Z100);
                }
                if ui
                    .selectable_label(tab.fit == Fit::Width, "↔")
                    .on_hover_text(tr("Vừa chiều rộng: trang rộng bằng cửa sổ (Ctrl+0)", "Fit width: page width matches the window (Ctrl+0)"))
                    .clicked()
                {
                    new_fit = Some(Fit::Width);
                }
                if ui
                    .selectable_label(tab.fit == Fit::Page, "⛶")
                    .on_hover_text(tr("Vừa trang: thấy trọn cả trang (Ctrl+9)", "Fit page: show the whole page (Ctrl+9)"))
                    .clicked()
                {
                    new_fit = Some(Fit::Page);
                }
                ui.separator();
                for (l, icon, vi, en) in [
                    (Layout::Single, "▭", "Một trang (Ctrl+4)", "Single page (Ctrl+4)"),
                    (Layout::Continuous, "☰", "Cuộn liên tục (Ctrl+5)", "Continuous (Ctrl+5)"),
                    (Layout::Facing, "▭▭", "Hai trang (Ctrl+6)", "Side-by-side (Ctrl+6)"),
                    (Layout::FacingContinuous, "☷", "Hai trang cuộn liên tục (Ctrl+7)", "Continuous side-by-side (Ctrl+7)"),
                ] {
                    if ui.selectable_label(layout == l, icon).on_hover_text(tr(vi, en)).clicked() {
                        new_layout = Some(l);
                    }
                }
                ui.separator();
            }
            // nút chia màn hình
            for (v, icon, vi, en) in [
                (None, "▢", "Một khung (Ctrl+Shift+2)", "Unsplit (Ctrl+Shift+2)"),
                (Some(SplitDir::Vertical), "◫", "Chia dọc (Ctrl+2)", "Split vertical (Ctrl+2)"),
                (Some(SplitDir::Horizontal), "⊟", "Chia ngang (Ctrl+H)", "Split horizontal (Ctrl+H)"),
            ] {
                if ui.selectable_label(split == v, icon).on_hover_text(tr(vi, en)).clicked() {
                    new_split = Some(v);
                }
            }
            ui.separator();
            ui.label(&self.status);
        });
        if let Some(z) = new_zoom {
            self.set_zoom(z);
        }
        if let Some(up) = step_zoom {
            self.zoom_step(up);
        }
        if let Some(f) = new_fit {
            self.set_fit(f);
        }
        if let Some(l) = new_layout {
            self.set_layout(l);
        }
        match new_split {
            Some(None) => self.unsplit(),
            Some(Some(d)) => self.split(d),
            None => {}
        }
    }

    // ------------------------------------------------------------------ hộp thoại

    pub(super) fn goto_dialog(&mut self, ctx: &egui::Context) {
        if !self.goto_open {
            return;
        }
        let Some((_, doc)) = cur_ref!(self) else {
            self.goto_open = false;
            return;
        };
        let n = doc.ed.page_count();
        let mut go = false;
        let mut cancel = false;
        egui::Window::new(tr("Đến trang", "Go to page"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 80.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::DragValue::new(&mut self.goto_page).range(1..=n));
                    r.request_focus();
                    ui.label(format!("/ {n}"));
                });
                ui.horizontal(|ui| {
                    go = ui.button("OK").clicked() || ui.input(|i| i.key_pressed(Key::Enter));
                    cancel = ui.button(tr("Huỷ", "Cancel")).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                });
            });
        if go {
            let p = self.goto_page.saturating_sub(1);
            self.goto_abs(p);
            self.goto_open = false;
        } else if cancel {
            self.goto_open = false;
        }
    }

    pub(super) fn close_tab_dialog(&mut self, ctx: &egui::Context) {
        let Some((pi, ti)) = self.close_tab_req else { return };
        let Some(doc_id) = self.panes.get(pi).and_then(|p| p.tabs.get(ti)).map(|t| t.doc) else {
            self.close_tab_req = None;
            return;
        };
        let name = self.doc(doc_id).map(|d| d.title()).unwrap_or_default();
        let mut action = 0;
        egui::Window::new(tr("Chưa lưu thay đổi", "Unsaved changes"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!("{} \"{}\"?", tr("Lưu thay đổi của", "Save changes to"), name.trim_end_matches('*')));
                ui.horizontal(|ui| {
                    if ui.button(tr("Lưu", "Save")).clicked() {
                        action = 1;
                    }
                    if ui.button(tr("Không lưu", "Don't save")).clicked() {
                        action = 2;
                    }
                    if ui.button(tr("Huỷ", "Cancel")).clicked() {
                        action = 3;
                    }
                });
            });
        match action {
            1 => {
                if self.save_doc(doc_id, false) {
                    self.close_tab(pi, ti);
                }
                self.close_tab_req = None;
            }
            2 => {
                self.close_tab(pi, ti);
                self.close_tab_req = None;
            }
            3 => self.close_tab_req = None,
            _ => {}
        }
    }

    pub(super) fn close_app_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_close_app {
            return;
        }
        let dirty: Vec<String> = self.docs.iter().filter(|d| d.ed.dirty).map(|d| d.title()).collect();
        let mut action = 0;
        egui::Window::new(tr("Chưa lưu thay đổi", "Unsaved changes"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(tr("Các tài liệu sau có thay đổi chưa lưu:", "These documents have unsaved changes:"));
                for d in &dirty {
                    ui.label(format!("  • {}", d.trim_end_matches('*')));
                }
                ui.horizontal(|ui| {
                    if ui.button(tr("Lưu tất cả", "Save all")).clicked() {
                        action = 1;
                    }
                    if ui.button(tr("Không lưu", "Don't save")).clicked() {
                        action = 2;
                    }
                    if ui.button(tr("Huỷ", "Cancel")).clicked() {
                        action = 3;
                    }
                });
            });
        match action {
            1 => {
                self.save_all();
                self.confirm_close_app = false;
                if !self.any_dirty() {
                    self.allow_close = true;
                    self.save_session(true);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            2 => {
                self.allow_close = true;
                self.confirm_close_app = false;
                self.save_session(true);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            3 => self.confirm_close_app = false,
            _ => {}
        }
    }
}
