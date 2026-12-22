//! Dàn trang: ký tự → từ → đoạn dòng → thứ tự đọc (XY-cut) → khối IR (đoạn văn, danh sách, bảng,
//! ảnh), rồi bước cả tài liệu (`finalize`): tiêu đề theo cỡ chữ, bỏ header/footer lặp lại.
//!
//! Mọi toạ độ là point trong không gian hiển thị (gốc trên-trái, y hướng xuống, đã xoay).

use super::extract::{FontInfo, RawChar, RawPage, RawWord, Seg};
use super::ir::{
    Align, BBox, Block, Document, Heading, ImageBlock, List, ListItem, Page, Paragraph, Span,
    TextLine, union_all,
};
use super::tables;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    /// bỏ dòng chỉ có số trang ở lề trên/dưới
    pub drop_page_numbers: bool,
    /// dò bảng (có kẻ và không kẻ)
    pub tables: bool,
    /// giữ ảnh nhúng
    pub images: bool,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        LayoutOptions {
            drop_page_numbers: true,
            tables: true,
            images: true,
        }
    }
}

/// Một từ đã dàn (từ ký tự PDF hoặc từ OCR).
#[derive(Clone, Debug, Default)]
pub struct Word {
    pub text: String,
    pub bbox: BBox,
    pub baseline: f32,
    pub size: f32,
    pub font: u16,
    pub color: [u8; 3],
    pub underline: bool,
}

/// Một đoạn dòng: các từ liền nhau trên cùng một dòng (dòng bị tách ở khoảng trống rộng).
#[derive(Clone, Debug, Default)]
pub struct LineSeg {
    pub words: Vec<Word>,
    pub bbox: BBox,
    pub baseline: f32,
    pub size: f32,
}

impl LineSeg {
    pub(crate) fn new(words: Vec<Word>) -> Self {
        let bbox = union_all(words.iter().map(|w| &w.bbox)).unwrap_or_default();
        // cỡ chữ và đường chân theo số ký tự (chữ chiếm đa số)
        let mut best = (0.0f32, 0usize, 0.0f32);
        for w in &words {
            let n = w.text.chars().count();
            if n > best.1 {
                best = (w.size, n, w.baseline);
            }
        }
        LineSeg {
            words,
            bbox,
            baseline: best.2,
            size: best.0.max(1.0),
        }
    }
    pub fn text(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub(crate) fn chars(&self) -> usize {
        self.words.iter().map(|w| w.text.chars().count()).sum()
    }
}

fn median(v: &mut [f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

// ------------------------------------------------------------------ ký tự → từ → đoạn dòng

/// Gom các phần tử (khung, đường chân, cỡ) thành hàng ngang. Trả về chỉ số theo từng hàng,
/// hàng xếp trên xuống, mỗi hàng trái sang phải.
fn group_rows(items: &[(BBox, f32, f32)]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        items[a]
            .0
            .cy()
            .total_cmp(&items[b].0.cy())
            .then(items[a].0.x0.total_cmp(&items[b].0.x0))
    });
    // (khung hàng, đường chân, cỡ, phần tử)
    let mut rows: Vec<(BBox, f32, f32, Vec<usize>)> = vec![];
    for i in order {
        let (b, base, size) = items[i];
        let hit = rows.iter().rposition(|(rb, rbase, rsize, _)| {
            let tol = rsize.max(size) * 0.5;
            (rbase - base).abs() <= tol && rb.v_overlap(&b) >= 0.4 * rb.h().min(b.h())
        });
        match hit {
            Some(k) => {
                let r = &mut rows[k];
                r.0 = r.0.union(&b);
                r.3.push(i);
                // đường chân theo phần tử cỡ lớn nhất
                if size > r.2 {
                    r.1 = base;
                    r.2 = size;
                }
            }
            None => rows.push((b, base, size, vec![i])),
        }
    }
    rows.sort_by(|a, b| a.0.cy().total_cmp(&b.0.cy()));
    rows.into_iter()
        .map(|(_, _, _, mut v)| {
            v.sort_by(|&a, &b| items[a].0.x0.total_cmp(&items[b].0.x0));
            v
        })
        .collect()
}

/// Các dòng chữ của một nhóm từ (ô bảng): gom hàng trên → dưới, từ trái → phải.
pub(crate) fn words_to_lines(words: &[Word], fonts: &[FontInfo]) -> Vec<TextLine> {
    let items: Vec<(BBox, f32, f32)> = words.iter().map(|w| (w.bbox, w.baseline, w.size)).collect();
    group_rows(&items)
        .into_iter()
        .map(|row| {
            seg_line(
                &LineSeg::new(row.iter().map(|&i| words[i].clone()).collect()),
                fonts,
            )
        })
        .collect()
}

/// Một đoạn dòng → dòng chữ có kiểu (font, cỡ, đậm, màu…).
pub(crate) fn seg_line(l: &LineSeg, fonts: &[FontInfo]) -> TextLine {
    Ctx {
        fonts,
        pitch: 1.2,
        list_xs: Default::default(),
    }
    .to_text_line(l)
}

/// Ký tự → từ (theo hàng). Chữ giả đậm (vẽ chồng hai lần) chỉ lấy một lần.
pub fn words_from_chars(chars: &[RawChar]) -> Vec<Word> {
    let items: Vec<(BBox, f32, f32)> = chars.iter().map(|c| (c.bbox, c.baseline, c.size)).collect();
    let mut out = vec![];
    for row in group_rows(&items) {
        let mut cur: Option<Word> = None;
        let mut prev: Option<&RawChar> = None;
        for &i in &row {
            let c = &chars[i];
            if let Some(p) = prev
                && p.c == c.c
                && (p.bbox.x0 - c.bbox.x0).abs() < c.size * 0.15
                && (p.baseline - c.baseline).abs() < c.size * 0.15
            {
                continue;
            }
            let gap = prev.map(|p| c.bbox.x0 - p.bbox.x1).unwrap_or(0.0);
            let brk = c.c.is_whitespace()
                || c.space_before
                || gap > c.size * 0.18
                || gap < -c.size * 0.6
                || prev.is_some_and(|p| p.invisible != c.invisible);
            if brk && let Some(w) = cur.take() {
                out.push(w);
            }
            prev = Some(c);
            if c.c.is_whitespace() {
                continue;
            }
            match &mut cur {
                Some(w) => {
                    w.text.push(c.c);
                    w.bbox = w.bbox.union(&c.bbox);
                }
                None => {
                    cur = Some(Word {
                        text: c.c.to_string(),
                        bbox: c.bbox,
                        baseline: c.baseline,
                        size: c.size,
                        font: c.font,
                        color: c.color,
                        underline: false,
                    })
                }
            }
        }
        if let Some(w) = cur.take() {
            out.push(w);
        }
    }
    out
}

fn raw_word(w: &RawWord) -> Word {
    Word {
        text: w.text.clone(),
        bbox: w.bbox,
        baseline: w.bbox.y1 - w.bbox.h() * 0.2,
        size: w.size,
        font: w.font,
        color: w.color,
        underline: false,
    }
}

/// Từ → đoạn dòng: gom hàng, tách hàng ở khoảng trống rộng (cột, ô bảng không kẻ) hoặc ở đường
/// kẻ dọc cắt ngang hàng.
pub fn segments(words: Vec<Word>, vrules: &[Seg]) -> Vec<LineSeg> {
    let items: Vec<(BBox, f32, f32)> = words.iter().map(|w| (w.bbox, w.baseline, w.size)).collect();
    let mut out = vec![];
    for row in group_rows(&items) {
        let ws: Vec<&Word> = row.iter().map(|&i| &words[i]).collect();
        let size = ws.iter().map(|w| w.size).fold(0.0, f32::max).max(1.0);
        let mut gaps: Vec<f32> = ws
            .windows(2)
            .map(|p| p[1].bbox.x0 - p[0].bbox.x1)
            .filter(|g| *g < size * 1.2)
            .collect();
        let word_gap = median(&mut gaps).unwrap_or(size * 0.3).max(size * 0.15);
        let split_at = size.max(word_gap * 2.2);
        let mut cur: Vec<Word> = vec![];
        for w in ws {
            if let Some(p) = cur.last() {
                let gap = w.bbox.x0 - p.bbox.x1;
                let crosses = vrules.iter().any(|r| {
                    r.x0 > p.bbox.x1 - 0.5
                        && r.x0 < w.bbox.x0 + 0.5
                        && r.y0 <= w.bbox.cy()
                        && r.y1 >= w.bbox.cy()
                });
                if gap > split_at || crosses {
                    out.push(LineSeg::new(std::mem::take(&mut cur)));
                }
            }
            cur.push(w.clone());
        }
        if !cur.is_empty() {
            out.push(LineSeg::new(cur));
        }
    }
    out
}

/// Gạch chân: đường kẻ ngang ngay dưới đường chân chữ, dài cỡ từ.
fn mark_underlines(lines: &mut [LineSeg], hsegs: &[Seg]) -> Vec<bool> {
    let mut used = vec![false; hsegs.len()];
    for l in lines.iter_mut() {
        let lw = l.bbox.w();
        for w in &mut l.words {
            for (k, s) in hsegs.iter().enumerate() {
                let dy = s.y0 - w.baseline;
                let cover = (s.x1.min(w.bbox.x1) - s.x0.max(w.bbox.x0)).max(0.0);
                if dy >= -0.5
                    && dy <= w.size * 0.3
                    && cover >= w.bbox.w() * 0.8
                    && (s.x1 - s.x0) <= lw * 1.3 + 4.0
                {
                    w.underline = true;
                    used[k] = true;
                }
            }
        }
    }
    used
}

// ------------------------------------------------------------------ số trang

/// "12", "- 3 -", "Page 2", "Page 2 of 9", "Trang 3/10", "3/10", "iv".
pub fn is_page_number(s: &str) -> bool {
    let t = s
        .trim()
        .trim_matches(|c: char| c == '-' || c == '–' || c == '—' || c.is_whitespace())
        .to_lowercase();
    if t.is_empty() || t.len() > 24 {
        return false;
    }
    let rest = ["page", "trang", "tr."]
        .iter()
        .find_map(|p| t.strip_prefix(p))
        .map(str::trim)
        .unwrap_or(&t);
    let nums: Vec<&str> = rest
        .split(|c: char| c == '/' || c.is_whitespace())
        .filter(|x| !x.is_empty() && *x != "of" && *x != "trên")
        .collect();
    if nums.is_empty() || nums.len() > 2 {
        return false;
    }
    let roman = |x: &str| x.len() <= 5 && x.chars().all(|c| "ivxlc".contains(c));
    nums.iter().all(|x| {
        (x.len() <= 4 && x.chars().all(|c| c.is_ascii_digit())) || (nums.len() == 1 && roman(x))
    })
}

// ------------------------------------------------------------------ thứ tự đọc (XY-cut)

/// Phần tử để sắp thứ tự đọc.
#[derive(Clone, Copy, Debug)]
struct Item {
    bbox: BBox,
    chars: usize,
}

/// Sắp theo hàng (chồng nhau theo chiều dọc) rồi trái sang phải.
fn sort_reading(items: &[Item], idx: &mut Vec<usize>) {
    let boxes: Vec<(BBox, f32, f32)> = idx
        .iter()
        .map(|&i| (items[i].bbox, items[i].bbox.y1, items[i].bbox.h()))
        .collect();
    let rows = group_rows(&boxes);
    let v: Vec<usize> = rows.into_iter().flatten().map(|k| idx[k]).collect();
    *idx = v;
}

/// Các nhóm tách được bằng khe trống theo trục (x nếu `vertical`, ngược lại y), khe ≥ `min_gap`.
fn split_gaps(items: &[Item], idx: &[usize], vertical: bool, min_gap: f32) -> Vec<Vec<usize>> {
    let lo = |i: usize| {
        if vertical {
            items[i].bbox.x0
        } else {
            items[i].bbox.y0
        }
    };
    let hi = |i: usize| {
        if vertical {
            items[i].bbox.x1
        } else {
            items[i].bbox.y1
        }
    };
    let mut v = idx.to_vec();
    v.sort_by(|&a, &b| lo(a).total_cmp(&lo(b)));
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut end = f32::MIN;
    for i in v {
        if groups.is_empty() || lo(i) > end + min_gap {
            groups.push(vec![i]);
        } else if let Some(g) = groups.last_mut() {
            g.push(i);
        }
        end = end.max(hi(i));
    }
    groups
}

/// Các nhóm cạnh nhau theo chiều ngang trông như bảng (nhãn | giá trị): phần tử ngắn và thẳng hàng.
fn looks_tabular(items: &[Item], groups: &[Vec<usize>]) -> bool {
    if groups.iter().any(|g| g.len() < 2) {
        return false;
    }
    let mut lens: Vec<f32> = groups
        .iter()
        .flatten()
        .map(|&i| items[i].chars as f32)
        .collect();
    if median(&mut lens).unwrap_or(0.0) > 22.0 {
        return false;
    }
    groups.windows(2).all(|p| {
        let (a, b) = (&p[0], &p[1]);
        let (small, big) = if a.len() <= b.len() { (a, b) } else { (b, a) };
        let aligned = small
            .iter()
            .filter(|&&i| {
                big.iter().any(|&j| {
                    items[i].bbox.v_overlap(&items[j].bbox)
                        > 0.5 * items[i].bbox.h().min(items[j].bbox.h())
                })
            })
            .count();
        aligned as f32 >= small.len() as f32 * 0.6
    })
}

/// XY-cut đệ quy: ưu tiên cắt dọc (cột) trừ khi trông như bảng nhãn–giá trị, sau đó cắt ngang.
/// `col`: khung cột chứa nhóm (để tính căn lề). Kết quả: (phần tử, khung cột) theo thứ tự đọc.
fn xy_cut(
    items: &[Item],
    idx: Vec<usize>,
    col: BBox,
    min_col_gap: f32,
    out: &mut Vec<(usize, BBox)>,
    depth: u32,
) {
    if idx.len() <= 1 || depth > 64 {
        let mut idx = idx;
        sort_reading(items, &mut idx);
        out.extend(idx.into_iter().map(|i| (i, col)));
        return;
    }
    let cols = split_gaps(items, &idx, true, min_col_gap);
    if cols.len() > 1 && !looks_tabular(items, &cols) {
        let single_row = {
            let b: Vec<(BBox, f32, f32)> = idx
                .iter()
                .map(|&i| (items[i].bbox, items[i].bbox.y1, items[i].bbox.h()))
                .collect();
            group_rows(&b).len() == 1
        };
        for g in cols {
            // một hàng duy nhất (nhãn … giá trị): giữ khung cột chung để căn lề đúng
            let c = if single_row {
                col
            } else {
                union_all(g.iter().map(|&i| &items[i].bbox)).unwrap_or(col)
            };
            xy_cut(items, g, c, min_col_gap, out, depth + 1);
        }
        return;
    }
    let rows = split_gaps(items, &idx, false, 0.1);
    if rows.len() > 1 {
        for g in rows {
            xy_cut(items, g, col, min_col_gap, out, depth + 1);
        }
        return;
    }
    let mut idx = idx;
    sort_reading(items, &mut idx);
    out.extend(idx.into_iter().map(|i| (i, col)));
}

// ------------------------------------------------------------------ danh sách

/// Ký hiệu đầu dòng của danh sách. Trả về (ký hiệu, có đánh số, phần chữ còn lại của từ đầu).
pub fn list_marker(first: &str, has_more: bool) -> Option<(String, bool, String)> {
    let mut chars = first.chars();
    let c0 = chars.next()?;
    let bullet =
        |c: char| "•◦▪▫●○■□◆◇►▶➢➤✓✔·∙‣⁃–—-+*".contains(c) || ('\u{f000}'..='\u{f0ff}').contains(&c);
    if bullet(c0) {
        let rest: String = chars.collect();
        // "-" / "+" / "*" đứng riêng mới là ký hiệu (tránh "-5", "+84"), các ký hiệu khác có thể dính chữ
        if "-+*–—".contains(c0) {
            return (rest.is_empty() && has_more).then(|| (c0.to_string(), false, String::new()));
        }
        if rest.is_empty() && !has_more {
            return None;
        }
        return Some((c0.to_string(), false, rest));
    }
    if !has_more {
        return None;
    }
    // (1)  1.  1)  a)  a.  iv.  1.2.
    let t = first.trim_start_matches('(');
    let enclosed = first.starts_with('(');
    let (body, suf) = match t.char_indices().last() {
        Some((i, c)) if c == '.' || c == ')' => (&t[..i], c),
        _ => return None,
    };
    if enclosed && suf != ')' {
        return None;
    }
    let ok = (!body.is_empty() && body.len() <= 3 && body.chars().all(|c| c.is_ascii_digit()))
        || (body.chars().count() == 1 && body.chars().all(|c| c.is_ascii_alphabetic()))
        || (body.len() <= 5
            && !body.is_empty()
            && (body.chars().all(|c| "ivxlc".contains(c))
                || body.chars().all(|c| "IVXLC".contains(c))))
        || (body.split('.').count() >= 2
            && body
                .split('.')
                .all(|p| !p.is_empty() && p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit())));
    ok.then(|| (first.to_string(), true, String::new()))
}

// ------------------------------------------------------------------ dựng khối

struct Ctx<'a> {
    fonts: &'a [FontInfo],
    /// tỉ lệ khoảng cách đường chân / cỡ chữ điển hình của trang (giãn dòng)
    pitch: f32,
    /// vị trí x các ký hiệu đầu dòng của danh sách đang mở (thang cấp lồng)
    list_xs: std::cell::RefCell<Vec<f32>>,
}

impl Ctx<'_> {
    fn font(&self, i: u16) -> FontInfo {
        self.fonts.get(i as usize).cloned().unwrap_or_default()
    }
    fn bold_line(&self, l: &LineSeg) -> bool {
        l.words.iter().all(|w| self.font(w.font).bold)
    }
    fn italic_line(&self, l: &LineSeg) -> bool {
        l.words.iter().all(|w| self.font(w.font).italic)
    }
    fn to_text_line(&self, l: &LineSeg) -> TextLine {
        let mut spans: Vec<Span> = vec![];
        let mut tabs = vec![];
        for (k, w) in l.words.iter().enumerate() {
            let f = self.font(w.font);
            let mut text = w.text.clone();
            if let Some(next) = l.words.get(k + 1) {
                if next.bbox.x0 - w.bbox.x1 > w.size * 1.0 {
                    text.push('\t');
                    tabs.push(next.bbox.x0);
                } else {
                    text.push(' ');
                }
            }
            let s = Span {
                text,
                size: (w.size * 2.0).round() / 2.0,
                bold: f.bold,
                italic: f.italic,
                underline: w.underline,
                color: w.color,
                font: f.name.clone(),
                serif: f.serif,
                fixed: f.fixed,
            };
            match spans.last_mut() {
                Some(p) if p.same_style(&s) => p.text.push_str(&s.text),
                _ => spans.push(s),
            }
        }
        TextLine {
            spans,
            bbox: l.bbox,
            tabs,
        }
    }
}

/// Đoạn đang gom.
struct Acc {
    lines: Vec<LineSeg>,
    col: BBox,
    /// (ký hiệu, có số, x chữ sau ký hiệu, x ký hiệu)
    marker: Option<(String, bool, f32, f32)>,
    space_before: f32,
}

impl Acc {
    fn last(&self) -> &LineSeg {
        &self.lines[self.lines.len() - 1]
    }
    fn left(&self) -> f32 {
        if self.lines.len() > 1 {
            self.lines[1..]
                .iter()
                .map(|l| l.bbox.x0)
                .fold(f32::MAX, f32::min)
        } else {
            self.lines[0].bbox.x0
        }
    }
}

fn ends_sentence(s: &str) -> bool {
    s.trim_end().ends_with(['.', ':', '!', '?', ';', '。'])
}

/// Dòng `l` có nối tiếp đoạn `a` không.
fn continues(ctx: &Ctx, a: &Acc, l: &LineSeg, col: &BBox) -> bool {
    let prev = a.last();
    if col != &a.col {
        return false;
    }
    let size = prev.size.max(l.size);
    let ratio = prev.size.max(l.size) / prev.size.min(l.size).max(0.5);
    let delta = l.baseline - prev.baseline;
    if ratio > 1.2 || delta <= size * 0.5 || delta > size * (ctx.pitch + 0.45).min(2.6) {
        return false;
    }
    if prev.bbox.h_overlap(&l.bbox) <= 0.0 {
        return false;
    }
    if ctx.bold_line(prev) != ctx.bold_line(l) && (prev.chars() < 80 || l.chars() < 80) {
        return false;
    }
    if ctx.italic_line(prev) != ctx.italic_line(l) && (prev.chars() < 80 || l.chars() < 80) {
        return false;
    }
    // khoảng cách dòng giãn hẳn so với các dòng trước của đoạn: đoạn mới (giãn sau đoạn)
    if let [.., a2, a1] = a.lines.as_slice() {
        let inner = a1.baseline - a2.baseline;
        if inner > 0.0 && delta > inner * 1.25 + 0.5 {
            return false;
        }
    }
    let first = l.words.first().map(|w| w.text.as_str()).unwrap_or("");
    if list_marker(first, l.words.len() > 1).is_some()
        && (a.marker.is_some() || l.bbox.x0 <= a.left() + size * 2.0)
    {
        return false;
    }
    let colw = col.w().max(1.0);
    // dòng trước kết thúc sớm ở cuối câu: hết đoạn
    if prev.bbox.x1 < col.x1 - colw * 0.25
        && ends_sentence(&prev.text())
        && !a.lines.is_empty()
        && prev.bbox.w() < colw * 0.75
    {
        return false;
    }
    match &a.marker {
        Some((_, _, text_x, _)) => {
            l.bbox.x0 >= text_x - size * 0.8 && l.bbox.x0 <= text_x + size * 3.0
        }
        None => {
            let left = a.left();
            if a.lines.len() == 1 {
                // dòng đầu thụt vào, dòng sau sát lề; hoặc cùng lề
                let x0 = a.lines[0].bbox.x0;
                l.bbox.x0 >= x0 - size * 6.0 && l.bbox.x0 <= x0 + size * 0.8
            } else {
                // dòng thụt đầu mới = đoạn mới
                l.bbox.x0 >= left - size * 0.8 && l.bbox.x0 <= left + size * 0.8
            }
        }
    }
}

fn alignment(lines: &[LineSeg], col: &BBox) -> Align {
    let w = col.w().max(1.0);
    let tol = (w * 0.02).max(2.0);
    if lines.len() == 1 {
        let l = &lines[0].bbox;
        if (l.cx() - col.cx()).abs() < w * 0.04 && l.w() < w * 0.85 && l.x0 - col.x0 > w * 0.06 {
            return Align::Center;
        }
        if (col.x1 - l.x1).abs() < tol && l.x0 - col.x0 > w * 0.3 {
            return Align::Right;
        }
        return Align::Left;
    }
    let spread = |f: &dyn Fn(&BBox) -> f32, ls: &[LineSeg]| {
        let v: Vec<f32> = ls.iter().map(|l| f(&l.bbox)).collect();
        v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min)
    };
    let body = &lines[1..];
    let lefts = spread(&|b: &BBox| b.x0, body);
    let rights = spread(&|b: &BBox| b.x1, &lines[..lines.len() - 1]);
    let centers = spread(&|b: &BBox| b.cx(), lines);
    if lefts > tol && centers < tol * 1.5 {
        return Align::Center;
    }
    if lefts > tol && rights < tol {
        return Align::Right;
    }
    if rights < tol
        && lines.len() >= 3
        && lines[..lines.len() - 1]
            .iter()
            .all(|l| l.bbox.w() > w * 0.85)
    {
        // các dòng (trừ dòng cuối) đều kéo hết khung, khoảng cách từ giãn đều
        return Align::Justify;
    }
    Align::Left
}

fn flush(ctx: &Ctx, acc: Acc, blocks: &mut Vec<Block>) {
    let lines: Vec<TextLine> = acc.lines.iter().map(|l| ctx.to_text_line(l)).collect();
    let bbox = union_all(acc.lines.iter().map(|l| &l.bbox)).unwrap_or_default();
    if let Some((marker, ordered, text_x, marker_x)) = acc.marker {
        // bỏ ký hiệu khỏi dòng đầu
        let mut lines = lines;
        if let Some(first) = lines.first_mut() {
            strip_marker(first, &marker);
        }
        let item = ListItem {
            marker,
            level: 0,
            ordered,
            lines,
        };
        let size = acc.lines[0].size;
        match blocks.last_mut() {
            Some(Block::List(l))
                if (bbox.y0 - l.bbox.y1) < size * (ctx.pitch + 1.2)
                    && marker_x >= acc.col.x0 + l.indent - size * 0.8 =>
            {
                // cấp = thứ hạng của vị trí ký hiệu trong các vị trí đã gặp (lệch < 0.5em coi như một)
                let mut xs = ctx.list_xs.borrow_mut();
                if !xs.iter().any(|x| (x - marker_x).abs() < size * 0.5) {
                    xs.push(marker_x);
                    xs.sort_by(f32::total_cmp);
                }
                let lv = xs
                    .iter()
                    .filter(|x| **x < marker_x - size * 0.5)
                    .count()
                    .min(8) as u8;
                l.items.push(ListItem { level: lv, ..item });
                l.bbox = l.bbox.union(&bbox);
            }
            _ => {
                *ctx.list_xs.borrow_mut() = vec![marker_x];
                blocks.push(Block::List(List {
                    ordered,
                    items: vec![item],
                    bbox,
                    indent: (marker_x - acc.col.x0).max(0.0),
                    space_before: acc.space_before,
                }))
            }
        }
        let _ = text_x;
        return;
    }
    let align = alignment(&acc.lines, &acc.col);
    let left = acc.left();
    let (indent, first_indent) = match align {
        Align::Left | Align::Justify => {
            let ind = (left - acc.col.x0).max(0.0);
            let fi = acc.lines[0].bbox.x0 - left;
            (
                if ind < 2.0 { 0.0 } else { ind },
                if fi.abs() < 2.0 { 0.0 } else { fi },
            )
        }
        _ => (0.0, 0.0),
    };
    let mut pitches: Vec<f32> = acc
        .lines
        .windows(2)
        .map(|w| (w[1].baseline - w[0].baseline) / w[0].size.max(1.0))
        .collect();
    let line_pitch = median(&mut pitches).unwrap_or(0.0);
    blocks.push(Block::Paragraph(Paragraph {
        lines,
        bbox,
        align,
        indent,
        first_indent,
        space_before: acc.space_before,
        line_pitch,
    }));
}

/// Bỏ ký hiệu danh sách ở đầu dòng.
fn strip_marker(line: &mut TextLine, marker: &str) {
    if let Some(s) = line.spans.first_mut() {
        let t = s.text.trim_start();
        if let Some(rest) = t.strip_prefix(marker) {
            s.text = rest.trim_start().to_string();
        }
    }
    line.spans.retain(|s| !s.text.is_empty());
    if let Some(s) = line.spans.first_mut() {
        let t = s.text.trim_start().to_string();
        s.text = t;
    }
}

/// Danh sách chỉ một mục đánh số bằng chữ cái / La Mã → đoạn văn thường (ví dụ "A. Nguyễn").
/// Ký hiệu đầu dòng danh sách của dòng: (ký hiệu, có số, x chữ sau ký hiệu, x ký hiệu).
fn marker_of(l: &LineSeg) -> Option<(String, bool, f32, f32)> {
    let first = l.words.first().map(|w| w.text.clone()).unwrap_or_default();
    list_marker(&first, l.words.len() > 1).map(|(m, ordered, rest)| {
        let text_x = if rest.is_empty() {
            l.words.get(1).map(|w| w.bbox.x0).unwrap_or(l.bbox.x0)
        } else {
            l.bbox.x0 + l.size * 0.6
        };
        let m = if rest.is_empty() {
            m
        } else {
            m.chars().next().map(String::from).unwrap_or(m)
        };
        (m, ordered, text_x, l.bbox.x0)
    })
}

fn demote_lonely_lists(blocks: &mut [Block]) {
    for b in blocks.iter_mut() {
        if let Block::List(l) = b
            && l.items.len() == 1
            && l.ordered
            && !l.items[0]
                .marker
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            let it = &l.items[0];
            let mut lines = it.lines.clone();
            if let Some(first) = lines.first_mut() {
                match first.spans.first_mut() {
                    Some(s) => s.text = format!("{} {}", it.marker, s.text),
                    None => first.spans.push(Span::plain(it.marker.clone())),
                }
            }
            *b = Block::Paragraph(Paragraph {
                lines,
                bbox: l.bbox,
                indent: l.indent,
                space_before: l.space_before,
                ..Default::default()
            });
        }
    }
}

/// Dàn một trang thô thành `ir::Page`.
pub fn layout_page(raw: RawPage, opt: &LayoutOptions) -> Page {
    let mut page = Page {
        index: raw.index,
        width: raw.width,
        height: raw.height,
        rotation: raw.rotation,
        raster: raw.raster,
        ..Default::default()
    };
    let has_invisible = raw.chars.iter().any(|c| c.invisible);
    let mut words = words_from_chars(&raw.chars);
    words.extend(raw.words.iter().map(raw_word));
    page.needs_ocr = raw.scan && words.is_empty();
    page.ocr = !raw.words.is_empty();
    let (hsegs, vsegs): (Vec<Seg>, Vec<Seg>) = raw.segs.iter().partition(|s| s.horizontal());
    // bảng có kẻ: lấy từ ra khỏi dòng chảy trước khi dàn đoạn
    let mut found_tables = if opt.tables {
        tables::ruled(&raw.segs, &raw.fills, &mut words, &raw.fonts)
    } else {
        vec![]
    };
    let table_vrules: Vec<Seg> = vsegs
        .iter()
        .filter(|s| {
            found_tables
                .iter()
                .any(|t| t.bbox.grow(2.0).contains_pt(s.x0, (s.y0 + s.y1) / 2.0))
        })
        .copied()
        .collect();
    let mut lines = segments(words, &table_vrules);
    mark_underlines(&mut lines, &hsegs);
    // số trang ở lề trên / dưới
    if opt.drop_page_numbers {
        let band = raw.height * 0.08;
        lines.retain(|l| {
            !((l.bbox.y1 < band || l.bbox.y0 > raw.height - band) && is_page_number(&l.text()))
        });
    }
    if opt.tables {
        found_tables.extend(tables::borderless(&mut lines, &raw.fonts));
    }
    // phần tử: đoạn dòng, bảng, ảnh
    let mut items: Vec<Item> = lines
        .iter()
        .map(|l| Item {
            bbox: l.bbox,
            chars: l.chars(),
        })
        .collect();
    let n_lines = items.len();
    items.extend(found_tables.iter().map(|t| Item {
        bbox: t.bbox,
        chars: 200,
    }));
    let n_text = items.len();
    let area = (raw.width * raw.height).max(1.0);
    let images: Vec<ImageBlock> = if opt.images {
        raw.images
            .into_iter()
            .filter(|im| {
                let a = im.bbox.area();
                // ảnh nền trang scan / nền cả trang không phải hình minh hoạ
                !((raw.scan || has_invisible) && a > area * 0.4) && !(n_text > 0 && a > area * 0.7)
            })
            .map(|im| ImageBlock {
                bbox: im.bbox,
                data: im.data,
                ..Default::default()
            })
            .collect()
    } else {
        vec![]
    };
    // ảnh trong ô bảng (hình đồ cảnh báo…) đi cùng ô chứ không đứng riêng trước / sau bảng
    let images = tables::place_images(&mut found_tables, images);
    items.extend(images.iter().map(|i| Item {
        bbox: i.bbox,
        chars: 200,
    }));
    let mut sizes: Vec<f32> = lines.iter().map(|l| l.size).collect();
    let body = median(&mut sizes).unwrap_or(11.0);
    // khoảng cách dòng điển hình
    let mut ratios: Vec<f32> = vec![];
    for w in lines.windows(2) {
        let d = w[1].baseline - w[0].baseline;
        let s = w[0].size.max(w[1].size);
        if (w[0].size - w[1].size).abs() < s * 0.15
            && w[0].bbox.h_overlap(&w[1].bbox) > 0.0
            && d > s * 0.9
            && d < s * 2.6
        {
            ratios.push(d / s);
        }
    }
    // phân vị thấp: khoảng cách sau đoạn làm số trung vị bị đội lên khi trang ít dòng
    ratios.sort_by(f32::total_cmp);
    let pitch = match ratios.len() {
        0 => 1.2,
        n if n < 4 => ratios[0].min(1.35),
        n => ratios[n / 4],
    }
    .clamp(1.0, 2.2);
    let ctx = Ctx {
        fonts: &raw.fonts,
        pitch,
        list_xs: Default::default(),
    };
    let mut ordered = vec![];
    if let Some(all) = union_all(items.iter().map(|i| &i.bbox)) {
        xy_cut(
            &items,
            (0..items.len()).collect(),
            all,
            (body * 0.9).max(6.0),
            &mut ordered,
            0,
        );
    }
    let mut blocks: Vec<Block> = vec![];
    let mut acc: Option<Acc> = None;
    let mut prev_bottom: Option<f32> = None;
    let mut tables_iter: Vec<Option<super::ir::Table>> =
        found_tables.into_iter().map(Some).collect();
    let mut images_iter: Vec<Option<ImageBlock>> = images.into_iter().map(Some).collect();
    let space =
        |prev: Option<f32>, top: f32| prev.map(|p| (top - p).clamp(0.0, 36.0)).unwrap_or(0.0);
    for (i, col) in ordered {
        if i >= n_lines {
            if let Some(a) = acc.take() {
                flush(&ctx, a, &mut blocks);
            }
            let bbox = items[i].bbox;
            let sb = space(prev_bottom, bbox.y0);
            if i < n_text {
                if let Some(mut t) = tables_iter.get_mut(i - n_lines).and_then(Option::take) {
                    t.space_before = sb;
                    blocks.push(Block::Table(t));
                }
            } else if let Some(mut im) = images_iter.get_mut(i - n_text).and_then(Option::take) {
                im.space_before = sb;
                blocks.push(Block::Image(im));
            }
            prev_bottom = Some(bbox.y1);
            continue;
        }
        let l = lines[i].clone();
        // cùng hàng với dòng trước (nhãn … giá trị): nối bằng tab
        if let Some(a) = acc.as_mut() {
            let last = a.last();
            if last.bbox.v_overlap(&l.bbox) > 0.5 * last.bbox.h().min(l.bbox.h())
                && l.bbox.x0 >= last.bbox.x1 - 1.0
            {
                let k = a.lines.len() - 1;
                let mut merged = a.lines[k].words.clone();
                merged.extend(l.words);
                a.lines[k] = LineSeg::new(merged);
                // "•" đứng riêng rồi mới tới chữ (Word đặt tab sau ký hiệu): nhận lại ký hiệu
                if k == 0 && a.marker.is_none() {
                    a.marker = marker_of(&a.lines[0]);
                }
                prev_bottom = Some(prev_bottom.unwrap_or(f32::MIN).max(l.bbox.y1));
                continue;
            }
        }
        let joins = acc.as_ref().is_some_and(|a| continues(&ctx, a, &l, &col));
        if joins {
            if let Some(a) = acc.as_mut() {
                a.lines.push(l.clone());
            }
        } else {
            if let Some(a) = acc.take() {
                flush(&ctx, a, &mut blocks);
            }
            let marker = marker_of(&l);
            acc = Some(Acc {
                space_before: space(prev_bottom, l.bbox.y0),
                lines: vec![l.clone()],
                col,
                marker,
            });
        }
        prev_bottom = Some(l.bbox.y1);
    }
    if let Some(a) = acc.take() {
        flush(&ctx, a, &mut blocks);
    }
    demote_lonely_lists(&mut blocks);
    // chữ xoay dọc: đoạn riêng ở cuối trang (bỏ chữ mờ / rất to: thường là dấu nước)
    for w in &raw.rotated {
        let light = w.color.iter().map(|&v| v as u32).sum::<u32>() > 3 * 180;
        if w.size > 30.0 || light || w.text.trim().is_empty() {
            continue;
        }
        let f = ctx.font(w.font);
        let span = Span {
            text: w.text.clone(),
            size: w.size,
            bold: f.bold,
            italic: f.italic,
            color: w.color,
            font: f.name,
            ..Default::default()
        };
        blocks.push(Block::Paragraph(Paragraph {
            lines: vec![TextLine {
                spans: vec![span],
                bbox: w.bbox,
                tabs: vec![],
            }],
            bbox: w.bbox,
            ..Default::default()
        }));
    }
    page.blocks = blocks;
    page
}

// ------------------------------------------------------------------ cả tài liệu

/// Cỡ và độ đậm chủ đạo của một khối chữ (theo số ký tự).
fn dominant(lines: &[TextLine]) -> (f32, bool, usize) {
    let mut by: Vec<(f32, usize)> = vec![];
    let mut bold = 0usize;
    let mut total = 0usize;
    for s in lines.iter().flat_map(|l| &l.spans) {
        let n = s.text.chars().filter(|c| !c.is_whitespace()).count();
        total += n;
        if s.bold {
            bold += n;
        }
        match by.iter_mut().find(|(z, _)| (*z - s.size).abs() < 0.3) {
            Some(e) => e.1 += n,
            None => by.push((s.size, n)),
        }
    }
    let size = by.iter().max_by_key(|e| e.1).map(|e| e.0).unwrap_or(0.0);
    (size, total > 0 && bold * 10 >= total * 9, total)
}

fn key_of(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Bước cả tài liệu: bỏ header/footer lặp lại trên nhiều trang, nhận tiêu đề theo cỡ chữ.
fn heading_like(lines: &[TextLine], body: f32) -> bool {
    let (size, bold, _) = dominant(lines);
    lines.len() == 1
        && lines[0].text().chars().count() <= 120
        && (size >= body * 1.18 || (bold && size >= body * 1.06))
}

/// Tách mục "tiêu đề" khỏi danh sách: mục đó thành đoạn (giữ ký hiệu), phần còn lại thành danh sách.
fn split_heading_items(l: List, body: f32, out: &mut Vec<Block>) {
    let mut cur: Vec<ListItem> = vec![];
    let push = |cur: &mut Vec<ListItem>, out: &mut Vec<Block>, ordered: bool, indent: f32| {
        if cur.is_empty() {
            return;
        }
        let min = cur.iter().map(|i| i.level).min().unwrap_or(0);
        let items: Vec<ListItem> = std::mem::take(cur)
            .into_iter()
            .map(|i| ListItem {
                level: i.level - min,
                ..i
            })
            .collect();
        let bbox =
            union_all(items.iter().flat_map(|i| &i.lines).map(|l| &l.bbox)).unwrap_or_default();
        out.push(Block::List(List {
            ordered,
            items,
            bbox,
            indent,
            space_before: 0.0,
        }));
    };
    let mut first = true;
    for it in l.items {
        if heading_like(&it.lines, body) {
            push(&mut cur, out, l.ordered, l.indent);
            let mut lines = it.lines;
            if let Some(s) = lines.first_mut().and_then(|f| f.spans.first_mut()) {
                s.text = format!("{} {}", it.marker, s.text);
            }
            let bbox = union_all(lines.iter().map(|l| &l.bbox)).unwrap_or_default();
            out.push(Block::Paragraph(Paragraph {
                lines,
                bbox,
                space_before: if first { l.space_before } else { 6.0 },
                ..Default::default()
            }));
        } else {
            cur.push(it);
        }
        first = false;
    }
    push(&mut cur, out, l.ordered, l.indent);
}

/// Bước cả tài liệu: bỏ đầu/chân trang lặp lại (nếu `drop_headers`), nhận tiêu đề theo cỡ chữ.
pub fn finalize(doc: &mut Document, drop_headers: bool) {
    // header / footer lặp lại (tài liệu 2 trang: cả hai trang; dài hơn: ≥ 3 trang và ≥ một nửa)
    let n = doc.pages.len();
    if drop_headers && n >= 2 {
        let mut count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for p in &doc.pages {
            let mut seen = std::collections::HashSet::new();
            for b in &p.blocks {
                let bb = b.bbox();
                if matches!(b, Block::Paragraph(_))
                    && (bb.y1 < p.height * 0.1 || bb.y0 > p.height * 0.9)
                {
                    let k = key_of(&b.plain_text());
                    if !k.is_empty() && seen.insert(k.clone()) {
                        *count.entry(k).or_default() += 1;
                    }
                }
            }
        }
        let need = if n == 2 { 2 } else { 3.max(n.div_ceil(2)) };
        for p in &mut doc.pages {
            let h = p.height;
            p.blocks.retain(|b| {
                let bb = b.bbox();
                !(matches!(b, Block::Paragraph(_))
                    && (bb.y1 < h * 0.1 || bb.y0 > h * 0.9)
                    && count
                        .get(&key_of(&b.plain_text()))
                        .is_some_and(|c| *c >= need))
            });
        }
    }
    // cỡ chữ thân bài
    let mut hist: Vec<(f32, usize)> = vec![];
    for b in doc.pages.iter().flat_map(|p| &p.blocks) {
        let lines: Vec<&TextLine> = match b {
            Block::Paragraph(p) => p.lines.iter().collect(),
            Block::List(l) => l.items.iter().flat_map(|i| &i.lines).collect(),
            _ => vec![],
        };
        for s in lines.iter().flat_map(|l| &l.spans) {
            let n = s.text.chars().filter(|c| !c.is_whitespace()).count();
            let z = (s.size * 2.0).round() / 2.0;
            match hist.iter_mut().find(|(k, _)| (*k - z).abs() < 0.01) {
                Some(e) => e.1 += n,
                None => hist.push((z, n)),
            }
        }
    }
    let Some(body) = hist.iter().max_by_key(|e| e.1).map(|e| e.0) else {
        return;
    };
    // mục danh sách to/đậm hơn thân bài ("1. Giới thiệu"): là tiêu đề đánh số, không phải danh sách
    for p in &mut doc.pages {
        let old = std::mem::take(&mut p.blocks);
        for b in old {
            match b {
                Block::List(l) if l.items.iter().any(|it| heading_like(&it.lines, body)) => {
                    split_heading_items(l, body, &mut p.blocks)
                }
                b => p.blocks.push(b),
            }
        }
    }
    // ứng viên tiêu đề
    let mut cands: Vec<(usize, usize, f32)> = vec![];
    for (pi, p) in doc.pages.iter().enumerate() {
        for (bi, b) in p.blocks.iter().enumerate() {
            let Block::Paragraph(par) = b else { continue };
            let text = par.text();
            let letters = text.chars().filter(|c| c.is_alphabetic()).count();
            if par.lines.len() > 3
                || text.chars().count() > 200
                || letters < 2
                || text.trim_end().ends_with([',', ';'])
            {
                continue;
            }
            let (size, bold, _) = dominant(&par.lines);
            let caps = letters >= 4
                && text
                    .chars()
                    .filter(|c| c.is_alphabetic())
                    .all(char::is_uppercase);
            let big = size >= body * 1.18;
            let bold_big = bold && size >= body * 1.06;
            let caps_title = bold && caps && par.lines.len() == 1 && par.align == Align::Center;
            if big || bold_big || caps_title {
                cands.push((pi, bi, if big || bold_big { size } else { body }));
            }
        }
    }
    let total_paras = doc
        .pages
        .iter()
        .flat_map(|p| &p.blocks)
        .filter(|b| matches!(b, Block::Paragraph(_)))
        .count();
    if cands.is_empty() || cands.len() * 2 > total_paras.max(1) + 2 {
        // gần như đoạn nào cũng "to": không phải tiêu đề (ví dụ tài liệu cỡ chữ lớn)
        cands.retain(|c| c.2 >= body * 1.4);
    }
    let mut levels: Vec<f32> = vec![];
    for c in &cands {
        let z = (c.2 * 2.0).round() / 2.0;
        if !levels.iter().any(|l| (*l - z).abs() < 0.6) {
            levels.push(z);
        }
    }
    levels.sort_by(|a, b| b.total_cmp(a));
    for (pi, bi, z) in cands {
        let lv = levels
            .iter()
            .position(|l| (*l - (z * 2.0).round() / 2.0).abs() < 0.6)
            .unwrap_or(levels.len())
            + 1;
        let b = &mut doc.pages[pi].blocks[bi];
        if let Block::Paragraph(p) = b {
            let p = std::mem::take(p);
            *b = Block::Heading(Heading {
                level: (lv as u8).clamp(1, 6),
                lines: p.lines,
                bbox: p.bbox,
                align: p.align,
                space_before: p.space_before,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: char, x: f32, y: f32, size: f32) -> RawChar {
        let w = size * 0.5;
        RawChar {
            c,
            bbox: BBox::new(x, y, x + w, y + size * 1.15),
            baseline: y + size * 0.9,
            size,
            ..Default::default()
        }
    }

    /// Ký tự của một chuỗi đặt từ (x, y), mỗi chữ rộng 0.5 cỡ chữ, dấu cách là ký tự thật.
    fn run(s: &str, x: f32, y: f32, size: f32) -> Vec<RawChar> {
        s.chars()
            .enumerate()
            .map(|(i, c)| ch(c, x + i as f32 * size * 0.5, y, size))
            .collect()
    }

    fn page(chars: Vec<RawChar>) -> RawPage {
        RawPage {
            width: 595.0,
            height: 842.0,
            chars,
            fonts: vec![
                FontInfo::default(),
                FontInfo {
                    bold: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    fn texts(p: &Page) -> Vec<String> {
        p.blocks.iter().map(|b| b.plain_text()).collect()
    }

    #[test]
    fn words_split_on_spaces_and_gaps() {
        let mut c = run("Xin chao", 10.0, 100.0, 10.0);
        // "ban" cách xa nhưng không có dấu cách
        c.extend(run("ban", 10.0 + 8.0 * 5.0 + 3.0, 100.0, 10.0));
        let w = words_from_chars(&c);
        let t: Vec<&str> = w.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(t, ["Xin", "chao", "ban"]);
    }

    #[test]
    fn fake_bold_duplicates_are_dropped() {
        let mut c = run("AB", 10.0, 100.0, 10.0);
        c.extend(run("AB", 10.3, 100.0, 10.0));
        assert_eq!(words_from_chars(&c)[0].text, "AB");
    }

    #[test]
    fn two_columns_read_column_by_column() {
        let mut c = vec![];
        // cột trái x=50, cột phải x=320, mỗi cột 3 dòng dài, cùng đường chân
        for i in 0..3 {
            let y = 100.0 + i as f32 * 14.0;
            c.extend(run(
                &format!("left column line number {i} with words"),
                50.0,
                y,
                10.0,
            ));
            c.extend(run(
                &format!("right column line number {i} with words"),
                320.0,
                y,
                10.0,
            ));
        }
        let p = layout_page(page(c), &LayoutOptions::default());
        assert_eq!(
            texts(&p),
            [
                "left column line number 0 with words left column line number 1 with words left column line number 2 with words",
                "right column line number 0 with words right column line number 1 with words right column line number 2 with words"
            ]
        );
    }

    #[test]
    fn label_value_rows_stay_in_row_order() {
        let mut c = vec![];
        for (i, (k, v)) in [("Ngay:", "01/02"), ("So:", "123"), ("Ten:", "An")]
            .iter()
            .enumerate()
        {
            let y = 100.0 + i as f32 * 30.0;
            c.extend(run(k, 50.0, y, 10.0));
            c.extend(run(v, 300.0, y, 10.0));
        }
        let p = layout_page(
            page(c),
            &LayoutOptions {
                tables: false,
                ..Default::default()
            },
        );
        assert_eq!(texts(&p), ["Ngay:\t01/02", "So:\t123", "Ten:\tAn"]);
    }

    #[test]
    fn paragraphs_split_by_gap_and_indent() {
        let mut c = vec![];
        c.extend(run(
            "First paragraph line one is long enough to fill",
            50.0,
            100.0,
            10.0,
        ));
        c.extend(run("and it continues here.", 50.0, 112.0, 10.0));
        c.extend(run(
            "Second paragraph starts after a gap and",
            50.0,
            140.0,
            10.0,
        ));
        c.extend(run("continues.", 50.0, 152.0, 10.0));
        c.extend(run(
            "Indented third paragraph on next line here",
            70.0,
            164.0,
            10.0,
        ));
        let p = layout_page(page(c), &LayoutOptions::default());
        assert_eq!(p.blocks.len(), 3, "{:?}", texts(&p));
        assert!(texts(&p)[1].ends_with("continues."));
    }

    #[test]
    fn lists_with_levels_and_numbering() {
        let mut c = vec![];
        c.extend(run("1. Mot", 50.0, 100.0, 10.0));
        c.extend(run("2. Hai dong dai", 50.0, 113.0, 10.0));
        c.extend(run("noi tiep", 65.0, 126.0, 10.0));
        c.extend(run("- con", 70.0, 139.0, 10.0));
        c.extend(run("3. Ba", 50.0, 152.0, 10.0));
        let p = layout_page(page(c), &LayoutOptions::default());
        assert_eq!(p.blocks.len(), 1, "{:?}", texts(&p));
        let Block::List(l) = &p.blocks[0] else {
            panic!("không phải danh sách: {:?}", texts(&p))
        };
        let items: Vec<(String, u8, bool, String)> = l
            .items
            .iter()
            .map(|i| {
                (
                    i.marker.clone(),
                    i.level,
                    i.ordered,
                    super::super::ir::join_lines(&i.lines, " "),
                )
            })
            .collect();
        assert_eq!(
            items,
            [
                ("1.".into(), 0, true, "Mot".into()),
                ("2.".into(), 0, true, "Hai dong dai noi tiep".into()),
                ("-".into(), 1, false, "con".into()),
                ("3.".into(), 0, true, "Ba".into())
            ]
        );
    }

    #[test]
    fn markers_are_recognised_conservatively() {
        assert!(list_marker("•", true).is_some());
        assert!(list_marker("•Text", false).is_some());
        assert!(list_marker("a)", true).is_some());
        assert!(list_marker("(3)", true).is_some());
        assert!(list_marker("iv.", true).is_some());
        assert!(list_marker("1.2.", true).is_some());
        assert!(list_marker("-5", true).is_none());
        assert!(list_marker("12.000", true).is_none());
        assert!(list_marker("1.", false).is_none());
        assert!(list_marker("Hello.", true).is_none());
    }

    #[test]
    fn centered_and_right_alignment() {
        let mut c = vec![];
        c.extend(run(
            "A long body line that defines the column width ok",
            50.0,
            100.0,
            10.0,
        ));
        c.extend(run("CENTER", 50.0 + (250.0 - 30.0) / 2.0, 130.0, 10.0));
        c.extend(run("right", 300.0 - 25.0, 160.0, 10.0));
        let p = layout_page(page(c), &LayoutOptions::default());
        let al: Vec<Align> = p
            .blocks
            .iter()
            .map(|b| {
                if let Block::Paragraph(p) = b {
                    p.align
                } else {
                    Align::Left
                }
            })
            .collect();
        assert_eq!(al, [Align::Left, Align::Center, Align::Right]);
    }

    #[test]
    fn page_numbers_are_detected_and_dropped() {
        for s in [
            "12",
            "- 3 -",
            "Page 2",
            "Page 2 of 9",
            "Trang 3/10",
            "3/10",
            "iv",
        ] {
            assert!(is_page_number(s), "{s}");
        }
        for s in ["2024 Report", "Page", "123456", "Tổng 12"] {
            assert!(!is_page_number(s), "{s}");
        }
        let mut c = run("Body text", 50.0, 300.0, 10.0);
        c.extend(run("7", 290.0, 820.0, 9.0));
        let p = layout_page(page(c), &LayoutOptions::default());
        assert_eq!(texts(&p), ["Body text"]);
    }

    #[test]
    fn underline_is_detected() {
        let c = run("Note", 50.0, 100.0, 10.0);
        let base = 100.0 + 9.0;
        let mut raw = page(c);
        raw.segs.push(Seg {
            x0: 50.0,
            y0: base + 1.0,
            x1: 70.0,
            y1: base + 1.0,
        });
        let p = layout_page(
            raw,
            &LayoutOptions {
                tables: false,
                ..Default::default()
            },
        );
        let Block::Paragraph(par) = &p.blocks[0] else {
            panic!()
        };
        assert!(par.lines[0].spans[0].underline);
    }

    #[test]
    fn headings_by_size_and_running_footer_removed() {
        let mk = |big: bool, i: usize| {
            let mut c = vec![];
            if big {
                c.extend(run("Chapter Title", 50.0, 60.0, 20.0));
            }
            c.extend(run("Section heading", 50.0, 120.0, 14.0));
            c.extend(run(
                "Body text of the page that is long enough for body size.",
                50.0,
                150.0,
                10.0,
            ));
            c.extend(run(
                "More body text goes here so the body size is clear.",
                50.0,
                200.0,
                10.0,
            ));
            c.extend(run(&format!("Confidential report {i}"), 50.0, 800.0, 8.0));
            layout_page(page(c), &LayoutOptions::default())
        };
        let mut doc = Document {
            pages: vec![mk(true, 1), mk(false, 2), mk(false, 3)],
        };
        finalize(&mut doc, true);
        let kinds: Vec<String> = doc.pages[0]
            .blocks
            .iter()
            .map(|b| match b {
                Block::Heading(h) => format!("H{}", h.level),
                Block::Paragraph(_) => "P".into(),
                _ => "?".into(),
            })
            .collect();
        assert_eq!(kinds, ["H1", "H2", "P", "P"]);
        assert!(doc.pages.iter().all(|p| {
            !p.blocks
                .iter()
                .any(|b| b.plain_text().contains("Confidential"))
        }));
    }

    #[test]
    fn scan_without_text_needs_ocr() {
        let raw = RawPage {
            width: 600.0,
            height: 800.0,
            scan: true,
            images: vec![super::super::extract::RawImage {
                bbox: BBox::new(0.0, 0.0, 600.0, 800.0),
                data: None,
            }],
            ..Default::default()
        };
        let p = layout_page(raw, &LayoutOptions::default());
        assert!(p.needs_ocr && p.blocks.is_empty());
    }
}
