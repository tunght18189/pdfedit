//! Lớp làm việc trực tiếp với PDF qua PDFium: render, xoá vùng, chụp vùng, dán ảnh,
//! di chuyển/đổi kích thước đối tượng, thao tác trang, undo/redo, lưu file.
//!
//! Mọi thao tác đều ghi THẲNG vào nội dung trang PDF (page objects), giống "PDF Content"
//! của Bluebeam. Undo được làm bằng cách sao lưu trang (hoặc cả tài liệu) trước khi sửa.

use crate::geom::{Affine, R, Region};
use anyhow::{Context, Result, anyhow};
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use pdfium_render::prelude::*;
use std::path::{Path, PathBuf};

mod annot;
pub mod link;
pub(crate) mod nested;
mod ocr;
pub mod outline;
mod redact;
mod search;
mod textedit;
pub use annot::{AnnotInfo, AnnotKind, AnnotSpec, AnnotStyle, NOTE_SIZE, pretty_date};
pub use ocr::OCR_FONT;
pub use redact::{RedactMark, RedactReport};
pub use search::{
    PageText, SearchHit, SearchJob, SearchOpts, find_matches, normalize, normalize_query,
    rects_for_range, search_text,
};
pub use textedit::{TextAlign, TextEditInfo, TextGroup, TextOptions, TextPara, TextRun};

pub type Doc = PdfDocument<'static>;

const MAX_UNDO: usize = 40;

/// pdfium.dll được nhúng sẵn trong file exe (bản Windows x64), giải nén khi chạy lần đầu.
#[cfg(windows)]
static EMBEDDED_PDFIUM: &[u8] = include_bytes!("../vendor/pdfium-win-x64/pdfium.dll");
#[cfg(not(windows))]
static EMBEDDED_PDFIUM: &[u8] = &[];

/// Giải nén thư viện nhúng vào `dir`, bỏ qua nếu đã có đúng bản. Trả về đường dẫn file.
fn extract_embedded(dir: &Path) -> Option<PathBuf> {
    if EMBEDDED_PDFIUM.is_empty() {
        return None;
    }
    let dir = dir.join(format!("pdfium-{}", EMBEDDED_PDFIUM.len()));
    let file = Pdfium::pdfium_platform_library_name_at_path(&dir);
    if std::fs::metadata(&file)
        .map(|m| m.len() as usize == EMBEDDED_PDFIUM.len())
        .unwrap_or(false)
    {
        return Some(file);
    }
    std::fs::create_dir_all(&dir).ok()?;
    let tmp = dir.join(format!("pdfium.{}.tmp", std::process::id()));
    std::fs::write(&tmp, EMBEDDED_PDFIUM).ok()?;
    if std::fs::rename(&tmp, &file).is_err() {
        let _ = std::fs::remove_file(&tmp);
        // có thể một tiến trình khác vừa giải nén xong
        if !file.is_file() {
            return None;
        }
    }
    Some(file)
}

/// PDFium chỉ gắn được **một lần mỗi tiến trình**: các lần gọi sau trả lại đúng bản đã tải
/// (nếu không, mọi test PDFium trừ test chạy đầu tiên sẽ lặng lẽ bị bỏ qua).
pub fn init_pdfium() -> Result<&'static Pdfium> {
    static LOADED: std::sync::Mutex<Option<&'static Pdfium>> = std::sync::Mutex::new(None);
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = *loaded {
        return Ok(p);
    }
    let p = load_pdfium()?;
    *loaded = Some(p);
    Ok(p)
}

/// Tải PDFium, theo thứ tự:
/// 1. thư mục trong biến môi trường PDFIUM_DIR
/// 2. pdfium.dll đặt cạnh file exe (để thay bản khác nếu muốn)
/// 3. bản nhúng sẵn trong exe (giải nén vào thư mục dữ liệu / PdfEdit-data khi portable)
/// 4. thư viện hệ thống
fn load_pdfium() -> Result<&'static Pdfium> {
    let mut libs: Vec<PathBuf> = vec![];
    if let Some(p) = std::env::var_os("PDFIUM_DIR") {
        libs.push(Pdfium::pdfium_platform_library_name_at_path(
            &PathBuf::from(p),
        ));
    }
    let ap = crate::paths::paths();
    libs.push(Pdfium::pdfium_platform_library_name_at_path(&ap.exe_dir));
    let mut errors = vec![];
    for lib in &libs {
        if lib.exists() {
            match Pdfium::bind_to_library(lib) {
                Ok(b) => return Ok(Box::leak(Box::new(Pdfium::new(b)))),
                Err(e) => errors.push(format!("{}: {e}", lib.display())),
            }
        }
    }
    let extracted = extract_embedded(&ap.runtime_dir)
        .or_else(|| extract_embedded(&std::env::temp_dir().join("PdfEdit-runtime")));
    if let Some(lib) = extracted {
        match Pdfium::bind_to_library(&lib) {
            Ok(b) => return Ok(Box::leak(Box::new(Pdfium::new(b)))),
            Err(e) => errors.push(format!("{}: {e}", lib.display())),
        }
    }
    match Pdfium::bind_to_system_library() {
        Ok(b) => Ok(Box::leak(Box::new(Pdfium::new(b)))),
        Err(e) => {
            errors.push(format!("thư viện hệ thống: {e}"));
            Err(anyhow!("Không tải được PDFium.\n{}", errors.join("\n")))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjKind {
    Image,
    Text,
    Path,
    Other,
}

#[derive(Clone, Debug)]
pub struct ObjInfo {
    pub index: usize,
    pub kind: ObjKind,
    /// khung bao, toạ độ trang
    pub bounds: R,
    /// Some(k): cụm chữ thứ k trong một text object nhiều cụm (xem `TextRun::part`)
    pub part: Option<usize>,
}

/// Ánh xạ toạ độ trang (point PDF) <-> toạ độ hiển thị (point, gốc trên-trái, đã xoay).
#[derive(Clone, Copy, Debug)]
pub struct PageGeom {
    pub to_disp: Affine,
    pub to_page: Affine,
    /// kích thước hiển thị (point) sau khi xoay
    pub disp_w: f32,
    pub disp_h: f32,
}

enum Undo {
    /// bản sao một trang (trong tài liệu tạm, trang 0)
    Page { index: i32, backup: Doc },
    /// bản sao cả tài liệu
    Whole {
        backup: Doc,
        outline: Vec<outline::Bookmark>,
        marks: Vec<RedactMark>,
    },
    /// chỉ mục lục
    Outline(Vec<outline::Bookmark>),
    /// chỉ các vùng chờ bôi đen
    Marks(Vec<RedactMark>),
}

pub struct ClipItem {
    pub image: RgbaImage,
    /// vị trí gốc trên trang (để "Paste in Place")
    pub rect: R,
    pub page: usize,
}

pub struct Editor {
    pub pdfium: &'static Pdfium,
    pub doc: Doc,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    /// file gốc có mã hoá (mở bằng mật khẩu hoặc chỉ bị hạn chế quyền); PDFium giữ mã hoá khi lưu
    pub encrypted: bool,
    /// vùng đã đánh dấu để bôi đen nhưng chưa áp dụng (chỉ nằm trong bộ nhớ, không ghi vào file)
    redact_marks: Vec<RedactMark>,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    /// số bước hoàn tác đã ghi từ khi mở (để gộp nhiều bước thành một)
    pushes: u64,
    /// tăng mỗi khi trang thay đổi -> giao diện biết để render lại
    pub page_versions: Vec<u64>,
    version_counter: u64,
    geom_cache: std::cell::RefCell<std::collections::HashMap<usize, (u64, PageGeom)>>,
    /// font hệ thống đã nhúng vào tài liệu (để không nhúng lại nhiều lần)
    /// font máy đã nhúng (bản rút gọn): mỗi file font -> các bộ ký tự đã nhúng
    font_cache:
        std::collections::HashMap<PathBuf, Vec<(std::collections::BTreeSet<char>, PdfFontToken)>>,
    /// bản font rút gọn không hiển thị được trên máy này: nhúng nguyên font
    no_subset: bool,
    /// các đoạn chữ của trang, nhớ đệm theo phiên bản trang
    runs_cache: std::cell::RefCell<std::collections::HashMap<usize, (u64, Vec<TextRun>)>>,
    /// chú thích của trang, nhớ đệm theo phiên bản trang
    annots_cache: std::cell::RefCell<std::collections::HashMap<usize, (u64, Vec<AnnotInfo>)>>,
    /// đoạn văn của trang, nhớ đệm theo phiên bản trang
    paras_cache: std::cell::RefCell<std::collections::HashMap<usize, (u64, Vec<TextPara>)>>,
    /// chữ + hộp ký tự của trang cho tìm kiếm, nhớ đệm theo phiên bản trang
    search_cache: search::SearchCache,
    /// mục lục hiện tại (xem `outline.rs`)
    outline: Vec<outline::Bookmark>,
    /// số mục đọc được từ file gốc
    outline_read: usize,
    /// mục lục trong `doc` đã lệch với `outline`: phải ghi lại khi lưu
    outline_stale: bool,
}

fn pts(v: f32) -> PdfPoints {
    PdfPoints::new(v)
}

fn to_affine(m: &PdfMatrix) -> Affine {
    Affine::new(m.a(), m.b(), m.c(), m.d(), m.e(), m.f())
}

fn kind_of(o: &PdfPageObject) -> ObjKind {
    match o.object_type() {
        PdfPageObjectType::Image => ObjKind::Image,
        PdfPageObjectType::Text => ObjKind::Text,
        PdfPageObjectType::Path => ObjKind::Path,
        _ => ObjKind::Other,
    }
}

fn quad_to_r(q: &PdfQuadPoints) -> R {
    let r = q.to_rect();
    R {
        x0: r.left().value,
        y0: r.bottom().value,
        x1: r.right().value,
        y1: r.top().value,
    }
}

impl Editor {
    pub fn new_empty(pdfium: &'static Pdfium) -> Result<Self> {
        let doc = pdfium.create_new_pdf()?;
        Ok(Self::from_doc(pdfium, doc, None))
    }

    /// Mở PDF không mật khẩu. File cần mật khẩu trả về lỗi `protect::PasswordRequired`
    /// (nhận biết bằng `protect::password_required`).
    pub fn open(pdfium: &'static Pdfium, path: &Path) -> Result<Self> {
        Self::open_with_password(pdfium, path, None)
    }

    /// Mở PDF, kèm mật khẩu nếu có. Thiếu/sai mật khẩu -> lỗi `protect::PasswordRequired`.
    pub fn open_with_password(
        pdfium: &'static Pdfium,
        path: &Path,
        password: Option<&str>,
    ) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("Không đọc được {}", path.display()))?;
        let encrypted = crate::protect::looks_encrypted(&bytes);
        let doc = crate::protect::load(pdfium, bytes, password)?;
        let mut ed = Self::from_doc(pdfium, doc, Some(path.to_path_buf()));
        ed.encrypted = encrypted;
        Ok(ed)
    }

    /// Tạo tài liệu mới từ một file ảnh (mỗi ảnh = 1 trang).
    pub fn open_image(pdfium: &'static Pdfium, path: &Path) -> Result<Self> {
        let mut ed = Self::new_empty(pdfium)?;
        ed.insert_image_file_raw(path, 0)?;
        ed.path = None;
        ed.dirty = true;
        Ok(ed)
    }

    fn from_doc(pdfium: &'static Pdfium, doc: Doc, path: Option<PathBuf>) -> Self {
        let n = doc.pages().len() as usize;
        let (outline, outline_read) = outline::read(&doc);
        Self {
            outline,
            outline_read,
            outline_stale: false,
            redact_marks: vec![],
            pdfium,
            doc,
            path,
            dirty: false,
            encrypted: false,
            undo: vec![],
            redo: vec![],
            pushes: 0,
            page_versions: vec![1; n],
            version_counter: 1,
            geom_cache: Default::default(),
            font_cache: Default::default(),
            no_subset: false,
            runs_cache: Default::default(),
            annots_cache: Default::default(),
            paras_cache: Default::default(),
            search_cache: Default::default(),
        }
    }

    /// Tăng mỗi khi tài liệu thay đổi.
    pub fn version(&self) -> u64 {
        self.version_counter
    }

    pub fn page_count(&self) -> usize {
        self.doc.pages().len() as usize
    }

    fn bump(&mut self, page: usize) {
        self.version_counter += 1;
        if page < self.page_versions.len() {
            self.page_versions[page] = self.version_counter;
        }
        self.dirty = true;
    }

    fn bump_all(&mut self) {
        let n = self.page_count();
        self.version_counter += 1;
        self.page_versions = vec![self.version_counter; n];
        self.geom_cache.borrow_mut().clear();
        self.runs_cache.borrow_mut().clear();
        self.annots_cache.borrow_mut().clear();
        self.paras_cache.borrow_mut().clear();
        self.search_cache.borrow_mut().clear();
        self.dirty = true;
    }

    // ------------------------------------------------------------------ hình học / render

    pub fn geom(&self, page: usize) -> Result<PageGeom> {
        let ver = self.page_versions.get(page).copied().unwrap_or(0);
        if let Some((v, g)) = self.geom_cache.borrow().get(&page)
            && *v == ver
        {
            return Ok(*g);
        }
        let g = self.geom_uncached(page)?;
        self.geom_cache.borrow_mut().insert(page, (ver, g));
        Ok(g)
    }

    fn geom_uncached(&self, page: usize) -> Result<PageGeom> {
        let p = self.doc.pages().get(page as i32)?;
        let dw = p.width().value;
        let dh = p.height().value;
        // dùng PDFium tính ánh xạ để khớp tuyệt đối với cách nó render (kể cả trang bị xoay)
        let k = 100.0f32;
        let cfg =
            PdfRenderConfig::new().set_fixed_size((dw * k).round() as i32, (dh * k).round() as i32);
        let o = p.points_to_pixels(pts(0.0), pts(0.0), &cfg)?;
        let ax = p.points_to_pixels(pts(1000.0), pts(0.0), &cfg)?;
        let ay = p.points_to_pixels(pts(0.0), pts(1000.0), &cfg)?;
        let (ox, oy) = (o.0 as f32 / k, o.1 as f32 / k);
        let to_disp = Affine::new(
            (ax.0 as f32 / k - ox) / 1000.0,
            (ax.1 as f32 / k - oy) / 1000.0,
            (ay.0 as f32 / k - ox) / 1000.0,
            (ay.1 as f32 / k - oy) / 1000.0,
            ox,
            oy,
        );
        Ok(PageGeom {
            to_disp,
            to_page: to_disp.invert(),
            disp_w: dw,
            disp_h: dh,
        })
    }

    /// Render trang đúng kích thước pixel cho trước (khớp 1:1 với màn hình để chữ sắc nét).
    /// `lcd`: làm nét chữ kiểu ClearType.
    pub fn render_px(&self, page: usize, w: u32, h: u32, lcd: bool) -> Result<RgbaImage> {
        let p = self.doc.pages().get(page as i32)?;
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(w.max(16) as i32, h.max(16) as i32)
            .render_annotations(true)
            .render_form_data(true)
            .use_lcd_text_rendering(lcd);
        let bmp = p.render_with_config(&cfg)?;
        Ok(bmp.as_image()?.to_rgba8())
    }

    /// Render trang theo chiều rộng pixel cho trước.
    pub fn render(&self, page: usize, width_px: u32) -> Result<RgbaImage> {
        let p = self.doc.pages().get(page as i32)?;
        let g = self.geom(page)?;
        let w = width_px.max(16) as i32;
        let h = ((g.disp_h / g.disp_w) * w as f32).round().max(16.0) as i32;
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(w, h)
            .render_annotations(true);
        let bmp = p.render_with_config(&cfg)?;
        Ok(bmp.as_image()?.to_rgba8())
    }

    pub fn objects(&self, page: usize) -> Result<Vec<ObjInfo>> {
        let p = self.doc.pages().get(page as i32)?;
        let mut v = vec![];
        for (i, o) in p.objects().iter().enumerate() {
            if let Ok(q) = o.bounds() {
                v.push(ObjInfo {
                    index: i,
                    kind: kind_of(&o),
                    bounds: quad_to_r(&q),
                    part: None,
                });
            }
        }
        Ok(v)
    }

    /// Khung của đối tượng: ánh xạ ô vuông đơn vị (0..1) -> toạ độ trang.
    /// Với ảnh đây là ma trận ảnh (giữ cả góc xoay); với loại khác là khung bao.
    pub fn object_frame(&self, page: usize, index: usize) -> Result<Affine> {
        let p = self.doc.pages().get(page as i32)?;
        let o = p.objects().get(index)?;
        if let Some(img) = o.as_image_object() {
            let m = to_affine(&img.matrix()?);
            if (m.a * m.d - m.b * m.c).abs() > 1e-6 {
                return Ok(m);
            }
        }
        let b = quad_to_r(&o.bounds()?);
        Ok(Affine::new(
            b.w().max(0.01),
            0.0,
            0.0,
            b.h().max(0.01),
            b.x0,
            b.y0,
        ))
    }

    /// Đối tượng trên cùng chứa điểm (x, y) toạ độ trang.
    /// `include_background = false`: bỏ qua đối tượng phủ gần kín trang (ảnh scan nền),
    /// để không vô tình kéo lệch cả trang.
    pub fn hit_test(
        &self,
        page: usize,
        x: f32,
        y: f32,
        include_background: bool,
    ) -> Option<ObjInfo> {
        let objs = self.objects(page).ok()?;
        let g = self.geom(page).ok()?;
        let page_area = g.disp_w * g.disp_h;
        let runs = self.text_runs_cached(page);
        objs.into_iter().rev().find_map(|mut o| {
            // dòng chữ nhiều cụm: chỉ tính cụm nằm dưới con trỏ, chỗ hở thì xuyên qua
            if o.kind == ObjKind::Text
                && runs.iter().any(|r| r.index == o.index && r.part.is_some())
            {
                let r = runs
                    .iter()
                    .find(|r| r.index == o.index && r.bounds.contains(x, y))?;
                o.bounds = r.bounds;
                o.part = r.part;
                return Some(o);
            }
            if !(include_background || o.bounds.w() * o.bounds.h() < page_area * 0.85) {
                return None;
            }
            if !o.bounds.contains(x, y) {
                return None;
            }
            // ảnh xoay: kiểm tra đúng hình bình hành chứ không chỉ khung bao
            if o.kind == ObjKind::Image
                && let Ok(f) = self.object_frame(page, o.index)
            {
                let (u, v) = f.invert().apply(x, y);
                return ((-0.001..=1.001).contains(&u) && (-0.001..=1.001).contains(&v))
                    .then_some(o);
            }
            Some(o)
        })
    }

    /// Render riêng một đối tượng (nền trong suốt), cắt sát khung của nó.
    /// Dùng cho Copy và xem trước khi kéo. `max_px`: giới hạn cạnh dài (None = theo DPI gốc).
    pub fn render_object(
        &self,
        page: usize,
        index: usize,
        max_px: Option<u32>,
    ) -> Result<(RgbaImage, R)> {
        let info = self
            .objects(page)?
            .into_iter()
            .find(|o| o.index == index)
            .ok_or_else(|| anyhow!("Không thấy đối tượng"))?;
        let g = self.geom(page)?;
        let dpi = self.effective_dpi_of(page, Some(index), &info.bounds);
        // trang tạm chỉ chứa đúng đối tượng này
        let tmp = self.backup_page(page)?;
        {
            let mut tp = tmp.pages().get(0)?;
            tp.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            let n = tp.objects().len();
            for i in (0..n).rev() {
                if i != index {
                    tp.objects_mut().remove_object_at_index(i)?;
                }
            }
            tp.regenerate_content()?;
        }
        let tp = tmp.pages().get(0)?;
        let d = info.bounds.transform(&g.to_disp);
        let mut scale = dpi / 72.0;
        if let Some(m) = max_px {
            let long = d.w().max(d.h()) * scale;
            if long > m as f32 {
                scale *= m as f32 / long;
            }
        }
        let full_w = (g.disp_w * scale).round().clamp(16.0, 14000.0);
        let scale = full_w / g.disp_w;
        let full_h = (g.disp_h * scale).round().max(16.0);
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(full_w as i32, full_h as i32)
            .set_format(PdfBitmapFormat::BGRA)
            .set_clear_color(PdfColor::new(255, 255, 255, 0))
            .render_annotations(false);
        let full = tp.render_with_config(&cfg)?.as_image()?.to_rgba8();
        let x0 = (d.x0 * scale).floor().max(0.0) as u32;
        let y0 = (d.y0 * scale).floor().max(0.0) as u32;
        let x1 = ((d.x1 * scale).ceil() as u32).min(full.width());
        let y1 = ((d.y1 * scale).ceil() as u32).min(full.height());
        if x1 <= x0 || y1 <= y0 {
            return Err(anyhow!("Đối tượng nằm ngoài trang"));
        }
        let img = image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image();
        let back = R {
            x0: x0 as f32 / scale,
            y0: y0 as f32 / scale,
            x1: x1 as f32 / scale,
            y1: y1 as f32 / scale,
        };
        Ok((img, back.transform(&g.to_page)))
    }

    // ------------------------------------------------------------------ undo / redo

    fn backup_page(&self, page: usize) -> Result<Doc> {
        let mut b = self.pdfium.create_new_pdf()?;
        b.pages_mut()
            .copy_page_from_document(&self.doc, page as i32, 0)?;
        Ok(b)
    }

    fn backup_whole(&self) -> Result<Doc> {
        let mut b = self.pdfium.create_new_pdf()?;
        if self.page_count() > 0 {
            b.pages_mut().append(&self.doc)?;
        }
        Ok(b)
    }

    fn push_undo(&mut self, u: Undo) {
        self.pushes += 1;
        self.undo.push(u);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn begin_page_edit(&mut self, page: usize) -> Result<()> {
        let b = self.backup_page(page)?;
        self.push_undo(Undo::Page {
            index: page as i32,
            backup: b,
        });
        Ok(())
    }

    fn begin_whole_edit(&mut self) -> Result<()> {
        let b = self.backup_whole()?;
        self.push_undo(Undo::Whole {
            backup: b,
            outline: self.outline.clone(),
            marks: self.redact_marks.clone(),
        });
        Ok(())
    }

    /// Hoán đổi trạng thái hiện tại với bản sao lưu; trả về bản sao của trạng thái hiện tại.
    fn swap_in(&mut self, u: Undo) -> Result<Undo> {
        match u {
            Undo::Page { index, backup } => {
                let cur = self.backup_page(index as usize)?;
                self.doc.pages().get(index)?.delete()?;
                self.doc
                    .pages_mut()
                    .copy_page_from_document(&backup, 0, index)?;
                self.touch_outline();
                self.bump(index as usize);
                Ok(Undo::Page { index, backup: cur })
            }
            Undo::Whole {
                backup,
                outline,
                marks,
            } => {
                let cur = std::mem::replace(&mut self.doc, backup);
                self.font_cache.clear();
                self.bump_all();
                let old = std::mem::replace(&mut self.outline, outline);
                self.touch_outline();
                Ok(Undo::Whole {
                    backup: cur,
                    outline: old,
                    marks: std::mem::replace(&mut self.redact_marks, marks),
                })
            }
            Undo::Outline(o) => {
                self.outline_stale = true;
                self.dirty = true;
                Ok(Undo::Outline(std::mem::replace(&mut self.outline, o)))
            }
            Undo::Marks(m) => Ok(Undo::Marks(std::mem::replace(&mut self.redact_marks, m))),
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> Result<()> {
        if let Some(u) = self.undo.pop() {
            let r = self.swap_in(u)?;
            self.redo.push(r);
        }
        Ok(())
    }

    pub fn redo(&mut self) -> Result<()> {
        if let Some(u) = self.redo.pop() {
            let r = self.swap_in(u)?;
            self.undo.push(r);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ PDF Content

    /// Độ phân giải (DPI) hiệu dụng của ảnh scan trong vùng, dùng khi chụp vùng.
    fn effective_dpi(&self, page: usize, bbox: &R) -> f32 {
        self.effective_dpi_of(page, None, bbox)
    }

    fn effective_dpi_of(&self, page: usize, only: Option<usize>, bbox: &R) -> f32 {
        let mut dpi: f32 = 0.0;
        if let Ok(p) = self.doc.pages().get(page as i32) {
            for (i, o) in p.objects().iter().enumerate() {
                if only.map(|k| k != i).unwrap_or(false) {
                    continue;
                }
                let Some(img) = o.as_image_object() else {
                    continue;
                };
                let Ok(q) = o.bounds() else { continue };
                if !quad_to_r(&q).overlaps(bbox) {
                    continue;
                }
                let (Ok(w), Ok(m)) = (img.width(), img.matrix()) else {
                    continue;
                };
                let wpt = (m.a().powi(2) + m.b().powi(2)).sqrt();
                if wpt > 1.0 {
                    dpi = dpi.max(w as f32 / wpt * 72.0);
                }
            }
        }
        if dpi <= 0.0 {
            200.0
        } else {
            dpi.clamp(96.0, 400.0)
        }
    }

    /// Ảnh scan nền thẳng trục (không xoay lệch) lớn nhất giao với `bbox`.
    /// Trả về (chỉ số, ma trận ảnh, rộng px, cao px).
    fn bg_grid(
        &self,
        page: usize,
        bbox: &R,
        below: Option<usize>,
    ) -> Option<(usize, Affine, u32, u32)> {
        let p = self.doc.pages().get(page as i32).ok()?;
        let mut best: Option<(usize, Affine, u32, u32, f32)> = None;
        for (i, o) in p.objects().iter().enumerate() {
            if below.map(|b| i >= b).unwrap_or(false) {
                break;
            }
            let Some(img) = o.as_image_object() else {
                continue;
            };
            let Ok(q) = o.bounds() else { continue };
            let ob = quad_to_r(&q);
            if !ob.overlaps(bbox) {
                continue;
            }
            let (Ok(m), Ok(w), Ok(h)) = (img.matrix(), img.width(), img.height()) else {
                continue;
            };
            let m = to_affine(&m);
            let axis =
                (m.b.abs() < 1e-4 && m.c.abs() < 1e-4) || (m.a.abs() < 1e-4 && m.d.abs() < 1e-4);
            if !axis || w <= 0 || h <= 0 {
                continue;
            }
            let area = ob.w() * ob.h();
            if best.as_ref().map(|b| area > b.4).unwrap_or(true) {
                best = Some((i, m, w as u32, h as u32, area));
            }
        }
        best.map(|(i, m, w, h, _)| (i, m, w, h))
    }

    /// Snapshot: chụp vùng thành ảnh. Ngoài lasso là trong suốt.
    /// Vùng chỉ có ảnh scan: cắt thẳng điểm ảnh gốc (không vẽ lại, không nội suy -> nét y hệt bản gốc).
    /// Vùng có chữ / nét vẽ / đối tượng khác chồng lên: vẽ lại ở đúng độ phân giải ảnh scan.
    pub fn snapshot(&self, page: usize, region: &Region) -> Result<ClipItem> {
        let bbox = region.bbox();
        if let Some((bi, m, w, h)) = self.bg_grid(page, &bbox, None) {
            let others = self
                .objects(page)?
                .iter()
                .any(|o| o.index != bi && o.bounds.overlaps(&bbox));
            if !others && let Some(c) = self.snapshot_raw(page, region, bi, &m, w, h)? {
                return Ok(c);
            }
        }
        self.snapshot_render(page, region)
    }

    fn snapshot_raw(
        &self,
        page: usize,
        region: &Region,
        bi: usize,
        m: &Affine,
        w: u32,
        h: u32,
    ) -> Result<Option<ClipItem>> {
        let g = self.geom(page)?;
        let bbox = region.bbox();
        let inv = m.invert();
        // vùng chọn -> ô điểm ảnh nguồn, làm tròn ra ngoài theo đúng lưới điểm ảnh
        let ub = bbox.transform(&inv);
        let sx0 = (ub.x0 * w as f32).floor().clamp(0.0, w as f32) as u32;
        let sx1 = (ub.x1 * w as f32).ceil().clamp(0.0, w as f32) as u32;
        let sy0 = ((1.0 - ub.y1) * h as f32).floor().clamp(0.0, h as f32) as u32;
        let sy1 = ((1.0 - ub.y0) * h as f32).ceil().clamp(0.0, h as f32) as u32;
        if sx1 <= sx0 || sy1 <= sy0 {
            return Ok(None);
        }
        let raw = {
            let p = self.doc.pages().get(page as i32)?;
            let o = p.objects().get(bi)?;
            o.as_image_object()
                .ok_or_else(|| anyhow!("Đối tượng không còn là ảnh"))?
                .get_raw_image()?
                .to_rgba8()
        };
        if raw.width() != w || raw.height() != h {
            return Ok(None);
        }
        // khung trên trang đúng bằng các điểm ảnh đã cắt
        let px_to_page = |px: f32, py: f32| m.apply(px / w as f32, 1.0 - py / h as f32);
        let corners = [
            px_to_page(sx0 as f32, sy0 as f32),
            px_to_page(sx1 as f32, sy0 as f32),
            px_to_page(sx1 as f32, sy1 as f32),
            px_to_page(sx0 as f32, sy1 as f32),
        ];
        let rect = R::from_points(&corners);
        let d = rect.transform(&g.to_disp);
        // trục u của ảnh nằm ngang hay dọc trên màn hình (trang / ảnh có thể bị xoay 90°)
        let md = m.then(&g.to_disp);
        let u_horizontal = md.a.abs() >= md.b.abs();
        let (cw, ch) = (sx1 - sx0, sy1 - sy0);
        let (ow, oh) = if u_horizontal { (cw, ch) } else { (ch, cw) };
        let mut out = RgbaImage::new(ow, oh);
        let poly = matches!(region, Region::Poly(_));
        for oy in 0..oh {
            for ox in 0..ow {
                let dx = d.x0 + (ox as f32 + 0.5) / ow as f32 * d.w();
                let dy = d.y0 + (oy as f32 + 0.5) / oh as f32 * d.h();
                let (x, y) = g.to_page.apply(dx, dy);
                if poly && !region.contains(x, y) {
                    continue;
                }
                let (u, v) = inv.apply(x, y);
                let spx = ((u * w as f32).floor() as i64).clamp(0, w as i64 - 1) as u32;
                let spy = (((1.0 - v) * h as f32).floor() as i64).clamp(0, h as i64 - 1) as u32;
                out.put_pixel(ox, oy, *raw.get_pixel(spx, spy));
            }
        }
        Ok(Some(ClipItem {
            image: out,
            rect,
            page,
        }))
    }

    /// Snapshot bằng cách vẽ lại vùng ở độ phân giải của ảnh scan (khi có nội dung khác chồng lên).
    fn snapshot_render(&self, page: usize, region: &Region) -> Result<ClipItem> {
        let bbox = region.bbox();
        let g = self.geom(page)?;
        let dpi = self.effective_dpi(page, &bbox);
        let scale = dpi / 72.0;
        let wpx = (g.disp_w * scale).round().min(14000.0) as u32;
        let scale = wpx as f32 / g.disp_w;
        let full = self.render(page, wpx)?;
        let d = bbox.transform(&g.to_disp);
        let x0 = (d.x0 * scale).floor().max(0.0) as u32;
        let y0 = (d.y0 * scale).floor().max(0.0) as u32;
        let x1 = ((d.x1 * scale).ceil() as u32).min(full.width());
        let y1 = ((d.y1 * scale).ceil() as u32).min(full.height());
        if x1 <= x0 || y1 <= y0 {
            return Err(anyhow!("Vùng chọn rỗng"));
        }
        let mut out = image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image();
        if let Region::Poly(_) = region {
            for (x, y, p) in out.enumerate_pixels_mut() {
                let dx = (x0 + x) as f32 / scale + 0.5 / scale;
                let dy = (y0 + y) as f32 / scale + 0.5 / scale;
                let (px, py) = g.to_page.apply(dx, dy);
                if !region.contains(px, py) {
                    *p = Rgba([0, 0, 0, 0]);
                }
            }
        }
        let back = R {
            x0: x0 as f32 / scale,
            y0: y0 as f32 / scale,
            x1: x1 as f32 / scale,
            y1: y1 as f32 / scale,
        };
        let rect = back.transform(&g.to_page);
        Ok(ClipItem {
            image: out,
            rect,
            page,
        })
    }

    /// Nếu đối tượng ảnh có cùng kích thước điểm ảnh với ảnh scan bên dưới (vừa dán từ Snapshot),
    /// dịch nó tới đúng lưới điểm ảnh của ảnh scan. Khi hiển thị, hai ảnh được co giãn giống hệt
    /// nhau nên ảnh dán sắc nét y như bản gốc. Không tạo bước undo riêng.
    pub fn align_to_background(&mut self, page: usize, index: usize) -> Result<bool> {
        let (f, iw, ih, ob) = {
            let p = self.doc.pages().get(page as i32)?;
            let o = p.objects().get(index)?;
            let Some(img) = o.as_image_object() else {
                return Ok(false);
            };
            (
                to_affine(&img.matrix()?),
                img.width()? as f32,
                img.height()? as f32,
                quad_to_r(&o.bounds()?),
            )
        };
        if iw <= 0.0 || ih <= 0.0 {
            return Ok(false);
        }
        let Some((_, mb, bw, bh)) = self.bg_grid(page, &ob, Some(index)) else {
            return Ok(false);
        };
        let (bw, bh) = (bw as f32, bh as f32);
        // cùng hướng trục, cùng bước điểm ảnh (sai lệch < 2%)?
        let close = |a: f32, b: f32| (a - b).abs() <= b.abs() * 0.02 + 1e-6;
        let same = if mb.b.abs() < 1e-4 {
            f.b.abs() < 1e-4
                && f.c.abs() < 1e-4
                && close(f.a / iw, mb.a / bw)
                && close(f.d / ih, mb.d / bh)
        } else {
            f.a.abs() < 1e-4
                && f.d.abs() < 1e-4
                && close(f.b / iw, mb.b / bw)
                && close(f.c / ih, mb.c / bh)
        };
        if !same {
            return Ok(false);
        }
        // bước điểm ảnh chính xác của ảnh nền, và gốc ảnh dán làm tròn theo lưới đó
        let target_a = mb.a / bw * iw;
        let target_b = mb.b / bw * iw;
        let target_c = mb.c / bh * ih;
        let target_d = mb.d / bh * ih;
        let (ue, ve) = mb.invert().apply(f.e, f.f);
        let (gx, gy) = ((ue * bw).round() / bw, (ve * bh).round() / bh);
        let (ex, ey) = mb.apply(gx, gy);
        let target = Affine::new(target_a, target_b, target_c, target_d, ex, ey);
        let t = f.invert().then(&target);
        let p = self.doc.pages().get(page as i32)?;
        let mut o = p.objects().get(index)?;
        o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
        drop(o);
        let mut p = self.doc.pages().get(page as i32)?;
        p.regenerate_content()?;
        Ok(true)
    }

    /// Erase Content: xoá thật nội dung trong vùng.
    /// - Ảnh (scan): tô điểm ảnh trong vùng bằng `fill` (mặc định trắng).
    /// - Chữ / nét vẽ nằm gọn trong vùng: gỡ khỏi trang.
    /// - Chữ / nét vẽ cắt ngang vùng: phủ một mảng màu nền đúng hình vùng chọn.
    pub fn erase(&mut self, page: usize, region: &Region, fill: [u8; 3]) -> Result<()> {
        self.begin_page_edit(page)?;
        self.erase_no_undo(page, region, fill)?;
        self.bump(page);
        Ok(())
    }

    fn erase_no_undo(&mut self, page: usize, region: &Region, fill: [u8; 3]) -> Result<()> {
        let bbox = region.bbox();
        let mut p = self.doc.pages().get(page as i32)?;
        p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let mut remove: Vec<usize> = vec![];
        let mut need_cover = false;
        let n = p.objects().len();
        for i in 0..n {
            let mut o = p.objects().get(i)?;
            let Ok(q) = o.bounds() else { continue };
            let ob = quad_to_r(&q);
            if !ob.overlaps(&bbox) {
                continue;
            }
            let kind = kind_of(&o);
            if kind == ObjKind::Image {
                let Some(imgobj) = o.as_image_object_mut() else {
                    continue;
                };
                let m = to_affine(&imgobj.matrix()?);
                let raw = imgobj.get_raw_image()?;
                if let Some(new_img) = erase_in_image(&raw, &m, region, fill) {
                    imgobj.set_image(&new_img)?;
                }
            } else {
                let fully = match region {
                    Region::Rect(r) => ob.inside(r),
                    Region::Poly(_) => ob.corners().iter().all(|&(x, y)| region.contains(x, y)),
                };
                if fully {
                    remove.push(i);
                } else {
                    need_cover = true;
                }
            }
        }
        for &i in remove.iter().rev() {
            p.objects_mut().remove_object_at_index(i)?;
        }
        if need_cover {
            let color = PdfColor::new(fill[0], fill[1], fill[2], 255);
            let pts_list: Vec<(f32, f32)> = match region {
                Region::Rect(r) => r.corners().to_vec(),
                Region::Poly(v) => v.clone(),
            };
            let (sx, sy) = pts_list[0];
            let mut path =
                PdfPagePathObject::new(&self.doc, pts(sx), pts(sy), None, None, Some(color))?;
            for &(x, y) in &pts_list[1..] {
                path.line_to(pts(x), pts(y))?;
            }
            path.close_path()?;
            p.objects_mut().add_path_object(path)?;
        }
        p.regenerate_content()?;
        Ok(())
    }

    /// Cut Content = Snapshot + Erase, gộp thành một bước undo.
    pub fn cut(&mut self, page: usize, region: &Region, fill: [u8; 3]) -> Result<ClipItem> {
        let clip = self.snapshot(page, region)?;
        self.erase(page, region, fill)?;
        Ok(clip)
    }

    /// Thêm ảnh (có thể có alpha) làm nội dung PDF thật, đặt vào khung `rect` (toạ độ trang,
    /// tính theo khung hiển thị). Trả về chỉ số đối tượng mới.
    pub fn add_image(&mut self, page: usize, img: &RgbaImage, rect: R) -> Result<usize> {
        self.begin_page_edit(page)?;
        let idx = self.add_image_no_undo(page, img, rect)?;
        self.bump(page);
        Ok(idx)
    }

    fn add_image_no_undo(&mut self, page: usize, img: &RgbaImage, rect: R) -> Result<usize> {
        let g = self.geom(page)?;
        let mut p = self.doc.pages().get(page as i32)?;
        let has_alpha = img.pixels().any(|px| px[3] < 255);
        let gray = img.pixels().all(|px| px[0] == px[1] && px[1] == px[2]);
        let big = img.width() as u64 * img.height() as u64 > 6_000_000;
        let mut obj = if has_alpha {
            PdfPageImageObject::new(&self.doc, &DynamicImage::ImageRgba8(img.clone()))?
        } else if big {
            // ảnh rất lớn (ảnh chụp...): nén JPEG chất lượng cao để file không quá to
            jpeg_image_object(
                &self.doc,
                &DynamicImage::ImageRgba8(img.clone()).to_rgb8(),
                92,
            )?
        } else if gray {
            // ảnh xám (bản scan đen trắng): lưu không mất dữ liệu, giữ nguyên nét chữ
            PdfPageImageObject::new(
                &self.doc,
                &DynamicImage::ImageLuma8(DynamicImage::ImageRgba8(img.clone()).to_luma8()),
            )?
        } else {
            PdfPageImageObject::new(
                &self.doc,
                &DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(img.clone()).to_rgb8()),
            )?
        };
        // Ảnh gốc hướng "thẳng đứng" theo màn hình. Nếu trang bị xoay, xoay ảnh theo.
        // Ma trận: ô vuông đơn vị (0..1) -> khung hiển thị -> toạ độ trang.
        let d = rect.transform(&g.to_disp); // khung trong toạ độ hiển thị (gốc trên-trái)
        // điểm hiển thị của các góc ảnh: (0,0)->dưới-trái = (d.x0, d.y1); (1,0)->(d.x1,d.y1); (0,1)->(d.x0,d.y0)
        let (ox, oy) = g.to_page.apply(d.x0, d.y1);
        let (ux, uy) = g.to_page.apply(d.x1, d.y1);
        let (vx, vy) = g.to_page.apply(d.x0, d.y0);
        obj.transform(ux - ox, uy - oy, vx - ox, vy - oy, ox, oy)?;
        p.objects_mut().add_image_object(obj)?;
        let idx = p.objects().len() - 1;
        drop(p);
        let _ = self.align_to_background(page, idx);
        Ok(idx)
    }

    /// Dán ảnh từ clipboard vào trang.
    pub fn paste(&mut self, page: usize, clip: &ClipItem, rect: R) -> Result<usize> {
        self.add_image(page, &clip.image, rect)
    }

    /// Áp phép biến đổi (toạ độ trang) cho đối tượng: di chuyển / đổi kích thước / xoay.
    pub fn transform_object(&mut self, page: usize, index: usize, t: Affine) -> Result<()> {
        self.begin_page_edit(page)?;
        {
            let p = self.doc.pages().get(page as i32)?;
            let mut o = p.objects().get(index)?;
            o.transform(t.a, t.b, t.c, t.d, t.e, t.f)?;
        }
        let mut p = self.doc.pages().get(page as i32)?;
        p.regenerate_content()?;
        self.bump(page);
        Ok(())
    }

    pub fn delete_object(&mut self, page: usize, index: usize) -> Result<()> {
        self.begin_page_edit(page)?;
        let mut p = self.doc.pages().get(page as i32)?;
        p.objects_mut().remove_object_at_index(index)?;
        p.regenerate_content()?;
        self.bump(page);
        Ok(())
    }

    /// Copy một đối tượng thành ảnh (giữ nền trong suốt) để dán lại.
    pub fn copy_object(&self, page: usize, index: usize) -> Result<ClipItem> {
        let (image, rect) = self.render_object(page, index, None)?;
        Ok(ClipItem { image, rect, page })
    }

    // ------------------------------------------------------------------ thứ tự, lật, gộp

    /// Đổi thứ tự vẽ (trên/dưới). Trả về chỉ số mới của đối tượng.
    pub fn reorder_object(&mut self, page: usize, index: usize, order: ZOrder) -> Result<usize> {
        let n = self.objects(page)?.len();
        if n == 0 || index >= n {
            return Err(anyhow!("Không thấy đối tượng"));
        }
        let to = match order {
            ZOrder::Front => n - 1,
            ZOrder::Back => {
                // không đẩy xuống dưới ảnh scan nền (nếu có), để đối tượng không bị che mất
                let bg = self.background_index(page, index);
                bg.map(|b| b + 1).unwrap_or(0).min(n - 1)
            }
            ZOrder::Forward => (index + 1).min(n - 1),
            ZOrder::Backward => index.saturating_sub(1),
        };
        if to == index {
            return Ok(index);
        }
        self.begin_page_edit(page)?;
        let mut p = self.doc.pages().get(page as i32)?;
        p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        let obj = p.objects_mut().remove_object_at_index(index)?;
        p.objects_mut().insert_object_at_index(to, obj)?;
        p.regenerate_content()?;
        self.bump(page);
        Ok(to)
    }

    /// Lật đối tượng theo trục của chính nó.
    pub fn flip_object(&mut self, page: usize, index: usize, horizontal: bool) -> Result<()> {
        let f = self.object_frame(page, index)?;
        let local = if horizontal {
            Affine::new(-1.0, 0.0, 0.0, 1.0, 1.0, 0.0)
        } else {
            Affine::new(1.0, 0.0, 0.0, -1.0, 0.0, 1.0)
        };
        self.transform_object(page, index, f.invert().then(&local).then(&f))
    }

    /// Ảnh nền (ảnh scan) nằm dưới đối tượng `index`: ảnh lớn nhất có thứ tự thấp hơn và giao với nó.
    fn background_index(&self, page: usize, index: usize) -> Option<usize> {
        let objs = self.objects(page).ok()?;
        let me = objs.iter().find(|o| o.index == index)?.bounds;
        objs.iter()
            .filter(|o| o.index < index && o.kind == ObjKind::Image && o.bounds.overlaps(&me))
            .max_by(|a, b| (a.bounds.w() * a.bounds.h()).total_cmp(&(b.bounds.w() * b.bounds.h())))
            .map(|o| o.index)
    }

    /// Có thể gộp đối tượng này vào ảnh nền không (có ảnh scan bên dưới).
    pub fn can_flatten(&self, page: usize, index: usize) -> bool {
        self.background_index(page, index).is_some()
    }

    /// Flatten: vẽ đối tượng hẳn vào điểm ảnh của ảnh scan nền rồi gỡ đối tượng.
    /// Sau khi gộp, đối tượng không còn chọn / di chuyển / xoá riêng được nữa.
    pub fn flatten_object(&mut self, page: usize, index: usize) -> Result<()> {
        if self.background_index(page, index).is_none() {
            return Err(anyhow!("Không có ảnh scan nền bên dưới để gộp vào"));
        }
        self.begin_page_edit(page)?;
        let r = self.flatten_no_undo(page, index);
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }

    fn flatten_no_undo(&mut self, page: usize, index: usize) -> Result<()> {
        let bg = self
            .background_index(page, index)
            .ok_or_else(|| anyhow!("Không có ảnh nền"))?;
        let g = self.geom(page)?;
        let info = self
            .objects(page)?
            .into_iter()
            .find(|o| o.index == index)
            .ok_or_else(|| anyhow!("Không thấy đối tượng"))?;
        // render riêng đối tượng (nền trong suốt) ở độ phân giải của ảnh nền
        let (bw, bh, mb, raw, jpeg) = {
            let p = self.doc.pages().get(page as i32)?;
            let o = p.objects().get(bg)?;
            let img = o
                .as_image_object()
                .ok_or_else(|| anyhow!("Ảnh nền không hợp lệ"))?;
            let raw = img.get_raw_image()?;
            let jpeg = img.filters().iter().any(|f| f.name().contains("DCT"));
            (
                raw.width(),
                raw.height(),
                to_affine(&img.matrix()?),
                raw,
                jpeg,
            )
        };
        let bg_dpi = {
            let wpt = (mb.a.powi(2) + mb.b.powi(2)).sqrt().max(1.0);
            (bw as f32 / wpt * 72.0).clamp(72.0, 600.0)
        };
        let (ov, ov_rect) = self.render_object_at(page, index, bg_dpi)?;
        let ov_disp = ov_rect.transform(&g.to_disp);
        let sx = ov.width() as f32 / ov_disp.w().max(1e-3);
        let sy = ov.height() as f32 / ov_disp.h().max(1e-3);

        // ảnh nền xám mà dán màu (dấu đỏ...) -> chuyển sang màu
        let colored = ov
            .pixels()
            .any(|p| p[3] > 16 && (p[0].abs_diff(p[1]) > 24 || p[1].abs_diff(p[2]) > 24));
        let mut base = match (&raw, colored) {
            (DynamicImage::ImageLuma8(_), false) => raw.to_luma8().into(),
            _ => DynamicImage::ImageRgb8(raw.to_rgb8()),
        };
        // vùng pixel ảnh nền bị đối tượng phủ
        let inv = mb.invert();
        let ub = info.bounds.transform(&inv);
        let px0 = ((ub.x0 * bw as f32).floor().max(0.0)) as u32;
        let px1 = ((ub.x1 * bw as f32).ceil().min(bw as f32)) as u32;
        let py0 = (((1.0 - ub.y1) * bh as f32).floor().max(0.0)) as u32;
        let py1 = (((1.0 - ub.y0) * bh as f32).ceil().min(bh as f32)) as u32;
        let sample = |x: f32, y: f32| -> Option<[f32; 4]> {
            // lấy mẫu song tuyến ảnh đối tượng
            let fx = (x - ov_disp.x0) * sx - 0.5;
            let fy = (y - ov_disp.y0) * sy - 0.5;
            if fx < -0.5
                || fy < -0.5
                || fx > ov.width() as f32 - 0.5
                || fy > ov.height() as f32 - 0.5
            {
                return None;
            }
            let x0 = fx.floor().max(0.0) as u32;
            let y0 = fy.floor().max(0.0) as u32;
            let x1 = (x0 + 1).min(ov.width() - 1);
            let y1 = (y0 + 1).min(ov.height() - 1);
            let tx = (fx - x0 as f32).clamp(0.0, 1.0);
            let ty = (fy - y0 as f32).clamp(0.0, 1.0);
            let mut out = [0f32; 4];
            for (c, o) in out.iter_mut().enumerate() {
                let a = ov.get_pixel(x0, y0)[c] as f32 * (1.0 - tx)
                    + ov.get_pixel(x1, y0)[c] as f32 * tx;
                let b = ov.get_pixel(x0, y1)[c] as f32 * (1.0 - tx)
                    + ov.get_pixel(x1, y1)[c] as f32 * tx;
                *o = a * (1.0 - ty) + b * ty;
            }
            Some(out)
        };
        for py in py0..py1 {
            for px in px0..px1 {
                let u = (px as f32 + 0.5) / bw as f32;
                let v = 1.0 - (py as f32 + 0.5) / bh as f32;
                let (x, y) = mb.apply(u, v);
                let (dx, dy) = g.to_disp.apply(x, y);
                let Some(s) = sample(dx, dy) else { continue };
                let a = s[3] / 255.0;
                if a <= 0.004 {
                    continue;
                }
                match &mut base {
                    DynamicImage::ImageLuma8(b) => {
                        let l = s[0] * 0.299 + s[1] * 0.587 + s[2] * 0.114;
                        let p = b.get_pixel_mut(px, py);
                        p[0] = (p[0] as f32 * (1.0 - a) + l * a).round() as u8;
                    }
                    DynamicImage::ImageRgb8(b) => {
                        let p = b.get_pixel_mut(px, py);
                        for c in 0..3 {
                            p[c] = (p[c] as f32 * (1.0 - a) + s[c] * a).round() as u8;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.replace_image(page, bg, &base, jpeg)?;
        // gỡ đối tượng đã gộp
        let mut p = self.doc.pages().get(page as i32)?;
        p.objects_mut().remove_object_at_index(index)?;
        p.regenerate_content()?;
        Ok(())
    }

    /// Gộp mọi đối tượng nằm trên ảnh scan nền của trang. Trả về số đối tượng đã gộp.
    pub fn flatten_page(&mut self, page: usize) -> Result<usize> {
        let targets = self.flatten_targets(page);
        if targets.is_empty() {
            return Ok(0);
        }
        self.begin_page_edit(page)?;
        let mut n = 0;
        // gộp từ dưới lên để giữ đúng thứ tự chồng; sau mỗi lần gỡ, chỉ số các đối tượng sau giảm 1
        for (k, idx) in targets.iter().enumerate() {
            self.flatten_no_undo(page, idx - k)?;
            n += 1;
        }
        self.bump(page);
        Ok(n)
    }

    /// Gộp trên mọi trang (một bước undo).
    pub fn flatten_all(&mut self) -> Result<usize> {
        let pages: Vec<usize> = (0..self.page_count())
            .filter(|&p| !self.flatten_targets(p).is_empty())
            .collect();
        if pages.is_empty() {
            return Ok(0);
        }
        self.begin_whole_edit()?;
        let mut n = 0;
        for p in pages {
            for (k, idx) in self.flatten_targets(p).iter().enumerate() {
                self.flatten_no_undo(p, idx - k)?;
                n += 1;
            }
        }
        self.bump_all();
        Ok(n)
    }

    /// Các đối tượng (trừ ảnh nền) có ảnh nền bên dưới, theo thứ tự tăng dần.
    fn flatten_targets(&self, page: usize) -> Vec<usize> {
        let Ok(objs) = self.objects(page) else {
            return vec![];
        };
        let Ok(g) = self.geom(page) else {
            return vec![];
        };
        let page_area = g.disp_w * g.disp_h;
        objs.iter()
            .filter(|o| o.bounds.w() * o.bounds.h() < page_area * 0.85)
            .filter(|o| self.background_index(page, o.index).is_some())
            .map(|o| o.index)
            .collect()
    }

    /// Thay điểm ảnh của một ảnh, giữ nguyên vị trí và thứ tự. Ảnh gốc là JPEG thì nén lại JPEG
    /// (file không phình to); còn lại để PDFium lưu dạng nén Flate.
    fn replace_image(
        &mut self,
        page: usize,
        index: usize,
        img: &DynamicImage,
        as_jpeg: bool,
    ) -> Result<()> {
        let mut p = self.doc.pages().get(page as i32)?;
        p.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
        if as_jpeg {
            let m = {
                let o = p.objects().get(index)?;
                o.as_image_object()
                    .ok_or_else(|| anyhow!("Đối tượng không còn là ảnh"))?
                    .matrix()?
            };
            let mut obj = match img {
                DynamicImage::ImageLuma8(l) => jpeg_luma_object(&self.doc, l, 90)?,
                other => jpeg_image_object(&self.doc, &other.to_rgb8(), 90)?,
            };
            obj.transform(m.a(), m.b(), m.c(), m.d(), m.e(), m.f())?;
            p.objects_mut().remove_object_at_index(index)?;
            p.objects_mut()
                .insert_object_at_index(index, PdfPageObject::Image(obj))?;
        } else {
            let mut o = p.objects().get(index)?;
            o.as_image_object_mut()
                .ok_or_else(|| anyhow!("Đối tượng không còn là ảnh"))?
                .set_image(img)?;
        }
        p.regenerate_content()?;
        Ok(())
    }

    /// Render riêng một đối tượng ở DPI cho trước (nền trong suốt), cắt sát khung.
    fn render_object_at(&self, page: usize, index: usize, dpi: f32) -> Result<(RgbaImage, R)> {
        let info = self
            .objects(page)?
            .into_iter()
            .find(|o| o.index == index)
            .ok_or_else(|| anyhow!("Không thấy đối tượng"))?;
        let g = self.geom(page)?;
        let tmp = self.backup_page(page)?;
        {
            let mut tp = tmp.pages().get(0)?;
            tp.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            let n = tp.objects().len();
            for i in (0..n).rev() {
                if i != index {
                    tp.objects_mut().remove_object_at_index(i)?;
                }
            }
            tp.regenerate_content()?;
        }
        let tp = tmp.pages().get(0)?;
        let d = info.bounds.transform(&g.to_disp);
        let full_w = (g.disp_w * dpi / 72.0).round().clamp(16.0, 16000.0);
        let scale = full_w / g.disp_w;
        let full_h = (g.disp_h * scale).round().max(16.0);
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(full_w as i32, full_h as i32)
            .set_format(PdfBitmapFormat::BGRA)
            .set_clear_color(PdfColor::new(255, 255, 255, 0))
            .render_annotations(false);
        let full = tp.render_with_config(&cfg)?.as_image()?.to_rgba8();
        let x0 = (d.x0 * scale).floor().max(0.0) as u32;
        let y0 = (d.y0 * scale).floor().max(0.0) as u32;
        let x1 = ((d.x1 * scale).ceil() as u32).min(full.width());
        let y1 = ((d.y1 * scale).ceil() as u32).min(full.height());
        if x1 <= x0 || y1 <= y0 {
            return Err(anyhow!("Đối tượng nằm ngoài trang"));
        }
        let img = image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image();
        let back = R {
            x0: x0 as f32 / scale,
            y0: y0 as f32 / scale,
            x1: x1 as f32 / scale,
            y1: y1 as f32 / scale,
        };
        Ok((img, back.transform(&g.to_page)))
    }

    // ------------------------------------------------------------------ thao tác trang

    pub fn delete_pages(&mut self, pages: &[usize]) -> Result<()> {
        if pages.is_empty() {
            return Ok(());
        }
        self.begin_whole_edit()?;
        let mut v = pages.to_vec();
        v.sort_unstable();
        v.dedup();
        for &i in v.iter().rev() {
            self.doc.pages().get(i as i32)?.delete()?;
        }
        self.remap_outline(|p| v.binary_search(&p).err().map(|before| p - before));
        self.bump_all();
        Ok(())
    }

    pub fn insert_blank(&mut self, at: usize) -> Result<()> {
        self.begin_whole_edit()?;
        let size = if self.page_count() > 0 {
            let p = self.doc.pages().get(at.min(self.page_count() - 1) as i32)?;
            PdfPagePaperSize::Custom(p.width(), p.height())
        } else {
            PdfPagePaperSize::a4()
        };
        self.doc.pages_mut().create_page_at_index(size, at as i32)?;
        self.outline_after_insert(at, 1);
        self.bump_all();
        Ok(())
    }

    pub fn rotate_pages(&mut self, pages: &[usize], clockwise: bool) -> Result<()> {
        self.begin_whole_edit()?;
        for &i in pages {
            let mut p = self.doc.pages().get(i as i32)?;
            let cur = match p.rotation()? {
                PdfPageRenderRotation::None => 0,
                PdfPageRenderRotation::Degrees90 => 1,
                PdfPageRenderRotation::Degrees180 => 2,
                PdfPageRenderRotation::Degrees270 => 3,
            };
            let next = (cur + if clockwise { 1 } else { 3 }) % 4;
            p.set_rotation(match next {
                0 => PdfPageRenderRotation::None,
                1 => PdfPageRenderRotation::Degrees90,
                2 => PdfPageRenderRotation::Degrees180,
                _ => PdfPageRenderRotation::Degrees270,
            });
        }
        self.bump_all();
        Ok(())
    }

    /// Di chuyển các trang `pages` tới vị trí `to` (chỉ số chèn tính trên thứ tự hiện tại).
    /// Trả về chỉ số mới của các trang đã chuyển.
    pub fn move_pages(&mut self, pages: &[usize], to: usize) -> Result<Vec<usize>> {
        let n = self.page_count();
        let mut moving: Vec<usize> = pages.iter().copied().filter(|&i| i < n).collect();
        moving.sort_unstable();
        moving.dedup();
        if moving.is_empty() {
            return Ok(vec![]);
        }
        let rest: Vec<usize> = (0..n).filter(|i| !moving.contains(i)).collect();
        let insert_at = rest.iter().filter(|&&i| i < to).count();
        let mut order = rest[..insert_at].to_vec();
        order.extend(&moving);
        order.extend(&rest[insert_at..]);
        if order.iter().copied().eq(0..n) {
            return Ok(moving);
        }
        let mut newdoc = self.pdfium.create_new_pdf()?;
        for (dst, &src) in order.iter().enumerate() {
            newdoc
                .pages_mut()
                .copy_page_from_document(&self.doc, src as i32, dst as i32)?;
        }
        let old = std::mem::replace(&mut self.doc, newdoc);
        self.push_undo(Undo::Whole {
            backup: old,
            outline: self.outline.clone(),
            marks: self.redact_marks.clone(),
        });
        self.remap_outline(|p| order.iter().position(|&o| o == p));
        self.bump_all();
        Ok((insert_at..insert_at + moving.len()).collect())
    }

    /// Các trang `pages` thành một PDF riêng (dạng byte) – dùng cho chép / cắt trang, tách trang.
    pub fn pages_to_bytes(&self, pages: &[usize]) -> Result<Vec<u8>> {
        let mut nd = self.pdfium.create_new_pdf()?;
        for (k, &i) in pages.iter().enumerate() {
            nd.pages_mut()
                .copy_page_from_document(&self.doc, i as i32, k as i32)?;
        }
        Ok(nd.save_to_bytes()?)
    }

    /// Tách các trang `pages` ra file PDF mới `path`.
    pub fn extract_pages(&self, pages: &[usize], path: &Path) -> Result<()> {
        let bytes = self.pages_to_bytes(pages)?;
        std::fs::write(path, bytes)
            .with_context(|| format!("Không ghi được {}", path.display()))?;
        Ok(())
    }

    /// Chèn các trang của PDF (dạng byte) tại vị trí `at`. `src_pages` None = mọi trang.
    /// Trả về số trang đã chèn.
    pub fn insert_pdf_bytes(
        &mut self,
        bytes: Vec<u8>,
        src_pages: Option<&[usize]>,
        at: usize,
    ) -> Result<usize> {
        let src = self
            .pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| anyhow!("Không đọc được trang: {e}"))?;
        self.begin_whole_edit()?;
        let at = at.min(self.page_count());
        let r = self.insert_from(&src, src_pages, at);
        if let Ok(n) = r {
            self.outline_after_insert(at, n);
        } else {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump_all();
        r
    }

    /// Số trang của một file PDF (không mở vào trình soạn).
    pub fn file_page_count(&self, path: &Path) -> Result<usize> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if ext != "pdf" {
            return Ok(1);
        }
        let d = crate::protect::load_other(self.pdfium, std::fs::read(path)?, path)?;
        Ok(d.pages().len() as usize)
    }

    /// Chèn một số trang (`src_pages`, None = tất cả) của file PDF / ảnh tại `at`.
    pub fn insert_file_pages(
        &mut self,
        path: &Path,
        src_pages: Option<&[usize]>,
        at: usize,
    ) -> Result<usize> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if ext != "pdf" || src_pages.is_none() {
            return self.insert_file(path, at);
        }
        let bytes = std::fs::read(path)?;
        self.insert_pdf_bytes(bytes, src_pages, at)
    }

    fn insert_from(
        &mut self,
        src: &PdfDocument,
        src_pages: Option<&[usize]>,
        at: usize,
    ) -> Result<usize> {
        let n = src.pages().len() as usize;
        let list: Vec<usize> = match src_pages {
            Some(v) => v.iter().copied().filter(|&i| i < n).collect(),
            None => (0..n).collect(),
        };
        for (pos, &i) in (at.min(self.page_count())..).zip(list.iter()) {
            self.doc
                .pages_mut()
                .copy_page_from_document(src, i as i32, pos as i32)?;
        }
        Ok(list.len())
    }

    /// Thay các trang `targets` (theo thứ tự) bằng các trang `src_pages` của file `path`.
    /// Trả về số trang đã thay.
    pub fn replace_pages(
        &mut self,
        targets: &[usize],
        path: &Path,
        src_pages: &[usize],
    ) -> Result<usize> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let tmp_doc;
        let src: &PdfDocument = if ext == "pdf" {
            tmp_doc = crate::protect::load_other(self.pdfium, std::fs::read(path)?, path)?;
            &tmp_doc
        } else {
            // ảnh: tạo PDF một trang
            let mut e = Editor::new_empty(self.pdfium)?;
            e.insert_file(path, 0)?;
            let n = e.page_count();
            if n > 1 {
                e.delete_pages(&(1..n).collect::<Vec<_>>())?;
            }
            tmp_doc = self
                .pdfium
                .load_pdf_from_byte_vec(e.doc.save_to_bytes()?, None)?;
            &tmp_doc
        };
        let sn = src.pages().len() as usize;
        let mut t: Vec<usize> = targets
            .iter()
            .copied()
            .filter(|&i| i < self.page_count())
            .collect();
        t.sort_unstable();
        t.dedup();
        let pairs: Vec<(usize, usize)> = t
            .into_iter()
            .zip(src_pages.iter().copied().filter(|&j| j < sn))
            .collect();
        if pairs.is_empty() {
            return Ok(0);
        }
        self.begin_whole_edit()?;
        let r = (|| -> Result<usize> {
            for &(i, j) in &pairs {
                self.redact_marks.retain(|m| m.page != i);
                self.doc
                    .pages_mut()
                    .copy_page_from_document(src, j as i32, i as i32)?;
                self.doc.pages().get(i as i32 + 1)?.delete()?;
            }
            Ok(pairs.len())
        })();
        self.touch_outline();
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump_all();
        r
    }

    /// Nhân đôi các trang: bản sao đặt ngay sau trang cuối cùng được chọn. Trả về vị trí bản sao đầu.
    pub fn duplicate_pages(&mut self, pages: &[usize]) -> Result<usize> {
        let mut v = pages.to_vec();
        v.sort_unstable();
        v.dedup();
        let at = v.last().map(|p| p + 1).unwrap_or(0);
        let bytes = self.pages_to_bytes(&v)?;
        self.insert_pdf_bytes(bytes, None, at)?;
        Ok(at)
    }

    /// Xoay các trang 180°.
    pub fn rotate_pages_180(&mut self, pages: &[usize]) -> Result<()> {
        self.rotate_pages(pages, true)?;
        // gộp hai lần xoay thành một bước hoàn tác
        let u = self.undo.pop();
        self.rotate_pages(pages, true)?;
        if let Some(u) = u {
            self.undo.pop();
            self.undo.push(u);
        }
        Ok(())
    }

    /// Xuất các trang thành ảnh PNG / JPEG vào thư mục `dir` (tên: <base>_<số trang>.png).
    pub fn export_page_images(
        &self,
        pages: &[usize],
        dir: &Path,
        base: &str,
        dpi: f32,
        jpeg: bool,
    ) -> Result<usize> {
        let mut n = 0;
        for &i in pages {
            let g = self.geom(i)?;
            let w = (g.disp_w * dpi / 72.0).round().max(16.0) as u32;
            let img = self.render(i, w)?;
            let path = dir.join(format!(
                "{base}_{:03}.{}",
                i + 1,
                if jpeg { "jpg" } else { "png" }
            ));
            if jpeg {
                image::DynamicImage::ImageRgba8(img)
                    .to_rgb8()
                    .save_with_format(&path, image::ImageFormat::Jpeg)?;
            } else {
                img.save(&path)?;
            }
            n += 1;
        }
        Ok(n)
    }

    /// Chèn file PDF hoặc ảnh tại vị trí `at`. Trả về số trang đã chèn.
    pub fn insert_file(&mut self, path: &Path, at: usize) -> Result<usize> {
        self.begin_whole_edit()?;
        let at = at.min(self.page_count());
        let r = self.insert_file_raw(path, at);
        if let Ok(n) = r {
            self.outline_after_insert(at, n);
        } else {
            // hoàn tác phần dở dang
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump_all();
        r
    }

    fn insert_file_raw(&mut self, path: &Path, at: usize) -> Result<usize> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let at = at.min(self.page_count());
        if ext == "pdf" {
            let bytes = std::fs::read(path)?;
            let src = crate::protect::load_other(self.pdfium, bytes, path)?;
            let n = src.pages().len();
            if n == 0 {
                return Ok(0);
            }
            self.doc
                .pages_mut()
                .copy_page_range_from_document(&src, 0..=n - 1, at as i32)?;
            Ok(n as usize)
        } else {
            self.insert_image_file_raw(path, at)
        }
    }

    /// Ảnh -> trang mới. Trang có kích thước bằng ảnh thu vừa khổ A4 (đứng hoặc ngang).
    /// JPEG được nhúng nguyên bản (không nén lại). TIFF nhiều trang: chỉ lấy trang đầu.
    fn insert_image_file_raw(&mut self, path: &Path, at: usize) -> Result<usize> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let img =
            image::open(path).with_context(|| format!("Không đọc được ảnh {}", path.display()))?;
        let (w, h) = img.dimensions();
        let (aw, ah) = if w > h {
            (842.0, 595.0)
        } else {
            (595.0, 842.0)
        };
        let s = (aw / w as f32).min(ah / h as f32);
        let (pw, ph) = (w as f32 * s, h as f32 * s);
        let at = at.min(self.page_count());
        let mut page = self
            .doc
            .pages_mut()
            .create_page_at_index(PdfPagePaperSize::Custom(pts(pw), pts(ph)), at as i32)?;
        let mut obj = if ext == "jpg" || ext == "jpeg" {
            PdfPageImageObject::new_from_jpeg_file(&self.doc, path)?
        } else if img.color().has_alpha() {
            PdfPageImageObject::new(&self.doc, &img)?
        } else {
            jpeg_image_object(&self.doc, &img.to_rgb8(), 90)?
        };
        obj.transform(pw, 0.0, 0.0, ph, 0.0, 0.0)?;
        page.objects_mut().add_image_object(obj)?;
        Ok(1)
    }

    // ------------------------------------------------------------------ lưu

    /// Byte PDF của tài liệu, kèm mục lục hiện tại. `false` = không ghi được mục lục đã đổi (tài liệu
    /// có mật khẩu, cấu trúc hỏng); phần còn lại vẫn đủ.
    pub(crate) fn to_bytes(&self) -> Result<(Vec<u8>, bool)> {
        let bytes = self.doc.save_to_bytes()?;
        if !self.outline_stale {
            return Ok((bytes, true));
        }
        Ok(match self.with_outline(&bytes) {
            Ok(b) => (b, true),
            Err(_) => (bytes, false),
        })
    }

    /// Lưu ra file. Trả về `false` nếu mọi thứ đã lưu trừ mục lục (xem `to_bytes`).
    pub fn save(&mut self, path: Option<&Path>) -> Result<bool> {
        let target = match path {
            Some(p) => p.to_path_buf(),
            None => self
                .path
                .clone()
                .ok_or_else(|| anyhow!("Chưa có đường dẫn lưu"))?,
        };
        // ghi ra file tạm rồi đổi tên, tránh hỏng file nếu lỗi giữa chừng
        let tmp = target.with_extension("pdf.tmp");
        let mut outline_ok = true;
        if self.outline_stale {
            let (bytes, ok) = self.to_bytes()?;
            outline_ok = ok;
            std::fs::write(&tmp, bytes)?;
        } else {
            self.doc.save_to_file(&tmp)?;
        }
        std::fs::rename(&tmp, &target)?;
        self.path = Some(target);
        self.dirty = false;
        Ok(outline_ok)
    }
}

/// Thứ tự vẽ đối tượng.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZOrder {
    Front,
    Forward,
    Backward,
    Back,
}

/// Tạo đối tượng ảnh JPEG xám.
fn jpeg_luma_object(
    doc: &Doc,
    img: &image::GrayImage,
    quality: u8,
) -> Result<PdfPageImageObject<'static>> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
    img.write_with_encoder(enc)?;
    buf.set_position(0);
    Ok(PdfPageImageObject::new_from_jpeg_reader(doc, buf)?)
}

/// Tạo đối tượng ảnh JPEG (nén) từ ảnh RGB.
fn jpeg_image_object(
    doc: &Doc,
    img: &image::RgbImage,
    quality: u8,
) -> Result<PdfPageImageObject<'static>> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
    img.write_with_encoder(enc)?;
    buf.set_position(0);
    Ok(PdfPageImageObject::new_from_jpeg_reader(doc, buf)?)
}

/// Tô các điểm ảnh của `raw` nằm trong `region`. `m` là ma trận ảnh (ô đơn vị -> trang).
/// Trả về None nếu không có điểm nào bị đổi.
pub fn erase_in_image(
    raw: &DynamicImage,
    m: &Affine,
    region: &Region,
    fill: [u8; 3],
) -> Option<DynamicImage> {
    let (w, h) = raw.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let inv = m.invert();
    // khung vùng chọn -> toạ độ đơn vị -> pixel
    let ub = region.bbox().transform(&inv);
    let px0 = ((ub.x0 * w as f32).floor().max(0.0)) as u32;
    let px1 = ((ub.x1 * w as f32).ceil().min(w as f32)) as u32;
    let py0 = (((1.0 - ub.y1) * h as f32).floor().max(0.0)) as u32;
    let py1 = (((1.0 - ub.y0) * h as f32).ceil().min(h as f32)) as u32;
    if px1 <= px0 || py1 <= py0 {
        return None;
    }
    let mut changed = false;
    let test = |px: u32, py: u32| -> bool {
        let u = (px as f32 + 0.5) / w as f32;
        let v = 1.0 - (py as f32 + 0.5) / h as f32;
        let (x, y) = m.apply(u, v);
        region.contains(x, y)
    };
    let gray = ((fill[0] as u32 * 299 + fill[1] as u32 * 587 + fill[2] as u32 * 114) / 1000) as u8;
    let mut out = raw.clone();
    match &mut out {
        DynamicImage::ImageLuma8(b) => {
            for py in py0..py1 {
                for px in px0..px1 {
                    if test(px, py) {
                        b.put_pixel(px, py, image::Luma([gray]));
                        changed = true;
                    }
                }
            }
        }
        DynamicImage::ImageRgb8(b) => {
            for py in py0..py1 {
                for px in px0..px1 {
                    if test(px, py) {
                        b.put_pixel(px, py, image::Rgb(fill));
                        changed = true;
                    }
                }
            }
        }
        other => {
            let mut b = other.to_rgba8();
            for py in py0..py1 {
                for px in px0..px1 {
                    if test(px, py) {
                        let a = b.get_pixel(px, py)[3];
                        b.put_pixel(px, py, Rgba([fill[0], fill[1], fill[2], a]));
                        changed = true;
                    }
                }
            }
            *other = DynamicImage::ImageRgba8(b);
        }
    }
    changed.then_some(out)
}
