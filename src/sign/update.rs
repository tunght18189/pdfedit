//! Ký PDF bằng cập nhật tăng dần (incremental update): giữ nguyên byte của file gốc, chỉ NỐI THÊM
//! đối tượng chữ ký, trường chữ ký (widget), bản ghi lại của Page/Catalog, bảng xref cổ điển và
//! trailer có `/Prev`.

use super::SignError;
use super::identity::Identity;
use super::pdfobj::*;
use sha2::{Digest, Sha256};

/// Chỗ đệm cho `/Contents`: 16 KB (32 KB chữ hex). Đủ cho CMS RSA kèm vài chứng thư.
pub const CONTENTS_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Default)]
pub struct SignOptions {
    pub reason: String,
    pub location: String,
    pub contact: String,
}

/// Chuỗi văn bản PDF: ASCII thuần -> `(…)`, còn lại -> UTF-16BE có BOM dạng hex.
fn pdf_text(s: &str) -> Vec<u8> {
    let plain = s.bytes().all(|b| (0x20..0x7F).contains(&b));
    let mut out = Vec::new();
    if plain {
        out.push(b'(');
        for b in s.bytes() {
            if matches!(b, b'(' | b')' | b'\\') {
                out.push(b'\\');
            }
            out.push(b);
        }
        out.push(b')');
    } else {
        out.extend_from_slice(b"<FEFF");
        for u in s.encode_utf16() {
            out.extend_from_slice(format!("{u:04X}").as_bytes());
        }
        out.push(b'>');
    }
    out
}

/// Thêm `item` vào mảng ở khoá `key` của `dict`. Trả về true nếu chính `dict` đã đổi
/// (mảng nằm trong từ điển); false nếu mảng là đối tượng riêng (đã đưa vào `rw`).
fn add_to_array_entry(
    dict: &mut Vec<(String, Obj)>,
    key: &str,
    item: Obj,
    xref: &Xref,
    data: &[u8],
    rw: &mut Vec<(u32, u16, Obj)>,
) -> Result<bool, SignError> {
    match dict_get(dict, key).cloned() {
        None => {
            dict_set(dict, key, Obj::Array(vec![item]));
            Ok(true)
        }
        Some(Obj::Array(mut a)) => {
            a.push(item);
            dict_set(dict, key, Obj::Array(a));
            Ok(true)
        }
        Some(Obj::Ref(n, _)) => {
            let (g, o) = xref.load(data, n)?;
            match o {
                Obj::Array(mut a) => {
                    a.push(item);
                    rw.push((n, g, Obj::Array(a)));
                    Ok(false)
                }
                _ => Err(SignError::Malformed("mang khong hop le")),
            }
        }
        _ => Err(SignError::Malformed("mang khong hop le")),
    }
}

/// Trang đầu tiên: (số đối tượng, gen, từ điển).
type PageInfo = (u32, u16, Vec<(String, Obj)>);
fn first_page(xref: &Xref, data: &[u8], catalog: &[(String, Obj)]) -> Result<PageInfo, SignError> {
    let mut cur = match dict_get(catalog, "Pages") {
        Some(Obj::Ref(n, _)) => *n,
        _ => return Err(SignError::Malformed("khong co /Pages")),
    };
    for _ in 0..64 {
        let (g, o) = xref.load(data, cur)?;
        let d = match o {
            Obj::Dict(d) => d,
            _ => return Err(SignError::Malformed("trang loi")),
        };
        match dict_get(&d, "Kids") {
            None => return Ok((cur, g, d)),
            Some(k) => {
                let kids = xref.resolve(data, k)?;
                match kids {
                    Obj::Array(a) => match a.first() {
                        Some(Obj::Ref(n, _)) => cur = *n,
                        _ => return Err(SignError::Malformed("khong co trang")),
                    },
                    _ => return Err(SignError::Malformed("/Kids loi")),
                }
            }
        }
    }
    Err(SignError::Malformed("cay trang qua sau"))
}

fn push_obj(out: &mut Vec<u8>, offs: &mut Vec<(u32, u16, usize)>, num: u32, gen_n: u16, o: &Obj) {
    offs.push((num, gen_n, out.len()));
    out.extend_from_slice(format!("{num} {gen_n} obj\n").as_bytes());
    write_obj(o, out);
    out.extend_from_slice(b"\nendobj\n");
}

/// Các điều kiện từ chối chung của việc ký (không cần chứng thư): không phải PDF, có chữ ký chứng nhận,
/// file mã hoá, cấu trúc xref chưa phù hợp. Trả về bảng xref để `sign_pdf` dùng tiếp.
fn precheck(original: &[u8]) -> Result<Xref, SignError> {
    let head = &original[..original.len().min(1024)];
    if find_first(head, b"%PDF-").is_none() {
        return Err(SignError::NotPdf);
    }
    if find_first(original, b"/DocMDP").is_some() {
        return Err(SignError::Certified);
    }
    match read_xref(original) {
        // file mã hoá dùng xref stream phải báo "mã hoá", không phải "lưu lại bằng PdfEdit": lưu lại bằng
        // PdfEdit vẫn giữ mã hoá nên người dùng sẽ quay vòng. Ký file mã hoá không được hỗ trợ (WO-7d).
        Err(SignError::NeedResave) if crate::protect::looks_encrypted(original) => {
            Err(SignError::Encrypted)
        }
        r => r,
    }
}

/// Kiểm tra nhanh `original` có ký được không (cùng các điều kiện từ chối với `sign_pdf`). Gọi TRƯỚC khi đọc
/// chứng thư/mật khẩu để người dùng nhận đúng lý do, không bị lỗi mật khẩu che mất.
pub fn check_signable(original: &[u8]) -> Result<(), SignError> {
    precheck(original).map(|_| ())
}

/// Ký `original` (nội dung file PDF đã lưu trên đĩa) và trả về file mới = file gốc + bản cập nhật.
pub fn sign_pdf(original: &[u8], id: &Identity, opts: &SignOptions) -> Result<Vec<u8>, SignError> {
    let xref = precheck(original)?;
    let root_ref = match dict_get(&xref.trailer, "Root") {
        Some(Obj::Ref(n, g)) => (*n, *g),
        _ => return Err(SignError::Malformed("khong co /Root")),
    };
    let (root_gen, catalog) = xref.load(original, root_ref.0)?;
    let mut catalog = match catalog {
        Obj::Dict(d) => d,
        _ => return Err(SignError::Malformed("catalog loi")),
    };
    let (page_num, page_gen, mut page) = first_page(&xref, original, &catalog)?;

    let n_existing = {
        let mut n = 0usize;
        let mut from = 0;
        while let Some(p) = find_from(original, b"/ByteRange", from) {
            n += 1;
            from = p + 10;
        }
        n
    };
    let sig_num = xref.size.max(1);
    let widget_num = sig_num + 1;
    let new_size = sig_num + 2;
    let widget_ref = Obj::Ref(widget_num, 0);
    let mut rw: Vec<(u32, u16, Obj)> = Vec::new();

    // Page: thêm widget vào /Annots
    if add_to_array_entry(
        &mut page,
        "Annots",
        widget_ref.clone(),
        &xref,
        original,
        &mut rw,
    )? {
        rw.push((page_num, page_gen, Obj::Dict(page)));
    }
    // Catalog: /AcroForm /Fields + /SigFlags
    let (mut acro, acro_indirect) = match dict_get(&catalog, "AcroForm").cloned() {
        None => (Vec::new(), None),
        Some(Obj::Dict(d)) => (d, None),
        Some(Obj::Ref(n, _)) => match xref.load(original, n)? {
            (g, Obj::Dict(d)) => (d, Some((n, g))),
            _ => return Err(SignError::Malformed("AcroForm loi")),
        },
        _ => return Err(SignError::Malformed("AcroForm loi")),
    };
    let fields_inline = add_to_array_entry(
        &mut acro,
        "Fields",
        widget_ref.clone(),
        &xref,
        original,
        &mut rw,
    )?;
    let flags = match dict_get(&acro, "SigFlags") {
        Some(Obj::Int(f)) => *f | 3,
        _ => 3,
    };
    dict_set(&mut acro, "SigFlags", Obj::Int(flags));
    let _ = fields_inline;
    match acro_indirect {
        Some((n, g)) => rw.push((n, g, Obj::Dict(acro))),
        None => {
            dict_set(&mut catalog, "AcroForm", Obj::Dict(acro));
            rw.push((root_ref.0, root_gen, Obj::Dict(catalog)));
        }
    }

    // ------------------------------------------------------------ ghi bản cập nhật
    let mut out = original.to_vec();
    if out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
    let mut offs: Vec<(u32, u16, usize)> = Vec::new();
    for (n, g, o) in &rw {
        push_obj(&mut out, &mut offs, *n, *g, o);
    }

    // đối tượng chữ ký
    offs.push((sig_num, 0, out.len()));
    out.extend_from_slice(
        format!(
            "{sig_num} 0 obj\n<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange "
        )
        .as_bytes(),
    );
    let br_pos = out.len();
    out.extend_from_slice(b"[0 0000000000 0000000000 0000000000]");
    out.extend_from_slice(b" /Contents ");
    let c_start = out.len();
    out.push(b'<');
    out.extend(std::iter::repeat_n(b'0', CONTENTS_BYTES * 2));
    out.push(b'>');
    let c_end = out.len();
    let now = chrono::Utc::now()
        .format("D:%Y%m%d%H%M%S+00'00'")
        .to_string();
    out.extend_from_slice(b" /M ");
    out.extend_from_slice(&pdf_text(&now));
    for (k, v) in [
        ("Name", id.common_name.as_str()),
        ("Reason", opts.reason.as_str()),
        ("Location", opts.location.as_str()),
        ("ContactInfo", opts.contact.as_str()),
    ] {
        if !v.is_empty() {
            out.extend_from_slice(format!(" /{k} ").as_bytes());
            out.extend_from_slice(&pdf_text(v));
        }
    }
    out.extend_from_slice(b" >>\nendobj\n");

    // trường chữ ký (widget, vô hình)
    let field_name = format!("Signature{}", n_existing + 1);
    let widget = Obj::Dict(vec![
        ("Type".into(), Obj::Name("Annot".into())),
        ("Subtype".into(), Obj::Name("Widget".into())),
        ("FT".into(), Obj::Name("Sig".into())),
        ("T".into(), Obj::Str(field_name.into_bytes())),
        ("V".into(), Obj::Ref(sig_num, 0)),
        ("F".into(), Obj::Int(132)),
        (
            "Rect".into(),
            Obj::Array(vec![Obj::Int(0), Obj::Int(0), Obj::Int(0), Obj::Int(0)]),
        ),
        ("P".into(), Obj::Ref(page_num, page_gen)),
    ]);
    push_obj(&mut out, &mut offs, widget_num, 0, &widget);

    // bảng xref cổ điển (chỉ các đối tượng mới/ghi lại) + trailer /Prev
    let xref_pos = out.len();
    offs.sort_by_key(|e| e.0);
    out.extend_from_slice(b"xref\n");
    let mut i = 0;
    while i < offs.len() {
        let mut j = i;
        while j + 1 < offs.len() && offs[j + 1].0 == offs[j].0 + 1 {
            j += 1;
        }
        out.extend_from_slice(format!("{} {}\n", offs[i].0, j - i + 1).as_bytes());
        for e in &offs[i..=j] {
            out.extend_from_slice(format!("{:010} {:05} n \n", e.2, e.1).as_bytes());
        }
        i = j + 1;
    }
    let mut trailer: Vec<(String, Obj)> = vec![
        ("Size".into(), Obj::Int(new_size as i64)),
        ("Root".into(), Obj::Ref(root_ref.0, root_ref.1)),
        ("Prev".into(), Obj::Int(xref.last_xref as i64)),
    ];
    for k in ["Info", "ID"] {
        if let Some(v) = dict_get(&xref.trailer, k) {
            trailer.push((k.to_string(), v.clone()));
        }
    }
    out.extend_from_slice(b"trailer\n");
    write_obj(&Obj::Dict(trailer), &mut out);
    out.extend_from_slice(format!("\nstartxref\n{xref_pos}\n%%EOF\n").as_bytes());

    // ------------------------------------------------------------ /ByteRange, băm, CMS
    let total = out.len();
    let br = format!("[0 {:010} {:010} {:010}]", c_start, c_end, total - c_end);
    debug_assert_eq!(br.len(), 36);
    out[br_pos..br_pos + br.len()].copy_from_slice(br.as_bytes());

    let mut h = Sha256::new();
    h.update(&out[..c_start]);
    h.update(&out[c_end..]);
    let digest = h.finalize();
    let cms = id.sign_detached(&digest)?;
    if cms.len() > CONTENTS_BYTES {
        return Err(SignError::TooLarge);
    }
    for (k, b) in cms.iter().enumerate() {
        let hex = format!("{b:02X}");
        out[c_start + 1 + 2 * k..c_start + 3 + 2 * k].copy_from_slice(hex.as_bytes());
    }
    Ok(out)
}
