//! Các việc AI làm cho PdfEdit: sửa chữ sau OCR, tóm tắt, hỏi đáp, dịch, viết lại.

use super::{ChatOpts, Endpoint, Msg, Part, ask};
use crate::ocr::{OcrResult, OcrWord};
use anyhow::Result;

// ───────────────────────────── Sửa chữ sau OCR ─────────────────────────────

const OCR_SYSTEM: &str = "Bạn là công cụ soát lỗi chữ nhận dạng (OCR) tiếng Việt và tiếng Anh. \
Nhiệm vụ: sửa lỗi dấu tiếng Việt, lỗi chính tả và ký tự nhận nhầm (ví dụ 0/O, 1/l/I, rn/m) của từng dòng. \
Quy tắc bắt buộc: giữ nguyên số dòng và thứ tự; mỗi dòng trả về đúng một dòng có cùng số thứ tự; \
không gộp, không tách, không thêm hay bỏ dòng; không diễn đạt lại, không dịch, không thêm giải thích; \
giữ nguyên số liệu, ký hiệu, tên riêng, chữ viết hoa; dòng nào không có lỗi thì chép y nguyên. \
Chỉ trả về các dòng theo dạng `số|nội dung`.";

/// Số dòng mỗi lần gửi.
const OCR_CHUNK: usize = 40;

/// Sửa chữ nhận dạng của một trang bằng AI. `image`: ảnh trang (nếu mô hình đọc được ảnh) giúp sửa chính xác hơn.
/// Chỉ nhận dòng sửa giống dòng gốc (bỏ dấu) — tránh AI "bịa" chữ. Trả về số dòng đã sửa.
pub fn fix_ocr(
    ep: &Endpoint,
    res: &mut OcrResult,
    image: Option<&Part>,
    cancel: &dyn Fn() -> bool,
) -> Result<usize> {
    let mut changed = 0;
    let n = res.lines.len();
    let mut start = 0;
    while start < n {
        if cancel() {
            break;
        }
        let end = (start + OCR_CHUNK).min(n);
        let src: Vec<String> = res.lines[start..end].iter().map(|l| l.text()).collect();
        let fixed = fix_lines(ep, &src, image)?;
        for (i, f) in fixed.into_iter().enumerate() {
            let Some(f) = f else { continue };
            let line = &mut res.lines[start + i];
            if f == src[i] || !acceptable(&src[i], &f) {
                continue;
            }
            set_line_text(&mut line.words, &f);
            changed += 1;
        }
        start = end;
    }
    Ok(changed)
}

/// Gửi các dòng, nhận lại các dòng đã sửa (None = không nhận được dòng đó).
pub fn fix_lines(
    ep: &Endpoint,
    lines: &[String],
    image: Option<&Part>,
) -> Result<Vec<Option<String>>> {
    let numbered: String = lines
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{}|{}\n", i + 1, l))
        .collect();
    let mut parts = vec![];
    if let (Some(img), true) = (image, ep.vision) {
        parts.push(img.clone());
        parts.push(Part::Text(format!(
            "Ảnh trên là trang gốc. Đây là chữ OCR của trang, hãy soát lỗi theo ảnh:\n{numbered}"
        )));
    } else {
        parts.push(Part::Text(format!(
            "Soát lỗi các dòng OCR sau:\n{numbered}"
        )));
    }
    let msgs = [
        Msg::system(OCR_SYSTEM),
        Msg {
            role: "user",
            parts,
        },
    ];
    let out = ask(
        ep,
        &msgs,
        &ChatOpts {
            temperature: 0.0,
            max_tokens: Some((numbered.chars().count() as u32 * 2).max(256)),
        },
    )?;
    let mut res = vec![None; lines.len()];
    for l in out.lines() {
        let l = l.trim().trim_start_matches('`');
        let Some((num, text)) = l.split_once('|') else {
            continue;
        };
        let Ok(k) = num.trim().trim_start_matches('#').parse::<usize>() else {
            continue;
        };
        if k >= 1 && k <= lines.len() && res[k - 1].is_none() {
            let t = text.trim().to_string();
            if !t.is_empty() {
                res[k - 1] = Some(t);
            }
        }
    }
    Ok(res)
}

/// Đặt lại chữ cho các từ của dòng, giữ vị trí: cùng số từ thì thay từng từ;
/// khác số từ thì chia khung dòng theo độ dài từ mới.
pub fn set_line_text(words: &mut Vec<OcrWord>, text: &str) {
    let new: Vec<&str> = text.split_whitespace().collect();
    if new.is_empty() || words.is_empty() {
        return;
    }
    if new.len() == words.len() {
        for (w, t) in words.iter_mut().zip(new) {
            w.text = t.to_string();
        }
        return;
    }
    let x0 = words.iter().map(|w| w.bbox[0]).fold(f32::MAX, f32::min);
    let x1 = words.iter().map(|w| w.bbox[2]).fold(f32::MIN, f32::max);
    let y0 = words.iter().map(|w| w.bbox[1]).fold(f32::MAX, f32::min);
    let y1 = words.iter().map(|w| w.bbox[3]).fold(f32::MIN, f32::max);
    let conf = words.iter().map(|w| w.conf).sum::<f32>() / words.len() as f32;
    let total: usize = new.iter().map(|t| t.chars().count()).sum::<usize>() + new.len() - 1;
    let unit = (x1 - x0) / total.max(1) as f32;
    let mut x = x0;
    let mut out = vec![];
    for t in new {
        let w = t.chars().count() as f32 * unit;
        out.push(OcrWord {
            text: t.to_string(),
            bbox: [x, y0, x + w, y1],
            conf,
        });
        x += w + unit;
    }
    *words = out;
}

/// Bỏ dấu tiếng Việt, chữ thường.
pub fn strip_marks(s: &str) -> String {
    const GROUPS: [(&str, char); 12] = [
        ("àáảãạăằắẳẵặâầấẩẫậ", 'a'),
        ("ÀÁẢÃẠĂẰẮẲẴẶÂẦẤẨẪẬ", 'a'),
        ("èéẻẽẹêềếểễệ", 'e'),
        ("ÈÉẺẼẸÊỀẾỂỄỆ", 'e'),
        ("ìíỉĩị", 'i'),
        ("ÌÍỈĨỊ", 'i'),
        ("òóỏõọôồốổỗộơờớởỡợ", 'o'),
        ("ÒÓỎÕỌÔỒỐỔỖỘƠỜỚỞỠỢ", 'o'),
        ("ùúủũụưừứửữự", 'u'),
        ("ÙÚỦŨỤƯỪỨỬỮỰ", 'u'),
        ("ỳýỷỹỵ", 'y'),
        ("ỲÝỶỸỴ", 'y'),
    ];
    s.chars()
        .map(|c| {
            if c == 'đ' || c == 'Đ' {
                return 'd';
            }
            for (g, b) in GROUPS {
                if g.contains(c) {
                    return b;
                }
            }
            c.to_lowercase().next().unwrap_or(c)
        })
        .collect()
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Dòng AI sửa có đủ giống dòng gốc không (so trên chữ đã bỏ dấu, bỏ khoảng trắng).
pub fn acceptable(orig: &str, fixed: &str) -> bool {
    let a: Vec<char> = strip_marks(orig)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let b: Vec<char> = strip_marks(fixed)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if b.is_empty() {
        return false;
    }
    let d = levenshtein(&a, &b);
    let len = a.len().max(b.len());
    // dòng ngắn cho sửa tối đa 2 ký tự; dòng dài tối đa 25%
    d <= 2.max(len / 4)
}

// ───────────────────────────── Tóm tắt, hỏi đáp, dịch ─────────────────────────────

pub const ASSISTANT_SYSTEM: &str = "Bạn là trợ lý đọc tài liệu trong phần mềm PdfEdit. \
Trả lời bằng ngôn ngữ của câu hỏi (mặc định tiếng Việt), ngắn gọn, rõ ràng, dựa trên nội dung tài liệu được cung cấp. \
Nếu tài liệu không có thông tin để trả lời thì nói rõ là không thấy trong tài liệu, không bịa. \
Khi trích dẫn, ghi số trang dạng (tr. N) nếu biết.";

/// Nội dung tài liệu để gửi kèm: chữ từng trang (cắt bớt nếu quá dài) và/hoặc ảnh các trang scan.
pub struct DocContext {
    pub name: String,
    /// (số trang bắt đầu từ 1, chữ)
    pub pages: Vec<(usize, String)>,
    /// ảnh các trang không có chữ (trang scan chưa OCR)
    pub images: Vec<(usize, Part)>,
    pub truncated: bool,
}

impl DocContext {
    pub fn is_empty(&self) -> bool {
        self.pages.iter().all(|(_, t)| t.trim().is_empty()) && self.images.is_empty()
    }
    pub fn to_parts(&self) -> Vec<Part> {
        let mut parts = vec![];
        let mut text = format!("Tài liệu: {}\n", self.name);
        for (p, t) in &self.pages {
            if !t.trim().is_empty() {
                text.push_str(&format!("\n=== Trang {p} ===\n{}\n", t.trim()));
            }
        }
        if self.truncated {
            text.push_str("\n[… phần sau của tài liệu đã được lược bớt vì quá dài …]\n");
        }
        parts.push(Part::Text(text));
        for (p, img) in &self.images {
            parts.push(Part::Text(format!("=== Trang {p} (ảnh scan) ===")));
            parts.push(img.clone());
        }
        parts
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocTask {
    Summary,
    KeyPoints,
    TranslateVi,
    TranslateEn,
}

impl DocTask {
    pub fn prompt(self) -> &'static str {
        match self {
            DocTask::Summary => "Tóm tắt nội dung chính của tài liệu trên trong khoảng 5–10 câu.",
            DocTask::KeyPoints => {
                "Liệt kê các ý chính, số liệu, ngày tháng, tên người/đơn vị và các việc cần làm có trong tài liệu trên, dạng gạch đầu dòng."
            }
            DocTask::TranslateVi => {
                "Dịch toàn bộ nội dung tài liệu trên sang tiếng Việt, giữ cấu trúc đoạn và tiêu đề. Chỉ trả về bản dịch."
            }
            DocTask::TranslateEn => {
                "Translate the whole document above into English, keeping paragraphs and headings. Return only the translation."
            }
        }
    }
}

/// Câu hỏi đầu tiên của cuộc hội thoại kèm nội dung tài liệu.
pub fn first_message(ctx: &DocContext, question: &str) -> Msg {
    let mut parts = ctx.to_parts();
    parts.push(Part::Text(format!("\n---\n{question}")));
    Msg {
        role: "user",
        parts,
    }
}

// ───────────────────────────── Sửa đoạn chữ đang chỉnh ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextTask {
    Spelling,
    Rewrite,
    Shorter,
    Formal,
    ToEnglish,
    ToVietnamese,
}

impl TextTask {
    pub const ALL: [TextTask; 6] = [
        TextTask::Spelling,
        TextTask::Rewrite,
        TextTask::Shorter,
        TextTask::Formal,
        TextTask::ToEnglish,
        TextTask::ToVietnamese,
    ];
    pub fn label(self) -> &'static str {
        match self {
            TextTask::Spelling => "Sửa chính tả, dấu",
            TextTask::Rewrite => "Viết lại cho mượt",
            TextTask::Shorter => "Viết gọn hơn",
            TextTask::Formal => "Văn phong trang trọng",
            TextTask::ToEnglish => "Dịch sang tiếng Anh",
            TextTask::ToVietnamese => "Dịch sang tiếng Việt",
        }
    }
    fn instruction(self) -> &'static str {
        match self {
            TextTask::Spelling => {
                "Sửa lỗi chính tả, dấu tiếng Việt và ngữ pháp của đoạn chữ, giữ nguyên ý và cách diễn đạt."
            }
            TextTask::Rewrite => {
                "Viết lại đoạn chữ cho mượt mà, dễ đọc hơn, giữ nguyên ý, độ dài tương đương."
            }
            TextTask::Shorter => "Viết lại đoạn chữ ngắn gọn hơn, giữ đủ ý chính.",
            TextTask::Formal => {
                "Viết lại đoạn chữ theo văn phong hành chính, trang trọng, giữ nguyên ý."
            }
            TextTask::ToEnglish => "Dịch đoạn chữ sang tiếng Anh.",
            TextTask::ToVietnamese => "Dịch đoạn chữ sang tiếng Việt.",
        }
    }
}

/// Chạy một việc trên đoạn chữ; trả về đoạn chữ mới (giữ số dòng nếu đoạn gốc nhiều dòng).
pub fn transform_text(ep: &Endpoint, task: TextTask, text: &str) -> Result<String> {
    let lines = text.lines().count().max(1);
    let keep = if lines > 1 {
        format!(" Đoạn gốc có {lines} dòng, giữ các chỗ xuống dòng nếu được.")
    } else {
        " Trả về một dòng.".into()
    };
    let msgs = [
        Msg::system(format!(
            "Bạn là công cụ biên tập chữ. {}{keep} Chỉ trả về đoạn chữ kết quả, không giải thích, không thêm dấu ngoặc kép.",
            task.instruction()
        )),
        Msg::user(text.to_string()),
    ];
    let out = ask(
        ep,
        &msgs,
        &ChatOpts {
            temperature: 0.2,
            max_tokens: Some((text.chars().count() as u32 * 3).max(200)),
        },
    )?;
    let out = out
        .trim()
        .trim_matches('"')
        .trim_matches('“')
        .trim_matches('”')
        .trim()
        .to_string();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marks() {
        assert_eq!(strip_marks("Đường Phố Hà Nội"), "duong pho ha noi");
        assert!(acceptable(
            "Cong hoa xa hoi chu nghia Viet Nam",
            "Cộng hòa xã hội chủ nghĩa Việt Nam"
        ));
        assert!(acceptable("Cộng hoà xả hội", "Cộng hoà xã hội"));
        assert!(!acceptable(
            "Biên bản họp",
            "Quyết định khen thưởng nhân viên"
        ));
        assert!(acceptable("Ngày 0l tháng 1O", "Ngày 01 tháng 10"));
    }
    #[test]
    fn relayout() {
        let w = |t: &str, x: f32| OcrWord {
            text: t.into(),
            bbox: [x, 0.0, x + 30.0, 10.0],
            conf: 90.0,
        };
        let mut v = vec![w("Cong", 0.0), w("hoaxa", 40.0)];
        set_line_text(&mut v, "Cộng hòa xã");
        assert_eq!(v.len(), 3);
        assert_eq!(v[2].text, "xã");
        assert!((v[2].bbox[2] - 70.0).abs() < 0.01);
        let mut v = vec![w("a", 0.0), w("b", 40.0)];
        set_line_text(&mut v, "á bé");
        assert_eq!(v[1].bbox[0], 40.0);
    }
}
