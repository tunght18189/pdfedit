//! Render một phần trang PDF ở độ phân giải máy in, từng dải một để không tốn bộ nhớ.

use super::{Content, Placed};
use crate::engine::Doc;
use anyhow::{Result, anyhow};
use pdfium_render::prelude::*;
use pdfium_render::raw::*;

/// Trang PDFium đang mở để render nhiều dải liên tiếp.
pub struct RawPage<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    pub(super) page: FPDF_PAGE,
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

    pub(super) fn flags(gray: bool) -> i32 {
        let mut f = FPDF_ANNOT | FPDF_PRINTING;
        if gray {
            f |= FPDF_GRAYSCALE;
        }
        f as i32
    }

    pub fn render(&self, v: &View) -> Result<Band> {
        if v.w <= 0 || v.h <= 0 {
            return Err(anyhow!("Vùng in rỗng"));
        }
        let stride = (v.w as usize * 3).next_multiple_of(4);
        let mut data = vec![255u8; stride * v.h as usize];
        unsafe {
            let bmp = self.b.FPDFBitmap_CreateEx(
                v.w,
                v.h,
                FPDFBitmap_BGR as i32,
                data.as_mut_ptr() as *mut _,
                stride as i32,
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
                Self::flags(v.gray),
            );
            self.b.FPDFBitmap_Destroy(bmp);
        }
        Ok(Band {
            w: v.w,
            h: v.h,
            stride,
            data,
        })
    }
}

/// Render nhỏ cho xem trước (nội dung chưa xoay), khớp với cách in thật.
pub fn preview(
    ed: &crate::engine::Editor,
    page: usize,
    w: u32,
    h: u32,
    content: Content,
    gray: bool,
) -> Result<image::RgbaImage> {
    let v = View {
        full: (w as i32, h as i32),
        x: 0,
        y: 0,
        w: w as i32,
        h: h as i32,
        turn: 0,
        gray,
    };
    let band = if content == Content::DocOnly {
        // xoá chú thích trên bản sao một trang, không đụng tài liệu đang mở
        let bytes = ed.pages_to_bytes(&[page])?;
        let copy = ed.pdfium.load_pdf_from_byte_vec(bytes, None)?;
        let p = RawPage::open(&copy, 0)?;
        p.strip_markups();
        p.render(&v)?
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
