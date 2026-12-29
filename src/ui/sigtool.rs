//! Cửa sổ tạo chữ ký / con dấu xoá nền.

use super::App;
use super::i18n::tr;
use super::util::{downscale, get_system_clipboard, save_dialog, to_color_image};
use eframe::egui::{self, TextureHandle, TextureOptions};
use image::RgbaImage;
use pdfedit::signature::{self, InkMode, SigParams};
use std::path::PathBuf;

#[derive(Default)]
pub struct SigTool {
    pub open: bool,
    pub source: Option<RgbaImage>,
    pub params: SigParams,
    pub result: Option<RgbaImage>,
    pub preview: Option<TextureHandle>,
    pub dirty: bool,
    pub library: Vec<(PathBuf, TextureHandle, RgbaImage)>,
    pub library_loaded: bool,
}

fn sig_dir() -> PathBuf {
    pdfedit::paths::paths().signatures_dir()
}

const IMG_EXT: [&str; 7] = ["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff"];

impl App {
    pub(super) fn signature_window(&mut self, ctx: &egui::Context) {
        if !self.sig.open {
            return;
        }
        if !self.sig.library_loaded {
            self.load_sig_library(ctx);
        }
        let mut open = self.sig.open;
        let mut place: Option<RgbaImage> = None;
        let mut remove: Option<usize> = None;
        let has_doc = self.has_doc();
        egui::Window::new(tr(
            "✍ Chữ ký / con dấu – xoá nền",
            "✍ Signature / stamp – remove background",
        ))
        .open(&mut open)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button(tr("📂 Mở ảnh...", "📂 Open image...")).clicked()
                    && let Some(p) = rfd::FileDialog::new()
                        .add_filter(tr("Ảnh", "Images"), &IMG_EXT)
                        .pick_file()
                {
                    match image::open(&p) {
                        Ok(i) => {
                            self.sig.source = Some(i.to_rgba8());
                            self.sig.dirty = true;
                        }
                        Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                    }
                }
                if ui
                    .button(tr("📋 Dán từ clipboard", "📋 Paste from clipboard"))
                    .clicked()
                {
                    match get_system_clipboard()
                        .or_else(|| self.clip.as_ref().map(|c| c.image.clone()))
                    {
                        Some(i) => {
                            self.sig.source = Some(i);
                            self.sig.dirty = true;
                        }
                        None => {
                            self.status =
                                tr("Clipboard không có ảnh.", "No image on the clipboard.").into()
                        }
                    }
                }
                if ui
                    .add_enabled(
                        self.clip.is_some(),
                        egui::Button::new(tr("✂ Lấy vùng vừa Snapshot", "✂ Use last snapshot")),
                    )
                    .on_hover_text(tr(
                        "Dùng Snapshot (G) khoanh chữ ký trên trang, rồi bấm nút này",
                        "Use Snapshot (G) to capture a signature on the page, then click this",
                    ))
                    .clicked()
                {
                    self.sig.source = self.clip.as_ref().map(|c| c.image.clone());
                    self.sig.dirty = true;
                }
            });
            ui.separator();
            let p = &mut self.sig.params;
            let mut ch = false;
            ch |= ui
                .add(egui::Slider::new(&mut p.low, 0.0..=150.0).text(tr(
                    "Ngưỡng nền (cao = xoá nhiều hơn)",
                    "Background threshold (higher = remove more)",
                )))
                .changed();
            ch |= ui
                .add(
                    egui::Slider::new(&mut p.high, 10.0..=255.0)
                        .text(tr("Ngưỡng mực đậm", "Solid ink threshold")),
                )
                .changed();
            if p.high < p.low + 5.0 {
                p.high = p.low + 5.0;
            }
            ui.horizontal(|ui| {
                ui.label(tr("Màu mực:", "Ink colour:"));
                let mut set = |ui: &mut egui::Ui, m: InkMode, t: &str| {
                    if ui.selectable_label(p.ink == m, t).clicked() {
                        p.ink = m;
                        ch = true;
                    }
                };
                set(ui, InkMode::Keep, tr("Giữ màu gốc", "Keep original"));
                set(ui, InkMode::Force([0, 0, 0]), tr("Đen", "Black"));
                set(ui, InkMode::Force([15, 40, 160]), tr("Xanh", "Blue"));
                set(ui, InkMode::Force([200, 20, 30]), tr("Đỏ", "Red"));
            });
            if p.ink == InkMode::Keep {
                ch |= ui
                    .add(
                        egui::Slider::new(&mut p.darken, 0.0..=1.0)
                            .text(tr("Tăng đậm màu", "Darken ink")),
                    )
                    .changed();
            }
            ch |= ui
                .checkbox(&mut p.auto_crop, tr("Tự cắt sát nét", "Auto crop to ink"))
                .changed();
            if ch {
                self.sig.dirty = true;
            }
            if self.sig.dirty {
                self.sig.dirty = false;
                if let Some(src) = &self.sig.source {
                    let src = downscale(src, 2500);
                    let out = signature::remove_background(&src, &self.sig.params);
                    let prev = signature::checker_composite(&downscale(&out, 900));
                    self.sig.preview = Some(ctx.load_texture(
                        "sigprev",
                        to_color_image(&prev),
                        TextureOptions::LINEAR,
                    ));
                    self.sig.result = Some(out);
                }
            }
            ui.separator();
            if let Some(t) = &self.sig.preview {
                let sz = t.resolution_vec2();
                let k = (480.0 / sz.x).min(240.0 / sz.y).min(1.0);
                ui.image((t.id(), sz * k));
            } else {
                ui.label(tr(
                    "Mở ảnh chụp/scan chữ ký hoặc con dấu để bắt đầu.",
                    "Open a photo / scan of a signature or stamp to start.",
                ));
            }
            ui.horizontal(|ui| {
                let has = self.sig.result.is_some();
                if ui
                    .add_enabled(
                        has && has_doc,
                        egui::Button::new(tr("📌 Đặt vào trang", "📌 Place on page")),
                    )
                    .clicked()
                {
                    place = self.sig.result.clone();
                }
                if ui
                    .add_enabled(
                        has,
                        egui::Button::new(tr("💾 Lưu vào thư viện", "💾 Save to library")),
                    )
                    .clicked()
                {
                    let dir = sig_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let name = format!(
                        "sig_{}.png",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0)
                    );
                    if let Some(r) = &self.sig.result {
                        match r.save(dir.join(&name)) {
                            Ok(_) => {
                                self.status = format!(
                                    "{} {}",
                                    tr("Đã lưu", "Saved"),
                                    dir.join(&name).display()
                                );
                                self.sig.library_loaded = false;
                            }
                            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                        }
                    }
                }
                if ui
                    .add_enabled(has, egui::Button::new(tr("Xuất PNG...", "Export PNG...")))
                    .clicked()
                    && let (Some(p), Some(r)) = (
                        save_dialog(cur_ref!(self).and_then(|(_, d)| d.source_path()))
                            .add_filter("PNG", &["png"])
                            .set_file_name("signature.png")
                            .save_file(),
                        &self.sig.result,
                    )
                    && let Err(e) = r.save(&p)
                {
                    self.status = format!("{}: {e}", tr("Lỗi", "Error"));
                }
            });
            ui.separator();
            ui.label(tr(
                "Thư viện (bấm để đặt vào trang):",
                "Library (click to place on page):",
            ));
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, (_, t, img)) in self.sig.library.iter().enumerate() {
                        ui.vertical(|ui| {
                            let sz = t.resolution_vec2();
                            let k = (110.0 / sz.x).min(60.0 / sz.y);
                            if ui.add(egui::Button::image((t.id(), sz * k))).clicked() {
                                place = Some(img.clone());
                            }
                            if ui.small_button("🗑").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                });
            });
        });
        self.sig.open = open;
        if let Some(i) = remove {
            let (p, _, _) = self.sig.library.remove(i);
            let _ = std::fs::remove_file(p);
        }
        if let Some(img) = place
            && has_doc
        {
            self.placing = Some((img, None));
            self.status = tr(
                    "Bấm vào trang để đặt chữ ký (Esc để huỷ). Sau đó kéo để chỉnh vị trí, kích thước, góc xoay.",
                    "Click on the page to place the signature (Esc to cancel). Then drag to adjust position, size and rotation.",
                )
                .into();
        }
    }

    fn load_sig_library(&mut self, ctx: &egui::Context) {
        self.sig.library.clear();
        self.sig.library_loaded = true;
        let Ok(rd) = std::fs::read_dir(sig_dir()) else {
            return;
        };
        let mut files: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().map(|e| e == "png").unwrap_or(false))
            .collect();
        files.sort();
        for p in files {
            if let Ok(img) = image::open(&p) {
                let img = img.to_rgba8();
                let prev = signature::checker_composite(&downscale(&img, 240));
                let t = ctx.load_texture(
                    p.to_string_lossy(),
                    to_color_image(&prev),
                    TextureOptions::LINEAR,
                );
                self.sig.library.push((p, t, img));
            }
        }
    }
}
