//! Bộ icon vector vẽ bằng `egui::Painter` (không cần font hay ảnh): sắc nét ở mọi DPI.
//!
//! Mỗi icon = một hình nền (`Base`) + một huy hiệu nhỏ góc dưới phải (`Badge`), vẽ trong
//! hình vuông đơn vị [0, 1]². `for_command(id)` cho biết icon của từng lệnh trong Registry.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Base {
    Doc,
    Docs,
    Folder,
    Floppy,
    Printer,
    Clipboard,
    Trash,
    Scissors,
    Cursor,
    Move,
    TextT,
    Lasso,
    Camera,
    Eraser,
    Magnifier,
    FitPage,
    FitWidth,
    Actual,
    PageSingle,
    PageCont,
    PageFacing,
    PageFacingCont,
    Cover,
    RotCw,
    RotCcw,
    Rot180,
    Undo,
    Redo,
    Ruler,
    Crosshair,
    Grid,
    Moon,
    Sharp,
    Fullscreen,
    PanelLeft,
    Bar,
    SplitV,
    SplitH,
    Frame,
    Sync,
    Bubble,
    TextBox,
    Marker,
    Underline,
    Strike,
    Pencil,
    Rect,
    Ellipse,
    Line,
    Arrow,
    Polyline,
    Polygon,
    Typewriter,
    Gear,
    Sparkle,
    Lines,
    Bullets,
    Picture,
    Signature,
    Layers,
    Clock,
    First,
    Prev,
    Next,
    Last,
    Tab,
    Link,
    Pin,
    FlipH,
    FlipV,
    Front,
    Back,
    SelectAll,
    Exit,
    Text(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Badge {
    None,
    Plus,
    Minus,
    X,
    Up,
    Down,
    Left,
    Right,
    Star,
    Pen,
}

pub type Icon = (Base, Badge);

/// Icon của một lệnh trong Registry (None = chưa có icon).
pub fn for_command(id: &str) -> Option<Icon> {
    use Badge as B;
    use Base::*;
    let n = B::None;
    Some(match id {
        "file.new" => (Doc, B::Plus),
        "file.open" => (Folder, n),
        "file.save" => (Floppy, n),
        "file.save_as" => (Floppy, B::Pen),
        "file.print" => (Printer, n),
        "file.save_all" => (Floppy, B::Plus),
        "file.close_tab" => (Tab, B::X),
        "file.exit" => (Exit, n),
        "@recent" => (Clock, n),
        "tab.next" => (Tab, B::Right),
        "tab.prev" => (Tab, B::Left),
        "edit.undo" => (Undo, n),
        "edit.redo" => (Redo, n),
        "edit.cut" => (Scissors, n),
        "edit.copy" => (Docs, n),
        "edit.paste" => (Clipboard, n),
        "edit.paste_in_place" => (Clipboard, B::Down),
        "edit.delete" => (Trash, n),
        "edit.select_page_text" => (SelectAll, n),
        "edit.read_aloud" => (Text("♪"), n),
        "edit.cancel" => (Frame, B::X),
        "obj.rotate_cw" => (RotCw, n),
        "obj.rotate_ccw" => (RotCcw, n),
        "obj.rotate_180" => (Rot180, n),
        "obj.flip_h" => (FlipH, n),
        "obj.flip_v" => (FlipV, n),
        "obj.order_front" => (Front, B::Up),
        "obj.order_forward" => (Front, n),
        "obj.order_backward" => (Back, n),
        "obj.order_back" => (Back, B::Down),
        "obj.flatten" => (Layers, B::Down),
        "obj.flatten_page_objects" => (Doc, B::Down),
        "obj.properties" => (Gear, n),
        "tool.pan" => (Move, n),
        "tool.select" => (Cursor, n),
        "tool.select_text" => (TextT, n),
        "tool.edit_text" => (TextT, B::Pen),
        "tool.snapshot" => (Camera, n),
        "tool.cut_content" => (Scissors, B::Minus),
        "tool.erase" => (Eraser, n),
        "redact.mark" => (Text("■"), B::Pen),
        "redact.apply" => (Text("■"), n),
        "redact.clear" => (Text("□"), B::X),
        "tool.lasso" => (Lasso, n),
        "find.open" => (Magnifier, n),
        "find.next" => (Magnifier, B::Down),
        "find.prev" => (Magnifier, B::Up),
        "comment.note" => (Bubble, n),
        "comment.textbox" => (TextBox, n),
        "comment.highlight" => (Marker, n),
        "comment.underline" => (Underline, n),
        "comment.strikeout" => (Strike, n),
        "comment.pencil" => (Pencil, n),
        "comment.rect" => (Rect, n),
        "comment.ellipse" => (Ellipse, n),
        "comment.line" => (Line, n),
        "comment.arrow" => (Arrow, n),
        "comment.polyline" => (Polyline, n),
        "comment.polygon" => (Polygon, n),
        "comment.typewriter" => (Typewriter, n),
        "comment.edit_text" => (Bubble, B::Pen),
        "comment.delete" => (Bubble, B::X),
        "comment.flatten_page" => (Layers, B::Down),
        "comment.list_panel" => (Bullets, n),
        "comment.toolbar" => (Bar, B::Pen),
        "view.fit_page" => (FitPage, n),
        "view.fit_width" => (FitWidth, n),
        "view.actual_size" => (Actual, n),
        "view.zoom_in" => (Magnifier, B::Plus),
        "view.zoom_out" => (Magnifier, B::Minus),
        "layout.single" => (PageSingle, n),
        "layout.continuous" => (PageCont, n),
        "layout.facing" => (PageFacing, n),
        "layout.facing_continuous" => (PageFacingCont, n),
        "layout.cover_page" => (Cover, n),
        "view.rotate_cw" => (RotCw, n),
        "view.rotate_ccw" => (RotCcw, n),
        "view.rulers" => (Ruler, n),
        "view.crosshair" => (Crosshair, n),
        "view.grid" => (Grid, n),
        "view.thumbs" => (PanelLeft, n),
        "view.outline" => (Bullets, B::Right),
        "bookmark.add" => (Pin, B::Plus),
        "view.toolbar" => (Bar, n),
        "view.night" => (Moon, n),
        "view.sharp_text" => (Sharp, n),
        "view.fullscreen" => (Fullscreen, n),
        "nav.up" => (Text("↑"), n),
        "nav.down" => (Text("↓"), n),
        "nav.first" => (First, n),
        "nav.prev" => (Prev, n),
        "nav.next" => (Next, n),
        "nav.last" => (Last, n),
        "nav.goto" => (Doc, B::Right),
        "split.vertical" => (SplitV, n),
        "split.horizontal" => (SplitH, n),
        "split.toggle" => (SplitV, B::Star),
        "split.switch" => (SplitV, B::Right),
        "split.balance" => (SplitV, B::Plus),
        "split.unsplit" => (Frame, n),
        "split.sync_document" => (Sync, n),
        "split.sync_page" => (Sync, B::Plus),
        "window.move_tab" => (Tab, B::Right),
        "window.open_in_other" => (SplitV, B::Plus),
        "page.cut" => (Doc, B::X),
        "page.copy" => (Docs, n),
        "page.paste_before" => (Clipboard, B::Up),
        "page.paste_after" => (Clipboard, B::Down),
        "page.insert_blank" => (Doc, B::Plus),
        "page.insert_pages" => (Docs, B::Plus),
        "page.extract" => (Doc, B::Right),
        "page.replace" => (Docs, B::Left),
        "page.delete" => (Doc, B::Minus),
        "page.duplicate" => (Docs, B::Plus),
        "page.rotate_cw" => (RotCw, n),
        "page.rotate_ccw" => (RotCcw, n),
        "page.rotate_180" => (Rot180, n),
        "page.export_images" => (Picture, B::Right),
        "page.flatten" => (Layers, B::Down),
        "page.select_all" => (SelectAll, n),
        "tools.ocr" => (Text("OCR"), n),
        "tools.signature" => (Signature, n),
        "protect.sign" => (Signature, B::Star),
        "protect.verify" => (Doc, B::Star),
        "protect.set_password" => (Doc, B::Plus),
        "protect.unlock" => (Doc, B::Minus),
        "tools.default_app" => (Pin, n),
        "tools.remove_assoc" => (Link, B::X),
        "tools.insert_image" => (Picture, B::Plus),
        "ai.assistant" => (Sparkle, n),
        "ai.summary" => (Lines, B::Star),
        "ai.keypoints" => (Bullets, B::Star),
        "ai.translate_vi" => (Text("VI"), n),
        "ai.translate_en" => (Text("EN"), n),
        "ai.ocr_fix" => (Text("OCR"), B::Star),
        "ai.settings" => (Gear, B::Star),
        "convert.open" => (Doc, B::Right),
        "convert.docx" => (Text("W"), n),
        "convert.xlsx" => (Text("X"), n),
        "convert.txt" => (Text("TXT"), n),
        "convert.md" => (Text("MD"), n),
        "convert.png" => (Text("PNG"), n),
        "convert.jpg" => (Text("JPG"), n),
        _ => return None,
    })
}

/// Vẽ icon vào `r` bằng màu `c`; `bg` là màu nền để tách huy hiệu khỏi hình chính.
pub fn paint(p: &egui::Painter, r: Rect, icon: Icon, c: Color32, bg: Color32) {
    let d = Draw {
        p,
        r,
        c,
        w: (r.width() * 0.075).max(1.2),
    };
    d.base(icon.0);
    d.badge(icon.1, bg);
}

/// Nút chỉ có icon (thanh trạng thái, thanh chú thích). Trả về Response để gắn tooltip.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    size: f32,
) -> egui::Response {
    let pad = 4.0;
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::splat(size + 2.0 * pad),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if ui.is_rect_visible(rect) {
        let vis = if enabled {
            ui.style().interact_selectable(&resp, selected)
        } else {
            ui.visuals().widgets.noninteractive
        };
        if selected || (enabled && resp.hovered()) {
            ui.painter().rect(
                rect,
                vis.corner_radius,
                vis.weak_bg_fill,
                vis.bg_stroke,
                StrokeKind::Inside,
            );
        }
        let col = if enabled {
            vis.fg_stroke.color
        } else {
            ui.visuals().weak_text_color()
        };
        paint(
            ui.painter(),
            rect.shrink(pad),
            icon,
            col,
            ui.visuals().panel_fill,
        );
    }
    resp
}

struct Draw<'a> {
    p: &'a egui::Painter,
    r: Rect,
    c: Color32,
    w: f32,
}

impl Draw<'_> {
    fn pt(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(
            self.r.left() + x * self.r.width(),
            self.r.top() + y * self.r.height(),
        )
    }
    fn stroke(&self) -> Stroke {
        Stroke::new(self.w, self.c)
    }
    fn poly(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.p.add(Shape::line(v, self.stroke()));
    }
    fn closed(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        self.p.add(Shape::closed_line(v, self.stroke()));
    }
    fn dashed(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        let dash = self.r.width() * 0.12;
        self.p
            .extend(Shape::dashed_line(&v, self.stroke(), dash, dash * 0.7));
    }
    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.closed(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    }
    fn fill_rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.p.rect_filled(
            Rect::from_min_max(self.pt(x0, y0), self.pt(x1, y1)),
            0.0,
            self.c,
        );
    }
    fn circle(&self, x: f32, y: f32, rad: f32) {
        self.p
            .circle_stroke(self.pt(x, y), rad * self.r.width(), self.stroke());
    }
    fn dot(&self, x: f32, y: f32, rad: f32) {
        self.p
            .circle_filled(self.pt(x, y), rad * self.r.width(), self.c);
    }
    fn text(&self, x: f32, y: f32, s: &str, size: f32) {
        self.p.text(
            self.pt(x, y),
            egui::Align2::CENTER_CENTER,
            s,
            FontId::proportional(size * self.r.height()),
            self.c,
        );
    }
    /// Cung tròn từ góc a0 đến a1 (radian, 0 = phải, chiều kim đồng hồ vì trục y hướng xuống), có mũi tên ở cuối.
    fn arc(&self, cx: f32, cy: f32, rad: f32, a0: f32, a1: f32, head: bool) {
        let n = 16;
        let pts: Vec<(f32, f32)> = (0..=n)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                (cx + rad * a.cos(), cy + rad * a.sin())
            })
            .collect();
        self.poly(&pts);
        if head {
            let (ex, ey) = pts[n];
            let dir = if a1 > a0 { 1.0 } else { -1.0 };
            // tiếp tuyến tại cuối cung
            let (tx, ty) = (-a1.sin() * dir, a1.cos() * dir);
            self.head(ex, ey, tx, ty, 0.22);
        }
    }
    /// Đầu mũi tên tại (x, y) hướng (dx, dy).
    fn head(&self, x: f32, y: f32, dx: f32, dy: f32, len: f32) {
        let l = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (ux, uy) = (dx / l, dy / l);
        let (bx, by) = (x - ux * len, y - uy * len);
        let (nx, ny) = (-uy * len * 0.6, ux * len * 0.6);
        self.poly(&[(bx + nx, by + ny), (x, y), (bx - nx, by - ny)]);
    }
    fn arrow(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.poly(&[(x0, y0), (x1, y1)]);
        self.head(x1, y1, x1 - x0, y1 - y0, 0.2);
    }
    fn doc(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let f = (x1 - x0) * 0.3;
        self.closed(&[(x0, y0), (x1 - f, y0), (x1, y0 + f), (x1, y1), (x0, y1)]);
        self.poly(&[(x1 - f, y0), (x1 - f, y0 + f), (x1, y0 + f)]);
    }

    fn base(&self, b: Base) {
        use Base::*;
        match b {
            Doc => self.doc(0.2, 0.08, 0.8, 0.92),
            Docs => {
                self.poly(&[(0.12, 0.75), (0.12, 0.08), (0.58, 0.08)]);
                self.doc(0.3, 0.22, 0.88, 0.94);
            }
            Folder => self.closed(&[
                (0.08, 0.22),
                (0.4, 0.22),
                (0.48, 0.32),
                (0.92, 0.32),
                (0.92, 0.82),
                (0.08, 0.82),
            ]),
            Floppy => {
                self.closed(&[
                    (0.12, 0.1),
                    (0.75, 0.1),
                    (0.9, 0.25),
                    (0.9, 0.9),
                    (0.12, 0.9),
                ]);
                self.rect(0.3, 0.1, 0.68, 0.36);
                self.rect(0.26, 0.56, 0.76, 0.9);
            }
            Printer => {
                self.rect(0.28, 0.08, 0.72, 0.34);
                self.rect(0.08, 0.34, 0.92, 0.72);
                self.fill_rect(0.28, 0.58, 0.72, 0.92);
            }
            Clipboard => {
                self.rect(0.18, 0.16, 0.82, 0.92);
                self.fill_rect(0.36, 0.06, 0.64, 0.22);
                self.poly(&[(0.32, 0.45), (0.68, 0.45)]);
                self.poly(&[(0.32, 0.65), (0.68, 0.65)]);
            }
            Trash => {
                self.poly(&[(0.12, 0.22), (0.88, 0.22)]);
                self.poly(&[(0.38, 0.22), (0.4, 0.1), (0.6, 0.1), (0.62, 0.22)]);
                self.closed(&[(0.2, 0.22), (0.8, 0.22), (0.72, 0.92), (0.28, 0.92)]);
                self.poly(&[(0.42, 0.38), (0.42, 0.78)]);
                self.poly(&[(0.58, 0.38), (0.58, 0.78)]);
            }
            Scissors => {
                self.circle(0.28, 0.75, 0.14);
                self.circle(0.72, 0.75, 0.14);
                self.poly(&[(0.36, 0.64), (0.72, 0.08)]);
                self.poly(&[(0.64, 0.64), (0.28, 0.08)]);
            }
            Cursor => self.closed(&[
                (0.25, 0.08),
                (0.25, 0.8),
                (0.42, 0.63),
                (0.56, 0.92),
                (0.68, 0.86),
                (0.54, 0.58),
                (0.78, 0.58),
            ]),
            Move => {
                self.arrow(0.5, 0.5, 0.5, 0.06);
                self.arrow(0.5, 0.5, 0.5, 0.94);
                self.arrow(0.5, 0.5, 0.06, 0.5);
                self.arrow(0.5, 0.5, 0.94, 0.5);
            }
            TextT => {
                self.poly(&[(0.15, 0.2), (0.15, 0.12), (0.85, 0.12), (0.85, 0.2)]);
                self.poly(&[(0.5, 0.12), (0.5, 0.88)]);
                self.poly(&[(0.36, 0.88), (0.64, 0.88)]);
            }
            Lasso => {
                let pts: Vec<(f32, f32)> = (0..=20)
                    .map(|i| {
                        let a = i as f32 / 20.0 * TAU;
                        (0.52 + 0.38 * a.cos(), 0.4 + 0.26 * a.sin())
                    })
                    .collect();
                self.dashed(&pts);
                self.poly(&[(0.3, 0.6), (0.22, 0.8), (0.32, 0.94)]);
            }
            Camera => {
                self.rect(0.08, 0.28, 0.92, 0.84);
                self.poly(&[(0.32, 0.28), (0.4, 0.14), (0.6, 0.14), (0.68, 0.28)]);
                self.circle(0.5, 0.56, 0.17);
            }
            Eraser => {
                self.closed(&[
                    (0.12, 0.62),
                    (0.52, 0.18),
                    (0.88, 0.5),
                    (0.5, 0.92),
                    (0.38, 0.92),
                ]);
                self.poly(&[(0.3, 0.42), (0.68, 0.76)]);
                self.poly(&[(0.5, 0.92), (0.92, 0.92)]);
            }
            Magnifier => {
                self.circle(0.42, 0.42, 0.28);
                self.poly(&[(0.62, 0.62), (0.9, 0.9)]);
            }
            FitPage => {
                self.doc(0.32, 0.26, 0.68, 0.74);
                for (x, y, dx, dy) in [
                    (0.08, 0.08, 1.0, 1.0),
                    (0.92, 0.08, -1.0, 1.0),
                    (0.08, 0.92, 1.0, -1.0),
                    (0.92, 0.92, -1.0, -1.0),
                ] {
                    self.poly(&[(x + 0.16 * dx, y), (x, y), (x, y + 0.16 * dy)]);
                }
            }
            FitWidth => {
                self.poly(&[(0.08, 0.15), (0.08, 0.85)]);
                self.poly(&[(0.92, 0.15), (0.92, 0.85)]);
                self.arrow(0.5, 0.5, 0.15, 0.5);
                self.arrow(0.5, 0.5, 0.85, 0.5);
            }
            Actual => self.text(0.5, 0.52, "1:1", 0.62),
            PageSingle => self.rect(0.28, 0.1, 0.72, 0.9),
            PageCont => {
                self.rect(0.3, 0.04, 0.7, 0.44);
                self.rect(0.3, 0.56, 0.7, 0.96);
            }
            PageFacing => {
                self.rect(0.06, 0.18, 0.46, 0.82);
                self.rect(0.54, 0.18, 0.94, 0.82);
            }
            PageFacingCont => {
                for (x0, y0) in [(0.06, 0.04), (0.54, 0.04), (0.06, 0.56), (0.54, 0.56)] {
                    self.rect(x0, y0, x0 + 0.4, y0 + 0.4);
                }
            }
            Cover => {
                self.rect(0.3, 0.04, 0.7, 0.44);
                self.rect(0.06, 0.56, 0.46, 0.96);
                self.rect(0.54, 0.56, 0.94, 0.96);
            }
            RotCw => self.arc(0.5, 0.52, 0.34, -2.6, 0.9, true),
            RotCcw => self.arc(0.5, 0.52, 0.34, -0.54, -4.04, true),
            Rot180 => {
                self.arc(0.5, 0.5, 0.34, PI, TAU, true);
                self.text(0.5, 0.68, "180", 0.32);
            }
            Undo => {
                self.poly(&[(0.2, 0.42), (0.62, 0.42)]);
                self.arc(0.62, 0.62, 0.2, -FRAC_PI_2, FRAC_PI_2, false);
                self.poly(&[(0.62, 0.82), (0.4, 0.82)]);
                self.head(0.16, 0.42, -1.0, 0.0, 0.2);
            }
            Redo => {
                self.poly(&[(0.8, 0.42), (0.38, 0.42)]);
                self.arc(0.38, 0.62, 0.2, -FRAC_PI_2, -3.0 * FRAC_PI_2, false);
                self.poly(&[(0.38, 0.82), (0.6, 0.82)]);
                self.head(0.84, 0.42, 1.0, 0.0, 0.2);
            }
            Ruler => {
                self.closed(&[(0.06, 0.64), (0.64, 0.06), (0.94, 0.36), (0.36, 0.94)]);
                for i in 1..5 {
                    let t = i as f32 / 5.0;
                    let (x, y) = (0.06 + 0.58 * t, 0.64 - 0.58 * t);
                    let l = if i % 2 == 0 { 0.16 } else { 0.1 };
                    self.poly(&[(x, y), (x + l, y + l)]);
                }
            }
            Crosshair => {
                self.poly(&[(0.5, 0.04), (0.5, 0.96)]);
                self.poly(&[(0.04, 0.5), (0.96, 0.5)]);
                self.circle(0.5, 0.5, 0.22);
            }
            Grid => {
                self.rect(0.1, 0.1, 0.9, 0.9);
                for t in [0.367, 0.633] {
                    self.poly(&[(t, 0.1), (t, 0.9)]);
                    self.poly(&[(0.1, t), (0.9, t)]);
                }
            }
            Moon => {
                // trăng lưỡi liềm: cung ngoài (tâm trái) rồi cung trong đi ngược lại
                let mut pts = vec![];
                for i in 0..=16 {
                    let a = 0.3 * PI + 1.4 * PI * i as f32 / 16.0;
                    pts.push((0.48 + 0.4 * a.cos(), 0.5 + 0.4 * a.sin()));
                }
                for i in 0..=16 {
                    let a = 1.62 * PI - 1.24 * PI * i as f32 / 16.0;
                    pts.push((0.7 + 0.3 * a.cos(), 0.44 + 0.3 * a.sin()));
                }
                self.closed(&pts);
            }
            Sharp => self.text(0.5, 0.52, "Aa", 0.62),
            Fullscreen => {
                self.arrow(0.4, 0.4, 0.1, 0.1);
                self.arrow(0.6, 0.4, 0.9, 0.1);
                self.arrow(0.4, 0.6, 0.1, 0.9);
                self.arrow(0.6, 0.6, 0.9, 0.9);
            }
            PanelLeft => {
                self.rect(0.06, 0.12, 0.94, 0.88);
                self.poly(&[(0.36, 0.12), (0.36, 0.88)]);
                self.fill_rect(0.14, 0.24, 0.28, 0.4);
                self.fill_rect(0.14, 0.52, 0.28, 0.68);
            }
            Bar => {
                self.rect(0.06, 0.12, 0.94, 0.88);
                self.fill_rect(0.06, 0.12, 0.94, 0.32);
            }
            SplitV => {
                self.rect(0.06, 0.12, 0.94, 0.88);
                self.poly(&[(0.5, 0.12), (0.5, 0.88)]);
            }
            SplitH => {
                self.rect(0.06, 0.12, 0.94, 0.88);
                self.poly(&[(0.06, 0.5), (0.94, 0.5)]);
            }
            Frame => self.rect(0.06, 0.12, 0.94, 0.88),
            Sync => {
                self.arc(0.5, 0.5, 0.36, 3.6, 5.9, true);
                self.arc(0.5, 0.5, 0.36, 0.46, 2.76, true);
            }
            Bubble => {
                self.closed(&[
                    (0.08, 0.12),
                    (0.92, 0.12),
                    (0.92, 0.68),
                    (0.46, 0.68),
                    (0.26, 0.9),
                    (0.28, 0.68),
                    (0.08, 0.68),
                ]);
                self.poly(&[(0.24, 0.32), (0.76, 0.32)]);
                self.poly(&[(0.24, 0.5), (0.6, 0.5)]);
            }
            TextBox => {
                self.rect(0.06, 0.14, 0.94, 0.86);
                self.poly(&[(0.3, 0.32), (0.7, 0.32)]);
                self.poly(&[(0.5, 0.32), (0.5, 0.7)]);
            }
            Marker => {
                self.closed(&[(0.42, 0.66), (0.78, 0.1), (0.94, 0.22), (0.58, 0.78)]);
                self.closed(&[(0.42, 0.66), (0.58, 0.78), (0.44, 0.86), (0.36, 0.8)]);
                self.fill_rect(0.06, 0.88, 0.62, 0.96);
            }
            Underline => {
                self.poly(&[(0.28, 0.1), (0.28, 0.52)]);
                self.arc(0.5, 0.52, 0.22, PI, 0.0, false);
                self.poly(&[(0.72, 0.52), (0.72, 0.1)]);
                self.poly(&[(0.16, 0.92), (0.84, 0.92)]);
            }
            Strike => {
                self.text(0.5, 0.5, "S", 0.95);
                self.poly(&[(0.12, 0.52), (0.88, 0.52)]);
            }
            Pencil => {
                self.closed(&[
                    (0.14, 0.86),
                    (0.2, 0.66),
                    (0.72, 0.14),
                    (0.86, 0.28),
                    (0.34, 0.8),
                ]);
                self.poly(&[(0.62, 0.24), (0.76, 0.38)]);
            }
            Rect => self.rect(0.1, 0.2, 0.9, 0.8),
            Ellipse => {
                let pts: Vec<(f32, f32)> = (0..24)
                    .map(|i| {
                        let a = i as f32 / 24.0 * TAU;
                        (0.5 + 0.42 * a.cos(), 0.5 + 0.3 * a.sin())
                    })
                    .collect();
                self.closed(&pts);
            }
            Line => self.poly(&[(0.12, 0.88), (0.88, 0.12)]),
            Arrow => self.arrow(0.12, 0.88, 0.88, 0.12),
            Polyline => self.poly(&[(0.08, 0.8), (0.32, 0.3), (0.56, 0.7), (0.92, 0.2)]),
            Polygon => self.closed(&[
                (0.5, 0.08),
                (0.92, 0.4),
                (0.76, 0.9),
                (0.24, 0.9),
                (0.08, 0.4),
            ]),
            Typewriter => {
                self.text(0.42, 0.44, "T", 0.8);
                self.poly(&[(0.74, 0.18), (0.74, 0.7)]);
                self.poly(&[(0.1, 0.9), (0.9, 0.9)]);
            }
            Gear => {
                self.circle(0.5, 0.5, 0.24);
                self.circle(0.5, 0.5, 0.08);
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    self.poly(&[
                        (0.5 + 0.26 * a.cos(), 0.5 + 0.26 * a.sin()),
                        (0.5 + 0.42 * a.cos(), 0.5 + 0.42 * a.sin()),
                    ]);
                }
            }
            Sparkle => {
                self.closed(&[
                    (0.42, 0.08),
                    (0.52, 0.4),
                    (0.82, 0.5),
                    (0.52, 0.6),
                    (0.42, 0.92),
                    (0.32, 0.6),
                    (0.04, 0.5),
                    (0.32, 0.4),
                ]);
                self.dot(0.82, 0.18, 0.06);
            }
            Lines => {
                for (y, x1) in [(0.18, 0.9), (0.39, 0.9), (0.6, 0.9), (0.81, 0.6)] {
                    self.poly(&[(0.1, y), (x1, y)]);
                }
            }
            Bullets => {
                for y in [0.2, 0.5, 0.8] {
                    self.dot(0.16, y, 0.07);
                    self.poly(&[(0.34, y), (0.9, y)]);
                }
            }
            Picture => {
                self.rect(0.06, 0.14, 0.94, 0.86);
                self.poly(&[
                    (0.12, 0.8),
                    (0.4, 0.44),
                    (0.6, 0.66),
                    (0.72, 0.54),
                    (0.9, 0.78),
                ]);
                self.dot(0.7, 0.32, 0.07);
            }
            Signature => {
                self.poly(&[
                    (0.06, 0.62),
                    (0.2, 0.3),
                    (0.3, 0.66),
                    (0.42, 0.24),
                    (0.52, 0.64),
                    (0.64, 0.4),
                    (0.74, 0.58),
                    (0.94, 0.44),
                ]);
                self.poly(&[(0.06, 0.86), (0.94, 0.86)]);
            }
            Layers => {
                self.closed(&[(0.5, 0.1), (0.92, 0.32), (0.5, 0.54), (0.08, 0.32)]);
                self.poly(&[(0.08, 0.5), (0.5, 0.72), (0.92, 0.5)]);
                self.poly(&[(0.08, 0.68), (0.5, 0.9), (0.92, 0.68)]);
            }
            Clock => {
                self.circle(0.5, 0.5, 0.4);
                self.poly(&[(0.5, 0.24), (0.5, 0.5), (0.7, 0.62)]);
            }
            First => {
                self.poly(&[(0.2, 0.15), (0.2, 0.85)]);
                self.poly(&[(0.75, 0.15), (0.38, 0.5), (0.75, 0.85)]);
            }
            Prev => self.poly(&[(0.68, 0.12), (0.3, 0.5), (0.68, 0.88)]),
            Next => self.poly(&[(0.32, 0.12), (0.7, 0.5), (0.32, 0.88)]),
            Last => {
                self.poly(&[(0.8, 0.15), (0.8, 0.85)]);
                self.poly(&[(0.25, 0.15), (0.62, 0.5), (0.25, 0.85)]);
            }
            Tab => {
                self.poly(&[
                    (0.04, 0.84),
                    (0.14, 0.84),
                    (0.2, 0.26),
                    (0.66, 0.26),
                    (0.72, 0.84),
                    (0.96, 0.84),
                ]);
            }
            Link => {
                self.closed(&[
                    (0.08, 0.5),
                    (0.3, 0.28),
                    (0.5, 0.28),
                    (0.36, 0.42),
                    (0.28, 0.42),
                    (0.2, 0.5),
                    (0.28, 0.58),
                    (0.4, 0.58),
                ]);
                self.circle(0.3, 0.5, 0.2);
                self.circle(0.7, 0.5, 0.2);
            }
            Pin => {
                self.circle(0.5, 0.3, 0.2);
                self.poly(&[(0.5, 0.5), (0.5, 0.94)]);
            }
            FlipH => {
                self.dashed(&[(0.5, 0.06), (0.5, 0.94)]);
                self.closed(&[(0.4, 0.2), (0.4, 0.8), (0.08, 0.8)]);
                self.closed(&[(0.6, 0.2), (0.6, 0.8), (0.92, 0.8)]);
            }
            FlipV => {
                self.dashed(&[(0.06, 0.5), (0.94, 0.5)]);
                self.closed(&[(0.2, 0.4), (0.8, 0.4), (0.8, 0.08)]);
                self.closed(&[(0.2, 0.6), (0.8, 0.6), (0.8, 0.92)]);
            }
            Front => {
                self.rect(0.08, 0.08, 0.56, 0.56);
                self.fill_rect(0.36, 0.36, 0.92, 0.92);
            }
            Back => {
                self.fill_rect(0.08, 0.08, 0.56, 0.56);
                self.rect(0.36, 0.36, 0.92, 0.92);
            }
            SelectAll => {
                self.dashed(&[
                    (0.06, 0.06),
                    (0.94, 0.06),
                    (0.94, 0.94),
                    (0.06, 0.94),
                    (0.06, 0.06),
                ]);
                self.rect(0.22, 0.22, 0.46, 0.78);
                self.rect(0.54, 0.22, 0.78, 0.78);
            }
            Exit => {
                self.poly(&[
                    (0.56, 0.2),
                    (0.56, 0.08),
                    (0.1, 0.08),
                    (0.1, 0.92),
                    (0.56, 0.92),
                    (0.56, 0.8),
                ]);
                self.arrow(0.36, 0.5, 0.92, 0.5);
            }
            Text(s) => self.text(0.5, 0.52, s, if s.len() > 2 { 0.5 } else { 0.62 }),
        }
    }

    fn badge(&self, b: Badge, bg: Color32) {
        if b == Badge::None {
            return;
        }
        // nền tròn để tách huy hiệu khỏi hình chính
        self.p
            .circle_filled(self.pt(0.76, 0.76), 0.26 * self.r.width(), bg);
        let (cx, cy, h) = (0.76, 0.76, 0.16);
        match b {
            Badge::None => {}
            Badge::Plus => {
                self.poly(&[(cx - h, cy), (cx + h, cy)]);
                self.poly(&[(cx, cy - h), (cx, cy + h)]);
            }
            Badge::Minus => self.poly(&[(cx - h, cy), (cx + h, cy)]),
            Badge::X => {
                self.poly(&[(cx - h, cy - h), (cx + h, cy + h)]);
                self.poly(&[(cx + h, cy - h), (cx - h, cy + h)]);
            }
            Badge::Up => self.arrow(cx, cy + h, cx, cy - h),
            Badge::Down => self.arrow(cx, cy - h, cx, cy + h),
            Badge::Left => self.arrow(cx + h, cy, cx - h, cy),
            Badge::Right => self.arrow(cx - h, cy, cx + h, cy),
            Badge::Star => self.closed(&[
                (cx, cy - h),
                (cx + 0.05, cy - 0.05),
                (cx + h, cy),
                (cx + 0.05, cy + 0.05),
                (cx, cy + h),
                (cx - 0.05, cy + 0.05),
                (cx - h, cy),
                (cx - 0.05, cy - 0.05),
            ]),
            Badge::Pen => self.poly(&[(cx - h, cy + h), (cx + h, cy - h)]),
        }
    }
}

/// Thêm font ký hiệu của Windows (Segoe UI Symbol) làm font dự phòng, để các ký hiệu còn lại
/// trong menu (✂ ⟳ 🔍...) không hiện thành ô vuông. Không thay font chính.
pub fn install_symbol_fallback(ctx: &egui::Context) {
    let path = "C:\\Windows\\Fonts\\seguisym.ttf";
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let data = egui::FontData::from_owned(bytes);
    let families = [egui::FontFamily::Proportional, egui::FontFamily::Monospace]
        .into_iter()
        .map(|family| egui::epaint::text::InsertFontFamily {
            family,
            priority: egui::epaint::text::FontPriority::Lowest,
        })
        .collect();
    ctx.add_font(egui::epaint::text::FontInsert::new(
        "sym_fallback",
        data,
        families,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Không còn ô vuông: mọi ký tự không phải ASCII trong chuỗi giao diện (bỏ qua chú thích code)
    /// phải có glyph trong font thật của app: Segoe UI + font mặc định egui + Segoe UI Symbol.
    #[test]
    fn no_missing_glyphs_in_ui_strings() {
        if !std::path::Path::new("C:\\Windows\\Fonts\\segoeui.ttf").exists() {
            return; // chỉ kiểm được trên Windows
        }
        let ctx = egui::Context::default();
        crate::setup_fonts(&ctx);
        install_symbol_fallback(&ctx);
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
            out.textures_delta.clear();
        }
        let font = FontId::proportional(14.0);
        let files = [
            ("aiui.rs", include_str!("aiui.rs")),
            ("annotui.rs", include_str!("annotui.rs")),
            ("commands.rs", include_str!("commands.rs")),
            ("convertui.rs", include_str!("convertui.rs")),
            ("ctxmenu.rs", include_str!("ctxmenu.rs")),
            ("findbar.rs", include_str!("findbar.rs")),
            ("menus.rs", include_str!("menus.rs")),
            ("mod.rs", include_str!("mod.rs")),
            ("ocrui.rs", include_str!("ocrui.rs")),
            ("pageops.rs", include_str!("pageops.rs")),
            ("panes.rs", include_str!("panes.rs")),
            ("printui.rs", include_str!("printui.rs")),
            ("ribbon.rs", include_str!("ribbon.rs")),
            ("sigtool.rs", include_str!("sigtool.rs")),
            ("tabbar.rs", include_str!("tabbar.rs")),
            ("textool.rs", include_str!("textool.rs")),
            ("thumbs.rs", include_str!("thumbs.rs")),
            ("view.rs", include_str!("view.rs")),
        ];
        let mut missing = std::collections::BTreeSet::new();
        for (name, src) in files {
            for line in src.lines() {
                let t = line.trim_start();
                if t.starts_with("//") {
                    continue;
                }
                // chỉ xét phần trong dấu ngoặc kép
                for (i, part) in line.split('"').enumerate() {
                    if i % 2 == 0 || part.contains("//") && part.starts_with(' ') {
                        continue;
                    }
                    for ch in part.chars().filter(|c| !c.is_ascii() && *c != '\u{fe0f}') {
                        if !ctx.fonts_mut(|f| f.has_glyph(&font, ch)) {
                            missing.insert(format!("{name}: {ch:?} U+{:04X}", ch as u32));
                        }
                    }
                }
            }
        }
        assert!(missing.is_empty(), "ký tự sẽ hiện ô vuông: {missing:#?}");
    }

    #[test]
    fn every_command_has_an_icon() {
        for c in super::super::commands::COMMANDS {
            assert!(
                for_command(c.id).is_some(),
                "lệnh {} chưa có icon vector",
                c.id
            );
        }
    }
}
