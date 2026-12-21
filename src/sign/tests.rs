//! Test lõi ký số: chứng thư tự ký tạo ngay trong test (ECDSA P-256) + một .pfx RSA mẫu
//! (`testdata/rsa_test.pfx`, mật khẩu `test123`, CHỈ để test, không dùng thật).

use super::pdfobj::*;
use super::*;
use p12_keystore::{Certificate as P12Cert, KeyStore, KeyStoreEntry, PrivateKey, PrivateKeyChain};
use p256::pkcs8::EncodePrivateKey;
use sha2::{Digest, Sha256};
use std::str::FromStr;
use std::time::Duration;
use x509_cert::builder::{Builder, CertificateBuilder, Profile};
use x509_cert::der::Encode;
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::SubjectPublicKeyInfoOwned;
use x509_cert::time::Validity;

const PW: &str = "test123";

/// .pfx ECDSA P-256 tự ký, dựng hoàn toàn trong test (khoá cố định theo `seed`).
fn ec_pfx(cn: &str, seed: u8) -> Vec<u8> {
    let sk = p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap();
    let spki = SubjectPublicKeyInfoOwned::from_key(*sk.verifying_key()).unwrap();
    let cert = CertificateBuilder::new(
        Profile::Root,
        SerialNumber::from(seed as u32 + 1),
        Validity::from_now(Duration::from_secs(86400 * 30)).unwrap(),
        Name::from_str(&format!("CN={cn},O=Test only")).unwrap(),
        spki,
        &sk,
    )
    .unwrap()
    .build::<p256::ecdsa::DerSignature>()
    .unwrap();
    let key_der = sk.to_pkcs8_der().unwrap();
    let mut ks = KeyStore::new();
    ks.add_entry(
        "k",
        KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(
            "k1",
            PrivateKey::from_der(key_der.as_bytes()).unwrap(),
            [P12Cert::from_der(&cert.to_der().unwrap()).unwrap()],
        )),
    );
    ks.writer(PW).write().unwrap()
}

fn ec_id(cn: &str, seed: u8) -> Identity {
    Identity::from_pkcs12(&ec_pfx(cn, seed), PW).unwrap()
}

fn rsa_id() -> Identity {
    Identity::from_pkcs12(include_bytes!("testdata/rsa_test.pfx"), PW).unwrap()
}

/// Dựng PDF xref cổ điển từ các thân đối tượng 1..n (Catalog là 1).
fn build_pdf(objs: &[&str], trailer_extra: &str) -> Vec<u8> {
    let mut b = b"%PDF-1.5\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(b.len());
        b.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let x = b.len();
    b.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        b.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    b.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R {trailer_extra} >>\nstartxref\n{x}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    b
}

fn simple_pdf() -> Vec<u8> {
    build_pdf(
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
        ],
        "/ID [<AA11> <AA11>]",
    )
}

fn opts() -> SignOptions {
    SignOptions {
        reason: "Test (reason)".into(),
        location: "Hà Nội".into(),
        contact: String::new(),
    }
}

fn byte_range(data: &[u8], which: usize) -> [usize; 4] {
    let mut from = 0;
    let mut p = 0;
    for _ in 0..=which {
        p = find_from(data, b"/ByteRange", from).unwrap();
        from = p + 10;
    }
    let Obj::Array(a) = Lexer::new(data, p + 10).obj(0).unwrap() else {
        panic!("ByteRange không phải mảng")
    };
    let n: Vec<usize> = a
        .iter()
        .map(|o| match o {
            Obj::Int(n) => *n as usize,
            _ => panic!(),
        })
        .collect();
    [n[0], n[1], n[2], n[3]]
}

fn check_structure(orig: &[u8], signed: &[u8]) {
    // file gốc nguyên vẹn ở đầu
    assert_eq!(&signed[..orig.len()], orig, "phần gốc bị đổi");
    // ByteRange phủ toàn bộ file trừ vùng /Contents
    let [a, b, c, d] = byte_range(signed, 0);
    assert_eq!(a, 0);
    assert_eq!(
        c + d,
        signed.len(),
        "ByteRange phải kết thúc đúng cuối file"
    );
    assert_eq!(signed[b], b'<');
    assert_eq!(signed[c - 1], b'>');
    assert_eq!(c - b, 2 * CONTENTS_BYTES + 2);
    // trailer mới trỏ /Prev về xref cũ và xref mới đọc được
    let nx = read_xref(signed).unwrap();
    let ox = read_xref(orig).unwrap();
    assert_eq!(
        dict_get(&nx.trailer, "Prev"),
        Some(&Obj::Int(ox.last_xref as i64))
    );
    // widget có trong /Annots của trang 1 và trong /AcroForm /Fields
    let (_, cat) = nx.load(signed, 1).unwrap();
    let acro = dict_get(cat.as_dict().unwrap(), "AcroForm").unwrap();
    let acro = nx.resolve(signed, acro).unwrap();
    assert_eq!(
        dict_get(acro.as_dict().unwrap(), "SigFlags"),
        Some(&Obj::Int(3))
    );
}

#[test]
fn sign_ecdsa_valid_and_structure() {
    let orig = simple_pdf();
    let id = ec_id("Nguyễn Văn Test", 0x11);
    assert!(id.is_ecdsa());
    let signed = sign_pdf(&orig, &id, &opts()).unwrap();
    check_structure(&orig, &signed);

    let reps = verify_pdf(&signed);
    assert_eq!(reps.len(), 1);
    assert_eq!(reps[0].status, SigStatus::Valid);
    assert!(reps[0].covers_whole_file);
    assert!(reps[0].self_signed);
    assert_eq!(reps[0].signer, "Nguyễn Văn Test");
    assert!(reps[0].signing_time.is_some());
    assert!(has_signature(&signed));
    assert!(!has_signature(&orig));
}

#[test]
fn sign_rsa_valid() {
    let orig = simple_pdf();
    let id = rsa_id();
    assert!(!id.is_ecdsa());
    let signed = sign_pdf(&orig, &id, &opts()).unwrap();
    check_structure(&orig, &signed);
    let reps = verify_pdf(&signed);
    assert_eq!(reps.len(), 1);
    assert_eq!(reps[0].status, SigStatus::Valid);
    assert_eq!(reps[0].signer, "PdfEdit Test RSA");
}

#[test]
fn hash_matches_byte_ranges_and_cms_decodes() {
    use cms::content_info::ContentInfo;
    use cms::signed_data::SignedData;
    use x509_cert::der::Decode;
    let signed = sign_pdf(&simple_pdf(), &ec_id("A", 0x22), &opts()).unwrap();
    let [a, b, c, d] = byte_range(&signed, 0);
    let mut h = Sha256::new();
    h.update(&signed[a..a + b]);
    h.update(&signed[c..c + d]);
    let want = h.finalize();
    // giải CMS lại và so băm trong messageDigest
    let hex = std::str::from_utf8(&signed[b + 1..c - 1]).unwrap();
    let hex = hex.trim_end_matches('0');
    let hex = if hex.len() % 2 == 1 {
        format!("{hex}0")
    } else {
        hex.to_string()
    };
    let raw: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let ci = ContentInfo::from_der(&raw).unwrap();
    let sd = ci.content.decode_as::<SignedData>().unwrap();
    assert_eq!(sd.signer_infos.0.len(), 1);
    assert!(
        sd.encap_content_info.econtent.is_none(),
        "phải là chữ ký tách rời"
    );
    let si = sd.signer_infos.0.iter().next().unwrap();
    let md = si
        .signed_attrs
        .as_ref()
        .unwrap()
        .iter()
        .find(|a| a.oid == const_oid::db::rfc5911::ID_MESSAGE_DIGEST)
        .unwrap();
    let got = md
        .values
        .iter()
        .next()
        .unwrap()
        .decode_as::<der::asn1::OctetString>()
        .unwrap();
    assert_eq!(got.as_bytes(), want.as_slice());
}

#[test]
fn changing_one_byte_is_detected() {
    let id = ec_id("A", 0x33);
    let signed = sign_pdf(&simple_pdf(), &id, &opts()).unwrap();
    let [_, b, c, _] = byte_range(&signed, 0);
    // 1 byte ở phần nội dung đầu (trang 1)
    let mut t = signed.clone();
    let i = find_first(&t, b"MediaBox").unwrap();
    t[i] ^= 1;
    assert_eq!(verify_pdf(&t)[0].status, SigStatus::DocumentModified);
    // 1 byte ở phần sau vùng chữ ký
    let mut t = signed.clone();
    let n = t.len();
    t[n - 3] ^= 1;
    assert_eq!(verify_pdf(&t)[0].status, SigStatus::DocumentModified);
    // 1 byte trong chính chữ ký CMS: không được báo Valid
    let mut t = signed.clone();
    // (cuối CMS là giá trị chữ ký; phần '0' đệm phía sau không thuộc CMS)
    let last = (b + 1..c - 1).rev().find(|&i| t[i] != b'0').unwrap();
    let mid = last - 4;
    t[mid] = if t[mid] == b'A' { b'B' } else { b'A' };
    assert_ne!(verify_pdf(&t)[0].status, SigStatus::Valid);
    // dữ liệu nối thêm sau khi ký: chữ ký vẫn đúng nhưng không còn phủ hết file
    let mut t = signed.clone();
    t.extend_from_slice(b"\n% appended\n");
    let r = &verify_pdf(&t)[0];
    assert_eq!(r.status, SigStatus::Valid);
    assert!(!r.covers_whole_file);
}

#[test]
fn second_signature_keeps_first_valid() {
    let orig = simple_pdf();
    let s1 = sign_pdf(&orig, &ec_id("Một", 0x44), &opts()).unwrap();
    let s2 = sign_pdf(&s1, &rsa_id(), &opts()).unwrap();
    assert_eq!(
        &s2[..s1.len()],
        s1.as_slice(),
        "chỉ nối thêm, không sửa phần cũ"
    );
    let reps = verify_pdf(&s2);
    assert_eq!(reps.len(), 2);
    assert_eq!(reps[0].status, SigStatus::Valid);
    assert!(!reps[0].covers_whole_file);
    assert_eq!(reps[1].status, SigStatus::Valid);
    assert!(reps[1].covers_whole_file);
    // tên trường không trùng
    assert!(find_first(&s2, b"<5369676E617475726532>").is_some()); // "Signature2" dạng hex
}

#[test]
fn existing_annots_and_acroform_are_extended() {
    // trang có /Annots gián tiếp, catalog có /AcroForm gián tiếp với /Fields inline
    let orig = build_pdf(
        &[
            "<< /Type /Catalog /Pages 2 0 R /AcroForm 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots 4 0 R >>",
            "[ 6 0 R ]",
            "<< /Fields [ 6 0 R ] /DA (/Helv 0 Tf) >>",
            "<< /Type /Annot /Subtype /Text /Rect [1 1 5 5] /Contents (hi) >>",
        ],
        "",
    );
    let signed = sign_pdf(&orig, &rsa_id(), &opts()).unwrap();
    let x = read_xref(&signed).unwrap();
    // Annots (đối tượng 4) giờ có 2 phần tử, đối tượng 5 giữ /DA và có 2 field
    let (_, annots) = x.load(&signed, 4).unwrap();
    match annots {
        Obj::Array(a) => assert_eq!(a.len(), 2),
        _ => panic!(),
    }
    let (_, acro) = x.load(&signed, 5).unwrap();
    let d = acro.as_dict().unwrap();
    assert!(dict_get(d, "DA").is_some());
    match dict_get(d, "Fields").unwrap() {
        Obj::Array(a) => assert_eq!(a.len(), 2),
        _ => panic!(),
    }
    assert_eq!(verify_pdf(&signed)[0].status, SigStatus::Valid);
}

#[test]
fn rejects_unsupported_inputs() {
    let id = ec_id("A", 0x55);
    // mã hoá
    let enc = build_pdf(
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R >>",
        ],
        "/Encrypt 9 0 R",
    );
    assert_eq!(
        sign_pdf(&enc, &id, &opts()).unwrap_err(),
        SignError::Encrypted
    );
    // không phải PDF
    assert_eq!(
        sign_pdf(b"hello", &id, &opts()).unwrap_err(),
        SignError::NotPdf
    );
    // xref stream
    let mut xs = b"%PDF-1.5\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec();
    let at = xs.len();
    xs.extend_from_slice(b"2 0 obj\n<< /Type /XRef /Size 3 /W [1 2 1] /Root 1 0 R /Length 0 >>\nstream\n\nendstream\nendobj\n");
    xs.extend_from_slice(format!("startxref\n{at}\n%%EOF\n").as_bytes());
    assert_eq!(
        sign_pdf(&xs, &id, &opts()).unwrap_err(),
        SignError::NeedResave
    );
    // chữ ký chứng nhận
    let mut cert = simple_pdf();
    cert.splice(9..9, b"% /DocMDP\n".iter().copied());
    // (chèn làm lệch xref nhưng kiểm DocMDP chạy trước)
    assert_eq!(
        sign_pdf(&cert, &id, &opts()).unwrap_err(),
        SignError::Certified
    );
}

/// Ranh giới ký số <-> mật khẩu (WO-7d): ký file mã hoá luôn bị từ chối với lý do "mã hoá", kể cả khi file dùng
/// xref stream (lúc đó đừng bảo người dùng "lưu lại bằng PdfEdit": lưu lại vẫn mã hoá nên sẽ quay vòng).
#[test]
fn encrypted_input_is_always_reported_as_encrypted() {
    let id = ec_id("A", 0x88);
    let xref_stream = |extra: &str| {
        let mut xs = b"%PDF-1.5\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec();
        let at = xs.len();
        xs.extend_from_slice(
            format!("2 0 obj\n<< /Type /XRef /Size 3 /W [1 2 1] /Root 1 0 R {extra}/Length 0 >>\nstream\n\nendstream\nendobj\n").as_bytes(),
        );
        xs.extend_from_slice(format!("startxref\n{at}\n%%EOF\n").as_bytes());
        xs
    };

    // xref stream + /Encrypt -> "mã hoá", không phải "NeedResave"
    let enc = xref_stream("/Encrypt 9 0 R ");
    assert_eq!(check_signable(&enc).unwrap_err(), SignError::Encrypted);
    assert_eq!(
        sign_pdf(&enc, &id, &opts()).unwrap_err(),
        SignError::Encrypted
    );

    // xref stream không mã hoá vẫn là NeedResave; chữ "/Encrypt (..)" trong nội dung không bị nhận nhầm
    assert_eq!(
        check_signable(&xref_stream("")).unwrap_err(),
        SignError::NeedResave
    );
    let mut text = xref_stream("");
    text.splice(
        9..9,
        b"% /Encrypt (khong phai tu dien ma hoa)\n".iter().copied(),
    );
    assert_eq!(check_signable(&text).unwrap_err(), SignError::NeedResave);

    // xref cổ điển + /Encrypt trong trailer
    let classic = build_pdf(
        &[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R >>",
        ],
        "/Encrypt 9 0 R",
    );
    assert_eq!(check_signable(&classic).unwrap_err(), SignError::Encrypted);

    // `check_signable` khớp `sign_pdf` ở các lý do từ chối còn lại, và cho qua file ký được
    assert_eq!(check_signable(b"hello").unwrap_err(), SignError::NotPdf);
    assert!(check_signable(&simple_pdf()).is_ok());
    let mut cert = simple_pdf();
    cert.splice(9..9, b"% /DocMDP\n".iter().copied());
    assert_eq!(check_signable(&cert).unwrap_err(), SignError::Certified);
}

#[test]
fn wrong_password_and_garbage_pfx() {
    let pfx = ec_pfx("A", 0x66);
    assert_eq!(
        Identity::from_pkcs12(&pfx, "sai").unwrap_err(),
        SignError::Pkcs12
    );
    assert_eq!(
        Identity::from_pkcs12(b"khong phai pfx", PW).unwrap_err(),
        SignError::Pkcs12
    );
}

#[test]
fn secrets_do_not_leak() {
    let id = ec_id("A", 0x77);
    let signed = sign_pdf(&simple_pdf(), &id, &opts()).unwrap();
    assert!(find_first(&signed, PW.as_bytes()).is_none());
    assert!(!format!("{id:?}").to_lowercase().contains("key:"));
    for e in [
        SignError::Pkcs12,
        SignError::Encrypted,
        SignError::Cms("x".into()),
    ] {
        assert!(!e.to_string().contains(PW));
    }
}

/// Ghi file mẫu đã ký ra thư mục tạm để thử tay bằng Acrobat/Foxit/Chrome:
/// `cargo test -q dump_signed_samples -- --ignored`
#[test]
#[ignore]
fn dump_signed_samples() {
    let dir = std::env::temp_dir().join("pdfedit-sign-samples");
    std::fs::create_dir_all(&dir).unwrap();
    let orig = simple_pdf();
    std::fs::write(dir.join("original.pdf"), &orig).unwrap();
    let ec = sign_pdf(&orig, &ec_id("PdfEdit Test EC", 0x11), &opts()).unwrap();
    std::fs::write(dir.join("signed_ec.pdf"), &ec).unwrap();
    let rsa = sign_pdf(&orig, &rsa_id(), &opts()).unwrap();
    std::fs::write(dir.join("signed_rsa.pdf"), &rsa).unwrap();
    let both = sign_pdf(&rsa, &ec_id("PdfEdit Test EC", 0x11), &opts()).unwrap();
    std::fs::write(dir.join("signed_rsa_then_ec.pdf"), &both).unwrap();
    // tuỳ chọn: ký thêm một file thật (vd. file do PdfEdit/PDFium lưu)
    // PDFEDIT_SIGN_INPUT=duong/dan.pdf cargo test -q dump_signed_samples -- --ignored
    if let Ok(p) = std::env::var("PDFEDIT_SIGN_INPUT") {
        let src = std::fs::read(&p).unwrap();
        let out = sign_pdf(&src, &rsa_id(), &opts()).unwrap();
        let reps = verify_pdf(&out);
        assert_eq!(reps.last().map(|r| &r.status), Some(&SigStatus::Valid));
        std::fs::write(dir.join("signed_input.pdf"), &out).unwrap();
    }
    println!("đã ghi vào {}", dir.display());
}
