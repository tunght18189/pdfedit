//! Chứng thư số + khoá riêng nạp từ PKCS#12 (.pfx/.p12) và tạo chữ ký CMS tách rời.
//!
//! Mật khẩu và khoá riêng không bao giờ được ghi log; byte khoá PKCS#8 giữ trong `Zeroizing`,
//! khoá RSA/ECDSA của RustCrypto tự xoá khi bị huỷ.

use super::SignError;
use cms::builder::{SignedDataBuilder, SignerInfoBuilder, create_signing_time_attribute};
use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::signed_data::{EncapsulatedContentInfo, SignerIdentifier};
use const_oid::db::{rfc4519::CN, rfc5911::ID_DATA, rfc5912::ID_SHA_256};
use der::{Decode, Encode};
use p12_keystore::{KeyStore, Pkcs12ImportPolicy};
use pkcs8::DecodePrivateKey;
use rsa::pkcs8::EncodePublicKey;
use rsa::signature::Keypair;
use sha2::Sha256;
use spki::AlgorithmIdentifierOwned;
use x509_cert::Certificate;
use zeroize::Zeroizing;

enum Key {
    Rsa(Box<rsa::pkcs1v15::SigningKey<Sha256>>),
    Ec(p256::ecdsa::SigningKey),
}

/// Người ký: khoá riêng + chuỗi chứng thư (chứng thư người ký đứng đầu).
pub struct Identity {
    key: Key,
    chain: Vec<Vec<u8>>,
    /// tên hiển thị của người ký (CN, hoặc toàn bộ subject)
    pub common_name: String,
    pub subject: String,
    pub issuer: String,
}

impl std::fmt::Debug for Identity {
    // KHÔNG in khoá riêng
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("subject", &self.subject)
            .finish_non_exhaustive()
    }
}

/// Lấy tên chung (CN) của một chứng thư; nếu không có thì dùng toàn bộ subject.
pub fn cert_common_name(c: &Certificate) -> String {
    for rdn in c.tbs_certificate.subject.0.iter() {
        for atv in rdn.0.iter() {
            if atv.oid == CN {
                if let Ok(s) = atv.value.decode_as::<der::asn1::Utf8StringRef>() {
                    return s.as_str().to_string();
                }
                if let Ok(s) = atv.value.decode_as::<der::asn1::PrintableStringRef>() {
                    return s.as_str().to_string();
                }
            }
        }
    }
    c.tbs_certificate.subject.to_string()
}

impl Identity {
    /// Nạp từ byte của file .pfx/.p12. Sai mật khẩu hoặc file hỏng đều trả `Pkcs12`.
    pub fn from_pkcs12(data: &[u8], password: &str) -> Result<Identity, SignError> {
        let ks = KeyStore::from_pkcs12(data, password, Pkcs12ImportPolicy::Strict)
            .map_err(|_| SignError::Pkcs12)?;
        let (_, chain) = ks.private_key_chain().ok_or(SignError::NoPrivateKey)?;
        let key_der = Zeroizing::new(chain.key().as_der().to_vec());

        let (key, spki_der) = if let Ok(k) = rsa::RsaPrivateKey::from_pkcs8_der(&key_der) {
            let sk = rsa::pkcs1v15::SigningKey::<Sha256>::new(k);
            let spki = sk
                .verifying_key()
                .to_public_key_der()
                .map_err(|_| SignError::UnsupportedKey)?;
            (Key::Rsa(Box::new(sk)), spki.as_bytes().to_vec())
        } else if let Ok(k) = p256::ecdsa::SigningKey::from_pkcs8_der(&key_der) {
            let spki = k
                .verifying_key()
                .to_public_key_der()
                .map_err(|_| SignError::UnsupportedKey)?;
            (Key::Ec(k), spki.as_bytes().to_vec())
        } else {
            return Err(SignError::UnsupportedKey);
        };

        // chứng thư người ký = chứng thư có khoá công khai khớp khoá riêng
        let mut certs: Vec<(Vec<u8>, Certificate)> = Vec::new();
        for c in chain.certs() {
            let der_bytes = c.as_der().to_vec();
            let cert = Certificate::from_der(&der_bytes).map_err(|_| SignError::Pkcs12)?;
            certs.push((der_bytes, cert));
        }
        let leaf = certs
            .iter()
            .position(|(_, c)| {
                c.tbs_certificate
                    .subject_public_key_info
                    .to_der()
                    .map(|d| d == spki_der)
                    .unwrap_or(false)
            })
            .ok_or(SignError::NoMatchingCert)?;
        certs.swap(0, leaf);
        let leaf_cert = &certs[0].1;
        Ok(Identity {
            key,
            common_name: cert_common_name(leaf_cert),
            subject: leaf_cert.tbs_certificate.subject.to_string(),
            issuer: leaf_cert.tbs_certificate.issuer.to_string(),
            chain: certs.into_iter().map(|(d, _)| d).collect(),
        })
    }

    pub fn is_ecdsa(&self) -> bool {
        matches!(self.key, Key::Ec(_))
    }

    /// CMS/PKCS#7 tách rời (SHA-256) cho băm `digest` đã tính sẵn của nội dung cần ký.
    pub fn sign_detached(&self, digest: &[u8]) -> Result<Vec<u8>, SignError> {
        let cms_err = |e: cms::builder::Error| SignError::Cms(format!("{e:?}"));
        let eci = EncapsulatedContentInfo {
            econtent_type: ID_DATA,
            econtent: None,
        };
        let alg = AlgorithmIdentifierOwned {
            oid: ID_SHA_256,
            parameters: None,
        };
        let leaf = Certificate::from_der(&self.chain[0]).map_err(|_| SignError::Pkcs12)?;
        let sid = SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
            issuer: leaf.tbs_certificate.issuer.clone(),
            serial_number: leaf.tbs_certificate.serial_number.clone(),
        });
        let mut sdb = SignedDataBuilder::new(&eci);
        sdb.add_digest_algorithm(alg.clone()).map_err(cms_err)?;
        for der_bytes in &self.chain {
            let c = Certificate::from_der(der_bytes).map_err(|_| SignError::Pkcs12)?;
            sdb.add_certificate(CertificateChoices::Certificate(c))
                .map_err(cms_err)?;
        }
        match &self.key {
            Key::Rsa(k) => {
                let mut sib =
                    SignerInfoBuilder::new(&**k, sid, alg, &eci, Some(digest)).map_err(cms_err)?;
                sib.add_signed_attribute(create_signing_time_attribute().map_err(cms_err)?)
                    .map_err(cms_err)?;
                sdb.add_signer_info(sib).map_err(cms_err)?;
            }
            Key::Ec(k) => {
                let mut sib =
                    SignerInfoBuilder::new(k, sid, alg, &eci, Some(digest)).map_err(cms_err)?;
                sib.add_signed_attribute(create_signing_time_attribute().map_err(cms_err)?)
                    .map_err(cms_err)?;
                sdb.add_signer_info::<_, p256::ecdsa::DerSignature>(sib)
                    .map_err(cms_err)?;
            }
        }
        let ci = sdb.build().map_err(cms_err)?;
        ci.to_der().map_err(|e| SignError::Cms(e.to_string()))
    }
}
