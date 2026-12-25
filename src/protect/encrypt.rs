//! Đặt mật khẩu PDF (WO-7c): mã hoá AES-256 (V5/R6) bằng `lopdf`. Xem `docs/protect-plan.md`.
//!
//! Luồng: PDFium lưu tài liệu ra byte (xref cổ điển) -> lopdf nạp -> thêm `/ID` nếu thiếu -> mã hoá -> ghi
//! FILE MỚI. File gốc của người dùng không bị đụng tới.
//!
//! Quy tắc: không bao giờ ghi mật khẩu/khoá vào log hay thông báo lỗi. Khoá file được xoá khỏi bộ nhớ
//! ngay sau khi lopdf sao chép.

use super::{copy_outline, nfkc, write_atomic};
use crate::engine::Editor;
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Document, EncryptionState, EncryptionVersion, Object, Permissions, StringFormat};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use zeroize::Zeroize;

/// Giới hạn của chuẩn PDF 2.0: chỉ 127 byte UTF-8 đầu của mật khẩu (sau khi chuẩn hoá NFKC) được dùng.
/// Mật khẩu dài hơn bị Acrobat cắt nên file sẽ không mở được ở đó; vì vậy từ chối ngay từ đầu.
pub const MAX_PASSWORD_BYTES: usize = 127;

/// Quyền của người đọc (chỉ có tác dụng khi mở bằng mật khẩu mở, không phải mật khẩu chủ).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Perms {
    pub print: bool,
    pub copy: bool,
    pub modify: bool,
    /// chú thích và điền biểu mẫu
    pub annotate: bool,
}

impl Default for Perms {
    fn default() -> Self {
        Self {
            print: true,
            copy: true,
            modify: true,
            annotate: true,
        }
    }
}

impl Perms {
    /// Có hạn chế nào không.
    pub fn restricted(&self) -> bool {
        *self != Perms::default()
    }

    fn to_lopdf(self) -> Permissions {
        // bit "đọc cho công nghệ hỗ trợ" luôn bật (spec yêu cầu)
        let mut b = Permissions::COPYABLE_FOR_ACCESSIBILITY;
        if self.print {
            b |= Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY;
        }
        if self.copy {
            b |= Permissions::COPYABLE;
        }
        if self.modify {
            b |= Permissions::MODIFIABLE | Permissions::ASSEMBLABLE;
        }
        if self.annotate {
            b |= Permissions::ANNOTABLE | Permissions::FILLABLE;
        }
        b
    }
}

/// Lựa chọn khi đặt mật khẩu. Mật khẩu là chuỗi người dùng gõ (chưa chuẩn hoá).
pub struct EncryptOptions<'a> {
    /// mật khẩu mở file; rỗng = ai cũng mở được (chỉ áp quyền hạn chế)
    pub user: &'a str,
    /// mật khẩu chủ; rỗng = dùng luôn mật khẩu mở
    pub owner: &'a str,
    pub perms: Perms,
    /// người dùng đã xác nhận: bản mã hoá của file có chữ ký số sẽ KHÔNG còn chữ ký hợp lệ
    pub accept_signature_loss: bool,
}

impl EncryptOptions<'_> {
    /// Mật khẩu chủ thực sự dùng. Không bao giờ để rỗng khi có mật khẩu mở: mật khẩu rỗng sẽ mở được file
    /// với tư cách chủ file.
    fn effective_owner(&self) -> &str {
        if self.owner.is_empty() {
            self.user
        } else {
            self.owner
        }
    }
}

/// Lỗi đặt mật khẩu. Không chứa mật khẩu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectError {
    /// cả mật khẩu mở lẫn mật khẩu chủ đều rỗng
    NoPassword,
    /// mật khẩu quá `MAX_PASSWORD_BYTES` byte UTF-8 (sau NFKC); `owner` = là mật khẩu chủ
    TooLong { owner: bool },
    /// muốn hạn chế quyền thì cần mật khẩu chủ khác mật khẩu mở
    NeedOwner,
    /// tài liệu có chữ ký số và người dùng chưa xác nhận mất chữ ký; `certified` = chữ ký chứng nhận (DocMDP)
    Signed { certified: bool },
    /// lỗi khác (đọc/ghi/lopdf), kèm mô tả không nhạy cảm
    Failed(String),
}

impl std::fmt::Display for ProtectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProtectError::NoPassword => write!(f, "Cần ít nhất một mật khẩu"),
            ProtectError::TooLong { owner } => write!(
                f,
                "Mật khẩu {} dài quá {MAX_PASSWORD_BYTES} byte",
                if *owner { "chủ" } else { "mở file" }
            ),
            ProtectError::NeedOwner => write!(f, "Hạn chế quyền cần mật khẩu chủ khác mật khẩu mở"),
            ProtectError::Signed { .. } => {
                write!(f, "Tài liệu có chữ ký số: bản mã hoá sẽ mất chữ ký hợp lệ")
            }
            ProtectError::Failed(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ProtectError {}

fn fail(e: impl std::fmt::Display) -> ProtectError {
    ProtectError::Failed(e.to_string())
}

/// Kiểm tra lựa chọn trước khi mã hoá (không đụng tới file).
pub fn validate(o: &EncryptOptions) -> Result<(), ProtectError> {
    if o.user.is_empty() && o.owner.is_empty() {
        return Err(ProtectError::NoPassword);
    }
    let (user, owner) = (nfkc(o.user), nfkc(o.owner));
    if user.len() > MAX_PASSWORD_BYTES {
        return Err(ProtectError::TooLong { owner: false });
    }
    if owner.len() > MAX_PASSWORD_BYTES {
        return Err(ProtectError::TooLong { owner: true });
    }
    // chủ file = người có mật khẩu chủ; nếu trùng/thiếu thì người mở file cũng là chủ và hạn chế vô nghĩa
    if o.perms.restricted() && (owner.is_empty() || *owner == *user) {
        return Err(ProtectError::NeedOwner);
    }
    Ok(())
}

/// Bảo đảm trailer có `/ID` (spec bắt buộc cho file mã hoá; lopdf không tự thêm).
fn ensure_id(doc: &mut Document) -> Result<(), ProtectError> {
    if doc.trailer.get(b"ID").is_ok() {
        return Ok(());
    }
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|_| fail("Không lấy được số ngẫu nhiên từ hệ điều hành"))?;
    let s = || Object::String(id.to_vec(), StringFormat::Hexadecimal);
    doc.trailer.set("ID", Object::Array(vec![s(), s()]));
    Ok(())
}

/// Mã hoá một PDF (dạng byte, chưa mã hoá) bằng AES-256 V5/R6. Trả về byte của PDF mới.
pub fn encrypt_pdf_bytes(src: &[u8], o: &EncryptOptions) -> Result<Vec<u8>, ProtectError> {
    validate(o)?;
    let mut doc =
        Document::load_mem(src).map_err(|e| fail(format!("Không đọc được PDF để mã hoá: {e}")))?;
    if doc.is_encrypted() {
        return Err(fail("PDF nguồn đã có mật khẩu"));
    }
    ensure_id(&mut doc)?;

    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|_| fail("Không lấy được số ngẫu nhiên từ hệ điều hành"))?;
    let filters: BTreeMap<Vec<u8>, Arc<dyn CryptFilter>> = BTreeMap::from([(
        b"StdCF".to_vec(),
        Arc::new(Aes256CryptFilter) as Arc<dyn CryptFilter>,
    )]);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: filters,
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: o.effective_owner(),
        user_password: o.user,
        permissions: o.perms.to_lopdf(),
    });
    key.zeroize();
    let state = state.map_err(|e| fail(format!("Không tạo được thông số mã hoá: {e}")))?;

    doc.encrypt(&state)
        .map_err(|e| fail(format!("Không mã hoá được: {e}")))?;
    let mut out = Vec::with_capacity(src.len() + 4096);
    doc.save_to(&mut out)
        .map_err(|e| fail(format!("Không ghi được PDF đã mã hoá: {e}")))?;
    Ok(out)
}

/// Byte PDF CHƯA mã hoá của tài liệu đang mở (gồm cả thay đổi chưa lưu). Tài liệu mở bằng mật khẩu thì
/// PDFium lưu lại vẫn mã hoá kiểu cũ, nên chép trang sang tài liệu mới (giữ mục lục, mất siêu dữ liệu cấp tài liệu).
fn plain_bytes(ed: &Editor) -> Result<Vec<u8>, ProtectError> {
    if ed.encrypted {
        let n = ed.page_count();
        if n == 0 {
            return Err(fail("Tài liệu không có trang nào"));
        }
        let all: Vec<usize> = (0..n).collect();
        let bytes = ed
            .pages_to_bytes(&all)
            .map_err(|e| fail(format!("{e:#}")))?;
        Ok(copy_outline(ed, bytes))
    } else {
        ed.to_bytes()
            .map(|(b, _)| b)
            .map_err(|e| fail(format!("Không lưu được tài liệu: {e}")))
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Tài liệu có chữ ký số không: xét cả bản lưu trong bộ nhớ (`plain`) lẫn file gốc trên đĩa (nếu còn đọc được).
/// Trả về `Some(certified)`; chữ ký chứng nhận (`/DocMDP`) cấm mọi thay đổi.
fn signature_state(ed: &Editor, plain: &[u8]) -> Option<bool> {
    let disk = ed.path.as_deref().and_then(|p| std::fs::read(p).ok());
    let mut signed = false;
    let mut certified = false;
    for b in std::iter::once(plain).chain(disk.as_deref()) {
        if crate::sign::has_signature(b) {
            signed = true;
            certified |= contains(b, b"/DocMDP");
        }
    }
    signed.then_some(certified)
}

/// Lưu bản ĐÃ ĐẶT MẬT KHẨU của tài liệu đang mở vào `target` (file mới, qua file tạm rồi đổi tên).
/// Không đổi `path`/`dirty` của tài liệu đang mở. Người gọi phải bảo đảm `target` không phải file gốc.
pub fn save_protected_copy(
    ed: &Editor,
    target: &Path,
    o: &EncryptOptions,
) -> Result<(), ProtectError> {
    validate(o)?;
    let plain = plain_bytes(ed)?;
    // Chính sách (WO-7d): mã hoá phải ghi lại toàn bộ file nên chữ ký số KHÔNG còn hợp lệ ở bản mới (file gốc
    // vẫn nguyên vì ta luôn ghi file mới). Vì vậy bắt xác nhận rõ ràng; chưa xác nhận thì không ghi gì cả.
    let signed = if o.accept_signature_loss {
        None
    } else {
        signature_state(ed, &plain)
    };
    if let Some(certified) = signed {
        return Err(ProtectError::Signed { certified });
    }
    let enc = encrypt_pdf_bytes(&plain, o)?;
    write_atomic(target, &enc).map_err(|e| fail(format!("{e:#}")))
}
