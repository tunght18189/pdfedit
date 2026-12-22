//! Nhận dạng chữ (OCR) trên ảnh trang: Tesseract (nếu cài trên máy) hoặc OCR có sẵn của Windows 10/11.
//!
//! Kết quả là các dòng chữ với khung theo điểm ảnh (gốc trên-trái), đường chân chữ và cỡ chữ ước tính.

use anyhow::{Context, Result, anyhow};
use image::RgbaImage;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug)]
pub struct OcrWord {
    pub text: String,
    /// x0, y0, x1, y1 (điểm ảnh, y hướng xuống)
    pub bbox: [f32; 4],
    pub conf: f32,
}

#[derive(Clone, Debug)]
pub struct OcrLine {
    pub bbox: [f32; 4],
    /// đường chân chữ (y, điểm ảnh) tại giữa dòng
    pub baseline: f32,
    /// cỡ chữ ước tính (điểm ảnh)
    pub size: f32,
    pub words: Vec<OcrWord>,
}

impl OcrLine {
    pub fn text(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Clone, Debug, Default)]
pub struct OcrResult {
    pub width: u32,
    pub height: u32,
    pub lines: Vec<OcrLine>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OcrEngine {
    /// Tesseract: đường dẫn tesseract(.exe), các ngôn ngữ đã cài
    Tesseract { exe: PathBuf, langs: Vec<String> },
    /// OCR của Windows (Windows.Media.Ocr): các ngôn ngữ nhận dạng đã cài
    Windows { langs: Vec<String> },
}

impl OcrEngine {
    pub fn name(&self) -> String {
        match self {
            OcrEngine::Tesseract { .. } => "Tesseract".into(),
            OcrEngine::Windows { .. } => "Windows OCR".into(),
        }
    }
    pub fn langs(&self) -> &[String] {
        match self {
            OcrEngine::Tesseract { langs, .. } | OcrEngine::Windows { langs } => langs,
        }
    }
    /// Ngôn ngữ mặc định: tiếng Việt (+ tiếng Anh) nếu có.
    pub fn default_lang(&self) -> String {
        let has = |l: &str| {
            self.langs()
                .iter()
                .any(|x| x == l || x.starts_with(&format!("{l}-")))
        };
        match self {
            OcrEngine::Tesseract { .. } => match (has("vie"), has("eng")) {
                (true, true) => "vie+eng".into(),
                (true, false) => "vie".into(),
                (false, true) => "eng".into(),
                _ => self
                    .langs()
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "eng".into()),
            },
            OcrEngine::Windows { langs } => langs
                .iter()
                .find(|l| l.starts_with("vi"))
                .or_else(|| langs.first())
                .cloned()
                .unwrap_or_default(),
        }
    }
    pub fn has_vietnamese(&self) -> bool {
        self.langs()
            .iter()
            .any(|l| l == "vie" || l.starts_with("vi"))
    }
}

fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Tìm tesseract: cạnh PdfEdit (thư mục "tesseract"), trong PATH, hoặc nơi bộ cài thường đặt.
pub fn find_tesseract() -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "tesseract.exe"
    } else {
        "tesseract"
    };
    let mut cands: Vec<PathBuf> = vec![];
    if let Ok(me) = std::env::current_exe()
        && let Some(d) = me.parent()
    {
        cands.push(d.join("tesseract").join(exe));
        cands.push(d.join("Tesseract-OCR").join(exe));
    }
    if let Some(path) = std::env::var_os("PATH") {
        cands.extend(std::env::split_paths(&path).map(|p| p.join(exe)));
    }
    if cfg!(windows) {
        for v in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(d) = std::env::var_os(v) {
                let d = PathBuf::from(d);
                cands.push(d.join("Tesseract-OCR").join(exe));
                cands.push(d.join("Programs").join("Tesseract-OCR").join(exe));
            }
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

fn tesseract_langs(exe: &Path) -> Vec<String> {
    let Ok(out) = no_window(Command::new(exe).arg("--list-langs")).output() else {
        return vec![];
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    text.lines()
        .skip_while(|l| !l.contains("List of available languages"))
        .skip(1)
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && l != "osd")
        .collect()
}

/// Các bộ OCR dùng được trên máy này.
pub fn detect() -> Vec<OcrEngine> {
    let mut v = vec![];
    if let Some(exe) = find_tesseract() {
        let langs = tesseract_langs(&exe);
        if !langs.is_empty() {
            v.push(OcrEngine::Tesseract { exe, langs });
        }
    }
    #[cfg(windows)]
    if let Ok(langs) = winocr::languages()
        && !langs.is_empty()
    {
        v.push(OcrEngine::Windows { langs });
    }
    v
}

/// Nhận dạng chữ trên ảnh. `lang`: "vie+eng" (Tesseract) hoặc "vi" (Windows).
pub fn recognize(engine: &OcrEngine, img: &RgbaImage, lang: &str) -> Result<OcrResult> {
    match engine {
        OcrEngine::Tesseract { exe, .. } => tesseract(exe, img, lang),
        #[cfg(windows)]
        OcrEngine::Windows { .. } => winocr::recognize(img, lang),
        #[cfg(not(windows))]
        OcrEngine::Windows { .. } => Err(anyhow!("Windows OCR chỉ có trên Windows")),
    }
}

fn tesseract(exe: &Path, img: &RgbaImage, lang: &str) -> Result<OcrResult> {
    let dir = std::env::temp_dir().join(format!("pdfedit-ocr-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let png = dir.join(format!("p{:x}.png", rand_tag()));
    image::DynamicImage::ImageRgba8(img.clone())
        .to_luma8()
        .save(&png)?;
    let out = no_window(
        Command::new(exe)
            .arg(&png)
            .arg("stdout")
            .args(["-l", lang, "--psm", "3", "hocr"]),
    )
    .output()
    .with_context(|| format!("Không chạy được {}", exe.display()))?;
    let _ = std::fs::remove_file(&png);
    if !out.status.success() {
        return Err(anyhow!(
            "Tesseract lỗi: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let hocr = String::from_utf8_lossy(&out.stdout);
    Ok(OcrResult {
        width: img.width(),
        height: img.height(),
        lines: parse_hocr(&hocr),
    })
}

fn rand_tag() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0),
    );
    h.finish()
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    for q in ['\'', '"'] {
        let key = format!("{name}={q}");
        if let Some(i) = tag.find(&key) {
            let rest = &tag[i + key.len()..];
            return rest.find(q).map(|j| &rest[..j]);
        }
    }
    None
}

/// Đọc một mục trong thuộc tính title của hOCR, ví dụ "bbox 1 2 3 4".
fn title_nums(title: &str, key: &str) -> Option<Vec<f32>> {
    title
        .split(';')
        .map(str::trim)
        .find(|p| p.starts_with(key) && p[key.len()..].starts_with(' '))
        .map(|p| {
            p[key.len()..]
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect()
        })
}

fn decode_entities(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(j) = rest.find(';') else { break };
        let ent = &rest[1..j];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16)
                .ok()
                .and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[j + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Đọc kết quả hOCR của Tesseract.
pub fn parse_hocr(h: &str) -> Vec<OcrLine> {
    let mut lines: Vec<OcrLine> = vec![];
    let mut pos = 0;
    while let Some(i) = h[pos..].find("<span") {
        let start = pos + i;
        let Some(end_tag) = h[start..].find('>') else {
            break;
        };
        let tag = &h[start..start + end_tag];
        pos = start + end_tag + 1;
        let class = attr(tag, "class").unwrap_or("");
        let title = attr(tag, "title").unwrap_or("");
        match class {
            "ocr_line" | "ocr_textfloat" | "ocr_header" | "ocr_caption" => {
                let Some(b) = title_nums(title, "bbox").filter(|b| b.len() == 4) else {
                    continue;
                };
                let bl = title_nums(title, "baseline").unwrap_or_default();
                let cx = (b[2] - b[0]) / 2.0;
                let baseline = if bl.len() == 2 {
                    b[3] + bl[1] + bl[0] * cx
                } else {
                    b[3] - (b[3] - b[1]) * 0.2
                };
                let xs = title_nums(title, "x_size").and_then(|v| v.first().copied());
                // x_size của Tesseract xấp xỉ 1,05 lần cỡ chữ (đo với chữ 11 pt ở 300 dpi)
                let size = xs.map(|x| x / 1.05).unwrap_or((b[3] - b[1]) * 0.85);
                lines.push(OcrLine {
                    bbox: [b[0], b[1], b[2], b[3]],
                    baseline,
                    size,
                    words: vec![],
                });
            }
            "ocrx_word" => {
                let Some(b) = title_nums(title, "bbox").filter(|b| b.len() == 4) else {
                    continue;
                };
                let conf = title_nums(title, "x_wconf")
                    .and_then(|v| v.first().copied())
                    .unwrap_or(0.0);
                let Some(close) = h[pos..].find("</span>") else {
                    break;
                };
                let inner = &h[pos..pos + close];
                // bỏ thẻ con (<strong>, <em>)
                let mut text = String::new();
                let mut in_tag = false;
                for c in inner.chars() {
                    match c {
                        '<' => in_tag = true,
                        '>' => in_tag = false,
                        _ if !in_tag => text.push(c),
                        _ => {}
                    }
                }
                let text = decode_entities(text.trim());
                if !text.is_empty()
                    && let Some(l) = lines.last_mut()
                {
                    l.words.push(OcrWord {
                        text,
                        bbox: [b[0], b[1], b[2], b[3]],
                        conf,
                    });
                }
            }
            _ => {}
        }
    }
    lines.retain(|l| !l.words.is_empty());
    lines
}

/// Ước tính đường chân chữ và cỡ chữ từ khung các từ (khi bộ OCR không cho sẵn).
pub fn estimate_line(words: Vec<OcrWord>) -> Option<OcrLine> {
    if words.is_empty() {
        return None;
    }
    let x0 = words.iter().map(|w| w.bbox[0]).fold(f32::MAX, f32::min);
    let y0 = words.iter().map(|w| w.bbox[1]).fold(f32::MAX, f32::min);
    let x1 = words.iter().map(|w| w.bbox[2]).fold(f32::MIN, f32::max);
    let y1 = words.iter().map(|w| w.bbox[3]).fold(f32::MIN, f32::max);
    // từ không có phần đuôi (g, p, y…) kết thúc ở đường chân chữ: lấy đáy cao nhất trong số các từ
    let mut bottoms: Vec<f32> = words.iter().map(|w| w.bbox[3]).collect();
    bottoms.sort_by(|a, b| a.total_cmp(b));
    let baseline = bottoms[bottoms.len() / 5];
    let mut tops: Vec<f32> = words.iter().map(|w| w.bbox[1]).collect();
    tops.sort_by(|a, b| a.total_cmp(b));
    let top = tops[tops.len() / 2];
    let size = ((baseline - top) / 0.72).max(4.0);
    Some(OcrLine {
        bbox: [x0, y0, x1, y1],
        baseline,
        size,
        words,
    })
}

#[cfg(windows)]
mod winocr {
    use super::{OcrResult, OcrWord, estimate_line};
    use anyhow::{Result, anyhow};
    use image::RgbaImage;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;
    use windows::core::HSTRING;

    fn init() {
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(
                windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
            );
        }
    }

    pub fn languages() -> Result<Vec<String>> {
        init();
        let list = OcrEngine::AvailableRecognizerLanguages()?;
        let mut v = vec![];
        for l in list {
            v.push(l.LanguageTag()?.display().to_string());
        }
        Ok(v)
    }

    pub fn recognize(img: &RgbaImage, lang: &str) -> Result<OcrResult> {
        init();
        let engine = if lang.is_empty() {
            OcrEngine::TryCreateFromUserProfileLanguages()?
        } else {
            OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(lang))?)?
        };
        // ảnh quá lớn thì thu nhỏ (giới hạn của Windows OCR)
        let max = OcrEngine::MaxImageDimension()?.max(1000);
        let (w, h) = img.dimensions();
        let k = (max as f32 / w.max(h) as f32).min(1.0);
        let small;
        let src = if k < 1.0 {
            small = image::imageops::resize(
                img,
                (w as f32 * k) as u32,
                (h as f32 * k) as u32,
                image::imageops::FilterType::Triangle,
            );
            &small
        } else {
            img
        };
        let mut bgra = src.as_raw().clone();
        for p in bgra.chunks_mut(4) {
            p.swap(0, 2);
        }
        let buf = CryptographicBuffer::CreateFromByteArray(&bgra)?;
        let bmp = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buf,
            BitmapPixelFormat::Bgra8,
            src.width() as i32,
            src.height() as i32,
            BitmapAlphaMode::Premultiplied,
        )?;
        let res = engine.RecognizeAsync(&bmp)?.join()?;
        let mut lines = vec![];
        for line in res.Lines()? {
            let mut words = vec![];
            for wd in line.Words()? {
                let r = wd.BoundingRect()?;
                let text = wd.Text()?.display().to_string();
                if text.trim().is_empty() {
                    continue;
                }
                words.push(OcrWord {
                    text,
                    bbox: [r.X / k, r.Y / k, (r.X + r.Width) / k, (r.Y + r.Height) / k],
                    conf: 90.0,
                });
            }
            if let Some(l) = estimate_line(words) {
                lines.push(l);
            }
        }
        if lines.is_empty() && res.Text().map(|t| !t.is_empty()).unwrap_or(false) {
            return Err(anyhow!("Không đọc được vị trí chữ"));
        }
        Ok(OcrResult {
            width: img.width(),
            height: img.height(),
            lines,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hocr() {
        let h = r#"<span class='ocr_line' id='line_1_2' title="bbox 278 465 2139 514; baseline -0.001 -9; x_size 49; x_descenders 9; x_ascenders 15">
<span class='ocrx_word' id='word_1_5' title='bbox 278 467 395 514; x_wconf 96'>Công</span>
<span class='ocrx_word' id='word_1_6' title='bbox 410 467 480 514; x_wconf 96'><strong>A&amp;B</strong></span></span>"#;
        let l = super::parse_hocr(h);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].text(), "Công A&B");
        assert!((l[0].baseline - 504.07).abs() < 1.0);
    }
}
