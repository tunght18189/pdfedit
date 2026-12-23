//! Máy in Windows qua GDI: liệt kê, hỏi khả năng, hộp thoại của driver, và in.
//! Chỉ được gọi trong tiến trình con (`worker`): mọi hàm ở đây có thể chặn lâu vì máy in mạng.

use super::plan::{Align, Mark, Watermark, visible_box};
use super::render::{Art, Band, View, band_rows, blend_mask, visible_px};
use super::{Area, Device, Duplex, Job, Look, MM, Paper, PrinterInfo, Props, plan};
use crate::engine::Doc;
use anyhow::{Result, anyhow, bail};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::Printing::*;
use windows_sys::Win32::Storage::Xps::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

const IDOK: i32 = 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

fn os_err(what: &str) -> anyhow::Error {
    anyhow!("{what}: {}", std::io::Error::last_os_error())
}

/// Vùng nhớ căn 8 byte cho struct Win32 có phần dữ liệu nối đuôi.
struct Buf(Vec<u64>);
impl Buf {
    fn new(bytes: usize) -> Self {
        Buf(vec![0; bytes.div_ceil(8).max(1)])
    }
    fn ptr<T>(&mut self) -> *mut T {
        self.0.as_mut_ptr() as *mut T
    }
}

/// (máy in mặc định, danh sách tên)
pub fn list() -> Result<(Option<String>, Vec<String>)> {
    unsafe {
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let (mut need, mut n) = (0u32, 0u32);
        // mức 4: đọc từ registry, không hỏi từng máy in mạng
        EnumPrintersW(flags, null(), 4, null_mut(), 0, &mut need, &mut n);
        let mut names = vec![];
        if need > 0 {
            let mut buf = Buf::new(need as usize);
            if EnumPrintersW(flags, null(), 4, buf.ptr(), need, &mut need, &mut n) == 0 {
                return Err(os_err("Không liệt kê được máy in"));
            }
            let p: *const PRINTER_INFO_4W = buf.ptr();
            for i in 0..n as usize {
                names.push(from_pwstr((*p.add(i)).pPrinterName));
            }
        }
        names.sort_by_key(|s| s.to_lowercase());
        let mut len = 0u32;
        GetDefaultPrinterW(null_mut(), &mut len);
        let mut d = vec![0u16; len as usize + 1];
        let def = (len > 0 && GetDefaultPrinterW(d.as_mut_ptr(), &mut len) != 0)
            .then(|| from_wide(&d))
            .filter(|s| !s.is_empty());
        Ok((def, names))
    }
}

struct Printer {
    h: PRINTER_HANDLE,
    name: Vec<u16>,
}

impl Drop for Printer {
    fn drop(&mut self) {
        unsafe {
            ClosePrinter(self.h);
        }
    }
}

impl Printer {
    fn open(name: &str) -> Result<Self> {
        let w = wide(name);
        let mut h = PRINTER_HANDLE::default();
        if unsafe { OpenPrinterW(w.as_ptr(), &mut h, null()) } == 0 {
            return Err(os_err(&format!("Không mở được máy in \"{name}\"")));
        }
        Ok(Printer { h, name: w })
    }

    /// DEVMODE hợp lệ của driver, đã trộn các lựa chọn trong `d`.
    fn devmode(&self, d: &Device) -> Result<DevMode> {
        unsafe {
            let need = DocumentPropertiesW(
                null_mut(),
                self.h,
                self.name.as_ptr(),
                null_mut(),
                null(),
                0,
            );
            if need <= 0 {
                return Err(os_err("Driver máy in không trả về cấu hình"));
            }
            let mut dm = DevMode {
                buf: Buf::new(need as usize),
                len: need as usize,
            };
            let r = DocumentPropertiesW(
                null_mut(),
                self.h,
                self.name.as_ptr(),
                dm.ptr(),
                null(),
                DM_OUT_BUFFER,
            );
            if r != IDOK {
                return Err(os_err("Driver máy in không trả về cấu hình"));
            }
            if let Some(saved) = &d.devmode {
                dm.load(saved);
            }
            let m = &mut *dm.ptr();
            if let Some(p) = d.paper {
                m.Anonymous1.Anonymous1.dmPaperSize = p;
                m.dmFields |= DM_PAPERSIZE;
                m.dmFields &= !(DM_PAPERLENGTH | DM_PAPERWIDTH);
            }
            if let Some(b) = d.bin {
                m.Anonymous1.Anonymous1.dmDefaultSource = b;
                m.dmFields |= DM_DEFAULTSOURCE;
            }
            m.dmDuplex = match d.duplex {
                Duplex::Off | Duplex::Manual => DMDUP_SIMPLEX,
                Duplex::LongEdge => DMDUP_VERTICAL,
                Duplex::ShortEdge => DMDUP_HORIZONTAL,
            };
            m.dmColor = if d.gray {
                DMCOLOR_MONOCHROME
            } else {
                DMCOLOR_COLOR
            };
            m.dmFields |= DM_DUPLEX | DM_COLOR;
            // app tự tính tỉ lệ và số bản
            m.Anonymous1.Anonymous1.dmScale = 100;
            m.Anonymous1.Anonymous1.dmCopies = 1;
            self.merge(&mut dm)?;
            Ok(dm)
        }
    }

    /// Cho driver đồng bộ phần riêng của nó với các trường công khai vừa đổi.
    fn merge(&self, dm: &mut DevMode) -> Result<()> {
        let r = unsafe {
            DocumentPropertiesW(
                null_mut(),
                self.h,
                self.name.as_ptr(),
                dm.ptr(),
                dm.ptr(),
                DM_IN_BUFFER | DM_OUT_BUFFER,
            )
        };
        if r != IDOK {
            return Err(os_err("Driver máy in từ chối cấu hình"));
        }
        Ok(())
    }

    fn set_landscape(&self, dm: &mut DevMode, on: bool) -> Result<()> {
        let v = if on {
            DMORIENT_LANDSCAPE
        } else {
            DMORIENT_PORTRAIT
        };
        unsafe {
            let m = &mut *dm.ptr();
            m.Anonymous1.Anonymous1.dmOrientation = v as i16;
            m.dmFields |= DM_ORIENTATION;
        }
        self.merge(dm)
    }

    fn cap(&self, what: u16, out: *mut u16, dm: *const DEVMODEW) -> i32 {
        unsafe { DeviceCapabilitiesW(self.name.as_ptr(), null(), what, out, dm) }
    }

    /// Cặp (mã, tên) cho khổ giấy / khay giấy.
    fn named(&self, ids: u16, names: u16, width: usize) -> Vec<(i16, String)> {
        let n = self.cap(ids, null_mut(), null());
        if n <= 0 || self.cap(names, null_mut(), null()) != n {
            return vec![];
        }
        // dư chỗ phòng khi driver đổi số lượng giữa hai lần gọi
        let cap = n as usize + 64;
        let mut i = vec![0u16; cap];
        let mut s = vec![0u16; cap * width];
        let got = self
            .cap(ids, i.as_mut_ptr(), null())
            .min(self.cap(names, s.as_mut_ptr(), null()))
            .clamp(0, n) as usize;
        (0..got)
            .map(|k| (i[k] as i16, from_wide(&s[k * width..(k + 1) * width])))
            .filter(|(_, s)| !s.trim().is_empty())
            .collect()
    }

    /// Kích thước (point) của các khổ giấy; bỏ khổ nằm ngang vì app tự xoay giấy.
    fn sizes(&self) -> Vec<(i16, f32, f32)> {
        let n = self.cap(DC_PAPERS, null_mut(), null());
        if n <= 0 || self.cap(DC_PAPERSIZE, null_mut(), null()) != n {
            return vec![];
        }
        let cap = n as usize + 64;
        let mut ids = vec![0u16; cap];
        let mut pt = vec![POINT { x: 0, y: 0 }; cap];
        let got = self
            .cap(DC_PAPERS, ids.as_mut_ptr(), null())
            .min(self.cap(DC_PAPERSIZE, pt.as_mut_ptr() as *mut u16, null()))
            .clamp(0, n) as usize;
        // đơn vị 0,1 mm
        let k = MM / 10.0;
        (0..got)
            .filter(|&i| pt[i].x >= 500 && pt[i].x <= pt[i].y)
            .map(|i| (ids[i] as i16, pt[i].x as f32 * k, pt[i].y as f32 * k))
            .collect()
    }

    /// Số đo giấy ở hai hướng.
    fn metrics(&self, dm: &mut DevMode) -> Result<Paper> {
        let mut area = |landscape: bool| -> Result<Area> {
            self.set_landscape(dm, landscape)?;
            let h = unsafe { CreateICW(null(), self.name.as_ptr(), null(), dm.ptr()) };
            if h.is_null() {
                return Err(os_err("Không đọc được số đo giấy của máy in"));
            }
            let a = Dc(h).area();
            if a.w < 10.0 * MM || a.h < 10.0 * MM {
                bail!("Máy in báo khổ giấy không hợp lệ");
            }
            Ok(a)
        };
        Ok(Paper {
            portrait: area(false)?,
            landscape: area(true)?,
        })
    }

    fn status(&self) -> (u32, bool) {
        unsafe {
            let mut need = 0;
            GetPrinterW(self.h, 2, null_mut(), 0, &mut need);
            if need == 0 {
                return (0, false);
            }
            let mut b = Buf::new(need as usize);
            if GetPrinterW(self.h, 2, b.ptr(), need, &mut need) == 0 {
                return (0, false);
            }
            let p: *const PRINTER_INFO_2W = b.ptr();
            (
                (*p).Status,
                (*p).Attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0,
            )
        }
    }
}

struct DevMode {
    buf: Buf,
    len: usize,
}

impl DevMode {
    fn ptr(&mut self) -> *mut DEVMODEW {
        self.buf.ptr()
    }

    fn bytes(&mut self) -> Vec<u8> {
        let n = self.len;
        unsafe { std::slice::from_raw_parts(self.ptr() as *const u8, n) }.to_vec()
    }

    /// Dùng lại DEVMODE của phiên này nếu còn hợp với driver hiện tại.
    fn load(&mut self, saved: &[u8]) {
        if saved.len() != self.len {
            return;
        }
        let mut b = Buf::new(saved.len());
        unsafe {
            std::ptr::copy_nonoverlapping(saved.as_ptr(), b.ptr::<u8>(), saved.len());
            let (new, cur) = (&*b.ptr::<DEVMODEW>(), &*self.ptr());
            if new.dmSize != cur.dmSize
                || new.dmDriverExtra != cur.dmDriverExtra
                || new.dmDriverVersion != cur.dmDriverVersion
            {
                return;
            }
        }
        self.buf = b;
    }
}

struct Dc(HDC);
impl Drop for Dc {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.0);
        }
    }
}

impl Dc {
    fn caps(&self, i: u32) -> f32 {
        unsafe { GetDeviceCaps(self.0, i as i32) as f32 }
    }

    fn area(&self) -> Area {
        let kx = 72.0 / self.caps(LOGPIXELSX).max(1.0);
        let ky = 72.0 / self.caps(LOGPIXELSY).max(1.0);
        let (w, h) = (
            self.caps(PHYSICALWIDTH) * kx,
            self.caps(PHYSICALHEIGHT) * ky,
        );
        let (left, top) = (
            self.caps(PHYSICALOFFSETX) * kx,
            self.caps(PHYSICALOFFSETY) * ky,
        );
        Area {
            w,
            h,
            left,
            top,
            right: (w - left - self.caps(HORZRES) * kx).max(0.0),
            bottom: (h - top - self.caps(VERTRES) * ky).max(0.0),
        }
    }
}

/// `more`: các mã khổ giấy cần thêm số đo (tự chọn khổ theo trang).
pub fn info(d: &Device, more: &[i16]) -> Result<PrinterInfo> {
    let p = Printer::open(&d.printer)?;
    let mut dm = p.devmode(d)?;
    let metrics = p.metrics(&mut dm)?;
    // khổ nào driver từ chối thì bỏ: trang đó dùng khổ chung
    let extra = more
        .iter()
        .filter_map(|&id| {
            let mut dm = p.devmode(&d.with_paper(Some(id))).ok()?;
            Some((id, p.metrics(&mut dm).ok()?))
        })
        .collect();
    let (status, offline) = p.status();
    let paper = unsafe { (*dm.ptr()).Anonymous1.Anonymous1.dmPaperSize };
    let mut papers = p.named(DC_PAPERS, DC_PAPERNAMES, 64);
    // Có driver nhận mã khổ chuẩn (vd. 9 = A4) nhưng liệt kê khổ đó dưới mã riêng (Bluebeam: 138).
    // Khổ đang có hiệu lực phải luôn nằm trong danh sách, nếu không giao diện sẽ bỏ lựa chọn này.
    if !papers.iter().any(|x| x.0 == paper) {
        let mm = |v: f32| (v / MM).round();
        let a = &metrics.portrait;
        papers.insert(0, (paper, format!("{} × {} mm", mm(a.w), mm(a.h))));
    }
    Ok(PrinterInfo {
        papers,
        bins: p.named(DC_BINS, DC_BINNAMES, 24),
        sizes: p.sizes(),
        extra,
        can_duplex: p.cap(DC_DUPLEX, null_mut(), null()) == 1,
        can_color: p.cap(DC_COLORDEVICE, null_mut(), null()) == 1,
        paper,
        metrics,
        status,
        offline,
    })
}

/// Mở hộp thoại Thuộc tính của driver. None = người dùng bấm Huỷ.
pub fn properties(d: &Device, landscape: bool, copies: u32, owner: isize) -> Result<Option<Props>> {
    let p = Printer::open(&d.printer)?;
    let mut dm = p.devmode(d)?;
    p.set_landscape(&mut dm, landscape)?;
    unsafe {
        (*dm.ptr()).Anonymous1.Anonymous1.dmCopies = copies.clamp(1, 999) as i16;
        let r = DocumentPropertiesW(
            owner as HWND,
            p.h,
            p.name.as_ptr(),
            dm.ptr(),
            dm.ptr(),
            DM_IN_BUFFER | DM_IN_PROMPT | DM_OUT_BUFFER,
        );
        if r < 0 {
            return Err(os_err("Không mở được Thuộc tính máy in"));
        }
        if r != IDOK {
            return Ok(None);
        }
        let m = &*dm.ptr();
        let a = m.Anonymous1.Anonymous1;
        let props = Props {
            devmode: vec![],
            paper: a.dmPaperSize,
            bin: a.dmDefaultSource,
            landscape: a.dmOrientation == DMORIENT_LANDSCAPE as i16,
            copies: a.dmCopies.max(1) as u32,
            duplex: match m.dmDuplex {
                DMDUP_VERTICAL => Duplex::LongEdge,
                DMDUP_HORIZONTAL => Duplex::ShortEdge,
                _ => Duplex::Off,
            },
            gray: m.dmColor == DMCOLOR_MONOCHROME,
        };
        Ok(Some(Props {
            devmode: dm.bytes(),
            ..props
        }))
    }
}

/// In một lệnh. `progress(đã xong, tổng)` gọi sau mỗi mặt giấy, trả về false để huỷ.
/// Trả về Ok(false) nếu bị huỷ.
pub fn print(doc: &Doc, job: &Job, mut progress: impl FnMut(usize, usize) -> bool) -> Result<bool> {
    let p = Printer::open(&job.device.printer)?;
    let duplex = job.device.duplex != Duplex::Off;
    let copies = job.copies.clamp(1, 999);
    // Số bản: hoặc driver làm, hoặc app tự lặp; không bao giờ cả hai.
    let driver_copies = copies > 1
        && p.cap(DC_COPIES, null_mut(), null()) >= copies as i32
        && (!job.collate || p.cap(DC_COLLATE, null_mut(), null()) == 1);
    let setup = |paper: Option<i16>, landscape: bool| -> Result<DevMode> {
        let mut dm = p.devmode(&job.device.with_paper(paper))?;
        if driver_copies {
            unsafe {
                let m = &mut *dm.ptr();
                m.Anonymous1.Anonymous1.dmCopies = copies as i16;
                m.dmCollate = if job.collate {
                    DMCOLLATE_TRUE
                } else {
                    DMCOLLATE_FALSE
                };
                m.dmFields |= DM_COPIES | DM_COLLATE;
            }
        }
        p.set_landscape(&mut dm, landscape)?;
        Ok(dm)
    };
    let app_copies = if driver_copies { 1 } else { copies };
    let sheets = plan::repeat(job.sheets.clone(), app_copies, job.collate, duplex);
    let Some(first) = sheets.first() else {
        bail!("Không có trang nào để in");
    };
    let mut now = (first.paper, first.landscape);
    let mut dm = setup(now.0, now.1)?;
    let h = unsafe { CreateDCW(null(), p.name.as_ptr(), null(), dm.ptr()) };
    if h.is_null() {
        return Err(os_err("Không kết nối được máy in"));
    }
    let dc = Dc(h);
    let vector = if job.vector { vector_fn() } else { None };
    let title = wide(&job.title);
    let out = job.output.as_ref().map(|o| wide(&o.to_string_lossy()));
    let di = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: title.as_ptr(),
        lpszOutput: out.as_ref().map_or(null(), |o| o.as_ptr()),
        lpszDatatype: null(),
        fwType: 0,
    };
    if unsafe { StartDocW(dc.0, &di) } <= 0 {
        let e = std::io::Error::last_os_error();
        // ERROR_CANCELLED: người dùng bấm Huỷ ở hộp thoại chọn file của máy in ảo
        if e.raw_os_error() == Some(1223) {
            return Ok(false);
        }
        bail!("Không bắt đầu được lệnh in: {e}");
    }
    let mut run = || -> Result<bool> {
        let total = sheets.len();
        for (i, s) in sheets.iter().enumerate() {
            if !progress(i, total) {
                return Ok(false);
            }
            if (s.paper, s.landscape) != now {
                now = (s.paper, s.landscape);
                let mut dm = setup(now.0, now.1)?;
                if unsafe { ResetDCW(dc.0, dm.ptr()) }.is_null() {
                    return Err(os_err("Không đổi được khổ hoặc hướng giấy"));
                }
            }
            if unsafe { StartPage(dc.0) } <= 0 {
                return Err(os_err("Máy in không nhận trang"));
            }
            let area = dc.area();
            for item in &s.items {
                if !draw(doc, &dc, job, vector, item, &area, &mut || {
                    progress(i, total)
                })? {
                    return Ok(false);
                }
            }
            draw_marks(&dc, &s.marks)?;
            if unsafe { EndPage(dc.0) } <= 0 {
                return Err(os_err("Máy in không nhận trang"));
            }
        }
        Ok(progress(total, total))
    };
    let r = run();
    unsafe {
        match r {
            Ok(true) => {
                if EndDoc(dc.0) <= 0 {
                    return Err(os_err("Không kết thúc được lệnh in"));
                }
            }
            _ => {
                AbortDoc(dc.0);
            }
        }
    }
    r
}

/// Vẽ một trang lên DC theo từng dải. Trả về Ok(false) nếu bị huỷ giữa chừng.
fn draw(
    doc: &Doc,
    dc: &Dc,
    job: &Job,
    vector: Option<RenderPageFn>,
    item: &super::Placed,
    area: &Area,
    go_on: &mut impl FnMut() -> bool,
) -> Result<bool> {
    let look = Look {
        content: job.content,
        dim: job.dim,
        gray: job.device.gray,
    };
    let page = Art::open(doc, item.page, &look)?;
    let water = job.watermark.as_ref().filter(|w| w.shown());
    if let Some(f) = vector
        && water.is_none()
        && !page.needs_image()
    {
        if !go_on() {
            return Ok(false);
        }
        draw_vector(f, &page, dc, item, area, job.device.gray);
        return Ok(true);
    }
    let (dx, dy) = (dc.caps(LOGPIXELSX), dc.caps(LOGPIXELSY));
    // không render cao hơn độ phân giải của máy in
    let dpi = (job.dpi as f32).min(dx.max(dy)).max(36.0);
    let Some((full, [x0, y0, x1, y1])) = visible_px(item, area, dpi) else {
        return Ok(true);
    };
    // pixel render -> pixel máy in (gốc DC là góc vùng in được, không phải mép giấy)
    let (sx, sy) = (
        item.w / 72.0 * dx / full.0 as f32,
        item.h / 72.0 * dy / full.1 as f32,
    );
    let ox = item.x / 72.0 * dx - dc.caps(PHYSICALOFFSETX);
    let oy = item.y / 72.0 * dy - dc.caps(PHYSICALOFFSETY);
    let tx = |x: i32| (ox + x as f32 * sx).round() as i32;
    let ty = |y: i32| (oy + y as f32 * sy).round() as i32;
    let water = water
        .map(|w| Water::new(w, item, area, dpi, job.device.gray))
        .transpose()?;
    let step = band_rows(x1 - x0);
    let mut y = y0;
    while y < y1 {
        if !go_on() {
            return Ok(false);
        }
        let h = step.min(y1 - y);
        let mut band = page.render(&View {
            full,
            x: x0,
            y,
            w: x1 - x0,
            h,
            turn: item.turn,
            gray: job.device.gray,
        })?;
        if let Some(w) = &water {
            w.apply(&mut band, x0, y)?;
        }
        if !band.is_white() {
            let bi = bitmap_info(band.w, band.h);
            let r = unsafe {
                SetStretchBltMode(dc.0, COLORONCOLOR);
                StretchDIBits(
                    dc.0,
                    tx(x0),
                    ty(y),
                    tx(x1) - tx(x0),
                    ty(y + h) - ty(y),
                    0,
                    0,
                    band.w,
                    band.h,
                    band.data.as_ptr() as *const _,
                    &bi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                )
            };
            if r == 0 || r == -1 {
                return Err(os_err("Máy in không nhận ảnh trang"));
            }
        }
        y += h;
    }
    Ok(true)
}

/// `FPDF_RenderPage`: PDFium vẽ thẳng vào DC. pdfium-render không lộ hàm này (chỉ có trên Windows)
/// nên lấy từ thư viện đã nạp.
type RenderPageFn =
    unsafe extern "system" fn(HDC, pdfium_render::raw::FPDF_PAGE, i32, i32, i32, i32, i32, i32);

fn vector_fn() -> Option<RenderPageFn> {
    unsafe {
        let m = GetModuleHandleW(wide("pdfium.dll").as_ptr());
        if m.is_null() {
            return None;
        }
        let f = GetProcAddress(m, c"FPDF_RenderPage".as_ptr() as *const u8)?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            RenderPageFn,
        >(f))
    }
}

/// Vẽ một trang lên DC ở dạng vector, cắt theo phần được in.
fn draw_vector(
    f: RenderPageFn,
    page: &Art,
    dc: &Dc,
    item: &super::Placed,
    area: &Area,
    gray: bool,
) {
    let (kx, ky) = (dc.caps(LOGPIXELSX) / 72.0, dc.caps(LOGPIXELSY) / 72.0);
    let (ox, oy) = (dc.caps(PHYSICALOFFSETX), dc.caps(PHYSICALOFFSETY));
    let tx = |x: f32| (x * kx - ox).round() as i32;
    let ty = |y: f32| (y * ky - oy).round() as i32;
    let v = visible_box(item, area);
    if v[2] <= v[0] || v[3] <= v[1] {
        return;
    }
    let (x, y) = (tx(item.x), ty(item.y));
    unsafe {
        let saved = SaveDC(dc.0);
        IntersectClipRect(dc.0, tx(v[0]), ty(v[1]), tx(v[2]), ty(v[3]));
        f(
            dc.0,
            page.raw(),
            x,
            y,
            tx(item.x + item.w) - x,
            ty(item.y + item.h) - y,
            item.turn as i32,
            super::render::flags(gray),
        );
        RestoreDC(dc.0, saved);
    }
}

struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}

/// Arial cao `px` pixel, nghiêng `angle` độ ngược chiều kim đồng hồ.
fn font(px: f32, angle: f32) -> Result<Font> {
    let face = wide("Arial");
    let tenths = (angle * 10.0).round() as i32;
    let f = unsafe {
        CreateFontW(
            -(px.round().max(1.0) as i32),
            0,
            tenths,
            tenths,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_TT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            0,
            face.as_ptr(),
        )
    };
    if f.is_null() {
        bail!("Không tạo được phông chữ để in");
    }
    Ok(Font(f))
}

/// Chữ chìm của một trang, toạ độ theo pixel render của trang đó.
struct Water<'a> {
    set: &'a Watermark,
    text: Vec<u16>,
    dc: Dc,
    font: Font,
    /// điểm giữa đường chân chữ
    at: [f32; 2],
    color: [u8; 3],
}

impl<'a> Water<'a> {
    fn new(
        set: &'a Watermark,
        item: &super::Placed,
        area: &Area,
        dpi: f32,
        gray: bool,
    ) -> Result<Self> {
        let k = dpi / 72.0;
        let v = visible_box(item, area);
        let dc = Dc(unsafe { CreateCompatibleDC(null_mut()) });
        if dc.0.is_null() {
            return Err(os_err("Không tạo được chữ chìm"));
        }
        let text: Vec<u16> = set.text.trim().encode_utf16().collect();
        // đo bề rộng ở cỡ lớn cho chính xác
        const REF: f32 = 1000.0;
        let unit = {
            let f = font(REF, 0.0)?;
            let mut size = SIZE { cx: 0, cy: 0 };
            unsafe {
                let old = SelectObject(dc.0, f.0);
                GetTextExtentPoint32W(dc.0, text.as_ptr(), text.len() as i32, &mut size);
                SelectObject(dc.0, old);
            }
            size.cx as f32 / REF
        };
        let (mut w, mut h) = (v[2] - v[0], v[3] - v[1]);
        if item.turn % 2 == 1 {
            (w, h) = (h, w);
        }
        let px = set.font_size(w, h, unit) * k;
        // chữ xoay cùng trang
        let angle = set.angle - 90.0 * item.turn as f32;
        // chữ hoa cao khoảng 0,72 cỡ chữ: hạ đường chân chữ nửa chừng đó để chữ nằm chính giữa
        let (sin, cos) = angle.to_radians().sin_cos();
        let drop = px * 0.36;
        let at = [
            ((v[0] + v[2]) / 2.0 - item.x) * k + drop * sin,
            ((v[1] + v[3]) / 2.0 - item.y) * k + drop * cos,
        ];
        let [r, g, b] = set.color;
        let l = (r as u32 * 30 + g as u32 * 59 + b as u32 * 11) / 100;
        Ok(Water {
            set,
            text,
            dc,
            font: font(px, angle)?,
            at,
            color: if gray { [l as u8; 3] } else { set.color },
        })
    }

    /// Vẽ lên dải ảnh có góc trên-trái ở pixel (x0, y0) của trang.
    fn apply(&self, band: &mut Band, x0: i32, y0: i32) -> Result<()> {
        let bi = bitmap_info(band.w, band.h);
        let mut bits: *mut core::ffi::c_void = null_mut();
        unsafe {
            let bmp = CreateDIBSection(self.dc.0, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                return Err(os_err("Không tạo được chữ chìm"));
            }
            let mask = std::slice::from_raw_parts_mut(bits as *mut u8, band.data.len());
            mask.fill(255);
            let (old_bmp, old_font) = (
                SelectObject(self.dc.0, bmp),
                SelectObject(self.dc.0, self.font.0),
            );
            SetBkMode(self.dc.0, TRANSPARENT as i32);
            SetTextAlign(self.dc.0, TA_CENTER | TA_BASELINE);
            TextOutW(
                self.dc.0,
                self.at[0].round() as i32 - x0,
                self.at[1].round() as i32 - y0,
                self.text.as_ptr(),
                self.text.len() as i32,
            );
            GdiFlush();
            blend_mask(band, mask, self.color, self.set.opacity);
            SelectObject(self.dc.0, old_bmp);
            SelectObject(self.dc.0, old_font);
            DeleteObject(bmp);
        }
        Ok(())
    }
}

/// Ảnh 24 bit, hàng đầu ở trên.
fn bitmap_info(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 24,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Vẽ viền trang, dấu cắt, nhãn tờ, đầu / chân trang.
fn draw_marks(dc: &Dc, marks: &[Mark]) -> Result<()> {
    if marks.is_empty() {
        return Ok(());
    }
    let (kx, ky) = (dc.caps(LOGPIXELSX) / 72.0, dc.caps(LOGPIXELSY) / 72.0);
    let (ox, oy) = (dc.caps(PHYSICALOFFSETX), dc.caps(PHYSICALOFFSETY));
    let at = |x: f32, y: f32| ((x * kx - ox).round() as i32, (y * ky - oy).round() as i32);
    unsafe {
        let pen = CreatePen(PS_SOLID, (0.4 * kx).round().max(1.0) as i32, 0);
        let old_pen = SelectObject(dc.0, pen);
        let old_bk = SetBkMode(dc.0, TRANSPARENT as i32);
        let mut r = Ok(());
        for m in marks {
            match m {
                Mark::Line([x0, y0, x1, y1]) => {
                    let (a, b) = (at(*x0, *y0), at(*x1, *y1));
                    MoveToEx(dc.0, a.0, a.1, null_mut());
                    LineTo(dc.0, b.0, b.1);
                }
                Mark::Text(m) => {
                    let f = match font(m.size * ky, -90.0 * m.turn as f32) {
                        Ok(f) => f,
                        Err(e) => {
                            r = Err(e);
                            break;
                        }
                    };
                    let old = SelectObject(dc.0, f.0);
                    let old_align = SetTextAlign(
                        dc.0,
                        TA_TOP
                            | match m.align {
                                Align::Left => TA_LEFT,
                                Align::Center => TA_CENTER,
                                Align::Right => TA_RIGHT,
                            },
                    );
                    let (x, y) = at(m.at[0], m.at[1]);
                    let t: Vec<u16> = m.text.encode_utf16().collect();
                    TextOutW(dc.0, x, y, t.as_ptr(), t.len() as i32);
                    SetTextAlign(dc.0, old_align);
                    SelectObject(dc.0, old);
                }
            }
        }
        SetBkMode(dc.0, old_bk);
        SelectObject(dc.0, old_pen);
        DeleteObject(pen);
        r
    }
}
