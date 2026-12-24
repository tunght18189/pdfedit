//! Dàn trang PDF lên tờ giấy. Hàm thuần: không gọi PDFium hay Windows, dùng chung cho xem trước
//! và in thật. Đơn vị point (1/72 inch), gốc toạ độ ở góc trên-trái tờ giấy (mép giấy thật).

use super::MM;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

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
    Text(Text),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Text {
    /// đỉnh dòng chữ, tại mép trái / giữa / mép phải tuỳ `align`
    pub at: [f32; 2],
    pub text: String,
    pub size: f32,
    pub align: Align,
    /// số lần xoay 90° quanh `at`
    pub turn: u8,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Đầu / chân trang chỉ có trên bản in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Stamp {
    pub on: bool,
    /// [đầu trang, chân trang] × [trái, giữa, phải]; hiểu {trang} {tổng} {tờ} {số tờ}
    pub cells: [[String; 3]; 2],
    pub size: f32,
    /// khoảng cách tới mép giấy
    pub inset_mm: f32,
    /// chừa chỗ để chữ không đè nội dung
    pub reserve: bool,
}

impl Default for Stamp {
    fn default() -> Self {
        let mut cells: [[String; 3]; 2] = Default::default();
        cells[1][1] = "{trang}/{tổng}".into();
        Stamp {
            on: false,
            cells,
            size: 9.0,
            inset_mm: 8.0,
            reserve: true,
        }
    }
}

impl Stamp {
    fn used(&self, row: usize) -> bool {
        self.on && self.cells[row].iter().any(|c| !c.trim().is_empty())
    }

    /// Cao độ đỉnh dòng chữ ở đầu trang / chân trang.
    fn line_y(&self, row: usize, a: &Area) -> f32 {
        let inset = self.inset_mm.max(0.0) * MM;
        if row == 0 {
            a.top.max(inset)
        } else {
            a.h - a.bottom.max(inset) - self.size * LINE
        }
    }

    /// Phần giấy chừa ở trên và dưới.
    fn strips(&self, a: &Area, force: bool) -> [f32; 2] {
        let gap = self.size * 0.4;
        let on = |row| (self.reserve || force) && self.used(row);
        [
            if on(0) {
                self.line_y(0, a) + self.size * LINE + gap
            } else {
                0.0
            },
            if on(1) {
                a.h - self.line_y(1, a) + gap
            } else {
                0.0
            },
        ]
    }
}

/// Chiều cao một dòng so với cỡ chữ.
const LINE: f32 = 1.2;

/// Chữ chìm chỉ có trên bản in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Watermark {
    pub on: bool,
    pub text: String,
    /// 100 = dài hết khung trang
    pub percent: f32,
    /// độ, ngược chiều kim đồng hồ
    pub angle: f32,
    /// 0..=100
    pub opacity: f32,
    pub color: [u8; 3],
}

impl Default for Watermark {
    fn default() -> Self {
        Watermark {
            on: false,
            text: "BẢN SAO".into(),
            percent: 80.0,
            angle: 45.0,
            opacity: 20.0,
            color: [90, 90, 90],
        }
    }
}

impl Watermark {
    pub fn shown(&self) -> bool {
        self.on && !self.text.trim().is_empty() && self.opacity > 0.0
    }

    /// Cỡ chữ cho khung w × h; `unit` = bề rộng của chữ khi cỡ chữ là 1.
    pub fn font_size(&self, w: f32, h: f32, unit: f32) -> f32 {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        // khung chữ (unit × 1) xoay đi phải nằm gọn trong khung trang
        let (bw, bh) = (unit * cos + sin, unit * sin + cos);
        let full = (w / bw.max(0.01)).min(h / bh.max(0.01));
        (full * self.percent.clamp(5.0, 100.0) / 100.0).max(1.0)
    }
}

/// Phần của khung trang thực sự hiện trên tờ giấy: [trái, trên, phải, dưới].
pub fn visible_box(p: &Placed, a: &Area) -> [f32; 4] {
    let c = p.clip.unwrap_or([0.0, 0.0, a.w, a.h]);
    [
        p.x.max(c[0]).max(0.0),
        p.y.max(c[1]).max(0.0),
        (p.x + p.w).min(c[2]).min(a.w),
        (p.y + p.h).min(c[3]).min(a.h),
    ]
}

/// Vùng in [trái, trên, phải, dưới] cắt vào khổ trang; None = nằm ngoài trang.
pub fn crop(region: &[f32; 4], w: f32, h: f32) -> Option<[f32; 4]> {
    let r = [
        region[0].max(0.0),
        region[1].max(0.0),
        region[2].min(w),
        region[3].min(h),
    ];
    (r[2] - r[0] >= 1.0 && r[3] - r[1] >= 1.0).then_some(r)
}

/// Cỡ chữ của nhãn tờ.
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
        // chia tờ / vùng in: phần ngoài `clip` vốn không định in ở tờ này
        self.items.iter().any(|p| {
            let c = p.clip.unwrap_or([f32::MIN, f32::MIN, f32::MAX, f32::MAX]);
            p.x.max(c[0]) < -E
                || p.y.max(c[1]) < -E
                || !fits((p.x + p.w).min(c[2]), (p.y + p.h).min(c[3]), a)
        })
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
                Mark::Text(t) => {
                    t.at = [a.w - t.at[0], a.h - t.at[1]];
                    t.turn = (t.turn + 2) % 4;
                }
            }
        }
    }
}

/// Sai số cho phép khi so khổ trang với khổ giấy.
const E: f32 = 0.75;

fn fits(w: f32, h: f32, a: &Area) -> bool {
    w <= a.w + E && h <= a.h + E
}

/// Bảng tổng hợp chú thích.
#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub title: String,
    pub notes: Arc<Vec<Note>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// trang, loại, người viết, ngày
    pub head: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub stamp: Stamp,
    /// in thêm bảng tổng hợp chú thích sau tài liệu
    pub summary: Option<Summary>,
    /// tổng số trang của tài liệu, cho {tổng}
    pub total: usize,
    /// chỉ in vùng này của mỗi trang: [trái, trên, phải, dưới], point, theo kích thước hiển thị
    pub region: Option<[f32; 4]>,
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
    let full = pages;
    // vùng in: dàn như thể trang chỉ có vùng đó, rồi mở khung ra cả trang ở `expand`
    let pages: Vec<Src> = pages
        .iter()
        .filter_map(|&(p, w, h)| match &l.region {
            None => Some((p, w, h)),
            Some(r) => crop(r, w, h).map(|c| (p, c[2] - c[0], c[3] - c[1])),
        })
        .collect();
    if pages.is_empty() {
        return vec![];
    }
    let mode = l.arrange.mode;
    // nhãn tờ và nội dung chia tờ không được nằm dưới đầu / chân trang
    let force = mode == Mode::Tile;
    let reserved = |p: &Paper| {
        let one = |a: &Area| {
            let [t, b] = l.stamp.strips(a, force);
            Area {
                top: a.top.max(t),
                bottom: a.bottom.max(b),
                ..*a
            }
        };
        Paper {
            portrait: one(&p.portrait),
            landscape: one(&p.landscape),
        }
    };
    let main = reserved(&papers.main);
    let mut duplex = l.duplex;
    let mut sheets = match mode {
        Mode::Normal => normal(&pages, papers, l),
        Mode::NUp => n_up(&pages, &main, l),
        Mode::Tile => {
            duplex = false;
            pages.iter().flat_map(|&p| tile(p, &main, l)).collect()
        }
        Mode::Booklet => {
            duplex = true;
            booklet(&pages, &main, l.arrange.right_binding)
        }
    };
    if let Some(r) = &l.region {
        let size: HashMap<usize, (f32, f32)> = full.iter().map(|&(p, w, h)| (p, (w, h))).collect();
        for it in sheets.iter_mut().flat_map(|s| &mut s.items) {
            if let Some(&(w, h)) = size.get(&it.page)
                && let Some(c) = crop(r, w, h)
            {
                expand(it, w, h, c);
            }
        }
    }
    if l.stamp.used(0) || l.stamp.used(1) {
        let n = sheets.len();
        for (i, s) in sheets.iter_mut().enumerate() {
            let a = *papers.get(s.paper).area(s.landscape);
            stamp(s, &a, l, i + 1, n);
        }
    }
    if let Some(m) = &l.summary
        && !m.notes.is_empty()
    {
        // bảng bắt đầu ở một tờ mới
        if duplex {
            pad_even(&mut sheets);
        }
        let landscape = sheets.first().is_some_and(|s| s.landscape);
        sheets.extend(summary(m, papers.main.area(landscape), landscape));
    }
    if l.reverse {
        reverse(&mut sheets, duplex);
    }
    sheets
}

/// Bề rộng gần đúng của chữ Arial, tính dư một chút cho chữ có dấu và ký tự lạ.
fn text_width(s: &str, size: f32) -> f32 {
    // độ rộng chuẩn của Arial / Helvetica cho mã 32..=126, phần nghìn cỡ chữ
    const W: [u16; 95] = [
        278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556,
        556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722,
        722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722,
        667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556,
        556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500,
        500, 334, 260, 334, 584,
    ];
    let one = |c: char| match c {
        ' '..='~' => W[c as usize - 32] as u32,
        c if c.is_lowercase() => 610,
        c if c.is_uppercase() => 860,
        _ => 1000,
    };
    s.chars().map(one).sum::<u32>() as f32 / 1000.0 * size
}

/// Ngắt dòng theo từ; từ dài hơn cả dòng thì ngắt giữa từ.
fn wrap(s: &str, size: f32, width: f32) -> Vec<String> {
    let mut out = vec![];
    for para in s.replace("\r\n", "\n").split(['\n', '\r']) {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let joined = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if text_width(&joined, size) <= width {
                line = joined;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                line.push(c);
                if line.chars().count() > 1 && text_width(&line, size) > width {
                    line.pop();
                    out.push(std::mem::replace(&mut line, c.to_string()));
                }
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

fn summary(m: &Summary, a: &Area, landscape: bool) -> Vec<Sheet> {
    const HEAD: f32 = 8.0;
    const BODY: f32 = 10.0;
    let edge = 15.0 * MM;
    let (x0, x1) = (a.left.max(edge), a.w - a.right.max(edge));
    let (top, bottom) = (a.top.max(edge), a.h - a.bottom.max(edge));
    let blank = || Sheet {
        landscape,
        ..Default::default()
    };
    let mut out = vec![blank()];
    let mut y = top;
    // đặt một dòng; `keep` = chỗ phải còn lại phía dưới để không tách khỏi dòng sau
    let mut put = |text: String, x: f32, size: f32, keep: f32| {
        if y + size * LINE + keep > bottom && y > top {
            out.push(blank());
            y = top;
        }
        if let Some(s) = out.last_mut() {
            s.marks.push(Mark::Text(Text {
                at: [x, y],
                text,
                size,
                align: Align::Left,
                turn: 0,
            }));
        }
        y += size * LINE;
    };
    let indent = 10.0;
    for t in wrap(&m.title, 13.0, x1 - x0) {
        put(t, x0, 13.0, 30.0);
    }
    for n in m.notes.iter() {
        put(String::new(), x0, 5.0, HEAD + BODY * 2.0);
        for t in wrap(&n.head, HEAD, x1 - x0) {
            put(t, x0, HEAD, BODY * LINE);
        }
        for t in wrap(&n.text, BODY, x1 - x0 - indent) {
            put(t, x0 + indent, BODY, 0.0);
        }
    }
    // dòng trống chỉ để giãn cách
    for s in &mut out {
        s.marks
            .retain(|m| !matches!(m, Mark::Text(t) if t.text.is_empty()));
    }
    out
}

/// Đổi khung của vùng in `c` thành khung cả trang w × h, chỉ để lộ vùng đó.
fn expand(it: &mut Placed, w: f32, h: f32, c: [f32; 4]) {
    let k = it.scale;
    let mut see = [it.x, it.y, it.x + it.w, it.y + it.h];
    if let Some(o) = it.clip {
        see = [
            see[0].max(o[0]),
            see[1].max(o[1]),
            see[2].min(o[2]),
            see[3].min(o[3]),
        ];
    }
    it.clip = Some(see);
    // xoay 90° theo chiều kim đồng hồ: điểm (px, py) của trang thành (h - py, px)
    if it.turn % 2 == 1 {
        (it.x, it.y) = (it.x - (h - c[3]) * k, it.y - c[0] * k);
        (it.w, it.h) = (h * k, w * k);
    } else {
        (it.x, it.y) = (it.x - c[0] * k, it.y - c[1] * k);
        (it.w, it.h) = (w * k, h * k);
    }
}

/// Đầu / chân trang: theo từng mặt giấy; riêng sách nhỏ theo từng nửa tờ. Mặt trắng thì bỏ qua.
fn stamp(s: &mut Sheet, a: &Area, l: &Layout, sheet: usize, sheets: usize) {
    let st = &l.stamp;
    let inset = st.inset_mm.max(0.0) * MM;
    let (left, right) = (a.left.max(inset), a.w - a.right.max(inset));
    let number = |v: Option<usize>| v.map_or(0, |p| p + 1);
    let frames: Vec<(f32, f32, usize, usize)> = if l.arrange.mode == Mode::Booklet {
        let (mid, gap) = (a.w / 2.0, inset.max(4.0 * MM));
        s.items
            .iter()
            .map(|p| {
                let v = visible_box(p, a);
                let (x0, x1) = if (v[0] + v[2]) / 2.0 < mid {
                    (left, mid - gap)
                } else {
                    (mid + gap, right)
                };
                (x0, x1, p.page + 1, p.page + 1)
            })
            .collect()
    } else if s.items.is_empty() {
        vec![]
    } else {
        let lo = number(s.items.iter().map(|p| p.page).min());
        let hi = number(s.items.iter().map(|p| p.page).max());
        vec![(left, right, lo, hi)]
    };
    for (x0, x1, lo, hi) in frames {
        let page = if lo == hi {
            lo.to_string()
        } else {
            format!("{lo}–{hi}")
        };
        for (row, cells) in st.cells.iter().enumerate() {
            let y = st.line_y(row, a);
            let places = [
                (Align::Left, x0),
                (Align::Center, (x0 + x1) / 2.0),
                (Align::Right, x1),
            ];
            for (cell, (align, x)) in cells.iter().zip(places) {
                if cell.trim().is_empty() {
                    continue;
                }
                let text = fill_tokens(
                    cell,
                    &[
                        (&["{trang}", "{page}"], &page),
                        (&["{tổng}", "{total}"], &l.total.to_string()),
                        (&["{tờ}", "{sheet}"], &sheet.to_string()),
                        (&["{số tờ}", "{sheets}"], &sheets.to_string()),
                    ],
                );
                s.marks.push(Mark::Text(Text {
                    at: [x, y],
                    text,
                    size: st.size,
                    align,
                    turn: 0,
                }));
            }
        }
    }
}

/// Thay các mã trong ngoặc nhọn, một lượt từ trái sang phải (giá trị vừa thay không bị thay tiếp).
pub fn fill_tokens(s: &str, tokens: &[(&[&str], &str)]) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let hit = tokens
            .iter()
            .flat_map(|(names, v)| names.iter().map(move |n| (*n, *v)))
            .find(|(n, _)| rest.starts_with(n));
        match hit {
            Some((n, v)) => {
                out.push_str(v);
                rest = &rest[n.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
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
                marks.push(Mark::Text(Text {
                    at: [l0 + 2.0, b0 + 1.0],
                    size: MARK_FONT,
                    align: Align::Left,
                    turn: 0,
                    text: format!(
                        "{} · {}{} / {}{}",
                        page + 1,
                        letters(r),
                        c + 1,
                        letters(rows - 1),
                        cols
                    ),
                }));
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
    let [t, b] = l.stamp.strips(a, false);
    let (rx, ry, rw, rh) = if margins {
        let (t, b) = (a.top.max(t), a.bottom.max(b));
        (
            a.left,
            t,
            (a.w - a.left - a.right).max(1.0),
            (a.h - t - b).max(1.0),
        )
    } else {
        (0.0, t, a.w, (a.h - t - b).max(1.0))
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
