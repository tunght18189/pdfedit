use super::*;
use crate::engine::{init_pdfium, Editor};

/// PDF RC4-128 (R3), mật khẩu mở `abc123`, mật khẩu chủ `owner`, 1 trang chứa chữ "Hello".
/// Tạo bằng `testdata/gen_encrypted.py`.
const FIXTURE: &[u8] = include_bytes!("../../testdata/encrypted-rc4.pdf");
const PW: &str = "abc123";

#[test]
fn detects_encrypt_dictionary() {
    assert!(looks_encrypted(FIXTURE));
    assert!(looks_encrypted(
        b"trailer << /Root 1 0 R /Encrypt<< /V 5 >> >>"
    ));
    assert!(!looks_encrypted(
        b"%PDF-1.4\n1 0 obj<< /Type /Catalog >>endobj"
    ));
    // /EncryptMetadata một mình không phải là từ điển mã hoá
    assert!(!looks_encrypted(b"<< /EncryptMetadata false >>"));
    assert!(!looks_encrypted(b""));
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("pdfedit-wo7a-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tạo thư mục tạm");
    d
}

/// Một test duy nhất cho phần cần PDFium (PDFium nạp một lần, tránh chạy song song). Bỏ qua nếu máy không nạp được PDFium.
#[test]
fn open_with_password_save_keeps_encryption_and_unlock_copy() {
    let Ok(pdfium) = init_pdfium() else {
        eprintln!("bỏ qua: không nạp được PDFium");
        return;
    };

    // 1. mở: không/sai mật khẩu bị từ chối đúng loại lỗi, đúng mật khẩu thì mở được
    let e = load(pdfium, FIXTURE.to_vec(), None).expect_err("phải cần mật khẩu");
    assert_eq!(
        password_required(&e),
        Some(PasswordRequired { wrong: false })
    );
    let e = load(pdfium, FIXTURE.to_vec(), Some("sai-roi")).expect_err("sai mật khẩu");
    assert_eq!(
        password_required(&e),
        Some(PasswordRequired { wrong: true })
    );
    assert_eq!(
        load(pdfium, FIXTURE.to_vec(), Some(PW))
            .expect("đúng mật khẩu")
            .pages()
            .len(),
        1
    );

    // file không mã hoá hỏng không bị nhầm thành "cần mật khẩu"
    let e = load(pdfium, b"khong phai pdf".to_vec(), None).expect_err("file hỏng");
    assert!(password_required(&e).is_none());

    // 2. Editor: mở bằng mật khẩu, lưu thành bản mới vẫn mã hoá
    let dir = temp_dir("rt");
    let src = dir.join("in.pdf");
    std::fs::write(&src, FIXTURE).expect("ghi fixture");

    let e = Editor::open(pdfium, &src)
        .map(|_| ())
        .expect_err("không mật khẩu");
    assert!(password_required(&e).is_some());

    let mut ed = Editor::open_with_password(pdfium, &src, Some(PW)).expect("mở bằng mật khẩu");
    assert!(ed.encrypted);
    assert_eq!(ed.page_count(), 1);

    let saved = dir.join("saved.pdf");
    ed.save(Some(saved.as_path())).expect("lưu");
    let bytes = std::fs::read(&saved).expect("đọc bản đã lưu");
    assert!(
        looks_encrypted(&bytes),
        "lưu file mở bằng mật khẩu phải giữ mã hoá"
    );
    let e = load(pdfium, bytes.clone(), None).expect_err("bản lưu vẫn cần mật khẩu");
    assert_eq!(
        password_required(&e),
        Some(PasswordRequired { wrong: false })
    );
    assert_eq!(
        load(pdfium, bytes, Some(PW))
            .expect("mở lại bằng mật khẩu")
            .pages()
            .len(),
        1
    );

    // 3. gỡ mật khẩu: bản mới không mã hoá, mở không cần mật khẩu, tài liệu đang mở không đổi
    let copy = dir.join("unlocked.pdf");
    save_unprotected_copy(&ed, &copy).expect("lưu bản không mật khẩu");
    let bytes = std::fs::read(&copy).expect("đọc bản gỡ mật khẩu");
    assert!(!looks_encrypted(&bytes));
    assert_eq!(
        load(pdfium, bytes, None)
            .expect("mở không cần mật khẩu")
            .pages()
            .len(),
        1
    );
    assert!(ed.encrypted && ed.path.as_deref() == Some(saved.as_path()) && !ed.dirty);

    // file khác có mật khẩu: báo rõ, không panic
    let e = load_other(pdfium, FIXTURE.to_vec(), &src).expect_err("file có mật khẩu");
    assert!(e.to_string().contains("Gỡ mật khẩu"));

    let _ = std::fs::remove_dir_all(&dir);
}
