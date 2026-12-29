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
- `src/ui/`: `mod.rs`, `menus.rs`, `view.rs`, `textool.rs`, `textsel.rs`, `outlineui.rs`, `ocrui.rs`, `aiui.rs`, `printui.rs`, `settings.rs`, `util.rs`.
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
- Dòng chữ nhiều cụm (căn cột bằng dấu cách, một text object): `TextRun`/`ObjInfo` có `part` là cụm ảo; chỉ tách object lúc thật sự sửa. Mọi thao tác trên đối tượng đang chọn phải đi qua `edit_cluster` / `render_cluster` (không gọi thẳng theo `index`, sẽ tác động cả dòng). Đừng gom dòng bảng thành đoạn văn: dàn lại đoạn làm mất khoảng trắng căn cột.
- Chữ trong Form XObject lồng nhau (PDF Chrome / Canva, mỗi ký tự một object): `src/engine/nested.rs`. `TextRun::index >= NESTED` là chỉ số ảo, không đưa thẳng vào `objects().get()`; muốn sửa phải qua `lift` (gỡ lệnh vẽ chữ khỏi form bằng `lopdf`, vẽ lại ở cấp trang). PDFium không ghi lại được nội dung form. So object với `p.text()` phải dùng cùng một `PdfPage` (`walk_objects`). Chữ / hộp ký tự lấy từ `page_search_text` (đã sửa hộp sai của ký tự có `/ActualText` và gộp dấu rời), không đọc `chars()` trực tiếp.
- Ảnh trong form lồng nhau: lấy khung bằng `Editor::nested_images` (đọc dòng lệnh, tính vùng cắt), không dùng `bounds()` của PDFium (Canva cắt một góc từ tấm ảnh lớn nên khung bị to và trùng nhau).
- Liên kết (`src/engine/link.rs`): dò bằng cách duyệt chú thích, không dùng `FPDFLink_GetLinkAtPoint` (PDFium nhớ danh sách cũ). Chỉ mở http / https / mailto qua `web_address`.
- Đọc thành tiếng (`src/speech.rs`): giọng WinRT cài sẵn trong Windows; SAPI cũ không thấy giọng Việt.
- Mục lục (`src/engine/outline.rs`): PDFium không ghi được mục lục, và hoàn tác / sắp trang làm gãy đích trong file. `Editor::outline` giữ bản riêng (đích là số trang), ghi lại bằng `lopdf` khi lưu nếu `outline_stale`. Thao tác trang mới phải gọi `remap_outline` / `outline_after_insert`; chỗ nào thay trang bằng bản sao thì gọi `touch_outline`. Muốn lấy byte của tài liệu để ghi ra file, dùng `to_bytes`. File có mật khẩu chỉ xem được mục lục.
- Bôi đen / redaction (`src/engine/redact.rs`, UI `src/ui/redactui.rs`): đánh dấu (`redact_marks`, chỉ trong bộ nhớ) rồi `apply_redactions` làm trên bản sao, đọc lại chữ để kiểm tra, sót thì đổi cả trang thành ảnh; `clean` (lopdf) dọn chú thích, trường biểu mẫu, `/ActualText`, cây cấu trúc và XObject cũ còn nằm trong tài nguyên. Đừng thay bằng `erase` (chỉ phủ màu lên chữ bị cắt ngang). File có mật khẩu thì từ chối.
- Đừng gọi `get_processed_image` trên trang đang mở: pdfium-render làm đổi ma trận ảnh của trang (co ảnh lại). Cần thì gọi trên `backup_page`.
- Phông giao diện không có chữ Hán / Hàn: gọi `ui::util::ensure_cjk` trước khi vẽ chữ lấy từ tài liệu.
- Lưu file có chữ ký số (`/ByteRange`, vd. giấy phép Sở ký CAdES): `save_doc_ex` không ghi đè ngay mà mở `signed_save_dialog` (bản sao / ghi đè hỏng chữ ký / huỷ), nhớ đồng ý theo tài liệu ở `signed_overwrite_ok`. "Không lưu được" trên file ký số là do chặn này, không phải file bị khóa.
- AI trong UI: không gọi trực tiếp `ai_text_task` ở `view.rs` (lỗi borrow E0499); đẩy qua hàng đợi `ai.pending_text`.
- Đã xử lý, không làm lại: `-ctk q8_0` lỗi với model nhỏ (tự thử lại không cờ); TLS `UnknownIssuer` (dùng `PlatformVerifier`).
- Sửa dấu OCR bằng AI (`ai::tasks`): chỉ nhận dòng có Levenshtein (không dấu, kể cả ä/å/ö/ü của OCR en-US) <= max(2, len/4). Nguồn đọc được ảnh thì thêm: dòng bị chặn được cắt ảnh cho AI đọc lại, chỉ nhận khi khớp lần sửa đầu và dài 0,6–1,6 lần gốc (`reread_ok`); ô bảng có mực mà OCR đọc rỗng cho AI đọc ảnh ô, chữ phải hợp bề rộng vùng mực (`cell_text_ok`). Gọi AI tự thử lại khi 429/5xx.
- Hồi quy chuyển đổi: `src/convert/regression.rs` dựng PDF mẫu và so với `src/convert/regression/*.txt`. Cố ý đổi kết quả thì chạy `PDFEDIT_BLESS=1 cargo test --lib regression` rồi đọc diff.
- PDFium chỉ gắn được một lần mỗi tiến trình; `init_pdfium` nhớ bản đã tải. Đừng bỏ phần nhớ này: test PDFium sẽ lặng lẽ bị bỏ qua mà vẫn báo xanh.
- Chuyển đổi docx: không đặt `trHeight` cho hàng nhiều dòng (Word đẩy cả hàng sang trang → phình trang); ngắt trang dùng đoạn 1 pt thay đoạn sau bảng (tránh trang trắng). Biểu mẫu khung 1 cột có hàng tô màu / ≥4 hàng vẫn là bảng.
- Linux/CI: UI test bằng Xvfb + python-xlib và server OpenAI giả. Chỉ áp dụng khi chạy trên Linux.
- In ấn (`src/print/`, WO-9): mọi lệnh gọi máy in chỉ chạy trong tiến trình con `--print-worker` (driver / máy in mạng có thể treo); xem trước và in dùng chung `plan::plan`; số bản hoặc driver hoặc app lặp, không cả hai. `PrintSettings::vector` lưu với khoá `vector_on` (khoá cũ `vector` của v0.11.0 cố ý bỏ qua), đừng đổi lại. Test in thật: `cargo test --lib print:: -- --include-ignored`.
- VRAM (card 2 GB dễ cạn, có thể treo cả màn hình): đừng vẽ chữ egui lớn với cỡ thay đổi liên tục (mỗi cỡ thêm vào atlas font, tới 256 MB); dựng ở một cỡ cố định rồi `TextShape::transform`. `gpu_options` (main.rs) xin VRAM theo khối nhỏ, đừng gỡ.
- Giao việc theo lát nhỏ: dùng mẫu `docs/work-order-template.md`.
- Bảo mật: không đụng `PdfEdit-data`; không đọc/commit `.env`, `settings.json`; không in API key ra log.

## Phát hành
- CHỈ phát hành khi người dùng yêu cầu rõ ràng cho từng bản.
- Nâng `version` trong `Cargo.toml` → tạo `.github/release-notes/v<ver>.md` → commit → xin phép rồi mới `git push`.
- CI build + test mọi PR; chỉ khi vào `main` (có ghi chú, tag chưa tồn tại) mới tự tạo tag + 4 file (PdfEdit.exe, PdfEdit-Portable.exe, PdfEdit-Portable.zip, PdfEdit-Setup.exe). Báo xong khi CI xanh và đủ 4 file.

## Tiến độ bàn giao hiện tại
- **Tech stack & thư viện thực tế đang dùng:** xem mục "Tech stack" ở trên.
- **Đã hoàn thành:** v0.1.0 → v0.14.1 (v0.14.1: hộp thoại tạo file mới mở ở thư mục file gốc (dùng `ui::util::save_dialog`, đừng gọi thẳng `rfd::FileDialog` khi lưu); v0.14.0: phím mũi tên chuyển trang (`key_step` ở `tab.rs`), bôi đen / redaction; v0.13.0: sửa chữ trong form lồng nhau, Chọn chữ, Mục lục, liên kết, đọc thành tiếng, chuyển đổi PDF Chrome / Canva, giảm VRAM; v0.12.0: sửa / chọn / di chuyển từng cụm chữ, in vector bật sẵn; v0.10.1: sửa vỡ khung khi chuyển đổi biểu mẫu SDS / phiếu scan, AI đọc lại dòng & ô OCR bỏ sót, sửa crash GPU; v0.10.2: hộp chọn lưu bản sao / ghi đè khi file có chữ ký số; v0.10.3: thanh chú thích dọc (Ribbon) 1 cột icon rộng 42 px, thuộc tính sang cửa sổ nổi nút 🎨; v0.11.0: in ấn, WO-9). Chú thích, sửa chữ, OCR, thumbnail, zoom/fit, nhớ cửa sổ, app PDF mặc định, trợ lý AI, gói AI offline, WO-1→WO-7 (crash.log, Undo/Typewriter, tab/phiên, tìm kiếm, Ribbon, ký số, mật khẩu AES-256), WO-8 chuyển đổi (`src/convert/`: extract → layout/tables/scan → IR → writers docx/xlsx/md/txt/image; OCR trang scan; AI sửa OCR opt-in), WO-9 in ấn (`docs/WO-9-print.md`, 9a→9e; người dùng đã in thử ra giấy, đạt; in vector mặc định bật từ bản sau v0.11.0).
- **Máy mới:** cài Rust stable + Visual Studio Build Tools (Desktop development with C++), `gh auth login`, clone là build được (pdfium có sẵn trong repo). `settings.json` / API key không nằm trong git: nhập lại trong app. Tesseract `vie+eng` cài riêng nếu cần OCR tiếng Việt.
- **Bản kế tiếp:** chưa có gì chờ phát hành. Đề xuất: kéo thả mục lục, liên kết tới trang khác, tạo mục lục từ tiêu đề. In vector (bật sẵn từ v0.12.0) chưa thử trên máy in PostScript; nếu có báo in sai thì xem `needs_image` ở `src/print/render.rs`.
- **Đang làm dở:** không có việc code dở. Chờ phản hồi dùng thật với PDF thật (hoá đơn, COA, bảng kê, scan); file hay phải chỉnh: `src/convert/layout.rs`, `src/convert/tables.rs`, `src/convert/writers/{docx,xlsx}.rs`. Thử tay: test `manual_convert` (`PDFEDIT_CONVERT_IN/OUT`, `--ignored`; `PDFEDIT_CONVERT_FMT=md,docx` chọn định dạng; `PDFEDIT_CONVERT_AI=1` hoặc `=<settings.json>` bật AI), xuất docx → PDF bằng Word COM rồi render PNG để so với bản gốc (đếm trang bằng `ComputeStatistics(2)`).
- **Lỗi tồn đọng & Hướng đã thử nhưng chưa được:**
  - Chưa đánh giá chất lượng thật của Qwen3.5-2B khi sửa OCR; Gemini và GPU Vulkan trên Windows mới được người dùng thử kết nối, chưa đo kỹ.
  - WO-8 đã thử với 3 PDF thật (2 phiếu SDS Word, 1 phiếu xuất kho scan), bộ hồi quy trong repo chỉ dùng PDF tự dựng, chưa có PDF thật. Windows OCR en-US (máy dev chưa có Tesseract `vie`) đọc sai dấu, bỏ sót chữ ngắn — bật AI Gemini sửa gần hết. Còn lại: phần đầu trang scan có con dấu đè (chữ con dấu lẫn vào, bố cục đầu trang lộn), chữ nghiêng nhạt ngoài bảng bị sót, chưa giữ chỉ số dưới (K₄P₂O₇). HTML/PPTX để sau.
  - Không còn bug mở. Các lỗi đã giải quyết nằm ở mục "Quy ước & cạm bẫy"; đừng thử lại hướng cũ.
