# Mẫu Work Order (giao việc cho Claude Code / AI khác)

Dùng khi tách "thiết kế" và "gõ code". Điền xong dán vào chat hoặc lưu `HANDOFF.md` tạm cho từng việc.

## Work Order: <tên việc>
- **Được sửa:** <file/hàm cụ thể>
- **Cấm đụng:** `third_party/`, `src/ai/local.rs` (nếu không liên quan)
- **Hợp đồng:** <struct/field/signature cần thêm; giữ tương thích serde với settings.json cũ>
- **Bất biến:** không `unwrap()` ở UI; giữ `ui::util::text_clipboard`; AI trong UI đi qua `ai.pending_text`; không in API key ra log
- **Tự kiểm:** `cargo fmt`, `cargo check -q`, `cargo test -q`, `cargo clippy -- -D warnings` đều xanh (không thêm warning mới)
- **Xong khi:** <tiêu chí>. Không mở rộng phạm vi.

## Review sau khi xong
Chuyển lại model mạnh (`/model`) rồi soi `git diff` của riêng việc này, tập trung: phá `ai.pending_text`/clipboard không, rò `cfg(windows)` hoặc API key ra log không.

## Thứ tự gộp và ranh giới (3 WO đầu)
WO-1 (`docs/WO-1-crash-diag.md`) → WO-3 → WO-2. Chỉ WO-1 sửa `Cargo.toml`/`main.rs`; WO-2 và WO-3 không thêm thư viện. Cả hai cùng sửa `src/ui/mod.rs` nên phải rebase lên `main` trước khi gộp.
