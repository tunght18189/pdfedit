//! Ký số PDF (WO-6). KHÁC `signature.rs` (chữ ký ảnh / con dấu): module này tạo chữ ký số
//! CMS/PKCS#7 trong file PDF bằng cập nhật tăng dần. Xem `docs/sign-plan.md`.
//!
//! Quy tắc: không bao giờ ghi mật khẩu/khoá riêng vào log hay thông báo lỗi.

mod identity;
mod pdfobj;
mod update;
mod verify;

#[cfg(test)]
mod tests;

pub use identity::Identity;
pub use update::{CONTENTS_BYTES, SignOptions, check_signable, sign_pdf};
pub use verify::{SigReport, SigStatus, has_signature, verify_pdf};

/// Lỗi ký/đọc chứng thư. Không chứa dữ liệu nhạy cảm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignError {
    NotPdf,
    /// PDF mã hoá: v1 từ chối ký
    Encrypted,
    /// file dùng xref stream/lai: cần lưu lại bằng PdfEdit trước
    NeedResave,
    /// đã có chữ ký chứng nhận (DocMDP) cấm thay đổi
    Certified,
    /// sai mật khẩu hoặc file .pfx/.p12 hỏng
    Pkcs12,
    NoPrivateKey,
    NoMatchingCert,
    /// khoá không phải RSA hoặc ECDSA P-256
    UnsupportedKey,
    Malformed(&'static str),
    Unsupported(&'static str),
    Cms(String),
    /// chữ ký CMS lớn hơn chỗ đệm `/Contents`
    TooLarge,
}

impl std::fmt::Display for SignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignError::NotPdf => write!(f, "not a PDF file"),
            SignError::Encrypted => write!(f, "encrypted PDF is not supported"),
            SignError::NeedResave => {
                write!(f, "PDF uses xref streams; re-save it with PdfEdit first")
            }
            SignError::Certified => write!(f, "document has a certifying (DocMDP) signature"),
            SignError::Pkcs12 => write!(f, "wrong password or damaged PKCS#12 file"),
            SignError::NoPrivateKey => write!(f, "no private key in PKCS#12 file"),
            SignError::NoMatchingCert => write!(f, "no certificate matches the private key"),
            SignError::UnsupportedKey => write!(f, "only RSA and ECDSA P-256 keys are supported"),
            SignError::Malformed(m) => write!(f, "malformed PDF: {m}"),
            SignError::Unsupported(m) => write!(f, "unsupported: {m}"),
            SignError::Cms(m) => write!(f, "CMS error: {m}"),
            SignError::TooLarge => write!(f, "signature too large for reserved space"),
        }
    }
}

impl std::error::Error for SignError {}
