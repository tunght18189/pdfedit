# Kế hoạch mã hoá PDF AES-256 (WO-7b) — Kết quả spike

Trạng thái: **spike xong, chờ duyệt**. Chưa thêm thư viện nào vào `Cargo.toml`.
Ngày: 2026-12-21. Spike chạy trong crate nháp NGOÀI repo (`%TEMP%\pdfedit-v5r6-spike`, không commit). Mục nào chưa kiểm ghi rõ "CHƯA KIỂM".

## 1. Kết luận ngắn

- **Đề xuất: dùng `lopdf` 0.48 (MIT, `default-features = false`, ghim đúng `=0.48.0`) để ghi mã hoá V5/R6.** Nó có sẵn `Document::encrypt` + `EncryptionVersion::V5`, ra file đúng cấu trúc ISO 32000-2, hai trình đọc độc lập mở được (PDFium, Xpdf).
- **Không nên tự viết trên `src/sign/pdfobj.rs`** cho v1: file đó chỉ là bộ đọc tối thiểu (đúng như ghi chú đầu file: không hỗ trợ stream, xref stream, object stream), trong khi mã hoá phải duyệt và ghi lại MỌI chuỗi và stream của file.
- Cái giá: +≈1,2 MB cho `PdfEdit.exe` (≈ +3% so với 41 MB), 13 crate mới, 1 crate lệch phiên bản (`weezl`). Chi tiết mục 5.
- Cần siết 4 điều khi tích hợp (mục 6): mật khẩu ≤ 127 byte UTF-8, bắt buộc ít nhất một mật khẩu, tự thêm `/ID`, và chuẩn hoá Unicode khi MỞ file.
- Chưa kiểm được ở Adobe Acrobat Reader (máy không cài) và `qpdf` (không có). Cần bạn thử tay (mục 4).

## 2. Cấu trúc file lopdf ghi ra (đã đọc trực tiếp byte)

```
<</Filter/Standard/V 5/R 6/Length 256/EncryptMetadata true
  /O(48 byte)/U(48 byte)/OE(32)/UE(32)/Perms(16)/P -4
  /CF<</StdCF<</Type/CryptFilter/CFM/AESV3/Length 32>>>>/StmF/StdCF/StrF/StdCF>>
trailer: /Encrypt 16 0 R  (+ /ID nếu nguồn có)
```
Đúng quy cách V5/R6: `/Length 256` ở `/Encrypt` và `/Length 32` ở bộ lọc AESV3. `/AuthEvent` không ghi (tuỳ chọn). Chuỗi và stream của mọi đối tượng được mã hoá AES-256-CBC (IV ngẫu nhiên đầu mỗi khối); từ điển `/Encrypt` không bị mã hoá.

## 3. Kiểm chứng

### 3.1 Kiểm độc lập các giá trị `/O /U /OE /UE /Perms` và thuật toán 2.B
Tôi tự cài thuật toán băm R6 (2.B) bằng `sha2` 0.10 + `aes` 0.8 + `cbc` 0.1 (KHÔNG dùng mã của lopdf) rồi kiểm lại từng giá trị trong file đã ghi:

| Kiểm | Kết quả |
|---|---|
| `U[0..32]` = hash(mật khẩu mở, validation salt `U[32..40]`) | khớp |
| `UE` giải bằng hash(mật khẩu mở, key salt `U[40..48]`) → khoá file | ra 32 byte |
| `O[0..32]` = hash(mật khẩu chủ, salt `O[32..40]`, `U[0..48]`) | khớp |
| `OE` giải bằng hash(mật khẩu chủ, key salt, `U[0..48]`) | **ra đúng cùng khoá file với UE** |
| `Perms` giải AES-256-ECB bằng khoá file | `P` (4 byte LE) khớp, `FF FF FF FF`, `T`/`F` khớp `/EncryptMetadata`, `adb` |

Đạt ở 5 biến thể: PDFium (3 trang), Chrome (2 trang, bảng, tiếng Việt), chỉ mật khẩu chủ + cấm in/copy (`P=-2072`), `EncryptMetadata false`, mật khẩu tiếng Việt có dấu (`mậtKhẩu1` / `chủSởHữu2`). Với owner rỗng, lopdf vẫn băm mật khẩu chủ RỖNG (kiểm độc lập khớp), không thay bằng mật khẩu mở như spec cho phép; vô hại nhưng nghĩa là ai cũng có thể xem như chủ file.

### 3.2 Đọc bằng trình khác
Mọi file dưới đây dùng PDFium (bản `vendor/pdfium-win-x64`, gọi qua ctypes) và **Xpdf 4.06 (`pdftotext`, cài sẵn trong MSYS, cài độc lập với PDFium)**:

| File | Kết quả |
|---|---|
| Không mật khẩu / mật khẩu sai | cả hai từ chối đúng (PDFium lỗi 4; Xpdf "Incorrect password") |
| Mật khẩu mở đúng | cả hai mở, đọc đủ chữ (kể cả tiếng Việt UTF-8) |
| Mật khẩu chủ đúng | cả hai mở |
| Chỉ mật khẩu chủ (user rỗng) | mở không cần mật khẩu; PDFium báo quyền `0xfffff7e8` (in và copy bị tắt) |
| `EncryptMetadata false` | mở được |
| Mật khẩu tiếng Việt (UTF-8, dạng NFC) | PDFium và Xpdf mở được |
| Nguồn có xref stream | ghi lại thành file V5 hợp lệ, hai trình đọc mở được |
| PDF 3000 trang (1,8 MB) | mã hoá 0,8 s (bản debug); mở lại kiểm 1,5 s |

### 3.3 PDFium giữ mã hoá khi lưu (liên quan lát 7a)
Mở file V5/R6 bằng mật khẩu rồi `FPDF_SaveAsCopy`: bản lưu **vẫn là V5/R6/AESV3**, cần mật khẩu để mở, mở được bằng mật khẩu cũ. Xác nhận giả định của 7a cho AES-256 (test 7a mới chứng minh với RC4).

Phụ: PDFium có cờ `FPDF_REMOVE_SECURITY` (=3) cho `FPDF_SaveAsCopy`, gỡ mã hoá và giữ bookmark/siêu dữ liệu, tốt hơn cách chép trang đang dùng ở 7a. Bản lưu ra mở được không cần mật khẩu, nhưng từ điển `/Encrypt` cũ **còn lại như đối tượng mồ côi** trong file. `pdfium-render` có lộ cờ này không là CHƯA KIỂM (không đọc `third_party/`). Nếu muốn dùng thì phải vá vendored crate, mà dự án quy định không sửa nếu không bắt buộc, nên tạm giữ cách chép trang.

## 4. Thử tay (cần bạn)

Thư mục mẫu: `%TEMP%\pdfedit-v5r6-spike\out\` (ngoài repo).

| File | Mật khẩu mở | Mật khẩu chủ | Ghi chú |
|---|---|---|---|
| `p_user.pdf` | `user123` | `owner456` | PDF do PDFium lưu (giống đường PdfEdit sẽ dùng) |
| `r_user.pdf` | `user123` | `owner456` | từ Chrome, có bảng, tiếng Việt |
| `r_owner.pdf` | (không cần) | `owner456` | cấm in + copy; Acrobat phải hiện "Secured" |
| `r_nometa.pdf` | `user123` | `owner456` | `EncryptMetadata false` |
| `r_viet.pdf` | `mậtKhẩu1` | `chủSởHữu2` | mật khẩu có dấu |
| `ro.pdf` | `user123` | `owner456` | nguồn dùng xref stream |

Cần xác nhận ở **Adobe Acrobat Reader** và **Chrome** (trình xem PDF của Chrome): hỏi mật khẩu, mở đúng, hiện đúng nội dung, `r_owner.pdf` bị hạn chế quyền. Chrome headless chụp màn hình trình xem PDF ra trang trống kể cả với PDF không mã hoá, nên tôi không kiểm được bằng Chrome tự động. Chrome dùng cùng PDFium nên khả năng đạt cao, nhưng chưa có bằng chứng trực tiếp.

## 5. Đánh giá lopdf so với tự viết

| | lopdf 0.48 (`default-features = false`) | Tự viết trên `sign/pdfobj.rs` |
|---|---|---|
| Có sẵn | đọc/ghi PDF đầy đủ (xref stream, object stream), mã hoá V1–V5 | chỉ đọc xref cổ điển; **từ chối stream, xref stream, object stream** |
| Việc phải viết | gần như chỉ keo nối + kiểm đầu vào | parser đầy đủ + ghi lại mọi object + xref + 2.B + AES + SASLprep, ước tính 700+ dòng và nhiều rủi ro |
| Giấy phép | MIT | — |
| Mức duy trì | 0.48.0 ra 2026-12-04, ~41,7 triệu lượt tải; **nhưng ra bản mới gần như mỗi tháng (0.43 → 0.48 trong 6 tháng): API đổi nhanh → ghim `=0.48.0`** | do ta duy trì |
| Kích thước exe (đo thật, release, opt3, thin LTO, strip) | **+≈1,2 MB** (crate nháp 1,33 MB so với 0,13 MB của `fn main` rỗng) | phần mật mã riêng +≈0,2 MB (đo crate chỉ có sha2+aes+cbc+NFKC: 0,33 MB), chưa tính parser/ghi |
| Phụ thuộc mới vào cây | 13 crate: `alloc-no-stdlib`, `alloc-stdlib`, `brotli-decompressor`, `core_detect`, `ecb`, `encoding_rs`, `md-5` 0.11, `multiversion_no_op`, `rangemap`, `stringprep`, `tinyvec`, `unicode-bidi`, `unicode-normalization`. 38 crate đã trùng phiên bản với repo | `unicode-normalization` (nếu cần NFKC) + `aes`/`cbc` |
| Lệch phiên bản | `weezl` 0.2.1 so với 0.1.12 đang dùng. Họ RustCrypto của lopdf (`aes`/`cbc`/`md-5` thế hệ mới) khác `cms` 0.2.3/`sha2` 0.10 của ký số → hai bộ song song trong exe, tương tự tình huống `p12-keystore` ở WO-6 | — |
| Bất lợi | đọc cả file vào bộ nhớ; ghi lại toàn bộ file (mất tuyến tính hoá, bố cục cũ) | — |

**Cách dùng đề xuất** (giữ PDFium là bên sửa PDF): `Editor::doc.save_to_bytes()` (PDFium, xref cổ điển, đã test ở WO-6) → `lopdf` nạp từ bytes → thêm `/ID` nếu thiếu → `encrypt` → ghi ra FILE MỚI. lopdf chỉ chạm file PDFium vừa sinh, không chạm file gốc của người dùng.

## 6. Điều phải siết khi tích hợp (phát hiện từ spike)

1. **Mật khẩu ≤ 127 byte UTF-8.** Spec bắt cắt ở 127 byte; lopdf KHÔNG cắt. Đã thử mật khẩu 200 ký tự: PDFium mở bằng đúng 200 ký tự, nhưng mở bằng 127 ký tự thất bại. Acrobat cắt ở 127 nên sẽ KHÔNG mở được file này. → UI từ chối mật khẩu dài hơn 127 byte, nói rõ.
2. **Bắt buộc có ít nhất một mật khẩu.** lopdf vẫn ghi file khi cả hai rỗng (cho ra file "mã hoá" mở tự do, vô nghĩa). → UI chặn.
3. **Tự thêm `/ID`.** Nguồn không có `/ID` thì lopdf không thêm. File vẫn mở được (R6 không dùng `/ID` để sinh khoá) nhưng spec bắt buộc có `/ID` cho file mã hoá. File do PDFium lưu thì đã có.
4. **Chuẩn hoá Unicode khi MỞ.** lopdf áp SASLprep (NFKC) lên mật khẩu khi ghi, như Acrobat. PDFium thì dùng nguyên byte người dùng gõ. Mật khẩu tiếng Việt gõ ở dạng NFD (dấu tách rời, một số bộ gõ) sẽ không khớp. → Ở hộp thoại mở (7a), thử nguyên văn trước, thất bại thì thử lại bản NFKC. Cần `unicode-normalization` (đã nằm trong cây lopdf).
5. **Hộp thoại mật khẩu nhập hai lần** khi ĐẶT mật khẩu (không có cách khôi phục nếu gõ nhầm).
6. **Ký số:** mã hoá (ghi lại cả file) làm hỏng chữ ký có sẵn → như đã ghi ở 7d: chặn hoặc cảnh báo. Ký file đã mã hoá vẫn từ chối.

## 7. Chưa kiểm / rủi ro còn lại

- Acrobat Reader và `qpdf --check`: chưa chạy được. Việc cần làm: mục 4.
- PDF thật của bạn (invoice/COA/bảng kê, scan, có `/Rotate`): chưa có. lopdf nạp lại rồi ghi toàn bộ file nên cần chạy bộ này khi làm 7c, trước khi nhận lát đó.
- Số đo thời gian lấy từ bản debug, chỉ để tham khảo.
- File nguồn có biểu mẫu/JavaScript/chú thích phức tạp: chưa thử (mẫu chỉ có chữ, bảng, tiếng Việt).
- Kích thước exe là ước từ crate nháp, chưa đo trên `PdfEdit.exe` thật.

## 8. Đề xuất bước tiếp (chờ bạn duyệt)

1. Duyệt `lopdf = { version = "=0.48.0", default-features = false }` (và có thể `unicode-normalization` để dùng ở hộp thoại mở).
2. Lát 7c: `src/protect/encrypt.rs` (bọc lopdf, có 3 chốt ở mục 6.1–6.3) + hộp thoại đặt mật khẩu (nhập hai lần, tick quyền in/copy/sửa) + test vòng tròn: mã hoá → PDFium mở được (với bản mẫu RC4 hiện có và bản V5 sinh trong test).
3. Thử tay mục 4 trước khi gộp 7c.
