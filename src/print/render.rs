//! Render một phần trang PDF ở độ phân giải máy in, từng dải một để không tốn bộ nhớ.

use super::{Content, Look, Placed};
use crate::engine::Doc;
use anyhow::{Result, anyhow};
use pdfium_render::prelude::*;
use pdfium_render::raw::*;

/// Trang PDFium đang mở để render nhiều dải liên tiếp.
pub struct RawPage<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    page: FPDF_PAGE,
}

impl Drop for RawPage<'_> {
    fn drop(&mut self) {
        unsafe { self.b.FPDF_ClosePage(self.page) }
    }
}

/// Ảnh BGR 24 bit, mỗi hàng `stride` byte (chia hết cho 4 như DIB của Windows yêu cầu).
pub struct Band {
    pub w: i32,
    pub h: i32,
    pub stride: usize,
    pub data: Vec<u8>,
}

impl Band {
    pub fn is_white(&self) -> bool {
        self.data
            .chunks(self.stride)
            .all(|r| r[..self.w as usize * 3].iter().all(|&b| b == 255))
    }
}

/// Vùng cần render: trang phóng thành `full` pixel, lấy hình chữ nhật (x, y, w, h).
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub full: (i32, i32),
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// số lần xoay 90° theo chiều kim đồng hồ
    pub turn: u8,
    pub gray: bool,
}

pub(super) fn flags(gray: bool) -> i32 {
    let mut f = FPDF_ANNOT | FPDF_PRINTING;
    if gray {
        f |= FPDF_GRAYSCALE;
    }
    f as i32
}

impl<'a> RawPage<'a> {
    pub fn open(doc: &'a Doc, page: usize) -> Result<Self> {
        let b = doc.raw_bindings();
        let p = unsafe { b.FPDF_LoadPage(doc.raw_handle(), page as i32) };
        if p.is_null() {
            return Err(anyhow!("Không mở được trang {}", page + 1));
        }
        Ok(RawPage { b, page: p })
    }

    /// Xoá chú thích khỏi trang, giữ trường biểu mẫu / chữ ký số. CHỈ dùng trên bản sao để in.
    pub fn strip_markups(&self) {
        unsafe {
            for i in (0..self.b.FPDFPage_GetAnnotCount(self.page)).rev() {
                let a = self.b.FPDFPage_GetAnnot(self.page, i);
                if a.is_null() {
                    continue;
                }
                let keep = self.b.FPDFAnnot_GetSubtype(a) == FPDF_ANNOT_WIDGET as i32;
                self.b.FPDFPage_CloseAnnot(a);
                if !keep {
                    self.b.FPDFPage_RemoveAnnot(self.page, i);
                }
            }
        }
    }

    /// Bỏ nội dung trang khỏi bộ nhớ (không ghi vào tài liệu), để chỉ còn chú thích.
    fn drop_content(&self) {
        unsafe {
            for i in (0..self.b.FPDFPage_CountObjects(self.page)).rev() {
                let o = self.b.FPDFPage_GetObject(self.page, i);
                if !o.is_null() && self.b.FPDFPage_RemoveObject(self.page, o) != 0 {
                    self.b.FPDFPageObj_Destroy(o);
                }
            }
        }
    }

    /// Ẩn / hiện chú thích bằng cờ. `flags` = cờ gốc; `show(là trường biểu mẫu)`.
    fn show_annots(&self, flags: &[i32], show: impl Fn(bool) -> bool) {
        unsafe {
            for (i, &f) in flags.iter().enumerate() {
                let a = self.b.FPDFPage_GetAnnot(self.page, i as i32);
                if a.is_null() {
                    continue;
                }
                let widget = self.b.FPDFAnnot_GetSubtype(a) == FPDF_ANNOT_WIDGET as i32;
                let f = if show(widget) {
                    f
                } else {
                    f | FPDF_ANNOT_FLAG_HIDDEN as i32
                };
                self.b.FPDFAnnot_SetFlags(a, f);
                self.b.FPDFPage_CloseAnnot(a);
            }
        }
    }

    fn has_highlight(&self) -> bool {
        unsafe {
            (0..self.b.FPDFPage_GetAnnotCount(self.page)).any(|i| {
                let a = self.b.FPDFPage_GetAnnot(self.page, i);
                if a.is_null() {
                    return false;
                }
                let hit = self.b.FPDFAnnot_GetSubtype(a) == FPDF_ANNOT_HIGHLIGHT as i32;
                self.b.FPDFPage_CloseAnnot(a);
                hit
            })
        }
    }

    fn annot_flags(&self) -> Vec<i32> {
        unsafe {
            (0..self.b.FPDFPage_GetAnnotCount(self.page))
                .map(|i| {
                    let a = self.b.FPDFPage_GetAnnot(self.page, i);
                    if a.is_null() {
                        return 0;
                    }
                    let f = self.b.FPDFAnnot_GetFlags(a);
                    self.b.FPDFPage_CloseAnnot(a);
                    f
                })
                .collect()
        }
    }

    pub fn render(&self, v: &View) -> Result<Band> {
        if v.w <= 0 || v.h <= 0 {
            return Err(anyhow!("Vùng in rỗng"));
        }
        let stride = (v.w as usize * 3).next_multiple_of(4);
        let mut band = Band {
            w: v.w,
            h: v.h,
            stride,
            data: vec![255u8; stride * v.h as usize],
        };
        self.render_over(v, &mut band)?;
        Ok(band)
    }

    /// Vẽ đè lên ảnh đã có.
    fn render_over(&self, v: &View, band: &mut Band) -> Result<()> {
        unsafe {
            let bmp = self.b.FPDFBitmap_CreateEx(
                v.w,
                v.h,
                FPDFBitmap_BGR as i32,
                band.data.as_mut_ptr() as *mut _,
                band.stride as i32,
            );
            if bmp.is_null() {
                return Err(anyhow!("Không tạo được ảnh {}×{}", v.w, v.h));
            }
            self.b.FPDF_RenderPageBitmap(
                bmp,
                self.page,
                -v.x,
                -v.y,
                v.full.0,
                v.full.1,
                v.turn as i32,
                flags(v.gray),
            );
            self.b.FPDFBitmap_Destroy(bmp);
        }
        Ok(())
    }
}

/// Trang đã chuẩn bị theo `Look`. CHỈ dùng trên bản sao để in: có thể sửa chú thích của tài liệu.
pub struct Art<'a> {
    page: RawPage<'a>,
    /// làm mờ: trang chỉ còn chú thích, cờ gốc của chú thích, và tỉ lệ mờ
    over: Option<(RawPage<'a>, Vec<i32>, u8)>,
}

impl<'a> Art<'a> {
    pub fn open(doc: &'a Doc, page: usize, look: &Look) -> Result<Self> {
        let p = RawPage::open(doc, page)?;
        let mut over = None;
        match look.content {
            Content::All if look.dim > 0 => {
                let o = RawPage::open(doc, page)?;
                o.drop_content();
                let flags = o.annot_flags();
                over = Some((o, flags, look.dim));
            }
            Content::All => {}
            Content::DocOnly => p.strip_markups(),
            Content::MarkupsOnly => {
                p.drop_content();
                p.show_annots(&p.annot_flags(), |widget| !widget);
            }
        }
        Ok(Art { page: p, over })
    }

    /// Trang phải in như ảnh vì GDI không vẽ được đúng ở dạng vector.
    pub fn needs_image(&self) -> bool {
        // tô sáng hoà màu kiểu nhân: GDI làm bằng phép ROP mà máy in PostScript thường bỏ qua,
        // khi đó mảng màu sẽ che mất chữ
        self.over.is_some()
            || self.page.has_highlight()
            || unsafe { self.page.b.FPDFPage_HasTransparency(self.page.page) != 0 }
    }

    pub(super) fn raw(&self) -> FPDF_PAGE {
        self.page.page
    }

    pub fn render(&self, v: &View) -> Result<Band> {
        let Some((over, flags, dim)) = &self.over else {
            return self.page.render(v);
        };
        // hai lần mở trang dùng chung danh sách chú thích nên ẩn / hiện bằng cờ giữa hai lượt vẽ
        over.show_annots(flags, |widget| widget);
        let mut band = self.page.render(v)?;
        let keep = 100 - *dim as u32;
        for c in &mut band.data {
            *c = 255 - ((255 - *c as u32) * keep / 100) as u8;
        }
        over.show_annots(flags, |widget| !widget);
        over.render_over(v, &mut band)?;
        over.show_annots(flags, |_| true);
        Ok(band)
    }
}

/// Trộn chữ chìm vào ảnh. `mask`: ảnh cùng cỡ, chữ đen trên nền trắng.
pub fn blend_mask(band: &mut Band, mask: &[u8], color: [u8; 3], opacity: f32) {
    let bgr = [color[2], color[1], color[0]];
    let k = (opacity.clamp(0.0, 100.0) * 2.56) as i32;
    for (row, m) in band
        .data
        .chunks_mut(band.stride)
        .zip(mask.chunks(band.stride))
    {
        for x in 0..band.w as usize {
            let a = (255 - m[x * 3] as i32) * k / 255;
            if a > 0 {
                for c in 0..3 {
                    let v = row[x * 3 + c] as i32;
                    row[x * 3 + c] = (v + (bgr[c] as i32 - v) * a / 256) as u8;
                }
            }
        }
    }
}

/// Render nhỏ cho xem trước (nội dung chưa xoay), khớp với cách in thật.
pub fn preview(
    ed: &crate::engine::Editor,
    page: usize,
    w: u32,
    h: u32,
    look: &Look,
) -> Result<image::RgbaImage> {
    let v = View {
        full: (w as i32, h as i32),
        x: 0,
        y: 0,
        w: w as i32,
        h: h as i32,
        turn: 0,
        gray: look.gray,
    };
    let band = if look.content != Content::All || look.dim > 0 {
        // làm trên bản sao một trang, không đụng tài liệu đang mở
        let bytes = ed.pages_to_bytes(&[page])?;
        let copy = ed.pdfium.load_pdf_from_byte_vec(bytes, None)?;
        Art::open(&copy, 0, look)?.render(&v)?
    } else {
        RawPage::open(&ed.doc, page)?.render(&v)?
    };
    let mut img = image::RgbaImage::new(w, h);
    for (y, row) in band.data.chunks(band.stride).enumerate() {
        for x in 0..w as usize {
            let c = &row[x * 3..x * 3 + 3];
            img.put_pixel(x as u32, y as u32, image::Rgba([c[2], c[1], c[0], 255]));
        }
    }
    Ok(img)
}

/// Phần của trang nằm trong vùng in được, tính theo pixel render ở `dpi`:
/// (kích thước cả trang, x0, y0, x1, y1) với gốc là góc trên-trái của trang.
pub fn visible_px(p: &Placed, a: &super::Area, dpi: f32) -> Option<((i32, i32), [i32; 4])> {
    let k = dpi / 72.0;
    let mut r = [a.left, a.top, a.w - a.right, a.h - a.bottom];
    if let Some(c) = p.clip {
        r = [
            r[0].max(c[0]),
            r[1].max(c[1]),
            r[2].min(c[2]),
            r[3].min(c[3]),
        ];
    }
    let full = ((p.w * k).round() as i32, (p.h * k).round() as i32);
    let x0 = (((r[0] - p.x) * k).floor() as i32).max(0);
    let y0 = (((r[1] - p.y) * k).floor() as i32).max(0);
    let x1 = (((r[2] - p.x) * k).ceil() as i32).min(full.0);
    let y1 = (((r[3] - p.y) * k).ceil() as i32).min(full.1);
    (x1 > x0 && y1 > y0).then_some((full, [x0, y0, x1, y1]))
}

/// Chiều cao mỗi dải để một dải không quá khoảng 48 MB.
pub fn band_rows(width: i32) -> i32 {
    ((48 << 20) / (width.max(1) as i64 * 3)).clamp(16, 1 << 14) as i32
}
