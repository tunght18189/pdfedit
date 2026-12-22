# PdfEdit

Trình sửa PDF scan/ảnh bằng Rust, lấy cảm hứng từ Bluebeam Revu và PDF-XChange Editor.
Repo: github.com/tunght18189/pdfedit. Luôn trả lời bằng tiếng Việt.
Máy phát triển: Windows (VS Code). Có thể tự chạy và test cả nhánh `cfg(windows)`.

## Tech stack (phiên bản thực tế, đừng viết theo API bản cũ)
- UI/state: `eframe`/`egui` 0.38 (`egui-winit` 0.38.1); state trong `App`/`Settings` (serde, `settings.json`).
- PDF/OCR: `pdfium-render` 0.9.7 (vendored `third_party/pdfium-render`, KHÔNG sửa nếu không bắt buộc), Tesseract `vie+eng`.
- AI: `ureq` 3.6 (`platform-verifier`), `zip` 9.9. `llama-server` offline (Qwen3.5-2B-Q4_K_M) hoặc API chuẩn OpenAI (`/v1/chat/completions`, SSE): Gemini, Custom.
- Windows/build: `windows` 0.101, `windows-sys` 0.61 (Job Object), Inno Setup, GitHub Actions.

## Cấu trúc
- `src/engine/`: PDF (pdfium), OCR (`ocr.rs`), sửa chữ.
- `src/ui/`: `mod.rs`, `menus.rs`, `view.rs`, `textool.rs`, `ocrui.rs`, `aiui.rs`, `settings.rs`, `util.rs`.
- `src/ai.rs` (cổng AI), `src/ai/local.rs` (llama-server, tải gói offline có resume, Job Object), `src/ai/tasks.rs` (sửa OCR, tóm tắt, dịch).
- `.github/release-notes/v<ver>.md`: ghi chú phát hành.

## Lệnh
- Sửa code hằng ngày: `cargo check -q` (ưu tiên, nhẹ).
- Test/lint: `cargo test -q`, `cargo clippy -- -D warnings`, `cargo fmt`.
- Chốt tính năng: `cargo build --release` / `cargo run --release -- file.pdf`.

## Quy ước & cạm bẫy (QUAN TRỌNG)
- `cargo fmt` trước khi commit. Không `unwrap()` trong code UI. Chữ giao diện: tiếng Việt có dấu.
- Tìm hàm bằng Grep trước, chỉ đọc đúng vùng cần sửa. Bỏ qua `third_party/`, `target/`.
- Clipboard: `clipboard_shortcuts: false` (main.rs) tắt Ctrl+C/X/V mặc định của egui; `ui::util::text_clipboard` xử lý thay. Đừng gỡ.
- AI trong UI: không gọi trực tiếp `ai_text_task` ở `view.rs` (lỗi borrow E0499); đẩy qua hàng đợi `ai.pending_text`.
- Đã xử lý, không làm lại: `-ctk q8_0` lỗi với model nhỏ (tự thử lại không cờ); TLS `UnknownIssuer` (dùng `PlatformVerifier`).
- Sửa dấu OCR bằng AI: chỉ nhận dòng có Levenshtein (không dấu) <= max(2, len/4).
- Linux/CI: UI test bằng Xvfb + python-xlib và server OpenAI giả. Chỉ áp dụng khi chạy trên Linux.
- Giao việc theo lát nhỏ: dùng mẫu `docs/work-order-template.md`.
- Bảo mật: không đụng `PdfEdit-data`; không đọc/commit `.env`, `settings.json`; không in API key ra log.

## Phát hành
- CHỈ phát hành khi người dùng yêu cầu rõ ràng cho từng bản.
- Nâng `version` trong `Cargo.toml` → tạo `.github/release-notes/v<ver>.md` → commit → xin phép rồi mới `git push`.
- CI tự tạo tag + 4 file (PdfEdit.exe, PdfEdit-Portable.exe, PdfEdit-Portable.zip, PdfEdit-Setup.exe). Báo xong khi CI xanh và đủ 4 file.

## Tiến độ bàn giao hiện tại
- **Tech stack & thư viện thực tế đang dùng:** xem mục "Tech stack" ở trên.
- **Đã hoàn thành:** v0.1.0 → v0.10.0. Chú thích, sửa chữ, OCR, thumbnail, zoom/fit, nhớ cửa sổ, app PDF mặc định, trợ lý AI, gói AI offline, WO-1→WO-7 (crash.log, Undo/Typewriter, tab/phiên, tìm kiếm, Ribbon, ký số, mật khẩu AES-256), WO-8 chuyển đổi (`src/convert/`: extract → layout/tables/scan → IR → writers docx/xlsx/md/txt/image; OCR trang scan; AI sửa OCR opt-in).
- **Đang làm dở:** không có. v0.10.0 phát hành sau PR #15–#19 (WO-8a→8e). Chờ phản hồi dùng thật với PDF thật (hoá đơn, COA, bảng kê, scan); file hay phải chỉnh: `src/convert/layout.rs`, `src/convert/tables.rs`, `src/convert/writers/{docx,xlsx}.rs`. Thử tay: test `manual_convert` (`PDFEDIT_CONVERT_IN/OUT`, `--ignored`), mở kết quả bằng Word/Excel qua COM.
- **Lỗi tồn đọng & Hướng đã thử nhưng chưa được:**
  - Chưa đánh giá chất lượng thật của Qwen3.5-2B khi sửa OCR; Gemini và GPU Vulkan trên Windows mới được người dùng thử kết nối, chưa đo kỹ.
  - WO-8 mới thử bằng PDF mẫu do Word/PDFium tạo, chưa có bộ regression PDF thật. Windows OCR en-US (máy dev chưa có Tesseract `vie`) đọc sai dấu và bỏ sót số ngắn trong ô bảng — giới hạn của bộ OCR. HTML/PPTX để sau.
  - Không còn bug mở. Các lỗi đã giải quyết nằm ở mục "Quy ước & cạm bẫy"; đừng thử lại hướng cũ.
