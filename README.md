# PdfEdit – sửa PDF scan / ảnh, thao tác trực tiếp như Bluebeam

Viết bằng Rust, dùng **egui** cho giao diện và **PDFium** (qua `pdfium-render`) cho PDF.
Mọi thao tác ghi thẳng vào nội dung trang PDF (page objects), không dùng lớp phủ.

**Phiên bản hiện tại: 0.14.1** (Windows 10/11 64-bit). Danh sách thay đổi từng bản nằm ở
[Releases](https://github.com/tunght18189/pdfedit/releases) và thư mục `.github/release-notes/`.

Tóm tắt những gì có trong bản này: sửa chữ / ảnh trực tiếp trên trang scan, OCR (Tesseract hoặc Windows) có AI sửa dấu,
chú thích chuẩn PDF, giao diện Ribbon nhiều tab, tìm kiếm, chọn chữ, mục lục và liên kết, đọc thành tiếng,
bôi đen vĩnh viễn (redaction), mật khẩu AES-256, ký số, in nâng cao, chuyển PDF sang Word / Excel / Markdown / ảnh,
và trợ lý AI chạy ngoại tuyến hoặc qua Gemini.

## Bản Windows: 1 file exe, có portable

`pdfium.dll` (PDFium 161.0.8206, bản x64 của pdfium-binaries) đã được **nhúng sẵn vào PdfEdit.exe**,
C runtime liên kết tĩnh. Không cần cài thêm gì, kể cả VC++ Redistributable.

| File | Dùng khi |
|---|---|
| `PdfEdit.exe` | Chạy ngay. Menu **Trợ giúp → Cài vào máy** tự cài (Start Menu, Desktop, "Open with" cho PDF) |
| `PdfEdit-Portable.exe` | Cùng chương trình, tên có chữ "portable" nên luôn chạy chế độ portable |
| `PdfEdit-Portable.zip` | Thư mục portable để chép vào USB |
| `PdfEdit-Setup.exe` | Bộ cài, có trang chọn **Cài bình thường** hoặc **Portable** |

**Chế độ portable** bật khi cạnh exe có thư mục `PdfEdit-data`, file `portable.txt`, hoặc tên exe có chữ
"portable". Khi đó thư viện chữ ký và pdfium.dll giải nén đều nằm trong `PdfEdit-data`, không ghi gì
vào máy, không đụng registry. Có thể bật/tắt trong menu **Trợ giúp**.

Bình thường: dữ liệu ở `%APPDATA%\PdfEdit`, pdfium.dll giải nén một lần vào `%LOCALAPPDATA%\PdfEdit\runtime`.
Bản cài vào `%LOCALAPPDATA%\Programs\PdfEdit`, không cần quyền Administrator, gỡ trong Settings → Apps.

Muốn dùng bản PDFium khác: đặt `pdfium.dll` cạnh exe, nó được ưu tiên hơn bản nhúng.

### Cách 1 – GitHub tự build (không cần cài gì)

1. Tạo repository trên GitHub, đẩy toàn bộ thư mục này lên (gồm `.github/` và `vendor/`).
2. Vào tab **Actions → Build Windows**, chờ khoảng 10 phút.
3. Tải **PdfEdit-windows** ở mục Artifacts: có đủ 4 file ở bảng trên.
4. **Phát hành tự động:** tăng `version` trong `Cargo.toml`, tạo `.github/release-notes/v<version>.md` rồi đẩy lên `main`.
   Nếu tag `v<version>` chưa có, workflow tự tạo tag và đăng các file lên mục Releases. Pull request chỉ build và chạy
   test, không bao giờ tạo bản phát hành.

### Cách 2 – Build trên máy Windows

1. Cài Rust: https://rustup.rs (cài kèm Visual Studio Build Tools, mục "Desktop development with C++").
2. (Tuỳ chọn) Cài Inno Setup 6 nếu muốn có `PdfEdit-Setup.exe`.
3. Bấm đúp `build-windows.bat`. Kết quả trong `dist\`.

### Linux / macOS (để phát triển)

Tải pdfium từ https://github.com/bblanchon/pdfium-binaries/releases, đặt `libpdfium.so`/`.dylib` cạnh
file chạy hoặc trỏ `PDFIUM_DIR` tới thư mục chứa nó, rồi `cargo run`.

## Tính năng

**PDF Content (giống menu Edit của Bluebeam)**

| Phím | Chức năng |
|---|---|
| V | Chọn đối tượng: kéo để di chuyển, kéo 8 điểm vuông để đổi kích thước (Shift giữ tỉ lệ), kéo chấm tròn xanh để xoay tự do (Shift: bước 15°) |
| Alt + bấm | Chọn cả ảnh scan nền (mặc định bị khoá để không kéo lệch trang) |
| Shift+V / Space / chuột giữa | Pan |
| G | Snapshot Content: khoanh vùng → copy thành ảnh (giữ độ phân giải ảnh scan) |
| Shift+X | Cut Content: khoanh vùng → copy và xoá vùng gốc |
| Shift+E | Erase Content: xoá thật nội dung trong vùng |
| T | **Sửa chữ (Edit Text)**: bấm vào dòng chữ để sửa tại chỗ, bấm chỗ trống để thêm chữ mới (Enter áp dụng, Esc huỷ) |
| Shift+O | Bật/tắt Lasso (khoanh tự do) cho 3 công cụ trên |
| Ctrl+C / Ctrl+X | Copy / Cut đối tượng đang chọn (giữ nền trong suốt) |
| Ctrl+V | Dán tại vị trí chuột (cũng dán được ảnh từ clipboard Windows, ví dụ Snipping Tool) |
| Ctrl+Shift+V | Paste in Place (đúng vị trí gốc, dán được sang trang khác) |
| Del | Xoá đối tượng đang chọn (hoặc trang khi đang ở Thumbnails) |
| Ctrl+Shift+R | Xoay đối tượng 90° |
| Ctrl+Z / Ctrl+Y | Undo / Redo (40 bước) |
| Ctrl+lăn chuột, Ctrl + / Ctrl − | Zoom |
| Ctrl+9 / Ctrl+0 / Ctrl+8 | Vừa trang / Vừa chiều rộng / 100% (như Revu) |
| Ctrl+4 … Ctrl+7 | Một trang / Cuộn liên tục / Hai trang / Hai trang cuộn liên tục |
| Ctrl+2 / Ctrl+H / Ctrl+1 / Ctrl+Shift+2 | Chia dọc / Chia ngang / Chuyển khung / Bỏ chia |
| ← / →, PgUp / PgDn, Home / End, Ctrl+G | Trang trước / sau, đầu / cuối, đến trang |
| ↑ / ↓ | Cuộn trang; hết trang (hoặc trang vừa khung) thì sang trang trước / sau |
| Shift+R | Đánh dấu vùng bôi đen (redaction); bấm vào vùng để bỏ |
| Shift+T | Chọn chữ: kéo bôi đen, Ctrl+C chép, bấm đúp / ba lần chọn từ / dòng |
| Ctrl+F, F3 / Shift+F3 | Tìm trong tài liệu, kết quả sau / trước |
| Ctrl+B | Thêm dấu trang (mục lục) tại trang đang xem hoặc chữ đang chọn |
| Ctrl+P | In (xem trước, hai mặt, nhiều trang một tờ, sách nhỏ…) |
| Ctrl+R / Shift+F9 | Thước kẻ mm / Lưới |
| F4 / F11 | Ẩn hiện bảng trang / Toàn màn hình |
| Ctrl+O / Ctrl+N / Ctrl+S / Ctrl+Shift+S | Mở / Tạo mới / Lưu / Lưu thành |
| Ctrl+Tab / Ctrl+W | Chuyển tab / Đóng tab |

**Sửa chữ (T) – không làm vỡ khung, bảng, form**: rê chuột để thấy dòng chữ sẽ sửa, bấm để mở ô sửa ngay
trên dòng đó. Thanh nhỏ bên dưới cho biết font / cỡ chữ đang dùng, cho đổi cỡ chữ và bật/tắt "Giữ khung".
- Chữ sửa giữ **đúng font, cỡ, màu, kiểu đậm/nghiêng, kiểu tô và vị trí đường chân chữ** của dòng gốc. Nếu font
  nhúng trong PDF (thường chỉ nhúng các ký tự đã dùng) thiếu ký tự mới, PdfEdit tự dùng font cùng họ có trên máy
  (Times/Arial/Courier… và các biến thể Bold/Italic) – thanh trạng thái báo font thay thế.
- **Giữ khung**: PdfEdit tìm đường kẻ ô bảng, chữ bên cạnh và lề trang quanh dòng chữ; chữ dài hơn được co ngang
  (tối đa còn 75%) rồi mới thu nhỏ cỡ chữ, để không tràn qua đường kẻ. Căn lề (trái / giữa / phải) của dòng
  trong ô được giữ nguyên.
- **Thêm chữ mới** ở chỗ trống: lấy kiểu chữ của dòng gần nhất (cùng hàng hoặc hàng phía trên); bấm trong một ô
  bảng thì chữ được đặt vào giữa ô theo chiều dọc và căn lề theo các ô khác cùng cột.
- **Sửa cả đoạn văn**: bấm vào đoạn nhiều dòng thì cả đoạn được mở trong ô sửa nhiều dòng (giữ Alt khi bấm để chỉ
  sửa một dòng). Khi áp dụng (Ctrl+Enter), chữ tự xuống dòng theo lề cũ, giữ khoảng cách dòng, thụt đầu dòng và kiểu
  căn (trái / giữa / phải / đều hai bên); Enter trong ô sửa là xuống dòng cứng. Đoạn dài hơn chỗ trống bên dưới
  (đường kẻ ô, đoạn khác) thì co ngang rồi thu nhỏ chữ cho vừa.
- Chọn **font khác** cho chữ sửa ở thanh nhỏ (Times New Roman, Arial, Tahoma…), hoặc giữ font gốc.
- Font máy được **rút gọn** trước khi nhúng: chỉ chứa các ký tự dùng tới (vài KB thay vì vài trăm KB).
- Xoá hết chữ trong ô sửa = xoá dòng / đoạn. Mọi thao tác Undo/Redo được.

**Nhận dạng chữ – OCR (Công cụ → Nhận dạng chữ)** cho file scan / ảnh: nhận dạng trang hiện tại, tất cả hoặc một số
trang, chạy nền (vẫn xem / làm việc được). Chữ nhận dạng thành **lớp chữ ẩn** đúng vị trí trên ảnh: tìm kiếm, chép
chữ được trong mọi trình đọc PDF. Sau đó dùng **Sửa chữ (T)** để sửa chữ ngay trên ảnh scan: chữ cũ trên ảnh được
xoá (tô màu giấy), chữ mới hiện ra với màu mực lấy từ ảnh, sửa từng dòng hoặc cả đoạn như trên.
- Bộ nhận dạng: **Tesseract** (miễn phí, đọc tiếng Việt tốt – cài bản Windows của UB Mannheim và chọn thêm ngôn ngữ
  Vietnamese, hoặc chép thư mục Tesseract-OCR portable vào cạnh PdfEdit.exe với tên `tesseract`), hoặc **OCR có sẵn
  của Windows 10/11** (cần thêm ngôn ngữ Vietnamese có mục Optical character recognition trong Settings).
- Bấm Sửa chữ trên trang scan chưa nhận dạng, thanh nhỏ có nút "OCR trang này".

**Chú thích (giống PDF-XChange Editor)** – thanh "Chú thích" ngay dưới thanh công cụ, menu Chú thích:

| Phím | Công cụ |
|---|---|
| N | Ghi chú (sticky note): bấm để đặt, gõ nội dung, Ctrl+Enter xong; rê chuột lên để xem |
| X | Hộp chữ: kéo khung (hoặc bấm), gõ chữ nhiều dòng, tự xuống dòng; chọn font, cỡ, màu chữ, đậm/nghiêng, viền, nền |
| H / U / K | Tô sáng / Gạch chân / Gạch ngang: kéo qua dòng chữ (theo từng dòng); trang scan không có chữ thì tô theo vùng kéo |
| P | Bút chì (vẽ tay) |
| R / E | Hình chữ nhật / Elip (Shift: vuông / tròn) |
| L / A | Đường thẳng / Mũi tên (Shift: bội số 45°) |
| Y / O | Đường gấp khúc / Đa giác: bấm từng đỉnh, bấm đúp hoặc Enter để xong |

- Thuộc tính trên thanh Chú thích: màu nét (bảng 16 màu nhanh + bảng chọn màu), tô nền và màu nền, độ dày nét,
  nét đứt, độ đậm (độ trong suốt). Khi đang chọn một chú thích, đổi thuộc tính là áp dụng ngay cho chú thích đó;
  khi không chọn, đó là kiểu mặc định của công cụ (được nhớ cho lần sau).
- Công cụ Chọn (V): bấm vào chú thích để chọn, kéo để di chuyển, kéo 8 điểm vuông để đổi kích thước, Del để xoá,
  bấm đúp để sửa nội dung. Chuột phải: sửa nội dung, xoá, gộp chú thích vào trang (flatten).
- Bảng bên trái có thẻ **Ghi chú**: danh sách mọi chú thích theo trang (loại, tác giả, thời gian, nội dung);
  bấm để đến đúng chỗ. Tên tác giả đặt trong menu Chú thích.
- Đây là annotation PDF chuẩn (Square, Circle, Ink, Highlight, Underline, StrikeOut, Text, Stamp) nên mở, xem,
  in được bằng Acrobat, PDF-XChange, trình duyệt… Hộp chữ dùng font nhúng nên hiển thị đúng tiếng Việt ở mọi nơi.

**Menu chuột phải** (giống Bluebeam Revu). Trên đối tượng: Cắt, Sao chép, Dán, Xoá; Thứ tự (lên trên cùng,
lên/xuống một lớp, xuống dưới cùng); Xoay / Lật; **Flatten – gộp vào trang** (vẽ đối tượng hẳn vào ảnh scan bên dưới,
sau đó không còn chọn/di chuyển riêng được; ảnh JPEG được nén lại JPEG nên file không phình to); gộp mọi đối tượng
trên trang hoặc cả tài liệu; lưu đối tượng vào thư viện chữ ký; xuất PNG; Thuộc tính (vị trí, kích thước bằng mm, góc xoay).
Trên chỗ trống: Dán, Dán đúng chỗ, Hoàn tác / Làm lại, chọn công cụ, xoay / chèn / xoá trang.

Màu nền khi xoá: Trắng, **Màu giấy (tự động)** lấy màu quanh vùng chọn (hợp với giấy scan ngả vàng), hoặc màu tuỳ chọn.

**Thumbnails (giống Bluebeam Revu / PDF-XChange)**: kéo rộng bảng thì thumbnail xếp thành nhiều cột; nút − / +
hoặc Ctrl + lăn chuột để đổi cỡ thumbnail. Chọn nhiều trang (Ctrl/Shift, Ctrl+A), kéo để đổi thứ tự.
**Chuột phải vào các trang đã chọn**: cắt / chép / dán trang (Ctrl+X / C / V khi con trỏ ở bảng trang, dán được
sang tài liệu khác), chèn trang trắng (Ctrl+Shift+N), chèn trang từ file – chọn trang của file và vị trí trước / sau /
đầu / cuối (Ctrl+Shift+I), tách trang ra file mới hoặc mỗi trang một file, có thể xoá sau khi tách (Ctrl+Shift+X),
thay trang bằng trang của file khác (Ctrl+Shift+Y), xoá (Ctrl+Shift+D), nhân đôi, xoay 90° / 180° (Ctrl+Shift+R),
xuất trang thành ảnh PNG / JPEG, gộp đối tượng vào trang (Ctrl+Shift+M). Các lệnh này cũng có ở menu Trang. **Kéo file PDF / ảnh từ Explorer thả vào bảng trang**: vạch đỏ đi theo con trỏ,
thả ở đâu chèn đúng chỗ đó. Thả vào vùng xem trang thì mở thành tab mới. Ảnh JPEG được nhúng nguyên bản.

**Xem như trình đọc PDF** (menu Xem / View và thanh trạng thái): một trang, cuộn liên tục, hai trang,
hai trang cuộn liên tục; vừa chiều rộng, vừa trang, 100%, các mức zoom; ô nhập số trang; chế độ đọc ban đêm
(đảo độ sáng, giữ màu dấu và chữ ký); toàn màn hình; ẩn hiện bảng trang và thanh công cụ.

**Split View (giống Bluebeam Revu)**: chia dọc (Ctrl+2) hoặc ngang (Ctrl+H) để xem hai file cùng lúc, hoặc hai
trang khác nhau của cùng một file. Mỗi khung có thanh tab riêng; mở file sẽ mở vào khung đang chọn (viền xanh).
Ctrl+1 chuyển khung, Ctrl+I bật/tắt chia, Shift+F12 chia đều (hoặc bấm đúp thanh chia), Ctrl+Shift+2 bỏ chia.
Bấm phải vào tab để chuyển sang / mở ở khung kia. Đồng bộ trang hoặc đồng bộ cả tài liệu (trang, zoom, cuộn)
trong menu Xem / Cửa sổ.

**Menu Xem kiểu Revu**: Vừa trang Ctrl+9, Vừa chiều rộng Ctrl+0, Kích thước thật Ctrl+8; Một trang Ctrl+4,
Cuộn liên tục Ctrl+5, Hai trang Ctrl+6, Hai trang cuộn liên tục Ctrl+7; trang bìa riêng khi xem hai trang;
xoay khi xem (Ctrl+Shift+Plus / Minus, không đổi file); thước kẻ mm (Ctrl+R); lưới (Shift+F9);
đường chữ thập toàn màn hình.

**Nhiều tab**: mỗi file một tab; mở file khi PdfEdit đang chạy (bấm đúp, "Open with") sẽ mở thành tab mới
trong cửa sổ đó. Thanh tab tự xuống nhiều dòng khi mở nhiều file, kéo thả để đổi thứ tự. Khi tắt, PdfEdit nhớ các file đang mở
(trang, mức zoom) và mở lại ở lần chạy sau (tắt được ở Tuỳ chọn); file đã đóng cũng được nhớ trang và zoom lần trước.
Có danh sách file gần đây.

**Ngôn ngữ**: Tiếng Việt / English, chọn ở góc phải thanh menu.

**Chữ ký / con dấu xoá nền** (Công cụ → ✍): mở ảnh, dán từ clipboard, hoặc lấy vùng vừa Snapshot
trên trang. Chỉnh ngưỡng, giữ màu mực gốc hoặc ép về đen/xanh/đỏ, tự cắt sát nét, xem trước trên nền caro.
Lưu vào thư viện (`%APPDATA%\PdfEdit\signatures`) để dùng lại, bấm để đặt vào trang, sau đó kéo chỉnh kích thước.
Ảnh được nhúng vào PDF với kênh trong suốt (SMask).

**Nhớ cửa sổ**: mở lại đúng màn hình (máy nhiều màn hình), vị trí, cỡ cửa sổ, phóng to hoặc toàn màn hình như lần
đóng trước. Màn hình phụ đã rút thì cửa sổ mở ở màn hình chính.

**Trình mở PDF mặc định** (Công cụ → 📌, chạy được cả bản portable, không cần quyền quản trị): đăng ký PdfEdit cho file
.pdf với biểu tượng file PDF màu cam riêng, rồi mở Default apps của Windows để chọn PdfEdit. Sau đó file PDF trong
File Explorer hiện biểu tượng PdfEdit như các phần mềm đọc PDF khác. Bản portable bị chuyển sang thư mục khác thì lần mở
sau tự cập nhật đường dẫn. Bộ cài có lựa chọn "Đặt PdfEdit làm trình mở PDF"; gỡ cài đặt sẽ bỏ liên kết.

**Trợ lý AI** (menu ✨ AI), chọn nguồn AI trong **AI → Cài đặt AI**:
- **🖥 Ngoại tuyến**: bấm *Tải gói AI ngoại tuyến* (~1,4 GB, một lần). PdfEdit tải `llama-server` bản mới nhất của
  [llama.cpp](https://github.com/ggml-org/llama.cpp) (bản Vulkan dùng được card đồ hoạ, lỗi thì tự chuyển CPU) và mô hình
  [Qwen3.5-2B](https://huggingface.co/unsloth/Qwen3.5-2B-GGUF) (Q4_K_M) vào `PdfEdit-data\ai` (bản portable) hoặc
  `%APPDATA%\PdfEdit\ai`. Không cần Internet khi dùng, tài liệu không rời khỏi máy. Máy chủ AI chỉ nghe ở 127.0.0.1,
  nén KV-cache Q8_0, tự giải phóng mô hình khỏi RAM sau 3 phút không dùng (chỉnh được, hoặc chọn "Không nhả RAM"
  cho máy nhiều RAM) và tắt theo PdfEdit. Mô hình được nạp trước ngay khi mở Trợ lý AI hoặc hộp thoại OCR có bật AI.
  Chạy được trên máy văn phòng RAM 8 GB. Tuỳ chọn tải thêm phần đọc ảnh (mmproj, +0,7 GB) để AI đọc thẳng trang scan.
  Tải bị ngắt thì bấm lại để tải tiếp. Có thể chọn file `.gguf` khác. Mạng chặn Hugging Face thì đặt biến môi trường
  `HF_ENDPOINT` sang máy chủ gương.
- **✦ Gemini**: dán API key (miễn phí ở [Google AI Studio](https://aistudio.google.com/apikey)), chọn mô hình
  (↻ Danh sách). Đọc ảnh scan, bảng và tài liệu dài tốt hơn mô hình nhỏ, nhưng nội dung được gửi lên Google.
- **Máy chủ khác**: Ollama, LM Studio, OpenAI, OpenRouter… bất kỳ máy chủ nào theo chuẩn OpenAI.

Dùng AI để:
- **OCR + AI sửa dấu tiếng Việt**: trong hộp thoại OCR bật "✨ AI sửa dấu…". AI soát từng dòng chữ nhận dạng (kèm ảnh
  trang nếu đọc được ảnh) và sửa dấu, chữ nhận nhầm (0/O, 1/l, rn/m). Dòng nào AI sửa khác quá nhiều so với chữ gốc thì
  giữ nguyên, tránh AI tự bịa chữ. Lớp chữ tìm kiếm và chữ khi sửa trên ảnh đều dùng chữ đã sửa.
- **Trợ lý AI**: hỏi đáp về trang hoặc cả tài liệu, tóm tắt, liệt kê ý chính và số liệu, dịch Việt ↔ Anh. Trang scan
  chưa OCR được gửi dạng ảnh nếu nguồn AI đọc được ảnh. Câu trả lời hiện dần, chép được.
- **✨ AI trong ô sửa chữ** (công cụ Sửa chữ T): sửa chính tả, viết lại, viết gọn, văn phong trang trọng, dịch.
  Chữ mới hiện trong ô để kiểm tra trước khi bấm ✔.

**Giao diện Ribbon** (từ 0.10): thanh lệnh chia theo tab **Home, Comment, Edit, Pages, View, AI, Bảo vệ, Chuyển đổi**,
biểu tượng vector. Bấm đúp tên tab để thu gọn, hoặc ghim lại. Góc phải có Tuỳ chọn (tên tác giả, mở lại file khi khởi động,
thanh tab nhiều dòng, trình mở PDF mặc định, ngôn ngữ). Vẫn quay lại được menu kiểu cũ. Từ 0.10.3, thanh chú thích bên phải
chỉ còn một cột icon; màu, nét, độ đậm, phông chữ nằm ở cửa sổ nổi **Thuộc tính chú thích** (nút 🎨).

**Sửa nhanh trên trang** (từ 0.10): bấm chọn rồi sửa đối tượng, nút Hoàn tác / Làm lại ngay trên thanh công cụ, công cụ
**Typewriter** (đánh máy lên bất kỳ chỗ nào của trang), khung chữ và Typewriter đặt đúng vị trí trên trang xoay.
Từ 0.12, các cụm chữ cách xa nhau trên cùng một dòng (hoá đơn, bảng kê) được sửa, di chuyển hoặc xoá **riêng từng cụm**;
rê chuột sẽ thấy viền cụm sẽ được chọn. Từ 0.13, PDF xuất từ Chrome / Canva (mỗi ký tự một object) cũng chọn và sửa chữ được.

**Tìm kiếm** (Ctrl+F): hộp tìm nổi kèm bảng kết quả, tô sáng chỗ tìm thấy trên trang; F3 / Shift+F3 nhảy kết quả.
Trang scan cần OCR trước mới có chữ để tìm.

**Chọn chữ, mục lục, liên kết, đọc thành tiếng** (từ 0.13):
- **Chọn chữ (Shift+T)**: kéo bôi đen, Ctrl+C chép; bấm đúp chọn từ, bấm ba lần chọn dòng, Ctrl+A chọn hết chữ trang.
  Chuột phải: tô sáng, gạch chân, gạch ngang, sửa dòng chữ, tìm trong tài liệu, tìm trên Google, thêm dấu trang, tạo liên kết, đọc.
- **Mục lục**: thẻ Mục lục ở bảng trái; Ctrl+B đánh dấu trang hoặc tiêu đề đang chọn; đổi tên, sắp xếp, chia cấp, xoá đều hoàn tác được.
  Mục lục của file có mật khẩu chỉ xem được, muốn sửa phải gỡ mật khẩu trước.
- **Liên kết**: gắn địa chỉ web hoặc email vào chữ đang chọn; bấm bằng công cụ Pan để mở, kể cả liên kết có sẵn trong PDF.
- **Đọc thành tiếng**: dùng giọng đọc cài sẵn trong Windows, không gửi chữ ra ngoài máy.

**Bôi đen vĩnh viễn – Redaction** (từ 0.14, thẻ Bảo vệ): đánh dấu bằng Shift+R, hoặc chọn chữ → chuột phải, hoặc tìm một từ rồi
*Đánh dấu bôi đen mọi kết quả*; bấm *Áp dụng…* để xoá thật chữ, ảnh, hình vẽ, chú thích, liên kết và ô biểu mẫu chạm vùng.
Hoàn tác được cho tới khi đóng file. **Lưu ý:** dòng chữ bị vùng cắt ngang sẽ thành ảnh; thẻ trợ năng (tagged PDF) bị gỡ;
tiêu đề mục lục, thuộc tính tài liệu và file đính kèm **không** được xoá tự động; file có mật khẩu phải gỡ mật khẩu trước.
Nên *Lưu thành* rồi mở lại file để thử tìm và chọn chữ đã bôi đen trước khi gửi đi.

**Mật khẩu và ký số** (từ 0.10, thẻ Bảo vệ):
- Mở PDF có mật khẩu, gỡ mật khẩu, đặt mật khẩu **AES-256** (mật khẩu mở file và mật khẩu chủ sở hữu kèm quyền in / sao chép /
  chỉnh sửa / chú thích). Quên mật khẩu thì không khôi phục được.
- **Ký số** bằng chứng thư `.pfx` / `.p12` (lý do, nơi ký, liên hệ), lưu bằng *Lưu bản ký thành…*, thẻ **Xác minh chữ ký** hiện
  trạng thái từng chữ ký. Ký không làm hỏng chữ ký có sẵn.
- Từ 0.10.2: lưu file đã có chữ ký số thì app hỏi *Lưu thành bản sao* (`… (bản sửa).pdf`, giữ nguyên chữ ký file gốc), *Lưu đè*
  (chữ ký mất hiệu lực) hoặc *Huỷ*. Bản sao có thêm chú thích không còn chữ ký hợp lệ.
- Ký số khác với ảnh chữ ký / con dấu xoá nền ở trên: ảnh chỉ là hình để trình bày, không có giá trị xác thực.

**In (Ctrl+P, từ 0.11)**: xem trước, bản in đúng như xem trước, in cả phần sửa chưa lưu, vừa in vừa làm việc được, huỷ giữa chừng.
Chọn máy in / khổ giấy / khay / số bản / xếp bộ / màu hoặc thang xám; chọn trang (khoảng, chẵn / lẻ, đảo thứ tự, chỉ dọc hoặc ngang);
tỉ lệ 100% / vừa giấy / chỉ thu nhỏ khi cần / tuỳ chỉnh; hai mặt cạnh dài hoặc ngắn (máy một mặt thì in thủ công, nhắc lật giấy);
nhiều trang trên một tờ, chia trang lớn ra nhiều tờ (có chồng mép, dấu cắt), sách nhỏ; vùng in; in kèm hoặc bỏ chú thích; đầu trang,
chân trang, chữ chìm (chỉ trên bản in); bảng tổng hợp chú thích; cấu hình in đặt tên; in nhiều tài liệu một lượt; in ra file `.prn`.
**In vector** bật sẵn từ 0.12 cho chữ và nét sắc; nếu máy in ra sai hình thì tắt lựa chọn này. PdfEdit tôn trọng quyền cấm in của file.

**Chuyển đổi PDF (thẻ Chuyển đổi, từ 0.10)**: xuất ra **Word (.docx)** (giữ thứ tự đọc, đoạn, tiêu đề, danh sách, bảng, ảnh, khung biểu mẫu),
**Excel (.xlsx)** (bảng thành ô đúng hàng / cột, số nhận cả kiểu Việt `1.250.000` và kiểu Anh `1,250.50`, giữ số 0 đầu mã,
mỗi trang một sheet hoặc gộp một sheet), **Markdown**, **văn bản thuần** và **ảnh PNG / JPG** từng trang (chọn DPI, chất lượng).
Trang scan được OCR ngay khi chuyển (nên cài Tesseract kèm tiếng Việt `vie`). Tuỳ chọn ✨ AI sửa chữ OCR mặc định **tắt**; dùng
Gemini hoặc máy chủ khác thì app hỏi trước vì nội dung rời khỏi máy. File gốc không bị thay đổi; có nút Dừng.

**AI ngoại tuyến và GPU**: từ 0.10.1, GPU (Vulkan) **tắt mặc định** vì từng làm app tự thoát trên card đồ hoạ 2 GB; bật lại khi máy có card mạnh.
Từ 0.10.1, AI sửa chữ OCR còn soát chữ trong ô bảng và, với nguồn đọc được ảnh (Gemini), đọc lại riêng dòng / ô bị OCR bỏ sót,
Gemini báo quá tải tạm thời thì tự thử lại.

**Ghi lỗi**: khi có lỗi bất ngờ, PdfEdit ghi file `crash.log` vào thư mục dữ liệu (xem phần Bản Windows) để gửi báo lỗi.

**Thư mục lưu mặc định** (từ 0.14.1): hộp thoại lưu khi tạo file mới từ tài liệu đang mở (tách trang, xuất ảnh, xuất đối tượng,
in ra file, đổi nơi lưu khi ký số) mở sẵn ở thư mục của file gốc; tài liệu mở từ ảnh dùng thư mục và tên của ảnh.

## Cấu trúc mã

```
src/engine.rs     lõi PDF: render, erase/snapshot/cut, thêm ảnh, biến đổi đối tượng,
                  thao tác trang, undo/redo, lưu file
src/engine/textedit.rs  sửa / thêm chữ: nhóm dòng chữ, tìm khung (đường kẻ, chữ bên cạnh), co cho vừa, căn lề
src/engine/annot.rs  chú thích: tạo / sửa / xoá annotation PDF, hình hiển thị, tô sáng theo dòng chữ
src/ui/annotui.rs công cụ chú thích, thanh thuộc tính, danh sách ghi chú
third_party/pdfium-render  bản sao pdfium-render 0.9.7 (MIT/Apache-2.0), mở thêm API thô của PDFium cho annotation
src/engine/ocr.rs lớp chữ OCR (chữ ẩn), sửa chữ OCR trên ảnh (xoá chữ cũ, màu mực)
src/ocr.rs        bộ nhận dạng: Tesseract (hOCR) và Windows.Media.Ocr
src/ai.rs         gọi AI theo chuẩn OpenAI /v1/chat/completions (ngoại tuyến, Gemini, máy chủ khác), nhận chữ từng đoạn
src/ai/local.rs   tải và chạy llama-server + mô hình GGUF, tự nghỉ khi nhàn rỗi, tắt theo PdfEdit (Job Object)
src/ai/tasks.rs   các việc AI: sửa chữ sau OCR (có kiểm tra chống bịa), tóm tắt, hỏi đáp, dịch, viết lại
src/ui/aiui.rs    Cài đặt AI, Trợ lý AI, menu AI trong ô sửa chữ
src/fontsubset.rs rút gọn font TrueType trước khi nhúng
src/fontmatch.rs  tìm font máy khớp với font trong PDF (họ, đậm, nghiêng, condensed)
src/geom.rs       affine 2D, khung, vùng chọn (chữ nhật / lasso)
src/signature.rs  thuật toán tách nền chữ ký
src/engine/search.rs   tìm chữ, hộp chữ từng ký tự (kể cả PDF Chrome / Canva)
src/engine/nested.rs   chữ và ảnh trong Form XObject lồng nhau (nâng "lift" lên cấp trang)
src/engine/outline.rs  mục lục / dấu trang;  src/engine/link.rs  liên kết;  src/engine/redact.rs  bôi đen
src/convert/      chuyển PDF sang Word / Excel / Markdown / TXT / ảnh (trích xuất, bố cục, bảng, OCR trang scan, ghi file)
src/print/        in: kế hoạch trang, render, GDI, luồng in nền, in ra .prn
src/protect/      mật khẩu AES-256, mở và gỡ mật khẩu
src/sign/         ký số .pfx / .p12, cập nhật gia tăng, xác minh chữ ký
src/speech.rs     đọc thành tiếng bằng giọng Windows
src/main.rs       khởi động, gửi file cho cửa sổ đang chạy
src/ui/           giao diện egui: ribbon, tab, vùng xem, thumbnails, tìm kiếm, chọn chữ, mục lục, in, chuyển đổi, bảo vệ,
                  ký số, bôi đen, chữ ký ảnh, menu song ngữ, cài đặt
src/paths.rs      thư mục dữ liệu, chế độ portable
src/install.rs    tự cài / gỡ cài trên Windows (HKCU, không cần admin)
build.rs          nhúng biểu tượng, thông tin phiên bản vào exe
vendor/           pdfium.dll bản Windows x64 + giấy phép
installer/        kịch bản Inno Setup
.github/workflows tự build trên GitHub Actions
examples/annot.rs kiểm thử chú thích:  cargo run --example annot -- file.pdf thư_mục_ra
examples/para.rs  kiểm thử sửa cả đoạn:  cargo run --example para -- file.pdf thư_mục_ra
examples/ocr.rs   kiểm thử OCR + sửa chữ trên ảnh scan:  cargo run --example ocr -- scan.pdf thư_mục_ra
examples/textedit.rs kiểm thử sửa chữ trong bảng:  cargo run --example textedit -- file.pdf thư_mục_ra
examples/smoke.rs kiểm thử lõi không cần giao diện:  cargo run --example smoke -- testdata
```

Cách hoạt động chính:
- **Erase** trên ảnh scan: đổi vùng chọn sang toạ độ pixel bằng ma trận nghịch đảo của ảnh, tô điểm ảnh, ghi lại ảnh.
  Chữ/nét vẽ nằm gọn trong vùng thì gỡ khỏi trang; cắt ngang vùng thì phủ một hình đúng dạng vùng chọn.
- **Snapshot** render vùng ở DPI bằng ảnh scan gốc nên không bị mờ.
- **Di chuyển / đổi kích thước** chỉ đổi ma trận đối tượng. Khi kéo, giao diện chỉ vẽ ảnh xem trước bằng GPU;
  nhả chuột mới ghi vào PDF.
- **Undo**: trước mỗi thao tác sao lưu trang bị sửa (hoặc cả tài liệu khi thao tác trang) vào một tài liệu tạm.
- **Lưu**: ghi ra file tạm rồi đổi tên, không làm hỏng file gốc nếu lỗi giữa chừng.

## Giới hạn hiện tại / việc tiếp theo

- Zoom rất lớn đang render cả trang, tối đa 8000 px – nên làm render theo ô (tile).
- Render chạy trên luồng giao diện; với file rất nặng nên chuyển PDFium sang một luồng riêng.
- Ảnh scan sau khi Erase được PDFium lưu dạng nén Flate (file có thể to hơn bản JPEG gốc). Có thể nén lại JPEG
  hoặc CCITT/JBIG2 cho bản scan đen trắng.
- `PdfEdit.exe` chưa được ký số (code signing) nên Windows SmartScreen có thể cảnh báo lần chạy đầu: bấm *More info → Run anyway*.
- Bôi đen chưa tự xoá tiêu đề mục lục, thuộc tính tài liệu và file đính kèm; cần kiểm tra thủ công trước khi gửi file.
- Tính năng phụ thuộc Windows (in, OCR Windows, đọc thành tiếng, liên kết trình mở PDF) chỉ kiểm thử đầy đủ trên Windows.

## Tài liệu cho người phát triển

- `CLAUDE.md`: quy ước, cạm bẫy và lệnh thường dùng khi làm việc với Claude Code.
- `docs/work-order-template.md` và `docs/WO-*.md`: phiếu giao việc (Work Order) đã dùng cho từng tính năng, kèm thứ tự gộp nhánh.
- `docs/ribbon-plan.md`, `docs/sign-plan.md`, `docs/protect-plan.md`: kế hoạch thiết kế Ribbon, ký số, mật khẩu.
