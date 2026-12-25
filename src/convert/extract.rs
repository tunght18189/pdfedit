//! Trích thô một trang qua PDFium: từng ký tự (toạ độ, font, cỡ, màu), đường kẻ và ô tô màu
//! (để dò bảng), ảnh nhúng, ảnh render cả trang.
//!
//! - `extract_page` chạy trên **luồng chính** (tài liệu PDFium không `Send`), đọc từ `Editor`
//!   đang mở nên PDF mã hoá (WO-7) đã mở được thì trích được, kể cả thay đổi chưa lưu.
//!   Không sửa tài liệu.
//! - `RawPage` là dữ liệu thuần (`Send`): gửi sang luồng nền, `layout::layout_page` dựng IR.
//! - Lớp chữ OCR ẩn có sẵn được dùng như chữ thường. Trang scan chưa có lớp chữ có
//!   `scan = true` và `chars` rỗng: đường OCR (8d) điền `words` từ ảnh `ocr_image`.

use super::ir::BBox;
use crate::engine::{Editor, ObjKind};
use crate::geom::{Affine, R};
use anyhow::Result;
use image::RgbaImage;
use pdfium_render::prelude::*;
use unicode_normalization::char::{compose, is_combining_mark};

/// Cạnh dài tối đa của ảnh render (px), tránh hết bộ nhớ khi chọn DPI cao cho trang khổ lớn.
pub const MAX_RENDER_PX: f32 = 12000.0;
/// Cạnh dài tối đa của ảnh nhúng giữ lại (px).
pub const MAX_IMAGE_PX: u32 = 2000;
/// Số ảnh nhúng tối đa lấy điểm ảnh trên một trang.
const MAX_IMAGES: usize = 40;

/// Kiểu chữ (một font trong trang).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontInfo {
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub fixed: bool,
}

/// Một ký tự trên trang.
#[derive(Clone, Debug, Default)]
pub struct RawChar {
    pub c: char,
    /// khung "rộng" (đủ chiều cao font), toạ độ hiển thị
    pub bbox: BBox,
    /// đường chân chữ (y hiển thị)
    pub baseline: f32,
    pub size: f32,
    /// chỉ số trong `RawPage::fonts`
    pub font: u16,
    pub color: [u8; 3],
    /// chữ ẩn (lớp chữ OCR)
    pub invisible: bool,
    /// PDFium đoán có dấu cách ngay trước ký tự này (chữ không ghi dấu cách thật)
    pub space_before: bool,
}

/// Một từ thô (từ OCR hoặc chữ xoay), đã có khung.
#[derive(Clone, Debug, Default)]
pub struct RawWord {
    pub text: String,
    pub bbox: BBox,
    pub size: f32,
    pub font: u16,
    pub color: [u8; 3],
}

/// Đoạn thẳng nằm ngang / dọc (đường kẻ bảng, gạch chân), toạ độ hiển thị.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Seg {
    pub fn horizontal(&self) -> bool {
        (self.y0 - self.y1).abs() <= (self.x0 - self.x1).abs()
    }
}

/// Ô tô màu (nền ô bảng, khung tô).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub bbox: BBox,
    pub color: [u8; 3],
}

#[derive(Clone, Debug, Default)]
pub struct RawImage {
    pub bbox: BBox,
    pub data: Option<RgbaImage>,
}

/// Dữ liệu thô của một trang, độc lập với PDFium.
#[derive(Clone, Debug, Default)]
pub struct RawPage {
    pub index: usize,
    pub width: f32,
    pub height: f32,
    pub rotation: u16,
    pub fonts: Vec<FontInfo>,
    pub chars: Vec<RawChar>,
    /// từ đã có sẵn khung (OCR; chữ xoay dọc không dàn theo dòng ngang)
    pub words: Vec<RawWord>,
    /// chữ xoay (không nằm ngang): ghép riêng thành đoạn
    pub rotated: Vec<RawWord>,
    pub segs: Vec<Seg>,
    pub fills: Vec<Fill>,
    pub images: Vec<RawImage>,
    pub raster: Option<RgbaImage>,
    /// ảnh trang để OCR (trang scan chưa có lớp chữ, khi bật OCR)
    pub ocr_image: Option<RgbaImage>,
    /// trang là ảnh scan (không có chữ thật hiện ra, có ảnh phủ phần lớn trang)
    pub scan: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtractOptions {
    /// trích chữ, đường kẻ, khung ảnh
    pub text: bool,
    /// lấy điểm ảnh của ảnh nhúng (DOCX, Markdown)
    pub images: bool,
    /// render trang ở DPI này (xuất ảnh)
    pub render_dpi: Option<f32>,
    /// trang scan chưa có lớp chữ: render ảnh ở DPI này để OCR (8d)
    pub ocr_dpi: Option<f32>,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        ExtractOptions {
            text: true,
            images: false,
            render_dpi: None,
            ocr_dpi: None,
        }
    }
}

/// Góc xoay hiển thị (0/90/180/270) từ ma trận trang → hiển thị.
fn rotation_of(m: &Affine) -> u16 {
    let deg = m.b.atan2(m.a).to_degrees();
    (((deg / 90.0).round() as i32).rem_euclid(4) * 90) as u16
}

fn to_bbox(r: &R) -> BBox {
    BBox::new(r.x0, r.y0, r.x1, r.y1)
}

fn rgb(c: &PdfColor) -> [u8; 3] {
    [c.red(), c.green(), c.blue()]
}

fn font_of(c: &PdfPageTextChar) -> FontInfo {
    let name = c.font_name();
    let (nb, ni) = crate::fontmatch::style_from_name(&name);
    let heavy = matches!(
        c.font_weight(),
        Some(
            PdfFontWeight::Weight600
                | PdfFontWeight::Weight700Bold
                | PdfFontWeight::Weight800
                | PdfFontWeight::Weight900
        )
    ) || matches!(c.font_weight(), Some(PdfFontWeight::Custom(w)) if w >= 600);
    FontInfo {
        bold: nb || heavy || c.font_is_bold_reenforced(),
        italic: ni || c.font_is_italic(),
        serif: c.font_is_serif(),
        fixed: c.font_is_fixed_pitch(),
        name,
    }
}

/// Ký tự (và gợi ý dấu cách) của trang.
fn read_chars(ed: &Editor, page: usize, to_disp: &Affine, raw: &mut RawPage) -> Result<()> {
    let p = ed.doc.pages().get(page as i32)?;
    let text = p.text()?;
    let astray = ed.astray_chars(page, &p, &text);
    let mut pending_space = false;
    // vừa gộp một dấu thanh vẽ rời: chỗ xuống dòng PDFium chèn ngay sau nó là giả
    let mut after_mark = false;
    // chữ xoay: gom theo thứ tự nội dung
    let mut rot: Option<RawWord> = None;
    let mut last_font: Option<(String, u16)> = None;
    for c in text.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        if c.is_generated().unwrap_or(false) {
            if ch == ' ' || !after_mark && matches!(ch, '\r' | '\n') {
                pending_space = true;
            }
            continue;
        }
        // PDFium đánh dấu gạch nối ngắt từ cuối dòng bằng U+0002: trả lại '-' để bước dàn lại
        // dòng ghép đúng từ ("with-" + "in" → "within")
        let ch = if ch == '\u{2}' { '-' } else { ch };
        if matches!(ch, '\r' | '\n' | '\u{0}' | '\u{feff}') {
            pending_space = true;
            continue;
        }
        let Ok(lb) = c.loose_bounds() else { continue };
        let r = R {
            x0: lb.left().value,
            y0: lb.bottom().value,
            x1: lb.right().value,
            y1: lb.top().value,
        };
        if !(r.w() >= 0.0 && r.h() > 0.0) {
            continue;
        }
        let fix = astray.get(&c.index()).copied();
        let bbox = to_bbox(&r.transform(&fix.map_or(*to_disp, |m| m.then(to_disp))));
        after_mark = is_combining_mark(ch)
            && raw.chars.last_mut().is_some_and(|b| {
                let over = b.bbox.x1.min(bbox.x1) - b.bbox.x0.max(bbox.x0);
                let same = (b.bbox.cy() - bbox.cy()).abs() < b.bbox.h() * 0.6;
                match compose(b.c, ch) {
                    Some(one) if over > 0.0 && same => {
                        b.c = one;
                        true
                    }
                    _ => false,
                }
            });
        if after_mark {
            pending_space = false;
            continue;
        }
        let size = c.scaled_font_size().value.max(1.0);
        let name = c.font_name();
        let font = match &last_font {
            Some((n, i)) if *n == name => *i,
            _ => {
                let info = font_of(&c);
                let i = match raw.fonts.iter().position(|f| *f == info) {
                    Some(i) => i,
                    None => {
                        raw.fonts.push(info);
                        raw.fonts.len() - 1
                    }
                } as u16;
                last_font = Some((name, i));
                i
            }
        };
        let color = c.fill_color().map(|c| rgb(&c)).unwrap_or([0, 0, 0]);
        let invisible = matches!(c.render_mode(), Ok(PdfPageTextRenderMode::Invisible));
        // hướng chữ trong không gian hiển thị
        let ang = c.angle_degrees().unwrap_or(0.0).to_radians();
        let (dx, dy) = (
            to_disp.a * ang.cos() + to_disp.c * ang.sin(),
            to_disp.b * ang.cos() + to_disp.d * ang.sin(),
        );
        let horizontal = dx > 0.0 && dy.abs() < dx * 0.2;
        if !horizontal {
            if ch.is_whitespace() {
                pending_space = true;
                continue;
            }
            match &mut rot {
                Some(w)
                    if !pending_space && w.bbox.grow(size).contains_pt(bbox.cx(), bbox.cy()) =>
                {
                    w.text.push(ch);
                    w.bbox = w.bbox.union(&bbox);
                }
                _ => {
                    if let Some(w) = rot.take() {
                        raw.rotated.push(w);
                    }
                    rot = Some(RawWord {
                        text: ch.to_string(),
                        bbox,
                        size,
                        font,
                        color,
                    });
                }
            }
            pending_space = false;
            continue;
        }
        let baseline = c
            .origin()
            .map(|(x, y)| {
                let (x, y) = fix.map_or((x.value, y.value), |m| m.apply(x.value, y.value));
                to_disp.apply(x, y).1
            })
            .unwrap_or(bbox.y1);
        raw.chars.push(RawChar {
            c: ch,
            bbox,
            baseline,
            size,
            font,
            color,
            invisible,
            space_before: pending_space,
        });
        pending_space = false;
    }
    if let Some(w) = rot.take() {
        raw.rotated.push(w);
    }
    Ok(())
}

/// Đường kẻ ngang/dọc và ô tô màu của trang (toạ độ hiển thị).
fn read_graphics(ed: &Editor, page: usize, to_disp: &Affine, raw: &mut RawPage) -> Result<()> {
    ed.walk_page(page, &mut |leaf| {
        let o = leaf.obj;
        let Some(path) = o.as_path_object() else {
            return;
        };
        let Some(b) = leaf.bounds() else { return };
        let ob = to_bbox(&b.transform(to_disp));
        let filled = !matches!(path.fill_mode(), Ok(PdfPathFillMode::None));
        let stroked = path.is_stroked().unwrap_or(false);
        let fill_c = o
            .fill_color()
            .map(|c| (rgb(&c), c.alpha()))
            .unwrap_or(([0, 0, 0], 255));
        let stroke_c = o
            .stroke_color()
            .map(|c| (rgb(&c), c.alpha()))
            .unwrap_or(([0, 0, 0], 255));
        let near_white = |c: [u8; 3]| c.iter().all(|&v| v > 235);
        // ô mảnh tô đặc = đường kẻ
        if filled
            && fill_c.1 > 0
            && !near_white(fill_c.0)
            && (ob.h() <= 2.5 || ob.w() <= 2.5)
            && ob.w().max(ob.h()) > 3.0
        {
            // rất nhiều mẩu nhỏ màu nhạt: đường gióng nét đứt (ô luyện viết), không phải viền bảng
            if fill_c.0.iter().all(|&v| v > 200) && path.segments().len() > 40 {
                return;
            }
            let s = if ob.h() <= ob.w() {
                Seg {
                    x0: ob.x0,
                    y0: ob.cy(),
                    x1: ob.x1,
                    y1: ob.cy(),
                }
            } else {
                Seg {
                    x0: ob.cx(),
                    y0: ob.y0,
                    x1: ob.cx(),
                    y1: ob.y1,
                }
            };
            raw.segs.push(s);
            return;
        }
        if filled && fill_c.1 > 0 && ob.w() > 3.0 && ob.h() > 3.0 && !near_white(fill_c.0) {
            raw.fills.push(Fill {
                bbox: ob,
                color: fill_c.0,
            });
        }
        if !stroked || stroke_c.1 == 0 || near_white(stroke_c.0) {
            return;
        }
        let m = path
            .matrix()
            .map(|m| Affine::new(m.a(), m.b(), m.c(), m.d(), m.e(), m.f()))
            .unwrap_or(Affine::IDENTITY)
            .then(&leaf.outer)
            .then(to_disp);
        let segs = path.segments();
        let mut start: Option<(f32, f32)> = None;
        let mut prev: Option<(f32, f32)> = None;
        let mut add = |a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
            if (dy < 0.8 && dx > 2.0) || (dx < 0.8 && dy > 2.0) {
                raw.segs.push(Seg {
                    x0: a.0.min(b.0),
                    y0: a.1.min(b.1),
                    x1: a.0.max(b.0),
                    y1: a.1.max(b.1),
                });
            }
        };
        for k in 0..segs.len() {
            let Ok(s) = segs.get(k) else { continue };
            let pt = m.apply(s.x().value, s.y().value);
            match s.segment_type() {
                PdfPathSegmentType::MoveTo => start = Some(pt),
                PdfPathSegmentType::LineTo => {
                    if let Some(a) = prev {
                        add(a, pt);
                    }
                }
                _ => {}
            }
            if s.is_close()
                && let Some(st) = start
            {
                add(pt, st);
            }
            prev = Some(pt);
        }
    })
}

/// Ảnh nhúng: điểm ảnh gốc khi ảnh đứng thẳng, ngược lại render riêng đối tượng.
/// `q`: hướng khung chữ (xem `dominant_quadrant`) để xoay ảnh render cho khớp khung.
fn image_data(
    ed: &Editor,
    page: usize,
    index: usize,
    to_disp: &Affine,
    q: usize,
) -> Option<RgbaImage> {
    let p = ed.doc.pages().get(page as i32).ok()?;
    let o = p.objects().get(index).ok()?;
    let im = o.as_image_object()?;
    let frame = ed.object_frame(page, index).ok()?.then(to_disp);
    let upright = frame.a > 0.0 && frame.d < 0.0 && frame.b.abs() < 1e-3 && frame.c.abs() < 1e-3;
    let img = if upright {
        im.get_raw_image().ok().map(|d| d.to_rgba8())
    } else {
        None
    };
    let img = match img {
        Some(i) => i,
        None => {
            let i = ed.render_object(page, index, Some(MAX_IMAGE_PX)).ok()?.0;
            match q {
                1 => image::imageops::rotate270(&i),
                2 => image::imageops::rotate180(&i),
                3 => image::imageops::rotate90(&i),
                _ => i,
            }
        }
    };
    let long = img.width().max(img.height());
    Some(if long > MAX_IMAGE_PX {
        let k = MAX_IMAGE_PX as f32 / long as f32;
        image::imageops::resize(
            &img,
            ((img.width() as f32 * k) as u32).max(1),
            ((img.height() as f32 * k) as u32).max(1),
            image::imageops::FilterType::Triangle,
        )
    } else {
        img
    })
}

/// Ảnh nằm trong form lồng nhau: cắt từ ảnh render của trang, đúng như người xem thấy (kể cả phần
/// bị form cắt xén).
fn nested_images(
    ed: &Editor,
    page: usize,
    to_disp: &Affine,
    frame: &Affine,
    q: usize,
    pixels: bool,
    raw: &mut RawPage,
) -> Result<()> {
    let mut found: Vec<BBox> = ed
        .nested_images(page)?
        .iter()
        .map(|r| to_bbox(&r.transform(to_disp)))
        .collect();
    // ảnh nhỏ nằm trọn trong ảnh lớn đã có sẵn trong phần cắt của ảnh lớn
    found.sort_by(|a, b| b.area().total_cmp(&a.area()));
    let g = ed.geom(page)?;
    let area = g.disp_w * g.disp_h;
    let mut kept: Vec<BBox> = vec![];
    let mut full: Option<RgbaImage> = None;
    for b in found {
        let b = BBox::new(
            b.x0.max(0.0),
            b.y0.max(0.0),
            b.x1.min(g.disp_w),
            b.y1.min(g.disp_h),
        );
        if b.x1 - b.x0 < 4.0
            || b.y1 - b.y0 < 4.0
            || kept.iter().any(|k| {
                b.x0 >= k.x0 - 1.0 && b.x1 <= k.x1 + 1.0 && b.y0 >= k.y0 - 1.0 && b.y1 <= k.y1 + 1.0
            })
        {
            continue;
        }
        let cover = b.area() >= area * 0.9;
        let mut data = None;
        if pixels && !cover && kept.len() < MAX_IMAGES {
            if full.is_none() {
                let k = (200.0f32 / 72.0).min(MAX_RENDER_PX / g.disp_w.max(g.disp_h).max(1.0));
                full = Some(ed.render(page, (g.disp_w * k).round().max(16.0) as u32)?);
            }
            data = full.as_ref().map(|f| {
                let k = f.width() as f32 / g.disp_w;
                let at = |v: f32| (v * k).round().max(0.0) as u32;
                let c = image::imageops::crop_imm(
                    f,
                    at(b.x0),
                    at(b.y0),
                    at(b.w()).max(1),
                    at(b.h()).max(1),
                )
                .to_image();
                match q {
                    1 => image::imageops::rotate270(&c),
                    2 => image::imageops::rotate180(&c),
                    3 => image::imageops::rotate90(&c),
                    _ => c,
                }
            });
        }
        if !cover {
            kept.push(b);
        }
        let r = R {
            x0: b.x0,
            y0: b.y0,
            x1: b.x1,
            y1: b.y1,
        };
        raw.images.push(RawImage {
            bbox: to_bbox(&r.transform(frame)),
            data,
        });
    }
    Ok(())
}

/// Hướng chữ chủ đạo của trang trong không gian hiển thị: 0 = ngang trái→phải, 1 = trên→dưới,
/// 2 = ngược, 3 = dưới→trên (trang có /Rotate mà nội dung vẫn đứng dọc so với người đọc).
fn dominant_quadrant(ed: &Editor, page: usize, to_disp: &Affine) -> Result<usize> {
    let p = ed.doc.pages().get(page as i32)?;
    let text = p.text()?;
    let mut n = [0usize; 4];
    for c in text.chars().iter() {
        if c.unicode_char().is_none_or(|ch| ch.is_whitespace()) || c.is_generated().unwrap_or(false)
        {
            continue;
        }
        let ang = c.angle_degrees().unwrap_or(0.0).to_radians();
        let (dx, dy) = (
            to_disp.a * ang.cos() + to_disp.c * ang.sin(),
            to_disp.b * ang.cos() + to_disp.d * ang.sin(),
        );
        let q = if dx.abs() >= dy.abs() {
            if dx >= 0.0 { 0 } else { 2 }
        } else if dy > 0.0 {
            1
        } else {
            3
        };
        n[q] += 1;
    }
    let total: usize = n.iter().sum();
    let (q, best) = n
        .iter()
        .enumerate()
        .max_by_key(|(_, v)| **v)
        .map(|(q, v)| (q, *v))
        .unwrap_or((0, 0));
    Ok(if q != 0 && best * 10 > total * 6 {
        q
    } else {
        0
    })
}

/// Khung hiển thị → khung "chữ nằm ngang" cho hướng `q`, kèm kích thước mới.
fn upright_frame(q: usize, w: f32, h: f32) -> (Affine, f32, f32) {
    match q {
        1 => (Affine::new(0.0, -1.0, 1.0, 0.0, 0.0, w), h, w),
        2 => (Affine::new(-1.0, 0.0, 0.0, -1.0, w, h), w, h),
        3 => (Affine::new(0.0, 1.0, -1.0, 0.0, h, 0.0), h, w),
        _ => (Affine::IDENTITY, w, h),
    }
}

/// Trích thô trang `page`. Chạy trên luồng giữ tài liệu PDFium.
/// Với chữ (`opt.text`), toạ độ nằm trong khung mà chữ chủ đạo nằm ngang: trang xoay /Rotate
/// nhưng nội dung đứng dọc vẫn dàn được thành đoạn văn đọc xuôi.
pub fn extract_page(ed: &Editor, page: usize, opt: &ExtractOptions) -> Result<RawPage> {
    let g = ed.geom(page)?;
    let mut raw = RawPage {
        index: page,
        width: g.disp_w,
        height: g.disp_h,
        rotation: rotation_of(&g.to_disp),
        ..Default::default()
    };
    if opt.text {
        let q = dominant_quadrant(ed, page, &g.to_disp)?;
        let (frame, w, h) = upright_frame(q, g.disp_w, g.disp_h);
        let to = g.to_disp.then(&frame);
        (raw.width, raw.height) = (w, h);
        read_chars(ed, page, &to, &mut raw)?;
        read_graphics(ed, page, &to, &mut raw)?;
        let mut n_data = 0;
        for o in ed.objects(page)? {
            if o.kind != ObjKind::Image {
                continue;
            }
            let bbox = to_bbox(&o.bounds.transform(&to));
            if bbox.w() < 4.0 || bbox.h() < 4.0 {
                continue;
            }
            let data = if opt.images
                && n_data < MAX_IMAGES
                && bbox.area() < raw.width * raw.height * 0.9
            {
                n_data += 1;
                image_data(ed, page, o.index, &to, q)
            } else {
                None
            };
            raw.images.push(RawImage { bbox, data });
        }
        nested_images(ed, page, &g.to_disp, &frame, q, opt.images, &mut raw)?;
        let visible_text = raw
            .chars
            .iter()
            .any(|c| !c.invisible && !c.c.is_whitespace());
        let area = raw.width * raw.height;
        raw.scan = !visible_text && raw.images.iter().any(|i| i.bbox.area() > area * 0.4);
        if raw.scan
            && raw.chars.iter().all(|c| c.c.is_whitespace())
            && let Some(dpi) = opt.ocr_dpi
        {
            raw.ocr_image = Some(ed.ocr_image(page, dpi)?);
        }
    }
    if let Some(dpi) = opt.render_dpi {
        let k = (dpi.max(1.0) / 72.0).min(MAX_RENDER_PX / g.disp_w.max(g.disp_h).max(1.0));
        let w = (g.disp_w * k).round().max(16.0) as u32;
        raw.raster = Some(ed.render(page, w)?);
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::super::testpdf as t;
    use super::*;

    #[test]
    fn rotation_from_matrix() {
        assert_eq!(
            rotation_of(&Affine::new(1.0, 0.0, 0.0, -1.0, 0.0, 800.0)),
            0
        );
        assert_eq!(rotation_of(&Affine::new(0.0, 1.0, 1.0, 0.0, 0.0, 0.0)), 90);
        assert_eq!(
            rotation_of(&Affine::new(-1.0, 0.0, 0.0, 1.0, 600.0, 0.0)),
            180
        );
        assert_eq!(
            rotation_of(&Affine::new(0.0, -1.0, -1.0, 0.0, 800.0, 600.0)),
            270
        );
    }

    #[test]
    fn chu_va_duong_ke_trong_form_long_nhau() {
        let Some(ed) = crate::engine::nested::tests::sample() else {
            return;
        };
        let raw = extract_page(&ed, 0, &ExtractOptions::default()).expect("trích");
        let s: String = raw.chars.iter().map(|c| c.c).collect();
        assert_eq!(s.matches("Shared").count(), 2, "{s}");
        // hình chữ nhật 100,400 rộng 200 cao 50 trong form co 0,5 và lật trục y
        assert_eq!(raw.segs.len(), 4, "{:?}", raw.segs);
        assert!(raw.segs.iter().any(|s| s.horizontal()
            && (s.y0 - 200.0).abs() < 0.5
            && (s.x0 - 50.0).abs() < 0.5
            && (s.x1 - 150.0).abs() < 0.5));
    }

    #[test]
    fn chars_fonts_and_graphics_from_real_pdf() {
        let Some(mut ed) = t::editor(1) else { return };
        t::text(&mut ed, 0, 72.0, 100.0, 12.0, "Hello World");
        t::bold(&mut ed, 0, 72.0, 130.0, 16.0, "Title");
        t::line(&mut ed, 0, 72.0, 200.0, 300.0, 200.0);
        t::rect(&mut ed, 0, 72.0, 220.0, 172.0, 260.0);
        t::fill(&mut ed, 0, 72.0, 300.0, 300.0, 301.0);
        let raw = extract_page(&ed, 0, &ExtractOptions::default()).expect("trích");
        let s: String = raw.chars.iter().map(|c| c.c).collect();
        assert_eq!(s.replace(' ', ""), "HelloWorldTitle");
        let h = &raw.chars[0];
        assert!((h.size - 12.0).abs() < 0.5, "{}", h.size);
        assert!(h.bbox.y0 > 90.0 && h.bbox.y1 < 115.0, "{:?}", h.bbox);
        assert!(h.baseline > h.bbox.y0 && h.baseline <= h.bbox.y1 + 0.5);
        let title = raw.chars.iter().find(|c| c.c == 'T').expect("T");
        assert!(raw.fonts[title.font as usize].bold);
        assert!(!raw.fonts[h.font as usize].bold);
        // 1 đường + 4 cạnh ô + 1 ô mảnh tô
        assert_eq!(raw.segs.len(), 6, "{:?}", raw.segs);
        assert!(
            raw.segs.iter().any(|s| s.horizontal()
                && (s.y0 - 200.0).abs() < 0.5
                && (s.x1 - 300.0).abs() < 0.5)
        );
        assert!(
            raw.segs
                .iter()
                .any(|s| !s.horizontal() && (s.x0 - 172.0).abs() < 0.5)
        );
        assert!(!raw.scan);
    }
}
