//! Vùng xem trang: bố cục nhiều trang, cuộn/zoom, render, và thao tác trực tiếp lên nội dung.

use super::annotui::{self, ACtx};
use super::findbar;
use super::i18n::tr;
use super::settings::Fit;
use super::tab::{
    Drag, MARGIN, PageTex, Selected, Step, Tab, apply, compute_layout, d2s, fit_zoom, key_step,
    next_row, render_view, rot_affine, s2d, view_geom, view_sizes,
};
use super::textsel::{TextSel, Unit};
use super::util::{downscale, to_color_image, to_color_image_night};
use super::{App, FillMode, Tool};
use eframe::egui::{
    self, Color32, CursorIcon, Key, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2,
};
use pdfedit::engine::link::LinkTarget;
use pdfedit::engine::{Editor, ObjInfo, PageGeom};
use pdfedit::geom::{Affine, R, Region};
use std::time::Instant;

const BLUE: Color32 = Color32::from_rgb(40, 120, 230);
/// vị trí 8 điểm kéo trong khung đơn vị
const HANDLES: [(f32, f32); 8] = [
    (0.0, 0.0),
    (0.5, 0.0),
    (1.0, 0.0),
    (1.0, 0.5),
    (1.0, 1.0),
    (0.5, 1.0),
    (0.0, 1.0),
    (0.0, 0.5),
];

fn disp_rect_to_page(g: &PageGeom, a: Pos2, b: Pos2) -> R {
    let r = Rect::from_two_pos(a, b);
    R {
        x0: r.min.x,
        y0: r.min.y,
        x1: r.max.x,
        y1: r.max.y,
    }
    .transform(&g.to_page)
}

/// Phần trang đang thấy trên màn hình (trang chiếm nhiều chỗ nhất): (trang, [trái, trên, phải, dưới])
/// theo toạ độ hiển thị của trang khi không xoay lúc xem.
pub fn visible_region(tab: &Tab, ed: &Editor) -> Option<(usize, [f32; 4])> {
    let area = |r: &Rect| r.width().max(0.0) * r.height().max(0.0);
    let (page, full, seen) = tab
        .page_screen
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.map(|r| (i, r, r.intersect(tab.view_screen))))
        .filter(|(_, _, s)| s.is_positive())
        .max_by(|a, b| area(&a.2).total_cmp(&area(&b.2)))?;
    let g = view_geom(ed, page, tab.view_rot).ok()?;
    let r = disp_rect_to_page(
        &g,
        s2d(full, tab.zoom, seen.min),
        s2d(full, tab.zoom, seen.max),
    );
    Some((page, page_to_display(ed, page, &r)?))
}

/// Khung theo toạ độ trang PDF -> toạ độ hiển thị (gốc trên-trái).
pub fn page_to_display(ed: &Editor, page: usize, r: &R) -> Option<[f32; 4]> {
    let d = r.transform(&ed.geom(page).ok()?.to_disp);
    Some([d.x0, d.y0, d.x1, d.y1])
}

fn cursor_for_dir(v: Vec2) -> CursorIcon {
    let mut a = v.y.atan2(v.x).to_degrees();
    if a < 0.0 {
        a += 180.0;
    }
    let a = a % 180.0;
    if !(22.5..157.5).contains(&a) {
        CursorIcon::ResizeHorizontal
    } else if a < 67.5 {
        CursorIcon::ResizeNwSe
    } else if a < 112.5 {
        CursorIcon::ResizeVertical
    } else {
        CursorIcon::ResizeNeSw
    }
}

/// Ảnh xem trước của đối tượng (render riêng, nền trong suốt).
pub fn make_selection(
    ctx: &egui::Context,
    ed: &Editor,
    tab_id: u64,
    page: usize,
    info: &ObjInfo,
) -> Selected {
    let preview = ed
        .render_cluster(page, info.index, info.part, Some(1600))
        .ok()
        .map(|(img, _)| {
            ctx.load_texture(
                format!("sel{}", tab_id),
                to_color_image(&img),
                egui::TextureOptions::LINEAR,
            )
        });
    let of_bounds = Affine::new(
        info.bounds.w(),
        0.0,
        0.0,
        info.bounds.h(),
        info.bounds.x0,
        info.bounds.y0,
    );
    // cụm chữ: khung của cụm, không phải của cả object
    let frame = match info.part {
        Some(_) => of_bounds,
        None => ed.object_frame(page, info.index).unwrap_or(of_bounds),
    };
    Selected {
        page,
        index: info.index,
        part: info.part,
        frame,
        bounds: info.bounds,
        preview,
    }
}

pub fn select_index(ctx: &egui::Context, tab: &mut Tab, ed: &Editor, page: usize, index: usize) {
    let info = ed
        .objects(page)
        .ok()
        .and_then(|v| v.into_iter().find(|o| o.index == index));
    let id = tab.id;
    tab.sel = info.map(|i| make_selection(ctx, ed, id, page, &i));
}

/// Phép biến đổi (toạ độ hiển thị) mà thao tác kéo hiện tại sẽ áp cho đối tượng.
fn drag_transform(drag: &Drag, md: &Affine, shift: bool) -> Affine {
    match drag {
        Drag::Move { start, cur } => Affine::translate(cur.x - start.x, cur.y - start.y),
        Drag::Rotate { start, cur } => {
            let c = apply(md, Pos2::new(0.5, 0.5));
            let a0 = (start.y - c.y).atan2(start.x - c.x);
            let a1 = (cur.y - c.y).atan2(cur.x - c.x);
            let mut deg = (a1 - a0).to_degrees();
            if shift {
                // bám theo bội số 15° của góc tuyệt đối
                let base = (md.b).atan2(md.a).to_degrees();
                let target = ((base + deg) / 15.0).round() * 15.0;
                deg = target - base;
            }
            Affine::rotate_about(deg, c.x, c.y)
        }
        Drag::Resize { hu, hv, cur } => {
            let inv = md.invert();
            let l = apply(&inv, *cur);
            let (mut u0, mut v0, mut u1, mut v1) = (0.0f32, 0.0f32, 1.0f32, 1.0f32);
            let min = 0.02;
            if *hu == 0.0 {
                u0 = l.x.min(u1 - min);
            } else if *hu == 1.0 {
                u1 = l.x.max(u0 + min);
            }
            if *hv == 0.0 {
                v0 = l.y.min(v1 - min);
            } else if *hv == 1.0 {
                v1 = l.y.max(v0 + min);
            }
            let corner = (*hu == 0.0 || *hu == 1.0) && (*hv == 0.0 || *hv == 1.0);
            if shift && corner {
                let s = (u1 - u0).max(v1 - v0);
                if *hu == 0.0 {
                    u0 = u1 - s
                } else {
                    u1 = u0 + s
                }
                if *hv == 0.0 { v0 = v1 - s } else { v1 = v0 + s }
            }
            let l = Affine::new(u1 - u0, 0.0, 0.0, v1 - v0, u0, v0);
            inv.then(&l).then(md)
        }
        _ => Affine::IDENTITY,
    }
}

/// Thước kẻ ngang và dọc (mm), gốc ở góc trên-trái của trang `page`.
fn draw_rulers(p: &egui::Painter, view: Rect, page: Rect, mm: f32, hover: Option<Pos2>) {
    const T: f32 = 18.0;
    let bg = Color32::from_gray(235);
    let fg = Color32::from_gray(60);
    let top = Rect::from_min_size(view.min, Vec2::new(view.width(), T));
    let left = Rect::from_min_size(view.min, Vec2::new(T, view.height()));
    p.rect_filled(top, 0.0, bg);
    p.rect_filled(left, 0.0, bg);
    // bước vạch nhỏ và bước ghi số, theo mức zoom
    let minor = [1.0f32, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0]
        .into_iter()
        .find(|s| s * mm >= 6.0)
        .unwrap_or(100.0);
    let label = [10.0f32, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0]
        .into_iter()
        .find(|s| s * mm >= 55.0)
        .unwrap_or(1000.0);
    let font = egui::FontId::proportional(10.0);
    // ngang
    let start = ((view.left() - page.left()) / (minor * mm)).floor() as i64;
    let end = ((view.right() - page.left()) / (minor * mm)).ceil() as i64;
    for k in start..=end {
        let v = k as f32 * minor;
        let x = page.left() + v * mm;
        if x < view.left() + T {
            continue;
        }
        let major = (v / label).fract().abs() < 1e-3;
        let len = if major {
            T * 0.6
        } else if (v / (minor * 5.0)).fract().abs() < 1e-3 {
            T * 0.4
        } else {
            T * 0.25
        };
        p.line_segment(
            [
                egui::pos2(x, top.bottom() - len),
                egui::pos2(x, top.bottom()),
            ],
            Stroke::new(1.0, fg),
        );
        if major {
            p.text(
                egui::pos2(x + 2.0, top.top() + 1.0),
                egui::Align2::LEFT_TOP,
                format!("{v:.0}"),
                font.clone(),
                fg,
            );
        }
    }
    // dọc
    let start = ((view.top() - page.top()) / (minor * mm)).floor() as i64;
    let end = ((view.bottom() - page.top()) / (minor * mm)).ceil() as i64;
    for k in start..=end {
        let v = k as f32 * minor;
        let y = page.top() + v * mm;
        if y < view.top() + T {
            continue;
        }
        let major = (v / label).fract().abs() < 1e-3;
        let len = if major {
            T * 0.6
        } else if (v / (minor * 5.0)).fract().abs() < 1e-3 {
            T * 0.4
        } else {
            T * 0.25
        };
        p.line_segment(
            [
                egui::pos2(left.right() - len, y),
                egui::pos2(left.right(), y),
            ],
            Stroke::new(1.0, fg),
        );
        if major {
            p.text(
                egui::pos2(left.left() + 1.0, y + 2.0),
                egui::Align2::LEFT_TOP,
                format!("{v:.0}"),
                font.clone(),
                fg,
            );
        }
    }
    p.rect_filled(Rect::from_min_size(view.min, Vec2::splat(T)), 0.0, bg);
    p.text(
        view.min + Vec2::new(2.0, 3.0),
        egui::Align2::LEFT_TOP,
        "mm",
        font,
        fg,
    );
    // vị trí con trỏ trên thước
    if let Some(h) = hover {
        let red = Stroke::new(1.5, Color32::from_rgb(220, 40, 40));
        p.line_segment(
            [egui::pos2(h.x, top.top()), egui::pos2(h.x, top.bottom())],
            red,
        );
        p.line_segment(
            [egui::pos2(left.left(), h.y), egui::pos2(left.right(), h.y)],
            red,
        );
    }
}

impl App {
    pub(super) fn page_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pane: usize) {
        let view = ui.max_rect();
        let is_focus = pane == self.focus;
        let cover = self.settings.cover_page;
        let (rulers, grid, crosshair) = (
            self.settings.rulers,
            self.settings.grid,
            self.settings.crosshair,
        );
        let layout = self.settings.layout;
        let night = self.settings.night;
        let sharp = self.settings.sharp_text;
        // đang kéo khung chọn vùng in: dùng thao tác kéo vùng, không phải công cụ hiện tại
        let picking = self.print.picking;
        let tool_now = if picking { Tool::Snapshot } else { self.tool };
        let lasso = self.lasso && !picking;

        let Some((tab, doc)) = pane_cur!(self, pane) else {
            let p = ui.painter_at(view);
            p.text(
                view.center(),
                egui::Align2::CENTER_CENTER,
                tr(
                    "Ctrl+O để mở PDF / ảnh, hoặc kéo thả file vào đây",
                    "Press Ctrl+O to open a PDF / image, or drop files here",
                ),
                egui::FontId::proportional(20.0),
                Color32::WHITE,
            );
            return;
        };
        let rot = tab.view_rot;
        let doc_thumbs = &doc.thumbs;
        let ed = &mut doc.ed;
        if ed.page_count() == 0 {
            return;
        }
        // tài liệu vừa được sửa ở khung khác: bỏ lựa chọn cũ (chỉ số đối tượng có thể đã đổi)
        if ed.version() != tab.seen_doc_version {
            if !is_focus {
                tab.sel = None;
                tab.asel = None;
                tab.drag = Drag::None;
            }
            tab.seen_doc_version = ed.version();
        }
        let sizes = view_sizes(ed, rot);
        let n = sizes.len();
        if tab.page >= n {
            tab.page = n - 1;
        }

        // --- zoom tự động theo chế độ vừa trang / vừa chiều rộng
        if let Some(z) = fit_zoom(&sizes, layout, tab.page, view.size(), tab.fit, cover)
            && (z - tab.zoom).abs() > 1e-3
        {
            tab.zoom = z;
            tab.last_zoom_change = Instant::now();
        }

        // --- Ctrl + lăn chuột: zoom quanh con trỏ
        let hover_screen = ctx
            .input(|i| i.pointer.hover_pos())
            .filter(|p| view.contains(*p));
        let (zd, scroll_delta) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
        let (rects0, size0) = compute_layout(&sizes, tab.zoom, layout, tab.page, cover);
        let center_off = |size: Vec2| {
            Vec2::new(
                ((view.width() - size.x) / 2.0).max(0.0),
                ((view.height() - size.y) / 2.0).max(0.0),
            )
        };
        if let Some(hp) = hover_screen
            && (zd - 1.0).abs() > 1e-4
        {
            let origin = view.min + center_off(size0) - tab.scroll;
            let d = hp - origin;
            let z0 = tab.zoom;
            let z1 = (z0 * zd).clamp(0.05, 16.0);
            tab.zoom = z1;
            tab.fit = Fit::None;
            tab.last_zoom_change = Instant::now();
            let (_, size1) = compute_layout(&sizes, z1, layout, tab.page, cover);
            let d1 = d * (z1 / z0);
            tab.scroll = (tab.scroll + d1 - d) + (center_off(size0) - center_off(size1));
            tab.scroll_set = true;
        }
        let _ = rects0;

        // --- đến trang được yêu cầu
        if let Some(p) = tab.pending_scroll_to.take() {
            if layout.is_continuous() {
                let (r, _) = compute_layout(&sizes, tab.zoom, layout, p, cover);
                if let Some(r) = r.get(p).copied().flatten() {
                    tab.scroll.y = r.top() - MARGIN;
                    tab.scroll_set = true;
                }
            } else {
                tab.scroll = Vec2::ZERO;
                tab.scroll_set = true;
            }
        }

        // --- đến đúng chỗ trong trang (đích của mục lục)
        if let Some((p, x, y)) = tab.pending_top.take()
            && let Ok(g) = view_geom(ed, p, rot)
        {
            let (r, _) = compute_layout(&sizes, tab.zoom, layout, p, cover);
            if let Some(r) = r.get(p).copied().flatten() {
                let y = g.to_disp.apply(x, y).1.clamp(0.0, g.disp_h);
                tab.scroll.y = (r.top() + y * tab.zoom - MARGIN).max(0.0);
                tab.scroll_set = true;
            }
        }

        findbar::apply_jump(tab, ed, &sizes, layout, cover, view);
        let (rects, mut size) = compute_layout(&sizes, tab.zoom, layout, tab.page, cover);
        // cuộn liên tục: chừa chỗ trống dưới trang cuối để trang nào cũng cuộn lên đầu khung được
        if layout.is_continuous()
            && let Some(last) = rects.iter().rev().flatten().next()
        {
            size.y += (view.height() - last.height() - 2.0 * MARGIN).max(0.0);
        }
        let max_scroll = (size - view.size()).max(Vec2::ZERO);

        // --- phím ↑ / ↓: cuộn, hết trang (hoặc trang vừa khung) thì sang trang
        let steps = std::mem::take(&mut tab.pending_step);
        for _ in 0..steps.unsigned_abs().min(8) {
            let down = steps > 0;
            let row_h = rects
                .get(tab.page)
                .copied()
                .flatten()
                .map_or(0.0, |r| r.height());
            match key_step(
                layout.is_continuous(),
                row_h,
                view.height(),
                tab.scroll.y,
                max_scroll.y,
                down,
            ) {
                Step::Scroll(y) => {
                    tab.scroll.y = y;
                    tab.scroll_set = true;
                }
                Step::Turn => {
                    if let Some(p) = next_row(n, layout, cover, tab.page, down) {
                        tab.page = p;
                        tab.thumb_sel = [p].into();
                        tab.thumb_anchor = p;
                        if let (true, Some(r)) =
                            (layout.is_continuous(), rects.get(p).copied().flatten())
                        {
                            tab.scroll.y = r.top() - MARGIN;
                        } else {
                            // lùi trang: tới cuối trang trước để đọc tiếp liền mạch
                            let (_, s) = compute_layout(&sizes, tab.zoom, layout, p, cover);
                            tab.scroll.y = if down {
                                0.0
                            } else {
                                (s.y - view.height()).max(0.0)
                            };
                        }
                        tab.scroll_set = true;
                        ctx.request_repaint();
                    }
                    break;
                }
            }
        }

        // --- lật trang bằng lăn chuột ở chế độ không cuộn liên tục
        if !layout.is_continuous() && hover_screen.is_some() && (zd - 1.0).abs() < 1e-4 {
            let at_bottom = tab.scroll.y >= max_scroll.y - 1.0;
            let at_top = tab.scroll.y <= 1.0;
            let step = if layout.is_facing() { 2 } else { 1 };
            if scroll_delta.y < 0.0 && at_bottom {
                tab.wheel_acc += -scroll_delta.y;
                if tab.wheel_acc > 120.0 && tab.page + step < n {
                    tab.wheel_acc = 0.0;
                    tab.page = (tab.page / step * step + step).min(n - 1);
                    tab.scroll = Vec2::ZERO;
                    tab.scroll_set = true;
                    tab.thumb_sel = [tab.page].into();
                }
            } else if scroll_delta.y > 0.0 && at_top {
                tab.wheel_acc += scroll_delta.y;
                if tab.wheel_acc > 120.0 && tab.page > 0 {
                    tab.wheel_acc = 0.0;
                    tab.page = (tab.page / step * step).saturating_sub(step);
                    let (_, s2) = compute_layout(&sizes, tab.zoom, layout, tab.page, cover);
                    tab.scroll = Vec2::new(tab.scroll.x, (s2.y - view.height()).max(0.0));
                    tab.scroll_set = true;
                    tab.thumb_sel = [tab.page].into();
                }
            } else if scroll_delta.y != 0.0 {
                tab.wheel_acc = 0.0;
            }
        }

        // --- vùng cuộn
        let mut area = egui::ScrollArea::both()
            .id_salt(("view", tab.id))
            .auto_shrink([false, false])
            .scroll_source(
                egui::scroll_area::ScrollSource::SCROLL_BAR
                    | egui::scroll_area::ScrollSource::MOUSE_WHEEL,
            );
        if tab.scroll_set {
            tab.scroll = tab.scroll.clamp(Vec2::ZERO, max_scroll);
            area = area.scroll_offset(tab.scroll);
            tab.scroll_set = false;
        }
        let shift = ctx.input(|i| i.modifiers.shift);
        let alt = ctx.input(|i| i.modifiers.alt);
        let ppp = ctx.pixels_per_point();

        let out = area.show_viewport(ui, |ui, viewport| {
            let inner = viewport.size();
            let alloc = size.max(inner);
            let (content, resp) = ui.allocate_exact_size(alloc, Sense::click_and_drag());
            let origin = content.min
                + Vec2::new(
                    ((inner.x - size.x) / 2.0).max(0.0),
                    ((inner.y - size.y) / 2.0).max(0.0),
                );
            let screen_rects: Vec<Option<Rect>> = rects
                .iter()
                .map(|r| r.map(|r| r.translate(origin.to_vec2())))
                .collect();
            let painter = ui.painter_at(view);

            // trang hiện tại (cuộn liên tục): trang chứa đường giữa màn hình
            if layout.is_continuous()
                && !tab.drag.is_object()
                && !matches!(tab.drag, Drag::Rect { .. } | Drag::Lasso { .. })
            {
                let cy = view.top() + view.height() * 0.4;
                let mut best = tab.page;
                let mut best_d = f32::MAX;
                for (i, r) in screen_rects.iter().enumerate() {
                    if let Some(r) = r {
                        let d = if r.top() <= cy && r.bottom() >= cy {
                            0.0
                        } else {
                            (r.center().y - cy).abs()
                        };
                        if d < best_d {
                            best_d = d;
                            best = i;
                        }
                    }
                }
                if best != tab.page {
                    tab.page = best;
                    if tab.thumb_drag.is_none() {
                        tab.thumb_sel = [best].into();
                    }
                }
            }

            // --- render các trang đang thấy, đúng kích thước pixel màn hình
            // Khung trang được làm tròn theo lưới pixel vật lý, ảnh render có đúng số pixel đó
            // -> mỗi pixel ảnh trùng một pixel màn hình, không bị nội suy làm mờ.
            let snap = |r: Rect| -> Rect {
                let x0 = (r.min.x * ppp).round();
                let y0 = (r.min.y * ppp).round();
                let w = (r.width() * ppp).round().max(1.0);
                let h = (r.height() * ppp).round().max(1.0);
                Rect::from_min_size(Pos2::new(x0 / ppp, y0 / ppp), Vec2::new(w / ppp, h / ppp))
            };
            let screen_rects: Vec<Option<Rect>> =
                screen_rects.into_iter().map(|r| r.map(snap)).collect();
            let visible: Vec<usize> = (0..n)
                .filter(|&i| screen_rects[i].map(|r| r.intersects(view)).unwrap_or(false))
                .collect();
            let mut budget = 2;
            let mut order = visible.clone();
            order.sort_by_key(|&i| if i == tab.page { 0 } else { 1 });
            let settled = tab.last_zoom_change.elapsed().as_millis() > 150;
            for &i in &order {
                let Some(r) = screen_rects[i] else { continue };
                let (want_w, want_h) = (
                    (r.width() * ppp).round() as u32,
                    (r.height() * ppp).round() as u32,
                );
                // giới hạn bộ nhớ: tối đa 8000 px mỗi cạnh (zoom rất lớn sẽ phóng ảnh lên)
                let k = (8000.0 / want_w.max(want_h) as f32).min(1.0);
                let (want_w, want_h) = (
                    ((want_w as f32 * k) as u32).max(16),
                    ((want_h as f32 * k) as u32).max(16),
                );
                let ver = ed.page_versions.get(i).copied().unwrap_or(0);
                let need = match tab.tex.get(&i) {
                    Some(t) if t.version == ver && t.lcd == sharp => {
                        // đang zoom thì tạm dùng ảnh cũ co giãn; dừng zoom là render lại đúng kích thước
                        (t.width_px != want_w || t.height_px != want_h) && settled
                    }
                    _ => true,
                };
                if need && budget > 0 {
                    budget -= 1;
                    if let Ok(img) = render_view(ed, i, want_w, want_h, sharp, rot) {
                        let tex = ctx.load_texture(
                            format!("p{}_{}", tab.id, i),
                            to_color_image_night(&img, night),
                            egui::TextureOptions::LINEAR,
                        );
                        tab.tex.insert(
                            i,
                            PageTex {
                                version: ver,
                                width_px: want_w,
                                height_px: want_h,
                                lcd: sharp,
                                tex,
                                img,
                                night,
                            },
                        );
                    }
                } else if need {
                    ctx.request_repaint();
                }
                if let Some(t) = tab.tex.get_mut(&i)
                    && t.night != night
                {
                    t.tex = ctx.load_texture(
                        format!("p{}_{}", tab.id, i),
                        to_color_image_night(&t.img, night),
                        egui::TextureOptions::LINEAR,
                    );
                    t.night = night;
                }
            }
            if !settled {
                ctx.request_repaint_after(std::time::Duration::from_millis(160));
            }
            // bỏ texture các trang ở xa
            if let (Some(&lo), Some(&hi)) = (visible.first(), visible.last()) {
                tab.tex.retain(|&k, _| k + 3 >= lo && k <= hi + 3);
            }

            let paper = if night {
                Color32::from_gray(30)
            } else {
                Color32::WHITE
            };
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            for &i in &visible {
                let Some(r) = screen_rects[i] else { continue };
                painter.rect_filled(
                    r.translate(Vec2::new(3.0, 3.0)),
                    0.0,
                    Color32::from_black_alpha(80),
                );
                painter.rect_filled(r, 0.0, paper);
                if let Some(t) = tab.tex.get(&i) {
                    painter.image(t.tex.id(), r, uv, Color32::WHITE);
                } else if let Some((_, _, t)) = doc_thumbs.get(&i).filter(|_| rot == 0) {
                    painter.image(t.id(), r, uv, Color32::WHITE);
                }
                findbar::paint_hits(&painter, &tab.find, ed, i, r, tab.zoom, rot);
                if let Some(s) = tab.tsel.filter(|s| s.valid(ed)) {
                    s.paint(&painter, ed, i, r, tab.zoom, rot);
                }
                super::redactui::paint_marks(&painter, ed, i, r, tab.zoom, rot);
                if i == tab.page && layout.is_continuous() && visible.len() > 1 {
                    painter.rect_stroke(
                        r,
                        0.0,
                        Stroke::new(1.0, Color32::from_rgb(90, 140, 220)),
                        StrokeKind::Outside,
                    );
                }
            }

            let page_at = |p: Pos2| -> Option<usize> {
                (0..n).find(|&i| screen_rects[i].map(|r| r.contains(p)).unwrap_or(false))
            };
            tab.hover = hover_screen.and_then(|h| {
                page_at(h).and_then(|i| screen_rects[i].map(|r| (i, s2d(r, tab.zoom, h))))
            });

            (resp, screen_rects)
        });
        let (resp, screen_rects) = out.inner;
        // đọc lại vị trí cuộn do người dùng kéo thanh cuộn / lăn chuột
        if !tab.scroll_set {
            tab.scroll = out.state.clamped_offset();
        }
        tab.page_screen = screen_rects.clone();
        tab.view_screen = view;
        let zoom = tab.zoom;
        let painter = ui.painter_at(view);

        // ====================================================== đặt ảnh / chữ ký
        if self.placing.is_some() {
            ctx.set_cursor_icon(CursorIcon::Crosshair);
            let mut placing = self.placing.take();
            let hover = tab.hover;
            if let (Some((pg, d)), Some((img, tex))) = (hover, placing.as_mut()) {
                let t = tex.get_or_insert_with(|| {
                    ctx.load_texture(
                        "placing",
                        to_color_image(&downscale(img, 1200)),
                        egui::TextureOptions::LINEAR,
                    )
                });
                if let (Ok(g), Some(pr)) = (
                    view_geom(ed, pg, rot),
                    screen_rects.get(pg).copied().flatten(),
                ) {
                    let (w, h) = super::placing_size(img, &g);
                    let c = d2s(pr, zoom, d);
                    let r = Rect::from_center_size(c, Vec2::new(w, h) * zoom);
                    painter.image(
                        t.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::from_white_alpha(200),
                    );
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), StrokeKind::Outside);
                }
            }
            if resp.secondary_clicked() {
                placing = None;
            }
            if resp.clicked()
                && let (Some((pg, d)), Some((img, _))) = (hover, placing.take())
            {
                self.place_image_at(ctx, img, pg, d);
            }
            if placing.is_some() {
                self.placing = placing;
            }
            return;
        }

        // ====================================================== sửa chữ: đổi công cụ / trang bị xoá -> ghi ô đang mở
        if self
            .text_edit
            .as_ref()
            .map(|st| st.tab_id == tab.id && (tool_now != Tool::EditText || st.page >= n))
            .unwrap_or(false)
        {
            let Some(st) = self.text_edit.take() else {
                return;
            };
            if st.page < n
                && let Some(m) = st.commit(ed, tab)
            {
                self.status = m;
            }
        }

        // ====================================================== chuột
        let press_origin = ctx.input(|i| i.pointer.press_origin());
        let middle = ctx.input(|i| i.pointer.middle_down());
        let space = ctx.input(|i| i.key_down(Key::Space));
        let effective_tool = if middle || space { Tool::Pan } else { tool_now };
        let annot_kind = if let Tool::Annot(k) = effective_tool {
            Some(k)
        } else {
            None
        };
        let mut annot_clicked = false;

        // khung đang chọn (toạ độ hiển thị của trang chứa nó)
        let sel_info = tab.sel.as_ref().and_then(|s| {
            let r = screen_rects.get(s.page).copied().flatten()?;
            let g = view_geom(ed, s.page, rot).ok()?;
            Some((s.page, r, g, s.frame.then(&g.to_disp)))
        });
        let handle_hit = |p: Pos2| -> Option<(f32, f32)> {
            let (_, r, _, md) = sel_info.as_ref()?;
            HANDLES
                .iter()
                .copied()
                .find(|&(u, v)| d2s(*r, zoom, apply(md, Pos2::new(u, v))).distance(p) < 7.0)
        };
        let rot_handle_pos = |r: Rect, md: &Affine| -> Pos2 {
            let m = d2s(r, zoom, apply(md, Pos2::new(0.5, 1.0)));
            let c = d2s(r, zoom, apply(md, Pos2::new(0.5, 0.5)));
            let dir = (m - c).normalized();
            let dir = if dir.is_finite() && dir.length() > 0.5 {
                dir
            } else {
                Vec2::new(0.0, -1.0)
            };
            m + dir * 24.0
        };
        let rot_hit = |p: Pos2| -> bool {
            sel_info
                .as_ref()
                .map(|(_, r, _, md)| rot_handle_pos(*r, md).distance(p) < 8.0)
                .unwrap_or(false)
        };
        let inside_sel = |p: Pos2| -> bool {
            sel_info
                .as_ref()
                .map(|(_, r, _, md)| {
                    let d = s2d(*r, zoom, p);
                    let l = apply(&md.invert(), d);
                    (0.0..=1.0).contains(&l.x) && (0.0..=1.0).contains(&l.y)
                })
                .unwrap_or(false)
        };

        if let Some(hp) = hover_screen {
            let cur = match effective_tool {
                Tool::Pan => CursorIcon::Grab,
                Tool::Select => {
                    if rot_hit(hp) {
                        CursorIcon::Alias
                    } else if let (Some((u, v)), Some((_, r, _, md))) =
                        (handle_hit(hp), sel_info.as_ref())
                    {
                        let c = d2s(*r, zoom, apply(md, Pos2::new(0.5, 0.5)));
                        cursor_for_dir(d2s(*r, zoom, apply(md, Pos2::new(u, v))) - c)
                    } else if let Some(c) =
                        annotui::hover_cursor(tab, ed, &screen_rects, zoom, rot, hp)
                    {
                        c
                    } else if inside_sel(hp) {
                        CursorIcon::Move
                    } else {
                        CursorIcon::Default
                    }
                }
                Tool::EditText | Tool::SelectText => CursorIcon::Text,
                _ => CursorIcon::Crosshair,
            };
            ctx.set_cursor_icon(cur);
        }

        let page_at = |p: Pos2| -> Option<usize> {
            (0..n).find(|&i| screen_rects[i].map(|r| r.contains(p)).unwrap_or(false))
        };

        if resp.drag_started() {
            let s = press_origin.unwrap_or(hover_screen.unwrap_or(view.center()));
            tab.drag = match effective_tool {
                Tool::Pan => Drag::Pan,
                Tool::EditText => Drag::None,
                Tool::SelectText => {
                    let from = page_at(s).and_then(|pg| {
                        let d = s2d(screen_rects[pg]?, zoom, s);
                        let (x, y) = view_geom(ed, pg, rot).ok()?.to_page.apply(d.x, d.y);
                        TextSel::start(ed, pg, x, y)
                    });
                    tab.tsel = from;
                    if from.is_some() {
                        Drag::Text
                    } else {
                        Drag::None
                    }
                }
                Tool::Annot(k) => annotui::draw_drag_start(k, &screen_rects, zoom, s),
                Tool::Select => {
                    if let Some(d) =
                        annotui::select_drag_start(tab, ed, &screen_rects, zoom, rot, s)
                    {
                        d
                    } else if let (true, Some((_, r, _, _))) = (rot_hit(s), sel_info.as_ref()) {
                        let d = s2d(*r, zoom, s);
                        Drag::Rotate { start: d, cur: d }
                    } else if let (Some((hu, hv)), Some((_, r, _, _))) =
                        (handle_hit(s), sel_info.as_ref())
                    {
                        Drag::Resize {
                            hu,
                            hv,
                            cur: s2d(*r, zoom, s),
                        }
                    } else if let (true, Some((_, r, _, _))) = (inside_sel(s), sel_info.as_ref()) {
                        let d = s2d(*r, zoom, s);
                        Drag::Move { start: d, cur: d }
                    } else if let Some((pg, r)) =
                        page_at(s).and_then(|pg| screen_rects[pg].map(|r| (pg, r)))
                    {
                        let d = s2d(r, zoom, s);
                        let g = view_geom(ed, pg, rot).ok();
                        let hit = g.and_then(|g| {
                            let (px, py) = g.to_page.apply(d.x, d.y);
                            ed.hit_test(pg, px, py, alt)
                        });
                        match hit {
                            Some(info) => {
                                tab.sel = Some(make_selection(ctx, ed, tab.id, pg, &info));
                                Drag::Move { start: d, cur: d }
                            }
                            None => {
                                tab.sel = None;
                                Drag::None
                            }
                        }
                    } else {
                        tab.sel = None;
                        Drag::None
                    }
                }
                _ => match page_at(s).and_then(|pg| screen_rects[pg].map(|r| (pg, r))) {
                    Some((pg, pr)) => {
                        let d = s2d(pr, zoom, s);
                        tab.sel = None;
                        if lasso {
                            Drag::Lasso {
                                page: pg,
                                pts: vec![d],
                            }
                        } else {
                            Drag::Rect {
                                page: pg,
                                start: d,
                                cur: d,
                            }
                        }
                    }
                    None => Drag::None,
                },
            };
        }

        if resp.dragged() {
            let cur_s = hover_screen.or(ctx.input(|i| i.pointer.interact_pos()));
            let sel_r = sel_info.as_ref().map(|x| x.1);
            match &mut tab.drag {
                Drag::Pan => {
                    tab.scroll -= resp.drag_delta();
                    tab.scroll_set = true;
                }
                Drag::Text => {
                    // con trỏ ở khe giữa hai trang: giữ nguyên vùng chọn
                    if let (Some(p), Some(sel)) = (cur_s, tab.tsel.as_mut())
                        && let Some(pg) = page_at(p)
                        && let Some(r) = screen_rects[pg]
                        && let Ok(g) = view_geom(ed, pg, rot)
                    {
                        let d = s2d(r, zoom, p);
                        let (x, y) = g.to_page.apply(d.x, d.y);
                        sel.extend(ed, pg, x, y);
                    }
                }
                Drag::Rect { page, cur, .. } => {
                    if let (Some(p), Some(r)) = (cur_s, screen_rects[*page]) {
                        let d = s2d(r, zoom, p);
                        *cur = Pos2::new(
                            d.x.clamp(0.0, r.width() / zoom),
                            d.y.clamp(0.0, r.height() / zoom),
                        );
                    }
                }
                Drag::Lasso { page, pts } => {
                    if let (Some(p), Some(r)) = (cur_s, screen_rects[*page]) {
                        let d = s2d(r, zoom, p);
                        if pts
                            .last()
                            .map(|l| l.distance(d) * zoom > 3.0)
                            .unwrap_or(true)
                        {
                            pts.push(d);
                        }
                    }
                }
                Drag::Move { cur, .. } | Drag::Resize { cur, .. } | Drag::Rotate { cur, .. } => {
                    if let (Some(p), Some(r)) = (cur_s, sel_r) {
                        *cur = s2d(r, zoom, p);
                    }
                }
                Drag::None | Drag::Draw { .. } | Drag::AMove { .. } | Drag::AResize { .. } => {}
            }
            annotui::dragged(tab, &screen_rects, zoom, cur_s, annot_kind, shift);
            // tự cuộn khi kéo sát mép
            if let Some(p) = cur_s
                && !matches!(tab.drag, Drag::Pan | Drag::None)
            {
                let mut d = Vec2::ZERO;
                if p.y > view.bottom() - 20.0 {
                    d.y = 12.0
                } else if p.y < view.top() + 20.0 {
                    d.y = -12.0
                }
                if p.x > view.right() - 20.0 {
                    d.x = 12.0
                } else if p.x < view.left() + 20.0 {
                    d.x = -12.0
                }
                if d != Vec2::ZERO {
                    tab.scroll += d;
                    tab.scroll_set = true;
                    ctx.request_repaint();
                }
            }
        }

        let mut region_op: Option<(usize, Region)> = None;
        let mut annot_done: Option<Drag> = None;
        if resp.drag_stopped() {
            let drag = std::mem::replace(&mut tab.drag, Drag::None);
            match drag {
                Drag::Rect { page, start, cur } => {
                    if let Ok(g) = view_geom(ed, page, rot) {
                        region_op = Some((page, Region::Rect(disp_rect_to_page(&g, start, cur))));
                    }
                }
                Drag::Lasso { page, pts } => {
                    if let (Ok(g), true) = (view_geom(ed, page, rot), pts.len() >= 3) {
                        region_op = Some((
                            page,
                            Region::Poly(pts.iter().map(|p| g.to_page.apply(p.x, p.y)).collect()),
                        ));
                    }
                }
                d @ (Drag::Move { .. } | Drag::Resize { .. } | Drag::Rotate { .. }) => {
                    if let Some((page, _, g, md)) = sel_info.as_ref() {
                        let td = drag_transform(&d, md, shift);
                        let changed = (td.a - 1.0).abs()
                            + td.b.abs()
                            + td.c.abs()
                            + (td.d - 1.0).abs()
                            + td.e.abs()
                            + td.f.abs()
                            > 1e-3;
                        if changed {
                            let tp = g.to_disp.then(&td).then(&g.to_page);
                            let Some((index, part)) = tab.sel.as_ref().map(|s| (s.index, s.part))
                            else {
                                return;
                            };
                            let is_move = matches!(d, Drag::Move { .. });
                            let r = ed.edit_cluster(*page, index, part, |ed, i| {
                                ed.transform_object(*page, i, tp)?;
                                if is_move {
                                    // giữ ảnh dán khớp lưới điểm ảnh của bản scan -> không mờ
                                    let _ = ed.align_to_background(*page, i);
                                }
                                Ok(())
                            });
                            match r {
                                Ok((index, ())) => select_index(ctx, tab, ed, *page, index),
                                Err(e) => self.status = format!("{}: {e}", tr("Lỗi", "Error")),
                            }
                        }
                    }
                }
                d @ (Drag::Draw { .. } | Drag::AMove { .. } | Drag::AResize { .. }) => {
                    annot_done = Some(d)
                }
                _ => {}
            }
        }
        // ====================================================== bấm: ghi ô đang gõ, bỏ chọn cũ (trước hit-test / tạo hộp mới)
        let click_plan = {
            let editing_here = self.annot_edit.as_ref().is_some_and(|e| e.tab_id == tab.id);
            let plan = annotui::plan_click(
                effective_tool,
                resp.clicked() || resp.double_clicked(),
                editing_here,
            );
            if plan.commit_edit
                && let Some(e) = self.annot_edit.take()
            {
                annotui::commit_edit(e, tab, ed, &mut self.status);
            }
            if plan.clear_selection {
                tab.sel = None;
                tab.asel = None;
            }
            plan
        };
        let consume_click = click_plan.consume_click;
        // ====================================================== chú thích: kết thúc kéo, bấm
        {
            let mut a = ACtx {
                edit: &mut self.annot_edit,
                poly: &mut self.poly,
                styles: &self.settings.annot_styles,
                author: &self.settings.author,
                status: &mut self.status,
            };
            if let Some(d) = annot_done {
                annotui::finish_drag(d, tab, ed, &mut a, zoom, rot, annot_kind, shift);
            }
            let dbl = resp.double_clicked();
            // cú bấm đã dùng để đóng ô gõ (công cụ chú thích) thì không tạo hộp / ghi chú mới
            if let (true, Some(hs)) = ((resp.clicked() || dbl) && !consume_click, hover_screen) {
                match effective_tool {
                    Tool::Select => {
                        annot_clicked = annotui::select_click(
                            tab,
                            ed,
                            &mut a,
                            &screen_rects,
                            zoom,
                            rot,
                            hs,
                            dbl,
                        )
                    }
                    Tool::Annot(k) => annotui::draw_click(
                        k,
                        tab,
                        ed,
                        &mut a,
                        &screen_rects,
                        zoom,
                        rot,
                        hs,
                        dbl,
                        shift,
                    ),
                    _ => {}
                }
            }
            if a.poly.is_some()
                && !ctx.egui_wants_keyboard_input()
                && ctx.input(|i| i.key_pressed(Key::Enter))
            {
                annotui::finish_poly(tab, ed, &mut a, rot);
            }
        }
        if resp.clicked() && effective_tool == Tool::Select && !annot_clicked {
            if let Some((pg, d)) = tab.hover {
                if rot_hit(hover_screen.unwrap_or_default())
                    || handle_hit(hover_screen.unwrap_or_default()).is_some()
                {
                    // bấm vào điểm kéo: giữ nguyên lựa chọn
                } else if let Ok(g) = view_geom(ed, pg, rot) {
                    let (px, py) = g.to_page.apply(d.x, d.y);
                    match ed.hit_test(pg, px, py, alt) {
                        Some(info) => tab.sel = Some(make_selection(ctx, ed, tab.id, pg, &info)),
                        None => tab.sel = None,
                    }
                }
            } else {
                tab.sel = None;
            }
        }

        // công cụ Chọn: viền đối tượng / cụm chữ dưới con trỏ để thấy sẽ chọn gì
        if effective_tool == Tool::Select
            && !tab.drag.is_object()
            && let Some((pg, d)) = tab.hover
            && let Some(r) = screen_rects.get(pg).copied().flatten()
            && let Ok(g) = view_geom(ed, pg, rot)
        {
            let (px, py) = g.to_page.apply(d.x, d.y);
            if let Some(info) = ed.hit_test(pg, px, py, alt) {
                let b = info.bounds.transform(&g.to_disp);
                let o = Rect::from_two_pos(
                    d2s(r, zoom, Pos2::new(b.x0, b.y0)),
                    d2s(r, zoom, Pos2::new(b.x1, b.y1)),
                )
                .expand(2.0);
                painter.rect_stroke(
                    o,
                    1.0,
                    Stroke::new(1.0, BLUE.gamma_multiply(0.6)),
                    StrokeKind::Outside,
                );
            }
        }

        // ====================================================== công cụ Pan: bấm vào liên kết thì đi theo
        if effective_tool == Tool::Pan
            && resp.clicked()
            && let Some((pg, d)) = tab.hover
            && let Ok(g) = view_geom(ed, pg, rot)
        {
            let (x, y) = g.to_page.apply(d.x, d.y);
            match ed.link_at(pg, x, y) {
                Some(LinkTarget::Page(p)) => tab.goto(p, ed.page_count()),
                Some(LinkTarget::Uri(u)) => super::textsel::open_link(ctx, &u),
                None => {}
            }
        }

        // ====================================================== công cụ chọn chữ: bấm bỏ chọn, bấm đúp chọn từ, bấm ba chọn dòng
        if effective_tool == Tool::SelectText && resp.clicked() {
            let at = tab.hover.and_then(|(pg, d)| {
                let (x, y) = view_geom(ed, pg, rot).ok()?.to_page.apply(d.x, d.y);
                Some((pg, x, y))
            });
            let old = tab.tsel.take().filter(|s| s.valid(ed));
            if let Some((pg, x, y)) = at {
                tab.tsel = if resp.triple_clicked() {
                    TextSel::unit(ed, pg, x, y, Unit::Line)
                } else if resp.double_clicked() {
                    TextSel::unit(ed, pg, x, y, Unit::Word)
                } else if let (true, Some(mut s)) = (shift, old) {
                    s.extend(ed, pg, x, y);
                    Some(s)
                } else {
                    None
                };
            }
        }

        // ====================================================== công cụ sửa chữ
        if effective_tool == Tool::EditText {
            let mine = self
                .text_edit
                .as_ref()
                .map(|st| st.tab_id == tab.id)
                .unwrap_or(false);
            if resp.clicked() {
                // bấm ra ngoài ô đang sửa: ghi lại rồi mở ô mới tại chỗ bấm
                if mine {
                    let Some(st) = self.text_edit.take() else {
                        return;
                    };
                    if let Some(m) = st.commit(ed, tab) {
                        self.status = m;
                    }
                }
                if let Some((pg, d)) = tab.hover
                    && let Ok(g) = view_geom(ed, pg, rot)
                {
                    let (px, py) = g.to_page.apply(d.x, d.y);
                    let st = super::textool::TextEditState::start(
                        ed,
                        tab.id,
                        pg,
                        px,
                        py,
                        self.text_fit,
                        !alt,
                    );
                    self.status = match &st.group {
                            Some(_) => tr("Sửa chữ: Enter để áp dụng, Esc để huỷ. Xoá hết chữ = xoá dòng.", "Edit text: Enter to apply, Esc to cancel. Clear all text to delete the line."),
                            None => tr("Thêm chữ mới cùng kiểu chữ xung quanh: gõ chữ rồi Enter.", "New text in the surrounding style: type, then press Enter."),
                        }
                        .into();
                    self.text_edit = Some(st);
                }
            } else if !mine {
                super::textool::set_alt(alt);
                if let (Some((pg, d)), false) = (tab.hover, tab.drag.is_object())
                    && let Some(r) = screen_rects.get(pg).copied().flatten()
                {
                    super::textool::hover_highlight(&painter, ed, rot, pg, d, r, zoom);
                }
            }
        }
        let mut open_ocr = false;
        let mut ai_task = None;
        if let Some(st) = self.text_edit.as_mut().filter(|s| s.tab_id == tab.id)
            && let Some(r) = screen_rects
                .get(st.page)
                .copied()
                .flatten()
                .filter(|r| r.intersects(view))
        {
            st.ai_on = self.settings.ai.provider != pdfedit::ai::Provider::Off;
            let outcome = st.ui(ctx, ed, rot, r, zoom);
            match outcome {
                super::textool::Outcome::Commit => {
                    self.text_fit = st.fit;
                    let Some(st) = self.text_edit.take() else {
                        return;
                    };
                    if let Some(m) = st.commit(ed, tab) {
                        self.status = m;
                    }
                }
                super::textool::Outcome::Cancel => {
                    self.text_edit = None;
                    self.status = tr("Đã huỷ sửa chữ.", "Text edit cancelled.").into();
                }
                super::textool::Outcome::Ocr => {
                    self.text_edit = None;
                    open_ocr = true;
                }
                super::textool::Outcome::Ai(t) => ai_task = Some(t),
                super::textool::Outcome::None => {}
            }
        }

        if let Some(t) = ai_task {
            self.ai.pending_text = Some(t);
        }
        if open_ocr {
            self.ocr.open = true;
            self.ocr.scope_current();
        }
        // ====================================================== chú thích: lớp phủ, ô nhập nội dung
        {
            let a = ACtx {
                edit: &mut self.annot_edit,
                poly: &mut self.poly,
                styles: &self.settings.annot_styles,
                author: &self.settings.author,
                status: &mut self.status,
            };
            annotui::paint(
                ctx,
                &painter,
                tab,
                ed,
                &a,
                &screen_rects,
                zoom,
                rot,
                annot_kind,
                hover_screen,
                shift,
            );
        }
        if let Some(e) = self.annot_edit.as_mut().filter(|e| e.tab_id == tab.id)
            && let Some(pr) = screen_rects
                .get(e.page)
                .copied()
                .flatten()
                .filter(|r| r.intersects(view))
        {
            match annotui::edit_ui(ctx, ed, e, pr, zoom, rot) {
                annotui::Outcome::Commit => {
                    let Some(e) = self.annot_edit.take() else {
                        return;
                    };
                    annotui::commit_edit(e, tab, ed, &mut self.status);
                }
                annotui::Outcome::Cancel => self.annot_edit = None,
                annotui::Outcome::None => {}
            }
        }

        // ====================================================== vẽ lớp phủ
        match &tab.drag {
            Drag::Rect { page, start, cur } => {
                if let Some(r) = screen_rects[*page] {
                    let rr = Rect::from_two_pos(d2s(r, zoom, *start), d2s(r, zoom, *cur));
                    painter.rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(40, 120, 230, 40));
                    painter.rect_stroke(rr, 0.0, Stroke::new(1.5, BLUE), StrokeKind::Middle);
                }
            }
            Drag::Lasso { page, pts } => {
                if let Some(r) = screen_rects[*page] {
                    let sp: Vec<Pos2> = pts.iter().map(|p| d2s(r, zoom, *p)).collect();
                    painter.add(Shape::closed_line(sp, Stroke::new(1.5, BLUE)));
                }
            }
            _ => {}
        }
        if let (Some(s), Some((_, r, g, md))) = (&tab.sel, sel_info.as_ref()) {
            let td = drag_transform(&tab.drag, md, shift);
            let md2 = md.then(&td);
            if tab.drag.is_object() {
                // xem trước bằng GPU: làm mờ chỗ cũ, vẽ ảnh ở vị trí / góc mới
                // ảnh xem trước được render theo hướng trang (chưa xoay khi xem): lấy 4 góc theo
                // hướng trang rồi đổi sang khung xem, để ảnh nằm đúng chiều
                let (b, ra) = match ed.geom(s.page) {
                    Ok(gp) => (
                        s.bounds.transform(&gp.to_disp),
                        rot_affine(rot, gp.disp_w, gp.disp_h),
                    ),
                    Err(_) => (s.bounds.transform(&g.to_disp), Affine::IDENTITY),
                };
                let corners = [
                    Pos2::new(b.x0, b.y0),
                    Pos2::new(b.x1, b.y0),
                    Pos2::new(b.x1, b.y1),
                    Pos2::new(b.x0, b.y1),
                ]
                .map(|c| apply(&ra, c));
                let old: Vec<Pos2> = corners.iter().map(|c| d2s(*r, zoom, *c)).collect();
                painter.add(Shape::convex_polygon(
                    old,
                    Color32::from_white_alpha(110),
                    Stroke::NONE,
                ));
                if let Some(t) = &s.preview {
                    let uvs = [
                        Pos2::new(0.0, 0.0),
                        Pos2::new(1.0, 0.0),
                        Pos2::new(1.0, 1.0),
                        Pos2::new(0.0, 1.0),
                    ];
                    let mut mesh = egui::Mesh::with_texture(t.id());
                    for (c, uv) in corners.iter().zip(uvs) {
                        mesh.vertices.push(egui::epaint::Vertex {
                            pos: d2s(*r, zoom, apply(&td, *c)),
                            uv,
                            color: Color32::WHITE,
                        });
                    }
                    mesh.add_triangle(0, 1, 2);
                    mesh.add_triangle(0, 2, 3);
                    painter.add(Shape::mesh(mesh));
                }
            }
            let q: Vec<Pos2> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]
                .iter()
                .map(|&(u, v)| d2s(*r, zoom, apply(&md2, Pos2::new(u, v))))
                .collect();
            painter.extend(Shape::dashed_line(&q, Stroke::new(1.2, BLUE), 5.0, 3.0));
            let top = d2s(*r, zoom, apply(&md2, Pos2::new(0.5, 1.0)));
            let rh = rot_handle_pos(*r, &md2);
            painter.line_segment([top, rh], Stroke::new(1.0, BLUE));
            painter.circle(
                rh,
                5.5,
                Color32::from_rgb(120, 200, 120),
                Stroke::new(1.0, Color32::BLACK),
            );
            for (u, v) in HANDLES {
                let p = d2s(*r, zoom, apply(&md2, Pos2::new(u, v)));
                let hr = Rect::from_center_size(p, Vec2::splat(8.0));
                painter.rect_filled(hr, 0.0, Color32::from_rgb(230, 190, 40));
                painter.rect_stroke(
                    hr,
                    0.0,
                    Stroke::new(1.0, Color32::BLACK),
                    StrokeKind::Inside,
                );
            }
            if let Drag::Rotate { .. } = tab.drag {
                let deg = (md2.b.atan2(md2.a).to_degrees() + 360.0) % 360.0;
                painter.text(
                    rh + Vec2::new(12.0, -12.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{:.0}°", deg),
                    egui::FontId::proportional(13.0),
                    BLUE,
                );
            }
        }

        // ====================================================== lưới, thước kẻ, chữ thập
        let mm = 72.0 / 25.4 * zoom; // pixel màn hình trên mỗi mm
        if grid {
            let step = if mm * 10.0 >= 10.0 { 10.0 } else { 50.0 };
            let st = Stroke::new(1.0, Color32::from_rgba_unmultiplied(40, 120, 230, 45));
            for r in screen_rects.iter().flatten().filter(|r| r.intersects(view)) {
                let mut x = 0.0;
                while x <= r.width() + 0.5 {
                    painter.line_segment(
                        [
                            egui::pos2(r.left() + x, r.top()),
                            egui::pos2(r.left() + x, r.bottom()),
                        ],
                        st,
                    );
                    x += step * mm;
                }
                let mut y = 0.0;
                while y <= r.height() + 0.5 {
                    painter.line_segment(
                        [
                            egui::pos2(r.left(), r.top() + y),
                            egui::pos2(r.right(), r.top() + y),
                        ],
                        st,
                    );
                    y += step * mm;
                }
            }
        }
        if rulers && let Some(pr) = screen_rects.get(tab.page).copied().flatten() {
            draw_rulers(&painter, view, pr, mm, hover_screen);
        }
        if crosshair && let Some(h) = hover_screen {
            let st = Stroke::new(1.0, Color32::from_rgb(230, 60, 60));
            painter.line_segment(
                [egui::pos2(view.left(), h.y), egui::pos2(view.right(), h.y)],
                st,
            );
            painter.line_segment(
                [egui::pos2(h.x, view.top()), egui::pos2(h.x, view.bottom())],
                st,
            );
            ctx.set_cursor_icon(CursorIcon::None);
        }

        // công cụ Bôi đen: bấm (không kéo) vào vùng đã đánh dấu thì bỏ vùng đó
        if tool_now == Tool::Redact
            && resp.clicked()
            && let Some((pg, d)) = tab.hover
            && let Ok(g) = view_geom(ed, pg, rot)
        {
            let (x, y) = g.to_page.apply(d.x, d.y);
            if ed.remove_redact_mark_at(pg, x, y) {
                self.status = tr("Đã bỏ vùng đánh dấu.", "Mark removed.").into();
            }
        }

        if let Some((page, region)) = region_op {
            self.do_region(page, region);
        }

        // ====================================================== menu chuột phải
        if resp.secondary_clicked() {
            self.on_secondary_click(ctx, alt);
        }
        resp.context_menu(|ui| self.context_menu_ui(ui, ctx));
        let _ = FillMode::White;
    }
}
