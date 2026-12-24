# WO-9: In ấn (Ctrl+P)

Trạng thái: **đã duyệt 2026-12-23.** Xong 9-0 (spike) và phần code của cả 9a, 9b, 9c, 9d, 9e; người dùng đã in thử ra giấy thật, đạt (2026-12-24). Phát hành trong v0.11.0.
**Giao cho:** Claude Code (model mạnh) cho 9a, 9b, 9d. Sai tỉ lệ hoặc sai thứ tự mặt giấy chỉ lộ ra khi đã in.

## Bối cảnh
- App chưa có chức năng in nào. `Ctrl+P` còn trống (phím `P` đơn là Bút chì, không xung đột).
- `Editor::render_px` (`src/engine.rs`) render cả trang thành RGBA; chưa render theo dải, chưa tắt được chú thích.
- PDFium không `Send`, còn `StartPage` của Windows có thể chặn lâu (máy in mạng, driver chậm). In ngay trong app sẽ làm treo giao diện.
- Các hàm in có sẵn trong `windows-sys` 0.61: chỉ cần bật feature `Win32_Graphics_Printing` và `Win32_Storage_Xps`, không thêm crate.
- `src/ui/pageops.rs` có `parse_range`/`format_range` để dùng lại.

## Phạm vi chức năng

Cột "Nguồn": R = Bluebeam Revu, X = PDF-XChange Editor (theo tài liệu trợ giúp của hai hãng), + = đề xuất thêm.

| Nhóm | Tuỳ chọn | Nguồn | Lát |
|---|---|---|---|
| Máy in | Chọn máy in, trạng thái, nút Thuộc tính (hộp thoại của driver) | R X | 9a |
| | Số bản, xếp bộ (collate) | R X | 9a |
| | Hai mặt: tắt / lật cạnh dài / lật cạnh ngắn | + | 9a |
| | Màu / thang xám | X | 9a |
| | In ra file .prn | R | 9e |
| Trang | Tất cả / hiện tại / đang chọn ở thumbnail / tự nhập `1-3, 5` | R X | 9a |
| | Chẵn / lẻ, đảo thứ tự | R X | 9a |
| | Chỉ trang dọc / chỉ trang ngang | R (in lô) | 9b |
| | Vùng in: kéo khung trên trang, hoặc vùng đang xem | R X | 9c |
| Giấy | Khổ giấy, khay giấy, dọc / ngang / tự xoay | R X | 9a |
| | Khổ giấy tự động theo từng trang PDF (file lẫn A4 và A3) | R | 9b |
| Tỉ lệ | 100%, vừa giấy, chỉ thu nhỏ, vừa lề, thu theo lề, tuỳ chỉnh % | R X | 9a |
| | Căn giữa, hoặc nhập độ lệch X/Y (mm) | R | 9a |
| Bố cục | Nhiều trang trên một tờ: 2, 4, 6, 9, 16 hoặc tự nhập; thứ tự, khung viền | R X | 9b |
| | Chia trang lớn ra nhiều tờ: chồng mép, dấu cắt, nhãn toạ độ tờ | X | 9b |
| | Sách nhỏ (booklet): gáy trái / phải, tự bù trang trắng | X | 9b |
| | In hai mặt thủ công cho máy một mặt: in mặt trước, nhắc lật giấy, in mặt sau | + | 9b |
| Nội dung | Tài liệu và chú thích / chỉ tài liệu / chỉ chú thích | R X | 9a (hai mục đầu), 9c |
| | Làm mờ nội dung trang để nổi chú thích | R | 9c |
| | Đầu / chân trang và chữ chìm chỉ có trên bản in (`{trang}/{tổng}`, `{file}`, `{ngày}`) | + | 9c |
| Chất lượng | DPI 150 / 300 / 600, in như ảnh | X | 9a |
| | In vector, chữ nét theo độ phân giải máy in | X | 9d |
| Tiện ích | Lưu cấu hình in theo tên (vd. "A3 100%") | + | 9e |
| | In nhiều file một lượt, in mọi tab đang mở | R X | 9e |
| | In bảng tổng hợp chú thích kèm tài liệu | + | 9e |

Để sau: Dim Filtered Markups, Spaces, hyperlink (Revu; app chưa có khái niệm tương ứng), menu chuột phải "In" trong Explorer, in trên Linux/macOS (ngoài Windows lệnh In bị mờ).

## Giao diện

Một cửa sổ, xem trước chiếm nửa phải. Mục ít dùng nằm trong nhóm gập lại.

```
┌ In: hoadon.pdf ─────────────────────────────────────────────────┐
│ Cấu hình [Mặc định        ▾] [Lưu…]    │                        │
│ Máy in   [HP LaserJet     ▾] [Thuộc tính]│   ┌──────────────┐   │
│          Sẵn sàng                      │   │              │   │
│ Số bản   [1]  ☑ Xếp bộ  [Một mặt    ▾] │   │  xem trước   │   │
│                                        │   │  tờ giấy     │   │
│ TRANG    ◉ Tất cả ○ Hiện tại (3)       │   │  (viền đỏ =  │   │
│          ○ Đang chọn ○ [1-3, 5     ]   │   │  vùng không  │   │
│          [Chẵn và lẻ ▾] ☐ Đảo thứ tự   │   │  in được)    │   │
│                                        │   │              │   │
│ GIẤY     [A4 ▾] [Khay tự động ▾]       │   └──────────────┘   │
│          [Tự xoay ▾]                   │   ◀ Tờ 1 / 12 ▶      │
│                                        │                        │
│ BỐ CỤC   [Thường][Nhiều trang][Chia tờ][Sách nhỏ]                │
│          Tỉ lệ [Chỉ thu nhỏ ▾]  → 97%  │  Trang A4 210×297 mm   │
│                                        │                        │
│ NỘI DUNG [Tài liệu và chú thích ▾]     │                        │
│ ▸ Đầu/chân trang, chữ chìm             │                        │
│ ▸ Nâng cao (DPI, in như ảnh, .prn)     │                        │
│                                                                 │
│ 12 trang → 12 tờ                      [Đặt lại] [Huỷ] [  In  ]  │
└─────────────────────────────────────────────────────────────────┘
```

- Luôn hiện **tỉ lệ thực tế** và **số tờ giấy** trước khi in.
- Tỉ lệ mặc định "Chỉ thu nhỏ": trang vừa giấy thì giữ 100%. Bản vẽ cần đo thì chọn 100%; nếu nội dung bị cắt thì cảnh báo ngay cạnh ô tỉ lệ.
- Lệnh `file.print`: menu Tệp, tab Home nhóm Tệp, `Ctrl+P`. Không thêm tab Ribbon mới.
- Khi đang in: thanh trạng thái hiện "Đang in tờ 5/12" và nút dừng; vẫn dùng app bình thường.

## Kiến trúc

### 1. Dàn trang là hàm thuần (`src/print/plan.rs`)
`plan(job, trang, giấy) -> Vec<Sheet>`. Mỗi `Sheet` có khổ giấy, mặt trước/sau và danh sách ô đặt trang: trang nguồn, vùng cắt, ma trận, vùng đích (đơn vị point). Hàm này không gọi PDFium hay Windows.

Xem trước và in thật **dùng chung** kết quả này nên không lệch nhau, và mọi kiểu bố cục đều test được mà không cần máy in.

### 2. In trong tiến trình con (`src/print/worker.rs`)
App chạy lại chính nó với cờ ẩn `--print-worker`, gửi qua stdin: cấu hình (JSON), và bytes PDF hiện tại, gồm cả sửa đổi chưa lưu. Tiến trình con render và gửi máy in, báo tiến độ qua stdout.

- Giao diện không treo; driver lỗi chỉ làm chết tiến trình con. PDF-XChange cũng có chế độ cách ly driver.
- Không ghi file tạm, nên nội dung không nằm lại trên đĩa. Tài liệu có mật khẩu được chép trang sang PDF không mã hoá trong bộ nhớ, nên không phải gửi mật khẩu (đổi lại: mất trạng thái ẩn/hiện lớp OCG của file có mật khẩu).
- Tiến trình con làm việc trên bản sao, nên được phép xoá nội dung để in "chỉ chú thích" mà không đụng tài liệu gốc hay Undo.
- Huỷ: gửi lệnh dừng để gọi `AbortDoc`; quá hạn mới kết thúc tiến trình.
- Liệt kê máy in, đọc khả năng máy và mở hộp thoại Thuộc tính cũng chạy ở đây, vì máy in mạng mất kết nối có thể chặn lâu.

Cái giá: tốn thêm bộ nhớ cho một bản sao PDF, và mất thêm thời gian khởi động tiến trình.

### 3. Đẩy ra máy in (`src/print/gdi.rs`, chỉ Windows)
- **Đường ảnh (9a):** render từng dải ngang rồi `StretchDIBits`. Bắt buộc chia dải: một trang A0 ở 600 dpi là khoảng 2,2 GB nếu render nguyên trang.
- **Đường vector (9d):** PDFium vẽ thẳng vào DC máy in (`FPDF_RenderPage`). Chữ nét hơn, lệnh in nhỏ hơn. "In như ảnh" là lối lui khi driver vẽ sai.
- Đổi khổ giấy giữa các trang bằng `ResetDC`, chỉ gọi được giữa `EndPage` và `StartPage`.
- `DEVMODE` có phần riêng của driver: luôn lấy và trộn qua `DocumentProperties`, không tự dựng struct.
- Trừ `PHYSICALOFFSETX/Y` khi đặt nội dung, nếu không bản in lệch vài mm.
- Số bản và xếp bộ: driver hỗ trợ thì giao driver, không thì app tự lặp. Không làm cả hai (sẽ in thành n×n bản).

### 4. Cấu hình
`Settings.print: PrintSettings` với `#[serde(default)]` để đọc được `settings.json` cũ. Không lưu `DEVMODE` thô vì đổi driver là hỏng.

## Quyền in
PDF cấm in (WO-7) thì lệnh In bị chặn kèm giải thích; chỉ cho in chất lượng thấp thì ép in như ảnh 150 dpi. Mở bằng mật khẩu chủ thì in bình thường.

## Chia lát (mỗi lát một PR)

**9-0. Spike (nhánh nháp, không gộp).** Trả lời, ghi kết quả vào cuối file này:
1. `pdfium-render` có lộ `FPDF_RenderPage` (HDC), `FPDF_RenderPageBitmapWithMatrix`, `FPDF_GetDocPermissions` không? **CHƯA KIỂM.** Thiếu hàm HDC thì 9d phải tìm đường khác; các lát còn lại không phụ thuộc.
2. In vector tiếng Việt có dấu, font nhúng rút gọn và hình trong suốt có đúng không?
3. Tiến trình con chạy được từ cả `PdfEdit.exe` lẫn `PdfEdit-Portable.exe` không?

**9a. In dùng được hằng ngày.** Tiến trình con, đường ảnh, `plan` kiểu Thường, hộp thoại có xem trước, quyền in, và các mục 9a trong bảng.
**9b. Bố cục.** Nhiều trang/tờ, chia tờ, sách nhỏ, hai mặt thủ công, giấy tự động, lọc trang dọc/ngang.
**9c. Nội dung.** Vùng in, chỉ chú thích, làm mờ, đầu/chân trang, chữ chìm.
**9d. In vector.** Theo kết quả spike.
**9e. Tiện ích.** Cấu hình theo tên, in lô, bảng tổng hợp chú thích, .prn.

## Được sửa
`src/print/` (mới), `src/ui/printui.rs` (mới), `src/main.rs` (chỉ cờ `--print-worker`), `src/lib.rs`, `Cargo.toml` (chỉ hai feature nêu trên, và `Win32_System_LibraryLoader` cho 9d), `src/engine.rs` (chỉ thêm hàm render mới). Nối tối thiểu vào `commands.rs`, `ribbon.rs`, `menus.rs`, `icons.rs`, `settings.rs`, `ui/mod.rs`.

## Cấm đụng
`third_party/`, `src/ai/`, `src/sign/`, `src/convert/`, logic Undo, hành vi `render_px` hiện có.

## Bất biến
- In không đổi tài liệu: không bật `dirty`, không thêm Undo, không hỏng chữ ký số.
- Mật khẩu và nội dung trang không vào log, `crash.log`, `settings.json` hay tham số dòng lệnh.
- `--print-worker` phải xử lý trước cơ chế một cửa sổ (`instance.rs`) và không mở cửa sổ chính.
- Chữ giao diện dùng `tr("Việt", "English")`; không `unwrap()` ở UI.

## Tự kiểm
`cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings`.

- **Test `plan` (không cần máy in):** đủ 6 kiểu tỉ lệ; trang có `/Rotate`; booklet 1, 4, 5, 8 trang; chia tờ phủ kín trang và chồng mép đúng; đảo thứ tự khi in hai mặt phải giữ đúng cặp mặt giấy.
- **Test in thật tự động (`--ignored`, Windows):** in ra "Microsoft Print to PDF" với tên file cho sẵn, mở lại bằng PDFium, kiểm số trang và khổ giấy, và đo một đoạn 100 mm ở tỉ lệ 100% phải ra 100 mm ± 0,5 mm.
- **Thử tay, cần người dùng:** ít nhất một máy in giấy thật cho hai mặt, sách nhỏ, khay giấy và đo thước. Máy phát triển chỉ có máy in ảo.

## Xong khi
Từng lát đạt test của mình. 9a chỉ xong khi bản in ra giấy thật ở 100% đo đúng thước, và app vẫn thao tác được trong lúc in file dài. 9b chỉ xong khi đã gấp thử một cuốn sách nhỏ in thật.

## Kết quả spike 9-0 (2026-12-23)
1. `pdfium-render` có `FPDF_RenderPageBitmap`, `FPDF_RenderPageBitmapWithMatrix`, `FPDF_GetDocPermissions`; **không có** `FPDF_RenderPage` (HDC) và `FPDF_SetPrintMode`. Không cần vá `third_party/`: `pdfium.dll` đã nạp trong tiến trình, lấy hàm bằng `GetModuleHandleW("pdfium.dll")` + `GetProcAddress` (thêm feature `Win32_System_LibraryLoader`), con trỏ trang dùng chung được.
2. In vector bằng cách trên ra "Microsoft Print to PDF": tiếng Việt có dấu (Arial, Times nghiêng, font nhúng rút gọn) và hai hình trong suốt chồng nhau đều đúng; file 26 KB so với khoảng 500 KB (3 trang) của đường ảnh. CHƯA KIỂM trên máy in PCL/PostScript thật.
3. Tiến trình con chạy được từ `PdfEdit-Portable.exe`.

## Ghi chú khi làm 9a
- Đo tự động: khung 100 mm in ra đo được 100 mm, sai số tối đa 0,1 mm, cả trang dọc và ngang.
- Dùng `FPDF_RenderPageBitmap` với gốc âm để cắt dải, không dùng bản `WithMatrix`.
- Hai mặt + tự xoay: mọi mặt giấy giữ một hướng, trang khác hướng thì xoay nội dung (đổi hướng giấy giữa chừng có thể làm driver nhả tờ).
- Có driver nhận mã khổ chuẩn nhưng liệt kê dưới mã riêng (Bluebeam: A4 = 138, vẫn nhận 9). `gdi::info` luôn thêm khổ đang có hiệu lực vào danh sách.
- App tắt khi đang in: tiến trình con in nốt.

## Ghi chú khi làm 9b
- In thử ra máy in ảo rồi đo: khung 100 mm vắt qua bốn tờ A4 (trang A3 chia tờ) khớp vị trí từng tờ, trang A3 tự ra giấy A3, mặt giấy xoay 180° đúng chỗ (sai số cho phép 0,5 mm).
- Kiểu bố cục không được nhớ giữa hai lần mở hộp thoại; các lựa chọn con thì có.
- Nhiều trang/tờ: cả lệnh in dùng một lưới, chọn theo trang đầu; trang khác hướng được xoay 90°.
- Chia tờ luôn in một mặt. Vạch cắt ở giữa phần chồng mép nên trùng nhau trên hai tờ kề. Nhãn nằm ở dải riêng, không đè nội dung.
- Sách nhỏ luôn dùng tờ ngang, lật cạnh ngắn; máy một mặt thì chuyển sang hai mặt thủ công. Chưa bù độ dày giấy (creep), chưa chia tập.
- Khổ giấy tự động: chỉ nhận khổ lệch tối đa 3 mm, không khớp thì dùng khổ đang chọn (không tự lấy khổ lớn hơn, vì máy sẽ dừng đòi giấy). Hai mặt mà khác khổ thì chèn mặt trắng.
- Hai mặt thủ công: mặt sau chờ trong bộ nhớ, đóng app là mất. Mặt sau in lỗi hoặc bị huỷ thì in lại được.

## Ghi chú khi làm 9c
- Vùng in: `plan` dàn như thể trang chỉ có vùng đó, rồi `expand` mở khung ra cả trang kèm `clip`. Vùng áp dụng cho mọi trang được in; ngay sau khi chọn thì chỉ in trang vừa chọn.
- Làm mờ: vẽ trang (ẩn chú thích), pha trắng, rồi vẽ đè chú thích. Hai lần mở cùng một trang dùng chung danh sách chú thích nên phải ẩn / hiện bằng cờ Hidden giữa hai lượt. Trường biểu mẫu tính là nội dung.
- Mọi cách vẽ khác "tài liệu và chú thích" đều sửa chú thích, nên xem trước chạy trên bản sao một trang.
- Chữ chìm được trộn vào từng dải ảnh (GDI không vẽ chữ trong suốt được). 9d (vector) phải vẽ lớp này riêng.
- Đầu / chân trang theo từng mặt giấy, riêng sách nhỏ theo từng nửa tờ. Tỉ lệ 100% được giữ nguyên nên chữ có thể đè nội dung.
- Mở lại hộp thoại thì các mục làm bản in khác tài liệu (làm mờ, chữ chìm, đầu / chân trang, chỉ chú thích, vùng in) đều tắt; chữ đã nhập vẫn nhớ. Lưu theo tên để ở 9e.

## Ghi chú khi làm 9d
- Lựa chọn "In vector" mặc định **bật** từ bản sau v0.11.0 (người dùng đã thử trên máy in thật, ổn, 2026-12-24); có nhớ giữa các lần in. Khoá lưu là `vector_on`: khoá cũ `vector` của v0.11.0 bị bỏ qua vì đã ghi sẵn `false`.
- Tự lui về đường ảnh theo từng trang khi: có chữ chìm, làm mờ, trang trong suốt (`FPDFPage_HasTransparency`), hoặc có chú thích tô sáng. Tô sáng in vector đúng trên máy in ảo, nhưng PDFium phải hoà màu bằng phép ROP mà máy in PostScript thường bỏ qua (chữ sẽ bị che). CHƯA KIỂM trên máy PostScript.
- PDF chỉ cho in chất lượng thấp thì luôn in như ảnh.
- Không lấy được `FPDF_RenderPage` thì in như ảnh, không báo lỗi.
- Huỷ khi in vector chỉ có tác dụng giữa hai trang.
- Test `print_vector_matches_render`: in vector ra máy in ảo rồi so từng điểm với ảnh PDFium vẽ (chữ, hình, tô sáng, trong suốt, mũi tên, hộp chữ tiếng Việt, scan, vùng in, xoay 90° và 180°; màu và thang xám).

## Ghi chú khi làm 9e
- Cấu hình theo tên ở `Settings.print_presets`. Lưu cả bố cục, chữ chìm, đầu / chân trang (kể cả trạng thái bật); không gồm số bản, khoảng trang, vùng in và DEVMODE của driver. Máy in không còn thì giữ máy đang chọn.
- In nhiều tài liệu nằm ngay trong hộp thoại In ("In kèm tài liệu khác"), không có hộp thoại riêng: dùng chung mọi thiết lập và xem trước. Mỗi tài liệu là một lệnh in, chạy lần lượt; file được mở lại đúng lúc in. File không mở được thì bỏ qua và báo cuối lượt; máy in lỗi hoặc người dùng dừng thì bỏ các tài liệu còn lại. Đóng app giữa chừng thì lệnh đang in vẫn chạy nốt, các tài liệu sau không in.
- File có mật khẩu: phải mở trong app rồi "Thêm tab đang mở".
- Bảng tổng hợp chú thích là các mặt giấy chỉ có `Mark::Text`, ngắt dòng theo bảng độ rộng Arial gần đúng (`text_width`) vì `plan` không đo được phông thật.
- In ra file chỉ cho một tài liệu. Hai mặt thủ công thì mặt sau ghi ra `<tên>-mat-sau.prn`.

## Tham khảo
- Revu, in: https://support.bluebeam.com/user-manual/menus/file/print.html
- Revu, in lô: https://support.bluebeam.com/user-manual/menus/batch/batch-print.html
- PDF-XChange Editor V10, in: https://help.pdf-xchange.com/pdfxe10/print_ed.html
- PDF-XChange Editor V5, chia tờ và sách nhỏ: https://downloads.pdf-xchange.com/PDF-Editor5_manual.pdf
- Microsoft, `DocumentProperties` và `DEVMODE`: https://learn.microsoft.com/troubleshoot/windows/win32/modify-printer-settings-documentproperties
- Microsoft, `StartPage`: https://learn.microsoft.com/windows/win32/api/wingdi/nf-wingdi-startpage
