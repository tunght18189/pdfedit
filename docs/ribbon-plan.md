# WO-5: kiểm kê lệnh và sơ đồ Ribbon

Trạng thái: Giai đoạn A đã duyệt (mục 3 đã trả lời); Giai đoạn B đã làm, xem mục 4. Mục 1.2 là bảng lúc kiểm kê; nhóm AI và Đối tượng đã được nối vào Registry ở B.

Nguồn lệnh thật: `src/ui/commands.rs` (`COMMANDS`). Bảng dưới là bản đọc được của Registry cộng với các lệnh chưa vào Registry.

Quy ước cột: **Bật khi** = hàm `enabled`; **Nơi gọi** = menu (M), thanh công cụ (T), thanh trạng thái (S), menu chuột phải vùng xem (C), menu chuột phải thumbnails (Th), phím tắt (K). "Đ" là dòng nằm trong Registry, "—" là chưa.

## 1. A1: Bảng lệnh

### 1.1 Lệnh đã vào Registry

| id | Nhãn Việt / Anh | Phím tắt | Bật khi | Nơi gọi |
|---|---|---|---|---|
| file.new | Tạo mới / New | Ctrl+N | luôn | M, K |
| file.open | Mở... / Open... | Ctrl+O | luôn | M, K |
| file.save | Lưu / Save | Ctrl+S | có tài liệu | M, K |
| file.save_as | Lưu thành... / Save as... | Ctrl+Shift+S | có tài liệu | M, K |
| file.save_all | Lưu tất cả / Save all | — | có tài liệu | M |
| file.close_tab | Đóng tab / Close tab | Ctrl+W, Ctrl+F4 | có tài liệu | M, K |
| file.exit | Thoát / Exit | — | luôn | M |
| tab.next / tab.prev | Tab kế tiếp / trước | Ctrl+Tab, Ctrl+Shift+Tab | có tài liệu | K |
| edit.undo | Hoàn tác / Undo | Ctrl+Z | `can_undo` của tài liệu | M, T, C, K |
| edit.redo | Làm lại / Redo | Ctrl+Y, Ctrl+Shift+Z | `can_redo` | M, T, C, K |
| edit.cut | Cắt / Cut | Ctrl+X | chọn đối tượng | M, C, K |
| edit.copy | Sao chép / Copy | Ctrl+C | chọn đối tượng | M, C, K |
| edit.paste | Dán / Paste | Ctrl+V | có tài liệu | M, C, K |
| edit.paste_in_place | Dán đúng chỗ / Paste in Place | Ctrl+Shift+V | có tài liệu | M, C, K |
| edit.delete | Xoá / Delete | Del | chọn đối tượng hoặc chú thích | M, T, C, K |
| edit.cancel | Huỷ thao tác, bỏ chọn | Esc | luôn | K |
| obj.rotate_cw / obj.rotate_ccw | Xoay đối tượng 90° ⟳ / ⟲ | Ctrl+Shift+R (chỉ khi đang chọn đối tượng) | chọn đối tượng | M, T, C |
| tool.pan | Pan | Shift+V | có tài liệu | M, T, C, K |
| tool.select | Chọn / Select | V | có tài liệu | M, T, C, K |
| tool.edit_text | Sửa chữ / Edit Text | T | có tài liệu | M, T, C, K |
| tool.snapshot | Snapshot Content | G | có tài liệu | M, T, C, K |
| tool.cut_content | Cut Content | Shift+X | có tài liệu | M, T, C, K |
| tool.erase | Erase Content | Shift+E | có tài liệu | M, T, C, K |
| tool.lasso | Lasso | Shift+O | có tài liệu | M, T, K |
| find.open | Tìm… / Find… | Ctrl+F | có tài liệu | M, K (findbar.rs) |
| find.next / find.prev | Tìm tiếp / Tìm trước | F3 / Shift+F3 | có tài liệu | M, K (findbar.rs) |
| comment.note, textbox, highlight, underline, strikeout, pencil, rect, ellipse, line, arrow, polyline, polygon | 12 công cụ chú thích | N, X, H, U, K, P, R, E, L, A, Y, O | có tài liệu | M (comment_menu), K |
| comment.typewriter | Máy chữ / Typewriter | — | có tài liệu | M |
| comment.edit_text | Sửa nội dung chú thích | — (bấm đúp) | chọn chú thích | M, C |
| comment.delete | Xoá chú thích | Del | chọn chú thích | M, C |
| comment.flatten_page | Gộp chú thích của trang vào trang | — | có tài liệu | M, C |
| comment.list_panel | Danh sách ghi chú | — | luôn | M |
| comment.toolbar | Thanh chú thích | — | luôn | M |
| view.fit_page / view.fit_width | Vừa trang / Vừa chiều rộng | Ctrl+9 / Ctrl+0 | có tài liệu | M, S, K |
| view.actual_size | Kích thước thật 100% | Ctrl+8 | có tài liệu | M, S, K |
| view.zoom_in / view.zoom_out | Phóng to / Thu nhỏ | Ctrl+= (Ctrl++) / Ctrl+− | có tài liệu | M, S, K |
| layout.single, continuous, facing, facing_continuous | 4 bố cục trang | Ctrl+4, 5, 6, 7 | có tài liệu | M, S, K |
| layout.cover_page | Trang bìa riêng khi xem hai trang | — | luôn | M |
| view.rotate_cw / view.rotate_ccw | Xoay khi xem | Ctrl+Shift++ / Ctrl+Shift+− | có tài liệu | M, K |
| view.rulers | Thước kẻ | Ctrl+R (khi không giữ Shift) | luôn | M, K |
| view.crosshair | Đường chữ thập toàn màn hình | — | luôn | M |
| view.grid | Hiện lưới | Shift+F9 | luôn | M, K |
| view.thumbs | Bảng trang (thumbnails) | F4 | luôn | M, K |
| view.toolbar | Thanh công cụ | — | luôn | M |
| view.night | Chế độ đọc ban đêm | — | luôn | M |
| view.sharp_text | Làm nét chữ (ClearType) | — | luôn | M |
| view.fullscreen | Toàn màn hình | F11 | luôn | M, K |
| nav.first / prev / next / last | Trang đầu / trước / sau / cuối | Home / PgUp (←) / PgDn (→) / End; ↑ ↓ = nav.up / nav.down (cuộn, hết trang thì sang trang) | có tài liệu | M, S, K |
| nav.goto | Đến trang... | Ctrl+G | có tài liệu | M, K |
| split.vertical / horizontal | Chia dọc / ngang | Ctrl+2 / Ctrl+H | luôn | M, S, K |
| split.toggle | Bật/tắt chia màn hình | Ctrl+I | luôn | M, K |
| split.switch | Chuyển khung | Ctrl+1 | đang chia | M, K |
| split.balance | Chia đều | Shift+F12 | đang chia | M, K |
| split.unsplit | Bỏ chia | Ctrl+Shift+2 | đang chia | M, S, K |
| split.sync_document / split.sync_page | Đồng bộ tài liệu / trang | — | đang chia | M |
| window.move_tab | Chuyển tab sang khung kia | — | có tài liệu và đang chia | M |
| window.open_in_other | Mở tab này ở khung kia | — | có tài liệu | M |
| page.cut / page.copy | Cắt / Chép trang | Ctrl+X / Ctrl+C khi con trỏ ở thumbnails | có tài liệu | M, Th, K |
| page.paste_before / page.paste_after | Dán trang trước / sau trang chọn | Ctrl+V (after, ở thumbnails) | có tài liệu và có trang đã chép | M, Th, K |
| page.insert_blank | Chèn trang trắng... | Ctrl+Shift+N | có tài liệu | M, Th, K |
| page.insert_pages | Chèn trang từ file... | Ctrl+Shift+I | có tài liệu | M, Th, K |
| page.extract | Tách trang... | Ctrl+Shift+X | có tài liệu | M, Th, K |
| page.replace | Thay trang... | Ctrl+Shift+Y | có tài liệu | M, Th, K |
| page.delete | Xoá trang | Ctrl+Shift+D; Del ở thumbnails | có tài liệu | M, T(thumbs), Th, K |
| page.duplicate | Nhân đôi trang | — | có tài liệu | M, Th |
| page.rotate_cw / ccw / 180 | Xoay trang | Ctrl+Shift+R (khi không chọn đối tượng) | có tài liệu | M, Th |
| page.export_images | Xuất trang thành ảnh... | — | có tài liệu | M, Th |
| page.flatten | Gộp đối tượng vào trang (Flatten) | Ctrl+Shift+M | có tài liệu | M, Th, K |
| page.select_all | Chọn mọi trang | Ctrl+A ở thumbnails (thumbs.rs) | có tài liệu | M, Th, K |
| tools.ocr | Nhận dạng chữ (OCR)... | — | có tài liệu | M |
| tools.signature | Chữ ký / con dấu xoá nền... | — | luôn | M, T |
| tools.default_app | Đặt PdfEdit làm trình mở PDF mặc định | — | chỉ Windows | M |
| tools.remove_assoc | Bỏ liên kết file PDF | — | Windows và đã đăng ký | M |
| tools.insert_image | Chèn ảnh vào trang... | — | có tài liệu | M |
| ai.ocr_fix | OCR + AI sửa dấu tiếng Việt... | — | có tài liệu | M |
| ai.settings | Cài đặt AI... | — | luôn | M |

### 1.2 Lệnh CHƯA vào Registry (cần quyết định cho Giai đoạn B)

| Nhóm | Lệnh | Nơi hiện có | Lý do chưa nối |
|---|---|---|---|
| AI | Trợ lý AI (hỏi, tóm tắt, dịch); Tóm tắt; Ý chính; Dịch trang sang Việt/Anh | `aiui.rs` (`ai_menu`) | Dùng `DocTask`/`Scope` và `focus_input` là private của `aiui.rs`; ngoài phạm vi sửa. |
| Chuột phải vùng xem | Thứ tự (4), Xoay 180°, Lật ngang/dọc, Flatten vào trang, Flatten khác (trang/mọi trang), Lưu vào thư viện chữ ký, Xuất PNG, Thuộc tính, Dán tại điểm bấm, Xoay/Xoá/Chèn trang trắng "sau trang này" | `ctxmenu.rs` | Hàm `reorder_selected`, `flip_selected`, `flatten_*`, `rotate_one_page`, `open_props`... là private của `ctxmenu.rs` và cần điểm bấm phải (`ctx_point`). |
| Tab | Đóng tab / Chuyển sang khung kia / Mở ở khung kia (menu chuột phải từng tab), nút ➕ tab mới, danh sách tab tràn | `tabbar.rs` | Thao tác theo chỉ số tab cụ thể, không phải "tab hiện tại". |
| Thumbnails | ⟲ ⟳ 🗑 nhanh; cỡ thumbnail − / + | `thumbs.rs` | Là phím của bảng, đã dùng `PageAction`. Cỡ thumbnail cần thêm lệnh nếu muốn lên Ribbon. |
| Thanh trạng thái | Ô trang, ComboBox zoom và các nút 1:1 ↔ ⛶, bố cục, chia màn hình | `menus.rs` (`status_bar`) | Chỉnh trực tiếp trên tab và áp dụng sau; giữ nguyên, các lệnh tương ứng đã có ở Registry. |
| Tuỳ chọn | Tác giả; Mở lại file khi khởi động; Thanh tab nhiều dòng; Nền khi xoá (Trắng / Màu giấy / Tuỳ chọn); Mở file vào tab cửa sổ đang chạy | `menus.rs`, `annotui.rs`, `settings.rs` | Là ô nhập/checkbox cài đặt, không phải lệnh. |
| Menu động | Mở gần đây; danh sách cửa sổ/tài liệu đang mở; zoom preset % | `menus.rs` | Nội dung sinh theo dữ liệu. |
| Trợ giúp | Thư mục dữ liệu, bật/tắt portable, cài vào máy, gỡ cài đặt, phiên bản | `menus.rs` (`help_menu`) | Mỗi mục đổi nhãn theo trạng thái cài đặt; giữ ở menu Trợ giúp. |
| Ngôn ngữ | 🌐 Việt/English | `menus.rs` | Công tắc cố định góc phải. |
| Cục bộ | Esc/Enter/Ctrl+Enter trong ô nhập, hộp chữ, hộp Find, hộp AI; Space giữ để kéo; Enter kết thúc đa giác; Ctrl + lăn chuột đổi cỡ thumbnail; hộp thoại Đến trang, Lưu thay đổi | `findbar.rs`, `textool.rs`, `annotui.rs`, `view.rs`, `thumbs.rs` | Thuộc về ô/hộp thoại đang mở, không đưa vào Ribbon. |

### 1.3 Điểm cần lưu ý đã xử lý trong Registry

- Cùng một phím nhưng khác ngữ cảnh (kiểm tra bằng test): Ctrl+Shift+R = xoay đối tượng (khi đang chọn) hoặc xoay trang (khi không chọn); Ctrl+X/C/V và Del = thao tác trang khi con trỏ ở thumbnails, ngược lại là đối tượng. Ưu tiên: thumbnails, rồi theo đối tượng chọn, rồi phím chung.
- Phím X vừa là công cụ Hộp chữ (không Shift) vừa là Cut Content (Shift+X); R là công cụ Chữ nhật còn Ctrl+R là Thước kẻ. Khớp Ctrl/Shift giờ là CHẶT (Ctrl+Shift+O không còn mở file như trước).
- Chọn công cụ bằng phím V/Shift+V giờ đi qua `set_tool` (như menu), nên có thêm bước xoá `poly` đang vẽ dở. Không còn khác biệt nào khác.
- Ctrl+Z còn có Ctrl+Shift+Z làm "Làm lại" (giữ như cũ).

## 2. Sơ đồ nhóm tab Ribbon (A3, đề xuất)

Tab ghi theo thứ tự trái → phải. Mỗi nhóm liệt kê `id` lệnh trong Registry. Nhóm có dấu (*) chưa vào Registry và cần làm ở B.

### 2.1 Tab Home (xem nhanh và thao tác thường dùng)

```
┌ Tệp ───────────┬ Hoàn tác ──┬ Công cụ ───────────┬ Tìm ────────┬ Xem nhanh ──────────┐
│ Mới   Mở       │ ↶ Hoàn tác │ ⬉ Chọn  ✋ Pan      │ 🔍 Tìm…     │ 🔍+ 🔍− ⛶ Vừa trang │
│ Lưu   Lưu thành│ ↷ Làm lại  │ 𝐓 Sửa chữ  ◌ Lasso │ Tìm tiếp    │ ↔ Vừa rộng  1:1     │
│ Lưu tất cả     │            │                    │ Tìm trước   │ Một/Liên tục/2 trang│
└────────────────┴────────────┴────────────────────┴─────────────┴─────────────────────┘
```

| Nhóm | Lệnh |
|---|---|
| Tệp | file.new, file.open, file.save, file.save_as, file.save_all, file.close_tab |
| Hoàn tác | edit.undo, edit.redo |
| Công cụ | tool.select, tool.pan, tool.edit_text, tool.lasso |
| Bảng nhớ | edit.cut, edit.copy, edit.paste, edit.paste_in_place, edit.delete |
| Tìm | find.open, find.next, find.prev |
| Xem nhanh | view.zoom_in, view.zoom_out, view.fit_page, view.fit_width, view.actual_size, layout.single, layout.continuous |

### 2.2 Tab Comment (chú thích)

| Nhóm | Lệnh |
|---|---|
| Đánh dấu chữ | comment.highlight, comment.underline, comment.strikeout |
| Ghi chú | comment.note, comment.textbox, comment.typewriter |
| Vẽ hình | comment.pencil, comment.line, comment.arrow, comment.rect, comment.ellipse, comment.polyline, comment.polygon |
| Quản lý | comment.edit_text, comment.delete, comment.flatten_page |
| Hiển thị | comment.list_panel, comment.toolbar |

### 2.3 Tab Edit (sửa nội dung)

| Nhóm | Lệnh |
|---|---|
| Nội dung PDF | tool.edit_text, tool.snapshot, tool.cut_content, tool.erase |
| Đối tượng | obj.rotate_cw, obj.rotate_ccw, edit.delete, (*) Thứ tự, Lật, Flatten, Thuộc tính |
| Chèn | tools.insert_image, tools.signature |
| OCR | tools.ocr, ai.ocr_fix |

### 2.4 Tab Pages (trang)

| Nhóm | Lệnh |
|---|---|
| Chèn / Tách | page.insert_blank, page.insert_pages, page.extract, page.replace, page.export_images |
| Sắp xếp | page.cut, page.copy, page.paste_before, page.paste_after, page.duplicate, page.delete, page.select_all |
| Xoay | page.rotate_cw, page.rotate_ccw, page.rotate_180 |
| Gộp | page.flatten |
| Điều hướng | nav.first, nav.prev, nav.next, nav.last, nav.goto |

### 2.5 Tab View (xem)

| Nhóm | Lệnh |
|---|---|
| Thu phóng | view.zoom_in, view.zoom_out, view.fit_page, view.fit_width, view.actual_size |
| Bố cục | layout.single, layout.continuous, layout.facing, layout.facing_continuous, layout.cover_page |
| Xoay khi xem | view.rotate_cw, view.rotate_ccw |
| Trợ giúp hiển thị | view.rulers, view.grid, view.crosshair, view.night, view.sharp_text |
| Chia màn hình | split.vertical, split.horizontal, split.toggle, split.switch, split.balance, split.unsplit, split.sync_document, split.sync_page |
| Bảng | view.thumbs, view.toolbar, view.fullscreen |
| Cửa sổ | window.move_tab, window.open_in_other, tab.next, tab.prev |

### 2.6 Tab AI

| Nhóm | Lệnh |
|---|---|
| Trợ lý | (*) Trợ lý AI, (*) Tóm tắt, (*) Ý chính, (*) Dịch trang Việt/Anh |
| OCR | ai.ocr_fix |
| Cấu hình | ai.settings |

### 2.7 Tab Protect (đề xuất giữ chỗ cho WO-6)

Hiện CHƯA có lệnh nào (chữ ký số là WO-6). Đề xuất: không vẽ tab này ở B, chỉ thêm khi WO-6 xong. `tools.signature` (chữ ký ảnh) vẫn để ở tab Edit, nhóm Chèn.

### 2.8 Ngoài Ribbon (giữ nguyên chỗ cũ)

- Thanh tab tài liệu, panel thumbnails/ghi chú, thanh trạng thái (trang, zoom, bố cục, chia màn hình), menu Trợ giúp (portable, cài đặt), công tắc ngôn ngữ, mục `tools.default_app` / `tools.remove_assoc` (đưa vào nút ⚙ Công cụ hoặc menu Trợ giúp).
- `file.exit`, `edit.cancel` và các phím lướt không cần nút.

### 2.9 Co giãn theo cửa sổ (dự kiến cho B1)

1. Đủ rộng: nhóm hiện icon + chữ.
2. Hẹp dần: nhóm cuối co thành một nút ▾ mở menu thả.
3. Rất hẹp: chỉ icon, rồi menu tràn "»".
4. Thu gọn / ghim: bấm đúp tên tab để ẩn thân Ribbon (chỉ còn tên tab), ghim lại bằng nút 📌.

## 3. Câu hỏi cần bạn quyết định trước khi sang B

1. Tên tab và thứ tự ở mục 2 (Home, Comment, Edit, Pages, View, AI) đã ổn chưa? Có muốn gộp View vào Home, hoặc tách "Chia màn hình" thành tab riêng không?
2. Có giữ tab Protect trống đến WO-6, hay bỏ hẳn cho đến khi có lệnh?
3. Cho phép B chạm `aiui.rs` và `ctxmenu.rs` (đổi các hàm private thành `pub(super)`) để nối nốt các lệnh ở mục 1.2 vào Registry không?
4. Có chấp nhận khớp phím CHẶT (xem mục 1.3) không?

Việc kiểm tay (cần chạy app): mở từng menu, so từng lệnh ở 1.1; chưa có số liệu nào về DPI cao hay Ribbon vì B chưa làm.

## 4. Giai đoạn B: những gì đã làm

- **Quyết định đã duyệt:** giữ 6 tab Home, Comment, Edit, Pages, View, AI; không vẽ tab Protect (để WO-6); khớp phím chặt.
- **Bố cục nhóm** (`src/ui/ribbon.rs`): lệnh chính là nút dọc lớn (icon 26px, nhãn ngắn 1–2 từ ở dưới); lệnh phụ xếp cột tối đa 3 hàng (icon 15px + nhãn rất ngắn). Tooltip có nhãn đầy đủ của Registry và phím tắt. Mỗi nhóm rộng đúng bằng nội dung; cửa sổ hẹp thì nút nhỏ chỉ còn icon, hẹp hơn nữa thì cuộn ngang.
- **Icon** (`src/ui/icons.rs`): vẽ vector bằng `egui::Painter` (hình nền + huy hiệu nhỏ), không dùng font hay ảnh; mọi lệnh trong Registry đều có icon. Ký hiệu còn lại trong menu cổ điển dùng Segoe UI Symbol làm font dự phòng.
- **Ghim / thu gọn:** nút "▲ Thu gọn" / "● Ghim" hoặc bấm đúp tên tab. Khi thu gọn: bấm tên tab để xổ tạm; bấm lại tên tab, bấm ra ngoài hoặc chạy xong một lệnh thì ẩn.
- **Góc phải:** Tuỳ chọn (liên kết file PDF, mở lại file khi khởi động, thanh tab nhiều dòng, tác giả, công tắc giao diện, Thoát), Cửa sổ, Trợ giúp, ngôn ngữ.
- **Thanh công cụ cũ** tự ẩn ở chế độ Ribbon; nút "Thanh công cụ" trên tab View xám khi đang ở Ribbon. "Nền khi xoá" chuyển lên tab Edit, nhóm Nội dung PDF.
- **Thanh Comment:** ở chế độ Ribbon là panel dọc bên phải (công cụ + thuộc tính màu/nét/font/độ mờ), bật/tắt bằng nút "Thanh vẽ" trên tab Comment; ở Menu cổ điển vẫn là thanh ngang. Trạng thái sáng và hành vi bấm của công cụ chú thích (gồm Máy chữ / Hộp chữ) dùng chung một chỗ trong `commands.rs` cho cả Ribbon và thanh Comment.
- **Tuỳ chọn giao diện** (`settings.rs`, `#[serde(default)]`): `ribbon` (mặc định bật), `ribbon_pinned`, `ribbon_tab`. Đổi ở menu Tuỳ chọn (Ribbon) hoặc menu Trợ giúp (Menu cổ điển).
- **Lỗi đã biết, ngoài phạm vi WO-5:** trên trang có `/Rotate`, chữ Typewriter/Hộp chữ bị xoay 90° sau khi gõ xong; nguyên nhân ở `create_textbox` (`src/engine/annot.rs`), sẽ sửa riêng.
