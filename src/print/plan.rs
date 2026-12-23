//! Dàn trang PDF lên tờ giấy. Hàm thuần: không gọi PDFium hay Windows, dùng chung cho xem trước
//! và in thật. Đơn vị point (1/72 inch), gốc toạ độ ở góc trên-trái tờ giấy (mép giấy thật).

use super::MM;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Orient {
    /// tờ giấy xoay theo hướng của trang
    #[default]
    Auto,
    Portrait,
    Landscape,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scaling {
    /// 100%
    Actual,
    /// phóng / thu cho đầy tờ giấy
    FitPaper,
    /// chỉ thu nhỏ khi trang lớn hơn tờ giấy
    #[default]
    ReducePaper,
    /// phóng / thu cho đầy vùng in được
    FitMargins,
    ReduceMargins,
    Custom,
}

impl Scaling {
    pub const ALL: [Scaling; 6] = [
        Scaling::ReducePaper,
        Scaling::Actual,
        Scaling::FitPaper,
        Scaling::FitMargins,
        Scaling::ReduceMargins,
        Scaling::Custom,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Subset {
    #[default]
    All,
    Odd,
    Even,
}

/// Lọc theo hướng của trang PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shape {
    #[default]
    All,
    Portrait,
    Landscape,
}

impl Shape {
    pub fn keeps(self, w: f32, h: f32) -> bool {
        match self {
            Shape::All => true,
            Shape::Portrait => w <= h,
            Shape::Landscape => w > h,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// mỗi trang một mặt giấy
    #[default]
    Normal,
    /// nhiều trang trên một mặt giấy
    NUp,
    /// chia trang lớn ra nhiều tờ
    Tile,
    /// sách nhỏ gấp đôi
    Booklet,
}

/// Thứ tự xếp trang trong lưới.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Order {
    /// trái sang phải, rồi xuống
    #[default]
    Across,
    /// phải sang trái, rồi xuống
    AcrossRight,
    /// trên xuống dưới, rồi sang phải
    Down,
    /// trên xuống dưới, rồi sang trái
    DownRight,
}

/// Lựa chọn bố cục.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct Arrange {
    pub mode: Mode,
    /// số trang mỗi mặt giấy; 0 = dùng đúng `grid`
    pub per_sheet: u8,
    /// lưới tự nhập: (cột, hàng)
    pub grid: [u8; 2],
    pub order: Order,
    pub border: bool,
    pub gap_mm: f32,
    pub tile_percent: f32,
    pub overlap_mm: f32,
    pub cut_marks: bool,
    pub labels: bool,
    /// trang vừa một tờ thì không chia
    pub tile_large_only: bool,
    /// sách nhỏ gáy bên phải (chữ đọc từ phải sang trái)
    pub right_binding: bool,
}

impl Default for Arrange {
    fn default() -> Self {
        Arrange {
            mode: Mode::Normal,
            per_sheet: 2,
            grid: [2, 2],
            order: Order::Across,
            border: true,
            gap_mm: 4.0,
            tile_percent: 100.0,
            overlap_mm: 10.0,
            cut_marks: true,
            labels: true,
            tile_large_only: true,
            right_binding: false,
        }
    }
}

/// Tờ giấy theo một hướng, kèm lề không in được.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub w: f32,
    pub h: f32,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Số đo tờ giấy ở hai hướng (driver xoay lề theo cách riêng nên phải hỏi cả hai).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    pub portrait: Area,
    pub landscape: Area,
}

impl Default for Paper {
    /// A4, lề 4 mm: dùng khi chưa hỏi được máy in.
    fn default() -> Self {
        let m = 4.0 * MM;
        let area = |w: f32, h: f32| Area {
            w: w * MM,
            h: h * MM,
            left: m,
            top: m,
            right: m,
            bottom: m,
        };
        Paper {
            portrait: area(210.0, 297.0),
            landscape: area(297.0, 210.0),
        }
    }
}

impl Paper {
    pub fn area(&self, landscape: bool) -> &Area {
        if landscape {
            &self.landscape
        } else {
            &self.portrait
        }
    }
}

/// Các khổ giấy dùng trong một lệnh in.
#[derive(Clone, Debug, Default)]
pub struct Papers {
    pub main: Paper,
    /// khổ được tự chọn cho trang có cùng kích thước; rỗng = mọi trang dùng `main`
    pub auto: Vec<(i16, Paper)>,
}

impl Papers {
    pub fn get(&self, id: Option<i16>) -> &Paper {
        id.and_then(|id| self.auto.iter().find(|x| x.0 == id))
            .map_or(&self.main, |x| &x.1)
    }

    /// Khổ cho một trang; None = khổ đang chọn (vừa khớp, hoặc không khổ nào khớp).
    fn pick(&self, w: f32, h: f32) -> Option<i16> {
        let sizes = self.auto.iter().map(|x| (x.0, x.1.portrait));
        match_size(sizes.map(|(i, a)| (i, a.w, a.h)), &self.main, w, h)
    }
}

/// Tìm khổ giấy trùng kích thước trang (lệch tối đa 3 mm mỗi chiều, không kể hướng).
/// `sizes`: (mã, rộng, cao) theo hướng dọc.
pub fn match_size(
    sizes: impl Iterator<Item = (i16, f32, f32)>,
    main: &Paper,
    w: f32,
    h: f32,
) -> Option<i16> {
    let off = |pw: f32, ph: f32| {
        let d = (pw.min(ph) - w.min(h)).abs();
        d.max((pw.max(ph) - w.max(h)).abs()) / MM
    };
    if off(main.portrait.w, main.portrait.h) <= 3.0 {
        return None;
    }
    // nhiều mã cùng khổ (vd. A4 và A4 Small): lấy mã nhỏ, là mã chuẩn của Windows
    sizes
        .map(|(id, pw, ph)| (off(pw, ph), id))
        .filter(|x| x.0 <= 3.0)
        .min_by_key(|&(d, id)| (d.round() as u32, id as u16))
        .map(|x| x.1)
}

/// Một trang PDF đặt trên tờ giấy.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub page: usize,
    /// khung của trang trên tờ giấy (đã xoay theo `turn`)
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// nội dung xoay theo chiều kim đồng hồ, tính bằng số lần 90° (0..=3)
    pub turn: u8,
    /// 1.0 = đúng kích thước thật
    pub scale: f32,
    /// chỉ in phần nằm trong [trái, trên, phải, dưới] của tờ giấy
    pub clip: Option<[f32; 4]>,
}

/// Nét vẽ thêm trên tờ giấy (viền trang, dấu cắt, nhãn tờ).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Mark {
    /// [x0, y0, x1, y1]
    Line([f32; 4]),
    /// góc trên-trái của chữ
    Text { at: [f32; 2], text: String },
}

/// Cỡ chữ của `Mark::Text`.
pub const MARK_FONT: f32 = 7.0;

/// Một mặt giấy. `items` rỗng = mặt trắng.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Sheet {
    pub landscape: bool,
    pub items: Vec<Placed>,
    /// None = khổ giấy chung của lệnh in
    pub paper: Option<i16>,
    pub marks: Vec<Mark>,
}

impl Sheet {
    /// Có trang nào tràn ra ngoài tờ giấy không (nội dung sẽ bị cắt).
    pub fn overflows(&self, papers: &Papers) -> bool {
        let a = papers.get(self.paper).area(self.landscape);
        // trang chia nhiều tờ: phần ngoài tờ này nằm ở tờ khác
        self.items
            .iter()
            .any(|p| p.clip.is_none() && (p.x < -E || p.y < -E || !fits(p.x + p.w, p.y + p.h, a)))
    }

    /// Xoay cả mặt giấy 180° (giấy được nạp lại ngược đầu).
    fn turn_over(&mut self, papers: &Papers) {
        let a = papers.get(self.paper).area(self.landscape);
        for p in &mut self.items {
            (p.x, p.y) = (a.w - p.x - p.w, a.h - p.y - p.h);
            p.turn = (p.turn + 2) % 4;
            p.clip = p
                .clip
                .map(|[l, t, r, b]| [a.w - r, a.h - b, a.w - l, a.h - t]);
        }
        for m in &mut self.marks {
            match m {
                Mark::Line([x0, y0, x1, y1]) => {
                    (*x0, *y0, *x1, *y1) = (a.w - *x0, a.h - *y0, a.w - *x1, a.h - *y1);
                }
                // nhãn chỉ có khi chia tờ, vốn luôn in một mặt
                Mark::Text { .. } => {}
            }
        }
    }
}

/// Sai số cho phép khi so khổ trang với khổ giấy.
const E: f32 = 0.75;

fn fits(w: f32, h: f32, a: &Area) -> bool {
    w <= a.w + E && h <= a.h + E
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub arrange: Arrange,
    pub orient: Orient,
    pub scaling: Scaling,
    pub custom_percent: f32,
    pub center: bool,
    pub offset_mm: [f32; 2],
    /// in hai mặt: mọi mặt giấy phải cùng hướng, trang khác hướng thì xoay nội dung
    pub duplex: bool,
    pub reverse: bool,
}

/// Lọc trang chẵn / lẻ theo SỐ TRANG trong tài liệu (trang đầu là 1).
pub fn subset(pages: &[usize], s: Subset) -> Vec<usize> {
    pages
        .iter()
        .copied()
        .filter(|p| match s {
            Subset::All => true,
            Subset::Odd => p % 2 == 0,
            Subset::Even => p % 2 == 1,
        })
        .collect()
}

/// Trang nguồn: (chỉ số trang, rộng, cao) theo kích thước hiển thị.
pub type Src = (usize, f32, f32);

/// Dàn các trang lên những mặt giấy, theo thứ tự in.
pub fn plan(pages: &[Src], papers: &Papers, l: &Layout) -> Vec<Sheet> {
    if pages.is_empty() {
        return vec![];
    }
    let mut duplex = l.duplex;
    let mut sheets = match l.arrange.mode {
        Mode::Normal => normal(pages, papers, l),
        Mode::NUp => n_up(pages, &papers.main, l),
        Mode::Tile => {
            duplex = false;
            pages
                .iter()
                .flat_map(|&p| tile(p, &papers.main, l))
                .collect()
        }
        Mode::Booklet => {
            duplex = true;
            booklet(pages, &papers.main, l.arrange.right_binding)
        }
    };
    if l.reverse {
        reverse(&mut sheets, duplex);
    }
    sheets
}

fn normal(pages: &[Src], papers: &Papers, l: &Layout) -> Vec<Sheet> {
    let auto = |w: f32, h: f32| w > h;
    let first = auto(pages[0].1, pages[0].2);
    let mut sheets: Vec<Sheet> = vec![];
    for &(page, w, h) in pages {
        let landscape = match l.orient {
            Orient::Portrait => false,
            Orient::Landscape => true,
            Orient::Auto if l.duplex => first,
            Orient::Auto => auto(w, h),
        };
        let turned = l.orient == Orient::Auto && w != h && auto(w, h) != landscape;
        let paper = papers.pick(w, h);
        // hai mặt của một tờ phải cùng khổ giấy
        if l.duplex && sheets.last().is_some_and(|s| s.paper != paper) {
            pad_even(&mut sheets);
        }
        let area = papers.get(paper).area(landscape);
        sheets.push(Sheet {
            landscape,
            items: vec![place(page, w, h, turned, area, l)],
            paper,
            marks: vec![],
        });
    }
    sheets
}

/// Đặt trang vừa khít giữa ô [x, y, rộng, cao].
fn fit_cell(page: usize, w: f32, h: f32, turned: bool, c: [f32; 4]) -> Placed {
    let (w, h) = if turned { (h, w) } else { (w, h) };
    let (w, h) = (w.max(1.0), h.max(1.0));
    let scale = (c[2] / w).min(c[3] / h);
    Placed {
        page,
        x: c[0] + (c[2] - w * scale) / 2.0,
        y: c[1] + (c[3] - h * scale) / 2.0,
        w: w * scale,
        h: h * scale,
        turn: turned as u8,
        scale,
        clip: None,
    }
}

fn orients(o: Orient) -> &'static [bool] {
    match o {
        Orient::Auto => &[false, true],
        Orient::Portrait => &[false],
        Orient::Landscape => &[true],
    }
}

/// Lưới (cột, hàng) cho số trang mỗi mặt: chia càng gần vuông càng tốt.
fn grid_of(n: usize) -> (usize, usize) {
    let mut b = (n as f32).sqrt() as usize;
    while b > 1 && !n.is_multiple_of(b) {
        b -= 1;
    }
    (b.max(1), n / b.max(1))
}

fn n_up(pages: &[Src], paper: &Paper, l: &Layout) -> Vec<Sheet> {
    let ar = &l.arrange;
    let grids = match ar.per_sheet {
        0 => vec![(ar.grid[0].max(1) as usize, ar.grid[1].max(1) as usize)],
        n => {
            let (a, b) = grid_of(n as usize);
            vec![(a, b), (b, a)]
        }
    };
    // ô thứ i của lưới trên tờ giấy
    let cell = |landscape: bool, (cols, rows): (usize, usize), i: usize| -> [f32; 4] {
        let a = paper.area(landscape);
        let (uw, uh) = (a.w - a.left - a.right, a.h - a.top - a.bottom);
        let gap = |n: usize, u: f32| {
            let g = ar.gap_mm.max(0.0) * MM;
            // khe không được ăn quá nửa tờ giấy
            g.min(u / 2.0 / (n - 1).max(1) as f32)
        };
        let (gx, gy) = (gap(cols, uw), gap(rows, uh));
        let w = ((uw - gx * (cols - 1) as f32) / cols as f32).max(1.0);
        let h = ((uh - gy * (rows - 1) as f32) / rows as f32).max(1.0);
        let (mut c, r) = match ar.order {
            Order::Across | Order::AcrossRight => (i % cols, i / cols),
            Order::Down | Order::DownRight => (i / rows, i % rows),
        };
        if matches!(ar.order, Order::AcrossRight | Order::DownRight) {
            c = cols - 1 - c;
        }
        [
            a.left + c as f32 * (w + gx),
            a.top + r as f32 * (h + gy),
            w,
            h,
        ]
    };
    // cả lệnh in dùng một lưới, chọn theo trang đầu sao cho trang in ra to nhất
    let (_, w0, h0) = pages[0];
    let mut best = (0.0, false, grids[0]);
    for &landscape in orients(l.orient) {
        for &g in &grids {
            let scale = fit_cell(0, w0, h0, false, cell(landscape, g, 0)).scale;
            if scale > best.0 * 1.001 {
                best = (scale, landscape, g);
            }
        }
    }
    let (_, landscape, grid) = best;
    let mut out = vec![];
    for group in pages.chunks(grid.0 * grid.1) {
        let mut s = Sheet {
            landscape,
            ..Default::default()
        };
        for (i, &(page, w, h)) in group.iter().enumerate() {
            // trang khác hướng với trang đầu thì xoay cho đầy ô
            let turned = l.orient == Orient::Auto && w != h && (w > h) != (w0 > h0);
            let p = fit_cell(page, w, h, turned, cell(landscape, grid, i));
            if ar.border {
                let (x0, y0, x1, y1) = (p.x, p.y, p.x + p.w, p.y + p.h);
                s.marks.extend([
                    Mark::Line([x0, y0, x1, y0]),
                    Mark::Line([x1, y0, x1, y1]),
                    Mark::Line([x1, y1, x0, y1]),
                    Mark::Line([x0, y1, x0, y0]),
                ]);
            }
            s.items.push(p);
        }
        out.push(s);
    }
    out
}

/// Sách nhỏ: tờ giấy ngang, mỗi mặt hai trang, in hai mặt lật cạnh ngắn rồi gấp đôi cả xấp.
fn booklet(pages: &[Src], paper: &Paper, right_binding: bool) -> Vec<Sheet> {
    let a = paper.area(true);
    // lề đều bốn phía để nếp gấp trùng nhau ở hai mặt
    let m = a.left.max(a.right).max(a.top).max(a.bottom);
    let half = [(a.w / 2.0 - m).max(1.0), (a.h - 2.0 * m).max(1.0)];
    let n = pages.len().next_multiple_of(4);
    let side = |left: usize, right: usize| {
        let (left, right) = if right_binding {
            (right, left)
        } else {
            (left, right)
        };
        let put = |i: usize, x: f32| {
            let &(page, w, h) = pages.get(i)?;
            Some(fit_cell(page, w, h, false, [x, m, half[0], half[1]]))
        };
        Sheet {
            landscape: true,
            items: put(left, m)
                .into_iter()
                .chain(put(right, a.w / 2.0))
                .collect(),
            ..Default::default()
        }
    };
    (0..n / 4)
        .flat_map(|s| [side(n - 1 - 2 * s, 2 * s), side(2 * s + 1, n - 2 - 2 * s)])
        .collect()
}

/// Tên hàng kiểu bảng tính: A, B… Z, AA…
fn letters(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            return s;
        }
        n = n / 26 - 1;
    }
}

/// Chia một trang ra nhiều tờ, chồng mép `overlap_mm`.
fn tile((page, w, h): Src, paper: &Paper, l: &Layout) -> Vec<Sheet> {
    let ar = &l.arrange;
    let k = (ar.tile_percent / 100.0).clamp(0.01, 40.0);
    let (pw, ph) = (w.max(1.0) * k, h.max(1.0) * k);
    let mut sides = orients(l.orient).to_vec();
    if w > h {
        sides.reverse(); // ngang hàng nhau thì ưu tiên hướng của trang
    }
    if ar.tile_large_only
        && let Some(&landscape) = sides.iter().find(|&&s| fits(pw, ph, paper.area(s)))
    {
        let a = paper.area(landscape);
        let one = fit_cell(
            page,
            w,
            h,
            false,
            [(a.w - pw) / 2.0, (a.h - ph) / 2.0, pw, ph],
        );
        return vec![Sheet {
            landscape,
            items: vec![one],
            ..Default::default()
        }];
    }
    let strip = if ar.labels { MARK_FONT * 1.6 } else { 0.0 };
    // vùng dùng được của một tờ và độ chồng mép
    let usable = |landscape: bool| {
        let a = paper.area(landscape);
        let uw = (a.w - a.left - a.right).max(20.0);
        let uh = (a.h - a.top - a.bottom - strip).max(20.0);
        let o = (ar.overlap_mm.max(0.0) * MM).min(uw / 2.0).min(uh / 2.0);
        (a, uw, uh, o)
    };
    let count = |len: f32, u: f32, o: f32| {
        if len <= u + E {
            1
        } else {
            ((len - o - E) / (u - o)).ceil().max(1.0) as usize
        }
    };
    let grid = |landscape: bool| {
        let (_, uw, uh, o) = usable(landscape);
        (count(pw, uw, o), count(ph, uh, o))
    };
    let landscape = sides
        .into_iter()
        .min_by_key(|&s| grid(s).0 * grid(s).1)
        .unwrap_or_default();
    let (a, uw, uh, o) = usable(landscape);
    let (cols, rows) = grid(landscape);
    let (l0, t0, r0, b0) = (a.left, a.top, a.left + uw, a.top + uh);
    const TICK: f32 = 5.0 * MM;
    let mut out = vec![];
    for r in 0..rows {
        for c in 0..cols {
            let mut marks = vec![];
            if ar.cut_marks && o > 0.0 {
                // vạch ở giữa phần chồng mép: cùng một vị trí của trang trên cả hai tờ
                let near = |i: usize, lo: f32| (i > 0).then_some(lo + o / 2.0);
                let far = |i: usize, n: usize, hi: f32| (i + 1 < n).then_some(hi - o / 2.0);
                for x in [near(c, l0), far(c, cols, r0)].into_iter().flatten() {
                    marks.push(Mark::Line([x, t0, x, t0 + TICK]));
                    marks.push(Mark::Line([x, b0 - TICK, x, b0]));
                }
                for y in [near(r, t0), far(r, rows, b0)].into_iter().flatten() {
                    marks.push(Mark::Line([l0, y, l0 + TICK, y]));
                    marks.push(Mark::Line([r0 - TICK, y, r0, y]));
                }
            }
            if ar.labels {
                marks.push(Mark::Text {
                    at: [l0 + 2.0, b0 + 1.0],
                    text: format!(
                        "{} · {}{} / {}{}",
                        page + 1,
                        letters(r),
                        c + 1,
                        letters(rows - 1),
                        cols
                    ),
                });
            }
            out.push(Sheet {
                landscape,
                items: vec![Placed {
                    page,
                    x: l0 - c as f32 * (uw - o),
                    y: t0 - r as f32 * (uh - o),
                    w: pw,
                    h: ph,
                    turn: 0,
                    scale: k,
                    clip: Some([l0, t0, r0, b0]),
                }],
                paper: None,
                marks,
            });
        }
    }
    out
}

fn place(page: usize, w: f32, h: f32, turned: bool, a: &Area, l: &Layout) -> Placed {
    let (w, h) = if turned { (h, w) } else { (w, h) };
    let (w, h) = (w.max(1.0), h.max(1.0));
    let margins = matches!(l.scaling, Scaling::FitMargins | Scaling::ReduceMargins);
    let (rx, ry, rw, rh) = if margins {
        (
            a.left,
            a.top,
            (a.w - a.left - a.right).max(1.0),
            (a.h - a.top - a.bottom).max(1.0),
        )
    } else {
        (0.0, 0.0, a.w, a.h)
    };
    let fit = (rw / w).min(rh / h);
    // khổ giấy driver báo có sai số làm tròn: lệch dưới 0,2% coi như vừa khít, giữ đúng 100%
    let fit1 = if (fit - 1.0).abs() < 0.002 { 1.0 } else { fit };
    let scale = match l.scaling {
        Scaling::Actual => 1.0,
        Scaling::FitPaper | Scaling::FitMargins => fit1,
        Scaling::ReducePaper | Scaling::ReduceMargins => fit1.min(1.0),
        Scaling::Custom => (l.custom_percent / 100.0).clamp(0.01, 40.0),
    };
    let (pw, ph) = (w * scale, h * scale);
    let (x, y) = if l.center {
        (rx + (rw - pw) / 2.0, ry + (rh - ph) / 2.0)
    } else {
        (rx + l.offset_mm[0] * MM, ry + l.offset_mm[1] * MM)
    };
    Placed {
        page,
        x,
        y,
        w: pw,
        h: ph,
        turn: turned as u8,
        scale,
        clip: None,
    }
}

/// Đảo thứ tự. In hai mặt thì đảo theo từng tờ (cặp mặt trước / sau), không đảo từng mặt.
fn reverse(sheets: &mut Vec<Sheet>, duplex: bool) {
    if !duplex {
        sheets.reverse();
        return;
    }
    pad_even(sheets);
    let mut out = Vec::with_capacity(sheets.len());
    for pair in sheets.chunks(2).rev() {
        out.extend_from_slice(pair);
    }
    *sheets = out;
}

fn pad_even(sheets: &mut Vec<Sheet>) {
    if sheets.len() % 2 == 1 {
        let last = sheets.last();
        sheets.push(Sheet {
            landscape: last.is_some_and(|s| s.landscape),
            paper: last.and_then(|s| s.paper),
            ..Default::default()
        });
    }
}

/// Số tờ giấy vật lý của một bản.
pub fn paper_count(sides: usize, duplex: bool) -> usize {
    if duplex { sides.div_ceil(2) } else { sides }
}

/// Nhân bản khi driver không tự làm được. In hai mặt: chèn mặt trắng để bản sau không bắt đầu
/// ở mặt sau của bản trước.
pub fn repeat(mut sheets: Vec<Sheet>, copies: u32, collate: bool, duplex: bool) -> Vec<Sheet> {
    if copies <= 1 {
        return sheets;
    }
    if duplex {
        pad_even(&mut sheets);
    }
    let n = copies as usize;
    if collate {
        return std::iter::repeat_n(sheets, n).flatten().collect();
    }
    sheets
        .chunks(if duplex { 2 } else { 1 })
        .flat_map(|c| std::iter::repeat_n(c, n).flatten().cloned())
        .collect()
}

/// In hai mặt thủ công: tách thành các mặt trước và các mặt sau (đã nhân bản, cùng số tờ).
pub fn split_manual(sheets: Vec<Sheet>, copies: u32, collate: bool) -> (Vec<Sheet>, Vec<Sheet>) {
    let mut all = repeat(sheets, copies, collate, true);
    pad_even(&mut all);
    let (mut front, mut back) = (vec![], vec![]);
    for (i, s) in all.into_iter().enumerate() {
        if i % 2 == 0 { &mut front } else { &mut back }.push(s);
    }
    (front, back)
}

/// Sắp mặt sau theo cách xấp giấy được nạp lại.
pub fn arrange_back(back: &[Sheet], reversed: bool, turned: bool, papers: &Papers) -> Vec<Sheet> {
    let mut v = back.to_vec();
    if reversed {
        v.reverse();
    }
    if turned {
        v.iter_mut().for_each(|s| s.turn_over(papers));
    }
    v
}
