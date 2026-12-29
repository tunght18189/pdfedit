//! Một tab = một tài liệu đang mở, cùng trạng thái xem của nó.

use super::settings::{Fit, Layout};
use eframe::egui::{Pos2, Rect, TextureHandle, Vec2};
use image::RgbaImage;
use pdfedit::engine::{Editor, PageGeom};
use pdfedit::geom::{Affine, R};
use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

pub const MARGIN: f32 = 16.0;
pub const GAP: f32 = 12.0;

pub struct PageTex {
    pub version: u64,
    pub width_px: u32,
    pub height_px: u32,
    pub lcd: bool,
    pub tex: TextureHandle,
    pub img: RgbaImage,
    pub night: bool,
}

/// Thao tác kéo chuột đang diễn ra. Toạ độ "disp" là point hiển thị của trang (gốc trên-trái).
pub enum Drag {
    None,
    Pan,
    /// đang bôi chọn chữ (vùng chọn nằm ở `Tab::tsel`)
    Text,
    Rect {
        page: usize,
        start: Pos2,
        cur: Pos2,
    },
    Lasso {
        page: usize,
        pts: Vec<Pos2>,
    },
    Move {
        start: Pos2,
        cur: Pos2,
    },
    /// (hu, hv): vị trí điểm kéo trong khung đơn vị của đối tượng
    Resize {
        hu: f32,
        hv: f32,
        cur: Pos2,
    },
    Rotate {
        start: Pos2,
        cur: Pos2,
    },
    /// đang vẽ chú thích (toạ độ hiển thị của trang `page`)
    Draw {
        page: usize,
        pts: Vec<Pos2>,
    },
    /// kéo / đổi kích thước chú thích đang chọn
    AMove {
        start: Pos2,
        cur: Pos2,
    },
    AResize {
        hu: f32,
        hv: f32,
        cur: Pos2,
    },
}

impl Drag {
    pub fn is_object(&self) -> bool {
        matches!(
            self,
            Drag::Move { .. } | Drag::Resize { .. } | Drag::Rotate { .. }
        )
    }
}

pub struct Selected {
    pub page: usize,
    pub index: usize,
    /// cụm chữ trong một dòng nhiều cụm (xem `ObjInfo::part`)
    pub part: Option<usize>,
    /// ô đơn vị -> toạ độ trang (giữ góc xoay của ảnh)
    pub frame: Affine,
    /// khung bao trục thẳng, toạ độ trang
    pub bounds: R,
    /// ảnh xem trước (render đúng khung bao) để kéo mượt bằng GPU
    pub preview: Option<TextureHandle>,
}

/// Một tài liệu đang mở. Có thể được xem trong nhiều tab (ví dụ hai nửa của Split View).
pub struct DocSlot {
    pub id: u64,
    pub ed: Editor,
    /// file ảnh gốc (tài liệu tạo từ ảnh, chưa lưu thành PDF)
    pub source_hint: Option<std::path::PathBuf>,
    /// ảnh thu nhỏ dùng chung cho mọi tab xem tài liệu này
    pub thumbs: HashMap<usize, (u64, bool, TextureHandle)>,
}

impl DocSlot {
    pub fn new(id: u64, ed: Editor) -> Self {
        DocSlot {
            id,
            ed,
            source_hint: None,
            thumbs: HashMap::new(),
        }
    }

    /// File gốc trên đĩa: PDF đang mở, hoặc ảnh đã tạo ra tài liệu này.
    pub fn source_path(&self) -> Option<&std::path::Path> {
        self.ed.path.as_deref().or(self.source_hint.as_deref())
    }

    pub fn title(&self) -> String {
        let name = self
            .source_path()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| super::i18n::tr("Chưa đặt tên", "Untitled").to_string());
        format!("{}{}", name, if self.ed.dirty { "*" } else { "" })
    }
}

/// Một khung xem (tab) của một tài liệu: trang, zoom, cuộn, lựa chọn...
pub struct Tab {
    pub id: u64,
    /// id của DocSlot
    pub doc: u64,
    pub page: usize,
    pub zoom: f32,
    pub fit: Fit,
    pub scroll: Vec2,
    pub scroll_set: bool,
    pub pending_scroll_to: Option<usize>,
    /// phím ↑ / ↓: số bước cuộn đang chờ (âm = lên), hết trang thì sang trang
    pub pending_step: i32,
    /// (trang, x, y toạ độ trang): cuộn để điểm này lên đầu khung, sau `pending_scroll_to`
    pub pending_top: Option<(usize, f32, f32)>,
    pub last_zoom_change: Instant,
    pub wheel_acc: f32,
    pub sel: Option<Selected>,
    /// chú thích đang chọn
    pub asel: Option<super::annotui::ASel>,
    /// chữ đang chọn (công cụ Chọn chữ)
    pub tsel: Option<super::textsel::TextSel>,
    pub drag: Drag,
    pub tex: HashMap<usize, PageTex>,
    pub thumb_sel: BTreeSet<usize>,
    pub thumb_anchor: usize,
    pub thumb_drag: Option<Vec<usize>>,
    /// khung thumbnail trên màn hình ở khung hình trước (để tính vị trí thả)
    pub thumb_rects: Vec<Rect>,
    /// khung từng trang trên màn hình ở khung hình trước
    pub page_screen: Vec<Option<Rect>>,
    /// khung xem trên màn hình ở khung hình trước
    pub view_screen: Rect,
    /// (trang, toạ độ hiển thị) dưới con trỏ chuột
    pub hover: Option<(usize, Pos2)>,
    /// xoay chỉ khi xem (không ghi vào file): 0..3 = 0°, 90°, 180°, 270° theo chiều kim đồng hồ
    pub view_rot: u8,
    /// phiên bản tài liệu lần vẽ trước (để biết tab khác vừa sửa tài liệu này)
    pub seen_doc_version: u64,
    /// trạng thái Find (Ctrl+F) của tab này
    pub find: super::findbar::FindState,
}

impl Tab {
    pub fn new(id: u64, doc: u64) -> Self {
        Tab {
            id,
            doc,
            page: 0,
            zoom: 1.0,
            fit: Fit::Width,
            scroll: Vec2::ZERO,
            scroll_set: true,
            pending_scroll_to: None,
            pending_step: 0,
            pending_top: None,
            last_zoom_change: Instant::now(),
            wheel_acc: 0.0,
            sel: None,
            asel: None,
            tsel: None,
            drag: Drag::None,
            tex: HashMap::new(),
            thumb_sel: [0].into(),
            thumb_anchor: 0,
            thumb_drag: None,
            thumb_rects: vec![],
            page_screen: vec![],
            view_screen: Rect::NOTHING,
            hover: None,
            view_rot: 0,
            seen_doc_version: 0,
            find: Default::default(),
        }
    }

    /// Gọi sau khi số trang / thứ tự trang có thể đã đổi.
    pub fn after_doc_change(&mut self, ed: &Editor) {
        let n = ed.page_count();
        if n == 0 {
            self.page = 0;
        } else if self.page >= n {
            self.page = n - 1;
        }
        self.thumb_sel.retain(|&i| i < n);
        self.sel = None;
        self.asel = None;
        self.drag = Drag::None;
    }

    pub fn goto(&mut self, p: usize, n: usize) {
        if n == 0 {
            return;
        }
        let p = p.min(n - 1);
        self.page = p;
        self.pending_scroll_to = Some(p);
        self.pending_top = None;
        self.thumb_sel = [p].into();
        self.thumb_anchor = p;
        if self.sel.as_ref().map(|s| s.page != p).unwrap_or(false) {
            self.sel = None;
        }
    }

    pub fn selected_pages(&self) -> Vec<usize> {
        if self.thumb_sel.is_empty() {
            vec![self.page]
        } else {
            self.thumb_sel.iter().copied().collect()
        }
    }
}

/// Bố cục các trang trong "không gian tài liệu" (pixel màn hình, gốc trên-trái).
/// Trả về khung từng trang (None = không hiển thị ở chế độ này) và kích thước tổng.
/// Các trang trên mỗi hàng khi xem hai trang. `cover`: trang đầu đứng riêng như trang bìa.
pub fn facing_rows(n: usize, cover: bool) -> Vec<Vec<usize>> {
    let mut rows = vec![];
    let mut i = 0;
    if cover && n > 0 {
        rows.push(vec![0]);
        i = 1;
    }
    while i < n {
        rows.push((i..(i + 2).min(n)).collect());
        i += 2;
    }
    rows
}

/// Hàng (cặp trang) chứa trang `p`.
pub fn facing_row_of(n: usize, cover: bool, p: usize) -> Vec<usize> {
    facing_rows(n, cover)
        .into_iter()
        .find(|r| r.contains(&p))
        .unwrap_or_else(|| vec![p.min(n.saturating_sub(1))])
}

/// Trang đầu của hàng kế tiếp / hàng trước; None nếu đã ở hàng cuối / đầu.
pub fn next_row(
    n: usize,
    layout: Layout,
    cover: bool,
    current: usize,
    forward: bool,
) -> Option<usize> {
    if !layout.is_facing() {
        return if forward {
            Some(current + 1).filter(|&p| p < n)
        } else {
            current.checked_sub(1)
        };
    }
    let rows = facing_rows(n, cover);
    let i = rows.iter().position(|r| r.contains(&current))?;
    let i = if forward { i + 1 } else { i.checked_sub(1)? };
    rows.get(i)?.first().copied()
}

/// Phím ↑ / ↓ làm gì với hàng trang đang xem.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    /// cuộn tới vị trí này
    Scroll(f32),
    /// sang hàng trang khác
    Turn,
}

/// `row`: chiều cao hàng trang; `view`: chiều cao khung xem; `max`: vị trí cuộn lớn nhất.
pub fn key_step(continuous: bool, row: f32, view: f32, scroll: f32, max: f32, down: bool) -> Step {
    // cả trang nằm gọn trong khung: mỗi lần bấm là một trang. Trang quá nhỏ (nhiều trang cùng lúc
    // trên màn hình cuộn liên tục) thì cuộn đều.
    if continuous {
        if row <= view && row > view * 0.5 {
            return Step::Turn;
        }
    } else if (down && scroll >= max - 1.0) || (!down && scroll <= 1.0) {
        return Step::Turn;
    }
    let d = (view * 0.12).clamp(40.0, 160.0);
    Step::Scroll((scroll + if down { d } else { -d }).clamp(0.0, max))
}

pub fn compute_layout(
    sizes: &[(f32, f32)],
    zoom: f32,
    layout: Layout,
    current: usize,
    cover: bool,
) -> (Vec<Option<Rect>>, Vec2) {
    let n = sizes.len();
    let mut rects = vec![None; n];
    if n == 0 {
        return (rects, Vec2::ZERO);
    }
    let sz = |i: usize| Vec2::new(sizes[i].0 * zoom, sizes[i].1 * zoom);
    // các hàng: mỗi hàng 1 hoặc 2 trang
    let rows: Vec<Vec<usize>> = match layout {
        Layout::Single => vec![vec![current.min(n - 1)]],
        Layout::Continuous => (0..n).map(|i| vec![i]).collect(),
        Layout::Facing => vec![facing_row_of(n, cover, current.min(n - 1))],
        Layout::FacingContinuous => facing_rows(n, cover),
    };
    let row_w = |r: &Vec<usize>| {
        r.iter().map(|&i| sz(i).x).sum::<f32>() + GAP * (r.len().saturating_sub(1)) as f32
    };
    let max_w = rows.iter().map(row_w).fold(0.0, f32::max);
    let mut y = MARGIN;
    for r in &rows {
        let w = row_w(r);
        let h = r.iter().map(|&i| sz(i).y).fold(0.0, f32::max);
        let mut x = MARGIN + (max_w - w) / 2.0;
        for &i in r {
            let s = sz(i);
            rects[i] = Some(Rect::from_min_size(Pos2::new(x, y + (h - s.y) / 2.0), s));
            x += s.x + GAP;
        }
        y += h + GAP;
    }
    (rects, Vec2::new(max_w + 2.0 * MARGIN, y - GAP + MARGIN))
}

/// Mức zoom để vừa chiều rộng / vừa trang, tính theo trang (hoặc cặp trang) hiện tại.
pub fn fit_zoom(
    sizes: &[(f32, f32)],
    layout: Layout,
    current: usize,
    view: Vec2,
    fit: Fit,
    cover: bool,
) -> Option<f32> {
    if sizes.is_empty() || fit == Fit::None {
        return None;
    }
    let c = current.min(sizes.len() - 1);
    let row_dims = |r: &Vec<usize>| -> (f32, f32) {
        let w: f32 = r.iter().map(|&i| sizes[i].0).sum();
        let h = r.iter().map(|&i| sizes[i].1).fold(0.0, f32::max);
        (w, h)
    };
    // cuộn liên tục: tính theo trang (cặp trang) lớn nhất để zoom không nhảy khi cuộn
    let (w, h) = match (layout.is_continuous(), layout.is_facing()) {
        (true, false) => sizes
            .iter()
            .fold((0.0f32, 0.0f32), |a, s| (a.0.max(s.0), a.1.max(s.1))),
        (true, true) => facing_rows(sizes.len(), cover)
            .iter()
            .map(row_dims)
            .fold((0.0f32, 0.0f32), |a, s| (a.0.max(s.0), a.1.max(s.1))),
        (false, true) => row_dims(&facing_row_of(sizes.len(), cover, c)),
        (false, false) => sizes[c],
    };
    let gaps = if layout.is_facing() { GAP } else { 0.0 };
    let zw = (view.x - 2.0 * MARGIN - gaps - 14.0) / w;
    let zh = (view.y - 2.0 * MARGIN) / h;
    let z = match fit {
        Fit::Width => zw,
        Fit::Page => zw.min(zh),
        Fit::None => return None,
    };
    Some(z.clamp(0.05, 16.0))
}

/// Toạ độ màn hình <-> toạ độ hiển thị của trang có khung `r`.
pub fn s2d(r: Rect, zoom: f32, s: Pos2) -> Pos2 {
    Pos2::new((s.x - r.min.x) / zoom, (s.y - r.min.y) / zoom)
}
pub fn d2s(r: Rect, zoom: f32, d: Pos2) -> Pos2 {
    r.min + d.to_vec2() * zoom
}

pub fn apply(m: &Affine, p: Pos2) -> Pos2 {
    let (x, y) = m.apply(p.x, p.y);
    Pos2::new(x, y)
}

/// Phép biến đổi từ toạ độ hiển thị của trang (rộng `w`, cao `h`) sang toạ độ hiển thị sau khi
/// "xoay khi xem" `rot` lần 90° theo chiều kim đồng hồ.
pub fn rot_affine(rot: u8, w: f32, h: f32) -> Affine {
    match rot % 4 {
        1 => Affine::new(0.0, 1.0, -1.0, 0.0, h, 0.0),
        2 => Affine::new(-1.0, 0.0, 0.0, -1.0, w, h),
        3 => Affine::new(0.0, -1.0, 1.0, 0.0, 0.0, w),
        _ => Affine::IDENTITY,
    }
}

/// Hình học trang theo khung xem (đã tính "xoay khi xem").
pub fn view_geom(ed: &Editor, page: usize, rot: u8) -> anyhow::Result<PageGeom> {
    let g = ed.geom(page)?;
    if rot.is_multiple_of(4) {
        return Ok(g);
    }
    let r = rot_affine(rot, g.disp_w, g.disp_h);
    let to_disp = g.to_disp.then(&r);
    let (w, h) = if rot % 2 == 1 {
        (g.disp_h, g.disp_w)
    } else {
        (g.disp_w, g.disp_h)
    };
    Ok(PageGeom {
        to_disp,
        to_page: to_disp.invert(),
        disp_w: w,
        disp_h: h,
    })
}

/// Kích thước hiển thị các trang theo khung xem.
pub fn view_sizes(ed: &Editor, rot: u8) -> Vec<(f32, f32)> {
    (0..ed.page_count())
        .map(|i| {
            view_geom(ed, i, rot)
                .map(|g| (g.disp_w, g.disp_h))
                .unwrap_or((595.0, 842.0))
        })
        .collect()
}

/// Render trang theo khung xem: đúng `w`×`h` pixel, đã xoay khi xem.
pub fn render_view(
    ed: &Editor,
    page: usize,
    w: u32,
    h: u32,
    lcd: bool,
    rot: u8,
) -> anyhow::Result<RgbaImage> {
    match rot % 4 {
        1 => Ok(image::imageops::rotate90(&ed.render_px(page, h, w, lcd)?)),
        2 => Ok(image::imageops::rotate180(&ed.render_px(page, w, h, lcd)?)),
        3 => Ok(image::imageops::rotate270(&ed.render_px(page, h, w, lcd)?)),
        _ => ed.render_px(page, w, h, lcd),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hang_trang_ke_tiep() {
        let f = |l, cover, p, fw| next_row(5, l, cover, p, fw);
        assert_eq!(f(Layout::Single, false, 0, true), Some(1));
        assert_eq!(f(Layout::Single, false, 4, true), None);
        assert_eq!(f(Layout::Single, false, 0, false), None);
        // 0 | 1 2 | 3 4
        assert_eq!(f(Layout::Facing, true, 1, true), Some(3));
        assert_eq!(f(Layout::Facing, true, 4, false), Some(1));
        // 0 1 | 2 3 | 4
        assert_eq!(f(Layout::Facing, false, 3, true), Some(4));
        assert_eq!(f(Layout::Facing, false, 1, false), None);
    }

    #[test]
    fn phim_len_xuong() {
        // từng trang, trang vừa khung: sang trang ngay
        assert_eq!(key_step(false, 700.0, 800.0, 0.0, 0.0, true), Step::Turn);
        assert_eq!(key_step(false, 700.0, 800.0, 0.0, 0.0, false), Step::Turn);
        // trang dài: cuộn tới đáy rồi mới sang trang
        assert_eq!(
            key_step(false, 1500.0, 800.0, 0.0, 700.0, true),
            Step::Scroll(96.0)
        );
        assert_eq!(
            key_step(false, 1500.0, 800.0, 690.0, 700.0, true),
            Step::Scroll(700.0)
        );
        assert_eq!(
            key_step(false, 1500.0, 800.0, 700.0, 700.0, true),
            Step::Turn
        );
        // cuộn liên tục: trang dài thì cuộn qua ranh giới trang
        assert_eq!(
            key_step(true, 1500.0, 800.0, 700.0, 9000.0, true),
            Step::Scroll(796.0)
        );
        assert_eq!(key_step(true, 780.0, 800.0, 0.0, 9000.0, true), Step::Turn);
    }
}
