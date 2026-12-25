//! Mật khẩu PDF (WO-7). Lát 7a: mở file có mật khẩu, nhận biết file mã hoá, gỡ mật khẩu (lưu bản mới).
//! Lát 7c (`encrypt.rs`): đặt mật khẩu, mã hoá AES-256 V5/R6 bằng lopdf. Lát 7d: chính sách với file có chữ ký số.
//!
//! Quy tắc: không bao giờ ghi mật khẩu vào log, thông báo lỗi, `settings.json` hay session.

use crate::engine::{Doc, Editor};
use anyhow::{Context, Result, anyhow};
use pdfium_render::prelude::Pdfium;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

mod encrypt;
pub use encrypt::{
    EncryptOptions, MAX_PASSWORD_BYTES, Perms, ProtectError, encrypt_pdf_bytes,
    save_protected_copy, validate,
};

#[cfg(test)]
mod tests;

/// Dạng NFKC (SASLprep) của mật khẩu: Acrobat và lopdf mã hoá theo dạng này. Được xoá khỏi bộ nhớ khi bỏ.
pub(crate) fn nfkc(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.nfkc().collect::<String>())
}

/// Ghi `bytes` ra `target` qua file tạm rồi đổi tên (không để lại file dở nếu lỗi giữa chừng).
pub(crate) fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = target.with_extension("pdf.tmp");
    std::fs::write(&tmp, bytes).with_context(|| format!("Không ghi được {}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("Không ghi được {}", target.display()));
    }
    Ok(())
}

/// File PDF cần mật khẩu để mở. `wrong` = đã thử một mật khẩu và bị từ chối.
/// Không chứa mật khẩu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordRequired {
    pub wrong: bool,
}

impl std::fmt::Display for PasswordRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.wrong {
            write!(f, "Sai mật khẩu (hoặc file bị hỏng)")
        } else {
            write!(f, "PDF có mật khẩu")
        }
    }
}

impl std::error::Error for PasswordRequired {}

/// Lỗi `e` có phải là "cần mật khẩu" không (để giao diện hiện hộp nhập mật khẩu).
pub fn password_required(e: &anyhow::Error) -> Option<PasswordRequired> {
    e.downcast_ref::<PasswordRequired>().copied()
}

/// Dò nhanh: byte của file có từ điển `/Encrypt` (file mã hoá) không. Chỉ là heuristic để phân loại lỗi
/// và hiển thị trạng thái; PDFium mới là bên quyết định có mở được hay không.
pub fn looks_encrypted(bytes: &[u8]) -> bool {
    const KEY: &[u8] = b"/Encrypt";
    let mut from = 0;
    while let Some(p) = find(bytes, KEY, from) {
        // từ điển mã hoá thật: `/Encrypt 5 0 R` hoặc `/Encrypt<<...`. Loại `/EncryptMetadata`, và chữ thường
        // trong nội dung trang (vd. "/Encrypt (...)") để không nhận nhầm file không mã hoá.
        let rest = &bytes[p + KEY.len()..];
        let next = rest.iter().find(|c| !c.is_ascii_whitespace()).copied();
        if next.is_some_and(|c| c.is_ascii_digit() || c == b'<') {
            return true;
        }
        from = p + KEY.len();
    }
    false
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

/// Nạp PDF từ byte, có thể kèm mật khẩu. Lỗi do thiếu/sai mật khẩu trả về `PasswordRequired`
/// (lấy ra bằng `password_required`).
///
/// Thử mật khẩu NGUYÊN VĂN trước (PDFium dùng nguyên byte); sai thì thử lại bản NFKC, vì file do Acrobat/PdfEdit
/// mã hoá dùng dạng NFKC (vd. tiếng Việt gõ dạng dấu tách rời khác dạng dựng sẵn). Không lưu mật khẩu.
pub fn load(pdfium: &'static Pdfium, bytes: Vec<u8>, password: Option<&str>) -> Result<Doc> {
    let encrypted = looks_encrypted(&bytes);
    let alt = password.map(nfkc).filter(|n| Some(n.as_str()) != password);
    // `load_pdf_from_byte_vec` lấy luôn byte: chỉ giữ bản dự phòng khi thật sự có mật khẩu khác để thử lại
    let spare = (encrypted && alt.is_some()).then(|| bytes.clone());
    match pdfium.load_pdf_from_byte_vec(bytes, password) {
        Ok(d) => Ok(d),
        Err(first) => {
            let retry = match (&alt, spare) {
                (Some(a), Some(b)) => pdfium.load_pdf_from_byte_vec(b, Some(a.as_str())).ok(),
                _ => None,
            };
            if let Some(d) = retry {
                return Ok(d);
            }
            if encrypted {
                Err(PasswordRequired {
                    wrong: password.is_some(),
                }
                .into())
            } else {
                Err(anyhow!("Không mở được PDF: {first}"))
            }
        }
    }
}

/// Nạp một file PDF KHÁC (chèn/thay trang) bằng không mật khẩu; file có mật khẩu thì báo rõ cách xử lý.
pub fn load_other(pdfium: &'static Pdfium, bytes: Vec<u8>, path: &Path) -> Result<Doc> {
    load(pdfium, bytes, None).map_err(|e| {
        if password_required(&e).is_some() {
            anyhow!(
                "{} có mật khẩu: hãy mở file đó, dùng \"Gỡ mật khẩu\" để lưu bản không mật khẩu rồi chèn bản đó",
                path.display()
            )
        } else {
            anyhow!("Không mở được {}: {e}", path.display())
        }
    })
}

/// Lưu bản KHÔNG mật khẩu của tài liệu đang mở vào `target` (file mới, ghi qua file tạm rồi đổi tên).
/// Bản sao gồm mọi thay đổi hiện có (kể cả chưa lưu). Làm bằng cách chép các trang sang tài liệu mới
/// nên nội dung, chú thích và mục lục được giữ, nhưng siêu dữ liệu cấp tài liệu thì không.
/// Không đổi `path`/`dirty` của tài liệu đang mở.
pub fn save_unprotected_copy(ed: &Editor, target: &Path) -> Result<()> {
    let n = ed.page_count();
    if n == 0 {
        return Err(anyhow!("Tài liệu không có trang nào"));
    }
    let all: Vec<usize> = (0..n).collect();
    let bytes = copy_outline(ed, ed.pages_to_bytes(&all)?);
    write_atomic(target, &bytes)
}

/// Gắn mục lục của `ed` vào bản chép trang; không gắn được thì trả lại bản chép.
fn copy_outline(ed: &Editor, bytes: Vec<u8>) -> Vec<u8> {
    if ed.outline().is_empty() {
        return bytes;
    }
    ed.with_outline(&bytes).unwrap_or(bytes)
}
