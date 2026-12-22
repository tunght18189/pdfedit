//! Tìm font hệ thống khớp với font trong PDF (cùng họ font, đậm, nghiêng).
//!
//! Font nhúng trong PDF thường là "subset": chỉ chứa các ký tự đã dùng. Khi chữ mới cần ký tự
//! không có trong subset (ví dụ chữ có dấu tiếng Việt), ta nhúng bản đầy đủ của cùng họ font từ
//! máy (Times New Roman, Arial...) để chữ mới trông giống hệt chữ cũ.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct FontFace {
    pub path: PathBuf,
    /// họ font đã chuẩn hoá (chữ thường, bỏ dấu cách / ký hiệu / chữ chỉ kiểu)
    pub key: String,
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// chữ hẹp (Condensed / Narrow)
    pub condensed: bool,
}

/// Kiểu chữ cần tìm, lấy từ font trong PDF.
#[derive(Clone, Debug, Default)]
pub struct FontQuery {
    /// tên font trong PDF, ví dụ "ABCDEF+TimesNewRomanPS-BoldMT"
    pub pdf_name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub fixed: bool,
}

/// Chuẩn hoá tên họ font để so sánh.
pub fn normalize(name: &str) -> String {
    let mut s: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    for suf in [
        "psmt", "mt", "ps", "std", "pro", "regular", "normal", "book",
    ] {
        if s.len() > suf.len() + 2 && s.ends_with(suf) {
            s.truncate(s.len() - suf.len());
        }
    }
    s
}

/// Tách tên font PDF thành (họ font, phần kiểu). "ABCDEF+TimesNewRomanPS-BoldMT" -> ("TimesNewRomanPS", "BoldMT")
pub fn split_pdf_name(name: &str) -> (String, String) {
    let mut n = name;
    // bỏ tiền tố subset: 6 chữ in hoa + '+'
    if n.len() > 7 && n.as_bytes()[6] == b'+' && n[..6].chars().all(|c| c.is_ascii_uppercase()) {
        n = &n[7..];
    }
    let cut = n.find([',', '-']).unwrap_or(n.len());
    let (fam, style) = n.split_at(cut);
    (
        fam.to_string(),
        style.trim_start_matches([',', '-']).to_string(),
    )
}

/// Đoán đậm / nghiêng từ tên font PDF.
pub fn style_from_name(name: &str) -> (bool, bool) {
    let l = name.to_lowercase();
    let bold = ["bold", "black", "heavy", "semibold", "demi", ",bd", "-bd"]
        .iter()
        .any(|k| l.contains(k));
    let italic = ["italic", "oblique", ",it", "-it"]
        .iter()
        .any(|k| l.contains(k));
    (bold, italic)
}

/// Tên thay thế cho các font chuẩn của PDF và một số tên hay gặp.
fn aliases(key: &str) -> Vec<&'static str> {
    match key {
        "helvetica" | "arialmt" | "helveticaneue" => vec!["arial", "liberationsans", "dejavusans"],
        "times" | "timesroman" | "timesnewroman" | "timesnewromanps" => {
            vec!["timesnewroman", "liberationserif", "dejavuserif"]
        }
        "courier" | "couriernew" | "couriernewps" => {
            vec!["couriernew", "liberationmono", "dejavusansmono"]
        }
        "arial" => vec!["arial", "liberationsans", "dejavusans"],
        "calibri" => vec!["calibri", "carlito"],
        "cambria" => vec!["cambria", "caladea"],
        _ => vec![],
    }
}

fn font_dirs() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(w) = std::env::var_os("WINDIR") {
        v.push(PathBuf::from(w).join("Fonts"));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        v.push(
            PathBuf::from(l)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }
    for d in [
        "/usr/share/fonts",
        "/usr/local/share/fonts",
        "/System/Library/Fonts",
        "/Library/Fonts",
    ] {
        v.push(PathBuf::from(d));
    }
    if let Some(h) = std::env::var_os("HOME") {
        v.push(PathBuf::from(&h).join(".fonts"));
        v.push(PathBuf::from(&h).join(".local/share/fonts"));
    }
    v
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 4 {
                walk(&p, depth + 1, out);
            }
        } else if matches!(
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_lowercase())
                .as_deref(),
            Some("ttf")
        ) {
            out.push(p);
        }
    }
}

fn read_face(path: &Path) -> Option<FontFace> {
    let data = std::fs::read(path).ok()?;
    let face = ttf_parser::Face::parse(&data, 0).ok()?;
    // họ font: ưu tiên "typographic family" (16), sau đó "family" (1)
    let mut family = None;
    for id in [
        ttf_parser::name_id::TYPOGRAPHIC_FAMILY,
        ttf_parser::name_id::FAMILY,
    ] {
        if let Some(n) = face
            .names()
            .into_iter()
            .find(|n| n.name_id == id && n.is_unicode())
            .and_then(|n| n.to_string())
        {
            family = Some(n);
            break;
        }
    }
    let family = family?;
    let bold = face.is_bold() || face.weight().to_number() >= 600;
    let italic = face.is_italic() || face.is_oblique();
    let condensed = face.width() != ttf_parser::Width::Normal
        || path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .map(|n| n.contains("condensed") || n.contains("narrow"))
            .unwrap_or(false);
    Some(FontFace {
        path: path.to_path_buf(),
        key: normalize(&family),
        family,
        bold,
        italic,
        condensed,
    })
}

/// Danh sách font TrueType trên máy (đọc một lần).
pub fn index() -> &'static Vec<FontFace> {
    static IDX: OnceLock<Vec<FontFace>> = OnceLock::new();
    IDX.get_or_init(|| {
        let mut files = vec![];
        for d in font_dirs() {
            walk(&d, 0, &mut files);
        }
        files.iter().filter_map(|p| read_face(p)).collect()
    })
}

/// Tìm font máy gần nhất với font PDF. Trả về (đường dẫn, tên họ font).
pub fn find(q: &FontQuery) -> Option<(PathBuf, String)> {
    let idx = index();
    let (fam, style) = split_pdf_name(&q.pdf_name);
    let (nb, ni) = style_from_name(&style);
    let bold = q.bold || nb;
    let italic = q.italic || ni;
    let lname = q.pdf_name.to_lowercase();
    let condensed =
        lname.contains("condensed") || lname.contains("narrow") || lname.contains("cond");
    let key = normalize(
        &fam.to_lowercase()
            .replace("condensed", "")
            .replace("narrow", ""),
    );
    // cùng độ rộng (thường / hẹp) quan trọng nhất, sau đó đậm, rồi nghiêng
    let score_style = |f: &FontFace| -> i32 {
        (if f.condensed == condensed { 4 } else { 0 })
            + (if f.bold == bold { 2 } else { 0 })
            + (if f.italic == italic { 1 } else { 0 })
    };
    let best_of = |keys: &[String]| -> Option<&FontFace> {
        for k in keys {
            let cands: Vec<&FontFace> = idx.iter().filter(|f| &f.key == k).collect();
            if let Some(f) = cands.into_iter().max_by_key(|f| score_style(f)) {
                return Some(f);
            }
        }
        None
    };
    let mut keys: Vec<String> = vec![key.clone()];
    keys.extend(aliases(&key).into_iter().map(String::from));
    if let Some(f) = best_of(&keys) {
        return Some((f.path.clone(), f.family.clone()));
    }
    // họ font gần giống (ví dụ "TimesNewRomanPSMT" ~ "timesnewroman")
    if key.len() >= 4 {
        let cands: Vec<&FontFace> = idx
            .iter()
            .filter(|f| f.key.len() >= 4 && (key.starts_with(&f.key) || f.key.starts_with(&key)))
            .collect();
        if let Some(f) = cands
            .into_iter()
            .max_by_key(|f| (score_style(f), f.key.len() as i32))
        {
            return Some((f.path.clone(), f.family.clone()));
        }
    }
    // không có cùng họ: chọn theo loại chữ có chân / không chân / đơn cách
    let fallback: Vec<String> = if q.fixed {
        vec!["couriernew", "liberationmono", "dejavusansmono"]
    } else if q.serif || key.contains("times") || key.contains("serif") || key.contains("roman") {
        vec!["timesnewroman", "liberationserif", "dejavuserif"]
    } else {
        vec!["arial", "liberationsans", "dejavusans", "segoeui"]
    }
    .into_iter()
    .map(String::from)
    .collect();
    best_of(&fallback).map(|f| (f.path.clone(), f.family.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(
            split_pdf_name("ABCDEF+TimesNewRomanPS-BoldMT"),
            ("TimesNewRomanPS".into(), "BoldMT".into())
        );
        assert_eq!(normalize("TimesNewRomanPS"), "timesnewroman");
        assert_eq!(normalize("Times New Roman"), "timesnewroman");
        assert_eq!(normalize("ArialMT"), "arial");
        assert_eq!(style_from_name("BoldMT"), (true, false));
        assert_eq!(
            split_pdf_name("Arial,BoldItalic"),
            ("Arial".into(), "BoldItalic".into())
        );
    }
}
