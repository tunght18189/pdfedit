# WO-5: Giao diện Ribbon kiểu PDF-XChange (làm theo hai giai đoạn)

**Giao cho:** Giai đoạn A (kiểm kê lệnh + Command Registry + sơ đồ nhóm tab) giao Claude Code, vì chạm toàn bộ thanh menu và phím tắt. Giai đoạn B (vẽ Ribbon) chỉ bắt đầu sau khi người dùng DUYỆT sơ đồ của giai đoạn A. Từ B, phần nhãn tiếng Việt/Anh, tên icon và tooltip có thể giao Gemini 4 Neon; phần bố cục và co giãn theo cửa sổ giữ ở Claude Code.

## Bối cảnh
- Người dùng muốn tổ chức lại giao diện theo Ribbon như PDF-XChange, nhưng CHƯA chốt danh sách lệnh. Vì vậy KHÔNG đập menu hiện có; làm từng bước, mỗi bước app vẫn chạy được.
- Hiện thanh menu nằm ở `src/ui/menus.rs` (`menu_bar`, `view_menu`, `comment_menu`, `page_ops_buttons`, `window_menu`, `help_menu`...) và xử lý phím tắt đầu tệp đó. Thanh công cụ có nút Back/Forward (WO-2), tab ở `src/ui/tabbar.rs` (WO-3), panel bên ở `src/ui/panes.rs`.
- Phải làm sau WO-4 (Find thêm mục menu và phím tắt) để không đụng `menus.rs` hai nơi.

## Được sửa
Giai đoạn A: tệp mới `src/ui/commands.rs` (Command Registry), `docs/ribbon-plan.md` (sơ đồ để người dùng duyệt). Chỉ đổi `menus.rs` đủ để menu cũ vẫn gọi lệnh qua Registry.
Giai đoạn B: tệp mới `src/ui/ribbon.rs`; `menus.rs`, `mod.rs` ở chỗ gắn Ribbon; `settings.rs` (tuỳ chọn Ribbon/Menu cổ điển, `#[serde(default)]`).

## Cấm đụng
`third_party/`, `src/engine/`, `src/ai/`, logic bên trong các lệnh (chỉ nối, không viết lại), `Cargo.toml`/`main.rs` (không thêm thư viện).

## Việc cần làm
**A1. Kiểm kê lệnh:** liệt kê MỌI lệnh hiện có (menu, nút thanh công cụ, phím tắt, menu chuột phải `src/ui/ctxmenu.rs`) vào bảng: id, nhãn Việt/Anh, phím tắt, điều kiện bật (cần tài liệu, cần chọn object...), nơi đang gọi.
**A2. Command Registry (`commands.rs`):** mỗi lệnh có `id`, nhãn `tr(..)`, icon (ký tự/emoji như hiện tại, chưa cần ảnh), phím tắt, hàm `enabled(&App)` và hàm chạy. Menu cũ gọi qua Registry; hành vi không đổi; phím tắt đọc từ Registry.
**A3. `docs/ribbon-plan.md`:** đề xuất nhóm lệnh vào các tab kiểu PDF-XChange (ví dụ Home / Comment / Edit / Pages / View / Protect, theo lệnh thực có) và nhóm trong từng tab, kèm ảnh phác (ASCII hoặc bảng). DỪNG ở đây, báo người dùng duyệt hoặc sửa.
**B1. Ribbon renderer (`ribbon.rs`):** chỉ vẽ các tab/nhóm theo sơ đồ đã duyệt, gọi vào Registry; nút xám khi `enabled` sai; co lại (hiện chỉ icon, rồi menu tràn) khi cửa sổ hẹp; thu gọn/ghim Ribbon.
**B2. Tuỳ chọn** trong Cài đặt: "Giao diện: Ribbon / Menu cổ điển" (giữ menu cũ để so sánh và lui về).

## Bất biến
Chữ giao diện dùng cặp `tr("Việt", "English")`; không `unwrap()` mới ở UI; giữ `text_clipboard`, hàng đợi `ai.pending_text`, Undo theo tài liệu (WO-2); mọi phím tắt cũ vẫn chạy; app luôn chạy được sau mỗi commit; không đổi hành vi lệnh.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Unit test: Registry không trùng `id`, không trùng phím tắt. Thử tay từng lệnh trong bảng A1 ở cả Ribbon và menu cổ điển; đổi cỡ cửa sổ; màn hình DPI cao.

## Xong khi
A: bảng lệnh + Registry + sơ đồ được người dùng duyệt. B: Ribbon dùng được thay menu, quay lại menu cổ điển được, không lệnh nào mất.
