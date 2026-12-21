# WO-8: Chuyển đổi PDF sang DOCX / XLSX / ảnh / TXT

**Giao cho:** Claude Code (model mạnh) cho phân tích bố cục và bảng. Giao diện hộp thoại có thể giao model rẻ hơn SAU KHI API lõi chốt.

## Bối cảnh
- Đã có: trích chữ + toạ độ qua PDFium, OCR Tesseract `vie+eng` (`src/engine/ocr.rs`), cổng AI (`src/ai.rs`), `zip` (DOCX/XLSX là zip chứa XML), `fontmatch.rs`.
- Mục tiêu: giữ form cơ bản (đoạn, tiêu đề, danh sách, bảng, ảnh, thứ tự đọc), không cần giống từng pixel.
- Ribbon: thêm tab "Chuyển đổi / Convert". Test `tabs_follow_approved_plan` (`src/ui/ribbon.rs`, ~dòng 718) đang cố định 7 tab; phải cập nhật test cùng PR đầu tiên có giao diện và ghi rõ trong mô tả PR. Các lệnh mới phải có trong `COMMANDS` (test `no_command_is_lost`).

## Kiến trúc
Module mới `src/convert/`: `ir.rs` (Document → Page → Block{Paragraph, Heading, List, Table, Image}), `extract.rs` (PDFium text/path/image → thô; OCR cho file scan), `layout.rs` (dòng → đoạn → cột, tiêu đề theo cỡ chữ/đậm, danh sách, phát hiện bảng theo đường kẻ vector và theo căn cột cho bảng không viền, xử lý `/Rotate`), `writers/{txt,md,image,docx,xlsx}.rs`. Các bộ ghi chỉ đọc từ IR. Chạy trên luồng nền với tiến độ và nút huỷ (theo mẫu `ocrui.rs`).

## Chia lát (mỗi lát một PR)
1. **8a:** IR + ảnh (PNG/JPG qua pdfium render, chọn DPI) + TXT + Markdown + hộp thoại và tab Chuyển đổi.
2. **8b:** layout (dòng, đoạn, tiêu đề, danh sách) + DOCX (font ánh xạ qua `fontmatch.rs`, ảnh nhúng).
3. **8c:** phát hiện bảng + XLSX (sheet theo bảng, gộp ô, số/ngày giữ kiểu khi nhận ra được) + bảng trong DOCX.
4. **8d:** đường OCR cho file scan (khối chữ và toạ độ Tesseract → IR).
5. **8e (opt-in):** AI chỉnh IR. Mặc định TẮT. Gửi ảnh trang lên Gemini/Custom API; bật lần đầu phải có hộp thoại cảnh báo rõ "nội dung trang rời khỏi máy" và đi qua `ai.pending_text`/hàng đợi hiện có, không gọi trực tiếp từ `view.rs`. Đường offline (heuristic + OCR) luôn chạy độc lập, không phụ thuộc AI.
6. **Để sau / chỉ khi có nhu cầu:** HTML (nếu tái dùng IR rẻ), PPTX.

## Được sửa
`src/convert/` (mới), `src/ui/convertui.rs` (mới), nối tối thiểu vào `commands.rs`, `ribbon.rs`, `menus.rs`. Không thêm thư viện nếu tự ghi XML được; nếu cần, báo người dùng trước.

## Cấm đụng
`third_party/`, `src/ai/local.rs`, `src/sign/`, logic Undo/chỉnh sửa.

## Bất biến
Không in API key hoặc nội dung trang ra log; không gửi dữ liệu ra ngoài khi AI tắt; chữ UI `tr("Việt", "English")`; không `unwrap()` mới ở UI; file gốc không bị sửa; PDF mã hoá (WO-7) mở được thì chuyển đổi được.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`. Test đơn vị cho `layout.rs` bằng IR dựng sẵn. **Bộ regression:** người dùng cung cấp PDF thật (invoice/COA/bảng kê, bảng có viền và không viền, file scan, file có `/Rotate`) trong thư mục ngoài repo (không commit, có thể chứa dữ liệu nhạy cảm). Mỗi PR chạy lại và ghi so sánh trước/sau vào mô tả PR. Thử tay: mở DOCX/XLSX kết quả bằng Word/Excel, đối chiếu mắt với PDF gốc.

## Xong khi
Từng lát đạt tiêu chí riêng. Chuẩn chung: văn bản và bảng trên mẫu có chữ ra đúng thứ tự đọc, bảng có viền thành ô Excel đúng hàng/cột, tiếng Việt có dấu đúng. Không hứa ngang chất lượng AI đọc hiểu với bảng phức tạp (nhiều cột lồng, không viền).
