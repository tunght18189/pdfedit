# WO-6: Ký số PDF (Digital ID)

**Giao cho:** Claude Code (model mạnh). Đây là mật mã và cấu trúc PDF, sai thì chữ ký không hợp lệ mà nhìn bằng mắt không thấy. Gemini 4 Neon chỉ nên nhận phần giao diện hộp thoại chọn chứng thư và tạo file PDF mẫu để test, SAU KHI giao diện lập trình (API) của lõi ký đã chốt.

## Bối cảnh
- `src/signature.rs` và `src/ui/sigtool.rs` hiện là CHỮ KÝ ẢNH / CON DẤU xoá nền (ảnh chữ ký chèn vào trang). KHÔNG phải ký số. Đừng nhầm hoặc sửa chúng; đặt tên mới (`src/sign/`, "Ký số") để người dùng không lẫn.
- PDFium (qua `pdfium-render`) không ký được. Cần ghi chữ ký bằng cập nhật tăng dần (incremental update) vào CUỐI file đã lưu: tạo trường chữ ký, `/ByteRange`, `/Contents` chứa chữ ký CMS/PKCS#7.

## Được sửa
Thư mục mới `src/sign/` (lõi), `src/ui/signui.rs` (hộp thoại), chỗ nối tối thiểu trong `src/ui/menus.rs` hoặc Command Registry nếu WO-5 đã gộp (mục Bảo vệ > Ký số). `Cargo.toml`: ĐƯỢC thêm thư viện cho việc này (và chỉ việc này).

## Cấm đụng
`third_party/`, `src/signature.rs`, `src/ui/sigtool.rs`, logic chỉnh sửa/Undo, `main.rs`.

## Việc cần làm
0. **Khảo sát trước khi viết:** so sánh 2–3 hướng thư viện Rust (đọc tài liệu và mã nguồn thật, không đoán API): đọc/ký PKCS#12 (.pfx/.p12), tạo CMS/PKCS#7 tách rời (SHA-256, RSA hoặc ECDSA), đọc chuỗi chứng thư, và đánh giá thư viện sẵn có cho ký PDF. Ghi kết luận ngắn vào `docs/sign-plan.md` (thư viện chọn, lý do, rủi ro, kích thước exe tăng bao nhiêu, giấy phép). DỪNG và báo người dùng duyệt trước khi thêm thư viện.
1. **Lõi ký:** nhập khẩu chứng thư từ .pfx/.p12 (hỏi mật khẩu khi dùng, không lưu mật khẩu), tạo trường chữ ký + `/ByteRange` + `/Contents` đệm trước đủ chỗ, tính băm hai đoạn, tạo CMS, ghi vào chỗ đệm; PDF kết quả mở được trong Adobe Acrobat Reader / Foxit / Chrome và hiển thị chữ ký hợp lệ hoặc "chưa tin cậy" đúng với chứng thư tự ký.
2. **Ngoại lệ phải xử lý:** PDF đã có chữ ký trước đó (chỉ nối thêm, không sửa phần cũ); PDF mã hoá; PDF đang có thay đổi chưa lưu (bắt người dùng lưu trước); ký xong KHÔNG được lưu/sửa lại bằng PDFium (sẽ làm hỏng chữ ký): sau khi ký đóng băng tài liệu, hoặc nhắc rõ trước khi sửa tiếp.
3. **Hình hiện chữ ký (tuỳ chọn, sau):** khung chữ ký hiện trên trang (tên, ngày, lý do, vị trí), có thể dùng ảnh chữ ký từ thư viện chữ ký ảnh hiện có.
4. **Xác minh:** hiển thị trạng thái chữ ký của PDF đang mở (có/không, hợp lệ/không, tài liệu bị sửa sau khi ký) ở mức cơ bản.
5. **Để sau:** dấu thời gian (TSA), PAdES-LT, Windows Certificate Store, thẻ USB token.

## Bất biến
Không ghi mật khẩu hay khoá riêng vào log, `settings.json` hay `crash.log`; xoá bộ nhớ nhạy cảm sau khi ký nếu thư viện cho phép; chữ giao diện dùng cặp `tr("Việt", "English")`; không `unwrap()` mới ở UI; lỗi ký phải báo bằng thông báo rõ ràng, không panic.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Test tự động: ký PDF mẫu bằng chứng thư tự ký tạo trong test, kiểm `/ByteRange` phủ toàn bộ file trừ vùng `/Contents`, băm khớp, giải CMS lại được. Thử tay bắt buộc: mở file đã ký bằng Adobe Acrobat Reader và một trình đọc khác; sửa 1 byte rồi xem báo "đã bị thay đổi".

## Xong khi
PDF ký bằng .pfx tự ký mở được ở ít nhất hai trình đọc với chữ ký đúng cấu trúc; không phá file gốc; mật khẩu không lọt ra log. Phần để sau không làm.
