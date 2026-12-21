# Kế hoạch ký số PDF (WO-6) — Kết quả khảo sát Bước 0

Trạng thái: Bước 0 đã duyệt (2026-12-21). **Bước 1 + xác minh cơ bản (Bước 4) đã làm, chờ thử tay** — xem mục 6.
Nguồn: crates.io API (phiên bản/giấy phép/phụ thuộc, tra ngày 2026-12-21), mã nguồn `RustCrypto/formats` (`cms/src/builder/signed_data.rs`), README `underskrift`. Mục nào chưa đọc tận mã nguồn ghi rõ "CHƯA KIỂM".

## 1. Ba hướng đã xét

| | A. Tự ghép RustCrypto | B. `underskrift` (trọn gói) | C. `pdf_signer` / `pdfluent-sign` |
|---|---|---|---|
| Thành phần | `cms` + `rsa`/`p256` + `sha2` + `x509-cert` + đọc PKCS#12 (`p12` hoặc `p12-keystore`); phần PDF tự viết | PAdES B-B→B-LTA, ký + xác minh, `SoftwareSigner::from_pkcs12_file` | Ký PKCS#12 + xác minh |
| Giấy phép | MIT/Apache-2.0 | BSD-2-Clause | `pdf_signer`: **GPL-3.0 → LOẠI** (không tương thích phát hành exe đóng). `pdfluent-sign` 2.0.2: MIT nhưng chỉ là bộ xác minh, các bản 2.x trước là AGPL/thương mại, mới 719 lượt tải |
| Độ chín | RustCrypto rất chín (`cms` ~21 triệu lượt tải) | Rất non: v0.1.4, ~5,6 nghìn lượt tải, 24 commit | Non |
| Phụ thuộc kéo theo | ít, kiểm soát được | 37 mục: `lopdf`, `p256/p384/p521`, `ed25519`, `sha3`, `tsp-ltv`, và (tuỳ chọn) `reqwest`/`tokio`/`josekit`. Mặc định bật hết tính năng mạng → phải tắt `default-features` | — |
| Ký PDF incremental | Phải tự viết | Có "incremental saves"; xref stream / object stream / PDF mã hoá / đã ký: **CHƯA KIỂM** | — |

## 2. Chi tiết hướng A (đề xuất)

**CMS detached.** `cms` 0.2.3 (der 0.7, đồng bộ với `rsa` 0.9, `x509-cert` 0.2, `p256` 0.13). API đã đọc từ mã nguồn:
- `SignerInfoBuilder::new(sid, digest_alg, &EncapsulatedContentInfo, external_message_digest: Option<&[u8]>)`. Detached = `econtent: None` + truyền băm ngoài; nếu đặt cả hai sẽ lỗi.
- `SignedDataBuilder::new(&eci)`, `add_digest_algorithm`, `add_certificate` (thêm cả chuỗi chứng thư), `add_signer_info(builder, &signer)` với `S: Keypair + DynSignatureAlgorithmIdentifier + Signer<Sig>`; có biến thể `_with_rng` cho `RandomizedSigner` (RSA-PSS).
- `add_signed_attribute` + 3 hàm tạo thuộc tính sẵn (content-type, message-digest, signing-time).
- Cần bật feature `builder`.
- **Phải tự thêm** thuộc tính `signingCertificateV2` (ESS) nếu muốn PAdES B-B; với Acrobat/Foxit, CMS thường (adbe.pkcs7.detached) là đủ cho mục tiêu "xong khi".

**Đọc PKCS#12.** Hai lựa chọn, đều có rủi ro:
- `p12-keystore` 0.4.3 (MIT/Apache, cập nhật 2026-12-13, API gọn). Nhưng kéo `cms ^0.3.0-rc.2`, `der ^0.8`, `pkcs12 0.2.0-rc` = **bản tiền phát hành, lệch thế hệ với `cms` 0.2.3/`rsa` 0.9** → hai bộ RustCrypto song song trong exe, hoặc phải dùng cả chồng 0.3-rc.
- `p12` 0.6 (underskrift dùng): ổn định, nhưng hỗ trợ thuật toán mã hoá PKCS#12 (3DES/RC2 cũ vs AES-256 PBES2 của OpenSSL 3 / Windows mới) **CHƯA KIỂM** — đây là điểm quyết định: .pfx xuất từ OpenSSL 3 mặc định dùng AES-256 + PBKDF2.
- Đề xuất: **spike nhỏ** (mục 5) thử mở 3 file .pfx (OpenSSL 3 mặc định, OpenSSL `-legacy`/3DES, xuất từ Windows) với cả hai crate, rồi chốt.

**Phần PDF (tự viết, ~400–600 dòng, đây là chỗ rủi ro lớn nhất):** đọc `startxref`/trailer của file đã lưu bằng PDFium, nối thêm: object chữ ký (`/Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange /Contents <hex đệm>`), widget field, cập nhật `/AcroForm` + `/Pages` trang đầu (`/Annots`), bảng xref mới + trailer `/Prev`. Có thể dùng `lopdf` 0.48 (MIT) chỉ để đọc cấu trúc.

## 3. Rủi ro (đặc biệt)

1. **Xref stream.** Nếu file gốc dùng xref stream, nối bảng xref cổ điển sẽ làm Acrobat báo lỗi ByteRange (dự án MyPDF đã gặp). Phải ghi bản cập nhật **cùng kiểu** (xref stream khi gốc là stream). CHƯA KIỂM PDFium khi lưu ra kiểu nào → spike phải kiểm trên PDF thật do PdfEdit lưu.
2. **`/ByteRange` + `/Contents`.** Độ đệm cố định (đề xuất 16 KB hex cho chuỗi 2–3 chứng thư; báo lỗi rõ nếu CMS vượt). `/ByteRange` cũng là chuỗi đệm có độ rộng cố định (vd `[0 0000000000 0000000000 0000000000]`) để điền lại không đổi kích thước. Ba chỗ dễ sai: offset tính theo byte (không theo ký tự), loại trừ cả dấu `<` `>` của `/Contents`, kết thúc dòng khi nối.
3. **PDF đã ký.** Chỉ nối thêm, không đụng phần cũ → chữ ký cũ vẫn hợp lệ; cần giữ DocMDP nếu có (chữ ký chứng nhận cấm thay đổi → phải từ chối/cảnh báo). Không được đi qua PDFium để lưu lại.
4. **PDF mã hoá.** Chuỗi/stream mới phải mã hoá theo `/Encrypt`; ở v1 đề xuất **từ chối ký** PDF mã hoá với thông báo rõ.
5. **Thay đổi chưa lưu.** Bắt lưu trước; sau ký **đóng băng** tài liệu (chặn lưu bằng PDFium), như spec.
6. **RUSTSEC-2023-0071** (`rsa` 0.9, tấn công thời gian "Marvin", chưa có bản vá ổn định): rủi ro thấp với ký cục bộ trên máy người dùng nhưng nên ghi chú; ECDSA (p256) không bị.
7. **Zeroize.** Khoá RSA/p256 của RustCrypto đã `ZeroizeOnDrop`; mật khẩu giữ trong `Zeroizing<String>`, bytes .pfx đọc xong giải mã rồi xoá. Bộ đệm nhập của egui (`TextEdit`) và bản sao tạm của chuỗi có thể để lại dấu vết trong bộ nhớ — chỉ giảm thiểu được, không xoá tuyệt đối. Không log mật khẩu/khoá; thông báo lỗi không kèm dữ liệu nhạy cảm.
8. Chứng thư tự ký sẽ hiện "chưa tin cậy" ở Acrobat — đúng kỳ vọng của spec, không phải lỗi.

## 4. Ước lượng kích thước `PdfEdit.exe` (ước lượng, CHƯA ĐO)

Không thể đo mà không thêm dependency vào `Cargo.toml` chính. Ước lượng theo kinh nghiệm với `opt-level=3`, `lto=thin`, `strip`:
- Hướng A (cms + rsa + p256 + sha2 + x509-cert + p12): **+0,6 – 1,0 MB**.
- Hướng B (underskrift, tắt tính năng mạng): **+1,5 – 2,5 MB**; bật mạng thêm nữa.
Đề xuất đo thật bằng crate nháp **ngoài repo** (thư mục tạm, không đụng `Cargo.toml` dự án) trước khi chốt.

## 4b. KẾT QUẢ SPIKE (2026-12-21, crate nháp ngoài repo, đã đo thật)

**Đính chính mục 2:** API `cms` 0.2.3 (bản ổn định) khác bản master tôi đọc lúc đầu: `SignerInfoBuilder::new(&signer, sid, digest_alg, &eci, Some(&hash))` (signer truyền vào constructor) và `SignedDataBuilder::add_signer_info(builder)`. Đã biên dịch và chạy đúng với bản 0.2.3.

| # | Kiểm | Kết quả |
|---|---|---|
| 1 | PKCS#12, 4 mẫu (OpenSSL 3 mặc định AES-256; OpenSSL `-legacy` RC2/3DES; Windows mặc định 3DES; Windows `AES256_SHA256`) | `p12` 0.6.3: mở được 2/4 (legacy, Windows 3DES); **panic** ở 2 mẫu AES (assert MAC chỉ biết SHA-1, và không có PBES2) → **loại**. `p12-keystore` 0.4.3: mở được **4/4**, sai mật khẩu trả lỗi "MAC tag mismatch" (không panic) |
| 1b | Lệch thế hệ | `p12-keystore` kéo `cms 0.3.0-rc.2`, `der 0.8`, `x509-cert 0.3`, `sha2 0.11`. Hướng A dùng `cms 0.2.3`/`der 0.7`/`x509-cert 0.2`/`sha2 0.10` → **có trùng hai thế hệ** trong cây (der, sha2, x509-cert, spki, pkcs8, digest, const-oid). Không xung đột vì chỉ trao đổi byte DER (khoá PKCS#8 + chứng thư), build sạch |
| 1c | Ký thật end-to-end (p12-keystore → PKCS#8 → `rsa` 0.9 / `p256` 0.13 → `cms` 0.2.3 detached SHA-256) | 4 mẫu RSA + 1 mẫu ECDSA P-256: tạo được CMS; `openssl cms -verify` báo **thành công**; đổi 1 byte dữ liệu → **thất bại** đúng kỳ vọng |
| 2 | Kích thước (release, opt3, thin LTO, strip, codegen-units=1; nhị phân thử so với bản `fn main` rỗng 135 KB) | Hướng A đầy đủ (đọc .pfx + ký RSA/ECDSA): **+1,48 MB** (1.618.432 B). Riêng `p12-keystore`: +0,84 MB. `PdfEdit.exe` hiện 41,07 MB → **+≈3,6%**. Cao hơn ước lượng ban đầu (0,6–1,0 MB) do trùng thế hệ và `x509-parser` |
| 3 | PDF do PDFium lưu (`save_to_file`, cùng đường lưu của `Editor::save`) với đầu vào: xref cổ điển, xref stream, **object stream + xref stream**, mã hoá RC4-128, và PDF tạo mới | **Luôn ghi lại xref bảng cổ điển** (có `trailer` + `startxref`, không `/Prev`, một `%%EOF`), kể cả khi gốc là xref stream/ObjStm (PDFium gộp ObjStm thành object thường; object `/XRef` cũ còn lại như object mồ côi vô hại). Đầu vào mã hoá: **vẫn giữ `/Encrypt`** sau khi lưu (nên PDF mã hoá vẫn ra file mã hoá) |

Hệ quả cho Bước 1:
- Ta chỉ cần ghi bản cập nhật bằng **xref bảng cổ điển + trailer `/Prev`** cho file do PdfEdit lưu → rủi ro số 1 (xref stream) **hạ xuống thấp** cho đường chính. Vẫn phải xử lý đúng khi người dùng ký một PDF **chưa qua PdfEdit** (có thể xref stream): v1 đề xuất đọc `startxref` cuối, nếu gốc là xref stream thì chỉ cần phát hiện và **yêu cầu "Lưu lại" bằng PdfEdit trước** (đã chuẩn hoá về xref cổ điển) rồi mới ký — không phải viết bộ ghi xref stream.
- PDF mã hoá: giữ quyết định **từ chối ký** v1 (vì `/Encrypt` còn nguyên, chuỗi mới phải mã hoá).
- Chưa kiểm: bản vẽ chữ ký hiển thị trong Acrobat/Foxit (sẽ làm ở Bước 1 + thử tay), file lớn > 4 GB, PDF lai (hybrid) xref.

Giới hạn của spike: mẫu PDF dựng tay/nhỏ; chưa thử PDF thật dày đặc (ảnh scan lớn, nhiều ObjStm). Số đo kích thước là của nhị phân thử, `PdfEdit.exe` thật có thể lệch nhẹ do LTO chung.

## 5. Đề xuất

**Chọn hướng A**: `cms` 0.2.3 (feature `builder`), `rsa` 0.9, `p256` 0.13, `sha2` 0.10, `x509-cert` 0.2, `zeroize`, + `p12-keystore` 0.4.3 (sau spike: `p12` bị loại vì không mở được AES-256), `lopdf` chỉ nếu cần đọc cấu trúc (spike cho thấy có thể không cần: đọc `startxref`/trailer tự viết là đủ). Lý do: giấy phép sạch (MIT/Apache), ít phụ thuộc, tự kiểm soát `/ByteRange`/xref (vì đây là chỗ hỏng thầm lặng), RustCrypto chín. Hướng B là phương án dự phòng nếu phần PDF tự viết quá tốn công; vì quá non và chưa kiểm xref-stream/mã hoá nên không dùng làm nền.

Đề xuất bước tiếp (sau khi duyệt):
1. Spike ngoài repo: (a) mở 3 loại .pfx; (b) đo kích thước; (c) xem PDFium lưu xref cổ điển hay stream.
2. Chốt danh sách crate, sửa `Cargo.toml` (chỉ cho việc này), viết lõi ở `src/sign/`.

Giấy phép tất cả crate đề xuất: MIT hoặc Apache-2.0 (dual) — tương thích; cần thêm vào danh mục giấy phép của bản phát hành nếu dự án có.

## 6. Bước 1 đã làm (chờ thử tay Acrobat / Foxit / Chrome)

- Crate đã thêm (đúng danh sách duyệt): `p12-keystore` 0.4.3, `cms` 0.2.3 (`builder`), `rsa` 0.9 (`sha2`), `p256` 0.13 (`ecdsa`, `pkcs8`), `sha2` 0.10, `x509-cert` 0.2, `der` 0.7, `const-oid` 0.9, `spki` 0.7, `pkcs8` 0.10, `zeroize` 1. Dev: `x509-cert` thêm feature `builder` (tạo chứng thư tự ký trong test). Không dùng `lopdf`, `p12`.
- Lõi `src/sign/`: `identity.rs` (PKCS#12 → khoá RSA/P-256 + chuỗi chứng thư, chọn chứng thư người ký theo khoá công khai khớp; CMS tách rời SHA-256 + `signingTime`), `pdfobj.rs` (bộ đọc/ghi đối tượng PDF tối thiểu + đọc chuỗi xref cổ điển), `update.rs` (nối incremental: ghi lại Page 1 `/Annots` + Catalog/AcroForm `/Fields` `/SigFlags 3`, đối tượng `/Sig` `/adbe.pkcs7.detached`, widget vô hình, xref cổ điển + `/Prev`, giữ `/Info` `/ID`), `verify.rs` (băm + chữ ký CMS + phủ hết file).
- Từ chối có thông báo rõ: PDF mã hoá, xref stream/lai (bảo lưu lại bằng PdfEdit), có `/DocMDP`, không phải PDF, sai mật khẩu/.pfx hỏng, khoá không phải RSA/P-256, CMS > 16 KB.
- UI `src/ui/signui.rs`: tab Ký số / Kiểm tra chữ ký; bắt lưu trước khi ký; bản ký là FILE MỚI (`<tên>_signed.pdf`), mở ở tab mới; `save_doc` chặn lưu đè lên file có chữ ký số ("đóng băng"). Lệnh `protect.sign`, `protect.verify` ở menu Bảo vệ và tab Ribbon "Bảo vệ/Protect".
- Đã kiểm độc lập: `openssl cms -verify` đạt với mọi chữ ký (kể cả hai chữ ký nối tiếp); PDFium và pypdf mở được file đã ký, thấy trường `/Sig`; ký được file do PDFium lưu từ đầu vào xref cổ điển / xref stream / ObjStm.
- Giới hạn còn lại: chữ ký vô hình (Bước 3 sau); chặn lưu đè dựa trên quét `/ByteRange` trong file đích; ký chạy trên luồng UI (nhanh với file thường, file rất lớn sẽ khựng vài giây); bộ đệm `TextEdit` của egui có thể còn bản sao mật khẩu trong bộ nhớ đến khi bị ghi đè.
- File mẫu thử tay: `cargo test -q dump_signed_samples -- --ignored` → `%TEMP%\pdfedit-sign-samples\` (tuỳ chọn `PDFEDIT_SIGN_INPUT=file.pdf`).
