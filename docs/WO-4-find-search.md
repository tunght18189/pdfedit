# WO-4: Find (tìm trong file) và Search (tìm nâng cao)

**Giao cho:** chia hai nửa. Phần 4A (lõi tìm kiếm + test) giao Claude Code hoặc Gemini 4 Neon rồi nhờ Claude Code review. Phần 4B (thanh Find, tô sáng, phím tắt) giao được cho Gemini 4 Neon trên nhánh riêng. Phần "Search nhiều tài liệu" (mục 5) để làm SAU, không nằm trong lượt giao đầu.

## Bối cảnh (đã kiểm tra trong code)
- Chưa có tính năng tìm chữ nào trong giao diện (grep `Tìm`/`Find`/`Search` trong `src/ui/` chỉ ra nút "Tìm lại" của OCR).
- Đã có `Editor::page_text(page)` trong `src/engine/ocr.rs`: toàn bộ chữ của trang kể cả lớp chữ OCR ẩn (render mode Invisible). Nghĩa là PDF scan đã OCR tìm được bằng cùng một đường với PDF thường. Trang scan CHƯA OCR thì không có chữ để tìm: chỉ báo "trang chưa có lớp chữ, hãy chạy OCR", đừng tự OCR lại mỗi lần gõ.
- `has_ocr_layer(page)`, `page_is_scan(page)` đã có.
- Menu hiện có: Tệp, Sửa, Chú thích, Xem, Trang, Công cụ, ✨ AI, Cửa sổ, Trợ giúp (`src/ui/menus.rs`); panel bên ở `src/ui/panes.rs`.

## Được sửa
- 4A: tệp mới `src/engine/search.rs` (khai báo trong `src/engine.rs`).
- 4B: tệp mới `src/ui/findbar.rs`; chỗ nối tối thiểu trong `src/ui/mod.rs`, `src/ui/menus.rs` (mục Sửa > Tìm, Ctrl+F, F3, Shift+F3), `src/ui/view.rs` CHỈ ở đoạn vẽ lớp tô sáng kết quả; `src/ui/tab.rs` (trạng thái tìm theo tab).

## Cấm đụng
`third_party/`, `src/ai/`, `src/ui/tabbar.rs`, `src/ui/textool.rs`, `src/ui/annotui.rs`, logic Undo, `Cargo.toml`/`main.rs` (không thêm thư viện; dùng API chữ của pdfium đã có).

## Việc cần làm
**4A. Lõi (không phụ thuộc giao diện)**
1. Hàm tìm trên một trang: nhận chuỗi tìm, tuỳ chọn (phân biệt hoa thường, cả từ, bỏ dấu tiếng Việt), trả về danh sách kết quả `{page, rects (toạ độ trang, có thể nhiều hình chữ nhật nếu kết quả xuống dòng), snippet}`.
2. Chuẩn hoá chuỗi: NFC/NFD tiếng Việt, khoảng trắng, dấu gạch nối cuối dòng; mặc định không phân biệt hoa thường; có tuỳ chọn "bỏ dấu" (so khớp "viet" với "việt"). Dùng lại hàm bỏ dấu đã có trong `src/ai/tasks.rs` (`strip_marks`) hoặc tách ra chỗ dùng chung, đừng viết lại.
3. Lấy hình chữ nhật kết quả từ ký tự của pdfium (hộp ký tự); kiểm tra trang xoay (`geom`) để toạ độ đúng khi hiển thị.
4. Tìm toàn tài liệu: lặp theo trang, chạy ở luồng nền, trả kết quả dần, có huỷ; không chặn giao diện; panic ở luồng nền không được giết app (đã có khung bảo vệ từ WO-1, dùng cùng cách).
5. Bộ nhớ đệm chữ theo trang để gõ tiếp không phải đọc lại cả tài liệu; xoá đệm khi trang bị sửa (OCR, sửa chữ).

**4B. Giao diện**
1. Thanh Find (Ctrl+F): ô nhập, nút Trước/Sau (Enter, Shift+Enter, F3, Shift+F3), "k / n kết quả", các tuỳ chọn, nút đóng (Esc). Ô nhập dùng `text_clipboard` như mọi ô khác.
2. Tô sáng mọi kết quả trên trang, kết quả hiện tại đậm hơn; cuộn tới kết quả; zoom/xoay vẫn đúng chỗ.
3. Danh sách kết quả ở panel bên (số trang + snippet), bấm để nhảy tới.
4. Trang chưa có lớp chữ: báo "chưa có lớp chữ" kèm nút mở hộp OCR (`open_ocr`) sẵn có.
5. Trạng thái tìm gắn theo từng tab, nhớ từ khoá gần nhất.

## Bất biến
Mọi chữ giao diện dùng cặp `tr("tiếng Việt", "English")`; không `unwrap()` mới ở UI; giữ `ui::util::text_clipboard`; không in nội dung tài liệu ra log; Ctrl+F/F3 không đè phím tắt hiện có (kiểm tra `menus.rs` đầu hàm xử lý phím).

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Unit test cho 4A bằng PDF nhỏ tạo trong test hoặc `testdata/` (chuẩn hoá chuỗi, bỏ dấu, nhiều kết quả, kết quả xuống dòng, trang xoay). Thử tay: PDF chữ thường, PDF scan đã OCR, PDF scan chưa OCR, tài liệu 200+ trang (không treo giao diện).

## 5. Để sau (không làm trong lượt này)
Search nhiều tài liệu: chỉ mục chữ trên đĩa trong thư mục dữ liệu, truy vấn từ luồng nền. Cần bàn thiết kế riêng với người dùng trước khi viết Work Order.

## Xong khi
Ctrl+F tìm được trong PDF chữ và PDF đã OCR, tô sáng đúng vị trí kể cả khi xoay, không treo ở tài liệu lớn. Không mở rộng phạm vi.
