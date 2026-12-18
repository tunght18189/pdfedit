# WO-1: Force close, ghi log lỗi, tăng độ bền

**Giao cho:** Claude Code (model mạnh). Việc này chạm vòng đời luồng, pdfium và Windows.

## Bối cảnh (đã kiểm tra trong code)
- Người dùng báo app "lâu lâu bị force close", không có dấu vết nào.
- Chưa có `panic::set_hook` (tìm `panic`, `set_hook`, `catch_unwind` trong `src/` không có kết quả).
- `Cargo.toml` `[profile.release]` đặt `panic = "abort"` và `strip = true`: một panic ở BẤT KỲ luồng nào (OCR, AI, tải gói, cổng nhận file) làm chết cả app. Bản Windows chạy `windows_subsystem = "windows"` nên không có cửa sổ lỗi.
- Luồng nền: `src/ui/ocrui.rs:256`, `src/ui/aiui.rs` (279, 397, 716, 726, 739), `src/ai/local.rs:544`, `src/ui/instance.rs` (26, 108), `src/main.rs:34`.
- Điểm nghi ngờ: `.unwrap()` trong `src/ui/view.rs` (`screen_rects[..].unwrap()`, `self.text_edit.take().unwrap()`, `sel_info.as_ref().unwrap()`), `src/ui/mod.rs:461-463,882-883,1045`, `src/ui/annotui.rs` (255, 300, 461, 489), `src/engine/textedit.rs`, `src/engine.rs:582,1056,1067`, `src/engine/ocr.rs:121`; `Mutex::lock().unwrap()` trong `src/ai/local.rs`, `src/ui/instance.rs:132`.

## Được sửa
- `src/main.rs` (cài hook ở đầu `main`), `src/paths.rs` (nếu cần hàm đường dẫn log)
- Các `unwrap()` ở danh sách trên, thay bằng xử lý lỗi hoặc bỏ qua khung hình an toàn
- `Cargo.toml` `[profile.release]` (xem quyết định bên dưới)

## Cấm đụng
`third_party/`, logic OCR/AI/hiển thị, bố cục giao diện, `save_session` và logic tab (thuộc WO-3).

**Ranh giới giữa các WO:** chỉ WO-1 được sửa `Cargo.toml` và `main.rs`. WO-1 nên được gộp vào `main` TRƯỚC các WO khác.

## Việc cần làm
1. Cài `std::panic::set_hook` ngay đầu `main`: ghi vào `<data_dir>/crash.log` (nối thêm, tạo thư mục nếu thiếu, cắt log khi > ~200 KB): thời gian, tên luồng, `file:line`, thông điệp, `std::backtrace::Backtrace::force_capture()`. Hook không được tự panic.
2. Panic ở luồng chính: hiện hộp thoại (dùng `rfd`, đã có sẵn) báo "PdfEdit gặp lỗi và phải đóng", kèm đường dẫn `crash.log`. Luồng nền: chỉ ghi log.
3. Quyết định `panic = "abort"` → `"unwind"`: thử `unwind` để lỗi ở luồng OCR/AI/tải không giết cả app. Nếu chọn, phải kiểm tra mọi luồng nền báo lỗi về giao diện (không để thanh tiến trình treo mãi) và thay `Mutex::lock().unwrap()` bằng `unwrap_or_else(|e| e.into_inner())` để khoá bị nhiễm độc không gây panic dây chuyền.
4. Cân nhắc bọc phần vẽ mỗi khung hình (`impl eframe::App for App`, `fn ui` trong `src/ui/mod.rs`) bằng `catch_unwind`: hiện thông báo trong app, chặn lặp vô hạn (ví dụ 3 lỗi liên tiếp thì hiện hộp thoại và thoát). Chỉ làm nếu bước 3 chọn `unwind`; ghi rõ rủi ro trạng thái dở dang vào mô tả commit.
5. Rà các `unwrap()` ở danh sách nghi ngờ; ưu tiên chỗ phụ thuộc chỉ số trang, `screen_rects`, `take()` trạng thái sửa chữ.
6. `panic hook` KHÔNG được gọi `save_session` hay bất kỳ mã lưu tài liệu nào (không an toàn khi đang panic). Chỉ ghi log và hiện hộp thoại.
7. Chỉ ghi vào log đường dẫn và tên file ở mức cần thiết; tuyệt đối không ghi API key hay nội dung tài liệu.

## Bất biến
Không `unwrap()` mới ở UI; giữ `text_clipboard`; không đổi `clipboard_shortcuts`; không in API key.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Thêm lệnh thử tạm (ví dụ biến môi trường) để gây panic ở luồng chính và luồng nền, xác nhận `crash.log` có nội dung; gỡ lệnh thử trước khi commit. Trên Windows: chạy bản release và xác nhận hộp thoại hiện, app không thoát im lặng.

## Xong khi
Có `crash.log` cho cả hai loại panic; panic ở luồng nền không làm đóng app (nếu chọn `unwind`); danh sách `unwrap()` nghi ngờ đã xử lý hoặc có ghi chú lý do giữ. Không mở rộng phạm vi.
