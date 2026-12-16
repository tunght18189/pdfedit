//! Một tab = một tài liệu đang mở, cùng trạng thái xem của nó.

use super::settings::{Fit, Layout};
use eframe::egui::{Pos2, Rect, TextureHandle, Vec2};
use image::RgbaImage;
use pdfedit::engine::Editor;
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
    Rect { page: usize, start: Pos2, cur: Pos2 },
    Lasso { page: usize, pts: Vec<Pos2> },
    Move { start: Pos2, cur: Pos2 },
    /// (hu, hv): vị trí điểm kéo trong khung đơn vị của đối tượng
    Resize { hu: f32, hv: f32, cur: Pos2 },
    Rotate { start: Pos2, cur: Pos2 },
}

impl Drag {
    pub fn is_object(&self) -> bool {
        matches!(self, Drag::Move { .. } | Drag::Resize { .. } | Drag::Rotate { .. })
    }
}

pub struct Selected {
    pub page: usize,
    pub index: usize,
    /// ô đơn vị -> toạ độ trang (giữ góc xoay của ảnh)
    pub frame: Affine,
    /// khung bao trục thẳng, toạ độ trang
    pub bounds: R,
    /// ảnh xem trước (render đúng khung bao) để kéo mượt bằng GPU
    pub preview: Option<TextureHandle>,
}

pub struct Tab {
    pub id: u64,
    pub ed: Editor,
    pub page: usize,
    pub zoom: f32,
    pub fit: Fit,
    pub scroll: Vec2,
    pub scroll_set: bool,
    pub pending_scroll_to: Option<usize>,
    pub last_zoom_change: Instant,
    pub wheel_acc: f32,
    pub sel: Option<Selected>,
    pub drag: Drag,
    pub tex: HashMap<usize, PageTex>,
    pub thumbs: HashMap<usize, (u64, bool, TextureHandle)>,
    pub thumb_sel: BTreeSet<usize>,
    pub thumb_anchor: usize,
    pub thumb_drag: Option<Vec<usize>>,
    /// khung thumbnail trên màn hình ở khung hình trước (để tính vị trí thả)
    pub thumb_rects: Vec<Rect>,
    /// khung từng trang trên màn hình ở khung hình trước
    pub page_screen: Vec<Option<Rect>>,
    /// (trang, toạ độ hiển thị) dưới con trỏ chuột
    pub hover: Option<(usize, Pos2)>,
    /// file ảnh gốc (tài liệu tạo từ ảnh, chưa lưu thành PDF)
    pub source_hint: Option<std::path::PathBuf>,
}

impl Tab {
    pub fn new(id: u64, ed: Editor) -> Self {
        Tab {
            id,
            ed,
            page: 0,
            zoom: 1.0,
            fit: Fit::Width,
            scroll: Vec2::ZERO,
            scroll_set: true,
            pending_scroll_to: None,
            last_zoom_change: Instant::now(),
            wheel_acc: 0.0,
            sel: None,
            drag: Drag::None,
            tex: HashMap::new(),
            thumbs: HashMap::new(),
            thumb_sel: [0].into(),
            thumb_anchor: 0,
            thumb_drag: None,
            thumb_rects: vec![],
            page_screen: vec![],
            hover: None,
            source_hint: None,
        }
    }

    pub fn title(&self) -> String {
        let name = self
            .ed
            .path
            .as_ref()
            .or(self.source_hint.as_ref())
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| super::i18n::tr("Chưa đặt tên", "Untitled").to_string());
        format!("{}{}", name, if self.ed.dirty { "*" } else { "" })
    }

    /// Gọi sau khi số trang / thứ tự trang có thể đã đổi.
    pub fn after_doc_change(&mut self) {
        let n = self.ed.page_count();
        if n == 0 {
            self.page = 0;
        } else if self.page >= n {
            self.page = n - 1;
        }
        self.thumb_sel.retain(|&i| i < n);
        self.sel = None;
        self.drag = Drag::None;
    }

    pub fn goto(&mut self, p: usize) {
        let n = self.ed.page_count();
        if n == 0 {
            return;
        }
        let p = p.min(n - 1);
        self.page = p;
        self.pending_scroll_to = Some(p);
        self.thumb_sel = [p].into();
        self.thumb_anchor = p;
        if self.sel.as_ref().map(|s| s.page != p).unwrap_or(false) {
            self.sel = None;
        }
    }

    pub fn selected_pages(&self) -> Vec<usize> {
        if self.thumb_sel.is_empty() { vec![self.page] } else { self.thumb_sel.iter().copied().collect() }
    }

    /// kích thước hiển thị (point) của mọi trang
    pub fn page_sizes(&self) -> Vec<(f32, f32)> {
        (0..self.ed.page_count())
            .map(|i| self.ed.geom(i).map(|g| (g.disp_w, g.disp_h)).unwrap_or((595.0, 842.0)))
            .collect()
    }
}

/// Bố cục các trang trong "không gian tài liệu" (pixel màn hình, gốc trên-trái).
/// Trả về khung từng trang (None = không hiển thị ở chế độ này) và kích thước tổng.
pub fn compute_layout(sizes: &[(f32, f32)], zoom: f32, layout: Layout, current: usize) -> (Vec<Option<Rect>>, Vec2) {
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
        Layout::Facing => {
            let s = current.min(n - 1) / 2 * 2;
            vec![(s..(s + 2).min(n)).collect()]
        }
        Layout::FacingContinuous => (0..n).step_by(2).map(|s| (s..(s + 2).min(n)).collect()).collect(),
    };
    let row_w = |r: &Vec<usize>| r.iter().map(|&i| sz(i).x).sum::<f32>() + GAP * (r.len().saturating_sub(1)) as f32;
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
pub fn fit_zoom(sizes: &[(f32, f32)], layout: Layout, current: usize, view: Vec2, fit: Fit) -> Option<f32> {
    if sizes.is_empty() || fit == Fit::None {
        return None;
    }
    let c = current.min(sizes.len() - 1);
    let pair_dims = |s: usize| -> (f32, f32) {
        let pair: Vec<usize> = (s..(s + 2).min(sizes.len())).collect();
        let w: f32 = pair.iter().map(|&i| sizes[i].0).sum();
        let h = pair.iter().map(|&i| sizes[i].1).fold(0.0, f32::max);
        (w, h)
    };
    // cuộn liên tục: tính theo trang (cặp trang) lớn nhất để zoom không nhảy khi cuộn
    let (w, h) = match (layout.is_continuous(), layout.is_facing()) {
        (true, false) => sizes.iter().fold((0.0f32, 0.0f32), |a, s| (a.0.max(s.0), a.1.max(s.1))),
        (true, true) => (0..sizes.len()).step_by(2).map(pair_dims).fold((0.0f32, 0.0f32), |a, s| (a.0.max(s.0), a.1.max(s.1))),
        (false, true) => pair_dims(c / 2 * 2),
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

