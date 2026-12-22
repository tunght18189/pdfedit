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

const REREAD_SYSTEM: &str = "Bạn là công cụ đọc chữ trong ảnh (OCR) tiếng Việt và tiếng Anh. \
Mỗi ảnh là một dòng chữ cắt ra từ trang scan. Chép lại đúng chữ nhìn thấy trong từng ảnh, đủ dấu tiếng Việt; \
không đoán chữ bị che hay mờ, không thêm, không dịch, không giải thích; giữ nguyên số liệu, ký hiệu, chữ viết hoa. \
Chỉ trả về các dòng theo dạng `số|nội dung`, mỗi ảnh một dòng.";

/// Số dòng mỗi lần gửi.
const OCR_CHUNK: usize = 40;
/// Số dòng tối đa mỗi trang được đọc lại bằng ảnh cắt (giữ chi phí, thời gian).
const REREAD_MAX: usize = 24;

/// Cạnh dài tối đa của ảnh trang gửi AI: mô hình offline nhỏ đọc ảnh chậm.
pub fn page_image_side(p: super::Provider) -> u32 {
    if p == super::Provider::Local {
        1280
    } else {
        2000
    }
}

/// Sửa chữ nhận dạng của một trang bằng AI. `page`: ảnh trang đã OCR (toạ độ dòng trong `res` theo
/// ảnh này); nguồn AI đọc được ảnh thì gửi kèm ảnh (cạnh dài tối đa `side`) để sửa chính xác hơn.
/// Chỉ nhận dòng sửa giống dòng gốc (bỏ dấu) — tránh AI "bịa" chữ. Dòng AI sửa khác nhiều quá thì
/// (nếu đọc được ảnh) cắt riêng ảnh dòng cho AI đọc lại, xem `reread_ok`. Trả về số dòng đã sửa.
pub fn fix_ocr(
    ep: &Endpoint,
    res: &mut OcrResult,
    page: Option<&image::RgbaImage>,
    side: u32,
    cancel: &dyn Fn() -> bool,
) -> Result<usize> {
    let page = page.filter(|_| ep.vision);
    let part = page.and_then(|img| super::encode_image(img, side).ok());
    let mut changed = 0;
    // (dòng, chữ AI đề xuất) bị luật giống-dòng-gốc chặn
    let mut rejected: Vec<(usize, String)> = vec![];
    let n = res.lines.len();
    let mut start = 0;
    while start < n {
        if cancel() {
            return Ok(changed);
        }
        let end = (start + OCR_CHUNK).min(n);
        let src: Vec<String> = res.lines[start..end].iter().map(|l| l.text()).collect();
        let fixed = fix_lines(ep, &src, part.as_ref())?;
        for (i, f) in fixed.into_iter().enumerate() {
            let Some(f) = f else { continue };
            if f == src[i] {
                continue;
            }
            if !acceptable(&src[i], &f) {
                rejected.push((start + i, f));
                continue;
            }
            set_line_text(&mut res.lines[start + i].words, &f);
            changed += 1;
        }
        start = end;
    }
    if let Some(img) = page
        && !rejected.is_empty()
        && !cancel()
    {
        changed += reread(ep, res, img, &rejected)?;
    }
    Ok(changed)
}

/// Cắt ảnh từng dòng bị chặn, gửi gộp một lần cho AI chép lại; nhận dòng theo `reread_ok`.
fn reread(
    ep: &Endpoint,
    res: &mut OcrResult,
    img: &image::RgbaImage,
    cands: &[(usize, String)],
) -> Result<usize> {
    let sx = img.width() as f32 / res.width.max(1) as f32;
    let sy = img.height() as f32 / res.height.max(1) as f32;
    let mut parts = vec![];
    let mut asked: Vec<(usize, &str)> = vec![];
    for (li, sug) in cands.iter().take(REREAD_MAX) {
        let Some(crop) = line_crop(img, &res.lines[*li].bbox, sx, sy) else {
            continue;
        };
        let Ok(p) = super::encode_image(&crop, 1600) else {
            continue;
        };
        asked.push((*li, sug));
        parts.push(Part::Text(format!("Ảnh {}:", asked.len())));
        parts.push(p);
    }
    if asked.is_empty() {
        return Ok(0);
    }
    parts.push(Part::Text(format!(
        "Chép lại chữ trong {} ảnh trên, mỗi ảnh một dòng dạng `số|nội dung`.",
        asked.len()
    )));
    let msgs = [
        Msg::system(REREAD_SYSTEM),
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
            max_tokens: Some((asked.len() as u32 * 120).max(256)),
        },
    )?;
    let got = parse_numbered(&out, asked.len());
    let mut n = 0;
    for ((li, sug), again) in asked.into_iter().zip(got) {
        let Some(again) = again else { continue };
        let orig = res.lines[li].text();
        if reread_ok(&orig, sug, &again) {
            set_line_text(&mut res.lines[li].words, &again);
            n += 1;
        }
    }
    Ok(n)
}

/// Ảnh một dòng (khung dòng theo toạ độ kết quả OCR, `sx`/`sy` đổi sang điểm ảnh `img`), có lề;
/// dòng thấp thì phóng to cho dễ đọc.
fn line_crop(img: &image::RgbaImage, b: &[f32; 4], sx: f32, sy: f32) -> Option<image::RgbaImage> {
    let pad = (b[3] - b[1]).max(4.0) * 0.35;
    let x0 = ((b[0] - pad) * sx).max(0.0) as u32;
    let y0 = ((b[1] - pad) * sy).max(0.0) as u32;
    let x1 = (((b[2] + pad) * sx) as u32).min(img.width());
    let y1 = (((b[3] + pad) * sy) as u32).min(img.height());
    if x1 < x0 + 4 || y1 < y0 + 4 {
        return None;
    }
    let crop = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
    Some(if crop.height() < 48 {
        image::imageops::resize(
            &crop,
            crop.width() * 2,
            crop.height() * 2,
            image::imageops::FilterType::CatmullRom,
        )
    } else {
        crop
    })
}

/// Chữ AI đọc lại từ ảnh cắt của một dòng bị chặn chỉ được nhận khi khớp chữ AI đề xuất lần đầu
/// (hai lần đọc độc lập — cả trang và riêng dòng — cho cùng kết quả, theo `acceptable`) và độ dài
/// gần dòng OCR gốc (không thêm / bỏ cả cụm chữ).
pub fn reread_ok(orig: &str, first: &str, again: &str) -> bool {
    let n = |s: &str| {
        strip_marks(s)
            .chars()
            .filter(|c| !c.is_whitespace())
            .count()
    };
    let (a, b) = (n(orig), n(again));
    if b == 0 {
        return false;
    }
    let ratio = b as f32 / a.max(1) as f32;
    (0.6..=1.6).contains(&ratio) && acceptable(first, again)
}

const CELL_SYSTEM: &str = "Bạn là công cụ đọc chữ trong ảnh (OCR) tiếng Việt và tiếng Anh. \
Mỗi ảnh là một ô bảng cắt ra từ trang scan, thường chỉ có một số, một mã hay vài chữ. \
Chép lại đúng chữ nhìn thấy trong từng ảnh, đủ dấu; ảnh chỉ có vết bẩn, nét kẻ hoặc không đọc chắc được thì để trống. \
Không đoán, không thêm, không giải thích. Chỉ trả về các dòng dạng `số|nội dung` (ô trống: `số|`), mỗi ảnh một dòng.";

/// Số ô tối đa mỗi trang được AI đọc từ ảnh.
const CELL_MAX: usize = 30;

/// AI đọc chữ trong các ô bảng mà bộ OCR không đọc ra (chỉ khi nguồn AI đọc được ảnh). `boxes`:
/// khung vùng mực từng ô (điểm ảnh `img`). Kết quả theo thứ tự `boxes`; `None` = bỏ (trống, không
/// đọc được hoặc không qua `cell_text_ok`).
pub fn read_cells(
    ep: &Endpoint,
    img: &image::RgbaImage,
    boxes: &[[f32; 4]],
) -> Result<Vec<Option<String>>> {
    let mut res = vec![None; boxes.len()];
    if !ep.vision || boxes.is_empty() {
        return Ok(res);
    }
    let mut parts = vec![];
    let mut asked: Vec<usize> = vec![];
    for (i, b) in boxes.iter().enumerate().take(CELL_MAX) {
        let Some(crop) = line_crop(img, b, 1.0, 1.0) else {
            continue;
        };
        let Ok(p) = super::encode_image(&crop, 800) else {
            continue;
        };
        asked.push(i);
        parts.push(Part::Text(format!("Ảnh {}:", asked.len())));
        parts.push(p);
    }
    if asked.is_empty() {
        return Ok(res);
    }
    parts.push(Part::Text(format!(
        "Chép lại chữ trong {} ảnh ô bảng trên, mỗi ảnh một dòng dạng `số|nội dung`.",
        asked.len()
    )));
    let msgs = [
        Msg::system(CELL_SYSTEM),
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
            max_tokens: Some((asked.len() as u32 * 40).max(256)),
        },
    )?;
    for (k, t) in parse_numbered(&out, asked.len()).into_iter().enumerate() {
        let i = asked[k];
        let b = boxes[i];
        res[i] = t.filter(|t| cell_text_ok(t, b[2] - b[0], b[3] - b[1]));
    }
    Ok(res)
}

/// Chữ AI đọc trong một ô có hợp với vùng mực không: ngắn, và số ký tự khớp bề rộng vùng mực
/// (một chữ rộng ~0,35–1,6 lần chiều cao nét) — chặn AI chép cả câu cho một vết mực nhỏ.
pub fn cell_text_ok(text: &str, ink_w: f32, ink_h: f32) -> bool {
    let n = text.chars().filter(|c| !c.is_whitespace()).count();
    if n == 0 || text.chars().count() > 40 {
        return false;
    }
    let h = ink_h.max(1.0);
    let max = (ink_w / (h * 0.35)).ceil() as usize + 2;
    let min = (ink_w / (h * 1.6)).floor() as usize;
    (min..=max).contains(&n)
}

/// Đọc các dòng `số|nội dung` (số từ 1) thành `n` ô; dòng thiếu là `None`.
fn parse_numbered(out: &str, n: usize) -> Vec<Option<String>> {
    let mut res = vec![None; n];
    for l in out.lines() {
        let l = l.trim().trim_start_matches('`');
        let Some((num, text)) = l.split_once('|') else {
            continue;
        };
        let Ok(k) = num.trim().trim_start_matches('#').parse::<usize>() else {
            continue;
        };
        if k >= 1 && k <= n && res[k - 1].is_none() {
            let t = text.trim().trim_end_matches('`').trim().to_string();
            if !t.is_empty() {
                res[k - 1] = Some(t);
            }
        }
    }
    res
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
    Ok(parse_numbered(&out, lines.len()))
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
/// Cả các chữ Latin có dấu khác (ä, å, ö, ü…) mà bộ OCR không có tiếng Việt hay đọc nhầm từ chữ
/// có dấu tiếng Việt: chỉ là nhầm dấu, không tính là sửa chữ.
pub fn strip_marks(s: &str) -> String {
    const GROUPS: [(&str, char); 24] = [
        ("äåāąǎ", 'a'),
        ("ÄÅĀĄǍ", 'a'),
        ("ëēėęě", 'e'),
        ("ËĒĖĘĚ", 'e'),
        ("ïīįǐî", 'i'),
        ("ÏĪĮǏÎ", 'i'),
        ("öøōőǒ", 'o'),
        ("ÖØŌŐǑ", 'o'),
        ("üūůűųǔû", 'u'),
        ("ÜŪŮŰŲǓÛ", 'u'),
        ("ÿ", 'y'),
        ("Ÿ", 'y'),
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
        // OCR không có tiếng Việt đọc dấu thành ä/å/ö: vẫn chỉ là nhầm dấu
        assert_eq!(strip_marks("Don dät hång göi"), "don dat hang goi");
        assert!(acceptable("Don dät hång", "Đơn đặt hàng"));
    }

    #[test]
    fn reread_needs_agreement_and_similar_length() {
        assert!(reread_ok("Sd Itrqn", "Số lượng", "Số lượng"));
        assert!(reread_ok("Sd Itrqn", "Số lượng", "Sô lượng"));
        // hai lần đọc không khớp nhau
        assert!(!reread_ok("mng göi", "Đóng gói", "Tổng cộng"));
        // khớp nhau nhưng dài hơn hẳn dòng OCR (AI thêm chữ)
        assert!(!reread_ok("Sd", "Số lượng hàng hoá", "Số lượng hàng hoá"));
        assert!(!reread_ok("abc", "abc", ""));
    }

    #[test]
    fn numbered_reply_parsing() {
        let r = parse_numbered("1|Một\n`2|Hai`\n2|trùng\n9|ngoài\nrác\n", 3);
        assert_eq!(r, vec![Some("Một".into()), Some("Hai".into()), None]);
    }

    /// Máy chủ OpenAI giả (JSON không stream): `reply(thân yêu cầu, số thứ tự yêu cầu)` → (mã
    /// trạng thái, nội dung trả lời). Trả về (địa chỉ /v1, các thân yêu cầu đã nhận).
    fn fake_server(
        reply: fn(&str, usize) -> (u16, String),
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://{}/v1", l.local_addr().expect("addr"));
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { break };
                let mut r = BufReader::new(c.try_clone().expect("clone"));
                let mut len = 0;
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; len];
                let _ = r.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body).into_owned();
                let (status, content) = {
                    let mut g = s2.lock().expect("khoá");
                    let r = reply(&body, g.len());
                    g.push(body);
                    r
                };
                let json =
                    serde_json::json!({"choices": [{"message": {"content": content}}]}).to_string();
                let _ = write!(
                    c,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                    json.len()
                );
            }
        });
        (base, seen)
    }

    fn ocr_line(t: &str, y: f32) -> crate::ocr::OcrLine {
        crate::ocr::OcrLine {
            bbox: [10.0, y, 150.0, y + 20.0],
            baseline: y + 16.0,
            size: 20.0,
            words: t
                .split(' ')
                .enumerate()
                .map(|(i, w)| OcrWord {
                    text: w.into(),
                    bbox: [10.0 + i as f32 * 50.0, y, 50.0 + i as f32 * 50.0, y + 20.0],
                    conf: 90.0,
                })
                .collect(),
        }
    }

    fn reply(body: &str, _: usize) -> (u16, String) {
        let t = if body.contains("Chép lại chữ") {
            // đọc lại ảnh cắt: dòng 1 khớp lần sửa đầu, dòng 2 đọc ra chữ khác
            "1|Số lượng\n2|Tổng cộng thanh toán"
        } else {
            "1|Đơn đặt hàng\n2|Số lượng\n3|Độc lập - Tự do - Hạnh phúc"
        };
        (200, t.into())
    }

    #[test]
    fn cell_text_must_fit_the_ink() {
        // một chữ số: mực hẹp hơn chiều cao
        assert!(cell_text_ok("2", 14.0, 30.0));
        assert!(cell_text_ok("kg", 30.0, 30.0));
        // vết mực cỡ một chữ số mà AI trả cả câu
        assert!(!cell_text_ok("Tổng cộng thanh toán", 14.0, 30.0));
        // mực trải rộng cả dòng mà chỉ một ký tự
        assert!(!cell_text_ok("1", 400.0, 30.0));
        assert!(!cell_text_ok("", 30.0, 30.0));
        assert!(!cell_text_ok(&"x".repeat(41), 2000.0, 30.0));
    }

    #[test]
    fn cells_are_read_from_crops() {
        let (base, seen) = fake_server(|_, _| (200, "1|2\n2|\n3|Tổng cộng thanh toán".into()));
        let ep = Endpoint {
            base,
            key: String::new(),
            model: "m".into(),
            kind: super::super::Provider::Custom,
            vision: true,
        };
        let img = image::RgbaImage::from_pixel(400, 200, image::Rgba([255, 255, 255, 255]));
        let boxes = [
            [10.0, 10.0, 24.0, 40.0],
            [100.0, 10.0, 130.0, 40.0],
            [200.0, 10.0, 214.0, 40.0],
        ];
        let r = read_cells(&ep, &img, &boxes).expect("AI");
        assert_eq!(
            r,
            vec![Some("2".into()), None, None],
            "ô trống / chữ không hợp mực: bỏ"
        );
        assert_eq!(
            seen.lock().expect("khoá")[0].matches("data:image/").count(),
            3
        );
        // nguồn không đọc ảnh: không gọi AI
        let ep2 = Endpoint {
            vision: false,
            ..ep
        };
        assert_eq!(
            read_cells(&ep2, &img, &boxes).expect("AI"),
            vec![None, None, None]
        );
        assert_eq!(seen.lock().expect("khoá").len(), 1);
    }

    #[test]
    fn busy_server_is_retried() {
        // lần đầu quá tải (503), lần sau trả lời bình thường
        let (base, seen) = fake_server(|_, i| {
            if i == 0 {
                (503, "high demand".into())
            } else {
                (200, "1|Đơn đặt hàng".into())
            }
        });
        let ep = Endpoint {
            base,
            key: String::new(),
            model: "m".into(),
            kind: super::super::Provider::Custom,
            vision: false,
        };
        let out = fix_lines(&ep, &["Don dät hång".into()], None).expect("thử lại được");
        assert_eq!(out, vec![Some("Đơn đặt hàng".into())]);
        assert_eq!(seen.lock().expect("khoá").len(), 2);
    }

    fn page() -> OcrResult {
        OcrResult {
            width: 200,
            height: 100,
            lines: vec![
                ocr_line("Don dät hång", 5.0),
                ocr_line("Sd Itrqn", 35.0),
                ocr_line("DQc lip - T V' do - Ilpnh phüc", 65.0),
            ],
        }
    }

    #[test]
    fn rejected_lines_are_reread_from_line_crops() {
        let (base, seen) = fake_server(reply);
        let ep = Endpoint {
            base,
            key: String::new(),
            model: "m".into(),
            kind: super::super::Provider::Custom,
            vision: true,
        };
        let img = image::RgbaImage::from_pixel(400, 200, image::Rgba([255, 255, 255, 255]));
        let mut res = page();
        let n = fix_ocr(&ep, &mut res, Some(&img), 800, &|| false).expect("AI");
        assert_eq!(n, 2);
        assert_eq!(
            res.lines[0].text(),
            "Đơn đặt hàng",
            "chỉ sai dấu: nhận ngay"
        );
        assert_eq!(res.lines[1].text(), "Số lượng", "đọc lại khớp: nhận");
        assert_eq!(
            res.lines[2].text(),
            "DQc lip - T V' do - Ilpnh phüc",
            "đọc lại không khớp: giữ"
        );
        let seen = seen.lock().expect("khoá");
        assert_eq!(seen.len(), 2);
        // lượt đọc lại gửi đúng 2 ảnh dòng bị chặn
        assert_eq!(
            seen[1].matches("data:image/").count(),
            2,
            "{}",
            &seen[1][..300]
        );
    }

    #[test]
    fn without_vision_no_reread() {
        let (base, seen) = fake_server(reply);
        let ep = Endpoint {
            base,
            key: String::new(),
            model: "m".into(),
            kind: super::super::Provider::Custom,
            vision: false,
        };
        let img = image::RgbaImage::from_pixel(400, 200, image::Rgba([255, 255, 255, 255]));
        let mut res = page();
        assert_eq!(
            fix_ocr(&ep, &mut res, Some(&img), 800, &|| false).expect("AI"),
            1
        );
        assert_eq!(seen.lock().expect("khoá").len(), 1);
        assert!(!seen.lock().expect("khoá")[0].contains("image_url"));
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
