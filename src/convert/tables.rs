//! Phát hiện bảng (WO-8c).
//!
//! - **Bảng có kẻ**: gộp các nét kẻ ngang/dọc thẳng hàng, nhóm các nét cắt nhau thành lưới, ô gộp
//!   suy ra từ cạnh thiếu nét, chữ gán vào ô theo tâm từ; màu nền ô từ hình tô; căn lề từ vị trí chữ.
//! - **Bảng không kẻ**: nhiều hàng liên tiếp có các khe cột thẳng hàng (không đoạn dòng nào vắt qua
//!   khe), dòng gói (mô tả dài xuống dòng) nhập vào hàng trên. Có chặn nhầm với văn bản hai cột,
//!   danh sách gạch đầu dòng và cặp "nhãn: giá trị".

use super::extract::{Fill, FontInfo, Seg};
use super::ir::{Align, BBox, Cell, ImageBlock, Table, TextLine, VAlign};
use super::layout::{LineSeg, Word, list_marker, seg_line, words_to_lines};

/// sai số gộp nét thẳng hàng (point)
const TOL: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq)]
struct HLine {
    y: f32,
    x0: f32,
    x1: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct VLine {
    x: f32,
    y0: f32,
    y1: f32,
}

/// Gộp các khoảng [a, b] thẳng hàng (cùng toạ độ `k` trong sai số) và nối nhau.
fn merge_collinear(mut v: Vec<(f32, f32, f32)>) -> Vec<(f32, f32, f32)> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut groups: Vec<Vec<(f32, f32, f32)>> = vec![];
    for l in v {
        match groups.last_mut() {
            Some(g) if (l.0 - g[0].0).abs() <= TOL => g.push(l),
            _ => groups.push(vec![l]),
        }
    }
    let mut out = vec![];
    for mut g in groups {
        let k = g.iter().map(|l| l.0).sum::<f32>() / g.len() as f32;
        g.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut cur: Option<(f32, f32)> = None;
        for (_, a, b) in g {
            cur = match cur {
                Some((ca, cb)) if a <= cb + TOL => Some((ca, cb.max(b))),
                Some(c) => {
                    out.push((k, c.0, c.1));
                    Some((a, b))
                }
                None => Some((a, b)),
            };
        }
        if let Some(c) = cur {
            out.push((k, c.0, c.1));
        }
    }
    out
}

fn split_lines(segs: &[Seg]) -> (Vec<HLine>, Vec<VLine>) {
    let mut h = vec![];
    let mut v = vec![];
    for s in segs {
        let (dx, dy) = ((s.x1 - s.x0).abs(), (s.y1 - s.y0).abs());
        if dy <= 1.0 && dx >= 3.0 {
            h.push(((s.y0 + s.y1) / 2.0, s.x0.min(s.x1), s.x0.max(s.x1)));
        } else if dx <= 1.0 && dy >= 3.0 {
            v.push(((s.x0 + s.x1) / 2.0, s.y0.min(s.y1), s.y0.max(s.y1)));
        }
    }
    let h = merge_collinear(h)
        .into_iter()
        .map(|(y, x0, x1)| HLine { y, x0, x1 })
        .collect();
    let v = merge_collinear(v)
        .into_iter()
        .map(|(x, y0, y1)| VLine { x, y0, y1 })
        .collect();
    (h, v)
}

fn find(p: &mut [usize], i: usize) -> usize {
    let mut r = i;
    while p[r] != r {
        r = p[r];
    }
    let mut i = i;
    while p[i] != r {
        let n = p[i];
        p[i] = r;
        i = n;
    }
    r
}

fn union(p: &mut [usize], a: usize, b: usize) {
    let (a, b) = (find(p, a), find(p, b));
    if a != b {
        p[b] = a;
    }
}

/// Gom toạ độ gần nhau (sai số `tol`), trả về giá trị trung bình mỗi cụm, tăng dần.
fn cluster(mut v: Vec<f32>, tol: f32) -> Vec<f32> {
    v.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, usize)> = vec![];
    for x in v {
        match out.last_mut() {
            Some((s, n)) if x - *s / *n as f32 <= tol => {
                *s += x;
                *n += 1;
            }
            _ => out.push((x, 1)),
        }
    }
    out.into_iter().map(|(s, n)| s / n as f32).collect()
}

/// Phần của [a, b] được phủ bởi các khoảng.
fn coverage(spans: impl Iterator<Item = (f32, f32)>, a: f32, b: f32) -> f32 {
    let mut v: Vec<(f32, f32)> = spans
        .map(|(x, y)| (x.max(a), y.min(b)))
        .filter(|(x, y)| y > x)
        .collect();
    v.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut tot = 0.0;
    let mut end = a;
    for (x, y) in v {
        let x = x.max(end);
        if y > x {
            tot += y - x;
            end = y;
        }
    }
    tot / (b - a).max(0.01)
}

fn overlap(a: &BBox, b: &BBox) -> f32 {
    (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0) * (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0)
}

fn text_len(lines: &[TextLine]) -> usize {
    lines
        .iter()
        .map(|l| l.text().chars().filter(|c| !c.is_whitespace()).count())
        .sum()
}

/// Căn lề chữ trong ô theo khoảng trống hai bên.
fn cell_align(lines: &[TextLine], b: &BBox) -> Align {
    if lines.is_empty() {
        return Align::Left;
    }
    let w = b.w().max(1.0);
    let (mut left, mut right, mut center) = (0, 0, 0);
    for l in lines {
        let lg = l.bbox.x0 - b.x0;
        let rg = b.x1 - l.bbox.x1;
        if (lg - rg).abs() < w * 0.08 && lg > w * 0.12 {
            center += 1;
        } else if rg < lg * 0.5 && lg > w * 0.2 {
            right += 1;
        } else {
            left += 1;
        }
    }
    if center > left && center >= right {
        Align::Center
    } else if right > left {
        Align::Right
    } else {
        Align::Left
    }
}

/// Căn dọc chữ trong ô theo khoảng trống trên / dưới (ô cao hơn chữ rõ rệt mới tính).
fn cell_valign(lines: &[TextLine], b: &BBox) -> VAlign {
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
        return VAlign::Center;
    };
    let size = lines
        .iter()
        .map(TextLine::size)
        .fold(0.0, f32::max)
        .max(4.0);
    let top = first.bbox.y0 - b.y0;
    let bottom = b.y1 - last.bbox.y1;
    if (top - bottom).abs() < size * 0.6 {
        VAlign::Center
    } else if top < bottom {
        VAlign::Top
    } else {
        VAlign::Bottom
    }
}

fn all_bold(cells: &[Cell]) -> bool {
    let mut any = false;
    for c in cells.iter().filter(|c| !c.covered && !c.lines.is_empty()) {
        if !c.bold() {
            return false;
        }
        any = true;
    }
    any
}

/// Số hàng tiêu đề: hàng đầu đậm hoặc tô màu khác thân bảng.
fn header_rows(rows: &[Vec<Cell>]) -> usize {
    if rows.len() < 2 {
        return 0;
    }
    let fill = |r: &[Cell]| r.iter().find(|c| !c.covered).and_then(|c| c.fill);
    let bold_head = all_bold(&rows[0]) && !all_bold(&rows[1]);
    let fill_head = fill(&rows[0]).is_some() && fill(&rows[0]) != fill(&rows[1]);
    usize::from(bold_head || fill_head)
}

/// Bảng có đường kẻ. Từ nằm trong bảng được lấy ra khỏi `words`.
pub fn ruled(
    segs: &[Seg],
    fills: &[Fill],
    words: &mut Vec<Word>,
    fonts: &[FontInfo],
) -> Vec<Table> {
    let (hs, vs) = split_lines(segs);
    if hs.len() < 2 || vs.is_empty() {
        return vec![];
    }
    // nhóm nét cắt nhau (chạm nhau trong sai số)
    let n = hs.len() + vs.len();
    let mut p: Vec<usize> = (0..n).collect();
    let t = TOL + 1.0;
    for (i, h) in hs.iter().enumerate() {
        for (j, v) in vs.iter().enumerate() {
            if v.x >= h.x0 - t && v.x <= h.x1 + t && h.y >= v.y0 - t && h.y <= v.y1 + t {
                union(&mut p, i, hs.len() + j);
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, (Vec<HLine>, Vec<VLine>)> =
        Default::default();
    for i in 0..n {
        let r = find(&mut p, i);
        let g = groups.entry(r).or_default();
        if i < hs.len() {
            g.0.push(hs[i]);
        } else {
            g.1.push(vs[i - hs.len()]);
        }
    }
    let mut out = vec![];
    for (gh, gv) in groups.into_values() {
        if gh.len() < 2 || gv.is_empty() {
            continue;
        }
        if let Some(t) = grid_table(&gh, &gv, fills, words, fonts) {
            out.push(t);
        }
    }
    out.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0));
    out
}

/// Dựng bảng từ một nhóm nét kẻ. Trả `None` (và không lấy từ nào) nếu không giống bảng.
fn grid_table(
    hs: &[HLine],
    vs: &[VLine],
    fills: &[Fill],
    words: &mut Vec<Word>,
    fonts: &[FontInfo],
) -> Option<Table> {
    let mut xs: Vec<f32> = vs.iter().map(|v| v.x).collect();
    let mut ys: Vec<f32> = hs.iter().map(|h| h.y).collect();
    // bảng không kẻ viền ngoài: lấy mép của nét kia làm biên
    xs.push(hs.iter().map(|h| h.x0).fold(f32::MAX, f32::min));
    xs.push(hs.iter().map(|h| h.x1).fold(f32::MIN, f32::max));
    ys.push(vs.iter().map(|v| v.y0).fold(f32::MAX, f32::min));
    ys.push(vs.iter().map(|v| v.y1).fold(f32::MIN, f32::max));
    let xs = cluster(xs, 3.0);
    let ys = cluster(ys, 3.0);
    if xs.len() < 2 || ys.len() < 2 {
        return None;
    }
    let (nr, nc) = (ys.len() - 1, xs.len() - 1);
    let outer = BBox::new(xs[0], ys[0], xs[nc], ys[nr]);
    if outer.w() < 20.0 || outer.h() < 8.0 || nr * nc < 2 {
        return None;
    }
    let near = 3.0;
    let v_edge = |x: f32, y0: f32, y1: f32| {
        coverage(
            vs.iter()
                .filter(|v| (v.x - x).abs() <= near)
                .map(|v| (v.y0, v.y1)),
            y0,
            y1,
        ) >= 0.6
    };
    let h_edge = |y: f32, x0: f32, x1: f32| {
        coverage(
            hs.iter()
                .filter(|h| (h.y - y).abs() <= near)
                .map(|h| (h.x0, h.x1)),
            x0,
            x1,
        ) >= 0.6
    };
    // ô gộp: nối hai ô kề nhau khi giữa chúng không có nét
    let id = |r: usize, c: usize| r * nc + c;
    let mut p: Vec<usize> = (0..nr * nc).collect();
    for r in 0..nr {
        for c in 0..nc {
            if c + 1 < nc && !v_edge(xs[c + 1], ys[r], ys[r + 1]) {
                union(&mut p, id(r, c), id(r, c + 1));
            }
            if r + 1 < nr && !h_edge(ys[r + 1], xs[c], xs[c + 1]) {
                union(&mut p, id(r, c), id(r + 1, c));
            }
        }
    }
    // vùng gộp → hình chữ nhật (r0, c0, r1, c1); vùng không chữ nhật thì tách lại từng ô
    let mut region: Vec<(usize, usize, usize, usize)> =
        vec![(usize::MAX, usize::MAX, 0, 0); nr * nc];
    let mut count = vec![0usize; nr * nc];
    for r in 0..nr {
        for c in 0..nc {
            let k = find(&mut p, id(r, c));
            let g = &mut region[k];
            *g = (g.0.min(r), g.1.min(c), g.2.max(r), g.3.max(c));
            count[k] += 1;
        }
    }
    let mut owner = vec![(0usize, 0usize, 0usize, 0usize); nr * nc];
    for r in 0..nr {
        for c in 0..nc {
            let k = find(&mut p, id(r, c));
            let g = region[k];
            let rect = (g.2 - g.0 + 1) * (g.3 - g.1 + 1) == count[k];
            owner[id(r, c)] = if rect { g } else { (r, c, r, c) };
        }
    }
    let regions = (0..nr * nc)
        .filter(|&k| owner[k].0 == k / nc && owner[k].1 == k % nc)
        .count();
    if regions < 2 {
        return None;
    }
    // chữ vào ô theo tâm từ
    let locate = |v: f32, edges: &[f32]| edges.windows(2).position(|w| v >= w[0] && v < w[1]);
    let mut cell_words: Vec<Vec<Word>> = vec![vec![]; nr * nc];
    let mut taken = vec![false; words.len()];
    for (i, w) in words.iter().enumerate() {
        let (cx, cy) = (w.bbox.cx(), w.bbox.cy());
        if !outer.contains_pt(cx, cy) {
            continue;
        }
        if let (Some(r), Some(c)) = (locate(cy, &ys), locate(cx, &xs)) {
            let o = owner[id(r, c)];
            cell_words[id(o.0, o.1)].push(w.clone());
            taken[i] = true;
        }
    }
    let mut rows: Vec<Vec<Cell>> = vec![vec![Cell::default(); nc]; nr];
    let mut max_lines = 0;
    let mut filled = 0;
    for r in 0..nr {
        for c in 0..nc {
            let o = owner[id(r, c)];
            if (o.0, o.1) != (r, c) {
                rows[r][c].covered = true;
                continue;
            }
            let b = BBox::new(xs[o.1], ys[o.0], xs[o.3 + 1], ys[o.2 + 1]);
            let lines = words_to_lines(&cell_words[id(r, c)], fonts);
            max_lines = max_lines.max(lines.len());
            filled += usize::from(!lines.is_empty());
            let fill = fills
                .iter()
                .filter(|f| {
                    overlap(&f.bbox, &b) >= b.area() * 0.8
                        && f.bbox.area() <= outer.area() * 1.5
                        && f.color != [255, 255, 255]
                })
                .min_by(|a, b| a.bbox.area().total_cmp(&b.bbox.area()))
                .map(|f| f.color);
            rows[r][c] = Cell {
                align: cell_align(&lines, &b),
                valign: cell_valign(&lines, &b),
                lines,
                row_span: (o.2 - o.0 + 1) as u16,
                col_span: (o.3 - o.1 + 1) as u16,
                covered: false,
                fill,
                images: vec![],
            };
        }
    }
    // khung bao văn bản (viền trang, hộp ghi chú) chứ không phải bảng. Biểu mẫu khung (phiếu an
    // toàn hoá chất…: hàng tiêu đề tô màu, nhiều mục kẻ ngang) vẫn là bảng dù ô dài.
    let any_fill = rows.iter().flatten().any(|c| c.fill.is_some());
    let form = any_fill || nr >= 4;
    if filled < 2 || (nc <= 2 && max_lines > 12 && !form) {
        return None;
    }
    let mut k = 0;
    words.retain(|_| {
        k += 1;
        !taken[k - 1]
    });
    Some(Table {
        header_rows: header_rows(&rows),
        rows,
        bordered: true,
        bbox: outer,
        col_widths: xs.windows(2).map(|w| w[1] - w[0]).collect(),
        row_heights: ys.windows(2).map(|w| w[1] - w[0]).collect(),
        space_before: 0.0,
    })
}

/// Đưa ảnh nằm trong ô bảng có kẻ (tâm ảnh trong ô) vào ô đó để ảnh không bị đẩy ra trước / sau
/// bảng. Trả về các ảnh còn lại.
pub fn place_images(tables: &mut [Table], images: Vec<ImageBlock>) -> Vec<ImageBlock> {
    let mut rest = vec![];
    'img: for im in images {
        let (cx, cy) = (im.bbox.cx(), im.bbox.cy());
        for t in tables.iter_mut() {
            let nc = t.columns();
            if !t.bordered
                || !t.bbox.contains_pt(cx, cy)
                || t.col_widths.len() != nc
                || t.row_heights.len() != t.rows.len()
            {
                continue;
            }
            let edges = |start: f32, sizes: &[f32]| -> Vec<f32> {
                std::iter::once(start)
                    .chain(sizes.iter().scan(start, |acc, s| {
                        *acc += s;
                        Some(*acc)
                    }))
                    .collect()
            };
            let xs = edges(t.bbox.x0, &t.col_widths);
            let ys = edges(t.bbox.y0, &t.row_heights);
            let locate = |v: f32, e: &[f32]| e.windows(2).position(|w| v >= w[0] && v < w[1]);
            let (Some(r), Some(c)) = (locate(cy, &ys), locate(cx, &xs)) else {
                continue;
            };
            // ô gốc phủ (r, c)
            for orow in (0..=r).rev() {
                for ocol in (0..=c).rev() {
                    let cell = &t.rows[orow][ocol];
                    if !cell.covered
                        && orow + cell.row_span.max(1) as usize > r
                        && ocol + cell.col_span.max(1) as usize > c
                    {
                        let cell = &mut t.rows[orow][ocol];
                        cell.images.push(im);
                        cell.images.sort_by(|a, b| a.bbox.y0.total_cmp(&b.bbox.y0));
                        continue 'img;
                    }
                }
            }
        }
        rest.push(im);
    }
    rest
}

// ------------------------------------------------------------------ bảng không kẻ

/// Hàng: chỉ số đoạn dòng cùng đường chân, trái → phải.
fn rows_of(lines: &[LineSeg]) -> Vec<Vec<usize>> {
    let mut idx: Vec<usize> = (0..lines.len()).collect();
    idx.sort_by(|&a, &b| {
        lines[a]
            .baseline
            .total_cmp(&lines[b].baseline)
            .then(lines[a].bbox.x0.total_cmp(&lines[b].bbox.x0))
    });
    let mut rows: Vec<Vec<usize>> = vec![];
    for i in idx {
        let l = &lines[i];
        match rows.last_mut() {
            Some(r)
                if (lines[r[0]].baseline - l.baseline).abs()
                    <= l.size.max(lines[r[0]].size) * 0.4 =>
            {
                r.push(i)
            }
            _ => rows.push(vec![i]),
        }
    }
    for r in &mut rows {
        r.sort_by(|&a, &b| lines[a].bbox.x0.total_cmp(&lines[b].bbox.x0));
    }
    rows
}

fn row_box(lines: &[LineSeg], r: &[usize]) -> BBox {
    r.iter()
        .map(|&i| lines[i].bbox)
        .reduce(|a, b| a.union(&b))
        .unwrap_or_default()
}

fn row_size(lines: &[LineSeg], r: &[usize]) -> f32 {
    r.iter().map(|&i| lines[i].size).fold(1.0, f32::max)
}

/// Cột (khoảng x) từ các hàng nhiều ô: hợp các khoảng chồng nhau, khe giữa ≥ `gutter`.
fn bands(lines: &[LineSeg], rows: &[&Vec<usize>], gutter: f32) -> Vec<(f32, f32)> {
    let mut iv: Vec<(f32, f32)> = rows
        .iter()
        .flat_map(|r| r.iter().map(|&i| (lines[i].bbox.x0, lines[i].bbox.x1)))
        .collect();
    iv.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f32, f32)> = vec![];
    for (a, b) in iv {
        match out.last_mut() {
            Some(l) if a < l.1 + gutter => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Cột mà đoạn dòng thuộc về: (cột đầu, cột cuối) theo phần chồng lên các cột.
fn band_range(b: &BBox, bands: &[(f32, f32)]) -> Option<(usize, usize)> {
    let hit: Vec<usize> = bands
        .iter()
        .enumerate()
        .filter(|(_, (a, z))| b.x1.min(*z) - b.x0.max(*a) > 0.5_f32.min(b.w() * 0.5))
        .map(|(i, _)| i)
        .collect();
    Some((*hit.first()?, *hit.last()?))
}

fn is_numberish(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && t.chars().filter(|c| c.is_ascii_digit()).count() * 2
            >= t.chars().filter(|c| !c.is_whitespace()).count()
}

/// Bảng không kẻ (các cột thẳng hàng qua nhiều dòng). Dòng thuộc bảng được lấy ra khỏi `lines`.
pub fn borderless(lines: &mut Vec<LineSeg>, fonts: &[FontInfo]) -> Vec<Table> {
    let rows = rows_of(lines);
    let mut used = vec![false; lines.len()];
    let mut tables = vec![];
    let mut i = 0;
    while i < rows.len() {
        if rows[i].len() < 2 {
            i += 1;
            continue;
        }
        // gom hàng liền nhau (khoảng cách nhỏ); hàng một ô ngắn có thể là dòng gói
        let mut j = i + 1;
        while j < rows.len() {
            let prev = row_box(lines, &rows[j - 1]);
            let cur = row_box(lines, &rows[j]);
            let size = row_size(lines, &rows[j]).max(row_size(lines, &rows[j - 1]));
            if cur.y0 - prev.y1 > size * 1.6 {
                break;
            }
            if rows[j].len() < 2 && lines[rows[j][0]].chars() > 40 {
                break;
            }
            j += 1;
        }
        while j > i + 1 && rows[j - 1].len() < 2 {
            j -= 1;
        }
        match table_from_rows(lines, &rows[i..j], fonts) {
            Some((t, take)) => {
                for k in take {
                    used[k] = true;
                }
                tables.push(t);
                i = j;
            }
            None => i += 1,
        }
    }
    let mut k = 0;
    lines.retain(|_| {
        k += 1;
        !used[k - 1]
    });
    tables
}

/// Thử dựng bảng từ dãy hàng. Trả bảng và chỉ số các đoạn dòng đã dùng.
fn table_from_rows(
    lines: &[LineSeg],
    rows: &[Vec<usize>],
    fonts: &[FontInfo],
) -> Option<(Table, Vec<usize>)> {
    let multi: Vec<&Vec<usize>> = rows.iter().filter(|r| r.len() >= 2).collect();
    if multi.len() < 3 {
        return None;
    }
    let size = {
        let mut v: Vec<f32> = rows
            .iter()
            .flat_map(|r| r.iter().map(|&i| lines[i].size))
            .collect();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    // cột lấy từ các hàng có nhiều ô nhất (hàng tiêu đề gộp ô không làm dính cột)
    let mut counts: Vec<usize> = multi.iter().map(|r| r.len()).collect();
    counts.sort_unstable();
    let typical = counts[counts.len() / 2];
    let base: Vec<&Vec<usize>> = multi
        .iter()
        .copied()
        .filter(|r| r.len() >= typical)
        .collect();
    let bands = bands(lines, &base, size * 0.8);
    let nc = bands.len();
    if nc < 2 {
        return None;
    }
    // chặn nhầm: văn xuôi nhiều cột, danh sách gạch đầu dòng, cặp nhãn: giá trị
    let segs: Vec<&LineSeg> = multi
        .iter()
        .flat_map(|r| r.iter().map(|&i| &lines[i]))
        .collect();
    let mut lens: Vec<usize> = segs.iter().map(|l| l.chars()).collect();
    lens.sort_unstable();
    let med = lens[lens.len() / 2];
    if med > 40 || (nc == 2 && med > 25) {
        return None;
    }
    let firsts: Vec<String> = multi.iter().map(|r| lines[r[0]].text()).collect();
    let marker_rows = firsts
        .iter()
        .filter(|t| list_marker(t, true).is_some() && t.chars().count() <= 3)
        .count();
    if marker_rows * 10 >= firsts.len() * 6 && (nc <= 3 || !firsts.iter().all(|t| is_numberish(t)))
    {
        return None;
    }
    let labels = firsts
        .iter()
        .filter(|t| t.trim_end().ends_with(':'))
        .count();
    if nc == 2 && (labels * 10 >= firsts.len() * 6 || multi.len() < 4) {
        return None;
    }
    // hàng bảng; dòng gói (cột đầu trống, sát hàng trên) nhập vào hàng trên
    let mut out_rows: Vec<Vec<Vec<usize>>> = vec![];
    let mut spans: Vec<Vec<(usize, usize)>> = vec![];
    let mut take = vec![];
    let mut prev_box: Option<BBox> = None;
    for r in rows {
        let mut cells: Vec<Vec<usize>> = vec![vec![]; nc];
        let mut row_spans = vec![];
        for &i in r {
            let (a, z) = band_range(&lines[i].bbox, &bands)?;
            cells[a].push(i);
            if z > a {
                row_spans.push((a, z));
            }
        }
        let b = row_box(lines, r);
        let tight = prev_box.is_some_and(|p| b.y0 - p.y1 < size * 0.5);
        let wrapped = tight
            && cells[0].is_empty()
            && row_spans.is_empty()
            && !out_rows.is_empty()
            && r.len() < typical;
        if wrapped && let Some(last) = out_rows.last_mut() {
            for (c, v) in cells.into_iter().enumerate() {
                last[c].extend(v);
            }
        } else {
            out_rows.push(cells);
            spans.push(row_spans);
        }
        take.extend(r.iter().copied());
        prev_box = Some(b);
    }
    if out_rows.len() < 3 {
        return None;
    }
    // căn lề theo cột: mép phải thẳng (số) → phải
    let mut col_align = vec![Align::Left; nc];
    for (c, al) in col_align.iter_mut().enumerate() {
        let segs: Vec<&LineSeg> = out_rows
            .iter()
            .skip(1)
            .filter_map(|r| r[c].first())
            .map(|&i| &lines[i])
            .collect();
        if segs.len() >= 2 {
            let spread = |f: &dyn Fn(&BBox) -> f32| {
                let v: Vec<f32> = segs.iter().map(|l| f(&l.bbox)).collect();
                v.iter().cloned().fold(f32::MIN, f32::max)
                    - v.iter().cloned().fold(f32::MAX, f32::min)
            };
            let (l, r, m) = (spread(&|b| b.x0), spread(&|b| b.x1), spread(&|b| b.cx()));
            *al = if r < 2.0 && l > r + 2.0 {
                Align::Right
            } else if m < 2.0 && l > 4.0 {
                Align::Center
            } else {
                Align::Left
            };
        }
    }
    let mut rows_out: Vec<Vec<Cell>> = vec![];
    for (cells, sp) in out_rows.iter().zip(&spans) {
        let mut row: Vec<Cell> = cells
            .iter()
            .enumerate()
            .map(|(c, v)| {
                let mut v = v.clone();
                v.sort_by(|&a, &b| {
                    lines[a]
                        .baseline
                        .total_cmp(&lines[b].baseline)
                        .then(lines[a].bbox.x0.total_cmp(&lines[b].bbox.x0))
                });
                Cell {
                    lines: v.iter().map(|&i| seg_line(&lines[i], fonts)).collect(),
                    align: col_align[c],
                    ..Default::default()
                }
            })
            .collect();
        for &(a, z) in sp {
            row[a].col_span = (z - a + 1) as u16;
            row[a].align = Align::Center;
            for c in row.iter_mut().take(z + 1).skip(a + 1) {
                c.covered = true;
            }
        }
        rows_out.push(row);
    }
    let bbox = take
        .iter()
        .map(|&i| lines[i].bbox)
        .reduce(|a, b| a.union(&b))?;
    let mut col_widths: Vec<f32> = bands.windows(2).map(|w| w[1].0 - w[0].0).collect();
    col_widths.push((bands[nc - 1].1 - bands[nc - 1].0).max(bbox.x1 - bands[nc - 1].0) + size);
    let filled: usize = rows_out
        .iter()
        .flatten()
        .filter(|c| text_len(&c.lines) > 0)
        .count();
    if filled < 6 {
        return None;
    }
    Some((
        Table {
            header_rows: header_rows(&rows_out),
            rows: rows_out,
            bordered: false,
            bbox,
            col_widths,
            row_heights: vec![],
            space_before: 0.0,
        },
        take,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(t: &str, x: f32, y: f32) -> Word {
        let w = t.chars().count() as f32 * 5.0;
        Word {
            text: t.into(),
            bbox: BBox::new(x, y, x + w, y + 10.0),
            baseline: y + 8.0,
            size: 10.0,
            ..Default::default()
        }
    }

    fn grid(xs: &[f32], ys: &[f32]) -> Vec<Seg> {
        let mut v = vec![];
        for &y in ys {
            v.push(Seg {
                x0: xs[0],
                y0: y,
                x1: xs[xs.len() - 1],
                y1: y,
            });
        }
        for &x in xs {
            v.push(Seg {
                x0: x,
                y0: ys[0],
                x1: x,
                y1: ys[ys.len() - 1],
            });
        }
        v
    }

    #[test]
    fn collinear_segments_merge() {
        let segs = vec![
            Seg {
                x0: 0.0,
                y0: 10.0,
                x1: 50.0,
                y1: 10.0,
            },
            Seg {
                x0: 50.5,
                y0: 10.5,
                x1: 100.0,
                y1: 10.5,
            },
            Seg {
                x0: 0.0,
                y0: 30.0,
                x1: 20.0,
                y1: 30.0,
            },
        ];
        let (h, v) = split_lines(&segs);
        assert!(v.is_empty());
        assert_eq!(h.len(), 2);
        assert!((h[0].x0 - 0.0).abs() < 0.01 && (h[0].x1 - 100.0).abs() < 0.01);
    }

    #[test]
    fn ruled_grid_with_text_and_fill() {
        let segs = grid(&[50.0, 150.0, 250.0, 350.0], &[100.0, 120.0, 140.0, 160.0]);
        let mut words = vec![
            word("Ten", 55.0, 105.0),
            word("SL", 155.0, 105.0),
            word("Gia", 255.0, 105.0),
            word("Tao", 55.0, 125.0),
            word("2", 335.0, 125.0),
            word("ngoai", 400.0, 300.0),
        ];
        let fills = vec![Fill {
            bbox: BBox::new(150.0, 100.0, 250.0, 120.0),
            color: [200, 200, 200],
        }];
        let t = ruled(&segs, &fills, &mut words, &[]);
        assert_eq!(t.len(), 1);
        let t = &t[0];
        assert_eq!((t.rows.len(), t.columns()), (3, 3));
        assert_eq!(t.rows[0][0].text(" "), "Ten");
        assert_eq!(t.rows[1][2].text(" "), "2");
        assert_eq!(t.rows[1][2].align, Align::Right);
        assert_eq!(t.rows[0][1].fill, Some([200, 200, 200]));
        assert_eq!(t.rows[0][0].fill, None);
        assert_eq!(words.len(), 1, "chỉ còn chữ ngoài bảng");
        assert!(t.bordered);
    }

    #[test]
    fn missing_edges_make_merged_cells() {
        // hàng đầu: một ô gộp 2 cột (không có nét dọc giữa ở hàng 0)
        let mut segs = vec![];
        for y in [100.0, 120.0, 140.0, 160.0] {
            segs.push(Seg {
                x0: 50.0,
                y0: y,
                x1: 250.0,
                y1: y,
            });
        }
        segs.push(Seg {
            x0: 50.0,
            y0: 100.0,
            x1: 50.0,
            y1: 160.0,
        });
        segs.push(Seg {
            x0: 250.0,
            y0: 100.0,
            x1: 250.0,
            y1: 160.0,
        });
        segs.push(Seg {
            x0: 150.0,
            y0: 120.0,
            x1: 150.0,
            y1: 160.0,
        });
        let mut words = vec![
            word("Tieu de", 132.5, 105.0),
            word("a", 55.0, 125.0),
            word("b", 155.0, 125.0),
            word("c", 55.0, 145.0),
        ];
        let t = ruled(&segs, &[], &mut words, &[]);
        assert_eq!(t.len(), 1);
        let t = &t[0];
        assert_eq!(t.rows[0][0].col_span, 2);
        assert!(t.rows[0][1].covered);
        assert_eq!(t.rows[0][0].text(" "), "Tieu de");
        assert_eq!(t.rows[0][0].align, Align::Center);
        assert_eq!(t.rows[1][1].text(" "), "b");
    }

    #[test]
    fn page_frame_is_not_a_table() {
        let segs = grid(&[30.0, 565.0], &[30.0, 400.0, 812.0]);
        let mut words: Vec<Word> = (0..20)
            .map(|i| word("chu", 50.0, 40.0 + i as f32 * 15.0))
            .collect();
        words.push(word("x", 50.0, 500.0));
        assert!(ruled(&segs, &[], &mut words, &[]).is_empty());
        assert_eq!(words.len(), 21);
    }

    #[test]
    fn framed_form_with_shaded_headings_is_a_table() {
        // phiếu an toàn hoá chất: khung một cột, hàng tiêu đề tô xám, ô thân hơn 12 dòng
        let segs = grid(&[30.0, 565.0], &[30.0, 50.0, 400.0, 420.0, 812.0]);
        let mut words: Vec<Word> = (0..20)
            .map(|i| word("chu", 50.0, 55.0 + i as f32 * 15.0))
            .collect();
        words.push(word("Phan", 50.0, 35.0));
        words.push(word("Phan", 50.0, 405.0));
        let fills = vec![Fill {
            bbox: BBox::new(30.0, 30.0, 565.0, 50.0),
            color: [217, 217, 217],
        }];
        let t = ruled(&segs, &fills, &mut words, &[]);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].rows.len(), 4);
        assert_eq!(t[0].rows[1][0].valign, VAlign::Top);
        assert!(words.is_empty());
    }

    #[test]
    fn images_inside_cells_move_into_the_cell() {
        let segs = grid(&[50.0, 150.0, 250.0], &[100.0, 120.0, 200.0]);
        let mut words = vec![word("a", 55.0, 105.0), word("b", 155.0, 125.0)];
        let mut t = ruled(&segs, &[], &mut words, &[]);
        let im = |x: f32, y: f32| ImageBlock {
            bbox: BBox::new(x, y, x + 30.0, y + 30.0),
            ..Default::default()
        };
        let rest = place_images(&mut t, vec![im(160.0, 140.0), im(400.0, 400.0)]);
        assert_eq!(rest.len(), 1, "ảnh ngoài bảng giữ nguyên");
        assert_eq!(t[0].rows[1][1].images.len(), 1);
        assert!(t[0].rows[1][0].images.is_empty());
    }

    fn seg(t: &str, x: f32, y: f32) -> LineSeg {
        LineSeg::new(
            t.split(' ')
                .scan(x, |cx, w| {
                    let wd = word(w, *cx, y);
                    *cx = wd.bbox.x1 + 3.0;
                    Some(wd)
                })
                .collect(),
        )
    }

    #[test]
    fn borderless_columns_with_wrapped_row() {
        let mut lines = vec![];
        for (i, r) in [
            ["STT", "Mo ta", "SL", "Thanh tien"],
            ["1", "Ban phim", "2", "500.000"],
            ["2", "Chuot khong day", "10", "1.250.000"],
            ["3", "Man hinh", "1", "3.000.000"],
        ]
        .iter()
        .enumerate()
        {
            let y = 100.0 + i as f32 * 20.0;
            lines.push(seg(r[0], 50.0, y));
            lines.push(seg(r[1], 100.0, y));
            let w = r[2].len() as f32 * 5.0;
            lines.push(seg(r[2], 280.0 - w, y));
            let w = r[3].len() as f32 * 5.0 + 3.0 * r[3].matches(' ').count() as f32;
            lines.push(seg(r[3], 400.0 - w, y));
        }
        // dòng gói của mô tả hàng 3 (sát ngay dưới)
        lines.push(seg("loai tot", 100.0, 152.0));
        lines.push(seg(
            "Ghi chu cuoi trang dai hon bon muoi ky tu nen la doan van",
            50.0,
            400.0,
        ));
        let t = borderless(&mut lines, &[]);
        assert_eq!(t.len(), 1, "{:?}", t);
        let t = &t[0];
        assert_eq!((t.rows.len(), t.columns()), (4, 4));
        assert_eq!(
            super::super::ir::join_lines(&t.rows[2][1].lines, " "),
            "Chuot khong day loai tot"
        );
        assert_eq!(t.rows[1][3].align, Align::Right);
        assert!(!t.bordered);
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn borderless_rejects_lists_labels_and_prose_columns() {
        let mut lines = vec![];
        for i in 0..4 {
            lines.push(seg("•", 50.0, 100.0 + i as f32 * 14.0));
            lines.push(seg("muc danh sach", 70.0, 100.0 + i as f32 * 14.0));
        }
        assert!(borderless(&mut lines, &[]).is_empty());
        let mut lines = vec![];
        for (i, (k, v)) in [
            ("Ngay:", "01/02"),
            ("So:", "123"),
            ("Ten:", "An"),
            ("Dia chi:", "Ha Noi"),
        ]
        .iter()
        .enumerate()
        {
            lines.push(seg(k, 50.0, 100.0 + i as f32 * 14.0));
            lines.push(seg(v, 200.0, 100.0 + i as f32 * 14.0));
        }
        assert!(borderless(&mut lines, &[]).is_empty());
        let mut lines = vec![];
        for i in 0..6 {
            lines.push(seg(
                "cot trai van xuoi rat dai qua nhieu chu",
                50.0,
                100.0 + i as f32 * 14.0,
            ));
            lines.push(seg(
                "cot phai van xuoi cung rat dai nhieu chu",
                320.0,
                100.0 + i as f32 * 14.0,
            ));
        }
        assert!(borderless(&mut lines, &[]).is_empty());
        assert_eq!(lines.len(), 12);
    }
}
