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

/// Một trang PDF đặt trên tờ giấy.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub page: usize,
    /// khung của trang trên tờ giấy (đã xoay nếu `rotated`)
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// nội dung xoay 90° theo chiều kim đồng hồ
    pub rotated: bool,
    /// 1.0 = đúng kích thước thật
    pub scale: f32,
}

/// Một mặt giấy. `items` rỗng = mặt trắng.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Sheet {
    pub landscape: bool,
    pub items: Vec<Placed>,
}

impl Sheet {
    /// Có trang nào tràn ra ngoài tờ giấy không (nội dung sẽ bị cắt).
    pub fn overflows(&self, paper: &Paper) -> bool {
        let a = paper.area(self.landscape);
        const E: f32 = 0.75;
        self.items
            .iter()
            .any(|p| p.x < -E || p.y < -E || p.x + p.w > a.w + E || p.y + p.h > a.h + E)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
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

/// Dàn từng trang lên một mặt giấy. `pages`: (chỉ số trang, rộng, cao) theo kích thước hiển thị.
pub fn plan(pages: &[(usize, f32, f32)], paper: &Paper, l: &Layout) -> Vec<Sheet> {
    let auto = |w: f32, h: f32| w > h;
    let first = pages.first().is_some_and(|&(_, w, h)| auto(w, h));
    let mut sheets: Vec<Sheet> = pages
        .iter()
        .map(|&(page, w, h)| {
            let landscape = match l.orient {
                Orient::Portrait => false,
                Orient::Landscape => true,
                Orient::Auto if l.duplex => first,
                Orient::Auto => auto(w, h),
            };
            let rotated = l.orient == Orient::Auto && w != h && auto(w, h) != landscape;
            Sheet {
                landscape,
                items: vec![place(page, w, h, rotated, paper.area(landscape), l)],
            }
        })
        .collect();
    if l.reverse {
        reverse(&mut sheets, l.duplex);
    }
    sheets
}

fn place(page: usize, w: f32, h: f32, rotated: bool, a: &Area, l: &Layout) -> Placed {
    let (w, h) = if rotated { (h, w) } else { (w, h) };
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
        rotated,
        scale,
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
        let landscape = sheets.last().is_some_and(|s| s.landscape);
        sheets.push(Sheet {
            landscape,
            items: vec![],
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
