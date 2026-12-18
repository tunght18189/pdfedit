# WO-3: Thanh tab nhiều dòng, kéo thả sắp xếp, nhớ trang đang mở

**Giao cho:** có thể giao Gemini 4 Neon (nhánh riêng, ví dụ `feat/tabs`), sau đó nhờ Claude Code review diff trước khi gộp.

## Bối cảnh
- Mở nhiều tab thì thanh tab dài ra và phải kéo thanh trượt ngang. Mong muốn: tab nhiều dòng (tối ưu nhất), hoặc tuỳ chọn thu ngắn tên các tab phụ.
- Muốn kéo thả để đổi vị trí tab.
- Muốn nhớ trang đang mở (và nên là zoom) của từng tài liệu từ lần đóng gần nhất.
- Đã có `fn save_session` trong `src/ui/mod.rs`: ĐỌC TRƯỚC, mở rộng nó, đừng viết lại. Kiểm tra nó đang lưu gì và khôi phục ở đâu.

## Được sửa
Phần tab và phiên làm việc trong `src/ui/mod.rs`, `src/ui/settings.rs` (thêm field với `#[serde(default)]` để `settings.json` cũ vẫn đọc được), file tab mới nếu cần (`src/ui/tabbar.rs`).

## Cấm đụng
`third_party/`, `src/ai/`, `src/engine/`, `src/ui/view.rs`, `src/ui/aiui.rs`, `src/ui/util.rs::text_clipboard`, `Cargo.toml`, `main.rs`, logic chọn/Undo/Typewriter (thuộc WO-2).

**Ranh giới giữa các WO:**
- Không thêm thư viện mới; chỉ dùng crate đã có trong `Cargo.toml`.
- `src/ui/mod.rs` cũng bị WO-2 sửa: ở đây chỉ đụng thanh tab, kéo thả tab và `save_session`, không đụng trạng thái chọn/Undo.
- Không thêm phím tắt mới (kể cả Ctrl+Tab, Ctrl+W); Ctrl+Z / Ctrl+Y thuộc WO-2.
- Không đổi kiến trúc trạng thái: repo đã có nhiều tab (`self.docs`, `tab.zoom`, `tab.sel`), chỉ vẽ lại thanh tab và mở rộng phiên.
- WO-3 gộp vào `main` SAU WO-1 và TRƯỚC WO-2.

## Việc cần làm
1. **Tab nhiều dòng:** tự xuống dòng khi hết chiều ngang, tối đa 3 hàng; quá thì thu gọn các tab phụ (tên ngắn kèm `…`) và có nút danh sách tab. Tab đang mở luôn hiện đủ tên. Tuỳ chọn trong Cài đặt: nhiều dòng / thu ngắn tên.
2. **Kéo thả đổi chỗ:** có vạch báo vị trí chèn; chỉ đổi thứ tự khi đã kéo quá vài pixel để không bị giật; chỉ đổi thứ tự trong danh sách, không động vào nội dung tài liệu.
3. **Nhớ trạng thái:** lưu đường dẫn, trang hiện tại, zoom của từng tab và tab đang chọn. Ghi file kiểu nguyên tử (ghi tạm rồi đổi tên). Khi khôi phục: bỏ qua file không còn tồn tại; chỉ nạp tài liệu của tab đang chọn, các tab khác nạp khi bấm vào (lazy). Không tự mở lại hàng chục tài liệu cùng lúc.

## Bất biến
Không `unwrap()` mới ở UI; `settings.json` cũ phải đọc được; chữ giao diện tiếng Việt có dấu; không in đường dẫn ngoài ý muốn ra log.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Unit test cho logic thuần: đổi thứ tự tab, cắt tên tab, tuần tự hoá và khôi phục phiên (kể cả file bị thiếu). Thử tay với 15–20 tab.

## Xong khi
Không còn thanh trượt ngang cho tab; kéo thả hoạt động; đóng rồi mở lại app khôi phục đúng trang. Không mở rộng phạm vi.
