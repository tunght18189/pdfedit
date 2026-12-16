//! Giao diện PdfEdit: nhiều tab, menu song ngữ, các chế độ xem.

mod ctxmenu;
pub mod i18n;
pub mod instance;
pub mod settings;
mod sigtool;
mod tab;
mod thumbs;
mod util;
mod view;

use eframe::egui::{self, Color32, Key, Pos2, Rect, TextureHandle, Vec2};
use i18n::tr;
use image::RgbaImage;
use pdfedit::engine::{init_pdfium, ClipItem, Editor, PageGeom};
use pdfedit::geom::{Affine, Region, R};
use pdfium_render::prelude::Pdfium;
use settings::{Fit, Layout, SessionDoc, Settings};
use sigtool::SigTool;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tab::{Drag, Tab};
use util::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pan,
    Select,
    Snapshot,
    Cut,
    Erase,
}

impl Tool {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Tool::Pan => tr("✋ Pan (Shift+V)", "✋ Pan (Shift+V)"),
            Tool::Select => tr("⬉ Chọn (V)", "⬉ Select (V)"),
            Tool::Snapshot => tr("📷 Snapshot Content (G)", "📷 Snapshot Content (G)"),
            Tool::Cut => tr("✂ Cut Content (Shift+X)", "✂ Cut Content (Shift+X)"),
            Tool::Erase => tr("⌫ Erase Content (Shift+E)", "⌫ Erase Content (Shift+E)"),
        }
    }
    fn is_region(&self) -> bool {
        matches!(self, Tool::Snapshot | Tool::Cut | Tool::Erase)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    White,
    Paper,
    Custom,
}

const OPEN_EXT: [&str; 8] = ["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp"];
const ZOOM_PRESETS: [f32; 10] = [25.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 300.0, 400.0, 800.0];
/// zoom "100%": 1 point PDF = 1/72 inch trên màn hình 96 DPI
const Z100: f32 = 96.0 / 72.0;

pub fn placing_size(img: &RgbaImage, g: &PageGeom) -> (f32, f32) {
    // coi chữ ký scan ở 300 DPI, giới hạn chiều rộng 60..250 pt
    let mut w = img.width() as f32 * 72.0 / 300.0;
    let mut h = img.height() as f32 * 72.0 / 300.0;
    let k = if w < 60.0 { 60.0 / w } else if w > 250.0 { 250.0 / w } else { 1.0 };
    w *= k;
    h *= k;
    let k2 = (g.disp_w * 0.9 / w).min(g.disp_h * 0.9 / h).min(1.0);
    (w * k2, h * k2)
}

pub struct App {
    pdfium: Option<&'static Pdfium>,
    error: Option<String>,
    pub tabs: Vec<Tab>,
    pub active: usize,
    next_id: u64,
    pub settings: Settings,
    pub status: String,

    pub tool: Tool,
    pub lasso: bool,
    pub fill_mode: FillMode,
    pub fill_custom: Color32,
    pub clip: Option<ClipItem>,
    pub placing: Option<(RgbaImage, Option<TextureHandle>)>,
    pub sig: SigTool,

    server: Option<instance::Server>,
    pub thumb_panel_rect: Option<Rect>,
    pub view_rect: Option<Rect>,
    /// đang có file từ Explorer kéo ngang qua cửa sổ
    pub files_hovering: bool,
    pub os_pointer: Option<Pos2>,

    confirm_close_app: bool,
    allow_close: bool,
    close_tab_req: Option<usize>,
    goto_open: bool,
    goto_page: usize,
    install_desktop: bool,
    seen_version: u64,
    session_sig: String,
    session_saved_at: Instant,
    fullscreen: bool,
    last_drop: Option<(Instant, usize, usize)>,
    /// (trang, toạ độ hiển thị) nơi vừa bấm chuột phải
    pub ctx_point: Option<(usize, Pos2)>,
    props: Option<ctxmenu::PropsDialog>,
}

impl App {
    pub fn new(ctx: &egui::Context, files: Vec<PathBuf>) -> Self {
        let settings = Settings::load();
        i18n::set_english(settings.english);
        let (pdfium, error) = match init_pdfium() {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let server = if settings.single_instance { instance::start(ctx.clone()) } else { None };
        let mut app = App {
            pdfium,
            error,
            tabs: vec![],
            active: 0,
            next_id: 1,
            settings,
            status: tr("Mở file PDF/ảnh (Ctrl+O) hoặc kéo thả file vào cửa sổ.", "Open a PDF / image (Ctrl+O) or drop files onto the window.").into(),
            tool: Tool::Select,
            lasso: false,
            fill_mode: FillMode::White,
            fill_custom: Color32::WHITE,
            clip: None,
            placing: None,
            sig: SigTool::default(),
            server,
            thumb_panel_rect: None,
            view_rect: None,
            files_hovering: false,
            os_pointer: None,
            confirm_close_app: false,
            allow_close: false,
            close_tab_req: None,
            goto_open: false,
            goto_page: 1,
            install_desktop: true,
            seen_version: 0,
            session_sig: String::new(),
            session_saved_at: Instant::now(),
            fullscreen: false,
            last_drop: None,
            ctx_point: None,
            props: None,
        };
        // mở lại các file của lần trước
        if app.settings.restore_session && app.pdfium.is_some() {
            let docs = app.settings.session.clone();
            let active = app.settings.active;
            for d in &docs {
                if d.path.is_file() && app.open_tab(&d.path, false) {
                    let t = app.tabs.last_mut().unwrap();
                    t.fit = d.fit;
                    if d.zoom > 0.0 {
                        t.zoom = d.zoom;
                    }
                    t.goto(d.page);
                }
            }
            if active < app.tabs.len() {
                app.active = active;
            }
        }
        for f in files {
            app.open_path_any(&f);
        }
        app
    }

    fn tab(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    pub(super) fn report<T>(&mut self, r: anyhow::Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.status = format!("{}: {e:#}", tr("Lỗi", "Error"));
                None
            }
        }
    }

    // ------------------------------------------------------------------ mở / đóng tài liệu

    /// Mở file trong tab mới (hoặc chuyển tới tab đã mở file đó). Trả về true nếu thành công.
    fn open_tab(&mut self, p: &Path, activate: bool) -> bool {
        let Some(pdfium) = self.pdfium else { return false };
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if let Some(i) = self.tabs.iter().position(|t| t.ed.path.as_ref().map(|x| std::fs::canonicalize(x).unwrap_or(x.clone()) == canon).unwrap_or(false)) {
            if activate {
                self.active = i;
            }
            return true;
        }
        let r = if is_pdf(p) { Editor::open(pdfium, p) } else { Editor::open_image(pdfium, p) };
        match self.report(r) {
            Some(ed) => {
                let id = self.next_id;
                self.next_id += 1;
                let mut t = Tab::new(id, ed);
                if !is_pdf(p) {
                    t.source_hint = Some(canon.clone());
                }
                self.tabs.push(t);
                if activate || self.tabs.len() == 1 {
                    self.active = self.tabs.len() - 1;
                }
                if is_pdf(p) {
                    self.settings.add_recent(&canon);
                }
                self.status = format!("{} {}", tr("Đã mở", "Opened"), p.display());
                true
            }
            None => false,
        }
    }

    fn open_path_any(&mut self, p: &Path) {
        if is_supported_file(p) {
            self.open_tab(p, true);
        }
    }

    fn new_document(&mut self) {
        let Some(pdfium) = self.pdfium else { return };
        let r = Editor::new_empty(pdfium).and_then(|mut ed| {
            ed.insert_blank(0)?;
            ed.dirty = false;
            Ok(ed)
        });
        if let Some(ed) = self.report(r) {
            let id = self.next_id;
            self.next_id += 1;
            self.tabs.push(Tab::new(id, ed));
            self.active = self.tabs.len() - 1;
        }
    }

    fn open_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new().add_filter(tr("PDF / Ảnh", "PDF / Images"), &OPEN_EXT).pick_files() {
            for f in files {
                self.open_path_any(&f);
            }
        }
    }

    fn request_close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs[i].ed.dirty {
            self.close_tab_req = Some(i);
        } else {
            self.close_tab(i);
        }
    }

    fn close_tab(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.tabs.remove(i);
            if self.active >= self.tabs.len() {
                self.active = self.tabs.len().saturating_sub(1);
            } else if i < self.active {
                self.active -= 1;
            }
        }
    }

    /// Lưu tab `i`. `save_as`: hỏi đường dẫn mới. Trả về true nếu đã lưu.
    fn save_tab(&mut self, i: usize, save_as: bool) -> bool {
        let Some(tab) = self.tabs.get_mut(i) else { return false };
        let hint = tab.source_hint.clone();
        let ed = &mut tab.ed;
        let path = if save_as || ed.path.is_none() {
            let mut d = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
            if let Some(p) = ed.path.as_ref().or(hint.as_ref()) {
                if let Some(dir) = p.parent() {
                    d = d.set_directory(dir);
                }
                if let Some(n) = p.file_stem() {
                    d = d.set_file_name(format!("{}.pdf", n.to_string_lossy()));
                }
            }
            match d.save_file() {
                Some(mut p) => {
                    if p.extension().is_none() {
                        p.set_extension("pdf");
                    }
                    Some(p)
                }
                None => return false,
            }
        } else {
            None
        };
        let r = ed.save(path.as_deref());
        if self.report(r).is_some() {
            self.tabs[i].source_hint = None;
            let p = self.tabs[i].ed.path.clone().unwrap();
            self.settings.add_recent(&p);
            self.status = format!("{} {}", tr("Đã lưu", "Saved"), p.display());
            true
        } else {
            false
        }
    }

    fn any_dirty(&self) -> bool {
        self.tabs.iter().any(|t| t.ed.dirty)
    }

    // ------------------------------------------------------------------ phiên làm việc

    fn session_docs(&self) -> Vec<SessionDoc> {
        self.tabs
            .iter()
            .filter_map(|t| {
                let p = t.ed.path.clone()?;
                is_pdf(&p).then(|| SessionDoc { path: p, page: t.page, zoom: t.zoom, fit: t.fit })
            })
            .collect()
    }

    fn save_session(&mut self, force: bool) {
        let docs = self.session_docs();
        let sig = format!("{:?}|{}|{:?}", docs, self.active, (self.settings.english, self.settings.layout, self.settings.night, self.settings.show_thumbs, self.settings.sharp_text));
        if !force && (sig == self.session_sig || self.session_saved_at.elapsed().as_secs() < 3) {
            return;
        }
        // chỉ số tab đang mở trong danh sách đã lọc
        let active_path = self.tabs.get(self.active).and_then(|t| t.ed.path.clone());
        self.settings.active = docs.iter().position(|d| Some(&d.path) == active_path.as_ref()).unwrap_or(0);
        self.settings.session = docs;
        self.settings.save();
        self.session_sig = sig;
        self.session_saved_at = Instant::now();
    }

    // ------------------------------------------------------------------ thao tác nội dung

    fn fill_color(&self, page: usize, region: &Region) -> [u8; 3] {
        match self.fill_mode {
            FillMode::White => [255, 255, 255],
            FillMode::Custom => [self.fill_custom.r(), self.fill_custom.g(), self.fill_custom.b()],
            FillMode::Paper => self.sample_paper(page, region).unwrap_or([255, 255, 255]),
        }
    }

    /// Màu giấy quanh vùng chọn (trung vị viền ngoài) lấy từ ảnh trang đang hiển thị.
    fn sample_paper(&self, page: usize, region: &Region) -> Option<[u8; 3]> {
        let tab = self.tabs.get(self.active)?;
        let pt = tab.tex.get(&page)?;
        let g = tab.ed.geom(page).ok()?;
        let s = pt.img.width() as f32 / g.disp_w;
        let d = region.bbox().transform(&g.to_disp);
        let (w, h) = (pt.img.width() as i32, pt.img.height() as i32);
        let (x0, x1) = ((d.x0 * s) as i32 - 4, (d.x1 * s) as i32 + 4);
        let (y0, y1) = ((d.y0 * s) as i32 - 4, (d.y1 * s) as i32 + 4);
        let mut v: [Vec<u8>; 3] = Default::default();
        let mut push = |x: i32, y: i32| {
            if x >= 0 && y >= 0 && x < w && y < h {
                let p = pt.img.get_pixel(x as u32, y as u32);
                for c in 0..3 {
                    v[c].push(p[c]);
                }
            }
        };
        for x in x0..=x1 {
            push(x, y0);
            push(x, y1);
        }
        for y in y0..=y1 {
            push(x0, y);
            push(x1, y);
        }
        if v[0].is_empty() {
            return None;
        }
        let mut out = [0u8; 3];
        for c in 0..3 {
            v[c].sort_unstable();
            out[c] = v[c][v[c].len() / 2];
        }
        Some(out)
    }

    fn do_region(&mut self, page: usize, region: Region) {
        if !region.is_valid() {
            return;
        }
        let fill = self.fill_color(page, &region);
        let tool = self.tool;
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let r = match tool {
            Tool::Snapshot => tab.ed.snapshot(page, &region).map(Some),
            Tool::Cut => tab.ed.cut(page, &region, fill).map(Some),
            Tool::Erase => tab.ed.erase(page, &region, fill).map(|_| None),
            _ => Ok(None),
        };
        tab.sel = None;
        match self.report(r) {
            Some(Some(c)) => {
                set_system_clipboard(&c.image);
                self.status = if tool == Tool::Cut {
                    tr("Đã cắt vùng. Ctrl+V để dán.", "Region cut. Press Ctrl+V to paste.").into()
                } else {
                    format!(
                        "{} {}×{} px. {}",
                        tr("Đã chụp vùng", "Captured"),
                        c.image.width(),
                        c.image.height(),
                        tr("Ctrl+V để dán, Ctrl+Shift+V dán đúng chỗ.", "Ctrl+V to paste, Ctrl+Shift+V to paste in place.")
                    )
                };
                self.clip = Some(c);
            }
            Some(None) => self.status = tr("Đã xoá nội dung vùng chọn.", "Region content erased.").into(),
            None => {}
        }
    }

    pub(super) fn copy_selected(&mut self) -> bool {
        let Some(tab) = self.tabs.get(self.active) else { return false };
        let Some(s) = &tab.sel else { return false };
        let r = tab.ed.copy_object(s.page, s.index);
        if let Some(c) = self.report(r) {
            set_system_clipboard(&c.image);
            self.clip = Some(c);
            self.status = tr("Đã copy đối tượng.", "Object copied.").into();
            return true;
        }
        false
    }

    pub(super) fn delete_selected(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let Some(s) = tab.sel.take() else { return };
        let r = tab.ed.delete_object(s.page, s.index);
        self.report(r);
    }

    /// Dán. `in_place`: đúng vị trí gốc. Nếu không: đặt tâm tại con trỏ (nếu trên trang).
    pub(super) fn paste(&mut self, ctx: &egui::Context, in_place: bool) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let (page, at) = match (in_place, tab.hover) {
            (false, Some((pg, d))) => (pg, Some(d)),
            _ => (tab.page, None),
        };
        let Ok(g) = tab.ed.geom(page) else { return };
        let sys = get_system_clipboard();
        let clip = match (&self.clip, sys) {
            (Some(c), Some(img)) if img.dimensions() == c.image.dimensions() => ClipItem { image: c.image.clone(), rect: c.rect, page: c.page },
            (_, Some(img)) => {
                // ảnh ngoài (ví dụ Snipping Tool): coi là 150 DPI, không quá 60% trang
                let mut w = img.width() as f32 * 72.0 / 150.0;
                let mut h = img.height() as f32 * 72.0 / 150.0;
                let k = (g.disp_w * 0.6 / w).min(g.disp_h * 0.6 / h).min(1.0);
                w *= k;
                h *= k;
                ClipItem { image: img, rect: R { x0: 0.0, y0: 0.0, x1: w, y1: h }, page: usize::MAX }
            }
            (Some(c), None) => ClipItem { image: c.image.clone(), rect: c.rect, page: c.page },
            (None, None) => {
                self.status = tr("Clipboard trống.", "Clipboard is empty.").into();
                return;
            }
        };
        let d = clip.rect.transform(&g.to_disp);
        let target = if in_place && clip.page != usize::MAX {
            clip.rect
        } else {
            let c = at.unwrap_or(Pos2::new(g.disp_w / 2.0, g.disp_h / 2.0));
            let r = Rect::from_center_size(c, Vec2::new(d.w(), d.h()));
            R { x0: r.min.x, y0: r.min.y, x1: r.max.x, y1: r.max.y }.transform(&g.to_page)
        };
        let tab = &mut self.tabs[self.active];
        match tab.ed.paste(page, &clip, target) {
            Ok(idx) => {
                self.tool = Tool::Select;
                view::select_index(ctx, tab, page, idx);
                self.status = tr(
                    "Đã dán. Kéo để di chuyển, kéo điểm vuông để đổi kích thước, kéo chấm tròn xanh để xoay (Shift: bước 15°).",
                    "Pasted. Drag to move, drag the square handles to resize, drag the green dot to rotate (Shift: 15° steps).",
                )
                .into();
            }
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    fn place_image_at(&mut self, ctx: &egui::Context, img: RgbaImage, page: usize, center_disp: Pos2) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let Ok(g) = tab.ed.geom(page) else { return };
        let (w, h) = placing_size(&img, &g);
        let r = Rect::from_center_size(center_disp, Vec2::new(w, h));
        let target = R { x0: r.min.x, y0: r.min.y, x1: r.max.x, y1: r.max.y }.transform(&g.to_page);
        match tab.ed.add_image(page, &img, target) {
            Ok(idx) => {
                self.tool = Tool::Select;
                view::select_index(ctx, tab, page, idx);
                self.status = tr("Đã đặt ảnh. Kéo để chỉnh vị trí, kích thước, góc xoay.", "Image placed. Drag to adjust position, size and rotation.").into();
            }
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    pub(super) fn rotate_selected(&mut self, ctx: &egui::Context, deg: f32) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let Some(s) = &tab.sel else { return };
        let (page, index) = (s.page, s.index);
        let (cx, cy) = s.frame.apply(0.5, 0.5);
        match tab.ed.transform_object(page, index, Affine::rotate_about(deg, cx, cy)) {
            Ok(()) => view::select_index(ctx, tab, page, index),
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    // ------------------------------------------------------------------ thao tác trang

    fn insert_files(&mut self, files: &[PathBuf], at: usize) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let mut pos = at;
        let mut total = 0;
        let mut errs = vec![];
        for f in files {
            match tab.ed.insert_file(f, pos) {
                Ok(n) => {
                    pos += n;
                    total += n;
                }
                Err(e) => errs.push(format!("{}: {e}", f.display())),
            }
        }
        tab.after_doc_change();
        tab.thumb_sel = (at..at + total).collect();
        if total > 0 {
            tab.page = at;
            tab.pending_scroll_to = Some(at);
        }
        self.status = if errs.is_empty() {
            format!("{} {} {}.", tr("Đã chèn", "Inserted"), total, tr("trang", "page(s)"))
        } else {
            format!("{} {} {}. {}: {}", tr("Đã chèn", "Inserted"), total, tr("trang", "page(s)"), tr("Lỗi", "Errors"), errs.join("; "))
        };
    }

    fn rotate_pages(&mut self, cw: bool) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let pages = tab.selected_pages();
        let r = tab.ed.rotate_pages(&pages, cw);
        tab.after_doc_change();
        self.report(r);
    }

    pub(super) fn delete_pages(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let pages = tab.selected_pages();
        if pages.len() >= tab.ed.page_count() {
            self.status = tr("Không thể xoá tất cả các trang.", "Cannot delete all pages.").into();
            return;
        }
        let r = tab.ed.delete_pages(&pages);
        let first = pages.first().copied().unwrap_or(0);
        tab.page = first;
        tab.after_doc_change();
        tab.thumb_sel = [tab.page].into();
        self.report(r);
    }

    fn page_ops_buttons(&mut self, ui: &mut egui::Ui) {
        let has = !self.tabs.is_empty();
        ui.add_enabled_ui(has, |ui| {
            if ui.button(tr("➕ Chèn trang trắng sau trang chọn", "➕ Insert blank page after selection")).clicked() {
                if let Some(tab) = self.tab() {
                    let at = tab.selected_pages().last().map(|p| p + 1).unwrap_or(0);
                    let r = tab.ed.insert_blank(at);
                    tab.after_doc_change();
                    tab.goto(at);
                    self.report(r);
                }
            }
            if ui.button(tr("📄 Chèn file (PDF / ảnh)...", "📄 Insert file (PDF / image)...")).clicked() {
                if let Some(files) = rfd::FileDialog::new().add_filter(tr("PDF / Ảnh", "PDF / Images"), &OPEN_EXT).pick_files() {
                    let at = self.tabs[self.active].selected_pages().last().map(|p| p + 1).unwrap_or(0);
                    self.insert_files(&files, at);
                }
            }
            if ui.button(tr("🗑 Xoá trang đã chọn", "🗑 Delete selected pages")).clicked() {
                self.delete_pages();
            }
            if ui.button(tr("⟳ Xoay phải 90°", "⟳ Rotate right 90°")).clicked() {
                self.rotate_pages(true);
            }
            if ui.button(tr("⟲ Xoay trái 90°", "⟲ Rotate left 90°")).clicked() {
                self.rotate_pages(false);
            }
        });
    }

    // ------------------------------------------------------------------ xem

    fn set_zoom(&mut self, z: f32) {
        if let Some(t) = self.tab() {
            t.zoom = z.clamp(0.05, 16.0);
            t.fit = Fit::None;
            t.last_zoom_change = Instant::now();
        }
    }

    fn zoom_step(&mut self, up: bool) {
        if let Some(t) = self.tab() {
            let pct = t.zoom / Z100 * 100.0;
            let next = if up {
                ZOOM_PRESETS.iter().copied().find(|&p| p > pct + 0.5).unwrap_or(pct * 1.25)
            } else {
                ZOOM_PRESETS.iter().rev().copied().find(|&p| p < pct - 0.5).unwrap_or(pct / 1.25)
            };
            let z = next / 100.0 * Z100;
            self.set_zoom(z);
        }
    }

    fn set_fit(&mut self, f: Fit) {
        if let Some(t) = self.tab() {
            t.fit = f;
            t.pending_scroll_to = Some(t.page);
        }
    }

    fn set_layout(&mut self, l: Layout) {
        self.settings.layout = l;
        if let Some(t) = self.tab() {
            t.pending_scroll_to = Some(t.page);
        }
    }

    fn goto_rel(&mut self, delta: i64) {
        let layout = self.settings.layout;
        if let Some(t) = self.tab() {
            let step = if layout.is_facing() { 2 } else { 1 } * delta;
            let n = t.ed.page_count() as i64;
            let p = (t.page as i64 + step).clamp(0, n - 1) as usize;
            t.goto(p);
        }
    }
}

// ============================================================================ khung chính

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // file gửi từ tiến trình khác (mở file khi PdfEdit đang chạy)
        let mut incoming: Vec<PathBuf> = vec![];
        let mut wake = false;
        if let Some(s) = &self.server {
            incoming = std::mem::take(&mut *s.inbox.lock().unwrap());
            wake = std::mem::take(&mut *s.wake.lock().unwrap());
        }
        for f in incoming {
            self.open_path_any(&f);
        }
        if wake {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        let title = match self.tabs.get(self.active) {
            Some(t) => format!("{} – PdfEdit", t.title()),
            None => "PdfEdit".into(),
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));

        if ctx.input(|i| i.viewport().close_requested()) {
            if self.any_dirty() && !self.allow_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm_close_app = true;
            } else {
                self.save_session(true);
            }
        }

        if let Some(err) = &self.error {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading(tr("Không tải được PDFium", "Could not load PDFium"));
                ui.label(err);
            });
            return;
        }

        // file từ Explorer đang kéo ngang qua: lấy vị trí con trỏ từ hệ điều hành
        self.files_hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        self.os_pointer = if self.files_hovering { os_pointer_pos(&ctx) } else { None };
        if self.files_hovering {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);

        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| self.menu_bar(ui, &ctx));
        });
        if self.settings.show_toolbar && !self.fullscreen {
            egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui, &ctx));
        }
        egui::Panel::top("tabs").show(ui, |ui| self.tab_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.settings.show_thumbs && !self.fullscreen {
            egui::Panel::left("thumbs")
                .resizable(true)
                .default_size(self.settings.thumbs_width)
                .show(ui, |ui| self.thumbnails(ui, &ctx));
        } else {
            self.thumb_panel_rect = None;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(if self.settings.night { Color32::from_gray(20) } else { Color32::from_gray(90) }))
            .show(ui, |ui| self.page_view(ui, &ctx));

        // vùng thả file trên trang: mở thành tab mới
        if self.files_hovering {
            if let (Some(v), Some(p)) = (self.view_rect, self.os_pointer) {
                if v.contains(p) || self.tabs.is_empty() {
                    let pa = ctx.layer_painter(egui::LayerId::debug());
                    pa.rect_filled(v, 0.0, Color32::from_rgba_unmultiplied(40, 120, 230, 50));
                    pa.text(v.center(), egui::Align2::CENTER_CENTER, tr("Thả để mở trong tab mới", "Drop to open in a new tab"), egui::FontId::proportional(26.0), Color32::WHITE);
                }
            }
        }

        self.signature_window(&ctx);
        self.goto_dialog(&ctx);
        self.props_dialog(&ctx);
        self.close_tab_dialog(&ctx);
        self.close_app_dialog(&ctx);

        let v: u64 = self.tabs.iter().map(|t| t.ed.version()).sum::<u64>() + self.tabs.len() as u64;
        if v != self.seen_version {
            self.seen_version = v;
            ctx.request_repaint();
        }
        self.save_session(false);
    }
}

impl App {
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| is_supported_file(p)).collect());
        if dropped.is_empty() {
            return;
        }
        // vị trí con trỏ lúc thả (lấy trực tiếp từ hệ điều hành)
        let p = os_pointer_pos(ctx);
        let over_thumbs = match (p, self.thumb_panel_rect) {
            (Some(p), Some(r)) => r.contains(p) && !self.tabs.is_empty(),
            _ => false,
        };
        // Windows có thể gửi nhiều file thả cùng lúc rải qua vài khung hình: chèn nối tiếp nhau
        let cont = self.last_drop.filter(|(t, _, tab)| t.elapsed().as_millis() < 400 && *tab == self.active);
        if over_thumbs || cont.is_some() {
            let at = match cont {
                Some((_, next, _)) => next,
                None => thumbs::insert_index(&self.tabs[self.active].thumb_rects, p.unwrap()),
            };
            let before = self.tabs[self.active].ed.page_count();
            self.insert_files(&dropped, at);
            let added = self.tabs[self.active].ed.page_count() - before;
            self.last_drop = Some((Instant::now(), at + added, self.active));
        } else {
            for f in dropped {
                self.open_path_any(&f);
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (cmd, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::F11) {
            self.toggle_fullscreen(ctx);
        }
        if pressed(Key::F4) {
            self.settings.show_thumbs = !self.settings.show_thumbs;
        }
        if cmd {
            if pressed(Key::O) {
                self.open_dialog();
            }
            if pressed(Key::N) {
                self.new_document();
            }
            if self.tabs.is_empty() {
                return;
            }
            if pressed(Key::S) {
                self.save_tab(self.active, shift);
            }
            if pressed(Key::W) || pressed(Key::F4) {
                self.request_close_tab(self.active);
                return;
            }
            if pressed(Key::Tab) {
                let n = self.tabs.len();
                self.active = if shift { (self.active + n - 1) % n } else { (self.active + 1) % n };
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
                self.rotate_selected(ctx, -90.0);
            }
            if pressed(Key::Plus) || pressed(Key::Equals) {
                self.zoom_step(true);
            }
            if pressed(Key::Minus) {
                self.zoom_step(false);
            }
            if pressed(Key::Num0) {
                self.set_fit(Fit::Page);
            }
            if pressed(Key::Num1) {
                self.set_zoom(Z100);
            }
            if pressed(Key::Num2) {
                self.set_fit(Fit::Width);
            }
            if pressed(Key::G) {
                self.goto_page = self.tabs[self.active].page + 1;
                self.goto_open = true;
            }
            return;
        }
        if pressed(Key::Escape) {
            if self.fullscreen {
                self.toggle_fullscreen(ctx);
            }
            self.placing = None;
            if let Some(t) = self.tab() {
                t.drag = Drag::None;
                t.sel = None;
            }
        }
        if self.tabs.is_empty() {
            return;
        }
        if pressed(Key::V) {
            self.tool = if shift { Tool::Pan } else { Tool::Select };
        }
        if pressed(Key::G) {
            self.set_tool(Tool::Snapshot);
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
            let over_thumbs = ctx
                .input(|i| i.pointer.hover_pos())
                .zip(self.thumb_panel_rect)
                .map(|(p, r)| r.contains(p))
                .unwrap_or(false);
            if self.tabs[self.active].sel.is_some() && !over_thumbs {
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
            if let Some(t) = self.tab() {
                t.goto(0);
            }
        }
        if pressed(Key::End) {
            if let Some(t) = self.tab() {
                let n = t.ed.page_count();
                t.goto(n.saturating_sub(1));
            }
        }
    }

    pub(super) fn set_tool(&mut self, t: Tool) {
        self.tool = t;
        if t.is_region() {
            if let Some(tab) = self.tab() {
                tab.sel = None;
            }
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    pub(super) fn undo(&mut self) {
        if let Some(t) = self.tab() {
            let r = t.ed.undo();
            t.after_doc_change();
            self.report(r);
        }
    }

    pub(super) fn redo(&mut self) {
        if let Some(t) = self.tab() {
            let r = t.ed.redo();
            t.after_doc_change();
            self.report(r);
        }
    }

    // ------------------------------------------------------------------ menu

    fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let has_doc = !self.tabs.is_empty();
        ui.menu_button(tr("Tệp", "File"), |ui| {
            if ui.button(tr("Tạo mới            Ctrl+N", "New                 Ctrl+N")).clicked() {
                self.new_document();
            }
            if ui.button(tr("Mở...              Ctrl+O", "Open...             Ctrl+O")).clicked() {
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
            if ui.add_enabled(has_doc, egui::Button::new(tr("Lưu                Ctrl+S", "Save                Ctrl+S"))).clicked() {
                self.save_tab(self.active, false);
            }
            if ui.add_enabled(has_doc, egui::Button::new(tr("Lưu thành...       Ctrl+Shift+S", "Save as...          Ctrl+Shift+S"))).clicked() {
                self.save_tab(self.active, true);
            }
            if ui.add_enabled(has_doc, egui::Button::new(tr("Lưu tất cả", "Save all"))).clicked() {
                for i in 0..self.tabs.len() {
                    if self.tabs[i].ed.dirty {
                        self.save_tab(i, false);
                    }
                }
            }
            ui.separator();
            if ui.add_enabled(has_doc, egui::Button::new(tr("Đóng tab           Ctrl+W", "Close tab           Ctrl+W"))).clicked() {
                self.request_close_tab(self.active);
            }
            if ui.button(tr("Thoát", "Exit")).clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });

        ui.menu_button(tr("Sửa", "Edit"), |ui| {
            let (cu, cr) = self.tabs.get(self.active).map(|t| (t.ed.can_undo(), t.ed.can_redo())).unwrap_or((false, false));
            if ui.add_enabled(cu, egui::Button::new(tr("↶ Hoàn tác       Ctrl+Z", "↶ Undo           Ctrl+Z"))).clicked() {
                self.undo();
            }
            if ui.add_enabled(cr, egui::Button::new(tr("↷ Làm lại        Ctrl+Y", "↷ Redo           Ctrl+Y"))).clicked() {
                self.redo();
            }
            ui.separator();
            let has_sel = self.tabs.get(self.active).map(|t| t.sel.is_some()).unwrap_or(false);
            if ui.add_enabled(has_sel, egui::Button::new(tr("Cắt              Ctrl+X", "Cut              Ctrl+X"))).clicked() && self.copy_selected() {
                self.delete_selected();
            }
            if ui.add_enabled(has_sel, egui::Button::new(tr("Sao chép         Ctrl+C", "Copy             Ctrl+C"))).clicked() {
                self.copy_selected();
            }
            if ui.add_enabled(has_doc, egui::Button::new(tr("Dán              Ctrl+V", "Paste            Ctrl+V"))).clicked() {
                self.paste(ctx, false);
            }
            if ui.add_enabled(has_doc, egui::Button::new(tr("Dán đúng chỗ     Ctrl+Shift+V", "Paste in Place   Ctrl+Shift+V"))).clicked() {
                self.paste(ctx, true);
            }
            if ui.add_enabled(has_sel, egui::Button::new(tr("Xoá              Del", "Delete           Del"))).clicked() {
                self.delete_selected();
            }
            ui.separator();
            for t in [Tool::Pan, Tool::Select] {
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
            if ui.add_enabled(has_sel, egui::Button::new(tr("Xoay đối tượng 90° ⟳   Ctrl+R", "Rotate object 90° ⟳   Ctrl+R"))).clicked() {
                self.rotate_selected(ctx, -90.0);
            }
            if ui.add_enabled(has_sel, egui::Button::new(tr("Xoay đối tượng 90° ⟲", "Rotate object 90° ⟲"))).clicked() {
                self.rotate_selected(ctx, 90.0);
            }
        });

        ui.menu_button(tr("Xem", "View"), |ui| self.view_menu(ui, ctx));

        ui.menu_button(tr("Trang", "Pages"), |ui| self.page_ops_buttons(ui));

        ui.menu_button(tr("Công cụ", "Tools"), |ui| {
            if ui.button(tr("✍ Chữ ký / con dấu xoá nền...", "✍ Signature / stamp background removal...")).clicked() {
                self.sig.open = true;
            }
            if ui.add_enabled(has_doc, egui::Button::new(tr("🖼 Chèn ảnh vào trang...", "🖼 Insert image on page..."))).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("Ảnh", "Images"), &OPEN_EXT[1..]).pick_file() {
                    match image::open(&p) {
                        Ok(img) => {
                            self.placing = Some((img.to_rgba8(), None));
                            self.status = tr("Bấm vào trang để đặt ảnh (Esc để huỷ).", "Click on the page to place the image (Esc to cancel).").into();
                        }
                        Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                    }
                }
            }
        });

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

    fn set_language(&mut self, en: bool) {
        self.settings.english = en;
        i18n::set_english(en);
        self.settings.save();
    }

    fn view_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(tr("Bố cục trang", "Page layout"));
        for (l, vi, en) in [
            (Layout::Single, "▭ Một trang", "▭ Single page"),
            (Layout::Continuous, "☰ Cuộn liên tục", "☰ Continuous"),
            (Layout::Facing, "▭▭ Hai trang", "▭▭ Two pages"),
            (Layout::FacingContinuous, "☷ Hai trang cuộn liên tục", "☷ Two pages continuous"),
        ] {
            if ui.selectable_label(self.settings.layout == l, tr(vi, en)).clicked() {
                self.set_layout(l);
            }
        }
        ui.separator();
        ui.label(tr("Thu phóng", "Zoom"));
        let fit = self.tabs.get(self.active).map(|t| t.fit).unwrap_or(Fit::None);
        if ui.button(tr("🔍+ Phóng to          Ctrl +", "🔍+ Zoom in            Ctrl +")).clicked() {
            self.zoom_step(true);
        }
        if ui.button(tr("🔍− Thu nhỏ           Ctrl −", "🔍− Zoom out           Ctrl −")).clicked() {
            self.zoom_step(false);
        }
        if ui.button(tr("Kích thước thật (100%)   Ctrl+1", "Actual size (100%)    Ctrl+1")).clicked() {
            self.set_zoom(Z100);
        }
        if ui.selectable_label(fit == Fit::Width, tr("↔ Vừa chiều rộng      Ctrl+2", "↔ Fit width           Ctrl+2")).clicked() {
            self.set_fit(Fit::Width);
        }
        if ui.selectable_label(fit == Fit::Page, tr("⛶ Vừa trang            Ctrl+0", "⛶ Fit page            Ctrl+0")).clicked() {
            self.set_fit(Fit::Page);
        }
        ui.menu_button(tr("Mức zoom", "Zoom level"), |ui| {
            for z in ZOOM_PRESETS {
                if ui.button(format!("{z:.0}%")).clicked() {
                    self.set_zoom(z / 100.0 * Z100);
                }
            }
        });
        ui.separator();
        ui.label(tr("Di chuyển", "Navigate"));
        let has = !self.tabs.is_empty();
        ui.add_enabled_ui(has, |ui| {
            if ui.button(tr("⏮ Trang đầu            Home", "⏮ First page           Home")).clicked() {
                if let Some(t) = self.tab() {
                    t.goto(0);
                }
            }
            if ui.button(tr("◀ Trang trước          PgUp", "◀ Previous page        PgUp")).clicked() {
                self.goto_rel(-1);
            }
            if ui.button(tr("▶ Trang sau            PgDn", "▶ Next page            PgDn")).clicked() {
                self.goto_rel(1);
            }
            if ui.button(tr("⏭ Trang cuối           End", "⏭ Last page            End")).clicked() {
                if let Some(t) = self.tab() {
                    let n = t.ed.page_count();
                    t.goto(n.saturating_sub(1));
                }
            }
            if ui.button(tr("Đến trang...           Ctrl+G", "Go to page...          Ctrl+G")).clicked() {
                self.goto_page = self.tabs[self.active].page + 1;
                self.goto_open = true;
            }
        });
        ui.separator();
        ui.checkbox(&mut self.settings.show_thumbs, tr("Bảng trang (thumbnails)   F4", "Page thumbnails   F4"));
        ui.checkbox(&mut self.settings.show_toolbar, tr("Thanh công cụ", "Toolbar"));
        ui.checkbox(&mut self.settings.night, tr("🌙 Chế độ đọc ban đêm", "🌙 Night reading mode"));
        ui.checkbox(&mut self.settings.sharp_text, tr("Làm nét chữ (ClearType)", "Sharp text (ClearType)"));
        if ui.selectable_label(self.fullscreen, tr("⛶ Toàn màn hình        F11", "⛶ Full screen          F11")).clicked() {
            self.toggle_fullscreen(ctx);
        }
        ui.separator();
        ui.checkbox(&mut self.settings.restore_session, tr("Mở lại các file khi khởi động", "Reopen files on startup"));
    }

    fn help_menu(&mut self, ui: &mut egui::Ui) {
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
        if cfg!(windows) && install::is_installed() && ui.button(tr("Gỡ cài đặt...", "Uninstall...")).clicked() {
            if let Some(exe) = install::installed_exe() {
                let _ = std::process::Command::new(exe).arg("--uninstall").spawn();
            }
        }
        ui.separator();
        ui.checkbox(&mut self.settings.single_instance, tr("Mở file vào tab của cửa sổ đang chạy", "Open files in tabs of the running window"));
        ui.separator();
        ui.label(format!("PdfEdit {}", env!("CARGO_PKG_VERSION")));
        ui.label("PDFium (BSD-3/Apache-2.0) – pdfium-binaries");
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            for t in [Tool::Pan, Tool::Select, Tool::Snapshot, Tool::Cut, Tool::Erase] {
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
            let has_sel = self.tabs.get(self.active).map(|t| t.sel.is_some()).unwrap_or(false);
            if has_sel {
                ui.separator();
                if ui.button("⟳ 90°").on_hover_text(tr("Xoay đối tượng đang chọn", "Rotate selected object")).clicked() {
                    self.rotate_selected(ctx, -90.0);
                }
                if ui.button("🗑").on_hover_text(tr("Xoá đối tượng", "Delete object")).clicked() {
                    self.delete_selected();
                }
            }
        });
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let mut close: Option<usize> = None;
        let mut activate: Option<usize> = None;
        egui::ScrollArea::horizontal().id_salt("tabbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, t) in self.tabs.iter().enumerate() {
                    let active = i == self.active;
                    let frame = egui::Frame::new()
                        .fill(if active { ui.visuals().selection.bg_fill.gamma_multiply(0.6) } else { ui.visuals().faint_bg_color })
                        .corner_radius(4.0)
                        .inner_margin(egui::Margin::symmetric(8, 3));
                    frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let name = t.title();
                            let resp = ui.add(egui::Label::new(egui::RichText::new(name).strong()).sense(egui::Sense::click()));
                            let resp = match t.ed.path.as_ref() {
                                Some(p) => resp.on_hover_text(p.display().to_string()),
                                None => resp,
                            };
                            if resp.clicked() {
                                activate = Some(i);
                            }
                            if resp.middle_clicked() {
                                close = Some(i);
                            }
                            if ui.small_button("×").on_hover_text(tr("Đóng (Ctrl+W)", "Close (Ctrl+W)")).clicked() {
                                close = Some(i);
                            }
                        });
                    });
                }
                if ui.button("➕").on_hover_text(tr("Mở file (Ctrl+O)", "Open file (Ctrl+O)")).clicked() {
                    self.open_dialog();
                }
            });
        });
        if let Some(i) = activate {
            self.active = i;
        }
        if let Some(i) = close {
            self.request_close_tab(i);
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let layout = self.settings.layout;
        ui.horizontal(|ui| {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                let n = tab.ed.page_count();
                if ui.small_button("⏮").clicked() {
                    tab.goto(0);
                }
                if ui.small_button("◀").clicked() && tab.page > 0 {
                    let p = tab.page - if layout.is_facing() { 2 } else { 1 }.min(tab.page);
                    tab.goto(p);
                }
                let mut p = tab.page + 1;
                let r = ui.add(egui::DragValue::new(&mut p).range(1..=n.max(1)).speed(0.1));
                if r.changed() {
                    tab.goto(p - 1);
                }
                ui.label(format!("/ {n}"));
                if ui.small_button("▶").clicked() {
                    let p = (tab.page + if layout.is_facing() { 2 } else { 1 }).min(n.saturating_sub(1));
                    tab.goto(p);
                }
                if ui.small_button("⏭").clicked() {
                    tab.goto(n.saturating_sub(1));
                }
                ui.separator();
                let pct = tab.zoom / Z100 * 100.0;
                let mut new_zoom: Option<f32> = None;
                let mut new_fit: Option<Fit> = None;
                egui::ComboBox::from_id_salt("zoom")
                    .width(80.0)
                    .selected_text(format!("{pct:.0}%"))
                    .show_ui(ui, |ui| {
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
                if ui.small_button("−").clicked() {
                    new_zoom = Some(-1.0);
                }
                if ui.small_button("+").clicked() {
                    new_zoom = Some(-2.0);
                }
                ui.separator();
                let mut new_layout = None;
                for (l, icon, vi, en) in [
                    (Layout::Single, "▭", "Một trang", "Single page"),
                    (Layout::Continuous, "☰", "Cuộn liên tục", "Continuous"),
                    (Layout::Facing, "▭▭", "Hai trang", "Two pages"),
                    (Layout::FacingContinuous, "☷", "Hai trang cuộn liên tục", "Two pages continuous"),
                ] {
                    if ui.selectable_label(layout == l, icon).on_hover_text(tr(vi, en)).clicked() {
                        new_layout = Some(l);
                    }
                }
                ui.separator();
                match new_zoom {
                    Some(z) if z == -1.0 => self.zoom_step(false),
                    Some(z) if z == -2.0 => self.zoom_step(true),
                    Some(z) => self.set_zoom(z),
                    None => {}
                }
                if let Some(f) = new_fit {
                    self.set_fit(f);
                }
                if let Some(l) = new_layout {
                    self.set_layout(l);
                }
            }
            ui.label(&self.status);
        });
    }

    // ------------------------------------------------------------------ hộp thoại

    fn goto_dialog(&mut self, ctx: &egui::Context) {
        if !self.goto_open || self.tabs.is_empty() {
            self.goto_open = false;
            return;
        }
        let n = self.tabs[self.active].ed.page_count();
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
            self.tabs[self.active].goto(p);
            self.goto_open = false;
        } else if cancel {
            self.goto_open = false;
        }
    }

    fn close_tab_dialog(&mut self, ctx: &egui::Context) {
        let Some(i) = self.close_tab_req else { return };
        if i >= self.tabs.len() {
            self.close_tab_req = None;
            return;
        }
        let name = self.tabs[i].title();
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
                if self.save_tab(i, false) {
                    self.close_tab(i);
                }
                self.close_tab_req = None;
            }
            2 => {
                self.close_tab(i);
                self.close_tab_req = None;
            }
            3 => self.close_tab_req = None,
            _ => {}
        }
    }

    fn close_app_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_close_app {
            return;
        }
        let dirty: Vec<String> = self.tabs.iter().filter(|t| t.ed.dirty).map(|t| t.title()).collect();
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
                for i in 0..self.tabs.len() {
                    if self.tabs[i].ed.dirty {
                        self.save_tab(i, false);
                    }
                }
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
