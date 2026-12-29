//! Menu, phím tắt (theo Bluebeam Revu), thanh công cụ, thanh trạng thái, hộp thoại.

use super::i18n::tr;
use super::settings::{Fit, Layout, Side, SplitDir, SyncMode};
use super::{AfterSave, App, FillMode, SaveMode, Tool, Z100, ZOOM_PRESETS};
use eframe::egui::{self, Key, Vec2};

/// Nút icon vector nhỏ ở thanh trạng thái (icon theo lệnh trong Registry).
fn status_icon(ui: &mut egui::Ui, id: &str, on: bool) -> egui::Response {
    match super::icons::for_command(id) {
        Some(ic) => super::icons::icon_button(ui, ic, on, true, 14.0),
        None => ui.small_button(id),
    }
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
        // mọi phím tắt còn lại đọc từ Command Registry (commands.rs)
        self.dispatch_shortcuts(ctx);
    }

    // ------------------------------------------------------------------ menu chính

    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.menu_button(tr("Tệp", "File"), |ui| {
            self.cmd_item(ui, ctx, "file.new");
            self.cmd_item(ui, ctx, "file.open");
            ui.menu_button(tr("Mở gần đây", "Open recent"), |ui| {
                self.recent_menu(ui)
            });
            ui.separator();
            self.cmd_item(ui, ctx, "file.save");
            self.cmd_item(ui, ctx, "file.save_as");
            self.cmd_item(ui, ctx, "file.save_all");
            ui.separator();
            self.cmd_item(ui, ctx, "file.print");
            ui.separator();
            self.cmd_item(ui, ctx, "file.close_tab");
            self.cmd_item(ui, ctx, "file.exit");
        });

        ui.menu_button(tr("Sửa", "Edit"), |ui| {
            self.cmd_item(ui, ctx, "edit.undo");
            self.cmd_item(ui, ctx, "edit.redo");
            ui.separator();
            self.cmd_item(ui, ctx, "edit.cut");
            self.cmd_item(ui, ctx, "edit.copy");
            self.cmd_item(ui, ctx, "edit.paste");
            self.cmd_item(ui, ctx, "edit.paste_in_place");
            self.cmd_item(ui, ctx, "edit.delete");
            ui.separator();
            for (id, t) in [
                ("tool.pan", Tool::Pan),
                ("tool.select", Tool::Select),
                ("tool.select_text", Tool::SelectText),
                ("tool.edit_text", Tool::EditText),
            ] {
                self.cmd_selectable(ui, ctx, id, self.tool == t);
            }
            self.cmd_selectable(ui, ctx, "tool.lasso", self.lasso);
            ui.menu_button(tr("Nội dung PDF", "PDF Content"), |ui| {
                for (id, t) in [
                    ("tool.snapshot", Tool::Snapshot),
                    ("tool.cut_content", Tool::Cut),
                    ("tool.erase", Tool::Erase),
                ] {
                    self.cmd_selectable(ui, ctx, id, self.tool == t);
                }
            });
            ui.menu_button(tr("Bôi đen (Redact)", "Redact"), |ui| {
                self.cmd_selectable(ui, ctx, "redact.mark", self.tool == Tool::Redact);
                self.cmd_item(ui, ctx, "redact.apply");
                self.cmd_item(ui, ctx, "redact.clear");
            });
            ui.separator();
            self.cmd_item(ui, ctx, "find.open");
            self.cmd_item(ui, ctx, "find.next");
            self.cmd_item(ui, ctx, "find.prev");
            ui.separator();
            self.cmd_item(ui, ctx, "obj.rotate_cw");
            self.cmd_item(ui, ctx, "obj.rotate_ccw");
        });

        ui.menu_button(tr("Chú thích", "Comment"), |ui| self.comment_menu(ui));
        ui.menu_button(tr("Xem", "View"), |ui| self.view_menu(ui, ctx));
        ui.menu_button(tr("Trang", "Pages"), |ui| self.page_ops_buttons(ui));
        ui.menu_button(tr("Công cụ", "Tools"), |ui| {
            self.cmd_item(ui, ctx, "tools.ocr");
            self.cmd_item(ui, ctx, "tools.signature");
            ui.separator();
            ui.add_enabled_ui(cfg!(windows), |ui| {
                let r = ui.add(egui::Button::new(super::commands::find("tools.default_app").map(|c| c.menu_text()).unwrap_or_default())).on_hover_text(tr(
                    "Đăng ký PdfEdit (cả bản portable) cho file .pdf với biểu tượng riêng, rồi mở Default apps của Windows để chọn PdfEdit.",
                    "Register PdfEdit (portable too) for .pdf files with its own icon, then open Windows Default apps to choose PdfEdit.",
                ));
                if r.clicked() {
                    self.run_cmd(ctx, "tools.default_app");
                }
            });
            self.cmd_item(ui, ctx, "tools.remove_assoc");
            self.cmd_item(ui, ctx, "tools.insert_image");
        });
        ui.menu_button(tr("Bảo vệ", "Protect"), |ui| {
            self.cmd_item(ui, ctx, "protect.sign");
            self.cmd_item(ui, ctx, "protect.verify");
            self.cmd_item(ui, ctx, "protect.set_password");
            self.cmd_item(ui, ctx, "protect.unlock");
        });
        ui.menu_button(tr("Chuyển đổi", "Convert"), |ui| {
            self.cmd_item(ui, ctx, "convert.docx");
            self.cmd_item(ui, ctx, "convert.xlsx");
            self.cmd_item(ui, ctx, "convert.txt");
            self.cmd_item(ui, ctx, "convert.md");
            ui.separator();
            self.cmd_item(ui, ctx, "convert.png");
            self.cmd_item(ui, ctx, "convert.jpg");
            ui.separator();
            self.cmd_item(ui, ctx, "convert.open");
        });
        ui.menu_button("✨ AI", |ui| self.ai_menu(ui));
        ui.menu_button(tr("Cửa sổ", "Window"), |ui| self.window_menu(ui, ctx));
        ui.menu_button(tr("Trợ giúp", "Help"), |ui| self.help_menu(ui));

        // chọn ngôn ngữ luôn hiện ở góc phải
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            self.lang_menu(ui)
        });
    }

    /// Nội dung menu "Mở gần đây" (dùng chung cho menu cổ điển và Ribbon).
    pub(super) fn recent_menu(&mut self, ui: &mut egui::Ui) {
        let recent = self.settings.recent.clone();
        if recent.is_empty() {
            ui.label(tr("(trống)", "(empty)"));
        }
        for p in recent {
            let name = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if ui
                .button(name)
                .on_hover_text(p.display().to_string())
                .clicked()
            {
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
    }

    /// Nút chọn ngôn ngữ (góc phải).
    pub(super) fn lang_menu(&mut self, ui: &mut egui::Ui) {
        let label = if self.settings.english {
            "🌐 English"
        } else {
            "🌐 Tiếng Việt"
        };
        ui.menu_button(label, |ui| {
            if ui
                .selectable_label(!self.settings.english, "Tiếng Việt")
                .clicked()
            {
                self.set_language(false);
            }
            if ui
                .selectable_label(self.settings.english, "English")
                .clicked()
            {
                self.set_language(true);
            }
        });
    }

    /// Menu View theo bố cục của Bluebeam Revu.
    fn view_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(290.0);
        let has = self.has_doc();
        let fit = cur_ref!(self).map(|(t, _)| t.fit).unwrap_or(Fit::None);
        self.cmd_check(ui, ctx, "view.fit_page", fit == Fit::Page);
        self.cmd_check(ui, ctx, "view.fit_width", fit == Fit::Width);
        self.cmd_item(ui, ctx, "view.actual_size");
        ui.menu_button(tr("Thu phóng", "Zoom"), |ui| {
            self.cmd_item(ui, ctx, "view.zoom_in");
            self.cmd_item(ui, ctx, "view.zoom_out");
            ui.separator();
            for z in ZOOM_PRESETS {
                if ui.button(format!("{z:.0}%")).clicked() {
                    self.set_zoom(z / 100.0 * Z100);
                }
            }
        });
        ui.separator();
        let l = self.settings.layout;
        for (lay, id) in [
            (Layout::Single, "layout.single"),
            (Layout::Continuous, "layout.continuous"),
            (Layout::Facing, "layout.facing"),
            (Layout::FacingContinuous, "layout.facing_continuous"),
        ] {
            self.cmd_check(ui, ctx, id, l == lay);
        }
        self.cmd_check(ui, ctx, "layout.cover_page", self.settings.cover_page);
        ui.separator();
        ui.menu_button(tr("Xoay khi xem", "Rotate View"), |ui| {
            self.cmd_item(ui, ctx, "view.rotate_cw");
            self.cmd_item(ui, ctx, "view.rotate_ccw");
            ui.label(tr(
                "(chỉ xoay khi xem, không thay đổi file)",
                "(view only, the file is not changed)",
            ));
        });
        ui.separator();
        self.split_menu_items(ui, ctx);
        ui.separator();
        self.cmd_check(ui, ctx, "view.rulers", self.settings.rulers);
        self.cmd_check(ui, ctx, "view.crosshair", self.settings.crosshair);
        self.cmd_check(ui, ctx, "view.grid", self.settings.grid);
        ui.separator();
        ui.menu_button(tr("Di chuyển", "Navigate"), |ui| {
            for id in ["nav.first", "nav.prev", "nav.next", "nav.last", "nav.goto"] {
                self.cmd_item(ui, ctx, id);
            }
        });
        let _ = has;
        self.cmd_check(ui, ctx, "view.thumbs", self.settings.show_thumbs);
        let on = self.settings.side_shown(Side::Outline);
        self.cmd_check(ui, ctx, "view.outline", on);
        self.cmd_item(ui, ctx, "bookmark.add");
        self.cmd_check(ui, ctx, "view.toolbar", self.settings.show_toolbar);
        self.cmd_check(ui, ctx, "view.night", self.settings.night);
        self.cmd_check(ui, ctx, "view.sharp_text", self.settings.sharp_text);
        self.cmd_check(ui, ctx, "view.fullscreen", self.fullscreen);
        ui.separator();
        ui.checkbox(
            &mut self.settings.restore_session,
            tr("Mở lại các file khi khởi động", "Reopen files on startup"),
        );
        ui.checkbox(
            &mut self.settings.tabs_multiline,
            tr(
                "Thanh tab nhiều dòng (tắt: thu ngắn tên tab phụ)",
                "Multi-row tab bar (off: shorten other tab names)",
            ),
        );
    }

    /// Các mục Split View (dùng chung cho menu View và menu Window).
    fn split_menu_items(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let split = self.settings.split;
        self.cmd_check(ui, ctx, "split.vertical", split == Some(SplitDir::Vertical));
        self.cmd_check(
            ui,
            ctx,
            "split.horizontal",
            split == Some(SplitDir::Horizontal),
        );
        for id in [
            "split.toggle",
            "split.switch",
            "split.balance",
            "split.unsplit",
        ] {
            self.cmd_item(ui, ctx, id);
        }
        let s = self.settings.sync;
        self.cmd_check(ui, ctx, "split.sync_document", s == SyncMode::Document);
        self.cmd_check(ui, ctx, "split.sync_page", s == SyncMode::Page);
    }

    pub(super) fn window_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(290.0);
        self.split_menu_items(ui, ctx);
        ui.separator();
        self.cmd_item(ui, ctx, "window.move_tab");
        self.cmd_item(ui, ctx, "window.open_in_other");
        ui.separator();
        // danh sách tài liệu đang mở
        let mut go: Option<(usize, usize)> = None;
        for (pi, p) in self.panes.iter().enumerate() {
            for (ti, t) in p.tabs.iter().enumerate() {
                let name = self.doc_title(t.doc);
                let label = if self.panes.len() > 1 {
                    format!("[{}] {}", pi + 1, name)
                } else {
                    name
                };
                if ui
                    .selectable_label(pi == self.focus && ti == p.active, label)
                    .clicked()
                {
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
            tr(
                "Chế độ: PORTABLE (không ghi gì vào máy)",
                "Mode: PORTABLE (nothing written to this PC)",
            )
        } else if install::is_running_installed() {
            tr("Chế độ: đã cài đặt", "Mode: installed")
        } else {
            tr("Chế độ: chạy trực tiếp", "Mode: running directly")
        };
        ui.label(mode);
        ui.label(format!(
            "{}: {}",
            tr("Dữ liệu", "Data"),
            ap.data_dir.display()
        ));
        if ui
            .button(tr("📂 Mở thư mục dữ liệu", "📂 Open data folder"))
            .clicked()
        {
            let _ = std::fs::create_dir_all(&ap.data_dir);
            install::open_folder(&ap.data_dir);
        }
        ui.separator();
        if !ap.portable {
            if ui
                .button(tr("Bật chế độ portable", "Enable portable mode"))
                .on_hover_text(tr("Tạo thư mục PdfEdit-data cạnh file exe. Lần chạy sau mọi dữ liệu sẽ nằm ở đó.", "Creates a PdfEdit-data folder next to the exe. From the next start all data is kept there."))
                .clicked()
            {
                self.status = match paths::enable_portable() {
                    Ok(d) => format!("{} ({}). {}", tr("Đã bật portable", "Portable mode enabled"), d.display(), tr("Khởi động lại để áp dụng.", "Restart to apply.")),
                    Err(e) => format!("{}: {e}", tr("Không bật được portable", "Could not enable portable mode")),
                };
            }
        } else if ui
            .button(tr("Tắt chế độ portable", "Disable portable mode"))
            .clicked()
        {
            self.status = match paths::disable_portable() {
                Ok(d) => format!(
                    "{} {}. {}",
                    tr(
                        "Đã tắt portable, chữ ký chép về",
                        "Portable mode disabled, signatures copied to"
                    ),
                    d.display(),
                    tr("Khởi động lại để áp dụng.", "Restart to apply.")
                ),
                Err(e) => format!("{}: {e}", tr("Lỗi", "Error")),
            };
        }
        if cfg!(windows) && !install::is_running_installed() {
            ui.checkbox(
                &mut self.install_desktop,
                tr("Tạo lối tắt ngoài Desktop", "Create desktop shortcut"),
            );
            let label = if install::is_installed() {
                tr("⬇ Cập nhật bản đã cài", "⬇ Update installed copy")
            } else {
                tr(
                    "⬇ Cài vào máy (Start Menu, Mở bằng PdfEdit)",
                    "⬇ Install (Start Menu, Open with PdfEdit)",
                )
            };
            if ui.button(label).clicked() {
                self.status = match install::install(self.install_desktop) {
                    Ok(p) => format!("{} {}", tr("Đã cài vào", "Installed to"), p.display()),
                    Err(e) => format!("{}: {e}", tr("Cài đặt lỗi", "Install failed")),
                };
            }
        }
        if cfg!(windows)
            && install::is_installed()
            && ui.button(tr("Gỡ cài đặt...", "Uninstall...")).clicked()
            && let Some(exe) = install::installed_exe()
        {
            let _ = std::process::Command::new(exe).arg("--uninstall").spawn();
        }
        ui.separator();
        ui.checkbox(
            &mut self.settings.ribbon,
            tr(
                "Giao diện Ribbon (tắt: menu cổ điển)",
                "Ribbon interface (off: classic menu)",
            ),
        );
        ui.checkbox(
            &mut self.settings.single_instance,
            tr(
                "Mở file vào tab của cửa sổ đang chạy",
                "Open files in tabs of the running window",
            ),
        );
        ui.separator();
        ui.label(format!("PdfEdit {}", env!("CARGO_PKG_VERSION")));
        ui.label("PDFium (BSD-3/Apache-2.0) – pdfium-binaries");
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            self.cmd_icon_button(ui, ctx, "edit.undo");
            self.cmd_icon_button(ui, ctx, "edit.redo");
            ui.separator();
            for (id, t) in [
                ("tool.pan", Tool::Pan),
                ("tool.select", Tool::Select),
                ("tool.select_text", Tool::SelectText),
                ("tool.edit_text", Tool::EditText),
                ("tool.snapshot", Tool::Snapshot),
                ("tool.cut_content", Tool::Cut),
                ("tool.erase", Tool::Erase),
                ("redact.mark", Tool::Redact),
            ] {
                self.cmd_selectable(ui, ctx, id, self.tool == t);
            }
            ui.separator();
            self.cmd_selectable(ui, ctx, "tool.lasso", self.lasso);
            ui.separator();
            ui.label(tr("Nền khi xoá:", "Erase fill:"));
            ui.selectable_value(&mut self.fill_mode, FillMode::White, tr("Trắng", "White"));
            ui.selectable_value(
                &mut self.fill_mode,
                FillMode::Paper,
                tr("Màu giấy", "Paper colour"),
            );
            ui.selectable_value(
                &mut self.fill_mode,
                FillMode::Custom,
                tr("Tuỳ chọn", "Custom"),
            );
            if self.fill_mode == FillMode::Custom {
                ui.color_edit_button_srgba(&mut self.fill_custom);
            }
            ui.separator();
            self.cmd_button(
                ui,
                ctx,
                "tools.signature",
                Some(tr("✍ Chữ ký", "✍ Signature")),
            );
            let (has_sel, has_obj) = cur_ref!(self)
                .map(|(t, _)| (t.sel.is_some() || t.asel.is_some(), t.sel.is_some()))
                .unwrap_or((false, false));
            if has_sel {
                ui.separator();
                if has_obj {
                    self.cmd_icon_button(ui, ctx, "obj.rotate_cw");
                }
                if ui
                    .button("🗑")
                    .on_hover_text(tr("Xoá đối tượng", "Delete object"))
                    .clicked()
                {
                    self.run_cmd(ctx, "edit.delete");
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
                if status_icon(ui, "nav.first", false)
                    .on_hover_text(tr("Trang đầu (Home)", "First page (Home)"))
                    .clicked()
                {
                    tab.goto(0, n);
                }
                if status_icon(ui, "nav.prev", false)
                    .on_hover_text(tr("Trang trước (PgUp)", "Previous page (PgUp)"))
                    .clicked()
                {
                    tab.goto(tab.page.saturating_sub(step), n);
                }
                let mut p = tab.page + 1;
                if ui
                    .add(egui::DragValue::new(&mut p).range(1..=n.max(1)).speed(0.1))
                    .changed()
                {
                    tab.goto(p - 1, n);
                }
                ui.label(format!("/ {n}"));
                if status_icon(ui, "nav.next", false)
                    .on_hover_text(tr("Trang sau (PgDn)", "Next page (PgDn)"))
                    .clicked()
                {
                    tab.goto(tab.page + step, n);
                }
                if status_icon(ui, "nav.last", false)
                    .on_hover_text(tr("Trang cuối (End)", "Last page (End)"))
                    .clicked()
                {
                    tab.goto(n.saturating_sub(1), n);
                }
                ui.separator();
                let pct = tab.zoom / Z100 * 100.0;
                egui::ComboBox::from_id_salt("zoom")
                    .width(80.0)
                    .selected_text(format!("{pct:.0}%"))
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                tab.fit == Fit::Width,
                                tr("Vừa chiều rộng", "Fit width"),
                            )
                            .clicked()
                        {
                            new_fit = Some(Fit::Width);
                        }
                        if ui
                            .selectable_label(tab.fit == Fit::Page, tr("Vừa trang", "Fit page"))
                            .clicked()
                        {
                            new_fit = Some(Fit::Page);
                        }
                        ui.separator();
                        for z in ZOOM_PRESETS {
                            if ui
                                .selectable_label((pct - z).abs() < 0.5, format!("{z:.0}%"))
                                .clicked()
                            {
                                new_zoom = Some(z / 100.0 * Z100);
                            }
                        }
                    });
                if status_icon(ui, "view.zoom_out", false)
                    .on_hover_text(tr("Thu nhỏ (Ctrl+−)", "Zoom out (Ctrl+−)"))
                    .clicked()
                {
                    step_zoom = Some(false);
                }
                if status_icon(ui, "view.zoom_in", false)
                    .on_hover_text(tr("Phóng to (Ctrl+=)", "Zoom in (Ctrl+=)"))
                    .clicked()
                {
                    step_zoom = Some(true);
                }
                // chỉnh nhanh: kích thước thật, vừa chiều rộng, vừa trang
                let actual = tab.fit == Fit::None && (pct - 100.0).abs() < 0.5;
                if status_icon(ui, "view.actual_size", actual)
                    .on_hover_text(tr(
                        "Kích thước thật – 100% (Ctrl+8)",
                        "Actual size – 100% (Ctrl+8)",
                    ))
                    .clicked()
                {
                    new_zoom = Some(Z100);
                }
                if status_icon(ui, "view.fit_width", tab.fit == Fit::Width)
                    .on_hover_text(tr(
                        "Vừa chiều rộng: trang rộng bằng cửa sổ (Ctrl+0)",
                        "Fit width: page width matches the window (Ctrl+0)",
                    ))
                    .clicked()
                {
                    new_fit = Some(Fit::Width);
                }
                if status_icon(ui, "view.fit_page", tab.fit == Fit::Page)
                    .on_hover_text(tr(
                        "Vừa trang: thấy trọn cả trang (Ctrl+9)",
                        "Fit page: show the whole page (Ctrl+9)",
                    ))
                    .clicked()
                {
                    new_fit = Some(Fit::Page);
                }
                ui.separator();
                for (l, icon, vi, en) in [
                    (
                        Layout::Single,
                        "layout.single",
                        "Một trang (Ctrl+4)",
                        "Single page (Ctrl+4)",
                    ),
                    (
                        Layout::Continuous,
                        "layout.continuous",
                        "Cuộn liên tục (Ctrl+5)",
                        "Continuous (Ctrl+5)",
                    ),
                    (
                        Layout::Facing,
                        "layout.facing",
                        "Hai trang (Ctrl+6)",
                        "Side-by-side (Ctrl+6)",
                    ),
                    (
                        Layout::FacingContinuous,
                        "layout.facing_continuous",
                        "Hai trang cuộn liên tục (Ctrl+7)",
                        "Continuous side-by-side (Ctrl+7)",
                    ),
                ] {
                    if status_icon(ui, icon, layout == l)
                        .on_hover_text(tr(vi, en))
                        .clicked()
                    {
                        new_layout = Some(l);
                    }
                }
                ui.separator();
            }
            // nút chia màn hình
            for (v, icon, vi, en) in [
                (
                    None,
                    "split.unsplit",
                    "Một khung (Ctrl+Shift+2)",
                    "Unsplit (Ctrl+Shift+2)",
                ),
                (
                    Some(SplitDir::Vertical),
                    "split.vertical",
                    "Chia dọc (Ctrl+2)",
                    "Split vertical (Ctrl+2)",
                ),
                (
                    Some(SplitDir::Horizontal),
                    "split.horizontal",
                    "Chia ngang (Ctrl+H)",
                    "Split horizontal (Ctrl+H)",
                ),
            ] {
                if status_icon(ui, icon, split == v)
                    .on_hover_text(tr(vi, en))
                    .clicked()
                {
                    new_split = Some(v);
                }
            }
            ui.separator();
            self.print_status(ui);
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
                    cancel = ui.button(tr("Huỷ", "Cancel")).clicked()
                        || ui.input(|i| i.key_pressed(Key::Escape));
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
        let Some((pi, ti)) = self.close_tab_req else {
            return;
        };
        let Some(doc_id) = self
            .panes
            .get(pi)
            .and_then(|p| p.tabs.get(ti))
            .map(|t| t.doc)
        else {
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
                ui.label(format!(
                    "{} \"{}\"?",
                    tr("Lưu thay đổi của", "Save changes to"),
                    name.trim_end_matches('*')
                ));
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
                } else if let Some(p) = self.signed_prompt.as_mut()
                    && p.doc == doc_id
                {
                    // file có chữ ký số: đóng tab sau khi người dùng chọn cách lưu
                    p.after = AfterSave::CloseTab(pi, ti);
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
        let dirty: Vec<String> = self
            .docs
            .iter()
            .filter(|d| d.ed.dirty)
            .map(|d| d.title())
            .collect();
        let mut action = 0;
        egui::Window::new(tr("Chưa lưu thay đổi", "Unsaved changes"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(tr(
                    "Các tài liệu sau có thay đổi chưa lưu:",
                    "These documents have unsaved changes:",
                ));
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
                if let Some(p) = self.signed_prompt.as_mut() {
                    p.after = AfterSave::CloseApp;
                }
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

    /// Hỏi cách lưu khi file gốc có chữ ký số: lưu bản sao hay ghi đè (làm hỏng chữ ký).
    pub(super) fn signed_save_dialog(&mut self, ctx: &egui::Context) {
        let Some((doc_id, after)) = self.signed_prompt.as_ref().map(|p| (p.doc, p.after)) else {
            return;
        };
        let Some(name) = self.doc(doc_id).map(|d| d.title()) else {
            self.signed_prompt = None;
            return;
        };
        let mut choice = None;
        egui::Window::new(tr("File có chữ ký số", "Digitally signed file"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label(format!(
                    "\"{}\" {}",
                    name.trim_end_matches('*'),
                    tr(
                        "có chữ ký số. Lưu thay đổi vào file này sẽ làm chữ ký mất hiệu lực.",
                        "is digitally signed. Saving changes into this file will invalidate the signature.",
                    )
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(tr("Lưu thành bản sao…", "Save as a copy…"))
                        .on_hover_text(tr(
                            "Giữ nguyên file gốc và chữ ký; lưu thay đổi sang file mới",
                            "Keep the original and its signature; save changes to a new file",
                        ))
                        .clicked()
                    {
                        choice = Some(SaveMode::SignedCopy);
                    }
                    let warn = egui::RichText::new(tr(
                        "Lưu vào file gốc (hỏng chữ ký)",
                        "Save into original (breaks signature)",
                    ))
                    .color(ui.visuals().warn_fg_color);
                    if ui.button(warn).clicked() {
                        choice = Some(SaveMode::SignedOverwrite);
                    }
                    if ui.button(tr("Huỷ", "Cancel")).clicked() {
                        choice = Some(SaveMode::Normal);
                    }
                });
            });
        let Some(mode) = choice else {
            return;
        };
        self.signed_prompt = None;
        if mode == SaveMode::Normal || !self.save_doc_ex(doc_id, mode) {
            return;
        }
        match after {
            AfterSave::Nothing => {}
            AfterSave::CloseTab(pi, ti) => self.close_tab(pi, ti),
            AfterSave::CloseApp => {
                if self.any_dirty() {
                    // còn tài liệu khác chưa lưu: hỏi lại
                    self.confirm_close_app = true;
                } else {
                    self.allow_close = true;
                    self.save_session(true);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}
