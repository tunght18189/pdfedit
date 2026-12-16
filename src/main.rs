#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! PdfEdit – trình sửa PDF scan / ảnh, thao tác trực tiếp lên nội dung PDF.

use eframe::egui::{
    self, Color32, ColorImage, CursorIcon, Key, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2,
};
use image::RgbaImage;
use pdfedit::engine::{init_pdfium, ClipItem, Editor, ObjInfo, PageGeom};
use pdfedit::geom::{Affine, Region, R};
use pdfedit::signature::{self, InkMode, SigParams};
use pdfium_render::prelude::Pdfium;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--uninstall") {
        run_uninstall();
        return Ok(());
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PdfEdit")
        .with_inner_size([1400.0, 900.0])
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let opts = eframe::NativeOptions {
        viewport,
        // tự xử lý Ctrl+C / Ctrl+X / Ctrl+V để copy-dán ảnh
        clipboard_shortcuts: false,
        ..Default::default()
    };
    let start_file = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from);
    eframe::run_native(
        "PdfEdit",
        opts,
        Box::new(move |cc| {
            setup_fonts(&cc.egui_ctx);
            Ok(Box::new(App::new(start_file)))
        }),
    )
}

fn run_uninstall() {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let ok = MessageDialog::new()
        .set_title("Gỡ cài đặt PdfEdit")
        .set_description("Gỡ PdfEdit khỏi máy? (Thư viện chữ ký trong %APPDATA%\\PdfEdit được giữ lại)")
        .set_buttons(MessageButtons::YesNo)
        .show();
    if ok != MessageDialogResult::Yes {
        return;
    }
    let (level, msg) = match pdfedit::install::uninstall() {
        Ok(()) => (MessageLevel::Info, "Đã gỡ PdfEdit.".to_string()),
        Err(e) => (MessageLevel::Error, e),
    };
    MessageDialog::new().set_title("PdfEdit").set_level(level).set_description(msg).show();
}

/// Dùng font hệ thống có đủ dấu tiếng Việt (Segoe UI trên Windows).
fn setup_fonts(ctx: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ];
    for c in candidates {
        if let Ok(bytes) = std::fs::read(c) {
            let mut fonts = egui::FontDefinitions::default();
            fonts
                .font_data
                .insert("sys".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().insert(0, "sys".into());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}

// ============================================================================ trạng thái

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Pan,
    Select,
    Snapshot,
    Cut,
    Erase,
}

impl Tool {
    fn label(&self) -> &'static str {
        match self {
            Tool::Pan => "✋ Pan (Shift+V)",
            Tool::Select => "⬉ Chọn (V)",
            Tool::Snapshot => "📷 Snapshot Content (G)",
            Tool::Cut => "✂ Cut Content (Shift+X)",
            Tool::Erase => "⌫ Erase Content (Shift+E)",
        }
    }
    fn is_region(&self) -> bool {
        matches!(self, Tool::Snapshot | Tool::Cut | Tool::Erase)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FillMode {
    White,
    Paper,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Handle {
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

enum Drag {
    None,
    Pan,
    /// điểm toạ độ hiển thị (pt)
    Rect { start: Pos2, cur: Pos2 },
    Lasso { pts: Vec<Pos2> },
    Move { start: Pos2, cur: Pos2 },
    Resize { handle: Handle, orig: Rect, cur: Rect },
}

struct Selected {
    page: usize,
    index: usize,
    bounds: R,
    preview: Option<TextureHandle>,
}

struct PageTex {
    version: u64,
    width_px: u32,
    tex: TextureHandle,
    img: RgbaImage,
}

struct SigTool {
    open: bool,
    source: Option<RgbaImage>,
    params: SigParams,
    result: Option<RgbaImage>,
    preview: Option<TextureHandle>,
    dirty: bool,
    library: Vec<(PathBuf, TextureHandle, RgbaImage)>,
    library_loaded: bool,
}

struct PendingDrop {
    files: Vec<PathBuf>,
    after: usize, // chèn sau trang (1-based, 0 = đầu tài liệu)
}

struct App {
    pdfium: Option<&'static Pdfium>,
    ed: Option<Editor>,
    error: Option<String>,
    status: String,

    page: usize,
    zoom: f32,
    pan: Vec2,
    fit_pending: bool,
    last_zoom_change: Instant,

    tool: Tool,
    lasso: bool,
    fill_mode: FillMode,
    fill_custom: Color32,
    drag: Drag,
    sel: Option<Selected>,
    clip: Option<ClipItem>,
    placing: Option<(RgbaImage, Option<TextureHandle>)>,

    page_tex: Option<(usize, PageTex)>,
    thumbs: HashMap<usize, (u64, TextureHandle)>,
    thumb_sel: BTreeSet<usize>,
    thumb_anchor: usize,
    thumb_drag: Option<Vec<usize>>,
    thumb_drop_at: Option<usize>,

    sig: SigTool,
    pending_drop: Option<PendingDrop>,
    confirm_close: bool,
    allow_close: bool,
    hover_disp: Option<Pos2>,
    thumbs_focused: bool,
    seen_version: u64,
    install_desktop: bool,
}

impl App {
    fn new(start: Option<PathBuf>) -> Self {
        let (pdfium, error) = match init_pdfium() {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let mut app = App {
            pdfium,
            ed: None,
            error,
            status: "Mở file PDF/ảnh (Ctrl+O) hoặc kéo thả file vào cửa sổ.".into(),
            page: 0,
            zoom: 1.0,
            pan: Vec2::new(20.0, 20.0),
            fit_pending: true,
            last_zoom_change: Instant::now(),
            tool: Tool::Select,
            lasso: false,
            fill_mode: FillMode::White,
            fill_custom: Color32::WHITE,
            drag: Drag::None,
            sel: None,
            clip: None,
            placing: None,
            page_tex: None,
            thumbs: HashMap::new(),
            thumb_sel: BTreeSet::new(),
            thumb_anchor: 0,
            thumb_drag: None,
            thumb_drop_at: None,
            sig: SigTool {
                open: false,
                source: None,
                params: SigParams::default(),
                result: None,
                preview: None,
                dirty: false,
                library: vec![],
                library_loaded: false,
            },
            pending_drop: None,
            confirm_close: false,
            allow_close: false,
            hover_disp: None,
            thumbs_focused: false,
            seen_version: 0,
            install_desktop: true,
        };
        if let Some(p) = start {
            app.open_path(&p);
        }
        app
    }

    fn report<T>(&mut self, r: anyhow::Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.status = format!("Lỗi: {e:#}");
                None
            }
        }
    }

    fn open_path(&mut self, p: &Path) {
        let Some(pdfium) = self.pdfium else { return };
        let is_pdf = p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false);
        let r = if is_pdf { Editor::open(pdfium, p) } else { Editor::open_image(pdfium, p) };
        if let Some(ed) = self.report(r) {
            self.ed = Some(ed);
            self.page = 0;
            self.reset_view();
            self.status = format!("Đã mở {}", p.display());
        }
    }

    fn reset_view(&mut self) {
        self.sel = None;
        self.page_tex = None;
        self.thumbs.clear();
        self.thumb_sel.clear();
        self.thumb_sel.insert(self.page);
        self.fit_pending = true;
        self.drag = Drag::None;
    }

    fn after_doc_change(&mut self) {
        if let Some(ed) = &self.ed {
            let n = ed.page_count();
            if n == 0 {
                self.page = 0;
            } else if self.page >= n {
                self.page = n - 1;
            }
            self.thumb_sel.retain(|&i| i < n);
        }
        self.sel = None;
    }

    fn title(&self) -> String {
        match &self.ed {
            Some(ed) => {
                let name = ed
                    .path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Chưa đặt tên".into());
                format!("{}{} – PdfEdit", name, if ed.dirty { "*" } else { "" })
            }
            None => "PdfEdit".into(),
        }
    }

    fn fill_color(&self, region: &Region) -> [u8; 3] {
        match self.fill_mode {
            FillMode::White => [255, 255, 255],
            FillMode::Custom => [self.fill_custom.r(), self.fill_custom.g(), self.fill_custom.b()],
            FillMode::Paper => self.sample_paper(region).unwrap_or([255, 255, 255]),
        }
    }

    /// Lấy màu giấy quanh vùng chọn (trung vị viền ngoài) từ ảnh trang đang hiển thị.
    fn sample_paper(&self, region: &Region) -> Option<[u8; 3]> {
        let (pg, pt) = self.page_tex.as_ref()?;
        if *pg != self.page {
            return None;
        }
        let g = self.geom()?;
        let s = pt.img.width() as f32 / g.disp_w;
        let d = region.bbox().transform(&g.to_disp);
        let (w, h) = (pt.img.width() as i32, pt.img.height() as i32);
        let x0 = (d.x0 * s) as i32 - 4;
        let x1 = (d.x1 * s) as i32 + 4;
        let y0 = (d.y0 * s) as i32 - 4;
        let y1 = (d.y1 * s) as i32 + 4;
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

    fn geom(&self) -> Option<PageGeom> {
        self.ed.as_ref()?.geom(self.page).ok()
    }

    // ------------------------------------------------------------------ toạ độ

    fn page_origin(&self, view: Rect) -> Pos2 {
        view.min + self.pan
    }
    fn screen_to_disp(&self, view: Rect, s: Pos2) -> Pos2 {
        let o = self.page_origin(view);
        Pos2::new((s.x - o.x) / self.zoom, (s.y - o.y) / self.zoom)
    }
    fn disp_to_screen(&self, view: Rect, d: Pos2) -> Pos2 {
        self.page_origin(view) + d.to_vec2() * self.zoom
    }
    /// khung trang (toạ độ trang) -> khung trên màn hình
    fn page_rect_to_screen(&self, view: Rect, g: &PageGeom, r: &R) -> Rect {
        let d = r.transform(&g.to_disp);
        Rect::from_min_max(
            self.disp_to_screen(view, Pos2::new(d.x0, d.y0)),
            self.disp_to_screen(view, Pos2::new(d.x1, d.y1)),
        )
    }
    fn disp_rect_to_page(g: &PageGeom, r: Rect) -> R {
        R { x0: r.min.x, y0: r.min.y, x1: r.max.x, y1: r.max.y }.transform(&g.to_page)
    }

    // ------------------------------------------------------------------ thao tác

    fn undo(&mut self) {
        if let Some(ed) = &mut self.ed {
            let r = ed.undo();
            self.report(r);
            self.after_doc_change();
        }
    }
    fn redo(&mut self) {
        if let Some(ed) = &mut self.ed {
            let r = ed.redo();
            self.report(r);
            self.after_doc_change();
        }
    }

    fn select_object(&mut self, ctx: &egui::Context, page: usize, info: &ObjInfo) {
        let preview = self.ed.as_ref().and_then(|ed| ed.render_object(page, info.index, Some(1600)).ok()).map(|(img, _)| {
            ctx.load_texture("sel", to_color_image(&img), TextureOptions::LINEAR)
        });
        self.sel = Some(Selected { page, index: info.index, bounds: info.bounds, preview });
    }

    fn select_index(&mut self, ctx: &egui::Context, page: usize, index: usize) {
        let info = self
            .ed
            .as_ref()
            .and_then(|ed| ed.objects(page).ok())
            .and_then(|v| v.into_iter().find(|o| o.index == index));
        match info {
            Some(i) => self.select_object(ctx, page, &i),
            None => self.sel = None,
        }
    }

    fn do_region(&mut self, region: Region) {
        if !region.is_valid() {
            return;
        }
        let fill = self.fill_color(&region);
        let page = self.page;
        let Some(ed) = &mut self.ed else { return };
        match self.tool {
            Tool::Snapshot => {
                let r = ed.snapshot(page, &region);
                if let Some(c) = self.report(r) {
                    set_system_clipboard(&c.image);
                    self.status = format!("Đã chụp vùng {}×{} px. Ctrl+V để dán, Ctrl+Shift+V dán đúng chỗ.", c.image.width(), c.image.height());
                    self.clip = Some(c);
                }
            }
            Tool::Cut => {
                let r = ed.cut(page, &region, fill);
                if let Some(c) = self.report(r) {
                    set_system_clipboard(&c.image);
                    self.status = "Đã cắt vùng. Ctrl+V để dán.".into();
                    self.clip = Some(c);
                }
            }
            Tool::Erase => {
                let r = ed.erase(page, &region, fill);
                if self.report(r).is_some() {
                    self.status = "Đã xoá nội dung vùng chọn.".into();
                }
            }
            _ => {}
        }
        self.sel = None;
    }

    fn copy_selected(&mut self) -> bool {
        let (Some(ed), Some(s)) = (&self.ed, &self.sel) else { return false };
        let r = ed.copy_object(s.page, s.index);
        if let Some(c) = self.report(r) {
            set_system_clipboard(&c.image);
            self.clip = Some(c);
            self.status = "Đã copy đối tượng.".into();
            return true;
        }
        false
    }

    fn delete_selected(&mut self) {
        let Some(s) = self.sel.take() else { return };
        if let Some(ed) = &mut self.ed {
            let r = ed.delete_object(s.page, s.index);
            self.report(r);
        }
    }

    /// Dán. `in_place`: đúng vị trí gốc. `at`: điểm toạ độ hiển thị để đặt tâm ảnh.
    fn paste(&mut self, ctx: &egui::Context, in_place: bool, at: Option<Pos2>) {
        let Some(g) = self.geom() else { return };
        // Ảnh từ clipboard hệ thống (ví dụ ảnh chụp màn hình) nếu khác ảnh đã copy trong app.
        let sys = get_system_clipboard();
        let clip = match (&self.clip, sys) {
            (Some(c), Some(img)) if img.dimensions() == c.image.dimensions() => ClipItem { image: c.image.clone(), rect: c.rect, page: c.page },
            (_, Some(img)) => {
                // ảnh ngoài: coi là 150 DPI, không vượt quá 60% trang
                let mut w = img.width() as f32 * 72.0 / 150.0;
                let mut h = img.height() as f32 * 72.0 / 150.0;
                let k = (g.disp_w * 0.6 / w).min(g.disp_h * 0.6 / h).min(1.0);
                w *= k;
                h *= k;
                ClipItem { image: img, rect: R { x0: 0.0, y0: 0.0, x1: w, y1: h }, page: usize::MAX }
            }
            (Some(c), None) => ClipItem { image: c.image.clone(), rect: c.rect, page: c.page },
            (None, None) => {
                self.status = "Clipboard trống.".into();
                return;
            }
        };
        // kích thước theo toạ độ hiển thị
        let d = clip.rect.transform(&g.to_disp);
        let target = if in_place && clip.page != usize::MAX {
            clip.rect
        } else {
            let c = at.unwrap_or(Pos2::new(g.disp_w / 2.0, g.disp_h / 2.0));
            let r = Rect::from_center_size(c, Vec2::new(d.w(), d.h()));
            Self::disp_rect_to_page(&g, r)
        };
        let page = self.page;
        let Some(ed) = &mut self.ed else { return };
        let r = ed.paste(page, &clip, target);
        if let Some(idx) = self.report(r) {
            self.tool = Tool::Select;
            self.select_index(ctx, page, idx);
            self.status = "Đã dán. Kéo để di chuyển, kéo các điểm vuông để đổi kích thước.".into();
        }
    }

    fn place_image_at(&mut self, ctx: &egui::Context, img: RgbaImage, center_disp: Pos2) {
        let Some(g) = self.geom() else { return };
        let (w, h) = placing_size(&img, &g);
        let r = Rect::from_center_size(center_disp, Vec2::new(w, h));
        let target = Self::disp_rect_to_page(&g, r);
        let page = self.page;
        let Some(ed) = &mut self.ed else { return };
        let res = ed.add_image(page, &img, target);
        if let Some(idx) = self.report(res) {
            self.tool = Tool::Select;
            self.select_index(ctx, page, idx);
            self.status = "Đã đặt ảnh. Kéo để chỉnh vị trí / kích thước.".into();
        }
    }

    fn rotate_selected(&mut self, ctx: &egui::Context, deg: f32) {
        let Some(s) = &self.sel else { return };
        let (page, index, b) = (s.page, s.index, s.bounds);
        let cx = (b.x0 + b.x1) / 2.0;
        let cy = (b.y0 + b.y1) / 2.0;
        if let Some(ed) = &mut self.ed {
            let r = ed.transform_object(page, index, Affine::rotate_about(deg, cx, cy));
            self.report(r);
        }
        self.select_index(ctx, page, index);
    }

    fn save(&mut self, save_as: bool) {
        let Some(ed) = &mut self.ed else { return };
        let path = if save_as || ed.path.is_none() {
            let mut d = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
            if let Some(p) = &ed.path {
                if let Some(dir) = p.parent() {
                    d = d.set_directory(dir);
                }
                if let Some(n) = p.file_name() {
                    d = d.set_file_name(n.to_string_lossy());
                }
            }
            match d.save_file() {
                Some(mut p) => {
                    if p.extension().is_none() {
                        p.set_extension("pdf");
                    }
                    Some(p)
                }
                None => return,
            }
        } else {
            None
        };
        let r = ed.save(path.as_deref());
        if self.report(r).is_some() {
            self.status = format!("Đã lưu {}", self.ed.as_ref().unwrap().path.as_ref().unwrap().display());
        }
    }

    fn open_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("PDF / Ảnh", &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp"])
            .pick_file()
        {
            self.open_path(&p);
        }
    }

    fn insert_files(&mut self, files: &[PathBuf], at: usize) {
        let Some(ed) = &mut self.ed else { return };
        let mut pos = at;
        let mut total = 0;
        let mut errs = vec![];
        for f in files {
            match ed.insert_file(f, pos) {
                Ok(n) => {
                    pos += n;
                    total += n;
                }
                Err(e) => errs.push(format!("{}: {e}", f.display())),
            }
        }
        self.thumb_sel = (at..at + total).collect();
        if total > 0 {
            self.page = at;
        }
        self.after_doc_change();
        self.status = if errs.is_empty() {
            format!("Đã chèn {total} trang.")
        } else {
            format!("Đã chèn {total} trang. Lỗi: {}", errs.join("; "))
        };
    }

    fn selected_pages(&self) -> Vec<usize> {
        if self.thumb_sel.is_empty() { vec![self.page] } else { self.thumb_sel.iter().copied().collect() }
    }
}

fn placing_size(img: &RgbaImage, g: &PageGeom) -> (f32, f32) {
    // coi chữ ký scan ở 300 DPI, giới hạn chiều rộng 60..250 pt
    let mut w = img.width() as f32 * 72.0 / 300.0;
    let mut h = img.height() as f32 * 72.0 / 300.0;
    let k = if w < 60.0 { 60.0 / w } else if w > 250.0 { 250.0 / w } else { 1.0 };
    w *= k;
    h *= k;
    let k2 = (g.disp_w * 0.9 / w).min(g.disp_h * 0.9 / h).min(1.0);
    (w * k2, h * k2)
}

fn to_color_image(img: &RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
}

fn downscale(img: &RgbaImage, max: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w <= max && h <= max {
        return img.clone();
    }
    let k = max as f32 / w.max(h) as f32;
    image::imageops::resize(img, (w as f32 * k) as u32, (h as f32 * k) as u32, image::imageops::FilterType::Triangle)
}

fn set_system_clipboard(img: &RgbaImage) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_image(arboard::ImageData {
            width: img.width() as usize,
            height: img.height() as usize,
            bytes: std::borrow::Cow::Borrowed(img.as_raw()),
        });
    }
}

fn get_system_clipboard() -> Option<RgbaImage> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let d = cb.get_image().ok()?;
    RgbaImage::from_raw(d.width as u32, d.height as u32, d.bytes.into_owned())
}

fn is_supported_file(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(),
        Some("pdf" | "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" | "gif")
    )
}

fn handles(r: Rect) -> [(Handle, Pos2); 8] {
    let c = r.center();
    [
        (Handle::NW, r.left_top()),
        (Handle::N, Pos2::new(c.x, r.top())),
        (Handle::NE, r.right_top()),
        (Handle::E, Pos2::new(r.right(), c.y)),
        (Handle::SE, r.right_bottom()),
        (Handle::S, Pos2::new(c.x, r.bottom())),
        (Handle::SW, r.left_bottom()),
        (Handle::W, Pos2::new(r.left(), c.y)),
    ]
}

fn handle_cursor(h: Handle) -> CursorIcon {
    match h {
        Handle::N | Handle::S => CursorIcon::ResizeVertical,
        Handle::E | Handle::W => CursorIcon::ResizeHorizontal,
        Handle::NE | Handle::SW => CursorIcon::ResizeNeSw,
        Handle::NW | Handle::SE => CursorIcon::ResizeNwSe,
    }
}

/// Khung mới khi kéo điểm `h` tới vị trí `p` (toạ độ hiển thị). `keep` = giữ tỉ lệ.
fn resize_rect(orig: Rect, h: Handle, p: Pos2, keep: bool) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (orig.min.x, orig.min.y, orig.max.x, orig.max.y);
    match h {
        Handle::N => y0 = p.y,
        Handle::S => y1 = p.y,
        Handle::E => x1 = p.x,
        Handle::W => x0 = p.x,
        Handle::NE => {
            x1 = p.x;
            y0 = p.y
        }
        Handle::NW => {
            x0 = p.x;
            y0 = p.y
        }
        Handle::SE => {
            x1 = p.x;
            y1 = p.y
        }
        Handle::SW => {
            x0 = p.x;
            y1 = p.y
        }
    }
    let min = 2.0;
    if x1 - x0 < min {
        if matches!(h, Handle::W | Handle::NW | Handle::SW) { x0 = x1 - min } else { x1 = x0 + min }
    }
    if y1 - y0 < min {
        if matches!(h, Handle::N | Handle::NW | Handle::NE) { y0 = y1 - min } else { y1 = y0 + min }
    }
    if keep && matches!(h, Handle::NE | Handle::NW | Handle::SE | Handle::SW) {
        let ar = orig.width() / orig.height();
        let w = x1 - x0;
        let hgt = y1 - y0;
        let (nw, nh) = if w / hgt > ar { (hgt * ar, hgt) } else { (w, w / ar) };
        match h {
            Handle::SE => {
                x1 = x0 + nw;
                y1 = y0 + nh
            }
            Handle::NE => {
                x1 = x0 + nw;
                y0 = y1 - nh
            }
            Handle::SW => {
                x0 = x1 - nw;
                y1 = y0 + nh
            }
            _ => {
                x0 = x1 - nw;
                y0 = y1 - nh
            }
        }
    }
    Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1))
}

/// Phép biến đổi (toạ độ trang) đưa khung `a` thành khung `b`.
fn rect_to_rect(a: &R, b: &R) -> Affine {
    let sx = b.w() / a.w().max(1e-3);
    let sy = b.h() / a.h().max(1e-3);
    Affine::new(sx, 0.0, 0.0, sy, b.x0 - a.x0 * sx, b.y0 - a.y0 * sy)
}

// ============================================================================ giao diện

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(self.title()));

        // đóng cửa sổ khi còn thay đổi chưa lưu
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            if self.ed.as_ref().map(|e| e.dirty).unwrap_or(false) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm_close = true;
            }
        }

        if let Some(err) = &self.error {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Không tải được PDFium");
                ui.label(err);
                ui.label("Hãy đặt pdfium.dll (bản x64) cùng thư mục với PdfEdit.exe. Xem README.md.");
            });
            return;
        }

        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);

        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| self.menu_bar(ui, &ctx));
        });
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui, &ctx));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(ed) = &self.ed {
                    ui.label(format!("Trang {}/{}", self.page + 1, ed.page_count()));
                    ui.separator();
                    ui.label(format!("{:.0}%", self.zoom * 100.0 * 72.0 / 96.0));
                    ui.separator();
                }
                ui.label(&self.status);
            });
        });
        egui::Panel::left("thumbs")
            .resizable(true)
            .default_size(190.0)
            .show(ui, |ui| self.thumbnails(ui, &ctx));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::from_gray(90)))
            .show(ui, |ui| self.page_view(ui, &ctx));

        self.signature_window(&ctx);
        self.drop_dialog(&ctx);
        self.close_dialog(&ctx);

        // tài liệu vừa đổi -> vẽ lại ngay khung hình sau
        let v = self.ed.as_ref().map(|e| e.version()).unwrap_or(0);
        if v != self.seen_version {
            self.seen_version = v;
            ctx.request_repaint();
        }
    }
}

impl App {
    fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let has_doc = self.ed.is_some();
        ui.menu_button("Tệp", |ui| {
            if ui.button("Mở...          Ctrl+O").clicked() {
                self.open_dialog();
            }
            if ui.add_enabled(has_doc, egui::Button::new("Lưu            Ctrl+S")).clicked() {
                self.save(false);
            }
            if ui.add_enabled(has_doc, egui::Button::new("Lưu thành...  Ctrl+Shift+S")).clicked() {
                self.save(true);
            }
            ui.separator();
            if ui.add_enabled(has_doc, egui::Button::new("Đóng tài liệu")).clicked() {
                self.ed = None;
                self.reset_view();
            }
        });
        ui.menu_button("Sửa", |ui| {
            let (cu, cr) = self.ed.as_ref().map(|e| (e.can_undo(), e.can_redo())).unwrap_or((false, false));
            if ui.add_enabled(cu, egui::Button::new("↶ Undo   Ctrl+Z")).clicked() {
                self.undo();
            }
            if ui.add_enabled(cr, egui::Button::new("↷ Redo   Ctrl+Y")).clicked() {
                self.redo();
            }
            ui.separator();
            let has_sel = self.sel.is_some();
            if ui.add_enabled(has_sel, egui::Button::new("Cut      Ctrl+X")).clicked() {
                if self.copy_selected() {
                    self.delete_selected();
                }
            }
            if ui.add_enabled(has_sel, egui::Button::new("Copy     Ctrl+C")).clicked() {
                self.copy_selected();
            }
            if ui.add_enabled(has_doc, egui::Button::new("Paste    Ctrl+V")).clicked() {
                self.paste(ctx, false, None);
            }
            if ui.add_enabled(has_doc, egui::Button::new("Paste in Place   Ctrl+Shift+V")).clicked() {
                self.paste(ctx, true, None);
            }
            if ui.add_enabled(has_sel, egui::Button::new("Delete   Del")).clicked() {
                self.delete_selected();
            }
            ui.separator();
            for t in [Tool::Pan, Tool::Select] {
                if ui.selectable_label(self.tool == t, t.label()).clicked() {
                    self.tool = t;
                }
            }
            if ui.selectable_label(self.lasso, "◌ Lasso (Shift+O)").clicked() {
                self.lasso = !self.lasso;
            }
            ui.menu_button("PDF Content", |ui| {
                for t in [Tool::Snapshot, Tool::Cut, Tool::Erase] {
                    if ui.selectable_label(self.tool == t, t.label()).clicked() {
                        self.tool = t;
                        self.sel = None;
                    }
                }
            });
            ui.separator();
            if ui.add_enabled(has_sel, egui::Button::new("Xoay đối tượng 90° ⟳   Ctrl+R")).clicked() {
                self.rotate_selected(ctx, -90.0);
            }
            if ui.add_enabled(has_sel, egui::Button::new("Xoay đối tượng 90° ⟲")).clicked() {
                self.rotate_selected(ctx, 90.0);
            }
        });
        ui.menu_button("Trang", |ui| {
            ui.add_enabled_ui(has_doc, |ui| self.page_ops_buttons(ui));
        });
        ui.menu_button("Công cụ", |ui| {
            if ui.button("✍ Chữ ký / con dấu xoá nền...").clicked() {
                self.sig.open = true;
            }
            if ui.add_enabled(has_doc, egui::Button::new("🖼 Chèn ảnh vào trang...")).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Ảnh", &["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff"]).pick_file() {
                    match image::open(&p) {
                        Ok(img) => {
                            self.placing = Some((img.to_rgba8(), None));
                            self.status = "Bấm vào trang để đặt ảnh (Esc để huỷ).".into();
                        }
                        Err(e) => self.status = format!("Lỗi: {e}"),
                    }
                }
            }
        });
        ui.menu_button("Trợ giúp", |ui| self.help_menu(ui));
    }

    fn help_menu(&mut self, ui: &mut egui::Ui) {
        use pdfedit::{install, paths};
        let ap = paths::paths();
        let mode = if ap.portable {
            "Chế độ: PORTABLE (không ghi gì vào máy)"
        } else if install::is_running_installed() {
            "Chế độ: đã cài đặt"
        } else {
            "Chế độ: chạy trực tiếp"
        };
        ui.label(mode);
        ui.label(format!("Dữ liệu: {}", ap.data_dir.display()));
        if ui.button("📂 Mở thư mục dữ liệu").clicked() {
            let _ = std::fs::create_dir_all(&ap.data_dir);
            install::open_folder(&ap.data_dir);
        }
        ui.separator();
        if !ap.portable {
            if ui.button("🧳 Bật chế độ portable").on_hover_text("Tạo thư mục PdfEdit-data cạnh file exe. Lần chạy sau mọi dữ liệu sẽ nằm ở đó.").clicked() {
                self.status = match paths::enable_portable() {
                    Ok(d) => format!("Đã bật portable ({}). Khởi động lại PdfEdit để áp dụng.", d.display()),
                    Err(e) => format!("Không bật được portable (thư mục chỉ đọc?): {e}"),
                };
            }
        } else if ui.button("Tắt chế độ portable").clicked() {
            self.status = match paths::disable_portable() {
                Ok(d) => format!("Đã tắt portable, chữ ký chép về {}. Khởi động lại để áp dụng.", d.display()),
                Err(e) => format!("Lỗi: {e}"),
            };
        }
        if cfg!(windows) && !install::is_running_installed() {
            ui.checkbox(&mut self.install_desktop, "Tạo lối tắt ngoài Desktop");
            let label = if install::is_installed() { "⬇ Cập nhật bản đã cài" } else { "⬇ Cài vào máy (Start Menu, Mở bằng PdfEdit)" };
            if ui.button(label).clicked() {
                self.status = match install::install(self.install_desktop) {
                    Ok(p) => format!("Đã cài vào {}. Có thể tìm PdfEdit trong Start Menu.", p.display()),
                    Err(e) => format!("Cài đặt lỗi: {e}"),
                };
            }
        }
        if cfg!(windows) && install::is_installed() {
            if ui.button("Gỡ cài đặt...").clicked() {
                if let Some(exe) = install::installed_exe() {
                    let _ = std::process::Command::new(exe).arg("--uninstall").spawn();
                }
            }
        }
        ui.separator();
        ui.label(format!("PdfEdit {}", env!("CARGO_PKG_VERSION")));
        ui.label("PDFium (BSD-3/Apache-2.0) – pdfium-binaries");
    }

    fn page_ops_buttons(&mut self, ui: &mut egui::Ui) {
        if ui.button("➕ Chèn trang trắng sau trang chọn").clicked() {
            let at = self.selected_pages().last().map(|p| p + 1).unwrap_or(0);
            if let Some(ed) = &mut self.ed {
                let r = ed.insert_blank(at);
                self.report(r);
                self.thumb_sel = [at].into();
                self.page = at;
            }
            self.after_doc_change();
        }
        if ui.button("📄 Chèn file (PDF / ảnh)...").clicked() {
            if let Some(files) = rfd::FileDialog::new()
                .add_filter("PDF / Ảnh", &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp"])
                .pick_files()
            {
                let at = self.selected_pages().last().map(|p| p + 1).unwrap_or(0);
                self.insert_files(&files, at);
            }
        }
        if ui.button("🗑 Xoá trang đã chọn   Del").clicked() {
            self.delete_pages();
        }
        if ui.button("⟳ Xoay phải 90°").clicked() {
            let pages = self.selected_pages();
            if let Some(ed) = &mut self.ed {
                let r = ed.rotate_pages(&pages, true);
                self.report(r);
            }
            self.after_doc_change();
        }
        if ui.button("⟲ Xoay trái 90°").clicked() {
            let pages = self.selected_pages();
            if let Some(ed) = &mut self.ed {
                let r = ed.rotate_pages(&pages, false);
                self.report(r);
            }
            self.after_doc_change();
        }
    }

    fn delete_pages(&mut self) {
        let pages = self.selected_pages();
        let Some(ed) = &mut self.ed else { return };
        if pages.len() >= ed.page_count() {
            self.status = "Không thể xoá tất cả các trang.".into();
            return;
        }
        let r = ed.delete_pages(&pages);
        self.report(r);
        let first = pages.first().copied().unwrap_or(0);
        self.page = first;
        self.after_doc_change();
        self.thumb_sel = [self.page].into();
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            for t in [Tool::Pan, Tool::Select, Tool::Snapshot, Tool::Cut, Tool::Erase] {
                if ui.selectable_label(self.tool == t, t.label()).clicked() {
                    self.tool = t;
                    if t.is_region() {
                        self.sel = None;
                    }
                }
            }
            ui.separator();
            ui.toggle_value(&mut self.lasso, "◌ Lasso");
            ui.separator();
            ui.label("Màu nền khi xoá:");
            ui.selectable_value(&mut self.fill_mode, FillMode::White, "Trắng");
            ui.selectable_value(&mut self.fill_mode, FillMode::Paper, "Màu giấy (tự động)");
            ui.selectable_value(&mut self.fill_mode, FillMode::Custom, "Tuỳ chọn");
            if self.fill_mode == FillMode::Custom {
                ui.color_edit_button_srgba(&mut self.fill_custom);
            }
            ui.separator();
            if ui.button("➖").clicked() {
                self.zoom = (self.zoom / 1.25).max(0.05);
                self.last_zoom_change = Instant::now();
            }
            if ui.button("➕").clicked() {
                self.zoom = (self.zoom * 1.25).min(16.0);
                self.last_zoom_change = Instant::now();
            }
            if ui.button("Vừa trang").clicked() {
                self.fit_pending = true;
            }
            ui.separator();
            if ui.button("✍ Chữ ký").clicked() {
                self.sig.open = true;
            }
            if self.sel.is_some() {
                ui.separator();
                if ui.button("⟳ 90°").on_hover_text("Xoay đối tượng đang chọn").clicked() {
                    self.rotate_selected(ctx, -90.0);
                }
                if ui.button("🗑").on_hover_text("Xoá đối tượng").clicked() {
                    self.delete_selected();
                }
            }
        });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.ed.is_none() && !ctx.input(|i| i.modifiers.command) {
            return;
        }
        let (cmd, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        let hover = self.hover_disp;
        if cmd {
            if pressed(Key::O) {
                self.open_dialog();
            }
            if self.ed.is_none() {
                return;
            }
            if pressed(Key::S) {
                self.save(shift);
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
                self.paste(ctx, shift, if shift { None } else { hover });
            }
            if pressed(Key::R) {
                self.rotate_selected(ctx, -90.0);
            }
            if pressed(Key::Num0) {
                self.fit_pending = true;
            }
            return;
        }
        if pressed(Key::Escape) {
            self.placing = None;
            self.drag = Drag::None;
            self.sel = None;
        }
        if pressed(Key::V) {
            self.tool = if shift { Tool::Pan } else { Tool::Select };
        }
        if pressed(Key::G) {
            self.tool = Tool::Snapshot;
            self.sel = None;
        }
        if shift && pressed(Key::X) {
            self.tool = Tool::Cut;
            self.sel = None;
        }
        if shift && pressed(Key::E) {
            self.tool = Tool::Erase;
            self.sel = None;
        }
        if shift && pressed(Key::O) {
            self.lasso = !self.lasso;
        }
        if pressed(Key::Delete) {
            if self.sel.is_some() {
                self.delete_selected();
            } else if self.thumbs_focused {
                self.delete_pages();
            }
        }
        let n = self.ed.as_ref().map(|e| e.page_count()).unwrap_or(0);
        if pressed(Key::PageDown) && self.page + 1 < n {
            self.goto(self.page + 1);
        }
        if pressed(Key::PageUp) && self.page > 0 {
            self.goto(self.page - 1);
        }
    }

    fn goto(&mut self, p: usize) {
        if p != self.page {
            self.page = p;
            self.sel = None;
            self.drag = Drag::None;
            self.thumb_sel = [p].into();
            self.thumb_anchor = p;
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| is_supported_file(p)).collect()
        });
        if dropped.is_empty() {
            return;
        }
        if self.ed.is_none() {
            self.open_path(&dropped[0]);
            if dropped.len() > 1 {
                let n = self.ed.as_ref().map(|e| e.page_count()).unwrap_or(0);
                self.insert_files(&dropped[1..], n);
            }
            return;
        }
        // Vị trí chuột khi thả (nếu hệ điều hành báo) trên thumbnails -> chèn đúng chỗ đó luôn
        if let Some(at) = self.thumb_drop_at.take() {
            self.insert_files(&dropped, at);
            return;
        }
        let after = self.selected_pages().last().map(|p| p + 1).unwrap_or(0);
        self.pending_drop = Some(PendingDrop { files: dropped, after });
    }

    fn drop_dialog(&mut self, ctx: &egui::Context) {
        let Some(pd) = &mut self.pending_drop else { return };
        let n = self.ed.as_ref().map(|e| e.page_count()).unwrap_or(0);
        let mut action: Option<Option<usize>> = None;
        egui::Window::new("Chèn file")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!("Chèn {} file:", pd.files.len()));
                for f in pd.files.iter().take(6) {
                    ui.label(format!("  • {}", f.file_name().map(|s| s.to_string_lossy()).unwrap_or_default()));
                }
                ui.horizontal(|ui| {
                    ui.label("Chèn sau trang:");
                    ui.add(egui::DragValue::new(&mut pd.after).range(0..=n));
                    ui.label("(0 = lên đầu)");
                });
                ui.horizontal(|ui| {
                    if ui.button("Đầu tài liệu").clicked() {
                        pd.after = 0;
                    }
                    if ui.button("Cuối tài liệu").clicked() {
                        pd.after = n;
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("✔ Chèn").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                        action = Some(Some(pd.after));
                    }
                    if ui.button("Huỷ").clicked() {
                        action = Some(None);
                    }
                });
            });
        if let Some(a) = action {
            let pd = self.pending_drop.take().unwrap();
            if let Some(at) = a {
                self.insert_files(&pd.files, at);
            }
        }
    }

    fn close_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_close {
            return;
        }
        egui::Window::new("Chưa lưu thay đổi")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label("Tài liệu có thay đổi chưa lưu. Lưu trước khi thoát?");
                ui.horizontal(|ui| {
                    if ui.button("Lưu").clicked() {
                        self.save(false);
                        if !self.ed.as_ref().map(|e| e.dirty).unwrap_or(false) {
                            self.allow_close = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        self.confirm_close = false;
                    }
                    if ui.button("Không lưu").clicked() {
                        self.allow_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button("Huỷ").clicked() {
                        self.confirm_close = false;
                    }
                });
            });
    }

    // ------------------------------------------------------------------ thumbnails

    fn thumbnails(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.strong("Thumbnails");
        });
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.ed.is_some(), |ui| {
                ui.menu_button("Tuỳ chọn ▾", |ui| self.page_ops_buttons(ui));
                if ui.small_button("⟲").on_hover_text("Xoay trái").clicked() {
                    let pages = self.selected_pages();
                    if let Some(ed) = &mut self.ed {
                        let r = ed.rotate_pages(&pages, false);
                        self.report(r);
                    }
                }
                if ui.small_button("⟳").on_hover_text("Xoay phải").clicked() {
                    let pages = self.selected_pages();
                    if let Some(ed) = &mut self.ed {
                        let r = ed.rotate_pages(&pages, true);
                        self.report(r);
                    }
                }
                if ui.small_button("🗑").on_hover_text("Xoá trang").clicked() {
                    self.delete_pages();
                }
            });
        });
        ui.separator();
        let Some(n) = self.ed.as_ref().map(|e| e.page_count()) else {
            ui.label("Kéo thả file PDF / ảnh vào đây.");
            return;
        };
        let panel_rect = ui.available_rect_before_wrap();
        let pointer = ctx.input(|i| i.pointer.hover_pos());
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        self.thumbs_focused = pointer.map(|p| panel_rect.contains(p)).unwrap_or(false) || self.thumbs_focused && !ctx.input(|i| i.pointer.any_pressed());

        let thumb_w = (ui.available_width() - 30.0).clamp(80.0, 400.0);
        let mut renders_left = 3; // giới hạn số thumbnail render mỗi khung hình
        let mut rects: Vec<Rect> = Vec::with_capacity(n);
        let mut clicked: Option<usize> = None;
        let mut drag_start: Option<usize> = None;

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for i in 0..n {
                let g = self.ed.as_ref().unwrap().geom(i).ok();
                let ar = g.map(|g| g.disp_h / g.disp_w).unwrap_or(1.414).clamp(0.2, 5.0);
                let size = Vec2::new(thumb_w, thumb_w * ar);
                ui.vertical_centered(|ui| {
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                    rects.push(rect);
                    if ui.is_rect_visible(rect) {
                        let ver = self.ed.as_ref().unwrap().page_versions.get(i).copied().unwrap_or(0);
                        let need = self.thumbs.get(&i).map(|(v, _)| *v != ver).unwrap_or(true);
                        if need && renders_left > 0 {
                            renders_left -= 1;
                            let px = (thumb_w * ctx.pixels_per_point()) as u32;
                            if let Ok(img) = self.ed.as_ref().unwrap().render(i, px) {
                                let t = ctx.load_texture(format!("thumb{i}"), to_color_image(&img), TextureOptions::LINEAR);
                                self.thumbs.insert(i, (ver, t));
                            }
                        } else if need {
                            ctx.request_repaint();
                        }
                        let p = ui.painter();
                        p.rect_filled(rect, 0.0, Color32::WHITE);
                        if let Some((_, t)) = self.thumbs.get(&i) {
                            p.image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                        }
                        let selected = self.thumb_sel.contains(&i);
                        let stroke = if selected {
                            Stroke::new(3.0, Color32::from_rgb(40, 120, 230))
                        } else if i == self.page {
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

        // chọn trang
        if let Some(i) = clicked {
            let (ctrl, shift) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift));
            if ctrl {
                if !self.thumb_sel.remove(&i) {
                    self.thumb_sel.insert(i);
                }
                self.thumb_anchor = i;
            } else if shift {
                let (a, b) = (self.thumb_anchor.min(i), self.thumb_anchor.max(i));
                self.thumb_sel = (a..=b).collect();
            } else {
                self.thumb_sel = [i].into();
                self.thumb_anchor = i;
            }
            if self.page != i {
                self.page = i;
                self.sel = None;
                self.drag = Drag::None;
            }
        }

        // kéo thả để sắp xếp trang
        if let Some(i) = drag_start {
            if !self.thumb_sel.contains(&i) {
                self.thumb_sel = [i].into();
            }
            self.thumb_drag = Some(self.thumb_sel.iter().copied().collect());
        }
        let insert_index = |p: Pos2| -> usize {
            for (i, r) in rects.iter().enumerate() {
                if p.y < r.center().y {
                    return i;
                }
            }
            rects.len()
        };
        let mut indicator: Option<usize> = None;
        if self.thumb_drag.is_some() {
            if let Some(p) = pointer {
                indicator = Some(insert_index(p));
            }
            if ctx.input(|i| i.pointer.any_released()) {
                let pages = self.thumb_drag.take().unwrap();
                if let (Some(to), Some(ed)) = (indicator, &mut self.ed) {
                    let r = ed.move_pages(&pages, to);
                    if let Some(newidx) = self.report(r) {
                        self.thumb_sel = newidx.iter().copied().collect();
                        if let Some(&f) = newidx.first() {
                            self.page = f;
                        }
                    }
                    self.after_doc_change();
                }
                indicator = None;
            }
        }
        // file từ Explorer đang được kéo vào (chỉ có vị trí nếu hệ điều hành báo)
        self.thumb_drop_at = None;
        if hovering_files {
            if let Some(p) = pointer.filter(|p| panel_rect.contains(*p)) {
                let at = insert_index(p);
                self.thumb_drop_at = Some(at);
                indicator = Some(at);
            }
        }
        if let Some(at) = indicator {
            let y = if at < rects.len() {
                rects[at].top() - 3.0
            } else {
                rects.last().map(|r| r.bottom() + 14.0).unwrap_or(panel_rect.top())
            };
            let p = ui.painter_at(panel_rect);
            p.line_segment(
                [Pos2::new(panel_rect.left() + 4.0, y), Pos2::new(panel_rect.right() - 4.0, y)],
                Stroke::new(3.0, Color32::from_rgb(230, 80, 30)),
            );
        }
    }

    // ------------------------------------------------------------------ vùng xem trang

    fn page_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let view = ui.max_rect();
        let resp = ui.allocate_rect(view, Sense::click_and_drag());
        let painter = ui.painter_at(view);

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            painter.rect_filled(view, 0.0, Color32::from_rgba_unmultiplied(40, 120, 230, 60));
            painter.text(view.center(), egui::Align2::CENTER_CENTER, "Thả file để mở / chèn", egui::FontId::proportional(28.0), Color32::WHITE);
        }

        let Some(ed) = &self.ed else {
            painter.text(view.center(), egui::Align2::CENTER_CENTER, "Ctrl+O để mở PDF / ảnh, hoặc kéo thả file vào đây", egui::FontId::proportional(20.0), Color32::WHITE);
            return;
        };
        if ed.page_count() == 0 {
            return;
        }
        let Ok(g) = ed.geom(self.page) else { return };

        if self.fit_pending {
            self.zoom = ((view.width() - 40.0) / g.disp_w).min((view.height() - 40.0) / g.disp_h).max(0.05);
            let size = Vec2::new(g.disp_w, g.disp_h) * self.zoom;
            self.pan = (view.size() - size) / 2.0;
            self.pan.y = self.pan.y.max(20.0);
            self.fit_pending = false;
            self.last_zoom_change = Instant::now();
        }

        // --- zoom (Ctrl + lăn chuột) và cuộn
        let hover = resp.hover_pos();
        if let Some(hp) = hover {
            let (zd, scroll) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
            if (zd - 1.0).abs() > 1e-4 {
                let before = self.screen_to_disp(view, hp);
                self.zoom = (self.zoom * zd).clamp(0.05, 16.0);
                let after = self.disp_to_screen(view, before);
                self.pan += hp - after;
                self.last_zoom_change = Instant::now();
            } else if scroll != Vec2::ZERO {
                self.pan += scroll;
            }
        }

        // --- render trang (texture), render lại khi đổi nội dung hoặc zoom ổn định
        let ppp = ctx.pixels_per_point();
        let want_px = ((g.disp_w * self.zoom * ppp) as u32).clamp(64, 8000);
        let ver = ed.page_versions.get(self.page).copied().unwrap_or(0);
        let need = match &self.page_tex {
            Some((p, t)) if *p == self.page && t.version == ver => {
                let ratio = want_px as f32 / t.width_px as f32;
                (ratio > 1.15 || ratio < 0.6) && self.last_zoom_change.elapsed().as_millis() > 180
            }
            _ => true,
        };
        if need {
            if let Ok(img) = ed.render(self.page, want_px) {
                let tex = ctx.load_texture("page", to_color_image(&img), TextureOptions::LINEAR);
                self.page_tex = Some((self.page, PageTex { version: ver, width_px: want_px, tex, img }));
            }
        } else if self.last_zoom_change.elapsed().as_millis() < 250 {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }

        let page_screen = Rect::from_min_size(self.page_origin(view), Vec2::new(g.disp_w, g.disp_h) * self.zoom);
        painter.rect_filled(page_screen.translate(Vec2::new(3.0, 3.0)), 0.0, Color32::from_black_alpha(80));
        painter.rect_filled(page_screen, 0.0, Color32::WHITE);
        if let Some((_, t)) = &self.page_tex {
            painter.image(t.tex.id(), page_screen, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }

        let disp_hover = hover.map(|h| self.screen_to_disp(view, h));
        self.hover_disp = disp_hover.filter(|d| d.x >= 0.0 && d.y >= 0.0 && d.x <= g.disp_w && d.y <= g.disp_h);

        // --- đặt ảnh / chữ ký
        if self.placing.is_some() {
            ctx.set_cursor_icon(CursorIcon::Crosshair);
            if let (Some(hp), Some((img, tex))) = (hover, &mut self.placing) {
                let t = tex.get_or_insert_with(|| ctx.load_texture("placing", to_color_image(&downscale(img, 1200)), TextureOptions::LINEAR));
                let (w, h) = placing_size(img, &g);
                let r = Rect::from_center_size(hp, Vec2::new(w, h) * self.zoom);
                painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_white_alpha(200));
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(40, 120, 230)), StrokeKind::Outside);
            }
            if resp.clicked() {
                if let (Some(d), Some((img, _))) = (disp_hover, self.placing.take()) {
                    self.place_image_at(ctx, img, d);
                }
            }
            if resp.secondary_clicked() {
                self.placing = None;
            }
            return;
        }

        // --- tương tác chuột
        let press_origin = ctx.input(|i| i.pointer.press_origin());
        let middle = ctx.input(|i| i.pointer.middle_down());
        let space = ctx.input(|i| i.key_down(Key::Space));
        let shift = ctx.input(|i| i.modifiers.shift);
        let alt = ctx.input(|i| i.modifiers.alt);
        let sel_screen = self
            .sel
            .as_ref()
            .filter(|s| s.page == self.page)
            .map(|s| self.page_rect_to_screen(view, &g, &s.bounds));

        let effective_tool = if middle || space { Tool::Pan } else { self.tool };

        // con trỏ chuột
        if let Some(hp) = hover {
            let cur = match effective_tool {
                Tool::Pan => CursorIcon::Grab,
                Tool::Select => {
                    let h = sel_screen.and_then(|r| handles(r).into_iter().find(|(_, p)| p.distance(hp) < 7.0));
                    match h {
                        Some((h, _)) => handle_cursor(h),
                        None if sel_screen.map(|r| r.contains(hp)).unwrap_or(false) => CursorIcon::Move,
                        None => CursorIcon::Default,
                    }
                }
                _ => CursorIcon::Crosshair,
            };
            ctx.set_cursor_icon(cur);
        }

        if resp.drag_started() {
            let start_s = press_origin.unwrap_or(hover.unwrap_or(view.center()));
            let start = self.screen_to_disp(view, start_s);
            self.drag = match effective_tool {
                Tool::Pan => Drag::Pan,
                Tool::Select => {
                    let h = sel_screen.and_then(|r| handles(r).into_iter().find(|(_, p)| p.distance(start_s) < 7.0));
                    if let (Some((h, _)), Some(s)) = (h, &self.sel) {
                        let d = s.bounds.transform(&g.to_disp);
                        let orig = Rect::from_min_max(Pos2::new(d.x0, d.y0), Pos2::new(d.x1, d.y1));
                        Drag::Resize { handle: h, orig, cur: orig }
                    } else if sel_screen.map(|r| r.contains(start_s)).unwrap_or(false) {
                        Drag::Move { start, cur: start }
                    } else {
                        let (px, py) = g.to_page.apply(start.x, start.y);
                        let hit = self.ed.as_ref().unwrap().hit_test(self.page, px, py, alt);
                        match hit {
                            Some(info) => {
                                self.select_object(ctx, self.page, &info);
                                Drag::Move { start, cur: start }
                            }
                            None => {
                                self.sel = None;
                                Drag::None
                            }
                        }
                    }
                }
                _ => {
                    if self.lasso {
                        Drag::Lasso { pts: vec![start] }
                    } else {
                        Drag::Rect { start, cur: start }
                    }
                }
            };
        }

        if resp.dragged() {
            let cur = hover.or(ctx.input(|i| i.pointer.interact_pos())).map(|h| self.screen_to_disp(view, h));
            match &mut self.drag {
                Drag::Pan => self.pan += resp.drag_delta(),
                Drag::Rect { cur: c, .. } | Drag::Move { cur: c, .. } => {
                    if let Some(p) = cur {
                        *c = p;
                    }
                }
                Drag::Lasso { pts } => {
                    if let Some(p) = cur {
                        if pts.last().map(|l| l.distance(p) * self.zoom > 3.0).unwrap_or(true) {
                            pts.push(p);
                        }
                    }
                }
                Drag::Resize { handle, orig, cur: c } => {
                    if let Some(p) = cur {
                        *c = resize_rect(*orig, *handle, p, shift);
                    }
                }
                Drag::None => {}
            }
        }

        if resp.drag_stopped() {
            let drag = std::mem::replace(&mut self.drag, Drag::None);
            match drag {
                Drag::Rect { start, cur } => {
                    let r = Rect::from_two_pos(start, cur);
                    self.do_region(Region::Rect(Self::disp_rect_to_page(&g, r)));
                }
                Drag::Lasso { pts } => {
                    if pts.len() >= 3 {
                        let poly = pts.iter().map(|p| g.to_page.apply(p.x, p.y)).collect();
                        self.do_region(Region::Poly(poly));
                    }
                }
                Drag::Move { start, cur } => {
                    if let Some(s) = &self.sel {
                        let (page, index) = (s.page, s.index);
                        let (ax, ay) = g.to_page.apply(start.x, start.y);
                        let (bx, by) = g.to_page.apply(cur.x, cur.y);
                        if (bx - ax).abs() + (by - ay).abs() > 0.01 {
                            let r = self.ed.as_mut().unwrap().transform_object(page, index, Affine::translate(bx - ax, by - ay));
                            self.report(r);
                            self.select_index(ctx, page, index);
                        }
                    }
                }
                Drag::Resize { orig, cur, .. } => {
                    if let Some(s) = &self.sel {
                        let (page, index) = (s.page, s.index);
                        let a = Self::disp_rect_to_page(&g, orig);
                        let b = Self::disp_rect_to_page(&g, cur);
                        let r = self.ed.as_mut().unwrap().transform_object(page, index, rect_to_rect(&a, &b));
                        self.report(r);
                        self.select_index(ctx, page, index);
                    }
                }
                _ => {}
            }
        }

        if resp.clicked() && effective_tool == Tool::Select {
            if let Some(d) = disp_hover {
                let (px, py) = g.to_page.apply(d.x, d.y);
                match self.ed.as_ref().unwrap().hit_test(self.page, px, py, alt) {
                    Some(info) => self.select_object(ctx, self.page, &info),
                    None => self.sel = None,
                }
            }
        }

        // --- vẽ lớp phủ
        let blue = Color32::from_rgb(40, 120, 230);
        match &self.drag {
            Drag::Rect { start, cur } => {
                let r = Rect::from_two_pos(self.disp_to_screen(view, *start), self.disp_to_screen(view, *cur));
                painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(40, 120, 230, 40));
                painter.rect_stroke(r, 0.0, Stroke::new(1.5, blue), StrokeKind::Middle);
            }
            Drag::Lasso { pts } => {
                let sp: Vec<Pos2> = pts.iter().map(|p| self.disp_to_screen(view, *p)).collect();
                painter.add(egui::Shape::closed_line(sp, Stroke::new(1.5, blue)));
            }
            _ => {}
        }
        if let Some(s) = &self.sel {
            if s.page == self.page {
                let base = self.page_rect_to_screen(view, &g, &s.bounds);
                let r = match &self.drag {
                    Drag::Move { start, cur } => base.translate((*cur - *start) * self.zoom),
                    Drag::Resize { cur, .. } => Rect::from_min_max(self.disp_to_screen(view, cur.min), self.disp_to_screen(view, cur.max)),
                    _ => base,
                };
                let moving = matches!(self.drag, Drag::Move { .. } | Drag::Resize { .. });
                if moving {
                    // xem trước bằng GPU: che chỗ cũ mờ đi, vẽ ảnh ở chỗ mới
                    painter.rect_filled(base, 0.0, Color32::from_white_alpha(120));
                    if let Some(t) = &s.preview {
                        painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                }
                dashed_rect(&painter, r, blue);
                for (_, p) in handles(r) {
                    let hr = Rect::from_center_size(p, Vec2::splat(8.0));
                    painter.rect_filled(hr, 0.0, Color32::from_rgb(230, 190, 40));
                    painter.rect_stroke(hr, 0.0, Stroke::new(1.0, Color32::BLACK), StrokeKind::Inside);
                }
            }
        }
    }

    // ------------------------------------------------------------------ chữ ký

    fn signature_window(&mut self, ctx: &egui::Context) {
        if !self.sig.open {
            return;
        }
        if !self.sig.library_loaded {
            self.load_sig_library(ctx);
        }
        let mut open = self.sig.open;
        let mut place: Option<RgbaImage> = None;
        let mut remove: Option<usize> = None;
        egui::Window::new("✍ Chữ ký / con dấu – xoá nền")
            .open(&mut open)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("📂 Mở ảnh...").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("Ảnh", &["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff"]).pick_file() {
                            match image::open(&p) {
                                Ok(i) => {
                                    self.sig.source = Some(i.to_rgba8());
                                    self.sig.dirty = true;
                                }
                                Err(e) => self.status = format!("Lỗi: {e}"),
                            }
                        }
                    }
                    if ui.button("📋 Dán từ clipboard").clicked() {
                        match get_system_clipboard().or_else(|| self.clip.as_ref().map(|c| c.image.clone())) {
                            Some(i) => {
                                self.sig.source = Some(i);
                                self.sig.dirty = true;
                            }
                            None => self.status = "Clipboard không có ảnh.".into(),
                        }
                    }
                    if ui.add_enabled(self.clip.is_some(), egui::Button::new("✂ Lấy vùng vừa Snapshot")).on_hover_text("Dùng Snapshot (G) khoanh chữ ký trên trang, rồi bấm nút này").clicked() {
                        self.sig.source = self.clip.as_ref().map(|c| c.image.clone());
                        self.sig.dirty = true;
                    }
                });
                ui.separator();
                let p = &mut self.sig.params;
                let mut ch = false;
                ch |= ui.add(egui::Slider::new(&mut p.low, 0.0..=150.0).text("Ngưỡng nền (cao = xoá nhiều hơn)")).changed();
                ch |= ui.add(egui::Slider::new(&mut p.high, 10.0..=255.0).text("Ngưỡng mực đậm")).changed();
                if p.high < p.low + 5.0 {
                    p.high = p.low + 5.0;
                }
                ui.horizontal(|ui| {
                    ui.label("Màu mực:");
                    let mut set = |ui: &mut egui::Ui, m: InkMode, t: &str| {
                        if ui.selectable_label(p.ink == m, t).clicked() {
                            p.ink = m;
                            ch = true;
                        }
                    };
                    set(ui, InkMode::Keep, "Giữ màu gốc");
                    set(ui, InkMode::Force([0, 0, 0]), "Đen");
                    set(ui, InkMode::Force([15, 40, 160]), "Xanh");
                    set(ui, InkMode::Force([200, 20, 30]), "Đỏ");
                });
                if p.ink == InkMode::Keep {
                    ch |= ui.add(egui::Slider::new(&mut p.darken, 0.0..=1.0).text("Tăng đậm màu")).changed();
                }
                ch |= ui.checkbox(&mut p.auto_crop, "Tự cắt sát nét").changed();
                if ch {
                    self.sig.dirty = true;
                }
                if self.sig.dirty {
                    self.sig.dirty = false;
                    if let Some(src) = &self.sig.source {
                        let src = downscale(src, 2500);
                        let out = signature::remove_background(&src, &self.sig.params);
                        let prev = signature::checker_composite(&downscale(&out, 900));
                        self.sig.preview = Some(ctx.load_texture("sigprev", to_color_image(&prev), TextureOptions::LINEAR));
                        self.sig.result = Some(out);
                    }
                }
                ui.separator();
                if let Some(t) = &self.sig.preview {
                    let sz = t.resolution_vec2();
                    let k = (480.0 / sz.x).min(240.0 / sz.y).min(1.0);
                    ui.image((t.id(), sz * k));
                } else {
                    ui.label("Mở ảnh chụp/scan chữ ký hoặc con dấu để bắt đầu.");
                }
                ui.horizontal(|ui| {
                    let has = self.sig.result.is_some();
                    if ui.add_enabled(has && self.ed.is_some(), egui::Button::new("📌 Đặt vào trang")).clicked() {
                        place = self.sig.result.clone();
                    }
                    if ui.add_enabled(has, egui::Button::new("💾 Lưu vào thư viện")).clicked() {
                        let dir = sig_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        let name = format!("sig_{}.png", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
                        if let Some(r) = &self.sig.result {
                            match r.save(dir.join(&name)) {
                                Ok(_) => {
                                    self.status = format!("Đã lưu {}", dir.join(&name).display());
                                    self.sig.library_loaded = false;
                                }
                                Err(e) => self.status = format!("Lỗi: {e}"),
                            }
                        }
                    }
                    if ui.add_enabled(has, egui::Button::new("Xuất PNG...")).clicked() {
                        if let (Some(p), Some(r)) = (rfd::FileDialog::new().add_filter("PNG", &["png"]).set_file_name("chu_ky.png").save_file(), &self.sig.result) {
                            if let Err(e) = r.save(&p) {
                                self.status = format!("Lỗi: {e}");
                            }
                        }
                    }
                });
                ui.separator();
                ui.label("Thư viện (bấm để đặt vào trang):");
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
        if let Some(img) = place {
            if self.ed.is_some() {
                self.placing = Some((img, None));
                self.status = "Bấm vào trang để đặt chữ ký (Esc để huỷ). Sau đó kéo các điểm vuông để chỉnh kích thước.".into();
            }
        }
    }

    fn load_sig_library(&mut self, ctx: &egui::Context) {
        self.sig.library.clear();
        self.sig.library_loaded = true;
        let Ok(rd) = std::fs::read_dir(sig_dir()) else { return };
        let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().map(|e| e == "png").unwrap_or(false)).collect();
        files.sort();
        for p in files {
            if let Ok(img) = image::open(&p) {
                let img = img.to_rgba8();
                let prev = signature::checker_composite(&downscale(&img, 240));
                let t = ctx.load_texture(p.to_string_lossy(), to_color_image(&prev), TextureOptions::LINEAR);
                self.sig.library.push((p, t, img));
            }
        }
    }
}

fn sig_dir() -> PathBuf {
    pdfedit::paths::paths().signatures_dir()
}

fn dashed_rect(p: &egui::Painter, r: Rect, c: Color32) {
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.2, c), 5.0, 3.0));
}
