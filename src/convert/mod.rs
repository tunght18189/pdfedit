//! Chuyển đổi PDF sang định dạng khác (WO-8): TXT, Markdown, Word (DOCX), ảnh PNG/JPG.
//!
//! Luồng: `extract::extract_page` (luồng chính, đọc `Editor` đang mở) → `RawPage` (dữ liệu thuần)
//! → `Converter::push` (luồng nền: dàn trang thành IR bằng `layout`, ghi ảnh ngay) →
//! `Converter::finish` (bước cả tài liệu: tiêu đề, header/footer; ghi file).
//! Không sửa file PDF gốc, không ghi nội dung trang ra log, không gửi dữ liệu ra ngoài.

pub mod extract;
pub mod ir;
pub mod layout;
#[cfg(test)]
mod regression;
pub mod scan;
pub mod tables;
#[cfg(test)]
pub(crate) mod testpdf;
pub mod writers;

pub use extract::{ExtractOptions, RawPage, extract_page};
pub use ir::{Block, Document, Page};

use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use writers::image::{ImageKind, ImageOptions};
use writers::md::MdOptions;
use writers::txt::TxtOptions;

/// Định dạng đích.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Docx,
    Xlsx,
    Txt,
    Markdown,
    Png,
    Jpeg,
}

impl Format {
    pub const ALL: [Format; 6] = [
        Format::Docx,
        Format::Xlsx,
        Format::Txt,
        Format::Markdown,
        Format::Png,
        Format::Jpeg,
    ];

    pub fn ext(self) -> &'static str {
        match self {
            Format::Docx => "docx",
            Format::Xlsx => "xlsx",
            Format::Txt => "txt",
            Format::Markdown => "md",
            Format::Png => "png",
            Format::Jpeg => "jpg",
        }
    }
    /// Mỗi trang một file ảnh (đích là thư mục), ngược lại một file.
    pub fn is_image(self) -> bool {
        matches!(self, Format::Png | Format::Jpeg)
    }
    /// Có giữ ảnh nhúng trong trang không.
    fn keeps_images(self) -> bool {
        matches!(self, Format::Docx | Format::Markdown)
    }
}

pub const MIN_DPI: u32 = 36;
/// độ phân giải render trang scan để OCR khi chuyển đổi
pub const OCR_DPI: f32 = 300.0;
pub const MAX_DPI: u32 = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub format: Format,
    /// độ phân giải ảnh (PNG/JPG)
    pub dpi: u32,
    /// chất lượng JPEG 1..=100
    pub jpeg_quality: u8,
    /// đánh dấu ngắt trang (TXT: form feed, MD: `---`, DOCX: ngắt trang)
    pub page_breaks: bool,
    /// giữ xuống dòng như trên trang (TXT, MD)
    pub keep_line_breaks: bool,
    /// dò bảng
    pub tables: bool,
    /// bỏ số trang, header/footer lặp lại
    pub drop_headers: bool,
    /// XLSX: gộp mọi trang vào một sheet (nối bảng nhiều trang)
    pub one_sheet: bool,
    /// trang scan chưa có lớp chữ: nhận dạng chữ (OCR) khi chuyển đổi
    pub ocr: bool,
    /// XLSX: tên sheet theo trang ("Trang" → "Trang 1") và tên sheet gộp
    pub sheet_prefix: &'static str,
    pub sheet_all: &'static str,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: Format::Docx,
            dpi: 150,
            jpeg_quality: 90,
            page_breaks: true,
            keep_line_breaks: false,
            tables: true,
            drop_headers: true,
            one_sheet: false,
            ocr: true,
            sheet_prefix: "Trang",
            sheet_all: "Dữ liệu",
        }
    }
}

impl Options {
    /// Cần trích gì từ PDFium cho định dạng này.
    pub fn extract_options(&self) -> ExtractOptions {
        let image = self.format.is_image();
        ExtractOptions {
            text: !image,
            images: self.format.keeps_images(),
            render_dpi: image.then_some(self.dpi.clamp(MIN_DPI, MAX_DPI) as f32),
            ocr_dpi: (!image && self.ocr).then_some(OCR_DPI),
        }
    }
    pub fn image_options(&self) -> ImageOptions {
        let kind = if self.format == Format::Jpeg {
            ImageKind::Jpeg {
                quality: self.jpeg_quality.clamp(1, 100),
            }
        } else {
            ImageKind::Png
        };
        ImageOptions {
            kind,
            dpi: self.dpi.clamp(MIN_DPI, MAX_DPI),
        }
    }
    fn layout_options(&self) -> layout::LayoutOptions {
        layout::LayoutOptions {
            drop_page_numbers: self.drop_headers,
            tables: self.tables,
            images: self.format.keeps_images(),
        }
    }
}

/// Nơi ghi kết quả.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// một file (TXT/MD/DOCX)
    File(PathBuf),
    /// thư mục + tên gốc cho ảnh từng trang (`<base>_NNN.png`)
    Dir { dir: PathBuf, base: String },
}

/// Kết quả một lần chuyển đổi.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub pages: usize,
    pub files: Vec<PathBuf>,
    /// trang scan chưa có lớp chữ (0-based): cần OCR
    pub needs_ocr: Vec<usize>,
    /// trang đã nhận dạng chữ bằng OCR khi chuyển đổi
    pub ocr_pages: Vec<usize>,
    pub tables: usize,
    /// lỗi không chặn việc chuyển đổi (ví dụ OCR một trang lỗi)
    pub warnings: Vec<String>,
    /// số dòng OCR được AI sửa (WO-8e, chỉ khi người dùng bật)
    pub ai_fixed: usize,
}

/// "1-3, 5" → [0, 1, 2, 4] (bỏ trùng, bỏ số ngoài 1..=n, giữ thứ tự người dùng nhập).
pub fn parse_pages(s: &str, n: usize) -> Vec<usize> {
    let mut v = vec![];
    for part in s.split([',', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (
                a.trim().parse::<usize>().ok(),
                b.trim().parse::<usize>().ok(),
            ),
            None => (part.parse().ok(), part.parse().ok()),
        };
        if let (Some(a), Some(b)) = (a, b) {
            for p in a.min(b)..=a.max(b).min(n) {
                if p >= 1 && !v.contains(&(p - 1)) {
                    v.push(p - 1);
                }
            }
        }
    }
    v
}

/// Đường dẫn đã chuẩn hoá để so sánh (file đích có thể chưa tồn tại).
fn norm_path(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    match (p.parent(), p.file_name()) {
        (Some(d), Some(f)) => d
            .canonicalize()
            .map(|d| d.join(f))
            .unwrap_or_else(|_| p.to_path_buf()),
        _ => p.to_path_buf(),
    }
}

/// Hai đường dẫn cùng chỉ một file (Windows: không phân biệt hoa thường).
pub fn same_path(a: &Path, b: &Path) -> bool {
    let (a, b) = (norm_path(a), norm_path(b));
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// Ghi file qua file tạm rồi đổi tên: không để lại file dở dang khi lỗi.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).with_context(|| format!("Không ghi được {}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        bail!("Không ghi được {}: {e}", path.display());
    }
    Ok(())
}

/// (tên font PDF, đậm, nghiêng, có chân, đơn cách)
type FontKey = (String, bool, bool, bool, bool);

/// Tên font máy cho một đoạn chữ (qua `fontmatch`), nhớ đệm theo tên font PDF + kiểu.
pub fn font_family(s: &ir::Span) -> String {
    static CACHE: Mutex<Option<HashMap<FontKey, String>>> = Mutex::new(None);
    let key = (s.font.clone(), s.bold, s.italic, s.serif, s.fixed);
    if let Ok(g) = CACHE.lock()
        && let Some(f) = g.as_ref().and_then(|m| m.get(&key))
    {
        return f.clone();
    }
    let fallback = if s.fixed {
        "Courier New"
    } else if s.serif || s.font.is_empty() {
        "Times New Roman"
    } else {
        "Arial"
    };
    let fam = if s.font.is_empty() {
        fallback.to_string()
    } else {
        let installed = crate::fontmatch::find(&crate::fontmatch::FontQuery {
            pdf_name: s.font.clone(),
            bold: s.bold,
            italic: s.italic,
            serif: s.serif,
            fixed: s.fixed,
        })
        .map(|(_, f)| f);
        let named = family_from_pdf_name(&s.font);
        // `find` có thể trả font "cùng loại" khi máy không cài đúng font: khi đó giữ tên gốc
        let same = |a: &str, b: &str| {
            let (a, b) = (
                crate::fontmatch::normalize(a),
                crate::fontmatch::normalize(b),
            );
            a.len() >= 3 && b.len() >= 3 && (a.starts_with(&b) || b.starts_with(&a))
        };
        match (installed, named) {
            (Some(i), Some(n)) if !same(&i, &n) => Some(n),
            (i, n) => i.or(n),
        }
        .unwrap_or_else(|| fallback.to_string())
    };
    if let Ok(mut g) = CACHE.lock() {
        g.get_or_insert_with(HashMap::new).insert(key, fam.clone());
    }
    fam
}

/// Tên họ font đọc được từ tên font PDF khi máy không cài font đó: Word sẽ dùng đúng font nếu máy
/// người nhận có, ngược lại tự thay thế. "ABCDEF+TimesNewRomanPS-BoldMT" → "Times New Roman".
/// Tên vô nghĩa (F1, T3, …) → `None`.
pub fn family_from_pdf_name(name: &str) -> Option<String> {
    let (fam, _) = crate::fontmatch::split_pdf_name(name);
    let mut f = fam.trim().to_string();
    for suf in ["PSMT", "MT", "PS"] {
        if f.len() > suf.len() + 2 && f.ends_with(suf) {
            f.truncate(f.len() - suf.len());
        }
    }
    match f.to_ascii_lowercase().as_str() {
        "helvetica" | "arialmt" => return Some("Arial".into()),
        "times" | "timesroman" | "times-roman" => return Some("Times New Roman".into()),
        "courier" => return Some("Courier New".into()),
        _ => {}
    }
    let letters = f.chars().filter(char::is_ascii_alphabetic).count();
    if letters < 3
        || !f.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        || f.chars().filter(char::is_ascii_digit).count() * 2 > letters
    {
        return None;
    }
    if f.contains(' ') {
        return Some(f);
    }
    // CamelCase → có dấu cách ("SegoeUI" → "Segoe UI")
    let cs: Vec<char> = f.chars().collect();
    let mut out = String::new();
    for (i, &c) in cs.iter().enumerate() {
        if i > 0
            && c.is_ascii_uppercase()
            && (cs[i - 1].is_ascii_lowercase()
                || (cs[i - 1].is_ascii_uppercase()
                    && cs.get(i + 1).is_some_and(|n| n.is_ascii_lowercase())))
        {
            out.push(' ');
        }
        out.push(if c == '_' { ' ' } else { c });
    }
    Some(out)
}

/// Bộ chuyển đổi chạy trên luồng nền: nhận từng trang thô, ghi kết quả.
pub struct Converter {
    opt: Options,
    out: Output,
    source: Option<PathBuf>,
    doc: Document,
    summary: Summary,
    ocr: Option<Recognizer>,
    ai: Option<AiFix>,
}

/// AI sửa chữ OCR của trang scan (WO-8e, mặc định tắt). Đi qua `ai::tasks::fix_ocr`: chỉ nhận
/// dòng sửa gần giống dòng gốc (bỏ dấu), tránh AI bịa chữ. Lỗi AI không làm hỏng việc chuyển đổi:
/// báo một lần rồi tiếp tục bằng kết quả OCR thường.
struct AiFix {
    cfg: crate::ai::AiConfig,
    ep: Option<crate::ai::Endpoint>,
    dead: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Bộ nhận dạng chữ cho ảnh trang: (tên để báo lỗi, hàm nhận dạng).
type Recognizer = (
    String,
    Box<dyn Fn(&image::RgbaImage) -> Result<crate::ocr::OcrResult> + Send>,
);

impl Converter {
    /// Bộ OCR cho trang scan chưa có lớp chữ (chỉ dùng khi `Options::ocr`).
    pub fn set_ocr(&mut self, engine: crate::ocr::OcrEngine, lang: String) {
        let name = engine.name();
        self.ocr = Some((
            name,
            Box::new(move |img| crate::ocr::recognize(&engine, img, &lang)),
        ));
    }

    /// Bật AI sửa chữ OCR (người dùng đã đồng ý gửi nội dung trang tới nguồn AI này).
    pub fn set_ai(
        &mut self,
        cfg: crate::ai::AiConfig,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        self.ai = Some(AiFix {
            cfg,
            ep: None,
            dead: false,
            cancel,
        });
    }

    /// AI soát các dòng OCR (kèm ảnh trang nếu nguồn đọc được ảnh), rồi đọc từ ảnh các ô bảng có
    /// mực mà bộ OCR không đọc ra (`unread`, khung vùng mực theo điểm ảnh `img`).
    fn ai_fix(
        &mut self,
        page: usize,
        img: &image::RgbaImage,
        res: &mut crate::ocr::OcrResult,
        unread: &[[f32; 4]],
    ) {
        let Some(ai) = self.ai.as_mut() else { return };
        if ai.dead || res.lines.is_empty() || ai.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if ai.ep.is_none() {
            match ai.cfg.endpoint(ai.cfg.vision()) {
                Ok(e) => ai.ep = Some(e),
                Err(e) => {
                    ai.dead = true;
                    self.summary.warnings.push(format!("AI: {e:#}"));
                    return;
                }
            }
        }
        let Some(ep) = &ai.ep else { return };
        let side = crate::ai::tasks::page_image_side(ai.cfg.provider);
        let cancel = ai.cancel.clone();
        let c2 = cancel.clone();
        let fixed = crate::ai::tasks::fix_ocr(ep, res, Some(img), side, &move || {
            c2.load(std::sync::atomic::Ordering::Relaxed)
        })
        .and_then(|n| {
            if unread.is_empty() || cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(n);
            }
            let got = crate::ai::tasks::read_cells(ep, img, unread)?;
            let mut added = 0;
            for (b, t) in unread.iter().zip(got) {
                let Some(t) = t else { continue };
                let mut words = vec![crate::ocr::OcrWord {
                    text: t.clone(),
                    bbox: *b,
                    conf: -1.0,
                }];
                crate::ai::tasks::set_line_text(&mut words, &t);
                res.lines.push(crate::ocr::OcrLine {
                    bbox: *b,
                    baseline: b[3],
                    size: b[3] - b[1],
                    words,
                });
                added += 1;
            }
            Ok(n + added)
        });
        match fixed {
            Ok(n) => self.summary.ai_fixed += n,
            Err(e) => {
                ai.dead = true;
                self.summary
                    .warnings
                    .push(format!("AI ({} {}): {e:#}", "trang", page + 1));
            }
        }
    }

    #[cfg(test)]
    fn set_recognizer(
        &mut self,
        f: impl Fn(&image::RgbaImage) -> Result<crate::ocr::OcrResult> + Send + 'static,
    ) {
        self.ocr = Some(("test".into(), Box::new(f)));
    }

    /// OCR ảnh trang scan (nếu có) → từ và đường kẻ bảng trong `raw`.
    fn ocr_page(&mut self, raw: &mut RawPage) {
        let Some(img) = raw.ocr_image.take() else {
            return;
        };
        // lấy tạm bộ OCR ra để còn gọi được `self.ai_fix` (mượn `self` khả biến)
        let Some(ocr) = self.ocr.take() else { return };
        let (name, rec) = (&ocr.0, &ocr.1);
        let k = raw.width / img.width().max(1) as f32;
        match rec(&img) {
            Ok(mut res) => {
                let words = scan::words_from_ocr(&res, k);
                let mut unread = vec![];
                if self.opt.tables && !words.is_empty() {
                    raw.segs.extend(scan::rules_from_image(&img, k));
                    // chữ đọc lại trong ô bảng trống gộp vào kết quả trang để cùng qua bước AI
                    let cell = |im: &image::RgbaImage| rec(im).ok();
                    let cells = scan::ocr_empty_cells(&img, k, &raw.segs, &words, &cell);
                    res.lines.extend(cells.lines);
                    unread = cells.unread;
                }
                self.ai_fix(raw.index, &img, &mut res, &unread);
                raw.words = scan::words_from_ocr(&res, k);
            }
            Err(e) => self
                .summary
                .warnings
                .push(format!("OCR {} {}: {e:#}", raw.index + 1, name)),
        }
        self.ocr = Some(ocr);
    }

    /// `source`: file PDF gốc (để chắc chắn không ghi đè lên nó).
    pub fn new(opt: Options, out: Output, source: Option<&Path>) -> Result<Self> {
        match (&out, opt.format.is_image()) {
            (Output::File(_), true) => bail!("Xuất ảnh cần chọn thư mục"),
            (Output::Dir { .. }, false) => {
                bail!("Xuất {} cần chọn file", opt.format.ext().to_uppercase())
            }
            (Output::File(p), false) if source.is_some_and(|s| same_path(p, s)) => {
                bail!("Không được ghi đè lên file PDF gốc")
            }
            (Output::Dir { dir, .. }, true) if !dir.is_dir() => {
                bail!("Thư mục không tồn tại: {}", dir.display())
            }
            _ => {}
        }
        Ok(Converter {
            opt,
            out,
            source: source.map(Path::to_path_buf),
            doc: Document::default(),
            summary: Summary::default(),
            ocr: None,
            ai: None,
        })
    }

    /// Xử lý một trang: ảnh thì ghi file ngay (giải phóng bộ nhớ), còn lại dàn trang và gom lại
    /// chờ `finish`.
    pub fn push(&mut self, raw: RawPage) -> Result<()> {
        self.summary.pages += 1;
        match &self.out {
            Output::Dir { dir, base } => {
                let page = Page {
                    index: raw.index,
                    raster: raw.raster,
                    ..Default::default()
                };
                let target = dir.join(writers::image::file_name(
                    base,
                    page.index,
                    self.opt.image_options().kind,
                ));
                if self
                    .source
                    .as_deref()
                    .is_some_and(|s| same_path(&target, s))
                {
                    bail!("Không được ghi đè lên file PDF gốc");
                }
                let f = writers::image::write_page(&page, dir, base, &self.opt.image_options())?;
                self.summary.files.push(f);
            }
            Output::File(_) => {
                let mut raw = raw;
                self.ocr_page(&mut raw);
                let mut page = layout::layout_page(raw, &self.opt.layout_options());
                if page.needs_ocr {
                    self.summary.needs_ocr.push(page.index);
                }
                if page.ocr {
                    self.summary.ocr_pages.push(page.index);
                }
                self.summary.tables += page
                    .blocks
                    .iter()
                    .filter(|b| matches!(b, Block::Table(_)))
                    .count();
                page.raster = None;
                self.doc.pages.push(page);
            }
        }
        Ok(())
    }

    /// Ghi file (TXT/MD/DOCX/XLSX). Trả về tóm tắt.
    pub fn finish(mut self) -> Result<Summary> {
        if let Output::File(path) = &self.out {
            if self.opt.drop_headers || self.opt.format != Format::Txt {
                layout::finalize(&mut self.doc, self.opt.drop_headers);
            }
            match self.opt.format {
                Format::Xlsx => {
                    let title = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let opt = writers::xlsx::XlsxOptions {
                        one_sheet: self.opt.one_sheet,
                        sheet_prefix: self.opt.sheet_prefix.into(),
                        all_name: self.opt.sheet_all.into(),
                        title,
                    };
                    write_atomic(path, &writers::xlsx::write(&self.doc, &opt)?)?;
                }
                Format::Docx => {
                    let title = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let bytes = writers::docx::write(
                        &self.doc,
                        &writers::docx::DocxOptions {
                            page_breaks: self.opt.page_breaks,
                            title,
                        },
                        &font_family,
                    )?;
                    write_atomic(path, &bytes)?;
                }
                Format::Markdown => {
                    let stem = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "document".into());
                    let dir_name = format!("{stem}_images");
                    let md = MdOptions {
                        page_breaks: self.opt.page_breaks,
                        keep_line_breaks: self.opt.keep_line_breaks,
                        image_dir: Some(dir_name.clone()),
                    };
                    let (text, images) = writers::md::write_with_images(&self.doc, &md);
                    if !images.is_empty() {
                        let dir = path.parent().unwrap_or(Path::new(".")).join(&dir_name);
                        std::fs::create_dir_all(&dir)
                            .with_context(|| format!("Không tạo được {}", dir.display()))?;
                        for (name, bytes) in &images {
                            let f = dir.join(name);
                            std::fs::write(&f, bytes)
                                .with_context(|| format!("Không ghi được {}", f.display()))?;
                        }
                        self.summary.files.push(dir);
                    }
                    write_atomic(path, text.as_bytes())?;
                }
                _ => {
                    let text = render_text(&self.doc, &self.opt)?;
                    write_atomic(path, text.as_bytes())?;
                }
            }
            self.summary.files.insert(0, path.clone());
        }
        Ok(self.summary)
    }
}

/// Chữ của cả tài liệu theo định dạng TXT / Markdown (Markdown không kèm ảnh).
pub fn render_text(doc: &Document, opt: &Options) -> Result<String> {
    Ok(match opt.format {
        Format::Txt => writers::txt::write(
            doc,
            &TxtOptions {
                page_breaks: opt.page_breaks,
                keep_line_breaks: opt.keep_line_breaks,
            },
        ),
        Format::Markdown => writers::md::write(
            doc,
            &MdOptions {
                page_breaks: opt.page_breaks,
                keep_line_breaks: opt.keep_line_breaks,
                image_dir: None,
            },
        ),
        f => bail!("{} không phải định dạng chữ", f.ext()),
    })
}

#[cfg(test)]
mod tests {
    use super::extract::RawWord;
    use super::ir::BBox;
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "pdfedit-convert-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("tạo thư mục tạm");
        d
    }

    fn raw_text(index: usize, text: &str) -> RawPage {
        RawPage {
            index,
            width: 600.0,
            height: 800.0,
            words: text
                .split(' ')
                .enumerate()
                .map(|(i, w)| RawWord {
                    text: w.into(),
                    bbox: BBox::new(50.0 + i as f32 * 60.0, 50.0, 100.0 + i as f32 * 60.0, 62.0),
                    size: 12.0,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn parse_pages_handles_ranges_order_and_bounds() {
        assert_eq!(parse_pages("1-3, 5", 10), vec![0, 1, 2, 4]);
        assert_eq!(parse_pages("5;2;2", 10), vec![4, 1]);
        assert_eq!(parse_pages("3-1", 10), vec![0, 1, 2]);
        assert_eq!(parse_pages("0, 8-99, x", 9), vec![7, 8]);
        assert!(parse_pages("", 3).is_empty());
    }

    #[test]
    fn extract_options_follow_format() {
        let mut o = Options::default();
        assert_eq!(
            o.extract_options(),
            ExtractOptions {
                text: true,
                images: true,
                render_dpi: None,
                ocr_dpi: Some(OCR_DPI)
            }
        );
        o.format = Format::Jpeg;
        o.dpi = 5000;
        assert_eq!(
            o.extract_options(),
            ExtractOptions {
                text: false,
                images: false,
                render_dpi: Some(MAX_DPI as f32),
                ocr_dpi: None
            }
        );
        assert_eq!(o.image_options().kind, ImageKind::Jpeg { quality: 90 });
    }

    #[test]
    fn text_conversion_writes_file_in_page_order() {
        let d = tmp_dir("txt");
        let out = d.join("ket-qua.txt");
        let mut c = Converter::new(
            Options {
                format: Format::Txt,
                page_breaks: false,
                ..Default::default()
            },
            Output::File(out.clone()),
            None,
        )
        .expect("tạo");
        c.push(raw_text(0, "Trang một")).expect("trang 1");
        c.push(RawPage {
            index: 1,
            scan: true,
            ..Default::default()
        })
        .expect("trang 2");
        c.push(raw_text(2, "Trang ba")).expect("trang 3");
        let s = c.finish().expect("ghi");
        assert_eq!(s.pages, 3);
        assert_eq!(s.needs_ocr, vec![1]);
        assert_eq!(s.files, vec![out.clone()]);
        assert_eq!(
            std::fs::read_to_string(&out).expect("đọc"),
            "Trang một\n\n\n\nTrang ba\n"
        );
        assert!(!d.join("ket-qua.txt.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn image_conversion_writes_one_file_per_page() {
        let d = tmp_dir("png");
        let opt = Options {
            format: Format::Png,
            ..Default::default()
        };
        let mut c = Converter::new(
            opt,
            Output::Dir {
                dir: d.clone(),
                base: "tl".into(),
            },
            None,
        )
        .expect("tạo");
        for i in [2usize, 0] {
            c.push(RawPage {
                index: i,
                raster: Some(image::RgbaImage::from_pixel(
                    8,
                    8,
                    image::Rgba([255, 255, 255, 255]),
                )),
                ..Default::default()
            })
            .expect("trang");
        }
        let s = c.finish().expect("xong");
        assert_eq!(s.files, vec![d.join("tl_003.png"), d.join("tl_001.png")]);
        assert!(s.files.iter().all(|f| f.is_file()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_to_overwrite_source_and_wrong_targets() {
        let d = tmp_dir("guard");
        let src = d.join("goc.pdf");
        std::fs::write(&src, b"%PDF-1.7").expect("ghi");
        let md = Options {
            format: Format::Markdown,
            ..Default::default()
        };
        assert!(Converter::new(md, Output::File(src.clone()), Some(&src)).is_err());
        assert!(
            Converter::new(
                md,
                Output::Dir {
                    dir: d.clone(),
                    base: "x".into()
                },
                Some(&src)
            )
            .is_err()
        );
        let png = Options {
            format: Format::Png,
            ..Default::default()
        };
        assert!(Converter::new(png, Output::File(d.join("a.png")), Some(&src)).is_err());
        assert!(
            Converter::new(
                png,
                Output::Dir {
                    dir: d.join("khong-co"),
                    base: "x".into()
                },
                Some(&src)
            )
            .is_err()
        );
        assert!(Converter::new(md, Output::File(d.join("a.md")), Some(&src)).is_ok());
        assert_eq!(std::fs::read(&src).expect("đọc"), b"%PDF-1.7");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn scanned_page_is_ocred_into_paragraphs_and_tables() {
        use crate::ocr::{OcrLine, OcrResult, OcrWord};
        // ảnh trang 600x800 px cho trang 300x400 pt (k = 0.5), có lưới bảng 2x2
        let mut img = image::RgbaImage::from_pixel(600, 800, image::Rgba([255, 255, 255, 255]));
        for y in [400u32, 440, 480] {
            for x in 100..500 {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        for x in [100u32, 300, 499] {
            for y in 400..481 {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        let line = |t: &[(&str, f32, f32)], y: f32| OcrLine {
            bbox: [0.0, y, 600.0, y + 24.0],
            baseline: y + 20.0,
            size: 24.0,
            words: t
                .iter()
                .map(|(s, x0, x1)| OcrWord {
                    text: (*s).into(),
                    bbox: [*x0, y, *x1, y + 24.0],
                    conf: 90.0,
                })
                .collect(),
        };
        let res = OcrResult {
            width: 600,
            height: 800,
            lines: vec![
                line(&[("Xin", 100.0, 160.0), ("chào", 175.0, 260.0)], 100.0),
                line(&[("Tên", 110.0, 170.0), ("Giá", 310.0, 370.0)], 408.0),
                line(&[("Táo", 110.0, 170.0), ("5", 470.0, 490.0)], 448.0),
            ],
        };
        let d = tmp_dir("ocr");
        let out = d.join("scan.md");
        let opt = Options {
            format: Format::Markdown,
            ..Default::default()
        };
        let mut c = Converter::new(opt, Output::File(out.clone()), None).expect("tạo");
        c.set_recognizer(move |_| Ok(res.clone()));
        // AI bật nhưng không dùng được: báo một cảnh báo, vẫn ra kết quả OCR như thường
        c.set_ai(crate::ai::AiConfig::default(), Default::default());
        let raw = RawPage {
            index: 0,
            width: 300.0,
            height: 400.0,
            scan: true,
            ocr_image: Some(img),
            images: vec![extract::RawImage {
                bbox: BBox::new(0.0, 0.0, 300.0, 400.0),
                data: None,
            }],
            ..Default::default()
        };
        c.push(raw).expect("trang");
        let s = c.finish().expect("ghi");
        assert_eq!(
            (s.ocr_pages.clone(), s.needs_ocr.clone(), s.tables),
            (vec![0], vec![], 1),
            "{s:?}"
        );
        assert_eq!((s.ai_fixed, s.warnings.len()), (0, 1), "{:?}", s.warnings);
        let md = std::fs::read_to_string(&out).expect("đọc");
        assert!(
            md.starts_with("Xin chào\n\n| Tên | Giá |\n| --- | ---: |\n| Táo | 5 |"),
            "{md}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn font_family_names_from_pdf() {
        assert_eq!(
            family_from_pdf_name("ABCDEF+TimesNewRomanPS-BoldMT").as_deref(),
            Some("Times New Roman")
        );
        assert_eq!(
            family_from_pdf_name("BCDEEE+Aptos").as_deref(),
            Some("Aptos")
        );
        assert_eq!(
            family_from_pdf_name("SegoeUI-Bold").as_deref(),
            Some("Segoe UI")
        );
        assert_eq!(
            family_from_pdf_name("Helvetica-Bold").as_deref(),
            Some("Arial")
        );
        assert_eq!(family_from_pdf_name("F1"), None);
        assert_eq!(family_from_pdf_name("T3_0"), None);
    }

    #[test]
    fn same_path_ignores_case_on_windows() {
        let d = tmp_dir("case");
        let a = d.join("Goc.pdf");
        std::fs::write(&a, b"x").expect("ghi");
        assert!(same_path(&a, &d.join("Goc.pdf")));
        assert_eq!(same_path(&a, &d.join("goc.PDF")), cfg!(windows));
        assert!(!same_path(&a, &d.join("khac.pdf")));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Đầu-cuối với PDF thật dựng bằng PDFium: chữ, trang xoay, ảnh render.
    #[test]
    fn real_pdf_text_rotation_and_render() {
        use super::testpdf as t;
        let Some(mut ed) = t::editor(2) else { return };
        t::text(&mut ed, 0, 72.0, 100.0, 12.0, "Invoice number 001");
        t::text(&mut ed, 0, 72.0, 116.0, 12.0, "Second line here");
        t::text(&mut ed, 1, 72.0, 100.0, 12.0, "Rotated page");
        ed.rotate_pages(&[1], true).expect("xoay");
        let opt = ExtractOptions {
            text: true,
            render_dpi: Some(72.0),
            ..Default::default()
        };
        let p0 = extract_page(&ed, 0, &opt).expect("trang 1");
        let p1 = extract_page(&ed, 1, &opt).expect("trang 2");
        assert_eq!(p0.rotation, 0);
        assert_eq!(p1.rotation, 90);
        // chữ đứng dọc trên trang xoay → khung dàn trang quay lại cho chữ nằm ngang
        assert!(
            (p1.width - t::W).abs() < 1.0 && (p1.height - t::H).abs() < 1.0,
            "{} x {}",
            p1.width,
            p1.height
        );
        let landscape = extract_page(
            &ed,
            1,
            &ExtractOptions {
                text: false,
                render_dpi: Some(72.0),
                ..Default::default()
            },
        )
        .expect("ảnh");
        let r1 = landscape.raster.as_ref().expect("ảnh");
        assert_eq!(
            (r1.width(), landscape.width.round()),
            (t::H.round() as u32, t::H.round())
        );
        let r0 = p0.raster.as_ref().expect("ảnh");
        assert_eq!(r0.width(), t::W.round() as u32);
        let lo = layout::LayoutOptions::default();
        let doc = Document {
            pages: vec![layout::layout_page(p0, &lo), layout::layout_page(p1, &lo)],
        };
        let txt = writers::txt::write(
            &doc,
            &TxtOptions {
                page_breaks: false,
                keep_line_breaks: true,
            },
        );
        assert_eq!(
            txt,
            "Invoice number 001\nSecond line here\n\nRotated page\n"
        );
    }

    /// Kiểm tra thủ công với PDF thật: `PDFEDIT_CONVERT_IN=a.pdf PDFEDIT_CONVERT_OUT=thu-muc
    /// cargo test --lib manual_convert -- --ignored`. Ghi `<tên>.docx/.md/.txt` vào thư mục ra.
    #[test]
    #[ignore]
    fn manual_convert() {
        let (Ok(inp), Ok(out)) = (
            std::env::var("PDFEDIT_CONVERT_IN"),
            std::env::var("PDFEDIT_CONVERT_OUT"),
        ) else {
            return;
        };
        let pdfium = crate::engine::init_pdfium().expect("pdfium");
        let is_img = [".png", ".jpg", ".jpeg"]
            .iter()
            .any(|e| inp.to_lowercase().ends_with(e));
        let ed = if is_img {
            crate::engine::Editor::open_image(pdfium, Path::new(&inp))
        } else {
            crate::engine::Editor::open(pdfium, Path::new(&inp))
        }
        .expect("mở");
        let engine = crate::ocr::detect().into_iter().next();
        eprintln!(
            "OCR: {:?}",
            engine.as_ref().map(|e| (e.name(), e.default_lang()))
        );
        let stem = Path::new(&inp)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let png = std::env::var("PDFEDIT_CONVERT_PNG").is_ok();
        let all = [Format::Docx, Format::Xlsx, Format::Markdown, Format::Txt];
        // PDFEDIT_CONVERT_FMT=md,docx: chỉ xuất các định dạng này (bật AI thì mỗi định dạng gọi AI lại)
        let pick = std::env::var("PDFEDIT_CONVERT_FMT").unwrap_or_default();
        let formats: Vec<Format> = if png {
            vec![Format::Png]
        } else if pick.is_empty() {
            all.to_vec()
        } else {
            all.into_iter()
                .filter(|f| pick.split(',').any(|p| p.trim() == f.ext()))
                .collect()
        };
        // PDFEDIT_CONVERT_AI=1: AI sửa chữ OCR theo mục `ai` trong settings.json của PdfEdit
        // (thư mục dữ liệu mặc định); PDFEDIT_CONVERT_AI=<đường dẫn settings.json>: file khác.
        // Không in key ra log.
        let ai_cfg = std::env::var("PDFEDIT_CONVERT_AI").ok().map(|v| {
            let f = if v.ends_with(".json") {
                PathBuf::from(v)
            } else {
                crate::paths::paths().data_dir.join("settings.json")
            };
            let v: serde_json::Value = std::fs::read_to_string(f)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .expect("đọc settings.json");
            let cfg: crate::ai::AiConfig =
                serde_json::from_value(v["ai"].clone()).expect("mục ai trong settings.json");
            assert!(
                cfg.enabled(),
                "AI chưa được cấu hình trong PdfEdit: nguồn {:?}, có key Gemini: {}, có mô hình ngoại tuyến: {}",
                cfg.provider,
                !cfg.gemini_key.trim().is_empty(),
                crate::ai::local::model_path(&cfg).is_some()
            );
            eprintln!("AI: {:?}, đọc ảnh: {}", cfg.provider, cfg.vision());
            cfg
        });
        for f in formats {
            let opt = Options {
                format: f,
                dpi: std::env::var("PDFEDIT_CONVERT_DPI")
                    .ok()
                    .and_then(|d| d.parse().ok())
                    .unwrap_or(60),
                ..Default::default()
            };
            let target = if png {
                Output::Dir {
                    dir: PathBuf::from(&out),
                    base: stem.clone(),
                }
            } else {
                Output::File(Path::new(&out).join(format!("{stem}.{}", f.ext())))
            };
            let mut c = Converter::new(opt, target, Some(Path::new(&inp))).expect("tạo");
            if let Some(e) = &engine {
                c.set_ocr(e.clone(), e.default_lang());
                if let Some(cfg) = &ai_cfg {
                    c.set_ai(cfg.clone(), Default::default());
                }
            }
            for i in 0..ed.page_count() {
                c.push(extract_page(&ed, i, &opt.extract_options()).expect("trích"))
                    .expect("trang");
            }
            let s = c.finish().expect("ghi");
            eprintln!(
                "OCR trang {:?}, AI sửa {} dòng, cảnh báo {:?}",
                s.ocr_pages, s.ai_fixed, s.warnings
            );
            eprintln!(
                "{:?}: {} trang, {} bảng, {:?}",
                f, s.pages, s.tables, s.files
            );
        }
    }
}
