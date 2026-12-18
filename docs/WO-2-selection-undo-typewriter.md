# WO-2: Chọn object, sửa ngay khi click, Undo/Redo, Typewriter

**Giao cho:** Claude Code (model mạnh). Chạm hit-test, trạng thái chọn và đồng bộ với flatten.

## Bối cảnh (theo phản ánh của người dùng)
- Textbox tích "Done" xong thì khó sửa lại (tính năng sửa nằm sâu trong menu). Mong muốn: object của mọi công cụ chưa flatten vào trang thì click vào là thao tác ngay.
- Textbox/highlight sau khi Done, bấm ra vùng khác thì viền xanh nét đứt không mất.
- Thiếu nút Back/Forward (Undo/Redo) trên thanh công cụ cho thao tác sửa.
- Muốn công cụ Typewriter như PDF-XChange: đặt con trỏ và gõ, không viền box, ô tự giãn theo chữ.

## Trước khi sửa (bắt buộc)
Dùng Grep tìm trong `src/ui/` (không đọc cả file): trạng thái chọn (`sel`, `sel_info`, `annot_edit`, `text_edit`), hit-test trong `src/ui/view.rs`, `src/ui/annotui.rs`, `src/ui/textool.rs`, thanh công cụ trong `src/ui/menus.rs`. Ghi lại ngắn gọn trong mô tả commit: object hiện lưu ở đâu (pdfium/annotation hay lớp tạm), "flatten" xảy ra ở hàm nào. Đừng giả định tên hàm.

## Được sửa
`src/ui/view.rs`, `src/ui/annotui.rs`, `src/ui/textool.rs`, `src/ui/menus.rs`, `src/ui/mod.rs` (chỉ phần trạng thái tab/lệnh), tệp mới `src/ui/history.rs` nếu cần.

## Cấm đụng
`third_party/`, `src/ai/`, `src/engine/ocr.rs`, `src/ui/aiui.rs`, `src/ui/util.rs::text_clipboard`, `Cargo.toml`, `main.rs`, phần thanh tab và `save_session` (thuộc WO-3).

**Ranh giới giữa các WO:**
- Không thêm thư viện mới; chỉ dùng crate đã có trong `Cargo.toml`.
- `src/ui/mod.rs` cũng bị WO-3 sửa: ở đây chỉ đụng phần trạng thái lệnh/Undo, không đụng thanh tab.
- Không thêm phím tắt liên quan tab (Ctrl+Tab, Ctrl+W...). Chỉ thêm Ctrl+Z / Ctrl+Y.
- Ngăn xếp Undo/Redo gắn theo TỪNG TÀI LIỆU (cạnh `d.ed`/tab), không đặt ở cấp `App`, để chuyển tab không dính lịch sử của tài liệu khác. Trạng thái chọn (`sel`) và Typewriter cũng theo tab/tài liệu. Hiện `text_edit` và `annot_edit` đang ở cấp `App`: khi đổi tab phải huỷ hoặc commit trước.
- WO-2 gộp vào `main` SAU WO-1 và WO-3 (rebase lên `main` trước khi gộp).

## Việc cần làm (làm từng bước, mỗi bước một commit nhỏ)
1. **Tách ba trạng thái:** hover / đang chọn / đang gõ. Click vùng trống thì xoá đang chọn và đang gõ (hết viền xanh nét đứt). Hit-test theo thứ tự z từ trên xuống.
2. **Click để sửa ngay** đối với mọi object chưa flatten (textbox, highlight, typewriter, stamp...). Không cần mở menu.
3. **Undo/Redo:** `Vec<EditCommand>` (thêm/di chuyển/đổi cỡ/sửa chữ/xoá), giới hạn độ sâu (gợi ý 100), nút Back/Forward trên thanh công cụ, phím Ctrl+Z / Ctrl+Y. Không undo theo từng khung egui. Phải khớp với trạng thái flatten và lưu file.
4. **Typewriter:** đặt trỏ, gõ ngay, không viền cố định khi không chọn; chiều rộng/số dòng tự giãn theo chữ đo bằng egui; commit khi click ra ngoài hoặc nhấn Esc.

## Bất biến
Không `unwrap()` mới ở UI; giữ `ui::util::text_clipboard` (Ctrl+C/X/V trong ô chữ); mọi lệnh AI trong UI đi qua `ai.pending_text`, không gọi `ai_text_task` trực tiếp ở `view.rs` (lỗi borrow E0499); chữ giao diện tiếng Việt có dấu.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Thêm unit test cho logic thuần (hit-test theo z, ngăn xếp lệnh, giới hạn độ sâu). Thử tay: thêm textbox → Done → click lại sửa được; click vùng trống → hết viền; Undo/Redo sau nhiều thao tác; lưu rồi mở lại.

## Xong khi
Bốn việc trên chạy được, không làm hỏng sao chép/dán và chọn nhiều trang. Không đổi giao diện sang Ribbon.
