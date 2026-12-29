//! Giao diện PdfEdit: tài liệu dùng chung, nhiều tab, Split View, menu song ngữ, các chế độ xem.

/// (tab, tài liệu) đang làm việc ở khung đang chọn. Mượn riêng `panes` và `docs` để vẫn dùng
/// được các trường khác của App (status, clip...) trong lúc giữ tab.
macro_rules! cur {
    ($s:expr) => {{
        let f = $s.focus;
        let docs = &mut $s.docs;
        $s.panes
            .get_mut(f)
            .and_then(|p| p.tabs.get_mut(p.active))
            .and_then(move |t| {
                let id = t.doc;
                docs.iter_mut().find(|d| d.id == id).map(move |d| (t, d))
            })
    }};
}

macro_rules! cur_ref {
    ($s:expr) => {{
        let f = $s.focus;
        let docs = &$s.docs;
        $s.panes
            .get(f)
            .and_then(|p| p.tabs.get(p.active))
            .and_then(move |t| docs.iter().find(|d| d.id == t.doc).map(move |d| (t, d)))
    }};
}

/// (tab, tài liệu) đang mở ở khung `pane`.
macro_rules! pane_cur {
    ($s:expr, $pane:expr) => {{
        let docs = &mut $s.docs;
        $s.panes
            .get_mut($pane)
            .and_then(|p| p.tabs.get_mut(p.active))
            .and_then(move |t| {
                let id = t.doc;
                docs.iter_mut().find(|d| d.id == id).map(move |d| (t, d))
            })
    }};
}

mod aiui;
mod annotui;
pub mod assoc;
mod commands;
mod convertui;
mod ctxmenu;
mod findbar;
pub mod i18n;
mod icons;
pub mod instance;
mod menus;
mod ocrui;
mod outlineui;
mod pageops;
mod panes;
mod printui;
mod protectui;
mod redactui;
mod ribbon;
pub mod settings;
mod signui;
mod sigtool;
mod tab;
mod tabbar;
mod textool;
mod textsel;
mod thumbs;
pub mod util;
mod view;

use eframe::egui::{self, Color32, Pos2, Rect, TextureHandle, Vec2};
use i18n::tr;
use image::RgbaImage;
use pdfedit::engine::{ClipItem, Editor, PageGeom, init_pdfium};
use pdfedit::geom::{Affine, R, Region};
use pdfedit::protect;
use pdfium_render::prelude::Pdfium;
use settings::{Fit, Layout, SessionDoc, Settings, Side, SplitDir};
use sigtool::SigTool;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tab::{DocSlot, Tab, view_geom};
use util::*;

/// Cách lưu một tài liệu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SaveMode {
    /// lưu vào đường dẫn hiện tại (file có chữ ký số thì hỏi trước)
    Normal,
    /// hỏi đường dẫn mới
    SaveAs,
    /// file gốc có chữ ký số: lưu thành bản sao, gợi ý tên khác
    SignedCopy,
    /// file gốc có chữ ký số: người dùng chấp nhận ghi đè, làm hỏng chữ ký
    SignedOverwrite,
}

/// Việc làm tiếp sau khi đã lưu xong file có chữ ký số.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum AfterSave {
    Nothing,
    CloseTab(usize, usize),
    CloseApp,
}

/// Hộp hỏi cách lưu file gốc có chữ ký số.
pub(super) struct SignedSavePrompt {
    pub doc: u64,
    pub after: AfterSave,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pan,
    Select,
    SelectText,
    Snapshot,
    Cut,
    Erase,
    /// đánh dấu vùng để bôi đen (redaction)
    Redact,
    EditText,
    /// công cụ chú thích
    Annot(pdfedit::engine::AnnotKind),
}

impl Tool {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Tool::Pan => tr("✋ Pan (Shift+V)", "✋ Pan (Shift+V)"),
            Tool::Select => tr("⬉ Chọn (V)", "⬉ Select (V)"),
            Tool::SelectText => tr("𝐓 Chọn chữ (Shift+T)", "𝐓 Select Text (Shift+T)"),
            Tool::Snapshot => tr("📷 Snapshot Content (G)", "📷 Snapshot Content (G)"),
            Tool::Cut => tr("✂ Cut Content (Shift+X)", "✂ Cut Content (Shift+X)"),
            Tool::Erase => tr("⌫ Erase Content (Shift+E)", "⌫ Erase Content (Shift+E)"),
            Tool::Redact => tr("■ Bôi đen (Shift+R)", "■ Redact (Shift+R)"),
            Tool::EditText => tr("𝐓 Sửa chữ (T)", "𝐓 Edit Text (T)"),
            Tool::Annot(k) => annotui::kind_label(*k),
        }
    }
    fn is_region(&self) -> bool {
        matches!(
            self,
            Tool::Snapshot | Tool::Cut | Tool::Erase | Tool::Redact
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    White,
    Paper,
    Custom,
}

pub(super) const OPEN_EXT: [&str; 8] = ["pdf", "png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp"];
const ZOOM_PRESETS: [f32; 10] = [
    25.0, 50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 300.0, 400.0, 800.0,
];
/// zoom "100%": 1 point PDF = 1/72 inch trên màn hình 96 DPI
const Z100: f32 = 96.0 / 72.0;

pub fn placing_size(img: &RgbaImage, g: &PageGeom) -> (f32, f32) {
    // coi chữ ký scan ở 300 DPI, giới hạn chiều rộng 60..250 pt
    let mut w = img.width() as f32 * 72.0 / 300.0;
    let mut h = img.height() as f32 * 72.0 / 300.0;
    let k = if w < 60.0 {
        60.0 / w
    } else if w > 250.0 {
        250.0 / w
    } else {
        1.0
    };
    w *= k;
    h *= k;
    let k2 = (g.disp_w * 0.9 / w).min(g.disp_h * 0.9 / h).min(1.0);
    (w * k2, h * k2)
}

/// Một khung xem của Split View, có thanh tab riêng.
#[derive(Default)]
pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// vùng xem trang trên màn hình ở khung hình trước
    pub view_rect: Option<Rect>,
}

pub struct App {
    pdfium: Option<&'static Pdfium>,
    error: Option<String>,
    pub docs: Vec<DocSlot>,
    /// tài liệu của phiên trước chưa nạp: id (như `Tab::doc`) -> đường dẫn; nạp khi tab được mở tới
    pending: HashMap<u64, PathBuf>,
    pub panes: Vec<Pane>,
    /// khung đang làm việc
    pub focus: usize,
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
    /// hộp thoại ký số PDF (chứng thư .pfx/.p12) và xác minh chữ ký
    pub sign: signui::SignUi,
    /// hộp thoại nhập mật khẩu khi mở PDF có mật khẩu (WO-7a)
    pub protect: protectui::ProtectUi,
    /// ô sửa chữ đang mở (công cụ Sửa chữ)
    pub text_edit: Option<textool::TextEditState>,
    /// "Giữ khung" khi sửa chữ
    pub text_fit: bool,
    /// ô nhập nội dung chú thích đang mở
    pub annot_edit: Option<annotui::AnnotEdit>,
    /// đường gấp khúc / đa giác đang vẽ
    pub poly: Option<annotui::Poly>,
    /// kiểu mới cho chú thích đang chọn, chờ nhả chuột để ghi: (trang, chỉ số, mô tả)
    pub pending_style: Option<(usize, usize, pdfedit::engine::AnnotSpec)>,
    /// nhận dạng chữ (OCR)
    pub ocr: ocrui::OcrUi,
    /// chuyển đổi PDF sang TXT / Markdown / ảnh (WO-8)
    pub convert: convertui::ConvertUi,
    /// hộp thoại In và lệnh in đang chạy (WO-9)
    pub print: printui::PrintUi,
    /// trợ lý AI, cài đặt AI
    pub ai: aiui::AiUi,
    /// trang đã chép / cắt (PDF dạng byte)
    pub page_clip: Option<Vec<u8>>,
    /// hộp thoại thao tác trang đang mở
    pub page_dlg: Option<pageops::PageDlg>,

    server: Option<instance::Server>,
    pub thumb_panel_rect: Option<Rect>,
    /// đang có file từ Explorer kéo ngang qua cửa sổ
    pub files_hovering: bool,
    pub os_pointer: Option<Pos2>,

    confirm_close_app: bool,
    allow_close: bool,
    /// (khung, tab) đang hỏi lưu trước khi đóng
    close_tab_req: Option<(usize, usize)>,
    /// đang hỏi cách lưu file gốc có chữ ký số
    signed_prompt: Option<SignedSavePrompt>,
    /// đang hỏi xác nhận áp dụng bôi đen
    redact_confirm: bool,
    /// tài liệu đã được đồng ý ghi đè (chữ ký đã mất hiệu lực) -> đường dẫn được phép ghi
    signed_overwrite_ok: HashMap<u64, PathBuf>,
    goto_open: bool,
    goto_page: usize,
    install_desktop: bool,
    seen_version: u64,
    session_sig: String,
    session_saved_at: Instant,
    /// tab đang được kéo để đổi chỗ
    tab_drag: Option<tabbar::TabDrag>,
    fullscreen: bool,
    /// trạng thái cửa sổ hiện tại (để lưu khi đóng)
    win_state: Option<settings::WinState>,
    last_drop: Option<(Instant, usize, u64)>,
    /// (trang, toạ độ hiển thị) nơi vừa bấm chuột phải
    pub ctx_point: Option<(usize, Pos2)>,
    props: Option<ctxmenu::PropsDialog>,
    link_dlg: Option<textsel::LinkDialog>,
    outline_ui: outlineui::OutlineUi,
    speech: Option<pdfedit::speech::Speech>,
    /// hướng chia gần nhất (cho "Toggle Split")
    last_split: SplitDir,
    /// trạng thái khung nguồn lần đồng bộ trước: (tab id, trang, zoom, cuộn)
    sync_last: Option<(u64, usize, f32, Vec2)>,
    /// tab đang làm việc ở khung hình trước (để huỷ tìm kiếm của tab cũ khi chuyển tab)
    find_last_tab: Option<u64>,
}

impl App {
    pub fn new(ctx: &egui::Context, files: Vec<PathBuf>) -> Self {
        let settings = Settings::load();
        let win0 = settings.window;
        i18n::set_english(settings.english);
        icons::install_symbol_fallback(ctx);
        let (pdfium, error) = match init_pdfium() {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let server = if settings.single_instance {
            instance::start(ctx.clone())
        } else {
            None
        };
        let mut app = App {
            pdfium,
            error,
            docs: vec![],
            pending: HashMap::new(),
            panes: vec![Pane::default()],
            focus: 0,
            next_id: 1,
            settings,
            status: tr(
                "Mở file PDF/ảnh (Ctrl+O) hoặc kéo thả file vào cửa sổ.",
                "Open a PDF / image (Ctrl+O) or drop files onto the window.",
            )
            .into(),
            tool: Tool::Select,
            lasso: false,
            fill_mode: FillMode::White,
            fill_custom: Color32::WHITE,
            clip: None,
            placing: None,
            sig: SigTool::default(),
            sign: Default::default(),
            protect: Default::default(),
            text_edit: None,
            text_fit: true,
            annot_edit: None,
            poly: None,
            pending_style: None,
            ocr: Default::default(),
            convert: Default::default(),
            print: Default::default(),
            ai: Default::default(),
            page_clip: None,
            page_dlg: None,
            server,
            thumb_panel_rect: None,
            files_hovering: false,
            os_pointer: None,
            confirm_close_app: false,
            allow_close: false,
            close_tab_req: None,
            signed_prompt: None,
            redact_confirm: false,
            signed_overwrite_ok: HashMap::new(),
            goto_open: false,
            goto_page: 1,
            install_desktop: true,
            seen_version: 0,
            session_sig: String::new(),
            session_saved_at: Instant::now(),
            tab_drag: None,
            fullscreen: win0.map(|w| w.fullscreen).unwrap_or(false),
            win_state: win0,
            last_drop: None,
            ctx_point: None,
            props: None,
            link_dlg: None,
            outline_ui: Default::default(),
            speech: None,
            last_split: SplitDir::Vertical,
            sync_last: None,
            find_last_tab: None,
        };
        if let Some(d) = app.settings.split {
            app.panes.push(Pane::default());
            app.last_split = d;
        }
        // dựng lại các tab của lần trước, đúng khung; tài liệu chỉ nạp khi tab được mở tới (load_pending)
        if app.settings.restore_session && app.pdfium.is_some() {
            app.restore_session();
        }
        for f in files {
            app.open_path_any(&f);
        }
        app
    }

    fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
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

    pub(super) fn has_doc(&self) -> bool {
        cur_ref!(self).is_some()
    }

    pub(super) fn doc(&self, id: u64) -> Option<&DocSlot> {
        self.docs.iter().find(|d| d.id == id)
    }

    /// Số tab (ở mọi khung) đang xem tài liệu `id`.
    fn doc_views(&self, id: u64) -> usize {
        self.panes
            .iter()
            .map(|p| p.tabs.iter().filter(|t| t.doc == id).count())
            .sum()
    }

    // ------------------------------------------------------------------ mở / đóng tài liệu

    /// Thêm một tab xem tài liệu `doc` vào khung `pane` và chuyển tới tab đó.
    pub(super) fn add_view(&mut self, pane: usize, doc: u64) {
        let id = self.new_id();
        let n = self.doc(doc).map(|d| d.ed.page_count()).unwrap_or(0);
        let mut t = Tab::new(id, doc);
        t.goto(0, n);
        let p = &mut self.panes[pane];
        p.tabs.push(t);
        p.active = p.tabs.len() - 1;
    }

    /// Thêm một bản sao khung xem của tab đang mở (cùng trang, zoom) vào khung `pane`.
    pub(super) fn clone_view_into(&mut self, pane: usize) {
        let Some((t, _)) = cur_ref!(self) else { return };
        let (doc, page, zoom, fit, rot) = (t.doc, t.page, t.zoom, t.fit, t.view_rot);
        self.add_view(pane, doc);
        let n = self.doc(doc).map(|d| d.ed.page_count()).unwrap_or(0);
        let p = &mut self.panes[pane];
        let t = &mut p.tabs[p.active];
        t.zoom = zoom;
        t.fit = fit;
        t.view_rot = rot;
        t.goto(page, n);
    }

    /// Mở file ở khung đang chọn: đã mở thì chuyển tới, chưa mở thì tạo tab mới.
    fn open_tab(&mut self, p: &Path, _activate: bool) -> bool {
        let Some(pdfium) = self.pdfium else {
            return false;
        };
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let same = |x: &PathBuf| std::fs::canonicalize(x).unwrap_or_else(|_| x.clone()) == canon;
        let existing = self
            .docs
            .iter()
            .find(|d| {
                d.ed.path.as_ref().map(same).unwrap_or(false)
                    || d.source_hint.as_ref().map(same).unwrap_or(false)
            })
            .map(|d| d.id)
            .or_else(|| {
                self.pending
                    .iter()
                    .find(|(_, x)| same(x))
                    .map(|(id, _)| *id)
            });
        if let Some(did) = existing {
            let pane = &mut self.panes[self.focus];
            if let Some(i) = pane.tabs.iter().position(|t| t.doc == did) {
                pane.active = i;
            } else {
                self.add_view(self.focus, did);
            }
            return true;
        }
        let r = if is_pdf(p) {
            Editor::open(pdfium, p)
        } else {
            Editor::open_image(pdfium, p)
        };
        // PDF có mật khẩu: hỏi mật khẩu (hộp thoại), mở tiếp sau khi nhập đúng
        if let Err(e) = &r
            && protect::password_required(e).is_some()
        {
            self.protect.ask_open(p.to_path_buf());
            self.status = format!(
                "{} {}",
                tr("PDF có mật khẩu:", "Password-protected PDF:"),
                p.display()
            );
            return false;
        }
        match self.report(r) {
            Some(ed) => self.attach_opened(p, canon, ed),
            None => false,
        }
    }

    /// Gắn tài liệu vừa mở được vào một tab mới ở khung đang chọn (dùng cả sau khi nhập mật khẩu).
    pub(super) fn attach_opened(&mut self, p: &Path, canon: PathBuf, ed: Editor) -> bool {
        let id = self.new_id();
        let mut d = DocSlot::new(id, ed);
        if !is_pdf(p) {
            d.source_hint = Some(canon.clone());
        }
        self.docs.push(d);
        self.add_view(self.focus, id);
        if is_pdf(p) {
            self.settings.add_recent(&canon);
            // mở lại đúng trang / zoom của lần đóng gần nhất
            if let Some(v) = settings::find_view(&self.settings.file_views, &canon).cloned()
                && let Some((t, doc)) = cur!(self)
            {
                t.fit = v.fit;
                if v.zoom > 0.0 {
                    t.zoom = v.zoom;
                }
                let n = doc.ed.page_count();
                t.goto(v.page, n);
            }
        }
        self.status = format!("{} {}", tr("Đã mở", "Opened"), p.display());
        true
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
            let id = self.new_id();
            self.docs.push(DocSlot::new(id, ed));
            self.add_view(self.focus, id);
        }
    }

    fn open_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter(tr("PDF / Ảnh", "PDF / Images"), &OPEN_EXT)
            .pick_files()
        {
            for f in files {
                self.open_path_any(&f);
            }
        }
    }

    /// Ghi ô sửa chữ / ô nhập chú thích đang mở của tab thoả `pred(tab_id)`. Dùng khi tab bị ẩn hoặc sắp đóng:
    /// ô chỉ vẽ ở tab đang mở nên nếu để nguyên thì chữ đang gõ bị mất hoặc bị ô mới ghi đè.
    fn flush_edits(&mut self, pred: impl Fn(u64) -> bool) {
        fn find<'a>(
            panes: &'a mut [Pane],
            docs: &'a mut [DocSlot],
            tid: u64,
        ) -> Option<(&'a mut Tab, &'a mut DocSlot)> {
            let t = panes
                .iter_mut()
                .flat_map(|p| p.tabs.iter_mut())
                .find(|t| t.id == tid)?;
            let id = t.doc;
            docs.iter_mut().find(|d| d.id == id).map(|d| (t, d))
        }
        if let Some(tid) = self
            .text_edit
            .as_ref()
            .map(|s| s.tab_id)
            .filter(|&i| pred(i))
            && let Some(st) = self.text_edit.take()
            && let Some((tab, doc)) = find(&mut self.panes, &mut self.docs, tid)
            && st.page < doc.ed.page_count()
            && let Some(m) = st.commit(&mut doc.ed, tab)
        {
            self.status = m;
        }
        if let Some(tid) = self
            .annot_edit
            .as_ref()
            .map(|e| e.tab_id)
            .filter(|&i| pred(i))
            && let Some(e) = self.annot_edit.take()
            && let Some((tab, doc)) = find(&mut self.panes, &mut self.docs, tid)
        {
            annotui::commit_edit(e, tab, &mut doc.ed, &mut self.status);
        }
    }

    /// Ghi các ô đang mở của những tab không còn là tab đang mở của khung nào.
    fn flush_hidden_edits(&mut self) {
        if self.text_edit.is_none() && self.annot_edit.is_none() {
            return;
        }
        let active: Vec<u64> = self
            .panes
            .iter()
            .filter_map(|p| p.tabs.get(p.active).map(|t| t.id))
            .collect();
        self.flush_edits(|id| !active.contains(&id));
    }

    pub(super) fn request_close_tab(&mut self, pane: usize, i: usize) {
        // ghi ô đang gõ trước để cờ "chưa lưu" của tài liệu đúng
        if let Some(tid) = self
            .panes
            .get(pane)
            .and_then(|p| p.tabs.get(i))
            .map(|t| t.id)
        {
            self.flush_edits(|id| id == tid);
        }
        let Some(t) = self.panes.get(pane).and_then(|p| p.tabs.get(i)) else {
            return;
        };
        let doc = t.doc;
        let dirty = self.doc(doc).map(|d| d.ed.dirty).unwrap_or(false);
        // chỉ hỏi lưu khi đây là tab cuối cùng của tài liệu
        if dirty && self.doc_views(doc) == 1 {
            self.close_tab_req = Some((pane, i));
        } else {
            self.close_tab(pane, i);
        }
    }

    fn close_tab(&mut self, pane: usize, i: usize) {
        let Some(p) = self.panes.get_mut(pane) else {
            return;
        };
        if i >= p.tabs.len() {
            return;
        }
        let tid = p.tabs[i].id;
        self.flush_edits(|id| id == tid);
        // nhớ trang / zoom để mở lại file này sau khi đã đóng tab
        let view = self
            .panes
            .get(pane)
            .and_then(|p| p.tabs.get(i))
            .and_then(|t| {
                let path = self.doc_path(t.doc).filter(|p| is_pdf(p))?.clone();
                Some(SessionDoc {
                    path,
                    page: t.page,
                    zoom: t.zoom,
                    fit: t.fit,
                    pane: 0,
                })
            });
        if let Some(v) = view {
            self.remember_view(v);
            self.settings.save();
        }
        let Some(p) = self.panes.get_mut(pane) else {
            return;
        };
        let t = p.tabs.remove(i);
        if p.active >= p.tabs.len() {
            p.active = p.tabs.len().saturating_sub(1);
        } else if i < p.active {
            p.active -= 1;
        }
        if self.doc_views(t.doc) == 0 {
            self.docs.retain(|d| d.id != t.doc);
            self.pending.remove(&t.doc);
        }
    }

    /// Lưu tài liệu `id`. `save_as`: hỏi đường dẫn mới. Trả về true nếu đã lưu.
    /// File gốc có chữ ký số: không lưu ngay mà mở hộp hỏi (`signed_prompt`), trả về false.
    pub(super) fn save_doc(&mut self, id: u64, save_as: bool) -> bool {
        let mode = if save_as {
            SaveMode::SaveAs
        } else {
            SaveMode::Normal
        };
        self.save_doc_ex(id, mode)
    }

    pub(super) fn save_doc_ex(&mut self, id: u64, mode: SaveMode) -> bool {
        let Some(d) = self.docs.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        let hint = d.source_hint.clone();
        let ed = &mut d.ed;
        // người dùng đã đồng ý ghi đè (làm hỏng chữ ký) lên đúng đường dẫn hiện tại
        let consented = mode == SaveMode::SignedOverwrite
            || (ed.path.is_some() && self.signed_overwrite_ok.get(&id) == ed.path.as_ref());
        if mode == SaveMode::Normal
            && !consented
            && let Some(p) = ed.path.as_deref()
            && signui::signed_file_block_msg(p).is_some()
        {
            if self.signed_prompt.is_none() {
                self.signed_prompt = Some(SignedSavePrompt {
                    doc: id,
                    after: AfterSave::Nothing,
                });
            }
            return false;
        }
        let signed_src = mode == SaveMode::SignedCopy;
        let path = if matches!(mode, SaveMode::SaveAs | SaveMode::SignedCopy) || ed.path.is_none() {
            let mut dlg = rfd::FileDialog::new().add_filter("PDF", &["pdf"]);
            if signed_src {
                dlg = dlg.set_title(tr(
                    "File gốc có chữ ký số — lưu thành bản sao",
                    "Original file is digitally signed — save as a copy",
                ));
            }
            if let Some(p) = ed.path.as_ref().or(hint.as_ref()) {
                if let Some(dir) = p.parent() {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(n) = p.file_stem() {
                    let n = n.to_string_lossy();
                    let name = if signed_src {
                        format!("{n} {}.pdf", tr("(bản sửa)", "(edited)"))
                    } else {
                        format!("{n}.pdf")
                    };
                    dlg = dlg.set_file_name(name);
                }
            }
            match dlg.save_file() {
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
        // không ghi đè lên file đã có chữ ký số (sẽ làm hỏng chữ ký)
        // (trừ khi người dùng đã đồng ý ghi đè đúng file đang mở)
        if let Some(target) = path.as_deref().or(ed.path.as_deref())
            && !(consented && Some(target) == ed.path.as_deref())
            && let Some(msg) = signui::signed_file_block_msg(target)
        {
            self.status = msg.into();
            return false;
        }
        let r = ed.save(path.as_deref());
        if let Some(outline_ok) = self.report(r) {
            // đã lưu xong; nếu thiếu tài liệu/đường dẫn (không xảy ra bình thường) thì coi như lưu được, bỏ qua phần ghi nhớ
            let Some(d) = self.docs.iter_mut().find(|d| d.id == id) else {
                return true;
            };
            d.source_hint = None;
            let marks = d.ed.redact_marks().len();
            let Some(p) = d.ed.path.clone() else {
                return true;
            };
            // file vừa lưu (bản sao hoặc file gốc đã ghi đè) vẫn còn vết chữ ký nhưng đã mất hiệu lực:
            // các lần lưu sau ghi thẳng, không hỏi lại
            if matches!(mode, SaveMode::SignedCopy | SaveMode::SignedOverwrite) {
                self.signed_overwrite_ok.insert(id, p.clone());
            }
            self.settings.add_recent(&p);
            self.status = format!("{} {}", tr("Đã lưu", "Saved"), p.display());
            if !outline_ok {
                self.status += tr(
                    ". Riêng mục lục không ghi lại được (file có mật khẩu hoặc cấu trúc hỏng).",
                    ". The bookmarks could not be updated (password protected or damaged file).",
                );
            }
            // đánh dấu mà chưa áp dụng: file vừa lưu vẫn còn nguyên nội dung
            if marks > 0 {
                self.status = format!(
                    "⚠ {} {marks} {}",
                    tr("Đã lưu, nhưng", "Saved, but"),
                    tr(
                        "vùng đánh dấu bôi đen CHƯA áp dụng: nội dung vẫn còn trong file.",
                        "redaction mark(s) are NOT applied: the content is still in the file.",
                    )
                );
            }
            true
        } else {
            false
        }
    }

    fn save_current(&mut self, save_as: bool) {
        if let Some((t, _)) = cur_ref!(self) {
            let id = t.doc;
            self.save_doc(id, save_as);
        }
    }

    fn save_all(&mut self) {
        let ids: Vec<u64> = self
            .docs
            .iter()
            .filter(|d| d.ed.dirty)
            .map(|d| d.id)
            .collect();
        for id in ids {
            self.save_doc(id, false);
        }
    }

    fn any_dirty(&self) -> bool {
        self.docs.iter().any(|d| d.ed.dirty)
    }

    // ------------------------------------------------------------------ phiên làm việc

    /// Đường dẫn PDF của tài liệu `id`, kể cả khi chưa nạp.
    pub(super) fn doc_path(&self, id: u64) -> Option<&PathBuf> {
        match self.doc(id) {
            Some(d) => d.ed.path.as_ref(),
            None => self.pending.get(&id),
        }
    }

    /// Tên hiện trên tab của tài liệu `id`, kể cả khi chưa nạp.
    pub(super) fn doc_title(&self, id: u64) -> String {
        match self.doc(id) {
            Some(d) => d.title(),
            None => self
                .pending
                .get(&id)
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
        }
    }

    /// Dựng các tab theo phiên đã lưu mà chưa nạp tài liệu nào.
    fn restore_session(&mut self) {
        let s = &self.settings;
        let (docs, actives) = settings::plan_restore(
            &s.session,
            [s.active, s.active_right],
            self.panes.len(),
            |p| p.is_file(),
        );
        for d in docs {
            // cùng file ở hai khung: dùng chung một tài liệu
            let known = self
                .pending
                .iter()
                .find(|(_, p)| **p == d.path)
                .map(|(id, _)| *id);
            let doc = known.unwrap_or_else(|| self.new_id());
            let mut t = Tab::new(self.new_id(), doc);
            t.page = d.page;
            t.fit = d.fit;
            if d.zoom > 0.0 {
                t.zoom = d.zoom;
            }
            self.pending.insert(doc, d.path);
            if let Some(p) = self.panes.get_mut(d.pane as usize) {
                p.tabs.push(t);
            }
        }
        for (p, a) in self.panes.iter_mut().zip(actives) {
            p.active = a;
        }
    }

    /// Nạp tài liệu của tab đang mở ở khung `pane` nếu còn chờ. Không mở được thì báo lỗi, đóng tab đó và
    /// ưu tiên về tab đã nạp gần nhất (để một ổ đĩa bị ngắt không kéo theo đóng hàng loạt tab).
    /// Trả về false nếu tab đang mở lúc gọi không nạp được.
    pub(super) fn load_pending(&mut self, pane: usize) -> bool {
        let mut ok = true;
        while let Some(id) = self
            .panes
            .get(pane)
            .and_then(|p| p.tabs.get(p.active))
            .map(|t| t.doc)
        {
            let Some(pdfium) = self.pdfium else {
                return false;
            };
            let Some(path) = self.pending.remove(&id) else {
                break;
            };
            match Editor::open(pdfium, &path) {
                Ok(ed) => {
                    let n = ed.page_count();
                    self.docs.push(DocSlot::new(id, ed));
                    for t in self
                        .panes
                        .iter_mut()
                        .flat_map(|p| p.tabs.iter_mut())
                        .filter(|t| t.doc == id)
                    {
                        t.goto(t.page, n);
                    }
                    break;
                }
                Err(e) => {
                    ok = false;
                    let name = path
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    if protect::password_required(&e).is_some() {
                        // khôi phục phiên gặp file có mật khẩu (không lưu mật khẩu): hỏi lại, mở sau như tab mới
                        self.protect.ask_open(path.clone());
                        self.status = format!(
                            "{} {name}",
                            tr("PDF có mật khẩu:", "Password-protected PDF:")
                        );
                    } else {
                        self.status =
                            format!("{} {name}: {e:#}", tr("Không mở được", "Could not open"));
                    }
                    self.drop_failed_doc(id);
                }
            }
        }
        ok
    }

    /// Bỏ mọi tab của tài liệu không nạp được.
    fn drop_failed_doc(&mut self, id: u64) {
        for p in &mut self.panes {
            let was_active = p.tabs.get(p.active).is_some_and(|t| t.doc == id);
            let before = p.tabs.iter().take(p.active).filter(|t| t.doc == id).count();
            p.tabs.retain(|t| t.doc != id);
            p.active = (p.active - before).min(p.tabs.len().saturating_sub(1));
            if was_active {
                let loaded = |t: &Tab| self.docs.iter().any(|d| d.id == t.doc);
                let a = p.active;
                if let Some(i) = (0..p.tabs.len())
                    .filter(|&i| loaded(&p.tabs[i]))
                    .min_by_key(|&i| i.abs_diff(a))
                {
                    p.active = i;
                }
            }
        }
    }

    /// Các tab cần nhớ và chỉ số tab đang mở của từng khung trong danh sách đã lọc (chỉ PDF có đường dẫn).
    fn session_docs(&self) -> (Vec<SessionDoc>, [usize; 2]) {
        let mut out = vec![];
        let mut actives = [0; 2];
        for (pi, p) in self.panes.iter().enumerate() {
            let start = out.len();
            for (ti, t) in p.tabs.iter().enumerate() {
                if ti == p.active
                    && let Some(a) = actives.get_mut(pi)
                {
                    *a = out.len() - start;
                }
                let Some(path) = self.doc_path(t.doc).filter(|p| is_pdf(p)).cloned() else {
                    continue;
                };
                out.push(SessionDoc {
                    path,
                    page: t.page,
                    zoom: t.zoom,
                    fit: t.fit,
                    pane: pi as u8,
                });
            }
        }
        (out, actives)
    }

    /// Ghi nhớ trang / zoom của một file theo đường dẫn chuẩn hoá.
    fn remember_view(&mut self, mut v: SessionDoc) {
        v.path = std::fs::canonicalize(&v.path).unwrap_or(v.path);
        settings::remember_view(&mut self.settings.file_views, v, settings::MAX_FILE_VIEWS);
    }

    fn save_session(&mut self, force: bool) {
        let (docs, actives) = self.session_docs();
        let s = &self.settings;
        let sig = format!(
            "{:?}|{:?}|{:?}",
            docs,
            actives,
            (
                s.english,
                s.layout,
                s.night,
                s.show_thumbs,
                s.sharp_text,
                s.split,
                (s.split_ratio * 100.0) as i32,
                s.sync,
                s.cover_page,
                s.rulers,
                s.grid,
                s.crosshair
            )
        );
        if !force && (sig == self.session_sig || self.session_saved_at.elapsed().as_secs() < 3) {
            return;
        }
        if force {
            // thoát app: các tab còn mở cũng được nhớ, để mở lại file lúc tắt "Mở lại các file khi khởi động"
            for d in &docs {
                self.remember_view(d.clone());
            }
        }
        [self.settings.active, self.settings.active_right] = actives;
        self.settings.session = docs;
        self.settings.save();
        self.session_sig = sig;
        self.session_saved_at = Instant::now();
    }

    // ------------------------------------------------------------------ thao tác nội dung

    fn fill_color(&self, page: usize, region: &Region) -> [u8; 3] {
        match self.fill_mode {
            FillMode::White => [255, 255, 255],
            FillMode::Custom => [
                self.fill_custom.r(),
                self.fill_custom.g(),
                self.fill_custom.b(),
            ],
            FillMode::Paper => self.sample_paper(page, region).unwrap_or([255, 255, 255]),
        }
    }

    /// Màu giấy quanh vùng chọn (trung vị viền ngoài) lấy từ ảnh trang đang hiển thị.
    fn sample_paper(&self, page: usize, region: &Region) -> Option<[u8; 3]> {
        let (tab, doc) = cur_ref!(self)?;
        let pt = tab.tex.get(&page)?;
        let g = view_geom(&doc.ed, page, tab.view_rot).ok()?;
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
        if self.print.picking {
            self.picked_print_region(page, &region);
            return;
        }
        if self.tool == Tool::Redact {
            self.add_redact_marks(vec![pdfedit::engine::RedactMark { page, region }]);
            return;
        }
        let fill = self.fill_color(page, &region);
        let tool = self.tool;
        let Some((tab, doc)) = cur!(self) else { return };
        let r = match tool {
            Tool::Snapshot => doc.ed.snapshot(page, &region).map(Some),
            Tool::Cut => doc.ed.cut(page, &region, fill).map(Some),
            Tool::Erase => doc.ed.erase(page, &region, fill).map(|_| None),
            _ => Ok(None),
        };
        tab.sel = None;
        match self.report(r) {
            Some(Some(c)) => {
                set_system_clipboard(&c.image);
                self.status = if tool == Tool::Cut {
                    tr(
                        "Đã cắt vùng. Ctrl+V để dán.",
                        "Region cut. Press Ctrl+V to paste.",
                    )
                    .into()
                } else {
                    format!(
                        "{} {}×{} px. {}",
                        tr("Đã chụp vùng", "Captured"),
                        c.image.width(),
                        c.image.height(),
                        tr(
                            "Ctrl+V để dán, Ctrl+Shift+V dán đúng chỗ.",
                            "Ctrl+V to paste, Ctrl+Shift+V to paste in place."
                        )
                    )
                };
                self.clip = Some(c);
            }
            Some(None) => {
                self.status = tr("Đã xoá nội dung vùng chọn.", "Region content erased.").into()
            }
            None => {}
        }
    }

    pub(super) fn copy_selected(&mut self) -> bool {
        let Some((tab, doc)) = cur_ref!(self) else {
            return false;
        };
        let Some(s) = &tab.sel else { return false };
        let r = doc
            .ed
            .render_cluster(s.page, s.index, s.part, None)
            .map(|(image, rect)| ClipItem {
                image,
                rect,
                page: s.page,
            });
        if let Some(c) = self.report(r) {
            set_system_clipboard(&c.image);
            self.clip = Some(c);
            self.status = tr("Đã copy đối tượng.", "Object copied.").into();
            return true;
        }
        false
    }

    pub(super) fn delete_selected(&mut self) {
        if self.delete_selected_annot() {
            return;
        }
        let Some((tab, doc)) = cur!(self) else { return };
        let Some(s) = tab.sel.take() else { return };
        let r = doc
            .ed
            .edit_cluster(s.page, s.index, s.part, |ed, i| ed.delete_object(s.page, i));
        self.report(r);
    }

    /// Dán. `in_place`: đúng vị trí gốc. Nếu không: đặt tâm tại con trỏ (nếu trên trang).
    pub(super) fn paste(&mut self, ctx: &egui::Context, in_place: bool) {
        let Some((tab, doc)) = cur_ref!(self) else {
            return;
        };
        let (page, at) = match (in_place, tab.hover) {
            (false, Some((pg, d))) => (pg, Some(d)),
            _ => (tab.page, None),
        };
        let Ok(g) = view_geom(&doc.ed, page, tab.view_rot) else {
            return;
        };
        let sys = get_system_clipboard();
        let clip = match (&self.clip, sys) {
            (Some(c), Some(img)) if img.dimensions() == c.image.dimensions() => ClipItem {
                image: c.image.clone(),
                rect: c.rect,
                page: c.page,
            },
            (_, Some(img)) => {
                // ảnh ngoài (ví dụ Snipping Tool): coi là 150 DPI, không quá 60% trang
                let mut w = img.width() as f32 * 72.0 / 150.0;
                let mut h = img.height() as f32 * 72.0 / 150.0;
                let k = (g.disp_w * 0.6 / w).min(g.disp_h * 0.6 / h).min(1.0);
                w *= k;
                h *= k;
                ClipItem {
                    image: img,
                    rect: R {
                        x0: 0.0,
                        y0: 0.0,
                        x1: w,
                        y1: h,
                    },
                    page: usize::MAX,
                }
            }
            (Some(c), None) => ClipItem {
                image: c.image.clone(),
                rect: c.rect,
                page: c.page,
            },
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
            R {
                x0: r.min.x,
                y0: r.min.y,
                x1: r.max.x,
                y1: r.max.y,
            }
            .transform(&g.to_page)
        };
        let Some((tab, doc)) = cur!(self) else { return };
        match doc.ed.paste(page, &clip, target) {
            Ok(idx) => {
                self.tool = Tool::Select;
                view::select_index(ctx, tab, &doc.ed, page, idx);
                self.status = tr(
                    "Đã dán. Kéo để di chuyển, kéo điểm vuông để đổi kích thước, kéo chấm tròn xanh để xoay (Shift: bước 15°).",
                    "Pasted. Drag to move, drag the square handles to resize, drag the green dot to rotate (Shift: 15° steps).",
                )
                .into();
            }
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    fn place_image_at(
        &mut self,
        ctx: &egui::Context,
        img: RgbaImage,
        page: usize,
        center_disp: Pos2,
    ) {
        let Some((tab, doc)) = cur!(self) else { return };
        let Ok(g) = view_geom(&doc.ed, page, tab.view_rot) else {
            return;
        };
        let (w, h) = placing_size(&img, &g);
        let r = Rect::from_center_size(center_disp, Vec2::new(w, h));
        let target = R {
            x0: r.min.x,
            y0: r.min.y,
            x1: r.max.x,
            y1: r.max.y,
        }
        .transform(&g.to_page);
        match doc.ed.add_image(page, &img, target) {
            Ok(idx) => {
                self.tool = Tool::Select;
                view::select_index(ctx, tab, &doc.ed, page, idx);
                self.status = tr(
                    "Đã đặt ảnh. Kéo để chỉnh vị trí, kích thước, góc xoay.",
                    "Image placed. Drag to adjust position, size and rotation.",
                )
                .into();
            }
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    pub(super) fn rotate_selected(&mut self, ctx: &egui::Context, deg: f32) {
        let Some((tab, doc)) = cur!(self) else { return };
        let Some(s) = &tab.sel else { return };
        let (page, index, part) = (s.page, s.index, s.part);
        let (cx, cy) = s.frame.apply(0.5, 0.5);
        let r = doc.ed.edit_cluster(page, index, part, |ed, i| {
            ed.transform_object(page, i, Affine::rotate_about(deg, cx, cy))
        });
        match r {
            Ok((index, ())) => view::select_index(ctx, tab, &doc.ed, page, index),
            Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
        }
    }

    // ------------------------------------------------------------------ thao tác trang

    fn insert_files(&mut self, files: &[PathBuf], at: usize) {
        let Some((tab, doc)) = cur!(self) else { return };
        let mut pos = at;
        let mut total = 0;
        let mut errs = vec![];
        for f in files {
            match doc.ed.insert_file(f, pos) {
                Ok(n) => {
                    pos += n;
                    total += n;
                }
                Err(e) => errs.push(format!("{}: {e}", f.display())),
            }
        }
        tab.after_doc_change(&doc.ed);
        tab.thumb_sel = (at..at + total).collect();
        if total > 0 {
            tab.page = at;
            tab.pending_scroll_to = Some(at);
        }
        self.status = if errs.is_empty() {
            format!(
                "{} {} {}.",
                tr("Đã chèn", "Inserted"),
                total,
                tr("trang", "page(s)")
            )
        } else {
            format!(
                "{} {} {}. {}: {}",
                tr("Đã chèn", "Inserted"),
                total,
                tr("trang", "page(s)"),
                tr("Lỗi", "Errors"),
                errs.join("; ")
            )
        };
    }

    pub(super) fn delete_pages(&mut self) {
        let Some((tab, doc)) = cur!(self) else { return };
        let pages = tab.selected_pages();
        if pages.len() >= doc.ed.page_count() {
            self.status = tr(
                "Không thể xoá tất cả các trang.",
                "Cannot delete all pages.",
            )
            .into();
            return;
        }
        let r = doc.ed.delete_pages(&pages);
        let first = pages.first().copied().unwrap_or(0);
        tab.page = first;
        tab.after_doc_change(&doc.ed);
        tab.thumb_sel = [tab.page].into();
        self.report(r);
    }

    fn page_ops_buttons(&mut self, ui: &mut egui::Ui) {
        if let Some(a) = self.page_menu_items(ui) {
            self.page_action(a);
        }
    }

    // ------------------------------------------------------------------ xem

    fn set_zoom(&mut self, z: f32) {
        if let Some((t, _)) = cur!(self) {
            t.zoom = z.clamp(0.05, 16.0);
            t.fit = Fit::None;
            t.last_zoom_change = Instant::now();
        }
    }

    fn zoom_step(&mut self, up: bool) {
        if let Some((t, _)) = cur_ref!(self) {
            let pct = t.zoom / Z100 * 100.0;
            let next = if up {
                ZOOM_PRESETS
                    .iter()
                    .copied()
                    .find(|&p| p > pct + 0.5)
                    .unwrap_or(pct * 1.25)
            } else {
                ZOOM_PRESETS
                    .iter()
                    .rev()
                    .copied()
                    .find(|&p| p < pct - 0.5)
                    .unwrap_or(pct / 1.25)
            };
            self.set_zoom(next / 100.0 * Z100);
        }
    }

    fn set_fit(&mut self, f: Fit) {
        if let Some((t, _)) = cur!(self) {
            t.fit = f;
            t.pending_scroll_to = Some(t.page);
        }
    }

    fn set_layout(&mut self, l: Layout) {
        self.settings.layout = l;
        for p in &mut self.panes {
            if let Some(t) = p.tabs.get_mut(p.active) {
                t.pending_scroll_to = Some(t.page);
            }
        }
    }

    /// Xoay khi xem (không ghi vào file). `cw`: theo chiều kim đồng hồ.
    fn rotate_view(&mut self, cw: bool) {
        if let Some((t, _)) = cur!(self) {
            t.view_rot = (t.view_rot + if cw { 1 } else { 3 }) % 4;
            t.tex.clear();
            t.sel = None;
            t.pending_scroll_to = Some(t.page);
        }
    }

    fn goto_rel(&mut self, delta: i64) {
        let layout = self.settings.layout;
        if let Some((t, doc)) = cur!(self) {
            let step = if layout.is_facing() { 2 } else { 1 } * delta;
            let n = doc.ed.page_count();
            let p = (t.page as i64 + step).clamp(0, n as i64 - 1) as usize;
            t.goto(p, n);
        }
    }

    fn goto_abs(&mut self, p: usize) {
        if let Some((t, doc)) = cur!(self) {
            t.goto(p, doc.ed.page_count());
        }
    }

    pub(super) fn set_tool(&mut self, t: Tool) {
        self.tool = t;
        self.poly = None;
        if t != Tool::SelectText
            && let Some((tab, _)) = cur!(self)
        {
            tab.tsel = None;
        }
        let text = matches!(t, Tool::EditText | Tool::SelectText);
        if (t.is_region() || text || matches!(t, Tool::Annot(_)))
            && let Some((tab, _)) = cur!(self)
        {
            tab.sel = None;
            if t.is_region() || text {
                tab.asel = None;
            }
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    pub(super) fn undo(&mut self) {
        if let Some((t, doc)) = cur!(self) {
            let r = doc.ed.undo();
            t.after_doc_change(&doc.ed);
            self.report(r);
        }
    }

    pub(super) fn redo(&mut self) {
        if let Some((t, doc)) = cur!(self) {
            let r = doc.ed.redo();
            t.after_doc_change(&doc.ed);
            self.report(r);
        }
    }

    fn set_language(&mut self, en: bool) {
        self.settings.english = en;
        i18n::set_english(en);
        self.settings.save();
    }
}

// ============================================================================ khung chính

/// true khi đang vẽ một khung hình trong `catch_unwind`: panic hook ghi crash.log nhưng KHÔNG đóng app.
pub static IN_FRAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// số khung hình lỗi liên tiếp (về 0 khi một khung chạy trọn vẹn).
static FRAME_ERRORS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// quá số khung lỗi liên tiếp này thì hiện hộp thoại và thoát (tránh lặp lỗi vô hạn).
const MAX_FRAME_ERRORS: u32 = 3;

impl eframe::App for App {
    /// Mỗi khung hình chạy trong `catch_unwind`: panic ở khung này không làm sập app. Panic hook đã ghi
    /// crash.log; ở đây chỉ báo ngắn gọn trên thanh trạng thái. Rủi ro: trạng thái dở dang của khung
    /// lỗi (ví dụ ô sửa chữ đang mở) có thể còn lại; lỗi lặp lại 3 lần liên tiếp thì hiện hộp thoại và thoát.
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        use std::sync::atomic::Ordering;
        IN_FRAME.store(true, Ordering::SeqCst);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.ui_frame(ui, frame)));
        IN_FRAME.store(false, Ordering::SeqCst);
        match r {
            Ok(()) => FRAME_ERRORS.store(0, Ordering::Relaxed),
            Err(_) => {
                let n = FRAME_ERRORS.fetch_add(1, Ordering::Relaxed) + 1;
                if n >= MAX_FRAME_ERRORS {
                    let path = pdfedit::paths::crash_log_path();
                    let text = format!(
                        "{}\n{}",
                        tr(
                            "PdfEdit gặp lỗi lặp lại và phải đóng.\nChi tiết đã được ghi vào:",
                            "PdfEdit hit a repeating error and must close.\nDetails were saved to:"
                        ),
                        path.display()
                    );
                    rfd::MessageDialog::new()
                        .set_title("PdfEdit")
                        .set_level(rfd::MessageLevel::Error)
                        .set_description(text)
                        .show();
                    std::process::exit(1);
                }
                self.status = tr(
                    "Có lỗi khi vẽ giao diện (đã ghi vào crash.log). Hãy thử lại thao tác.",
                    "A UI error occurred (saved to crash.log). Please try again.",
                )
                .into();
                ui.ctx().request_repaint();
            }
        }
    }
}

impl App {
    fn ui_frame(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        util::text_clipboard(&ctx);

        // file gửi từ tiến trình khác (mở file khi PdfEdit đang chạy)
        let mut incoming: Vec<PathBuf> = vec![];
        let mut wake = false;
        if let Some(s) = &self.server {
            incoming = std::mem::take(&mut *s.inbox.lock().unwrap_or_else(|e| e.into_inner()));
            wake = std::mem::take(&mut *s.wake.lock().unwrap_or_else(|e| e.into_inner()));
        }
        for f in incoming {
            self.open_path_any(&f);
        }
        if wake {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        // tab đang mở của phiên trước có thể chưa nạp tài liệu
        for i in 0..self.panes.len() {
            self.load_pending(i);
        }

        let title = match cur_ref!(self) {
            Some((_, d)) => format!("{} – PdfEdit", d.title()),
            None => "PdfEdit".into(),
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));

        // theo dõi vị trí / cỡ cửa sổ (chỉ ghi khi ở trạng thái thường, để khi bỏ phóng to còn cỡ cũ)
        {
            let (outer, inner, maxed, fs, minz) = ctx.input(|i| {
                let v = i.viewport();
                (
                    v.outer_rect,
                    v.inner_rect,
                    v.maximized.unwrap_or(false),
                    v.fullscreen.unwrap_or(false),
                    v.minimized.unwrap_or(false),
                )
            });
            if !minz {
                let mut w = self.win_state.unwrap_or(settings::WinState {
                    x: 0.0,
                    y: 0.0,
                    w: 1400.0,
                    h: 900.0,
                    maximized: false,
                    fullscreen: false,
                });
                if !maxed && !fs {
                    if let (Some(o), Some(i)) = (outer, inner) {
                        w.x = o.min.x;
                        w.y = o.min.y;
                        w.w = i.width();
                        w.h = i.height();
                    }
                } else if let Some(o) = outer {
                    // phóng to / toàn màn hình ở màn hình khác: nhớ màn hình đó (góc trên-trái)
                    let on_same =
                        (o.min.x - w.x).abs() < o.width() && (o.min.y - w.y).abs() < o.height();
                    if !on_same {
                        w.x = o.min.x + 40.0;
                        w.y = o.min.y + 40.0;
                    }
                }
                w.maximized = maxed;
                w.fullscreen = fs;
                self.win_state = Some(w);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.any_dirty() && !self.allow_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm_close_app = true;
            } else {
                self.settings.window = self.win_state;
                self.save_session(true);
                pdfedit::ai::local::shutdown();
                instance::mark_closing();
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
        self.os_pointer = if self.files_hovering {
            os_pointer_pos(&ctx)
        } else {
            None
        };
        if self.files_hovering {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);
        self.find_tick(&ctx);

        egui::Panel::top("menu").show(ui, |ui| {
            if self.settings.ribbon {
                self.ribbon_ui(ui, &ctx);
            } else {
                egui::MenuBar::new().ui(ui, |ui| self.menu_bar(ui, &ctx));
            }
        });
        if self.settings.show_toolbar && !self.settings.ribbon && !self.fullscreen {
            egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui, &ctx));
        }
        if self.settings.show_annot_bar && !self.fullscreen {
            if self.settings.ribbon {
                // chế độ Ribbon: thanh chú thích dọc bên phải, gọn 1 cột icon (26 px + lề)
                egui::Panel::right("annotside")
                    .resizable(false)
                    .exact_size(42.0)
                    .show(ui, |ui| self.annot_side(ui, &ctx));
            } else {
                egui::Panel::top("annotbar").show(ui, |ui| self.annot_bar(ui, &ctx));
            }
        }
        self.apply_pending_style(&ctx);
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.settings.show_thumbs && !self.fullscreen {
            egui::Panel::left("thumbs")
                .resizable(true)
                .default_size(self.settings.thumbs_width)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (side, vi, en) in [
                            (Side::Pages, "▦ Trang", "▦ Pages"),
                            (Side::Outline, "☰ Mục lục", "☰ Bookmarks"),
                            (Side::Comments, "🗨 Ghi chú", "🗨 Comments"),
                        ] {
                            let on = self.settings.side() == side;
                            if ui.selectable_label(on, tr(vi, en)).clicked() {
                                self.settings.show_side(side);
                            }
                        }
                    });
                    let side = self.settings.side();
                    if side != Side::Pages {
                        self.thumb_panel_rect = None;
                    }
                    match side {
                        Side::Pages => self.thumbnails(ui, &ctx),
                        Side::Comments => self.comments_panel(ui),
                        Side::Outline => self.outline_panel(ui, &ctx),
                    }
                });
        } else {
            self.thumb_panel_rect = None;
        }
        self.find_results_panel(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(if self.settings.night {
                Color32::from_gray(20)
            } else {
                Color32::from_gray(90)
            }))
            .show(ui, |ui| {
                self.flush_hidden_edits();
                self.panes_ui(ui, &ctx);
            });
        self.flush_hidden_edits();
        self.apply_sync();
        self.find_bar(&ctx);
        self.redact_bar(&ctx);

        // vùng thả file trên trang: mở thành tab mới
        if self.files_hovering
            && let Some(p) = self.os_pointer
        {
            for pane in &self.panes {
                if let Some(v) = pane.view_rect.filter(|v| v.contains(p)) {
                    let pa = ctx.layer_painter(egui::LayerId::debug());
                    pa.rect_filled(v, 0.0, Color32::from_rgba_unmultiplied(40, 120, 230, 50));
                    pa.text(
                        v.center(),
                        egui::Align2::CENTER_CENTER,
                        tr("Thả để mở trong tab mới", "Drop to open in a new tab"),
                        egui::FontId::proportional(26.0),
                        Color32::WHITE,
                    );
                }
            }
        }

        self.signature_window(&ctx);
        self.sign_window(&ctx);
        self.protect_window(&ctx);
        self.goto_dialog(&ctx);
        self.props_dialog(&ctx);
        self.link_dialog(&ctx);
        self.ocr_window(&ctx);
        self.convert_window(&ctx);
        self.print_window(&ctx);
        self.ai_windows(&ctx);
        self.page_dialog(&ctx);
        self.close_tab_dialog(&ctx);
        self.close_app_dialog(&ctx);
        self.signed_save_dialog(&ctx);
        self.redact_dialog(&ctx);

        let v: u64 = self.docs.iter().map(|d| d.ed.version()).sum::<u64>()
            + self.panes.iter().map(|p| p.tabs.len() as u64).sum::<u64>();
        if v != self.seen_version {
            self.seen_version = v;
            ctx.request_repaint();
        }
        self.save_session(false);
    }
}

impl App {
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| is_supported_file(p))
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        // vị trí con trỏ lúc thả (lấy trực tiếp từ hệ điều hành)
        let p = os_pointer_pos(ctx);
        let over_thumbs = match (p, self.thumb_panel_rect) {
            (Some(p), Some(r)) => r.contains(p) && self.has_doc(),
            _ => false,
        };
        let cur_tab = cur_ref!(self).map(|(t, _)| t.id);
        // Windows có thể gửi nhiều file thả cùng lúc rải qua vài khung hình: chèn nối tiếp nhau
        let cont = self
            .last_drop
            .filter(|(t, _, tab)| t.elapsed().as_millis() < 400 && Some(*tab) == cur_tab);
        if over_thumbs || cont.is_some() {
            let at = match cont {
                Some((_, next, _)) => next,
                None => match (cur_ref!(self), p) {
                    (Some((t, _)), Some(p)) => thumbs::insert_index(&t.thumb_rects, p),
                    _ => return,
                },
            };
            let before = cur_ref!(self).map(|(_, d)| d.ed.page_count()).unwrap_or(0);
            self.insert_files(&dropped, at);
            let added = cur_ref!(self)
                .map(|(_, d)| d.ed.page_count())
                .unwrap_or(0)
                .saturating_sub(before);
            self.last_drop = cur_tab.map(|id| (Instant::now(), at + added, id));
        } else {
            // thả vào khung nào thì mở ở khung đó
            if let Some(p) = p
                && let Some(i) = self
                    .panes
                    .iter()
                    .position(|pane| pane.view_rect.map(|v| v.contains(p)).unwrap_or(false))
            {
                self.focus = i;
            }
            for f in dropped {
                self.open_path_any(&f);
            }
        }
    }
}
