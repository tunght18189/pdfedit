# WO-7: Mật khẩu PDF (mở / gỡ / đặt mật khẩu AES-256)

**Giao cho:** Claude Code (model mạnh). Mã hoá sai thì file không mở được ở trình khác mà nhìn bằng mắt không thấy.

## Bối cảnh
- Mọi chỗ mở file gọi `load_pdf_from_byte_vec(bytes, None)` (`src/engine.rs`, ~dòng 191, 1214, 1231, 1263, 1273, 1362): chưa mở được PDF có mật khẩu.
- PDFium chỉ ĐỌC mã hoá, không GHI mã hoá mới. Spike WO-6: PDFium giữ `/Encrypt` khi lưu file đã mở bằng mật khẩu, và luôn ghi xref bảng cổ điển.
- Ký số (`src/sign/`) hiện từ chối PDF mã hoá (`SignError::Encrypted`). Tab Ribbon "Bảo vệ" đã có (WO-6): thêm lệnh vào đó.
- Bộ đọc cấu trúc PDF `src/sign/pdfobj.rs` có thể tái dùng.

## Chia lát (mỗi lát một PR)
**7a. Mở và gỡ mật khẩu (A1 + A3).**
- Khi pdfium báo lỗi mật khẩu: hộp thoại nhập mật khẩu (`Zeroizing<String>`, như `signui.rs`), thử lại, báo sai mật khẩu rõ ràng. Hỗ trợ cả mở từ dòng lệnh, kéo thả, phiên tab.
- Tab/phiên: KHÔNG lưu mật khẩu vào `settings.json` hay session; khôi phục phiên gặp file mã hoá thì hỏi lại.
- Lệnh "Gỡ mật khẩu": lưu bản không mã hoá (Save As, không ghi đè mặc định).
- Lưu file đã mở bằng mật khẩu: giữ nguyên mã hoá (xác minh lại bằng test, không giả định).

**7b. Spike mã hoá V5/R6 (TRƯỚC khi viết đầy đủ).** Crate nháp NGOÀI repo. Kiểm: `/O /U /OE /UE /Perms`, `/ID`, thuật toán băm R6 (2.B), `/CF /StmF /StrF` (AESV3), `/EncryptMetadata`. Thử mở file kết quả bằng Adobe Acrobat Reader, Chrome, pdfium (PdfEdit), và `qpdf --check` nếu có. Đánh giá `lopdf` có ghi mã hoá được không (CHƯA KIỂM) so với tự viết trên `pdfobj.rs`. Ghi kết luận vào `docs/protect-plan.md`; DỪNG chờ người dùng duyệt trước khi thêm thư viện vào `Cargo.toml`.

**7c. Đặt mật khẩu (A2).** Hộp thoại: mật khẩu mở (user), mật khẩu chủ (owner), quyền in / copy / sửa / chú thích. Luồng: lưu bằng PDFium, rồi hậu xử lý bytes: mã hoá chuỗi + stream, thêm `/Encrypt`, `/ID`. Ghi ra file MỚI (Save As), không ghi đè file gốc.

**7d. Tương tác ký số (A4).** Đặt mật khẩu lên file đã có chữ ký: cảnh báo hoặc chặn (ghi lại file làm hỏng chữ ký). Ký file đã mã hoá: giữ từ chối kèm thông báo rõ (v1).

## Được sửa
`src/engine.rs` (đường mở file), `src/ui/` (hộp thoại mới `protectui.rs`, lệnh trong `commands.rs` / `ribbon.rs` nhóm Bảo vệ), module mới `src/protect/`. `Cargo.toml`: chỉ sau khi 7b được duyệt.

## Cấm đụng
`third_party/`, `src/signature.rs`, `src/ui/sigtool.rs`, `src/ai/local.rs`, logic Undo.

## Bất biến
Mật khẩu không vào log, `settings.json`, `crash.log`; lỗi mã hoá/giải mã báo bằng thông báo rõ, không panic; chữ UI dùng `tr("Việt", "English")`; không `unwrap()` mới ở UI; không mở rộng phạm vi.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Test: mở đúng/sai mật khẩu, vòng mở → gỡ → mở lại, mã hoá rồi giải mã lại bằng pdfium khớp nội dung. Thử tay bắt buộc: file mã hoá mở được ở Acrobat Reader và Chrome, quyền in/copy bị áp dụng.

## Xong khi
Từng lát đạt tiêu chí riêng; 7c chỉ coi là xong khi file mở được ở ít nhất Acrobat Reader và Chrome. Phần để sau: mã hoá bằng chứng thư (public-key), lưu mật khẩu vào Windows Credential Manager.
