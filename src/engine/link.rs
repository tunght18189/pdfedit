//! Liên kết trên trang: đọc đích của liên kết dưới con trỏ, gắn liên kết web lên vùng chữ.

use super::Editor;
use crate::geom::R;
use anyhow::{Result, anyhow};
use pdfium_render::prelude::PdfiumLibraryBindings;
use pdfium_render::raw::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Uri(String),
    /// trang đích (từ 0)
    Page(usize),
}

/// Chuẩn hoá địa chỉ người dùng gõ; None nếu không phải địa chỉ web / thư an toàn để mở.
pub fn web_address(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let low = s.to_ascii_lowercase();
    for p in ["http://", "https://", "mailto:"] {
        if let Some(rest) = low.strip_prefix(p) {
            return (!rest.is_empty()).then(|| s.to_string());
        }
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    if let Some((name, domain)) = host.split_once('@') {
        let ok = !name.is_empty() && domain.contains('.') && !s.contains(':');
        return ok.then(|| format!("mailto:{s}"));
    }
    // "ten-mien.vn/duong-dan"; loại "javascript:…", "C:\…"
    let (name, port) = host.split_once(':').unwrap_or((host, "80"));
    let dotted = name.contains('.') && !name.starts_with('.') && !name.ends_with('.');
    (dotted && !name.contains('\\') && port.parse::<u16>().is_ok()).then(|| format!("https://{s}"))
}

/// Địa chỉ PDF chỉ chứa ASCII: mã hoá phần còn lại.
fn ascii_uri(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_graphic() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(super) unsafe fn uri_of(
    b: &dyn PdfiumLibraryBindings,
    doc: FPDF_DOCUMENT,
    action: FPDF_ACTION,
) -> Option<String> {
    unsafe {
        let n = b.FPDFAction_GetURIPath(doc, action, std::ptr::null_mut(), 0);
        if n <= 1 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        b.FPDFAction_GetURIPath(doc, action, buf.as_mut_ptr().cast(), n);
        buf.truncate(buf.iter().position(|c| *c == 0).unwrap_or(buf.len()));
        Some(String::from_utf8_lossy(&buf).into_owned())
    }
}

// c_ulong là u64 trên Linux
#[allow(clippy::unnecessary_cast)]
unsafe fn target_of(
    b: &dyn PdfiumLibraryBindings,
    doc: FPDF_DOCUMENT,
    link: FPDF_LINK,
) -> Option<LinkTarget> {
    unsafe {
        if link.is_null() {
            return None;
        }
        let action = b.FPDFLink_GetAction(link);
        let mut dest = b.FPDFLink_GetDest(doc, link);
        if !action.is_null() {
            if let Some(u) = uri_of(b, doc, action) {
                return Some(LinkTarget::Uri(u));
            }
            // GoToR (sang file khác) cũng có đích nhưng số trang là của file kia
            if dest.is_null() && b.FPDFAction_GetType(action) as u32 == PDFACTION_GOTO {
                dest = b.FPDFAction_GetDest(doc, action);
            }
        }
        if dest.is_null() {
            return None;
        }
        let p = b.FPDFDest_GetDestPageIndex(doc, dest);
        usize::try_from(p).ok().map(LinkTarget::Page)
    }
}

impl Editor {
    /// Đích của liên kết tại điểm (x, y) toạ độ trang. Tự duyệt chú thích thay vì dùng
    /// `FPDFLink_GetLinkAtPoint`: hàm đó nhớ danh sách cũ, không thấy liên kết vừa thêm.
    pub fn link_at(&self, page: usize, x: f32, y: f32) -> Option<LinkTarget> {
        let doc = self.doc.raw_handle();
        self.with_raw_page(page, |b, pg| unsafe {
            for i in (0..b.FPDFPage_GetAnnotCount(pg)).rev() {
                let a = b.FPDFPage_GetAnnot(pg, i);
                if a.is_null() {
                    continue;
                }
                let mut rf = FS_RECTF {
                    left: 0.0,
                    bottom: 0.0,
                    right: 0.0,
                    top: 0.0,
                };
                let hit = b.FPDFAnnot_GetSubtype(a) == FPDF_ANNOT_LINK as i32
                    && b.FPDFAnnot_GetRect(a, &mut rf) != 0
                    && x >= rf.left.min(rf.right)
                    && x <= rf.left.max(rf.right)
                    && y >= rf.bottom.min(rf.top)
                    && y <= rf.bottom.max(rf.top);
                let target = if hit {
                    target_of(b, doc, b.FPDFAnnot_GetLink(a))
                } else {
                    None
                };
                b.FPDFPage_CloseAnnot(a);
                if target.is_some() {
                    return target;
                }
            }
            None
        })
        .ok()
        .flatten()
    }

    /// Gắn liên kết web lên các vùng `rects` (toạ độ trang). Một bước hoàn tác.
    pub fn add_web_link(&mut self, page: usize, rects: &[R], uri: &str) -> Result<()> {
        let uri = ascii_uri(&web_address(uri).ok_or_else(|| anyhow!("Địa chỉ không hợp lệ"))?);
        if rects.is_empty() {
            return Err(anyhow!("Chưa chọn chữ"));
        }
        self.begin_page_edit(page)?;
        let ok = self.with_raw_page(page, |b, pg| unsafe {
            rects.iter().all(|r| {
                let a = b.FPDFPage_CreateAnnot(pg, FPDF_ANNOT_LINK as i32);
                if a.is_null() {
                    return false;
                }
                let rf = FS_RECTF {
                    left: r.x0,
                    bottom: r.y0,
                    right: r.x1,
                    top: r.y1,
                };
                let ok = b.FPDFAnnot_SetRect(a, &rf) != 0 && b.FPDFAnnot_SetURI(a, &uri) != 0;
                // không vẽ khung quanh chữ
                b.FPDFAnnot_SetBorder(a, 0.0, 0.0, 0.0);
                b.FPDFAnnot_SetFlags(a, FPDF_ANNOT_FLAG_PRINT as i32);
                b.FPDFPage_CloseAnnot(a);
                ok
            })
        });
        let r = match ok {
            Ok(true) => Ok(()),
            Ok(false) => Err(anyhow!("Không tạo được liên kết")),
            Err(e) => Err(e),
        };
        if r.is_err() {
            let _ = self.undo();
            self.redo.clear();
        }
        self.bump(page);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dia_chi_web() {
        let w = |s: &str| web_address(s).unwrap_or_default();
        assert_eq!(w(" example.vn/a?b=1 "), "https://example.vn/a?b=1");
        assert_eq!(w("http://localhost:80"), "http://localhost:80");
        assert_eq!(w("a@b.vn"), "mailto:a@b.vn");
        for bad in [
            "",
            "abc",
            "javascript:alert(1)",
            "file:///c:/a.exe",
            "C:\\a.exe",
            "a b.vn",
            "https://",
        ] {
            assert_eq!(w(bad), "", "{bad}");
        }
    }

    #[test]
    fn gan_lien_ket_luu_va_hoan_tac() {
        let Some(mut ed) = crate::engine::nested::tests::sample() else {
            return;
        };
        let r = R {
            x0: 50.0,
            y0: 400.0,
            x1: 150.0,
            y1: 420.0,
        };
        assert_eq!(ed.link_at(0, 100.0, 410.0), None);
        ed.add_web_link(0, &[r], "example.vn/đ").expect("gắn");
        let want = Some(LinkTarget::Uri("https://example.vn/%C4%91".into()));
        assert_eq!(ed.link_at(0, 100.0, 410.0), want);
        assert_eq!(ed.link_at(0, 100.0, 300.0), None);
        // còn nguyên sau khi ghi ra và mở lại
        let bytes = ed.doc.save_to_bytes().expect("ghi");
        let doc = ed
            .pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .expect("mở lại");
        assert_eq!(
            Editor::from_doc(ed.pdfium, doc, None).link_at(0, 100.0, 410.0),
            want
        );
        ed.undo().expect("hoàn tác");
        assert_eq!(ed.link_at(0, 100.0, 410.0), None);
        ed.redo().expect("làm lại");
        assert_eq!(ed.link_at(0, 100.0, 410.0), want);
    }
}
