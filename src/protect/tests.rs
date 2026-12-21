use super::*;
use crate::engine::{Editor, init_pdfium};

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
    // `/Encrypt` phải trỏ tới từ điển (số đối tượng hoặc `<<`); khoảng trắng/xuống dòng ở giữa vẫn được
    assert!(looks_encrypted(b"/Encrypt\n12 0 R"));
    assert!(looks_encrypted(b"/EncryptMetadata false /Encrypt 5 0 R"));
    // chữ thường trong nội dung/chuỗi không bị nhận nhầm là file mã hoá
    assert!(!looks_encrypted(b"BT (about /Encrypt (x) usage) Tj ET"));
    assert!(!looks_encrypted(b"% /Encrypt"));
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

// ------------------------------------------------------------------ 7c: đặt mật khẩu (AES-256 V5/R6)

use unicode_normalization::UnicodeNormalization;

/// Dựng PDF 1 trang chứa chữ "Hello", xref cổ điển, CỐ Ý không có `/ID` trong trailer.
/// `page_extra`: khoá thêm vào từ điển trang; `extra`: các đối tượng thêm (đánh số từ 6).
fn build_pdf(page_extra: &str, extra: &[String]) -> Vec<u8> {
    let content = "BT /F1 24 Tf 20 100 Td (Hello) Tj ET";
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> {page_extra}>>"
        ),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    objs.extend(extra.iter().cloned());
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in &offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn minimal_pdf() -> Vec<u8> {
    build_pdf("", &[])
}

/// PDF có một trường chữ ký ĐÃ KÝ (chỉ về cấu trúc: `/ByteRange` + `/Contents` mà `sign::has_signature` nhận ra),
/// với widget nằm trong `/Annots` của trang nên PDFium vẫn giữ khi lưu lại. `certified` thêm tham chiếu `/DocMDP`.
fn signed_pdf(certified: bool) -> Vec<u8> {
    let reference = if certified {
        "/Reference [<< /Type /SigRef /TransformMethod /DocMDP >>] "
    } else {
        ""
    };
    build_pdf(
        "/Annots [6 0 R] ",
        &[
            "<< /Type /Annot /Subtype /Widget /FT /Sig /T (Sig1) /Rect [0 0 0 0] /P 3 0 R /V 7 0 R >>".to_string(),
            format!("<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached {reference}/ByteRange [0 1 2 3] /Contents <00> >>"),
        ],
    )
}

fn has(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle)
}

/// Giá trị `/P` của từ điển `/Encrypt` (nằm giữa `/Filter/Standard` và `/CF`).
fn p_value(bytes: &[u8]) -> i32 {
    let a = bytes
        .windows(16)
        .position(|w| w == b"/Filter/Standard")
        .expect("có từ điển /Encrypt");
    let b = a + bytes[a..]
        .windows(3)
        .position(|w| w == b"/CF")
        .expect("có /CF");
    let p = a + bytes[a..b]
        .windows(3)
        .rposition(|w| w == b"/P ")
        .expect("có /P");
    let digits: String = bytes[p + 3..b]
        .iter()
        .take_while(|c| c.is_ascii_digit() || **c == b'-')
        .map(|&c| c as char)
        .collect();
    digits.parse().expect("/P là số nguyên")
}

fn opts<'a>(user: &'a str, owner: &'a str, perms: Perms) -> EncryptOptions<'a> {
    EncryptOptions {
        user,
        owner,
        perms,
        accept_signature_loss: false,
    }
}

fn opts_ack<'a>(user: &'a str, owner: &'a str) -> EncryptOptions<'a> {
    EncryptOptions {
        accept_signature_loss: true,
        ..opts(user, owner, Perms::default())
    }
}

#[test]
fn validate_rejects_empty_too_long_and_pointless_restrictions() {
    let all = Perms::default();
    let no_print = Perms {
        print: false,
        ..Perms::default()
    };
    assert!(!all.restricted() && no_print.restricted());

    // cần ít nhất một mật khẩu
    assert_eq!(validate(&opts("", "", all)), Err(ProtectError::NoPassword));
    assert!(validate(&opts("u", "", all)).is_ok());
    assert!(validate(&opts("", "o", all)).is_ok());

    // 127 byte được, 128 byte bị từ chối (mật khẩu mở và mật khẩu chủ)
    assert!(validate(&opts(&"x".repeat(127), "", all)).is_ok());
    assert_eq!(
        validate(&opts(&"x".repeat(128), "", all)),
        Err(ProtectError::TooLong { owner: false })
    );
    assert_eq!(
        validate(&opts("u", &"x".repeat(128), all)),
        Err(ProtectError::TooLong { owner: true })
    );

    // tính theo BYTE UTF-8: 'ậ' (U+1EAD) chiếm 3 byte -> 43 ký tự = 129 byte
    let a = '\u{1EAD}';
    assert!(validate(&opts(&a.to_string().repeat(42), "", all)).is_ok());
    assert_eq!(
        validate(&opts(&a.to_string().repeat(43), "", all)),
        Err(ProtectError::TooLong { owner: false })
    );

    // tính SAU khi chuẩn hoá NFKC: U+212B (3 byte) -> U+00C5 (2 byte)
    let angstrom = '\u{212B}';
    assert!(validate(&opts(&angstrom.to_string().repeat(63), "", all)).is_ok());
    assert_eq!(
        validate(&opts(&angstrom.to_string().repeat(64), "", all)),
        Err(ProtectError::TooLong { owner: false })
    );

    // hạn chế quyền cần mật khẩu chủ KHÁC mật khẩu mở
    assert_eq!(
        validate(&opts("u", "", no_print)),
        Err(ProtectError::NeedOwner)
    );
    assert_eq!(
        validate(&opts("u", "u", no_print)),
        Err(ProtectError::NeedOwner)
    );
    assert!(validate(&opts("u", "o", no_print)).is_ok());
    assert!(validate(&opts("", "o", no_print)).is_ok());
}

#[test]
fn encrypted_bytes_are_v5_r6_with_id_and_permissions() {
    let src = minimal_pdf();
    assert!(!has(&src, b"/ID"), "nguồn thử phải không có /ID");

    let all = encrypt_pdf_bytes(&src, &opts("u-1", "o-1", Perms::default())).expect("mã hoá");
    assert!(all.starts_with(b"%PDF-"));
    assert!(looks_encrypted(&all));
    for needle in [
        &b"/V 5"[..],
        b"/R 6",
        b"/AESV3",
        b"/StmF/StdCF",
        b"/StrF/StdCF",
        b"/OE(",
        b"/UE(",
        b"/Perms(",
    ] {
        assert!(
            has(&all, needle),
            "thiếu {}",
            String::from_utf8_lossy(needle)
        );
    }
    assert!(has(&all, b"/ID"), "phải tự thêm /ID khi nguồn thiếu");
    assert!(!has(&all, b"Hello"), "nội dung trang phải được mã hoá");

    // quyền: bỏ in và sao chép, giữ sửa + chú thích
    let perms = Perms {
        print: false,
        copy: false,
        modify: true,
        annotate: true,
    };
    let r = encrypt_pdf_bytes(&src, &opts("u-1", "o-1", perms)).expect("mã hoá có hạn chế");
    let (pa, pr) = (p_value(&all), p_value(&r));
    assert_ne!(pa & (1 << 2), 0, "mặc định cho in");
    assert_ne!(pa & (1 << 4), 0, "mặc định cho sao chép");
    assert_eq!(pr & (1 << 2), 0, "đã tắt in");
    assert_eq!(pr & (1 << 4), 0, "đã tắt sao chép");
    assert_ne!(pr & (1 << 3), 0, "vẫn cho sửa");
    assert_ne!(pr & (1 << 5), 0, "vẫn cho chú thích");

    // lỗi đầu vào bị chặn trước khi mã hoá
    assert_eq!(
        encrypt_pdf_bytes(&src, &opts("", "", Perms::default())).unwrap_err(),
        ProtectError::NoPassword
    );
    assert!(matches!(
        encrypt_pdf_bytes(&src, &opts(&"x".repeat(128), "", Perms::default())),
        Err(ProtectError::TooLong { .. })
    ));
    // không mã hoá chồng lên file đã mã hoá, không panic với dữ liệu hỏng
    assert!(encrypt_pdf_bytes(FIXTURE, &opts("u", "o", Perms::default())).is_err());
    assert!(encrypt_pdf_bytes(b"khong phai pdf", &opts("u", "o", Perms::default())).is_err());
}

// ------------------------------------------------------------------ 7d: ranh giới ký số <-> mã hoá

#[test]
fn signed_fixture_is_recognised_and_signing_refuses_encrypted_output() {
    // bộ dựng thử đúng như `sign::has_signature` kỳ vọng
    assert!(crate::sign::has_signature(&signed_pdf(false)));
    assert!(!crate::sign::has_signature(&minimal_pdf()));
    assert!(has(&signed_pdf(true), b"/DocMDP") && !has(&signed_pdf(false), b"/DocMDP"));

    // bản PdfEdit mã hoá ra phải bị chốt chặn ký số từ chối đúng lý do "mã hoá"
    let enc =
        encrypt_pdf_bytes(&minimal_pdf(), &opts("u-1", "o-1", Perms::default())).expect("mã hoá");
    assert_eq!(
        crate::sign::check_signable(&enc).unwrap_err(),
        crate::sign::SignError::Encrypted
    );
    // còn file thường chưa mã hoá thì ký được
    assert!(crate::sign::check_signable(&minimal_pdf()).is_ok());

    // lỗi chính sách có thông điệp riêng, không lộ gì
    for e in [
        ProtectError::Signed { certified: false },
        ProtectError::Signed { certified: true },
    ] {
        assert!(e.to_string().contains("chữ ký"));
    }
}

fn first_page_text(doc: &crate::engine::Doc) -> String {
    let page = doc.pages().get(0).expect("trang đầu");
    let text = page.text().expect("văn bản trang");
    text.all()
}

/// Một test duy nhất cho phần cần PDFium của 7c/7d (xem ghi chú ở test 7a).
#[test]
fn encrypt_v5_r6_then_pdfium_opens_and_content_matches() {
    let Ok(pdfium) = init_pdfium() else {
        eprintln!("bỏ qua: không nạp được PDFium");
        return;
    };
    let src = minimal_pdf();
    let plain = load(pdfium, src.clone(), None).expect("nguồn mở được");
    assert_eq!(first_page_text(&plain).trim(), "Hello");

    // 1. có cả hai mật khẩu: không mật khẩu / sai bị từ chối; mật khẩu mở và mật khẩu chủ đều mở được, nội dung khớp
    let enc = encrypt_pdf_bytes(&src, &opts("u-1234", "o-5678", Perms::default())).expect("mã hoá");
    let e = load(pdfium, enc.clone(), None).expect_err("phải cần mật khẩu");
    assert_eq!(
        password_required(&e),
        Some(PasswordRequired { wrong: false })
    );
    let e = load(pdfium, enc.clone(), Some("sai-roi")).expect_err("sai mật khẩu");
    assert_eq!(
        password_required(&e),
        Some(PasswordRequired { wrong: true })
    );
    for pw in ["u-1234", "o-5678"] {
        let d = load(pdfium, enc.clone(), Some(pw)).expect("đúng mật khẩu");
        assert_eq!(d.pages().len(), 1);
        assert_eq!(
            first_page_text(&d).trim(),
            "Hello",
            "nội dung sau giải mã phải khớp"
        );
    }

    // 2. chỉ mật khẩu mở (chủ để trống): mật khẩu RỖNG không được mở file (không có lỗ hổng "chủ rỗng")
    let enc = encrypt_pdf_bytes(&src, &opts("only-user", "", Perms::default())).expect("mã hoá");
    assert!(
        load(pdfium, enc.clone(), None).is_err(),
        "mật khẩu rỗng không được mở file"
    );
    assert!(load(pdfium, enc.clone(), Some("")).is_err());
    assert!(load(pdfium, enc, Some("only-user")).is_ok());

    // 3. chỉ mật khẩu chủ + hạn chế quyền: ai cũng mở được, mật khẩu chủ cũng mở được
    let perms = Perms {
        print: false,
        copy: false,
        ..Perms::default()
    };
    let enc = encrypt_pdf_bytes(&src, &opts("", "owner-pw", perms)).expect("mã hoá");
    assert_eq!(
        first_page_text(&load(pdfium, enc.clone(), None).expect("mở tự do")).trim(),
        "Hello"
    );
    assert!(load(pdfium, enc, Some("owner-pw")).is_ok());

    // 4. mật khẩu tiếng Việt: dạng dựng sẵn (NFC) mở được; gõ dạng dấu tách rời (NFD) vẫn mở được nhờ thử lại bằng NFKC
    let nfc: String = "mậtKhẩu1".nfc().collect();
    let nfd: String = nfc.nfd().collect();
    assert_ne!(nfc, nfd);
    let enc = encrypt_pdf_bytes(&src, &opts(&nfc, "chủ-sở-hữu", Perms::default())).expect("mã hoá");
    assert!(load(pdfium, enc.clone(), Some(nfc.as_str())).is_ok());
    assert!(
        load(pdfium, enc.clone(), Some(nfd.as_str())).is_ok(),
        "NFD phải mở được qua NFKC"
    );
    let e = load(pdfium, enc, Some("matkhau1")).expect_err("sai mật khẩu");
    assert_eq!(
        password_required(&e),
        Some(PasswordRequired { wrong: true })
    );

    // 5. Editor: tài liệu thường -> bản có mật khẩu (file mới); tài liệu đang mở KHÔNG đổi
    let dir = temp_dir("c");
    let mut blank = Editor::new_empty(pdfium).expect("tài liệu mới");
    blank.insert_blank(0).expect("trang trắng");
    let t1 = dir.join("blank_protected.pdf");
    save_protected_copy(&blank, &t1, &opts("pw-blank", "", Perms::default()))
        .expect("lưu bản có mật khẩu");
    let b = std::fs::read(&t1).expect("đọc");
    assert!(looks_encrypted(&b) && has(&b, b"/ID"));
    assert!(load(pdfium, b.clone(), None).is_err());
    assert_eq!(
        load(pdfium, b, Some("pw-blank"))
            .expect("mở lại")
            .pages()
            .len(),
        1
    );
    assert!(blank.path.is_none() && !blank.encrypted);

    // 6. vòng: mở file mã hoá bằng mật khẩu cũ -> đặt mật khẩu MỚI -> mở bằng mật khẩu mới -> gỡ mật khẩu -> mở không cần mật khẩu
    let old = dir.join("old.pdf");
    std::fs::write(&old, FIXTURE).expect("ghi fixture");
    let ed = Editor::open_with_password(pdfium, &old, Some(PW)).expect("mở bằng mật khẩu cũ");
    assert!(ed.encrypted);
    let t2 = dir.join("rekeyed.pdf");
    save_protected_copy(&ed, &t2, &opts("mat-khau-moi", "chu-moi", Perms::default()))
        .expect("đặt mật khẩu mới");
    assert_eq!(
        ed.path.as_deref(),
        Some(old.as_path()),
        "tài liệu đang mở không đổi"
    );
    let b = std::fs::read(&t2).expect("đọc");
    assert!(load(pdfium, b.clone(), None).is_err());
    assert!(
        load(pdfium, b.clone(), Some(PW)).is_err(),
        "mật khẩu cũ không còn mở được bản mới"
    );
    let d = load(pdfium, b, Some("mat-khau-moi")).expect("mở bằng mật khẩu mới");
    assert_eq!(first_page_text(&d).trim(), "Hello");

    let ed2 =
        Editor::open_with_password(pdfium, &t2, Some("mat-khau-moi")).expect("mở lại bằng Editor");
    let t3 = dir.join("unlocked.pdf");
    save_unprotected_copy(&ed2, &t3).expect("gỡ mật khẩu");
    let b = std::fs::read(&t3).expect("đọc");
    assert!(!looks_encrypted(&b));
    assert_eq!(
        first_page_text(&load(pdfium, b, None).expect("mở không cần mật khẩu")).trim(),
        "Hello"
    );

    // 7. đầu vào sai bị chặn và KHÔNG tạo file
    let t4 = dir.join("never.pdf");
    assert_eq!(
        save_protected_copy(&blank, &t4, &opts("", "", Perms::default())),
        Err(ProtectError::NoPassword)
    );
    assert!(matches!(
        save_protected_copy(&blank, &t4, &opts(&"x".repeat(128), "", Perms::default())),
        Err(ProtectError::TooLong { .. })
    ));
    assert!(!t4.exists());

    // 8. (7d) tài liệu CÓ CHỮ KÝ SỐ: chưa xác nhận thì không ghi gì; xác nhận rồi thì ghi bản mới, file gốc vẫn nguyên
    for certified in [false, true] {
        let name = if certified { "certified" } else { "signed" };
        let sp = dir.join(format!("{name}.pdf"));
        let original = signed_pdf(certified);
        std::fs::write(&sp, &original).expect("ghi file đã ký");
        let ed = Editor::open(pdfium, &sp).expect("mở file đã ký");
        let out = dir.join(format!("{name}_protected.pdf"));

        assert_eq!(
            save_protected_copy(&ed, &out, &opts("pw-ky", "", Perms::default())),
            Err(ProtectError::Signed { certified }),
            "chưa xác nhận thì phải bị chặn"
        );
        assert!(!out.exists(), "chưa xác nhận thì không được ghi file");
        // hạn chế quyền sai vẫn bị báo lỗi mật khẩu trước, không phải lỗi chữ ký
        assert_eq!(
            save_protected_copy(&ed, &out, &opts("", "", Perms::default())),
            Err(ProtectError::NoPassword)
        );

        save_protected_copy(&ed, &out, &opts_ack("pw-ky", "")).expect("đã xác nhận mất chữ ký");
        let b = std::fs::read(&out).expect("đọc bản mã hoá");
        assert!(looks_encrypted(&b));
        assert_eq!(
            load(pdfium, b.clone(), Some("pw-ky"))
                .expect("mở bằng mật khẩu")
                .pages()
                .len(),
            1
        );
        // ranh giới: bản mã hoá không ký thêm được (mã hoá + ký chưa hỗ trợ)
        let refusal = crate::sign::check_signable(&b).unwrap_err();
        if certified {
            // `/DocMDP` (tên, không bị mã hoá) vẫn còn trong file nên lý do có thể là "chứng nhận"; vẫn là từ chối
            assert!(matches!(
                refusal,
                crate::sign::SignError::Encrypted | crate::sign::SignError::Certified
            ));
        } else {
            assert_eq!(refusal, crate::sign::SignError::Encrypted);
        }
        assert_eq!(
            std::fs::read(&sp).expect("đọc lại file gốc"),
            original,
            "file gốc không bị đụng tới"
        );

        // chữ ký vẫn bị phát hiện khi file gốc trên đĩa không còn (chỉ còn bản trong bộ nhớ)
        std::fs::remove_file(&sp).expect("xoá file gốc");
        assert!(
            matches!(
                save_protected_copy(
                    &ed,
                    &dir.join("never2.pdf"),
                    &opts("pw-ky", "", Perms::default())
                ),
                Err(ProtectError::Signed { .. })
            ),
            "phải phát hiện chữ ký qua bản lưu trong bộ nhớ khi file gốc không còn"
        );
        assert!(!dir.join("never2.pdf").exists());
    }

    let _ = std::fs::remove_dir_all(&dir);
}
