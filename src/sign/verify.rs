//! Xác minh cơ bản chữ ký số trong PDF: băm khớp, chữ ký CMS đúng với khoá của chứng thư nhúng,
//! và chữ ký có phủ hết file hay không. KHÔNG kiểm chuỗi tin cậy/thu hồi/thời hạn chứng thư.

use super::pdfobj::*;
use cms::cert::CertificateChoices;
use cms::content_info::ContentInfo;
use cms::signed_data::{SignedData, SignerIdentifier};
use const_oid::db::{
    rfc5911::{ID_MESSAGE_DIGEST, ID_SIGNING_TIME},
    rfc5912::{ID_EC_PUBLIC_KEY, ID_SHA_256, RSA_ENCRYPTION},
};
use der::{Decode, Encode};
use rsa::pkcs8::DecodePublicKey as _;
use rsa::signature::Verifier as _;
use sha2::{Digest, Sha256};
use x509_cert::Certificate;

#[derive(Clone, Debug, PartialEq)]
pub enum SigStatus {
    /// chữ ký đúng và nội dung trong phạm vi ký không đổi
    Valid,
    /// băm nội dung không khớp: tài liệu đã bị sửa sau khi ký
    DocumentModified,
    /// chữ ký không khớp khoá của chứng thư
    BadSignature,
    Malformed(&'static str),
    Unsupported(&'static str),
}

#[derive(Clone, Debug)]
pub struct SigReport {
    pub signer: String,
    pub signing_time: Option<String>,
    pub status: SigStatus,
    /// phạm vi ký kéo đến hết file (false: sau chữ ký này còn nội dung nối thêm, vd. chữ ký khác)
    pub covers_whole_file: bool,
    pub self_signed: bool,
}

/// File có chứa chữ ký số không (kiểm nhanh, không giải mã).
pub fn has_signature(data: &[u8]) -> bool {
    let mut from = 0;
    while let Some(p) = find_from(data, b"/ByteRange", from) {
        let end = (p + 4096).min(data.len());
        if find_first(&data[p..end], b"/Contents").is_some()
            || find_first(&data[p.saturating_sub(4096)..p], b"/Contents").is_some()
        {
            return true;
        }
        from = p + 10;
    }
    false
}

pub(super) fn der_total_len(b: &[u8]) -> Option<usize> {
    if b.len() < 2 {
        return None;
    }
    let l = b[1];
    if l < 0x80 {
        return Some(2 + l as usize);
    }
    let n = (l & 0x7F) as usize;
    if n == 0 || n > 4 || b.len() < 2 + n {
        return None;
    }
    let mut len = 0usize;
    for &x in &b[2..2 + n] {
        len = (len << 8) | x as usize;
    }
    Some(2 + n + len)
}

fn hex_decode(s: &[u8]) -> Option<Vec<u8>> {
    let mut nib = Vec::with_capacity(s.len());
    for &c in s {
        match c {
            b' ' | b'\n' | b'\r' | b'\t' => {}
            _ => nib.push((c as char).to_digit(16)? as u8),
        }
    }
    if nib.len() % 2 == 1 {
        return None;
    }
    Some(nib.chunks(2).map(|c| c[0] * 16 + c[1]).collect())
}

/// Xác minh mọi chữ ký tìm thấy trong file.
pub fn verify_pdf(data: &[u8]) -> Vec<SigReport> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = find_from(data, b"/ByteRange", from) {
        from = p + 10;
        let mut lx = Lexer::new(data, p + 10);
        let Ok(Obj::Array(a)) = lx.obj(0) else {
            continue;
        };
        let nums: Vec<i64> = a
            .iter()
            .filter_map(|o| match o {
                Obj::Int(n) => Some(*n),
                _ => None,
            })
            .collect();
        if nums.len() != 4 || a.len() != 4 {
            continue;
        }
        out.push(verify_one(data, &nums));
    }
    out
}

fn bad(msg: &'static str) -> SigReport {
    SigReport {
        signer: String::new(),
        signing_time: None,
        status: SigStatus::Malformed(msg),
        covers_whole_file: false,
        self_signed: false,
    }
}

fn verify_one(data: &[u8], br: &[i64]) -> SigReport {
    if br.iter().any(|&x| x < 0) || br[0] != 0 {
        return bad("ByteRange khong hop le");
    }
    let (b0, b1, b2, b3) = (
        br[0] as usize,
        br[1] as usize,
        br[2] as usize,
        br[3] as usize,
    );
    let Some(end2) = b2.checked_add(b3) else {
        return bad("ByteRange khong hop le");
    };
    if b0 + b1 > b2 || end2 > data.len() {
        return bad("ByteRange vuot qua file");
    }
    let covers = end2 == data.len();
    let gap = &data[b0 + b1..b2];
    if gap.len() < 2 || gap[0] != b'<' || gap[gap.len() - 1] != b'>' {
        return bad("Contents khong phai chuoi hex");
    }
    let Some(raw) = hex_decode(&gap[1..gap.len() - 1]) else {
        return bad("Contents hex loi");
    };
    let Some(len) = der_total_len(&raw).filter(|&l| l <= raw.len()) else {
        return bad("CMS khong phai DER");
    };

    let mut h = Sha256::new();
    h.update(&data[b0..b0 + b1]);
    h.update(&data[b2..end2]);
    let digest = h.finalize();

    let mut rep = SigReport {
        signer: String::new(),
        signing_time: None,
        status: SigStatus::Malformed("CMS loi"),
        covers_whole_file: covers,
        self_signed: false,
    };
    let Ok(ci) = ContentInfo::from_der(&raw[..len]) else {
        return rep;
    };
    let Ok(sd) = ci.content.decode_as::<SignedData>() else {
        return rep;
    };
    let Some(si) = sd.signer_infos.0.iter().next() else {
        return rep;
    };
    if si.digest_alg.oid != ID_SHA_256 {
        rep.status = SigStatus::Unsupported("chi ho tro SHA-256");
        return rep;
    }
    // chứng thư của người ký
    let SignerIdentifier::IssuerAndSerialNumber(iss) = &si.sid else {
        rep.status = SigStatus::Unsupported("SubjectKeyIdentifier");
        return rep;
    };
    let cert: Option<&Certificate> = sd.certificates.as_ref().and_then(|set| {
        set.0.iter().find_map(|c| match c {
            CertificateChoices::Certificate(c)
                if c.tbs_certificate.issuer == iss.issuer
                    && c.tbs_certificate.serial_number == iss.serial_number =>
            {
                Some(c)
            }
            _ => None,
        })
    });
    let Some(cert) = cert else {
        rep.status = SigStatus::Malformed("khong co chung thu nguoi ky");
        return rep;
    };
    rep.signer = super::identity::cert_common_name(cert);
    rep.self_signed = cert.tbs_certificate.issuer == cert.tbs_certificate.subject;

    let Some(attrs) = si.signed_attrs.as_ref() else {
        rep.status = SigStatus::Unsupported("khong co signed attributes");
        return rep;
    };
    let mut msg_digest: Option<Vec<u8>> = None;
    for a in attrs.iter() {
        let Some(v) = a.values.iter().next() else {
            continue;
        };
        if a.oid == ID_MESSAGE_DIGEST {
            msg_digest = v
                .decode_as::<der::asn1::OctetString>()
                .ok()
                .map(|o| o.as_bytes().to_vec());
        } else if a.oid == ID_SIGNING_TIME {
            let secs = v
                .decode_as::<der::asn1::UtcTime>()
                .map(|t| t.to_unix_duration().as_secs())
                .or_else(|_| {
                    v.decode_as::<der::asn1::GeneralizedTime>()
                        .map(|t| t.to_unix_duration().as_secs())
                })
                .ok();
            rep.signing_time = secs
                .and_then(|s| chrono::DateTime::from_timestamp(s as i64, 0))
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%d/%m/%Y %H:%M:%S")
                        .to_string()
                });
        }
    }
    let Some(md) = msg_digest else {
        rep.status = SigStatus::Malformed("thieu messageDigest");
        return rep;
    };
    if md.as_slice() != digest.as_slice() {
        rep.status = SigStatus::DocumentModified;
        return rep;
    }
    let Ok(signed) = attrs.to_der() else {
        return rep;
    };
    rep.status = match check_signature(cert, &signed, si.signature.as_bytes()) {
        Ok(true) => SigStatus::Valid,
        Ok(false) => SigStatus::BadSignature,
        Err(m) => SigStatus::Unsupported(m),
    };
    rep
}

fn check_signature(cert: &Certificate, msg: &[u8], sig: &[u8]) -> Result<bool, &'static str> {
    let spki = &cert.tbs_certificate.subject_public_key_info;
    let spki_der = spki.to_der().map_err(|_| "khoa cong khai loi")?;
    if spki.algorithm.oid == RSA_ENCRYPTION {
        let pk = rsa::RsaPublicKey::from_public_key_der(&spki_der).map_err(|_| "khoa RSA loi")?;
        let vk = rsa::pkcs1v15::VerifyingKey::<Sha256>::new(pk);
        let Ok(s) = rsa::pkcs1v15::Signature::try_from(sig) else {
            return Ok(false);
        };
        Ok(vk.verify(msg, &s).is_ok())
    } else if spki.algorithm.oid == ID_EC_PUBLIC_KEY {
        let vk = p256::ecdsa::VerifyingKey::from_public_key_der(&spki_der)
            .map_err(|_| "chi ho tro ECDSA P-256")?;
        let Ok(s) = p256::ecdsa::Signature::from_der(sig) else {
            return Ok(false);
        };
        Ok(vk.verify(msg, &s).is_ok())
    } else {
        Err("thuat toan khoa khong ho tro")
    }
}
