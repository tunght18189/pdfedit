//! Chuyển đổi PDF sang định dạng khác (WO-8). Lát 8a: IR, TXT, Markdown, ảnh PNG/JPG.
//!
//! Luồng: `extract::extract_page` (luồng chính, đọc `Editor` đang mở) → `RawPage` (dữ liệu thuần)
//! → `Converter::push` (luồng nền: dựng IR, ghi ảnh ngay) → `Converter::finish` (ghi file chữ).
//! Không sửa file PDF gốc, không ghi nội dung trang ra log, không gửi dữ liệu ra ngoài.

pub mod extract;
pub mod ir;
#[cfg(test)]
mod testpdf;
pub mod writers;

pub use extract::{ExtractOptions, RawPage, extract_page};
pub use ir::{Block, Document, Page};

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use writers::image::{ImageKind, ImageOptions};
use writers::md::MdOptions;
use writers::txt::TxtOptions;

/// Định dạng đích.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Txt,
    Markdown,
    Png,
    Jpeg,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Txt, Format::Markdown, Format::Png, Format::Jpeg];

    pub fn ext(self) -> &'static str {
        match self {
            Format::Txt => "txt",
            Format::Markdown => "md",
            Format::Png => "png",
            Format::Jpeg => "jpg",
        }
    }
    /// Mỗi trang một file ảnh (đích là thư mục), ngược lại một file chữ.
    pub fn is_image(self) -> bool {
        matches!(self, Format::Png | Format::Jpeg)
    }
}

pub const MIN_DPI: u32 = 36;
pub const MAX_DPI: u32 = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub format: Format,
    /// độ phân giải ảnh (PNG/JPG)
    pub dpi: u32,
    /// chất lượng JPEG 1..=100
    pub jpeg_quality: u8,
    /// đánh dấu ngắt trang (TXT: form feed, MD: `---`)
    pub page_breaks: bool,
    /// giữ xuống dòng như trên trang
    pub keep_line_breaks: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            format: Format::Txt,
            dpi: 150,
            jpeg_quality: 90,
            page_breaks: true,
            keep_line_breaks: true,
        }
    }
}

impl Options {
    /// Cần trích gì từ PDFium cho định dạng này.
    pub fn extract_options(&self) -> ExtractOptions {
        ExtractOptions {
            text: !self.format.is_image(),
            render_dpi: self
                .format
                .is_image()
                .then_some(self.dpi.clamp(MIN_DPI, MAX_DPI) as f32),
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
}

/// Nơi ghi kết quả.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// một file chữ (TXT/MD)
    File(PathBuf),
    /// thư mục + tên gốc cho ảnh từng trang (`<base>_NNN.png`)
    Dir { dir: PathBuf, base: String },
}

/// Kết quả một lần chuyển đổi.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub pages: usize,
    pub files: Vec<PathBuf>,
    /// trang scan chưa có lớp chữ (0-based): cần OCR trước
    pub needs_ocr: Vec<usize>,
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

/// Bộ chuyển đổi chạy trên luồng nền: nhận từng trang thô, ghi kết quả.
pub struct Converter {
    opt: Options,
    out: Output,
    source: Option<PathBuf>,
    doc: Document,
    summary: Summary,
}

impl Converter {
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
        })
    }

    /// Xử lý một trang: ảnh thì ghi file ngay (giải phóng bộ nhớ), chữ thì gom lại chờ `finish`.
    pub fn push(&mut self, raw: RawPage) -> Result<()> {
        let image = self.opt.format.is_image();
        let mut page = extract::build_page(raw, !image);
        self.summary.pages += 1;
        match &self.out {
            Output::Dir { dir, base } => {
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
                if page.needs_ocr {
                    self.summary.needs_ocr.push(page.index);
                }
                page.raster = None;
                self.doc.pages.push(page);
            }
        }
        Ok(())
    }

    /// Ghi file chữ (TXT/MD). Trả về tóm tắt.
    pub fn finish(mut self) -> Result<Summary> {
        if let Output::File(path) = &self.out {
            let text = render_text(&self.doc, &self.opt)?;
            write_atomic(path, text.as_bytes())?;
            self.summary.files.push(path.clone());
        }
        Ok(self.summary)
    }
}

/// Chữ của cả tài liệu theo định dạng TXT / Markdown.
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
            },
        ),
        Format::Png | Format::Jpeg => bail!("{} không phải định dạng chữ", opt.format.ext()),
    })
}

#[cfg(test)]
mod tests {
    use super::extract::RawRun;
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
            runs: vec![RawRun {
                text: text.into(),
                bbox: BBox::new(50.0, 50.0, 300.0, 62.0),
                size: 12.0,
                ..Default::default()
            }],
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
                render_dpi: None
            }
        );
        o.format = Format::Jpeg;
        o.dpi = 5000;
        assert_eq!(
            o.extract_options(),
            ExtractOptions {
                text: false,
                render_dpi: Some(MAX_DPI as f32)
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
        };
        let p0 = extract_page(&ed, 0, &opt).expect("trang 1");
        let p1 = extract_page(&ed, 1, &opt).expect("trang 2");
        assert_eq!(p0.rotation, 0);
        assert_eq!(p1.rotation, 90);
        assert!(
            (p1.width - t::H).abs() < 1.0 && (p1.height - t::W).abs() < 1.0,
            "{} x {}",
            p1.width,
            p1.height
        );
        let r0 = p0.raster.as_ref().expect("ảnh");
        assert_eq!(r0.width(), t::W.round() as u32);
        let doc = Document {
            pages: vec![extract::build_page(p0, true), extract::build_page(p1, true)],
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
}
