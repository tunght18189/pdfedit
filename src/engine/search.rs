//! Tìm chữ trong tài liệu (lõi, không phụ thuộc giao diện).
//!
//! - Phần thuần (`normalize`, `find_matches`): chuẩn hoá chuỗi tiếng Việt (NFC/NFD, khoảng trắng,
//!   gạch nối cuối dòng, hoa/thường, bỏ dấu) và so khớp; không đụng PDFium nên test nhanh.
//! - `Editor::search_page`: đọc chữ + hộp ký tự của trang (nhớ đệm theo phiên bản trang), trả kết quả
//!   với hình chữ nhật theo toạ độ TRANG (gốc dưới-trái, như `R` ở nơi khác). Giao diện đổi sang toạ độ
//!   hiển thị bằng `PageGeom::to_disp` nên trang xoay vẫn đúng.
//! - `SearchJob`: tìm cả tài liệu theo lát thời gian, huỷ được. PDFium không an toàn đa luồng và
//!   `Editor` không `Send`, nên job chạy từng lát trên luồng giao diện thay vì luồng nền.
//!
//! Không ghi nội dung tài liệu ra log.

use super::nested::{NESTED, walk_objects};
use super::*;
use crate::ai::tasks::strip_marks;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Tuỳ chọn tìm kiếm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOpts {
    /// phân biệt hoa thường (mặc định: không)
    pub match_case: bool,
    /// chỉ khớp nguyên từ
    pub whole_word: bool,
    /// bỏ dấu tiếng Việt: "viet" khớp "việt"
    pub ignore_marks: bool,
}

/// Một kết quả tìm thấy.
#[derive(Clone, Debug)]
pub struct SearchHit {
    pub page: usize,
    /// các hình chữ nhật, toạ độ trang; mỗi dòng một hình (kết quả xuống dòng có nhiều hình)
    pub rects: Vec<R>,
    /// đoạn chữ quanh kết quả (để hiện trong danh sách)
    pub snippet: String,
}

/// Chữ của một trang cùng hộp từng ký tự (dấu thanh rời đã gộp vào chữ).
pub struct PageText {
    pub chars: Vec<char>,
    /// hộp ký tự (toạ độ trang); `None` nếu ký tự không có hộp
    pub boxes: Vec<Option<R>>,
}

// ---------------------------------------------------------------- chuẩn hoá (thuần)

const MARK_BREVE: char = '\u{306}';
const MARK_CIRC: char = '\u{302}';
const MARK_HORN: char = '\u{31B}';
const TONES: [char; 5] = ['\u{300}', '\u{301}', '\u{309}', '\u{303}', '\u{323}'];

/// (chữ gốc, dấu hình dạng, các dạng có dấu thanh: huyền, sắc, hỏi, ngã, nặng) cho nguyên âm tiếng Việt (chữ thường).
const VI_VOWELS: [(char, Option<char>, &str); 12] = [
    ('a', None, "àáảãạ"),
    ('a', Some(MARK_BREVE), "ằắẳẵặ"),
    ('a', Some(MARK_CIRC), "ầấẩẫậ"),
    ('e', None, "èéẻẽẹ"),
    ('e', Some(MARK_CIRC), "ềếểễệ"),
    ('i', None, "ìíỉĩị"),
    ('o', None, "òóỏõọ"),
    ('o', Some(MARK_CIRC), "ồốổỗộ"),
    ('o', Some(MARK_HORN), "ờớởỡợ"),
    ('u', None, "ùúủũụ"),
    ('u', Some(MARK_HORN), "ừứửữự"),
    ('y', None, "ỳýỷỹỵ"),
];

fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36F}').contains(&c) || c == MARK_HORN
}

/// Thứ tự chuẩn của dấu sau chữ cái: dấu hình dạng trước, dấu thanh sau (kể cả khi nguồn là NFD thứ tự khác).
fn mark_rank(c: char) -> usize {
    match c {
        MARK_BREVE | MARK_CIRC | MARK_HORN => 0,
        _ => 1 + TONES.iter().position(|t| *t == c).unwrap_or(9),
    }
}

/// Tách một chữ dựng sẵn thành chữ gốc + dấu. Chữ không có dấu: trả chính nó, không dấu.
fn decompose(c: char) -> (char, Vec<char>) {
    let lower = c.to_lowercase().next().unwrap_or(c);
    let upper = c != lower;
    let fix = |b: char| {
        if upper {
            b.to_uppercase().next().unwrap_or(b)
        } else {
            b
        }
    };
    match lower {
        'đ' => return (fix('d'), vec!['\u{335}']),
        'ă' => return (fix('a'), vec![MARK_BREVE]),
        'â' => return (fix('a'), vec![MARK_CIRC]),
        'ê' => return (fix('e'), vec![MARK_CIRC]),
        'ô' => return (fix('o'), vec![MARK_CIRC]),
        'ơ' => return (fix('o'), vec![MARK_HORN]),
        'ư' => return (fix('u'), vec![MARK_HORN]),
        _ => {}
    }
    for (base, shape, tones) in VI_VOWELS {
        if let Some(k) = tones.chars().position(|t| t == lower) {
            let mut marks = vec![];
            marks.extend(shape);
            marks.push(TONES[k]);
            return (fix(base), marks);
        }
    }
    (c, vec![])
}

/// Chuẩn hoá chữ để so khớp. Trả về `(chuỗi chuẩn hoá, map)`: `map[i]` là chỉ số ký tự GỐC của ký tự
/// chuẩn hoá thứ `i`. Chữ có dấu được tách thành chữ gốc + dấu (dạng NFD, dấu theo thứ tự cố định)
/// nên "Việt" dựng sẵn và "Việt" gõ rời dấu cho cùng một chuỗi.
pub fn normalize(text: &[char], opts: SearchOpts) -> (Vec<char>, Vec<usize>) {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut map: Vec<usize> = Vec::with_capacity(text.len());
    let n = text.len();
    let mut i = 0;
    while i < n {
        let c = text[i];
        // dấu gạch nối mềm: U+0002 là dấu PDFium chèn khi xuống dòng ở chỗ gạch nối, U+00AD là gạch nối mềm
        if c == '\u{2}' || c == '\u{AD}' {
            i += 1;
            // gạch nối mềm cuối dòng: bỏ luôn dấu xuống dòng theo sau
            while i < n && (text[i] == '\n' || text[i] == '\r') {
                i += 1;
            }
            continue;
        }
        // "-" cuối dòng, dòng sau bắt đầu bằng chữ thường: nối từ lại
        if c == '-' && i + 1 < n && (text[i + 1] == '\n' || text[i + 1] == '\r') {
            let mut j = i + 1;
            while j < n && (text[j] == '\n' || text[j] == '\r' || text[j] == ' ') {
                j += 1;
            }
            if j < n && text[j].is_lowercase() {
                i = j;
                continue;
            }
        }
        if c.is_whitespace() || c == '\u{A0}' {
            if out.last().is_some_and(|l| *l != ' ') && !out.is_empty() {
                out.push(' ');
                map.push(i);
            }
            i += 1;
            continue;
        }
        if is_mark(c) {
            if opts.ignore_marks {
                i += 1;
                continue;
            }
            out.push(c);
            map.push(i);
            i += 1;
            continue;
        }
        let (base, marks) = decompose(c);
        let mut base = if opts.ignore_marks {
            let s = strip_marks(&base.to_string());
            let b = s.chars().next().unwrap_or(base);
            if opts.match_case && base.is_uppercase() {
                b.to_uppercase().next().unwrap_or(b)
            } else {
                b
            }
        } else {
            base
        };
        if !opts.match_case {
            base = base.to_lowercase().next().unwrap_or(base);
        }
        out.push(base);
        map.push(i);
        let start = out.len();
        if !opts.ignore_marks {
            for m in marks {
                out.push(m);
                map.push(i);
            }
        }
        i += 1;
        // dấu rời theo sau chữ cái: gom vào cùng dãy
        while i < n && is_mark(text[i]) {
            if !opts.ignore_marks {
                out.push(text[i]);
                map.push(i);
            }
            i += 1;
        }
        // sắp lại dấu theo thứ tự chuẩn (giữ nguyên chỉ số gốc đi kèm)
        let (s, e) = (start, out.len());
        if e - s > 1 {
            let mut pairs: Vec<(char, usize)> = (s..e).map(|k| (out[k], map[k])).collect();
            pairs.sort_by_key(|(m, _)| mark_rank(*m));
            for (k, (m, o)) in pairs.into_iter().enumerate() {
                out[s + k] = m;
                map[s + k] = o;
            }
        }
    }
    while out.last() == Some(&' ') {
        out.pop();
        map.pop();
    }
    (out, map)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_mark(c) || c == '_'
}

/// Tìm mọi chỗ khớp không chồng nhau; trả về các khoảng `[bắt đầu, kết thúc)` theo chỉ số chuỗi chuẩn hoá.
pub fn find_matches(norm: &[char], query: &[char], opts: SearchOpts) -> Vec<(usize, usize)> {
    let mut v = vec![];
    let m = query.len();
    if m == 0 || norm.len() < m {
        return v;
    }
    let mut i = 0;
    while i + m <= norm.len() {
        if norm[i..i + m] == *query {
            // không bắt đầu / kết thúc giữa dãy dấu của một chữ ("e" không khớp phần của "ệ")
            let bad_edge = is_mark(norm[i]) || norm.get(i + m).is_some_and(|c| is_mark(*c));
            let bad_word = opts.whole_word
                && ((i > 0 && is_word_char(norm[i - 1]) && is_word_char(norm[i]))
                    || (i + m < norm.len()
                        && is_word_char(norm[i + m])
                        && is_word_char(norm[i + m - 1])));
            if !bad_edge && !bad_word {
                v.push((i, i + m));
                i += m;
                continue;
            }
        }
        i += 1;
    }
    v
}

// ---------------------------------------------------------------- hộp ký tự -> hình chữ nhật theo dòng

fn union(a: R, b: R) -> R {
    R {
        x0: a.x0.min(b.x0),
        y0: a.y0.min(b.y0),
        x1: a.x1.max(b.x1),
        y1: a.y1.max(b.y1),
    }
}

fn overlap(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

/// Hai hộp ký tự liên tiếp có cùng một dòng (ngang) hoặc một cột (chữ dọc) không.
fn same_line(prev: &R, b: &R) -> bool {
    let (ph, bh) = (prev.h().max(0.01), b.h().max(0.01));
    let (pw, bw) = (prev.w().max(0.01), b.w().max(0.01));
    let horizontal = overlap(prev.y0, prev.y1, b.y0, b.y1) >= 0.5 * ph.min(bh)
        && (b.x0 - prev.x1).abs().min((prev.x0 - b.x1).abs()) <= 1.5 * bh.max(ph);
    let vertical = overlap(prev.x0, prev.x1, b.x0, b.x1) >= 0.5 * pw.min(bw)
        && (b.y0 - prev.y1).abs().min((prev.y0 - b.y1).abs()) <= 1.5 * bw.max(pw);
    horizontal || vertical
}

/// Gom hộp các ký tự (có hộp) trong khoảng `[from, to]` thành mỗi dòng một hình chữ nhật.
pub fn rects_for_range(chars: &[char], boxes: &[Option<R>], from: usize, to: usize) -> Vec<R> {
    let mut rects: Vec<R> = vec![];
    let mut prev: Option<R> = None;
    for k in from..=to.min(boxes.len().saturating_sub(1)) {
        if chars.get(k).is_some_and(|c| c.is_whitespace()) {
            continue;
        }
        let Some(b) = boxes.get(k).copied().flatten() else {
            continue;
        };
        match (rects.last_mut(), prev) {
            (Some(cur), Some(p)) if same_line(&p, &b) => *cur = union(*cur, b),
            _ => rects.push(b),
        }
        prev = Some(b);
    }
    rects
}

/// Đoạn chữ quanh kết quả, khoảng trắng đã gọn, cắt theo ký tự.
fn snippet_around(chars: &[char], from: usize, to: usize) -> String {
    const CTX: usize = 30;
    let a = from.saturating_sub(CTX);
    let b = (to + 1 + CTX).min(chars.len());
    let mut s = String::new();
    let mut last_space = true;
    for &c in &chars[a..b] {
        if c.is_whitespace() || c == '\u{2}' || c.is_control() {
            if !last_space {
                s.push(' ');
                last_space = true;
            }
        } else {
            s.push(c);
            last_space = false;
        }
    }
    let s = s.trim().to_string();
    format!(
        "{}{}{}",
        if a > 0 { "…" } else { "" },
        s,
        if b < chars.len() { "…" } else { "" }
    )
}

/// So khớp trên chữ đã đọc của một trang (thuần, không PDFium).
pub fn search_text(
    page: usize,
    text: &PageText,
    query: &[char],
    opts: SearchOpts,
) -> Vec<SearchHit> {
    let (norm, map) = normalize(&text.chars, opts);
    find_matches(&norm, query, opts)
        .into_iter()
        .map(|(s, e)| {
            let (from, to) = (map[s], map[e - 1]);
            SearchHit {
                page,
                rects: rects_for_range(&text.chars, &text.boxes, from, to),
                snippet: snippet_around(&text.chars, from, to),
            }
        })
        .collect()
}

/// Chuẩn hoá chuỗi tìm; rỗng nếu chỉ có khoảng trắng.
pub fn normalize_query(query: &str, opts: SearchOpts) -> Vec<char> {
    let q: Vec<char> = query.chars().collect();
    normalize(&q, opts).0
}

/// Dấu thanh vẽ thành hình riêng (o + ˇ) bị PDFium coi là một dòng khác và chèn xuống dòng quanh nó.
/// Bỏ các chỗ xuống dòng giả và gộp dấu vào chữ đứng trước.
fn join_loose_marks(chars: Vec<char>, boxes: Vec<Option<R>>) -> PageText {
    use unicode_normalization::char::{compose, is_combining_mark};
    let mut out = PageText {
        chars: Vec::with_capacity(chars.len()),
        boxes: Vec::with_capacity(boxes.len()),
    };
    let is_break = |c: char| matches!(c, '\r' | '\n');
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let base = (0..out.chars.len())
            .rev()
            .find(|&k| !is_break(out.chars[k]));
        if let (true, Some(b), Some(k)) = (is_combining_mark(c), boxes[i], base)
            && let Some(bb) = out.boxes[k]
            && overlap(b.x0, b.x1, bb.x0, bb.x1) > 0.0
            && overlap(b.y0, b.y1, bb.y0, bb.y1) > 0.0
        {
            let split = k + 1 < out.chars.len();
            out.chars.truncate(k + 1);
            out.boxes.truncate(k + 1);
            match compose(out.chars[k], c) {
                Some(one) => {
                    out.chars[k] = one;
                    out.boxes[k] = Some(union(bb, b));
                }
                None => {
                    out.chars.push(c);
                    out.boxes.push(Some(b));
                }
            }
            i += 1;
            while split && i < chars.len() && is_break(chars[i]) {
                i += 1;
            }
            continue;
        }
        out.chars.push(c);
        out.boxes.push(boxes[i]);
        i += 1;
    }
    out
}

// ---------------------------------------------------------------- Editor

impl Editor {
    /// Chữ và hộp ký tự của trang, nhớ đệm theo phiên bản trang (OCR / sửa chữ làm trang đổi phiên bản
    /// nên đệm tự cũ đi).
    pub fn page_search_text(&self, page: usize) -> Arc<PageText> {
        let ver = self.page_versions.get(page).copied().unwrap_or(0);
        if let Some((v, t)) = self.search_cache.borrow().get(&page)
            && *v == ver
        {
            return t.clone();
        }
        let t = Arc::new(self.read_page_text(page));
        self.search_cache
            .borrow_mut()
            .insert(page, (ver, t.clone()));
        t
    }

    fn read_page_text(&self, page: usize) -> PageText {
        let empty = PageText {
            chars: vec![],
            boxes: vec![],
        };
        let Ok(p) = self.doc.pages().get(page as i32) else {
            return empty;
        };
        let Ok(text) = p.text() else { return empty };
        let mut chars: Vec<char> = vec![];
        let mut boxes: Vec<Option<R>> = vec![];
        for c in text.chars().iter() {
            // chỉ số ký tự của PDFium là liên tục từ 0; lấp chỗ trống nếu có để chỉ số luôn khớp
            while chars.len() < c.index() {
                chars.push(' ');
                boxes.push(None);
            }
            chars.push(c.unicode_char().unwrap_or(' '));
            let b = c.loose_bounds().ok().map(|r| R {
                x0: r.left().value,
                y0: r.bottom().value,
                x1: r.right().value,
                y1: r.top().value,
            });
            boxes.push(b.filter(|r| r.w() > 0.0 && r.h() > 0.0));
        }
        for (i, m) in self.astray_chars(page, &p, &text) {
            if let Some(Some(b)) = boxes.get_mut(i) {
                *b = b.transform(&m);
            }
        }
        join_loose_marks(chars, boxes)
    }

    /// PDFium trả hộp của ký tự có `/ActualText` nằm trong form theo toạ độ của form chứ không phải của
    /// trang (vd. "ǒ" trong PDF do Chrome xuất). Tìm các ký tự đó, kèm phép đổi sang toạ độ trang.
    /// `text` phải lấy từ chính `p`.
    pub(crate) fn astray_chars(
        &self,
        page: usize,
        p: &PdfPage,
        text: &PdfPageText,
    ) -> HashMap<usize, Affine> {
        let mut out = HashMap::new();
        let runs = self.text_runs_cached(page);
        if !runs.iter().any(|r| r.index >= NESTED) {
            return out;
        }
        let astray: Vec<(usize, R)> = text
            .chars()
            .iter()
            .filter_map(|c| {
                let (ch, r) = (c.unicode_char()?, c.loose_bounds().ok()?);
                let b = R {
                    x0: r.left().value,
                    y0: r.bottom().value,
                    x1: r.right().value,
                    y1: r.top().value,
                };
                let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
                let placed = b.w() <= 0.0
                    || b.h() <= 0.0
                    || runs.iter().any(|r| {
                        let pad = r.size;
                        r.text.contains(ch)
                            && x >= r.bounds.x0 - pad
                            && x <= r.bounds.x1 + pad
                            && y >= r.bounds.y0 - pad
                            && y <= r.bounds.y1 + pad
                    });
                (!placed).then_some((c.index(), b))
            })
            .collect();
        if astray.is_empty() {
            return out;
        }
        walk_objects(p, &mut |leaf| {
            let (Some(t), Some(at)) = (leaf.obj.as_text_object(), leaf.index) else {
                return;
            };
            let Ok(local) = leaf.obj.bounds() else {
                return;
            };
            if at < NESTED {
                return;
            }
            let local = quad_to_r(&local);
            if !astray.iter().any(|(_, b)| b.overlaps(&local)) {
                return;
            }
            let Ok(own) = text.chars_for_object(t) else {
                return;
            };
            for c in own.iter() {
                if astray.iter().any(|(i, _)| *i == c.index()) {
                    out.insert(c.index(), leaf.outer);
                }
            }
        });
        out
    }

    /// Tìm trong một trang. Chuỗi rỗng -> không có kết quả.
    pub fn search_page(&self, page: usize, query: &str, opts: SearchOpts) -> Vec<SearchHit> {
        let q = normalize_query(query, opts);
        if q.is_empty() {
            return vec![];
        }
        search_text(page, &self.page_search_text(page), &q, opts)
    }
}

// ---------------------------------------------------------------- tìm cả tài liệu

/// Tìm toàn tài liệu theo lát thời gian: mỗi lần gọi `step` xử lý một số trang trong ngân sách thời
/// gian rồi trả kết quả mới, để giao diện gọi mỗi khung hình mà không bị treo.
pub struct SearchJob {
    query: Vec<char>,
    opts: SearchOpts,
    next: usize,
    cancel: Arc<AtomicBool>,
    done: bool,
    /// số trang bị bỏ qua vì lỗi nội bộ
    pub skipped: usize,
}

impl SearchJob {
    pub fn new(query: &str, opts: SearchOpts, cancel: Arc<AtomicBool>) -> Self {
        let q = normalize_query(query, opts);
        let done = q.is_empty();
        Self {
            query: q,
            opts,
            next: 0,
            cancel,
            done,
            skipped: 0,
        }
    }

    pub fn done(&self) -> bool {
        self.done
    }

    /// (số trang đã xét, tổng số trang)
    pub fn progress(&self, ed: &Editor) -> (usize, usize) {
        (self.next.min(ed.page_count()), ed.page_count())
    }

    /// Xử lý trang tiếp theo cho tới khi hết `budget` (luôn xử lý ít nhất một trang) hoặc hết tài liệu.
    pub fn step(&mut self, ed: &Editor, budget: Duration) -> Vec<SearchHit> {
        let mut hits = vec![];
        if self.done {
            return hits;
        }
        let t0 = Instant::now();
        let n = ed.page_count();
        while self.next < n {
            if self.cancel.load(Ordering::Relaxed) {
                self.done = true;
                return hits;
            }
            let page = self.next;
            self.next += 1;
            // panic ở một trang không được giết app: bỏ trang đó, đi tiếp
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                search_text(page, &ed.page_search_text(page), &self.query, self.opts)
            }));
            match r {
                Ok(mut h) => hits.append(&mut h),
                Err(_) => self.skipped += 1,
            }
            if t0.elapsed() >= budget {
                break;
            }
        }
        if self.next >= n {
            self.done = true;
        }
        hits
    }
}

pub(super) type SearchCache = std::cell::RefCell<HashMap<usize, (u64, Arc<PageText>)>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    fn count(text: &str, q: &str, opts: SearchOpts) -> usize {
        let (norm, _) = normalize(&chars(text), opts);
        find_matches(&norm, &normalize_query(q, opts), opts).len()
    }

    #[test]
    fn nfc_nfd_giong_nhau() {
        let o = SearchOpts::default();
        let nfc = "Vi\u{1EC7}t Nam"; // ệ dựng sẵn
        let nfd1 = "Vie\u{302}\u{323}t Nam"; // e + mũ + nặng
        let nfd2 = "Vie\u{323}\u{302}t Nam"; // e + nặng + mũ (thứ tự Unicode chuẩn)
        let a = normalize(&chars(nfc), o).0;
        assert_eq!(a, normalize(&chars(nfd1), o).0);
        assert_eq!(a, normalize(&chars(nfd2), o).0);
        assert_eq!(count(nfd2, nfc, o), 1);
        assert_eq!(count(nfc, nfd1, o), 1);
    }

    #[test]
    fn hoa_thuong() {
        assert_eq!(
            count("Hà Nội, HÀ NỘI, hà nội", "hà nội", SearchOpts::default()),
            3
        );
        let mc = SearchOpts {
            match_case: true,
            ..Default::default()
        };
        assert_eq!(count("Hà Nội, HÀ NỘI, hà nội", "hà nội", mc), 1);
        assert_eq!(count("Hà Nội, HÀ NỘI, hà nội", "HÀ NỘI", mc), 1);
    }

    #[test]
    fn bo_dau() {
        let ig = SearchOpts {
            ignore_marks: true,
            ..Default::default()
        };
        assert_eq!(count("Việt Nam, viet, VIỆT", "viet", ig), 3);
        assert_eq!(count("Đường đi", "duong di", ig), 1);
        assert_eq!(count("Việt", "viet", SearchOpts::default()), 0);
        // gõ có dấu vẫn khớp chữ không dấu khi bỏ dấu
        assert_eq!(count("viet nam", "việt", ig), 1);
        // NFD cũng bỏ dấu được
        assert_eq!(count("Vie\u{302}\u{323}t", "viet", ig), 1);
    }

    #[test]
    fn khong_khop_giua_dau() {
        // "e" không được khớp phần chữ gốc của "ệ"
        assert_eq!(count("Việt", "e", SearchOpts::default()), 0);
        assert_eq!(count("Viet", "e", SearchOpts::default()), 1);
        // "ê" không khớp "ệ" (khác dấu thanh)
        assert_eq!(count("Việt", "viêt", SearchOpts::default()), 0);
    }

    #[test]
    fn khoang_trang_va_xuong_dong() {
        let o = SearchOpts::default();
        assert_eq!(count("Cộng  hoà\nxã\u{A0}hội", "hoà xã hội", o), 1);
        assert_eq!(count("  a   b  ", "a b", o), 1);
        // chuỗi tìm cũng được gọn khoảng trắng
        assert_eq!(count("a b", "  a \t b ", o), 1);
    }

    #[test]
    fn gach_noi_cuoi_dong() {
        let o = SearchOpts::default();
        assert_eq!(count("Cộng-\nhoà", "cộnghoà", o), 1);
        assert_eq!(count("Cộng-\r\nhoà", "cộnghoà", o), 1);
        assert_eq!(count("Cộng\u{2}\nhoà", "cộnghoà", o), 1);
        // "-" thật (dòng sau viết hoa / không xuống dòng) giữ nguyên
        assert_eq!(count("A-\nB", "a-b", o), 0);
        assert_eq!(count("A-B", "a-b", o), 1);
    }

    #[test]
    fn ca_tu() {
        let w = SearchOpts {
            whole_word: true,
            ..Default::default()
        };
        assert_eq!(count("mua nhà, nhà mới, nhàn", "nhà", w), 2);
        assert_eq!(
            count("mua nhà, nhà mới, nhàn", "nhà", SearchOpts::default()),
            3
        );
        assert_eq!(count("tòa nhà.", "nhà", w), 1);
    }

    #[test]
    fn nhieu_ket_qua_va_rong() {
        let o = SearchOpts::default();
        assert_eq!(count("aaaa", "aa", o), 2); // không chồng nhau
        assert_eq!(count("abc abc abc", "abc", o), 3);
        assert_eq!(count("abc", "", o), 0);
        assert_eq!(count("abc", "   ", o), 0);
        assert_eq!(count("", "a", o), 0);
    }

    #[test]
    fn map_chi_so_goc() {
        let t = chars("a-\nb  Việt");
        let o = SearchOpts::default();
        let (norm, map) = normalize(&t, o);
        let q = normalize_query("việt", o);
        let m = find_matches(&norm, &q, o);
        assert_eq!(m.len(), 1);
        let (s, e) = m[0];
        assert_eq!(map[s], 6); // chữ V... "a-\nb  " dài 6 ký tự gốc, nhưng "-\n" bỏ đi: "V" ở chỉ số 6
        assert_eq!(map[e - 1], 9); // "t"
        assert_eq!(t[map[s]], 'V');
        assert_eq!(t[map[e - 1]], 't');
    }

    fn b(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<R> {
        Some(R { x0, y0, x1, y1 })
    }

    #[test]
    fn rect_xuong_dong() {
        // "ab" cuối dòng 1, "cd" đầu dòng 2 (dòng 2 ở thấp hơn, bắt đầu lại từ trái)
        let ch = chars("ab cd");
        let boxes = vec![
            b(80.0, 100.0, 90.0, 112.0),
            b(90.0, 100.0, 100.0, 112.0),
            None,
            b(10.0, 84.0, 20.0, 96.0),
            b(20.0, 84.0, 30.0, 96.0),
        ];
        let r = rects_for_range(&ch, &boxes, 0, 4);
        assert_eq!(r.len(), 2);
        assert_eq!(
            r[0],
            R {
                x0: 80.0,
                y0: 100.0,
                x1: 100.0,
                y1: 112.0
            }
        );
        assert_eq!(
            r[1],
            R {
                x0: 10.0,
                y0: 84.0,
                x1: 30.0,
                y1: 96.0
            }
        );
        // một dòng: một hình
        assert_eq!(rects_for_range(&ch, &boxes, 0, 1).len(), 1);
    }

    #[test]
    fn rect_chu_doc() {
        // chữ xoay 90°: các ký tự xếp dọc, vẫn là một hình
        let ch = chars("abc");
        let boxes = vec![
            b(10.0, 10.0, 22.0, 20.0),
            b(10.0, 20.0, 22.0, 30.0),
            b(10.0, 30.0, 22.0, 40.0),
        ];
        assert_eq!(
            rects_for_range(&ch, &boxes, 0, 2),
            vec![R {
                x0: 10.0,
                y0: 10.0,
                x1: 22.0,
                y1: 40.0
            }]
        );
    }

    #[test]
    fn snippet_gon() {
        let ch = chars("một  hai\nba bốn");
        let s = snippet_around(&ch, 5, 7);
        assert_eq!(s, "một hai ba bốn");
        let long: Vec<char> = "x".repeat(100).chars().collect();
        let s = snippet_around(&long, 50, 51);
        assert!(s.starts_with('…') && s.ends_with('…'));
    }

    // ------------------------------------------------------------ có PDFium

    fn editor() -> Option<Editor> {
        let pdfium = match init_pdfium() {
            Ok(p) => p,
            Err(_) => {
                eprintln!("bỏ qua: không tải được PDFium");
                return None;
            }
        };
        let mut ed = Editor::new_empty(pdfium).ok()?;
        ed.insert_blank(0).ok()?;
        Some(ed)
    }

    fn add_text(ed: &mut Editor, page: usize, x: f32, y: f32, s: &str) {
        let font = ed.doc.fonts_mut().helvetica();
        let mut t =
            PdfPageTextObject::new(&ed.doc, s, font, PdfPoints::new(12.0)).expect("tạo chữ");
        t.translate(PdfPoints::new(x), PdfPoints::new(y))
            .expect("dời chữ");
        let mut p = ed.doc.pages().get(page as i32).expect("trang");
        p.objects_mut().add_text_object(t).expect("thêm chữ");
        p.regenerate_content().expect("ghi nội dung");
        ed.bump(page);
    }

    #[test]
    fn pdf_tim_thay_dung_cho() {
        let Some(mut ed) = editor() else { return };
        add_text(&mut ed, 0, 72.0, 700.0, "Hello World Hello");
        let hits = ed.search_page(0, "world", SearchOpts::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rects.len(), 1);
        let r = hits[0].rects[0];
        assert!(
            r.x0 >= 72.0 && r.x1 <= 72.0 + 200.0 && r.y0 >= 690.0 && r.y1 <= 720.0,
            "{r:?}"
        );
        assert!(hits[0].snippet.contains("Hello World"));
        assert_eq!(ed.search_page(0, "hello", SearchOpts::default()).len(), 2);
        assert_eq!(
            ed.search_page(
                0,
                "hello",
                SearchOpts {
                    match_case: true,
                    ..Default::default()
                }
            )
            .len(),
            0
        );
        assert!(ed.search_page(0, "", SearchOpts::default()).is_empty());
    }

    #[test]
    fn pdf_trang_xoay_van_trong_trang() {
        let Some(mut ed) = editor() else { return };
        add_text(&mut ed, 0, 72.0, 700.0, "Needle");
        ed.rotate_pages(&[0], true).expect("xoay");
        let hits = ed.search_page(0, "needle", SearchOpts::default());
        assert_eq!(hits.len(), 1);
        let g = ed.geom(0).expect("geom");
        let d = hits[0].rects[0].transform(&g.to_disp);
        assert!(
            d.x0 >= 0.0 && d.y0 >= 0.0 && d.x1 <= g.disp_w && d.y1 <= g.disp_h,
            "{d:?} trong {}x{}",
            g.disp_w,
            g.disp_h
        );
        // chữ vẫn có kích thước (không bị méo thành điểm)
        assert!(d.w() > 1.0 && d.h() > 1.0);
    }

    #[test]
    fn pdf_dem_het_hieu_luc_khi_trang_doi() {
        let Some(mut ed) = editor() else { return };
        add_text(&mut ed, 0, 72.0, 700.0, "alpha");
        assert_eq!(ed.search_page(0, "alpha", SearchOpts::default()).len(), 1);
        assert_eq!(ed.search_page(0, "beta", SearchOpts::default()).len(), 0);
        add_text(&mut ed, 0, 72.0, 600.0, "beta");
        assert_eq!(ed.search_page(0, "beta", SearchOpts::default()).len(), 1);
    }

    #[test]
    fn pdf_tim_ca_tai_lieu_va_huy() {
        let Some(mut ed) = editor() else { return };
        for i in 1..6 {
            ed.insert_blank(i).expect("trang mới");
        }
        for p in [1usize, 3, 5] {
            add_text(&mut ed, p, 72.0, 700.0, "target here");
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let mut job = SearchJob::new("target", SearchOpts::default(), cancel.clone());
        let mut all = vec![];
        while !job.done() {
            all.extend(job.step(&ed, Duration::ZERO)); // luôn xử lý ít nhất 1 trang mỗi lần
        }
        assert_eq!(
            all.iter().map(|h| h.page).collect::<Vec<_>>(),
            vec![1, 3, 5]
        );
        assert_eq!(job.progress(&ed), (6, 6));

        let mut job = SearchJob::new("target", SearchOpts::default(), cancel.clone());
        let first = job.step(&ed, Duration::ZERO);
        assert_eq!(job.progress(&ed).0, 1);
        cancel.store(true, Ordering::Relaxed);
        assert!(job.step(&ed, Duration::from_secs(1)).is_empty());
        assert!(job.done());
        assert!(first.is_empty());

        // chuỗi rỗng: xong ngay
        assert!(
            SearchJob::new(
                "  ",
                SearchOpts::default(),
                Arc::new(AtomicBool::new(false))
            )
            .done()
        );
    }
}
